use std::sync::{Arc, Mutex, PoisonError};

use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
use bevy::ecs::prelude::{Added, Local, Query, Res, ResMut, Resource};

use crate::world::components::SunShadow;
use crate::world::world_pass::WorldSeenZones;

const DARK_READINGS: u32 = 30;
const QUIET_FRAMES: u32 = 30;
const FRESH_FRAMES: u32 = 8;

#[derive(Clone, Copy, Default)]
struct SunReadings {
    dark_in_row: u32,
    taken: u32,
}

#[derive(Resource, Clone, Default)]
pub(crate) struct SunOnScreen(Arc<Mutex<SunReadings>>);

impl SunOnScreen {
    pub(crate) fn record(&self, movers_seen: u32) {
        let mut readings = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        readings.taken = readings.taken.wrapping_add(1);
        readings.dark_in_row = if movers_seen == 0 { readings.dark_in_row.saturating_add(1) } else { 0 };
    }

    fn readings(&self) -> SunReadings {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Resource, Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum MainSunCasters {
    #[default]
    Drawn,
    Skipped,
}

#[derive(Default)]
pub(super) struct GateClock {
    taken: u32,
    since_reading: Option<u32>,
    since_zones: u32,
}

pub(super) fn gate_sun_casters(
    sight: Option<Res<SunOnScreen>>,
    zones: Option<Res<WorldSeenZones>>,
    new_sun: Query<(), Added<SunShadow>>,
    mut clock: Local<GateClock>,
    mut casters: ResMut<MainSunCasters>,
) {
    let readings = sight.map(|sight| sight.readings()).unwrap_or_default();
    clock.since_reading = if readings.taken == clock.taken { clock.since_reading.map(|frames| frames.saturating_add(1)) } else { Some(0) };
    clock.taken = readings.taken;
    let moved = zones.is_none_or(|zones| zones.is_changed()) || !new_sun.is_empty();
    clock.since_zones = if moved { 0 } else { clock.since_zones.saturating_add(1) };
    let dark = clock.since_reading.is_some_and(|frames| frames < FRESH_FRAMES) && readings.dark_in_row >= DARK_READINGS && clock.since_zones >= QUIET_FRAMES;
    casters.set_if_neq(if dark { MainSunCasters::Skipped } else { MainSunCasters::Drawn });
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::schedule::Schedule;
    use bevy::ecs::world::World;
    use bevy::tasks::{ComputeTaskPool, TaskPool};

    fn gate_world(sight: Option<&SunOnScreen>) -> (World, Schedule) {
        ComputeTaskPool::get_or_init(TaskPool::default);
        let mut world = World::new();
        if let Some(sight) = sight {
            world.insert_resource(sight.clone());
            world.insert_resource(WorldSeenZones([0; 8]));
        }
        world.init_resource::<MainSunCasters>();
        let mut schedule = Schedule::default();
        schedule.add_systems(gate_sun_casters);
        (world, schedule)
    }

    #[test]
    fn the_casters_skip_only_after_fresh_dark_readings_in_still_zones() {
        let sight = SunOnScreen::default();
        let (mut world, mut schedule) = gate_world(Some(&sight));
        let mut frame = |world: &mut World, reading: Option<u32>| {
            if let Some(movers_seen) = reading {
                sight.record(movers_seen);
            }
            schedule.run(world);
            *world.resource::<MainSunCasters>()
        };
        for _ in 0..QUIET_FRAMES {
            assert_eq!(frame(&mut world, Some(0)), MainSunCasters::Drawn);
        }
        assert_eq!(frame(&mut world, Some(0)), MainSunCasters::Skipped);
        let stale: Vec<_> = (0..FRESH_FRAMES).map(|_| frame(&mut world, None)).collect();
        assert_eq!(stale.first(), Some(&MainSunCasters::Skipped));
        assert_eq!(stale.last(), Some(&MainSunCasters::Drawn));
        assert_eq!(frame(&mut world, Some(0)), MainSunCasters::Skipped);
        assert_eq!(frame(&mut world, Some(1)), MainSunCasters::Drawn);
        for _ in 0..DARK_READINGS {
            frame(&mut world, Some(0));
        }
        assert_eq!(frame(&mut world, Some(0)), MainSunCasters::Skipped);
        world.resource_mut::<WorldSeenZones>().0[0] = 1;
        assert_eq!(frame(&mut world, Some(0)), MainSunCasters::Drawn);
    }

    #[test]
    fn without_readings_the_casters_are_drawn() {
        let (mut world, mut schedule) = gate_world(None);
        for _ in 0..QUIET_FRAMES + DARK_READINGS {
            schedule.run(&mut world);
        }
        assert_eq!(*world.resource::<MainSunCasters>(), MainSunCasters::Drawn);
    }
}
