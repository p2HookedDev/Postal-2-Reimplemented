use std::collections::BTreeSet;

use crate::{Error, LoaderRef, ObjectId, TravelUrl, Vm, actors, hash, world};

pub const ENTRY_MAP: &str = "Entry";

#[derive(Default)]
pub(crate) struct EntryLevel {
    level: Option<ObjectId>,
    actor_ids: BTreeSet<ObjectId>,
    dynamic_ids: actors::DynamicActors,
    world: world::World,
    hash: hash::CollisionHash,
    url: TravelUrl,
    address: Option<crate::travel::LevelAddress>,
}

pub fn is_entry_map(map: &str) -> bool {
    std::path::Path::new(map).file_stem().is_some_and(|stem| stem.eq_ignore_ascii_case(ENTRY_MAP))
}

impl<L: LoaderRef> Vm<L> {
    fn swap_entry(&mut self) {
        let entry = &mut self.entry;
        std::mem::swap(&mut self.level, &mut entry.level);
        std::mem::swap(&mut self.store.actor_ids, &mut entry.actor_ids);
        std::mem::swap(&mut self.store.dynamic_ids, &mut entry.dynamic_ids);
        std::mem::swap(&mut self.world, &mut entry.world);
        std::mem::swap(&mut self.hash, &mut entry.hash);
        std::mem::swap(&mut self.level_url, &mut entry.url);
        std::mem::swap(&mut self.level_address, &mut entry.address);
    }

    pub fn entry_level(&self) -> Option<ObjectId> {
        if is_entry_map(&self.level_url.map) { self.level } else { self.entry.level }
    }

    fn receiver_url(&self, actor: Option<ObjectId>) -> (&TravelUrl, Option<&crate::travel::LevelAddress>) {
        if actor.is_some_and(|id| Some(id) == self.entry.level || self.is_entry_actor(id)) {
            (&self.entry.url, self.entry.address.as_ref())
        } else {
            (&self.level_url, self.level_address.as_ref())
        }
    }

    pub(crate) fn receiver_map(&self, actor: Option<ObjectId>) -> &str {
        &self.receiver_url(actor).0.map
    }

    pub(crate) fn address_url(&self, receiver: Option<ObjectId>) -> std::sync::Arc<str> {
        self.receiver_url(receiver).1.map_or_else(|| self.parse_level_address("").host_port, |address| address.host_port.clone())
    }

    pub(crate) fn local_url(&self, receiver: Option<ObjectId>) -> String {
        let (url, address) = self.receiver_url(receiver);
        url.text_with_prefix(address.map_or("", |address| &address.prefix))
    }

    pub(crate) fn is_entry_actor(&self, actor: ObjectId) -> bool {
        self.entry.actor_ids.contains(&actor)
    }

    pub(crate) fn release_entry(&mut self) {
        self.entry = EntryLevel::default();
    }

    pub fn entry_loads(&mut self) -> bool {
        self.load_package(ENTRY_MAP);
        self.loader.loaded_id(ENTRY_MAP).is_some()
    }

    pub fn load_entry(&mut self) -> Result<Vec<(String, &'static str, Error)>, Error> {
        if self.entry.level.is_some() {
            return Ok(Vec::new());
        }
        self.load_package(ENTRY_MAP);
        let Some(map) = self.loader.loaded_id(ENTRY_MAP) else { return Ok(Vec::new()) };
        let game_class = self.find_class("Engine", "GameInfo")?;
        self.swap_entry();
        let started = self.begin_play(map, game_class, "").map(|mut errors| {
            errors.extend(self.finish_load());
            errors
        });
        self.swap_entry();
        if started.is_err() {
            self.release_entry();
        }
        started
    }

