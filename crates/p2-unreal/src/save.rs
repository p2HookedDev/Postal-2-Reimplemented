use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::object::Stamp;
use crate::states::Latent;
use crate::memory::{self, Mem, Shape};
use crate::objects::TRANSIENT;
use crate::{ClassId, Error, HostCommand, Kind, LoaderRef, NameId, ObjectId, Value, Vm};
use p2_script::flags::CPF_TRANSIENT;
use crate::classes;

const MAGIC: &[u8; 8] = b"P2RSAVE\0";
const VERSION: u32 = 4;
const DELETED: &str = "Deleted";
mod version3;

pub fn save_file_name(slot: i32) -> String {
    format!("Save{slot}.p2save")
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("not a save game")]
    BadMagic,
    #[error("save game version {0} (this build reads 3 and {VERSION})")]
    Version(u32),
    #[error("save game data is not valid: {0}")]
    Data(#[from] postcard::Error),
}

/// `map` stays the first field: [`save_map`] reads only it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveGame<Frame = SavedState> {
    pub map: String,
    pub options: Vec<String>,
    names: Vec<String>,
    externals: Vec<(String, String)>,
    objects: Vec<SavedObject<Frame>>,
}

/// Object words in `mem` hold 0 for `None`, saved objects from 1, then externals; name words index the names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SavedObject<Frame> {
    path: String,
    class: String,
    mem: Mem,
    state: Option<Frame>,
    probes_disabled: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedState {
    position: Position,
    latent: Latent<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Position {
    state: (String, u32),
    name: u32,
    code_state: (String, u32),
    code: Option<u32>,
}

pub fn save_map(data: &[u8]) -> Result<String, SaveError> {
    Ok(postcard::take_from_bytes::<String>(body(data)?.1)?.0)
}

fn body(data: &[u8]) -> Result<(u32, &[u8]), SaveError> {
    let rest = data.strip_prefix(MAGIC).ok_or(SaveError::BadMagic)?;
    let (version, body) = rest.split_first_chunk::<4>().ok_or(SaveError::BadMagic)?;
    match u32::from_le_bytes(*version) {
        version @ (3 | VERSION) => Ok((version, body)),
        other => Err(SaveError::Version(other)),
    }
}

impl SaveGame {
    pub fn encode(&self) -> Result<Vec<u8>, SaveError> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        Ok(postcard::to_extend(self, bytes)?)
    }

    pub fn decode(data: &[u8]) -> Result<Self, SaveError> {
        let (version, bytes) = body(data)?;
        if version == 3 {
            return version3::decode(bytes);
        }
        Ok(postcard::from_bytes(bytes)?)
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn set_save_dir(&mut self, dir: std::path::PathBuf) {
        self.host.save_dir = Some(dir);
    }

    pub(crate) fn save_exists(&self, slot: i32) -> bool {
        self.host.saved_slots.contains(&slot) || self.host.save_dir.as_ref().is_some_and(|dir| dir.join(save_file_name(slot)).is_file())
    }

    /// Retail erases the slot's file; ours moves it to `Deleted` in the save folder so it is recoverable.
    pub(crate) fn delete_save(&mut self, slot: i32) -> bool {
        let Some(dir) = &self.host.save_dir else { return false };
        let name = save_file_name(slot);
        let source = dir.join(&name);
        let deleted = dir.join(DELETED);
        if !source.symlink_metadata().is_ok_and(|m| m.is_file()) || std::fs::create_dir_all(&deleted).is_err() {
            return false;
        }
        // Reserve a fresh name because rename can replace a previous recovery copy.
        let mut target = deleted.join(&name);
        for n in 1_u64.. {
            match std::fs::File::create_new(&target) {
                Ok(_) => break,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => target = deleted.join(format!("{n}-{name}")),
                Err(_) => return false,
            }
        }
        if std::fs::rename(source, &target).is_err() {
            let _ = std::fs::remove_file(target);
            return false;
        }
        self.host.saved_slots.remove(&slot);
        true
    }

    pub(crate) fn file_time_text(&self, name: &str) -> String {
        let slot = name.get(..4).filter(|prefix| prefix.eq_ignore_ascii_case("save")).and_then(|_| name[4..].rsplit_once('.')).and_then(|(slot, _)| slot.parse().ok());
        let name = slot.map_or_else(|| name.to_owned(), save_file_name);
        let Some(dir) = &self.host.save_dir else { return String::new() };
        let Ok(modified) = std::fs::metadata(dir.join(name)).and_then(|file| file.modified()) else { return String::new() };
        chrono::DateTime::<chrono::Local>::from(modified).format("%Y-%m-%d : %H:%M").to_string()
    }

    pub(crate) fn save_game(&mut self, slot: i32) -> Result<bool, Error> {
        if self.level.is_none() {
            return Ok(false);
        }
        self.each_live_actor(crate::states::Event::PreSaveGame)?;
        let save = self.snapshot();
        self.each_live_actor(crate::states::Event::PostSaveGame)?;
        self.host.saved_slots.insert(slot);
        self.host.commands.push(HostCommand::SaveGame { slot, save: Box::new(save) });
        Ok(true)
    }

    pub(crate) fn each_live_actor(&mut self, event: crate::states::Event) -> Result<(), Error> {
        match self.save_callback_errors(event).next() {
            Some((_, error)) => Err(error),
            None => Ok(()),
        }
    }

    pub(crate) fn save_callback_errors(&mut self, event: crate::states::Event) -> impl Iterator<Item = (String, Error)> + '_ {
        use std::ops::Bound::{Excluded, Unbounded};
        let mut start = Unbounded;
        std::iter::from_fn(move || loop {
            // Callbacks can append actors to this pass or destroy a later receiver.
            let actor = *self.store.actor_ids.range((start, Unbounded)).next()?;
            start = Excluded(actor);
            if let Err(error) = self.event(actor, event, []) {
                return Some((self.store.object(actor).path.clone(), error));
            }
        })
    }

    fn snapshot_memory(&self, object: ObjectId, class: ClassId) -> Mem {
        let class = self.store.class(class);
        let source = self.store.object(object).mem();
        let properties = &class.layout.properties;
        if !properties.iter().any(|field| field.flags & CPF_TRANSIENT != 0) {
            return source.clone();
        }
        let mut mem = self.store.memory.zero(class.mem);
        for (property, field) in properties.iter().zip(&self.store.memory.get(class.mem).fields) {
            if property.flags & CPF_TRANSIENT == 0 {
                copy_property(field, source, &mut mem);
            }
        }
        mem
    }

    pub fn is_transient_object(&self, object: ObjectId) -> bool {
        let object = self.store.object(object);
        object.path.starts_with(TRANSIENT) && object.class.is_some_and(|class| !self.store.class(class).is_actor())
    }

    fn object_refs(&mut self, object: ObjectId, out: &mut Vec<ObjectId>) {
        let Some(class) = self.store.object(object).class else { return };
        let layout = self.store.class(class).mem;
        if let Some((memory, mem)) = self.store.mem_mut(object, Stamp::Drawn) {
            push_refs(memory, layout, mem, out);
        }
    }

    fn kept_transient(&mut self) -> FxHashSet<ObjectId> {
        let roots = [self.host.client.master, self.host.client.viewport, self.media.canvas.object];
        let mut stack: Vec<ObjectId> = roots.into_iter().flatten().collect();
        for class in &mut self.store.classes {
            push_refs(&self.store.memory, class.mem, &mut class.defaults, &mut stack);
        }
        let mut kept = FxHashSet::default();
        while let Some(object) = stack.pop() {
            if self.is_transient_object(object) && kept.insert(object) {
                self.object_refs(object, &mut stack);
            }
        }
        kept
    }

    fn snapshot(&mut self) -> SaveGame {
        let map_prefix = format!("{}.", self.level_url.map);
        let mut saved: Vec<ObjectId> = self
            .object_ids()
            .filter(|&o| {
                let object = self.store.object(o);
                match object.class {
                    Some(class) if self.store.class(class).is_actor() => self.store.actor_ids.contains(&o) && !self.store.is_deleted(o),
                    Some(_) => object.path.get(..map_prefix.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(&map_prefix)),
                    None => false,
                }
            })
            .collect();
        let mut index: FxHashMap<ObjectId, u32> = saved.iter().enumerate().map(|(i, &o)| (o, i as u32)).collect();
        let kept = self.kept_transient();
        let mut objects = Vec::with_capacity(saved.len());
        let mut refs = Vec::new();
        let mut next = 0;
        while let Some(&o) = saved.get(next) {
            next += 1;
            let Some(class) = self.store.object(o).class else { continue };
            let mut mem = self.snapshot_memory(o, class);
            refs.clear();
            push_refs(&self.store.memory, self.store.class(class).mem, &mut mem, &mut refs);
            objects.push(SavedObject {
                path: self.store.object(o).path.clone(),
                class: self.full_class_name(class),
                mem,
                state: None,
                probes_disabled: self.script.states.probes_disabled(o),
            });
            for &found in &refs {
                if !index.contains_key(&found) && !kept.contains(&found) && self.is_transient_object(found) {
                    index.insert(found, saved.len() as u32);
                    saved.push(found);
                }
            }
        }
        let mut names: Vec<String> = Vec::new();
        let mut name_index: FxHashMap<NameId, u32> = FxHashMap::default();
        let mut externals: Vec<(String, String)> = Vec::new();
        let mut external_index: FxHashMap<ObjectId, u32> = FxHashMap::default();
        let count = saved.len() as u32;
        let mut name_of = |vm: &Self, name: NameId| {
            *name_index.entry(name).or_insert_with(|| {
                names.push(vm.store.name(name).to_owned());
                names.len() as u32 - 1
            })
        };
        let mut reference = |vm: &Self, object: Option<ObjectId>| -> u32 {
            let Some(object) = object else { return 0 };
            if let Some(&i) = index.get(&object) {
                return i + 1;
            }
            let found = vm.store.object(object);
            if found.path.starts_with(TRANSIENT) || found.class.is_some_and(|class| vm.store.class(class).is_actor()) {
                return 0;
            }
            count
                + 1
                + *external_index.entry(object).or_insert_with(|| {
                    externals.push((found.path.clone(), vm.store.name(found.class_name).to_owned()));
                    externals.len() as u32 - 1
                })
        };
        for (&o, object) in saved.iter().zip(&mut objects) {
            let Some(class) = self.store.object(o).class else { continue };
            self.store.memory.visit_refs(self.store.class(class).mem, &mut object.mem, &mut |shape, word| {
                *word = match shape {
                    Shape::Object => reference(self, memory::object(*word)),
                    _ => name_of(self, NameId(*word)),
                };
            });
            let package = |vm: &Self, (id, export): (p2_package::PackageId, usize)| (vm.loader.package(id).name.clone(), export as u32);
            let action = self.script.states.latent(o);
            let (state, name, code_state, code) = match self.script.states.of(o) {
                Some(s) => (s.state, s.name, s.code_state, s.code),
                None if action == Latent::Idle => continue,
                None => {
                    let owner = self.store.class(class);
                    let node = (owner.package, owner.export);
                    (node, NameId::NONE, node, None)
                }
            };
            object.state = Some(SavedState {
                position: Position {
                    state: package(self, state),
                    name: name_of(self, name),
                    code_state: package(self, code_state),
                    code: code.map(|code| code as u32),
                },
                latent: self.live_latent(o, action).map_actor(|actor| Some(reference(self, Some(actor)))),
            });
        }
        SaveGame { map: self.level_url.map.clone(), options: self.level_url.options.clone(), names, externals, objects }
    }

    pub fn restore(&mut self, map: p2_package::PackageId, save: &SaveGame) -> Result<(), Error> {
        let map_actors = self.load_level(map)?;
        let level = self.level.ok_or_else(|| Error::Unsupported("map without a LevelInfo".to_owned()))?;
        crate::natives::update_time(self, level);
        self.travelling = Default::default();
        let map_prefix = format!("{}.", self.level_url.map.to_ascii_lowercase());
        let names: Vec<NameId> = save.names.iter().map(|name| self.intern(name)).collect();
        let mut ids: Vec<Option<ObjectId>> = Vec::with_capacity(save.objects.len());
        for saved in &save.objects {
            let class = saved.class.split_once('.').and_then(|(package, name)| self.find_class(package, name).ok());
            let Some(class) = class else {
                self.diagnostics.log.push(format!("Load: class {} of {} not found", saved.class, saved.path));
                ids.push(None);
                continue;
            };
            let key = saved.path.to_ascii_lowercase();
            let existing = key
                .starts_with(&map_prefix)
                .then(|| self.store.object_ids.get(&key).copied())
                .flatten()
                .filter(|&o| self.store.object(o).class == Some(class));
            ids.push(Some(existing.unwrap_or_else(|| {
                let name = saved.path.rsplit('.').next().unwrap_or(&saved.path);
                let free = !self.store.object_ids.contains_key(&format!("{TRANSIENT}{name}").to_ascii_lowercase());
                self.new_object(class, free.then_some(name))
            })));
        }
        let externals: Vec<ObjectId> = save.externals.iter().map(|(path, class)| self.stub(path, class)).collect();
        let reference = |word: u32| -> u32 {
            let object = match (word as usize).checked_sub(1) {
                None => None,
                Some(i) if i < ids.len() => ids[i],
                Some(i) => externals.get(i - ids.len()).copied(),
            };
            memory::object_word(object)
        };
        let name = |word: u32| names.get(word as usize).copied().unwrap_or(NameId::NONE);
        for (saved, &id) in save.objects.iter().zip(&ids) {
            let Some(id) = id else { continue };
            let Some(class) = self.store.object(id).class else { continue };
            let defaults = &self.store.class(class).defaults;
            let layout = self.store.class(class).mem;
            if saved.mem.words.len() != defaults.words.len() || saved.mem.heap.len() != defaults.heap.len() || !self.store.memory.arrays_fit(layout, &saved.mem) {
                self.diagnostics.log.push(format!("Load: {} does not match its class {}, skipped", saved.path, saved.class));
                continue;
            }
            let mut mem = saved.mem.clone();
            self.store.memory.visit_refs(self.store.class(class).mem, &mut mem, &mut |shape, word| {
                *word = match shape {
                    Shape::Object => reference(*word),
                    _ => name(*word).0,
                };
            });
            let properties = &self.store.class(class).layout.properties;
            for (property, field) in properties.iter().zip(&self.store.memory.get(layout).fields) {
                if property.flags & CPF_TRANSIENT != 0 {
                    copy_property(field, defaults, &mut mem);
                }
            }
            if let Some((_, slot)) = self.store.mem_mut(id, Stamp::Drawn) {
                *slot = mem;
            }
            if self.store.is_a(id, Kind::SceneManager) {
                self.construct_scene_manager(id);
            }
            if saved.state.is_some() || saved.probes_disabled != 0 {
                self.init_execution(id);
                self.script.states.fresh.remove(&id);
            }
            if let Some(state) = &saved.state {
                self.restore_state(id, class, state, &reference, &name);
            }
            if saved.probes_disabled != 0 {
                self.script.states.set_probes_disabled(id, saved.probes_disabled);
            }
            if self.store.is_a(id, Kind::PlayerController) && self.store.read_or(id, classes::PlayerController::ShowFlags, 0) == 0 {
                self.store.set(id, classes::PlayerController::ShowFlags, Value::Int(crate::show::PLAYER_SHOW_FLAGS.cast_signed()));
            }
            if self.store.is_a(id, Kind::PlayerController) && self.store.read_or(id, classes::PlayerController::RendMap, 0) == 0 {
                self.store.set(id, classes::PlayerController::RendMap, Value::Int(crate::show::PLAYER_REND_MAP));
            }
        }
        let restored: FxHashSet<ObjectId> = ids.iter().flatten().copied().collect();
        for actor in map_actors {
            if !restored.contains(&actor) {
                self.store.set(actor, classes::Actor::bDeleteMe, Value::Bool(true));
                self.store.actor_ids.remove(&actor);
                self.store.dynamic_ids.removed(actor);
            }
        }
        self.restore_level_time(level);
        self.store.dynamic_ids.forget_linked_statics();
        self.level_url.options.clone_from(&save.options);
        self.media.subtitle_sounds = crate::util_natives::SubtitleSounds::default();
        if !self.level_url.options.iter().any(|option| option.to_ascii_lowercase().starts_with("game="))
            && let Some(game) = self.level.and_then(|level| self.store.read_or(level, classes::LevelInfo::Game, None))
            && let Some(class) = self.store.object(game).class
        {
            let option = format!("Game={}", self.full_class_name(class));
            self.level_url.options.push(option);
        }
        self.level_url.portal.clear();
        self.level_address = Some(self.parse_level_address(""));
        let load = crate::TravelUrl::parse("?load").resolve(&self.last_url.options, crate::ETravelType::Partial);
        self.pending_load = Some(crate::travel::PendingLoad::Save(load));
        Ok(())
    }

    fn restore_state(&mut self, object: ObjectId, class: ClassId, saved: &SavedState, reference: &impl Fn(u32) -> u32, name: &impl Fn(u32) -> NameId) {
        let export = |vm: &Self, (package, export): &(String, u32)| {
            let (id, export) = (vm.loader.loaded_id(package)?, *export as usize);
            (export < vm.loader.package(id).package.exports.len()).then_some((id, export))
        };
        let (Some(state), Some(code_state)) = (export(self, &saved.position.state), export(self, &saved.position.code_state)) else {
            self.diagnostics.log.push(format!("Load: state of {} not found", self.store.object(object).path));
            return;
        };
        let owner = self.store.class(class);
        let state_name = name(saved.position.name);
        let entry = if state == (owner.package, owner.export) && code_state == state && saved.position.code.is_none() && state_name == NameId::NONE {
            None
        } else {
            let mut entry = match self.state_entry(class, state, state_name) {
                Ok(entry) => entry,
                Err(error) => {
                    self.diagnostics.log.push(format!("Load: state of {} skipped: {error}", self.store.object(object).path));
                    return;
                }
            };
            entry.code_state = code_state;
            entry.code = saved.position.code.map(|code| code as usize);
            Some(entry)
        };
        let action = saved.latent.map_actor(|actor| memory::object(reference(actor)));
        // Older snapshots stored the wait without mirroring its value to the actor.
        let timer = match action {
            Latent::Sleep(seconds) => Some((object, seconds)),
            Latent::Animation(waiter, channel) => Some((waiter, channel as f32)),
            _ => None,
        };
        if let Some((actor, value)) = timer {
            self.store.set_undrawn(actor, classes::Actor::LatentFloat, Value::Float(value));
        }
        self.script.states.select(object, entry, action);
    }
}

