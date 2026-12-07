//! Host order: [`Vm::leave_level`], [`Vm::set_loader`] (a clone of this one, so package ids stay the
//! same), [`Vm::begin_play`], [`Vm::login`].

use std::sync::Arc;

use p2_script::flags::CPF_TRAVEL;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::object::Stamp;
use crate::{ClassId, Error, HostCommand, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const DEFAULT_GAME: &str = "Engine.Engine.DefaultGame";
const ENGINE: &str = "Engine";
const GAME_INFO: &str = "GameInfo";
const GAME_OPTION: &str = "Game=";
const LOAD: &str = "load";
const QUIET: &str = "quiet";
const PUSH: &str = "push";
const POP: &str = "pop";
const PEER: &str = "peer";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TravelUrl {
    pub map: String,
    pub options: Vec<String>,
    pub portal: String,
}

impl TravelUrl {
    pub fn parse(url: &str) -> Self {
        let url = url.trim_start();
        let split = url.find(['?', '#']).unwrap_or(url.len());
        let mut parsed = Self { map: url[..split].to_owned(), ..Self::default() };
        let mut rest = &url[split..];
        while let Some(kind) = rest.chars().next() {
            let end = rest[1..].find(['?', '#']).map_or(rest.len(), |i| i + 1);
            let part = &rest[1..end];
            if kind == '?' {
                if !part.is_empty() {
                    parsed.options.push(part.to_owned());
                }
            } else {
                part.clone_into(&mut parsed.portal);
            }
            rest = &rest[end..];
        }
        parsed
    }

    pub fn options_text(&self) -> String {
        self.options.iter().fold(String::new(), |mut text, option| {
            text.push('?');
            text.push_str(option);
            text
        })
    }

    pub fn has_option(&self, key: &str) -> bool {
        self.options.iter().any(|option| option.split('=').next().is_some_and(|k| k.eq_ignore_ascii_case(key)))
    }

    /// A loaded save keeps its own hub depth; push and pop step the depth of the level left, peer keeps it.
    pub(crate) fn hub_stack_level(&self, left: i32, own: i32) -> i32 {
        if self.has_option(LOAD) {
            own
        } else if self.has_option(PUSH) {
            left + 1
        } else if self.has_option(POP) {
            (left - 1).max(0)
        } else if self.has_option(PEER) {
            left
        } else {
            0
        }
    }

    pub fn text(&self) -> String {
        let portal = if self.portal.is_empty() { String::new() } else { format!("#{}", self.portal) };
        format!("{}{}{portal}", self.map, self.options_text())
    }

    pub fn resolve(&self, base: &[String], travel_type: ETravelType) -> Self {
        let key = |option: &str| option.split('=').next().unwrap_or(option).to_ascii_lowercase();
        let mut options: Vec<String> = Vec::new();
        if travel_type == ETravelType::Absolute {
            options.clone_from(&self.options);
            if !self.map.is_empty() {
                const DEFAULTS: [&str; 7] = ["name", "team", "class", "skin", "face", "voice", "overrideclass"];
                for option in base {
                    let k = key(option);
                    if option.contains('=') && DEFAULTS.contains(&k.as_str()) && !options.iter().any(|o| key(o) == k) {
                        options.push(option.clone());
                    }
                }
            }
        } else {
            const DROPPED: [&str; 5] = [PUSH, POP, PEER, LOAD, QUIET];
            options.extend(base.iter().filter(|option| !DROPPED.contains(&option.to_ascii_lowercase().as_str())).cloned());
            for option in &self.options {
                add_option(&mut options, option);
            }
        }
        Self { map: self.map.clone(), options, portal: self.portal.clone() }
    }
}

fn game_option(option: &str) -> Option<&str> {
    option.get(..GAME_OPTION.len()).filter(|key| key.eq_ignore_ascii_case(GAME_OPTION)).map(|_| &option[GAME_OPTION.len()..])
}

/// An option replaces the one of the same key (case ignored) or goes last.
pub(crate) fn add_option(options: &mut Vec<String>, option: &str) {
    let key = |option: &str| option.split('=').next().unwrap_or(option).to_ascii_lowercase();
    match options.iter_mut().find(|o| key(o) == key(option)) {
        Some(old) => option.clone_into(old),
        None => options.push(option.to_owned()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ETravelType {
    Absolute,
    Partial,
    Relative,
}

impl ETravelType {
    pub(crate) fn from_byte(value: u8) -> Self {
        match value {
            0 => Self::Absolute,
            1 => Self::Partial,
            _ => Self::Relative,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TravelActor {
    old: ObjectId,
    class: ClassId,
    properties: Vec<TravelValue>,
}

/// One element of a travel property that differs from its class default.
#[derive(Debug, Clone)]
struct TravelValue {
    name: Arc<str>,
    element: usize,
    value: Value,
}

impl<L: LoaderRef> Vm<L> {
    pub fn leave_level(&mut self, url: &str) -> Result<(), Error> {
        if TravelUrl::parse(url).has_option(LOAD) {
            self.each_live_actor(crate::states::Event::PreLoadGame)?;
        }
        if let Some(player) = self.player() {
            self.travelling = Vec::new();
            if self.travel_items
                && let Some(pawn) = self.store.read_or(player, classes::Controller::Pawn, None)
            {
                let mut chain = vec![pawn];
                let mut next = self.store.read_or(pawn, classes::Actor::Inventory, None);
                while let Some(item) = next.filter(|item| !chain.contains(item)) {
                    chain.push(item);
                    next = self.store.read_or(item, classes::Actor::Inventory, None);
                }
                chain.retain(|&a| !self.store.is_deleted(a) && self.store.read_or(a, classes::Actor::bTravel, false));
                for actor in chain {
                    let Some(class) = self.store.object(actor).class else { continue };
                    let class_ref = self.store.class(class);
                    let mut properties = Vec::new();
                    for (index, field) in class_ref.layout.properties.iter().enumerate().filter(|(_, f)| f.flags & CPF_TRAVEL != 0) {
                        let (Some(value), Some(slot)) = (self.store.property_at(actor, index), self.store.memory.get(class_ref.mem).fields.get(index)) else { continue };
                        let mut differs = |element: usize, value: Value, default: Value| {
                            if value != default {
                                properties.push(TravelValue { name: field.name.clone(), element, value });
                            }
                        };
                        match (value, self.store.memory.read_field(slot, &class_ref.defaults)) {
                            (Value::Array(items), Value::Array(defaults)) if field.array_dim > 1 => {
                                for (element, (item, default)) in items.into_iter().zip(defaults).enumerate() {
                                    differs(element, item, default);
                                }
                            }
                            (value, default) => differs(0, value, default),
                        }
                    }
                    self.travelling.push(TravelActor { old: actor, class, properties });
                }
            }
        }
        self.travel_items = false;
        if crate::is_entry_map(&TravelUrl::parse(url).map) {
            self.release_entry();
        }
        let map_prefix = format!("{}.", self.map_name.to_ascii_lowercase());
        let gone: FxHashSet<ObjectId> = self
            .object_ids()
            .filter(|&o| (self.store.is_a(o, Kind::Actor) && !self.is_entry_actor(o)) || self.store.object(o).path.to_ascii_lowercase().starts_with(&map_prefix))
            .collect();
        let actors: FxHashSet<ObjectId> = gone.iter().copied().filter(|&o| self.store.is_a(o, Kind::Actor)).collect();
        for &actor in &actors {
            self.store.set(actor, classes::Actor::bDeleteMe, Value::Bool(true));
        }
        let is_gone = |o: ObjectId| actors.contains(&o);
        for id in 0..self.store.objects.len() as u32 {
            let object = ObjectId(id);
            if let Some(class) = self.store.object(object).class
                && !actors.contains(&object)
            {
                let layout = self.store.class(class).mem;
                if let Some((memory, mem)) = self.store.mem_mut(object, Stamp::Drawn) {
                    memory.forget(layout, mem, &is_gone);
                }
            }
        }
        for class in &mut self.store.classes {
            self.store.memory.forget(class.mem, &mut class.defaults, &is_gone);
            if class.class_object.is_some_and(|object| gone.contains(&object)) {
                class.class_object = None;
            }
        }
        self.store.object_ids.retain(|_, id| !gone.contains(id));
        self.script.lookups.object_consts.clear();
        self.script.lookups.class_objects.clear();
        self.store.actor_ids.clear();
        self.store.dynamic_ids.clear();
        self.script.states.forget(&gone);
        self.actor_fx.forget(&gone);
        self.media.anims.forget(&gone);
        self.karma = self.karma.for_next_level();
        self.injuries = crate::injuries::Injuries::default();
        self.left_hub_stack_level = self.level.map_or(0, |level| self.store.read_or(level, classes::LevelInfo::HubStackLevel, 0));
        self.level = None;
        self.nav_graph = None;
        self.media.subtitle_sounds = crate::util_natives::SubtitleSounds::default();
        self.world = crate::world::World::default();
        self.hash = crate::hash::CollisionHash::default();
        self.script.latent = crate::states::Latent::default();
        self.host.commands.retain(|command| !matches!(command, HostCommand::Projector(_) | HostCommand::Particle(_)));
        self.host.input.forget_player();
        Ok(())
    }

    pub fn url_game_class(&mut self, url: &str) -> Option<ClassId> {
        let path = url.rsplit(['?', '#']).find_map(game_option)?;
        self.game_class_at(path)
    }

    pub fn default_game_class(&mut self) -> Option<ClassId> {
        let path = self.ini_name(DEFAULT_GAME)?;
        self.game_class_at(&path)
    }

    /// The map's own game type, else `GameInfo` for Entry: retail picks it over the ini default when the URL names no game.
    pub(crate) fn level_game_class(&mut self, level: ObjectId, url: &TravelUrl) -> Option<ClassId> {
        if url.options.iter().filter_map(|option| game_option(option)).any(|path| !path.is_empty()) {
            return None;
        }
        match self.store.get(level, classes::LevelInfo::DefaultGameType) {
            Some(Value::Str(path)) if !path.is_empty() => self.game_class_at(&path),
            _ if crate::is_entry_map(&self.map_name) => self.find_class(ENGINE, GAME_INFO).ok(),
            _ => None,
        }
    }

    fn game_class_at(&mut self, path: &str) -> Option<ClassId> {
        let (package, name) = path.split_once('.')?;
        self.find_class(package, name).ok()
    }

    pub fn set_loader(&mut self, loader: L) {
        self.layouts = p2_script::Layouts::new(loader.clone());
        self.loader = loader;
        self.media.anims.forget_skeletal_meshes();
        self.media.bone_data.parsed = crate::bones::MeshAnimations::default();
    }

    /// The arrived actors in travel order: the pawn when it travelled, then the items spawned for the rest.
    pub(crate) fn arrive(&mut self, pawn: ObjectId) -> Result<Vec<ObjectId>, Error> {
        let travelling = std::mem::take(&mut self.travelling);
        let mut map: FxHashMap<ObjectId, ObjectId> = FxHashMap::default();
        let mut targets = Vec::with_capacity(travelling.len());
        let placement = [self.store.get(pawn, classes::Actor::Location), self.store.get(pawn, classes::Actor::Rotation)];
        for travel in &travelling {
            let actor = if self.class_is_a(travel.class, Kind::Pawn) { Some(pawn) } else { self.spawn(travel.class, Some(pawn), placement.clone())? };
            let Some(actor) = actor else { continue };
            map.insert(travel.old, actor);
            targets.push((actor, travel));
        }
        for &(actor, travel) in &targets {
            let Some(class) = self.store.object(actor).class else { continue };
            for property in &travel.properties {
                let Some(index) = self.store.property_index(class, &property.name) else { continue };
                let field = &self.store.class(class).layout.properties[index];
                let (travels, dim) = (field.flags & CPF_TRAVEL != 0, field.array_dim as usize);
                if !travels || property.element >= dim {
                    continue;
                }
                // As retail, a reference to an actor that did not travel leaves the arrival's own value.
                let value = match property.value {
                    Value::Object(Some(old)) if self.store.is_a(old, Kind::Actor) => match map.get(&old) {
                        Some(&new) => Value::Object(Some(new)),
                        None => continue,
                    },
                    ref other => self.remap(other, &map),
                };
                let value = match self.store.property_at(actor, index) {
                    Some(Value::Array(mut items)) if dim > 1 => {
                        if let Some(item) = items.get_mut(property.element) {
                            *item = value;
                        }
                        Value::Array(items)
                    }
                    _ => value,
                };
                self.store.set_property_at(actor, index, value);
            }
        }
        Ok(targets.into_iter().map(|(actor, _)| actor).collect())
    }

    fn remap(&self, value: &Value, map: &FxHashMap<ObjectId, ObjectId>) -> Value {
        match value {
            &Value::Object(Some(old)) => match map.get(&old) {
                Some(&new) => Value::Object(Some(new)),
                None if self.store.is_a(old, Kind::Actor) => Value::Object(None),
                None => Value::Object(Some(old)),
            },
            Value::Struct(members) => Value::Struct(members.iter().map(|m| self.remap(m, map)).collect()),
            Value::Array(items) => Value::Array(items.iter().map(|i| self.remap(i, map)).collect()),
            other => other.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn travel_keeps_the_level_options() {
        let base = ["Game=GameTypes.GameSinglePlayer", "Mutator=", "Workshop=0", "LOAD", "peer", "Name=Player"].map(String::from);
        let url = TravelUrl::parse("homeatnight#").resolve(&base, ETravelType::Relative);
        assert_eq!(url.text(), "homeatnight?Game=GameTypes.GameSinglePlayer?Mutator=?Workshop=0?Name=Player");
        let url = TravelUrl::parse("suburbs-1#FromHouse?peer?Workshop=1").resolve(&base, ETravelType::Partial);
        assert_eq!(url.options, ["Game=GameTypes.GameSinglePlayer", "Mutator=", "Workshop=1", "Name=Player", "peer"]);
        let url = TravelUrl::parse("startup?Game=Engine.GameInfo").resolve(&base, ETravelType::Absolute);
        assert_eq!(url.options, ["Game=Engine.GameInfo", "Name=Player"]);
    }

    #[test]
    fn game_option_gives_the_class_path_of_a_game_option_only() {
        assert_eq!(game_option("game=GameTypes.AWPGameInfo"), Some("GameTypes.AWPGameInfo"));
        assert_eq!(game_option("Game="), Some(""));
        assert_eq!([game_option("Gam"), game_option("Name=Dude")], [None, None]);
    }

    #[test]
    fn hub_depth_follows_the_travel_options() {
        let depth = |url: &str| TravelUrl::parse(url).hub_stack_level(2, 7);
        assert_eq!([depth("a?load"), depth("a?push"), depth("a?pop"), depth("a?peer"), depth("a")], [7, 3, 1, 2, 0]);
        assert_eq!(TravelUrl::parse("a?pop").hub_stack_level(0, 7), 0);
    }

    #[test]
    fn url_portal_before_options() {
        let url = TravelUrl::parse("suburbs-1#FromHouse?peer?Game=GameTypes.GameSinglePlayer");
        assert_eq!((url.map.as_str(), url.portal.as_str()), ("suburbs-1", "FromHouse"));
        assert_eq!(url.options_text(), "?peer?Game=GameTypes.GameSinglePlayer");
        let url = TravelUrl::parse("intro.fuk?Game=X?Mutator=?Workshop=0#");
        assert_eq!((url.map.as_str(), url.portal.as_str()), ("intro.fuk", ""));
        assert_eq!(url.options, ["Game=X", "Mutator=", "Workshop=0"]);
        assert_eq!(TravelUrl::parse("?Name=Dude#Start").portal, "Start");
    }
}