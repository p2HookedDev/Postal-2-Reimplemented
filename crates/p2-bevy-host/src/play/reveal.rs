use bevy::ecs::prelude::{DetectChangesMut, Res, ResMut, Resource};
use bevy::time::{Real, Time};
use p2_render::gpu::compiling::{CompilingPipelines, LoadHold};

use super::{Play, PlayWorld};

pub(crate) const PREPARED_PROGRESS: f32 = 0.9;
const CALM_FRAMES: u32 = 16;
const NORMAL_FRAMES: u32 = 4;
const HOLD_LIMIT: f32 = 10.0;

#[derive(Resource, Default, PartialEq)]
pub struct SpawnsPending(pub usize);

pub(crate) struct RevealHold {
    held: f32,
    calm: u32,
    frames: u32,
    limit: f32,
    normal: Option<u32>,
    progress: f32,
    previous_pending: usize,
    last_progress: f32,
}

impl RevealHold {
    pub(crate) fn new(limit: f32) -> Self {
        Self { held: 0.0, calm: 0, frames: 0, limit, normal: None, progress: PREPARED_PROGRESS, previous_pending: 0, last_progress: 0.0 }
    }

    pub(crate) fn over_after(&mut self, seconds: f32, unready: usize) -> bool {
        if self.frames > 0 {
            self.held += seconds;
        }
        self.frames += 1;
        self.calm = if unready == 0 { self.calm + 1 } else { 0 };
        if unready < self.previous_pending {
            self.last_progress = self.held;
        }
        self.previous_pending = unready;
        let draining = self.limit == HOLD_LIMIT && self.held - self.last_progress < 0.5;
        let timeout = self.held >= self.limit && (!draining || self.held >= self.limit + 2.0);
        if let Some(frames) = &mut self.normal {
            *frames += 1;
            return *frames >= NORMAL_FRAMES && (self.calm >= NORMAL_FRAMES || timeout);
        }
        let fraction = (self.calm as f32 / CALM_FRAMES as f32).max((self.held / self.limit).min(1.0));
        self.progress = self.progress.max(PREPARED_PROGRESS + 0.08 * fraction);
        if self.calm >= CALM_FRAMES || timeout {
            self.normal = Some(0);
            self.calm = 0;
            self.progress = 0.99;
        }
        false
    }
}

impl PlayWorld {
    pub(crate) fn has_first_frame(&self) -> bool {
        self.presented
    }

    pub(crate) fn load_progress(&self) -> f32 {
        self.reveal.as_ref().map_or(1.0, |hold| hold.progress)
    }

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
    let compiling = compiling.as_deref();
    if let Some(world) = play.world_mut().filter(|world| world.holding())
        && let Some(reveal) = &mut world.reveal
        && reveal.over_after(time.delta_secs(), unready(compiling, spawned.as_deref()))
    {
        if reveal.held >= reveal.limit && reveal.calm < NORMAL_FRAMES {
            bevy::log::warn!("load: reveal timeout after {:.2}s, pipelines {}, draws {}, shadows {}, spawns {}",
                reveal.held, compiling.map_or(0, CompilingPipelines::count), compiling.map_or(0, CompilingPipelines::waiting_draws),
                compiling.map_or(0, CompilingPipelines::shadows_pending), spawned.as_ref().map_or(0, |s| s.0));
        } else {
            bevy::log::info!("load: revealed after {:.2}s and {} frames", reveal.held, reveal.frames);
        }
        world.reveal = None;
    }
    if let Some(mut hold) = hold {
        hold.set_if_neq(LoadHold(play.world().is_some_and(|world| world.presented && world.reveal.as_ref().is_some_and(|r| r.normal.is_none()))));
    }
    if let Some(compiling) = compiling {
        compiling.set_shown(play.world().is_some_and(PlayWorld::presented));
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
        assert!(!hold.over_after(0.01, 0));
        assert_eq!(hold.normal, Some(0));
        assert!(!hold.over_after(0.01, 1));
        assert!(!(1..NORMAL_FRAMES).any(|_| hold.over_after(0.01, 0)));
        assert!(hold.over_after(0.01, 0));
    }

    #[test]
    fn a_pipeline_that_never_finishes_ends_the_hold_at_the_limit() {
        let mut hold = RevealHold::new(HOLD_LIMIT);
        assert!(!hold.over_after(HOLD_LIMIT * 2.0, 1), "the map's first frame is not waiting");
        assert!(!hold.over_after(HOLD_LIMIT * 0.5, 1));
        assert!(!hold.over_after(HOLD_LIMIT * 0.25, 1));
        assert!(!hold.over_after(HOLD_LIMIT * 0.25, 1));
        assert_eq!(hold.normal, Some(0));
        assert!(!(1..NORMAL_FRAMES).any(|_| hold.over_after(0.01, 1)));
        assert!(hold.over_after(0.01, 1));
    }

    #[test]
    fn a_draining_queue_gets_bounded_extra_time() {
        let mut hold = RevealHold::new(HOLD_LIMIT);
        hold.over_after(0.0, 100);
        hold.over_after(HOLD_LIMIT, 80);
        assert!(hold.normal.is_none());
        for remaining in (1..=8).rev() {
            hold.over_after(0.25, remaining);
        }
        assert_eq!(hold.normal, Some(0));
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
