//! Host order: [`Vm::leave_level`], [`Vm::set_loader`] (a clone of this one, so package ids stay the same),
//! [`Vm::begin_play`], [`Vm::login`], [`Vm::finish_load`].

use std::sync::Arc;

use p2_script::flags::CPF_TRAVEL;
use p2_script::Type;
use rustc_hash::{FxHashMap, FxHashSet};

mod url;

pub use url::{ETravelType, TravelUrl};
pub(crate) use url::{LevelAddress, RESTART, TravelSource, UrlParts, add_option};
use url::{PLAYER_DEFAULTS, game_option, split_protocol};

use crate::config::Port;
use crate::object::Stamp;
use crate::{ClassId, Error, HostCommand, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const DEFAULT_GAME: &str = "Engine.Engine.DefaultGame";
const ENGINE: &str = "Engine";
const GAME_INFO: &str = "GameInfo";
pub(crate) const DISCONNECT: &str = "disconnect";
const PLAYER_CONTROLLER: &str = "PlayerController";
const CORE: &str = "Core";
const ERRORS: &str = "Errors";
const URL_FAILED: &str = "UrlFailed";
const PACKAGE_NOT_FOUND: &str = "PackageNotFound";
const DISCONNECTED: &str = "Disconnected";
const CONNECT_LOST: &str = "ConnectLost";
const MENU_ERROR: &str = "menu:error";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TravelItems {
    #[default]
    Nothing,
    Carried,
    ArrivedWith,
}

impl TravelItems {
    pub(crate) fn for_url(self, url: &str) -> Self {
        if url.strip_prefix('?').is_some_and(|option| option.eq_ignore_ascii_case(RESTART)) { Self::ArrivedWith } else { self }
    }
}

pub(crate) enum PendingLoad {
    New(TravelUrl),
    Begun,
    Save(TravelUrl),
}

impl<L: LoaderRef> Vm<L> {
    /// Finish before creating the first viewport, or after logging an existing viewport back in.
    pub fn finish_load(&mut self) -> Vec<(String, &'static str, Error)> {
        let Some(load) = self.pending_load.take() else { return Vec::new() };
        let mut errors = Vec::new();
        if !matches!(load, PendingLoad::New(_)) {
            let event = crate::states::Event::PostLoadGame;
            errors.extend(self.save_callback_errors(event).map(|(actor, error)| (actor, crate::states::EVENT_NAMES[event as usize], error)));
        }
        if let Err(error) = self.detail_change() {
            errors.push(error);
        }
        // A slot load saves defaults from the temporary URL before restoring the level URL.
        let restoring = matches!(load, PendingLoad::Save(_));
        let url = match load {
            PendingLoad::New(url) | PendingLoad::Save(url) => url,
            PendingLoad::Begun => self.level_url.clone(),
        };
        let game = self.level.and_then(|level| self.store.read_or(level, classes::LevelInfo::Game, None));
        if !crate::is_entry_map(&url.map) && !game.is_some_and(|game| self.store.read_or(game, classes::GameInfo::bIsSingleplayer, false)) {
            for option in &url.options {
                if let Some((key, value)) = option.split_once('=')
                    && PLAYER_DEFAULTS.iter().any(|name| name.eq_ignore_ascii_case(key))
                {
                    self.set_config_string(crate::config::USER, crate::util_natives::DEFAULT_PLAYER_SECTION, key, value);
                }
            }
        }
        self.last_url = if restoring { self.level_url.clone() } else { url };
        errors
    }

    pub(crate) fn queue_travel(&mut self, url: &str, source: TravelSource, items: TravelItems) {
        if matches!(self.host.pending_travel, Some((TravelSource::Server, _))) && matches!(source, TravelSource::Client(_)) {
            return;
        }
        if self.host.pending_travel.take().is_some() {
            self.host.commands.retain(|command| !matches!(command, HostCommand::Travel(_)));
        }
        if !url.is_empty() {
            let source = if matches!(source, TravelSource::Client(ETravelType::Absolute))
                && let Some((protocol, _)) = split_protocol(url.trim_start())
                && !protocol.eq_ignore_ascii_case(&self.url_defaults().protocol)
            {
                TravelSource::Verbatim
            } else {
                source
            };
            self.host.pending_travel = Some((source, items.for_url(url)));
            self.host.commands.push(HostCommand::Travel(url.to_owned()));
        }
    }
}

impl From<bool> for TravelItems {
    fn from(carried: bool) -> Self {
        if carried { Self::Carried } else { Self::Nothing }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TravelActor {
    name: crate::NameId,
    class: ClassId,
    properties: Vec<TravelValue>,
}

#[derive(Debug, Clone)]
struct TravelValue {
    index: usize,
    element: usize,
    data: TravelData,
}

#[derive(Debug, Clone)]
enum TravelData {
    Actor(crate::NameId),
    Direct(Value),
    Text(Arc<str>),
}

fn array_needs_text(ty: &Type, value: &Value) -> bool {
    match (ty, value) {
        (Type::Object | Type::Class, _) => true,
        (Type::Delegate, Value::Delegate { object, function }) => object.is_some() || *function != crate::NameId::NONE,
        (Type::Struct(layout), Value::Struct(members)) => layout.properties.iter().zip(members).any(|(field, member)| {
            !crate::config::ported(field) || array_needs_text(&field.ty, member)
        }),
        (Type::Array(inner), Value::Array(items)) => items.iter().any(|item| array_needs_text(inner, item)),
        (_, Value::Array(items)) => items.iter().any(|item| array_needs_text(ty, item)),
        _ => false,
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn travel_failed(&mut self, error: &str) -> Result<(), Error> {
        let failed = self.localize(ERRORS, URL_FAILED, CORE);
        self.set_progress("", &failed, error)?;
        let Some(player) = self.player() else { return Ok(()) };
        self.event(player, crate::states::Event::ClientTravelFailed, [Value::Str(error.into())])
    }

    pub fn package_not_found_text(&mut self, package: &str) -> String {
        self.localize(ERRORS, PACKAGE_NOT_FOUND, CORE).replacen("%s", package, 1)
    }

    pub(crate) fn disconnected(&mut self) -> Result<(), Error> {
        let (title, text) = (self.localize(ERRORS, DISCONNECTED, ENGINE), self.localize(ERRORS, CONNECT_LOST, ENGINE));
        self.set_progress(MENU_ERROR, &title, &text)
    }

    fn set_progress(&mut self, command: &str, first: &str, second: &str) -> Result<(), Error> {
        let Some(player) = self.player() else { return Ok(()) };
        if !command.is_empty() {
            return self.event(player, crate::states::Event::ProgressCommand, [command, first, second].map(|text| Value::Str(text.into())));
        }
        let white = Value::Struct(vec![Value::Byte(u8::MAX); 4]);
        for (line, text) in [first, second].into_iter().enumerate() {
            self.event(player, crate::states::Event::SetProgressMessage, [Value::Int(line as i32), Value::Str(text.into()), white.clone()])?;
        }
        let time_out = self.find_class(ENGINE, PLAYER_CONTROLLER).ok().and_then(|class| self.store.default_value(class, classes::PlayerController::ProgressTimeOut));
        let time_out = match time_out {
            Some(Value::Float(seconds)) => seconds,
            _ => 0.0,
        };
        self.event(player, crate::states::Event::SetProgressTime, [Value::Float(time_out)])
    }

    pub fn leave_level(&mut self, url: &str) -> Result<(), Error> {
        if TravelUrl::parse(url).loads_save() {
            self.each_live_actor(crate::states::Event::PreLoadGame)?;
        }
        let pawn = self.player().and_then(|player| self.store.read_or(player, classes::Controller::Pawn, None));
        match (std::mem::take(&mut self.travel_items), pawn) {
            (TravelItems::Nothing, _) => self.travelling = Vec::new(),
            (TravelItems::ArrivedWith, _) | (TravelItems::Carried, None) => {}
            (TravelItems::Carried, Some(pawn)) => {
                self.travelling = Vec::new();
                let mut chain = vec![pawn];
                let mut next = self.store.read_or(pawn, classes::Actor::Inventory, None);
                while let Some(item) = next.filter(|item| !chain.contains(item)) {
                    chain.push(item);
                    next = self.store.read_or(item, classes::Actor::Inventory, None);
                }
                chain.retain(|&a| self.store.read_or(a, classes::Actor::bTravel, false));
                for actor in chain {
                    let Some(class) = self.store.object(actor).class else { continue };
                    let class_ref = self.store.class(class);
                    let layout = &class_ref.layout;
                    let mut properties = Vec::new();
                    for (index, field) in layout.properties.iter().enumerate().filter(|(_, f)| f.flags & CPF_TRAVEL != 0) {
                        let (Some(value), Some(slot)) = (self.store.property_at(actor, index), self.store.memory.get(class_ref.mem).fields.get(index)) else { continue };
                        let default = self.store.memory.read_field(slot, &class_ref.defaults);
                        let mut differs = |element: usize, value: Value, default: Value| {
                            if value == default {
                                return;
                            }
                            // Struct members matching the departure defaults must stay absent even after a restart.
                            let data = if let Value::Object(object) = &value && layout.object_class(index).is_some_and(|c| c.travel_actor) {
                                TravelData::Actor(object.map_or(crate::NameId::NONE, |id| self.store.object(id).name))
                            } else if matches!(field.ty, Type::Struct(_) | Type::Object | Type::Class)
                                || matches!(&default, Value::Array(items) if !items.is_empty() || array_needs_text(&field.ty, &value))
                            {
                                TravelData::Text(self.item_text(&field.ty, layout.enum_names(index), &value, Port::Plain, Some(&default)).into())
                            } else {
                                TravelData::Direct(value)
                            };
                            properties.push(TravelValue { index, element, data });
                        };
                        match (value, default) {
                            (Value::Array(items), Value::Array(defaults)) if field.array_dim > 1 => {
                                for (element, (item, default)) in items.into_iter().zip(defaults).enumerate() {
                                    differs(element, item, default);
                                }
                            }
                            (value, default) => differs(0, value, default),
                        }
                    }
                    self.travelling.push(TravelActor { name: self.store.object(actor).name, class, properties });
                }
            }
        }
        if crate::is_entry_map(&TravelUrl::parse(url).map) {
            self.release_entry();
        }
        let map_prefix = format!("{}.", self.level_url.map.to_ascii_lowercase());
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
        self.script.lookups.object_const_generation = self.script.lookups.object_const_generation.wrapping_add(1);
        self.script.lookups.class_objects.clear();
        self.store.actor_ids.clear();
        self.store.dynamic_ids.clear();
        self.script.states.forget(&gone);
        self.actor_fx.forget(&gone);
        self.media.anims.forget(&gone);
        self.host.logs.retain(|actor, _| !gone.contains(actor));
        self.host.links.forget(&gone);
        self.host.web.forget(&gone);
        self.karma = self.karma.for_next_level();
        self.injuries = crate::injuries::Injuries::default();
        self.left_hub_stack_level = self.level.map_or(0, |level| self.store.read_or(level, classes::LevelInfo::HubStackLevel, 0));
        self.level = None;
        self.nav_graph = None;
        self.media.subtitle_sounds = crate::util_natives::SubtitleSounds::default();
        self.world = crate::world::World::default();
        self.hash = crate::hash::CollisionHash::default();
        self.host.commands.retain(|command| !matches!(command, HostCommand::Projector(_) | HostCommand::Particle(_)));
        self.host.input.forget_player();
        Ok(())
    }

    pub fn url_game_class(&mut self, url: &str) -> Option<ClassId> {
        let path = url.rsplit(['?', '#']).find_map(game_option)?;
        self.static_load_class(path)
    }

    pub fn default_game_class(&mut self) -> Option<ClassId> {
        let path = self.ini_name(DEFAULT_GAME)?;
        self.static_load_class(&path)
    }

    pub(crate) fn level_game_class(&mut self, level: ObjectId, url: &TravelUrl) -> Option<ClassId> {
        if url.options.iter().filter_map(|option| game_option(option)).any(|path| !path.is_empty()) {
            return None;
        }
        match self.store.get(level, classes::LevelInfo::DefaultGameType) {
            Some(Value::Str(path)) if !path.is_empty() => self.static_load_class(&path),
            _ if crate::is_entry_map(&self.level_url.map) => self.find_class(ENGINE, GAME_INFO).ok(),
            _ => None,
        }
    }

    pub fn set_loader(&mut self, loader: L) {
        self.layouts = p2_script::Layouts::new(loader.clone());
        self.loader = loader;
        self.media.anims.forget_skeletal_meshes();
        self.media.bone_data.parsed = crate::bones::MeshAnimations::default();
        self.diagnostics.failed_imports.clear();
    }

    pub(crate) fn arrive(&mut self, player: ObjectId) -> Result<Vec<ObjectId>, Error> {
        let mut map = FxHashMap::default();
        let mut targets = Vec::with_capacity(self.travelling.len());
        for i in 0..self.travelling.len() {
            let Some(pawn) = self.store.read_or(player, classes::Controller::Pawn, None) else { break };
            let TravelActor { name, class, .. } = self.travelling[i];
            let actor = if self.class_is_a(class, Kind::Pawn) {
                pawn
            } else {
                let placement = [self.store.get(pawn, classes::Actor::Location), self.store.get(pawn, classes::Actor::Rotation)];
                let Some(item) = self.spawn(class, Some(pawn), placement)? else { continue };
                item
            };
            map.entry(name).or_insert(actor);
            targets.push((actor, i));
        }
        for &(actor, i) in &targets {
            let Some(class) = self.store.object(actor).class else { continue };
            let source = self.travelling[i].class;
            for j in 0..self.travelling[i].properties.len() {
                let TravelValue { index: slot, element, ref data } = self.travelling[i].properties[j];
                let layout = &self.store.class(source).layout;
                let original = &layout.properties[slot];
                let Some(index) = self.store.property_index(class, &original.name) else { continue };
                let field = &self.store.class(class).layout.properties[index];
                let dim = field.array_dim as usize;
                if field.flags & CPF_TRAVEL == 0 || element >= dim || matches!(field.ty, Type::Delegate) {
                    continue;
                }
                let actor_ref = self.store.class(class).layout.object_class(index).is_some_and(|c| c.travel_actor);
                let text = || -> Arc<str> {
                    match data {
                        TravelData::Actor(name) => self.store.name(*name).into(),
                        TravelData::Text(text) => Arc::clone(text),
                        TravelData::Direct(value) => self.item_text(&original.ty, layout.enum_names(slot), value, Port::Plain, None).into(),
                    }
                };
                let value = match data {
                    TravelData::Direct(value) if source == class => value.clone(),
                    _ if actor_ref => {
                        let name = match data {
                            TravelData::Actor(name) | TravelData::Direct(Value::Name(name)) => Some(*name),
                            _ => crate::lower_lookup(&self.store.name_ids, &text()),
                        };
                        let Some(&new) = name.and_then(|name| map.get(&name)) else { continue };
                        Value::Object(Some(new))
                    }
                    _ => {
                        self.import_element_text(actor, class, index, element, &text());
                        continue;
                    }
                };
                if dim > 1 {
                    let name = Arc::clone(&original.name);
                    self.store.set_element(actor, &*name, element, value);
                    continue;
                }
                self.store.set_property_at(actor, index, value);
            }
        }
        Ok(targets.into_iter().map(|(actor, _)| actor).collect())
    }
}

#[cfg(test)]
mod acceptance;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bare_restart_url_gives_back_what_the_level_arrived_with() {
        assert_eq!([TravelItems::Nothing.for_url("?Restart"), TravelItems::from(true).for_url("?RESTART")], [TravelItems::ArrivedWith; 2]);
        assert_eq!(TravelItems::from(true).for_url("suburbs-2?restart"), TravelItems::Carried);
        assert_eq!([TravelItems::Nothing.for_url("?restart?peer"), TravelItems::from(false).for_url("restart")], [TravelItems::Nothing; 2]);
    }

    #[test]
    fn a_restart_or_a_carry_without_a_pawn_keeps_the_arrival_records() {
        let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let name = vm.intern("Carried");
        vm.travelling = vec![TravelActor { name, class: ClassId(0), properties: Vec::new() }];
        for items in [TravelItems::ArrivedWith, TravelItems::Carried] {
            vm.travel_items = items;
            vm.leave_level("Suburbs-1").unwrap();
            assert_eq!(vm.travelling.iter().map(|travel| travel.name).collect::<Vec<_>>(), [name]);
        }
        vm.leave_level("Suburbs-1").unwrap();
        assert!(vm.travelling.is_empty());
    }

    #[test]
    fn a_failed_travel_fills_the_progress_lines_then_tells_the_player_and_a_disconnect_sends_its_command() {
        use p2_script::flags::CPF_PARM;
        use p2_test_package::token::Token;
        use p2_test_package::{PackageBuilder, PropertyType, Script};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("PlayerController", None);
        let last_line = package.int_property(class, "LastLine", 0);
        let time_out = package.property(class, "TimeOut", PropertyType::Float, 0);
        let (failed, commands) = (package.int_property(class, "Failed", 0), package.int_property(class, "Commands", 0));
        for (event, kept, ty) in [("SetProgressMessage", last_line, PropertyType::Int), ("SetProgressTime", time_out, PropertyType::Float)] {
            let function = package.function(class, event, 0);
            let parameter = package.property(function, "Value", ty, CPF_PARM);
            package.script(function, Script::new().token(Token::Let).token(Token::InstanceVariable).object(kept).token(Token::LocalVariable).object(parameter).token(Token::Return).token(Token::Nothing));
        }
        for (event, flag) in [("ClientTravelFailed", failed), ("ProgressCommand", commands)] {
            let function = package.function(class, event, 0);
            package.script(function, Script::new().token(Token::Let).token(Token::InstanceVariable).object(flag).token(Token::IntConst).int(1).token(Token::Return).token(Token::Nothing));
        }
        let dir = package.write_to_temp("travel-failed").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "PlayerController").unwrap();
        let player = vm.new_object(class, None);
        vm.store.set(player, "TimeOut", Value::Float(-1.0));
        vm.set_player(player).unwrap();
        vm.travel_failed("Nope.fuk not found").unwrap();
        let read = |vm: &Vm<Arc<p2_package::Loader>>, name: &str| vm.store.get(player, name);
        assert_eq!([read(&vm, "LastLine"), read(&vm, "TimeOut"), read(&vm, "Failed"), read(&vm, "Commands")], [Some(Value::Int(1)), Some(Value::Float(0.0)), Some(Value::Int(1)), Some(Value::Int(0))]);
        vm.disconnected().unwrap();
        assert_eq!(read(&vm, "Commands"), Some(Value::Int(1)));
    }

    #[test]
    fn a_package_no_search_path_holds_reads_as_retails_error() {
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        package.class("Actor", None);
        let dir = package.write_to_temp("package-not-found").unwrap();
        std::fs::write(dir.join("Core.int"), "[Errors]\nPackageNotFound=Can't find file for package '%s'\n").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        assert_eq!(vm.package_not_found_text("Extras"), "Can't find file for package 'Extras'");
    }
}
