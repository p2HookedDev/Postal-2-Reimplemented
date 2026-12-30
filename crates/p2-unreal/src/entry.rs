use std::collections::BTreeSet;

use crate::classes::{Actor, GameEngine};
use crate::{Error, LoaderRef, ObjectId, TravelUrl, Value, Vm, actors, hash, world};

const ENGINE: &str = "Engine";
const LOADING_VIEW: &str = "LevelLoadingView";
const PLAYER_CONTROLLER: &str = "PlayerController";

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
        let game_class = self.find_class(ENGINE, "GameInfo")?;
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

    pub(crate) fn spawn_progress_controller(&mut self) -> Result<(), Error> {
        let Some(view_class) = self.class_export(ENGINE, LOADING_VIEW).ok().and_then(|key| self.store.class_ids.get(&key).copied()) else {
            return Ok(());
        };
        let view = self.actors().find(|&actor| {
            !self.store.is_deleted(actor) && self.store.object(actor).class.is_some_and(|class| self.store.ancestors(class).any(|base| base == view_class))
        });
        let Some(view) = view else { return Ok(()) };
        let engine = self.engine()?;
        if self.store.read_or(engine, GameEngine::ProgressBarController, None).is_some() {
            return Ok(());
        }
        let class = self.find_class(ENGINE, PLAYER_CONTROLLER)?;
        let pose = [self.store.get(view, Actor::Location), self.store.get(view, Actor::Rotation)];
        let controller = self.spawn(class, None, pose)?;
        self.store.set(engine, GameEngine::ProgressBarController, Value::Object(controller));
        Ok(())
    }

    pub(crate) fn tick_entry(&mut self, real: f32, errors: &mut Vec<(String, Error)>) {
        if self.entry.level.is_none() || self.entry.level == self.level {
            return;
        }
        self.swap_entry();
        let (delta, paused) = self.advance_level_time(real);
        let actors = self.tick_list(paused);
        self.tick_actor_list(actors, delta, errors);
        self.swap_entry();
        // The viewport still belongs to the player's world when Entry drives its interactions.
        self.tick_interactions(delta, errors);
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/entry/mod.rs"]
mod tests;
