use std::collections::BTreeSet;

use crate::{Error, LoaderRef, ObjectId, Vm, actors, hash, world};

/// The engine's own level beside the map: loaded once at start, kept across travel, ticked after the map.
pub const ENTRY_MAP: &str = "Entry";

/// Swapped with the map's state while Entry runs, so Entry's actors stay out of the map's actor walks, collision,
/// saves and travel: retail keeps them in a level of their own.
#[derive(Default)]
pub(crate) struct EntryLevel {
    level: Option<ObjectId>,
    actor_ids: BTreeSet<ObjectId>,
    dynamic_ids: actors::DynamicActors,
    world: world::World,
    hash: hash::CollisionHash,
    map_name: String,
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
        std::mem::swap(&mut self.map_name, &mut entry.map_name);
    }

    pub fn entry_level(&self) -> Option<ObjectId> {
        self.entry.level
    }

    pub(crate) fn is_entry_actor(&self, actor: ObjectId) -> bool {
        self.entry.actor_ids.contains(&actor)
    }

    /// Travel to Entry itself: retail makes the kept level the current one; ours loads it again as the map.
    pub(crate) fn release_entry(&mut self) {
        self.entry = EntryLevel::default();
    }

    pub fn load_entry(&mut self) -> Result<Vec<(String, &'static str, Error)>, Error> {
        if self.entry.level.is_some() {
            return Ok(Vec::new());
        }
        self.load_package(ENTRY_MAP);
        let Some(map) = self.loader.loaded_id(ENTRY_MAP) else { return Ok(Vec::new()) };
        let game_class = self.find_class("Engine", "GameInfo")?;
        let url = (std::mem::take(&mut self.url_options), std::mem::take(&mut self.url_portal), std::mem::take(&mut self.last_url_options));
        self.swap_entry();
        let started = self.begin_play(map, game_class, "");
        self.swap_entry();
        (self.url_options, self.url_portal, self.last_url_options) = url;
        if started.is_err() {
            self.release_entry();
        }
        started
    }

    /// A kept Entry is never the map, so it always ticks after it.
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