    pub(crate) fn tick_entry(&mut self, real: f32) -> Vec<(String, Error)> {
        let mut errors = Vec::new();
        if self.entry.level.is_none() {
            return errors;
        }
        self.swap_entry();
        let (delta, paused) = self.advance_level_time(real);
        let actors = self.tick_list(paused);
        self.tick_actor_list(actors, delta, &mut errors);
        self.swap_entry();
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_map_names_match_with_or_without_the_extension() {
        assert!(is_entry_map("Entry"));
        assert!(is_entry_map("entry.fuk"));
        assert!(!is_entry_map("Startup"));
        assert!(!is_entry_map("EntryHall"));
    }

    const ADDRESS: &str = "GetAddressURL";
    const LOCAL: &str = "GetLocalURL";

    #[test]
    fn address_url_uses_configured_host_and_port() {
        let loader = p2_package::Loader::default();
        let mut vm = Vm::new(&loader);
        vm.add_config(crate::config::SYSTEM, p2_package::Ini::parse("[URL]\nHost=local.test\nPort=9123\n"));
        assert_eq!(vm.call_native(ADDRESS, None, &mut []).unwrap(), Some(crate::Value::Str("local.test:9123".into())));
    }

    #[test]
    fn level_queries_keep_their_receiver_and_entry_identity_during_the_tick_swap() {
        use crate::Value::{Object, Str};
        const GET_ENTRY: &str = "GetEntryLevel";
        const INFO: &str = "LevelInfo";
        const DEFAULT: &str = ":7777";
        let loader = p2_package::Loader::default();
        let mut vm = Vm::new(&loader);
        vm.add_config(crate::config::SYSTEM, p2_package::Ini::parse("[URL]\nProtocol=game\nPort=7777\nMapExt=fuk\n"));
        let entry = vm.stub("Entry.Level", INFO);
        let main = vm.stub("Play.Level", INFO);
        let pc = vm.stub("Play.Controller", "PlayerController");
        let entry_stats = vm.stub("Entry.Stats", "GameStats");
        let main_stats = vm.stub("Play.Stats", "GameStats");
        vm.store.actor_ids.insert(entry_stats);
        vm.level = Some(entry);
        vm.level_url = TravelUrl::parse("Entry?Menu=1");
        vm.level_address = Some(vm.parse_level_address(ENTRY_MAP));
        assert_eq!(vm.call_native(GET_ENTRY, Some(pc), &mut []).unwrap(), Some(Object(Some(entry))));
        vm.swap_entry();
        vm.level = Some(main);
        vm.store.actor_ids.insert(main_stats);
        vm.level_url = TravelUrl::parse("Arena?Team=2#Spawn");
        vm.last_url = TravelUrl::parse("Previous?Name=Main#Door");
        for (input, address, expected) in [
            ("Arena.fuk", DEFAULT, "Arena?Team=2#Spawn"),
            ("game://demo.test:7777/Arena", "demo.test:7777", "demo.test/Arena?Team=2#Spawn"),
            ("other://demo.test:8800/Arena", "demo.test:8800", "other://demo.test:8800/Arena?Team=2#Spawn"),
        ] {
            vm.level_address = Some(vm.parse_level_address(input));
            for _ in 0..2 {
                assert_eq!(vm.call_native(GET_ENTRY, Some(pc), &mut []).unwrap(), Some(Object(Some(entry))));
                for (id, host, text) in [(entry, DEFAULT, "Entry?Menu=1"), (main, address, expected)] {
                    assert_eq!(vm.call_native(ADDRESS, Some(id), &mut []).unwrap(), Some(Str(host.into())));
                    assert_eq!(vm.call_native(LOCAL, Some(id), &mut []).unwrap(), Some(Str(text.into())));
                }
                for (stats, map) in [(entry_stats, ENTRY_MAP), (main_stats, "Arena")] {
                    assert_eq!(vm.call_native("GetURLMap", Some(stats), &mut []).unwrap(), Some(Str("Previous".into())));
                    assert_eq!(vm.call_native("GetMapFileName", Some(stats), &mut []).unwrap(), Some(Str(map.into())));
                }
                vm.swap_entry();
            }
        }
        vm.release_entry();
        assert_eq!(vm.call_native(GET_ENTRY, Some(pc), &mut []).unwrap(), Some(Object(None)));
    }

    #[test]
    fn level_clocks_keep_fractional_ticks_across_entry_swaps_and_resume_from_saved_values() {
        use crate::classes::LevelInfo;
        use crate::save::callbacks::{save_fixture, saved_copy};
        use crate::Value::{Float, Object};
        use p2_test_package::{PackageBuilder, PropertyType as Ty};

        let mut p = PackageBuilder::new("Fixture");
        let actor = p.class("Actor", None);
        let class = p.class("LevelInfo", Some(actor));
        p.object(class, "MapLevel");
        for timer in [LevelInfo::TimeSeconds, LevelInfo::TimeSecondsAlways, LevelInfo::TimeDilation] {
            p.property(class, timer.declared().name, Ty::Float, 0);
        }
        p.property(class, LevelInfo::Pauser.declared().name, Ty::Object, 0);
        let mut vm = save_fixture(p, "level-clocks");
        let level = vm.level().unwrap();
        let class = vm.store.object(level).class.unwrap();
        let entry = vm.new_object(class, None);
        assert!(vm.store.set(level, LevelInfo::TimeDilation, Float(0.5)));
        assert!(vm.store.set(entry, LevelInfo::TimeDilation, Float(1.0)));
        assert_eq!(vm.advance_level_time(32768.0), (0.4, false));
        let base = 16384.0_f32;
        let half_step = (base.next_up() - base) * 0.5;
        vm.advance_level_time(half_step * 2.0);
        assert_eq!(vm.store.get(level, LevelInfo::TimeSeconds), Some(Float(base)));

        vm.swap_entry();
        assert!(vm.store.set(entry, LevelInfo::TimeSeconds, Float(2.0)));
        vm.set_level(entry);
        vm.advance_level_time(0.25);
        assert_eq!(vm.store.get(entry, LevelInfo::TimeSeconds), Some(Float(2.25)));
        vm.swap_entry();
        vm.set_level(level);
        vm.advance_level_time(half_step * 2.0);
        assert_eq!(vm.store.get(level, LevelInfo::TimeSeconds), Some(Float(base.next_up())));
        assert!(vm.store.set(level, LevelInfo::Pauser, Object(Some(level))));
        assert_eq!(vm.advance_level_time(0.5), (0.25, true));
        assert_eq!(vm.store.get(level, LevelInfo::TimeSeconds), Some(Float(base.next_up())));
        assert_eq!(vm.store.get(level, LevelInfo::TimeSecondsAlways), Some(Float(base.next_up() + 0.25)));

        let mut restored = saved_copy(&mut vm, |_| {});
        let id = restored.level().unwrap();
        assert!(restored.store.set(id, LevelInfo::Pauser, Object(None)));
        restored.advance_level_time(0.5);
        assert_eq!(restored.store.get(id, LevelInfo::TimeSeconds), Some(Float(base.next_up() + 0.25)));
        assert_eq!(restored.store.get(id, LevelInfo::TimeSecondsAlways), Some(Float(base.next_up() + 0.5)));
    }

    #[test]
    fn entry_actors_stay_out_of_the_map_walks_while_the_map_runs() {
        let loader = p2_package::Loader::default();
        let mut vm = Vm::new(&loader);
        let (map_actor, entry_actor) = (ObjectId(1), ObjectId(2));
        vm.store.actor_ids.insert(entry_actor);
        vm.level = Some(entry_actor);
        vm.swap_entry();
        vm.store.actor_ids.insert(map_actor);
        assert_eq!(vm.actors().collect::<Vec<_>>(), [map_actor]);
        assert_eq!(vm.entry_level(), Some(entry_actor));
        assert!(vm.level().is_none());
        assert!(vm.is_entry_actor(entry_actor));
        vm.swap_entry();
        assert_eq!(vm.actors().collect::<Vec<_>>(), [entry_actor]);
        vm.swap_entry();
        vm.release_entry();
        assert!(vm.entry_level().is_none());
    }
}
