use bevy::app::{SubApp, Update};
use bevy::ecs::prelude::{Commands, Resource};
use bevy::render::Render;

use super::*;

#[derive(Resource)]
struct Pending;

fn queue(mut commands: Commands) {
    commands.insert_resource(Pending);
}

#[test]
fn configure_the_renderer_before_cleanup_hands_it_to_its_thread() {
    let mut render = SubApp::new();
    render.add_systems(ExtractSchedule, queue).add_systems(Render, queue);
    // Extraction must keep Bevy's deferred policy.
    render.get_schedule_mut(ExtractSchedule).unwrap().set_apply_final_deferred(false);
    render.get_schedule_mut(Render).unwrap().set_apply_final_deferred(false);
    let mut app = App::new();
    app.add_systems(Startup, queue).add_systems(Update, queue);
    app.get_schedule_mut(Startup).unwrap().set_apply_final_deferred(false);
    app.get_schedule_mut(Update).unwrap().set_apply_final_deferred(false);
    app.insert_sub_app(RenderApp, render);
    app.add_plugins(SingleThreadedSchedulesPlugin);
    app.finish();
    let mut handed_off = app.remove_sub_app(RenderApp).unwrap();
    app.cleanup();

    let world = handed_off.world_mut();
    world.run_schedule(ExtractSchedule);
    assert!(!world.contains_resource::<Pending>(), "extraction flushed on the main thread");
    world.schedule_scope(ExtractSchedule, |world, schedule| schedule.apply_deferred(world));
    assert!(world.remove_resource::<Pending>().is_some());
    world.run_schedule(Render);
    assert!(world.contains_resource::<Pending>(), "the render executor was never replaced");

    app.world_mut().run_schedule(Startup);
    assert!(!app.world().contains_resource::<Pending>(), "startup executor changed");
    app.world_mut().run_schedule(Update);
    assert!(app.world().contains_resource::<Pending>());
}