fn copy_property(field: &memory::Field, source: &Mem, target: &mut Mem) {
    let span = crate::object::Span::of(field);
    let words = span.word as usize..(span.word + span.words) as usize;
    let heap = span.heap as usize..(span.heap + span.heaps) as usize;
    target.words[words.clone()].copy_from_slice(&source.words[words]);
    target.heap[heap.clone()].clone_from_slice(&source.heap[heap]);
}

fn push_refs(layouts: &memory::MemLayouts, layout: memory::LayoutId, mem: &mut Mem, out: &mut Vec<ObjectId>) {
    layouts.visit_refs(layout, mem, &mut |shape, word| {
        if shape == Shape::Object
            && let Some(found) = memory::object(*word)
        {
            out.push(found);
        }
    });
}

#[cfg(test)]
pub(crate) mod callbacks;

#[cfg(test)]
mod graph;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_move::LatentMove;
    use crate::memory::{Array, Heap};

    fn sample() -> SaveGame {
        let mem = Mem {
            words: vec![1, 0, 3, 0x3f80_0000],
            heap: vec![
                Heap::Str("Hello, \"world\"".into()),
                Heap::Array(Array { len: 2, mem: Mem { words: vec![2, 1], heap: vec![Heap::Str(String::new().into())] } }),
            ],
        };
        let state = SavedState {
            position: Position {
                state: ("Postal2Game".to_owned(), 12),
                name: 1,
                code_state: ("Engine".to_owned(), 7),
                code: Some(4),
            },
            latent: Latent::Sleep(0.5),
        };
        SaveGame {
            map: "Suburbs-3".to_owned(),
            options: vec!["Game=GameTypes.GameSinglePlayer".to_owned()],
            names: vec!["None".to_owned(), "Walking".to_owned()],
            externals: vec![("Engine.Actor".to_owned(), "Class".to_owned())],
            objects: vec![
                SavedObject { path: "Suburbs-3.Pawn3".to_owned(), class: "Postal2Game.P2Pawn".to_owned(), mem, state: Some(state), probes_disabled: 1 << 40 },
                SavedObject { path: "Transient.Foo0".to_owned(), class: "Engine.Foo".to_owned(), mem: Mem::default(), state: None, probes_disabled: 0 },
            ],
        }
    }

    #[test]
    fn round_trips() {
        let mut save = sample();
        let actions = [
            Latent::Idle, Latent::Sleep(0.0), Latent::Animation(1, -2),
            Latent::Interpolation(2), Latent::Move(LatentMove::FinishRotation),
        ];
        for (index, action) in actions.into_iter().enumerate() {
            assert_eq!(postcard::to_extend(&action, Vec::new()).unwrap()[0], index as u8);
            save.objects[0].state.as_mut().unwrap().latent = action;
            let bytes = save.encode().unwrap();
            assert_eq!(body(&bytes).unwrap().0, 4);
            assert_eq!(SaveGame::decode(&bytes).unwrap(), save);
            assert_eq!(save_map(&bytes).unwrap(), "Suburbs-3");
        }
    }

    #[test]
    fn refuses_bad_files() {
        let bytes = sample().encode().unwrap();
        assert!(matches!(SaveGame::decode(b"nonsense"), Err(SaveError::BadMagic)));
        let mut other = bytes.clone();
        other[MAGIC.len()] = 99;
        assert!(matches!(SaveGame::decode(&other), Err(SaveError::Version(99))));
        for cut in [MAGIC.len() + 4, bytes.len() / 2, bytes.len() - 1] {
            assert!(SaveGame::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut huge = bytes[..MAGIC.len() + 4].to_vec();
        huge.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x0f]);
        assert!(matches!(SaveGame::decode(&huge), Err(SaveError::Data(_))));
    }

    #[test]
    fn refuses_old_versions() {
        let mut old = MAGIC.to_vec();
        old.extend_from_slice(&2u32.to_le_bytes());
        old.extend_from_slice(&9u32.to_le_bytes());
        old.extend_from_slice(b"Suburbs-3");
        assert!(matches!(SaveGame::decode(&old), Err(SaveError::Version(2))));
        assert!(matches!(save_map(&old), Err(SaveError::Version(2))));
    }

    #[test]
    fn console_commands() {
        let empty = std::env::temp_dir();
        let loader = p2_package::Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let command = |vm: &mut Vm<&p2_package::Loader>, text: &str| match vm.call_native("ConsoleCommand", None, &mut [Value::Str(text.into())]) {
            Ok(Some(Value::Str(answer))) => answer,
            other => panic!("{text}: {other:?}"),
        };
        assert_eq!(command(&mut vm, "SaveGame 3"), "0".into());
        let dir = crate::test_dir::TestDir::new("save-test");
        std::fs::write(dir.join(save_file_name(7)), sample().encode().unwrap()).unwrap();
        vm.set_save_dir(dir.to_path_buf());
        assert_eq!(command(&mut vm, "CHECKSAVEGAME 7"), "1".into());
        assert_eq!(command(&mut vm, "CHECKSAVEGAME 8"), "0".into());
        assert_eq!(command(&mut vm, "checksavegame nonsense"), "0".into());
        assert!(command(&mut vm, "GETGMTIME").parse::<u64>().unwrap() > 1_700_000_000);
        assert!(vm.delete_save(7));
        assert_eq!(command(&mut vm, "CHECKSAVEGAME 7"), "0".into());
        assert!(dir.join(DELETED).join(save_file_name(7)).is_file());
        assert!(!vm.delete_save(7));
    }

    #[test]
    fn delete_save_keeps_each_reused_slot_and_rejects_nonfiles() {
        let root = crate::test_dir::TestDir::new("delete-slot");
        let loader = p2_package::Loader::new(&root, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let slot = 7;
        let delete = |vm: &mut Vm<_>| vm.call_native("DeleteSave", None, &mut [Value::Int(slot)]).unwrap();
        let missing = Some(Value::Bool(false));
        assert_eq!(delete(&mut vm), missing);
        vm.set_save_dir(root.to_path_buf());
        let source = root.join(save_file_name(slot));
        let deleted = root.join(DELETED);
        let retail = root.join("Save7.usa");
        std::fs::write(&retail, b"original").unwrap();
        assert_eq!(delete(&mut vm), missing);
        assert!(!deleted.exists());
        vm.host.saved_slots.insert(slot);
        std::fs::write(&source, b"first").unwrap();
        std::fs::write(&deleted, b"blocked").unwrap();
        assert_eq!(delete(&mut vm), missing);
        assert!(vm.host.saved_slots.contains(&slot));
        assert_eq!(std::fs::read(&source).unwrap(), b"first");
        std::fs::remove_file(&deleted).unwrap();
        for bytes in [b"first".as_slice(), b"second", b"third"] {
            std::fs::write(&source, bytes).unwrap();
            assert_eq!(delete(&mut vm), Some(Value::Bool(true)));
            assert!(!vm.save_exists(slot));
            assert_eq!(delete(&mut vm), missing);
        }
        let mut copies: Vec<_> = std::fs::read_dir(&deleted).unwrap().map(|e| std::fs::read(e.unwrap().path()).unwrap()).collect();
        copies.sort();
        assert_eq!(copies, [b"first".as_slice(), b"second", b"third"]);
        assert_eq!(std::fs::read(deleted.join(save_file_name(slot))).unwrap(), b"first");
        std::fs::create_dir(&source).unwrap();
        assert_eq!(delete(&mut vm), missing);
        assert!(source.is_dir());
        assert_eq!(std::fs::read(retail).unwrap(), b"original");
    }

    #[test]
    fn latent_moves_keep_their_numbers() {
        let moves = [
            LatentMove::MoveTo,
            LatentMove::MoveToward,
            LatentMove::FinishRotation,
            LatentMove::WaitForLanding,
            LatentMove::MoveToWithRadius,
            LatentMove::MoveTowardWithRadius,
            LatentMove::WaitToSeeEnemy,
        ];
        for (number, latent) in moves.into_iter().enumerate() {
            let bytes = postcard::to_extend(&latent, Vec::new()).unwrap();
            assert_eq!(bytes, [number as u8]);
            assert_eq!(postcard::from_bytes::<LatentMove>(&bytes).unwrap(), latent);
        }
    }
}
