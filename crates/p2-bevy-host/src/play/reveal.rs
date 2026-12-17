use bevy::ecs::prelude::{DetectChangesMut, Res, ResMut, Resource};
use bevy::time::{Real, Time};
use p2_render::gpu::compiling::{CompilingPipelines, LoadHold};

use super::{Play, PlayWorld};

const CALM_FRAMES: u32 = 20;
const HOLD_LIMIT: f32 = 10.0;

#[derive(Resource, Default, PartialEq)]
pub struct SpawnsPending(pub usize);

pub(crate) struct RevealHold {
    held: f32,
    calm: u32,
    frames: u32,
    limit: f32,
}

impl RevealHold {
    pub(crate) fn new(limit: f32) -> Self {
        Self { held: 0.0, calm: 0, frames: 0, limit }
    }

    pub(crate) fn over_after(&mut self, seconds: f32, unready: usize) -> bool {
        if self.frames > 0 {
            self.held += seconds;
        }
        self.frames += 1;
        self.calm = if unready == 0 { self.calm + 1 } else { 0 };
        self.calm >= CALM_FRAMES || self.held >= self.limit
    }
}

impl PlayWorld {
    pub fn hold_reveal(&mut self) {
        self.reveal = Some(RevealHold::new(HOLD_LIMIT));
    }

    pub(super) fn holding(&self) -> bool {
        self.presented && self.reveal.is_some()
    }
}

fn unready(compiling: Option<&CompilingPipelines>, spawned: Option<&SpawnsPending>) -> usize {
    compiling.map_or(0, |compiling| compiling.count() + compiling.waiting_draws() + compiling.shadows_pending()) + spawned.map_or(0, |spawned| spawned.0)
}

pub(super) fn release_reveal(time: Res<Time<Real>>, compiling: Option<Res<CompilingPipelines>>, spawned: Option<Res<SpawnsPending>>, hold: Option<ResMut<LoadHold>>, mut play: ResMut<Play>) {
    if let Some(mut hold) = hold {
        hold.set_if_neq(LoadHold(play.world().is_some_and(PlayWorld::holding)));
    }
    if let Some(compiling) = compiling.as_deref() {
        compiling.set_shown(play.world().is_some_and(|world| world.presented && world.reveal.is_none()));
    }
    if !play.world().is_some_and(PlayWorld::holding) {
        return;
    }
    let unready = unready(compiling.as_deref(), spawned.as_deref());
    let Some(world) = play.world_mut() else { return };
    if world.reveal.as_mut().is_some_and(|hold| hold.over_after(time.delta_secs(), unready)) {
        world.reveal = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hold_ends_after_enough_quiet_frames_in_a_row() {
        let mut hold = RevealHold::new(HOLD_LIMIT);
        assert!(!(1..CALM_FRAMES).any(|_| hold.over_after(0.01, 0)));
        assert!(!hold.over_after(0.01, 3), "a pipeline queued again starts the count over");
        assert!(!(1..CALM_FRAMES).any(|_| hold.over_after(0.01, 0)));
        assert!(hold.over_after(0.01, 0));
    }

    #[test]
    fn a_pipeline_that_never_finishes_ends_the_hold_at_the_limit() {
        let mut hold = RevealHold::new(HOLD_LIMIT);
        assert!(!hold.over_after(HOLD_LIMIT * 2.0, 1), "the map's first frame is not waiting");
        assert!(!hold.over_after(HOLD_LIMIT * 0.5, 1));
        assert!(!hold.over_after(HOLD_LIMIT * 0.25, 1));
        assert!(hold.over_after(HOLD_LIMIT * 0.25, 1));
    }

    #[test]
    fn without_a_shown_world_nothing_is_held() {
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<Play>();
        world.init_resource::<Time<Real>>();
        world.init_resource::<CompilingPipelines>();
        world.init_resource::<SpawnsPending>();
        world.run_system_cached(release_reveal).expect("running the release");
        assert!(world.resource::<Play>().world().is_none());
    }

    #[test]
    fn nothing_is_unready_in_a_bare_world() {
        let mut world = bevy::ecs::world::World::new();
        assert_eq!(unready(world.get_resource::<CompilingPipelines>(), world.get_resource::<SpawnsPending>()), 0);
        world.init_resource::<CompilingPipelines>();
        world.init_resource::<SpawnsPending>();
        assert_eq!(unready(world.get_resource::<CompilingPipelines>(), world.get_resource::<SpawnsPending>()), 0);
    }
}
