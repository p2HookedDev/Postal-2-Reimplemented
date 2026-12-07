// Adapted from NVForever (GPL-3.0-or-later), engine/nvforever/src/main.rs `SingleThreadedSchedulesPlugin`.
use bevy::app::{App, Plugin, PostStartup, PreStartup, Startup};
use bevy::ecs::schedule::{ScheduleLabel, Schedules, SingleThreadedExecutor};
use bevy::ecs::world::World;
use bevy::render::{ExtractSchedule, RenderApp};

/// Waking the pool for chains of small systems costs more than it gains; Startup keeps the faster default.
pub(crate) struct SingleThreadedSchedulesPlugin;

impl Plugin for SingleThreadedSchedulesPlugin {
    fn build(&self, _app: &mut App) {}

    fn cleanup(&self, app: &mut App) {
        run_on_one_thread(app.world_mut());
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            run_on_one_thread(render.world_mut());
        }
    }
}

fn run_on_one_thread(world: &mut World) {
    let startup = [PreStartup.intern(), Startup.intern(), PostStartup.intern()];
    let extract = ExtractSchedule.intern();
    let Some(mut schedules) = world.get_resource_mut::<Schedules>() else { return };
    for (_, schedule) in schedules.iter_mut().filter(|(_, schedule)| !startup.contains(&schedule.label())) {
        schedule.set_executor(SingleThreadedExecutor::new());
        // A new executor applies commands at the end again; extract commands must wait for the render thread.
        if schedule.label() == extract {
            schedule.set_apply_final_deferred(false);
        }
    }
}
