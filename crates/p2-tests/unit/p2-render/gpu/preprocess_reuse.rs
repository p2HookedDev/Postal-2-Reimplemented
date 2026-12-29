use bevy::app::SubApp;
use bevy::ecs::system::{IntoSystem, RunSystemOnce};
use bevy::ecs::world::World;

use super::*;

fn needed(spawn: impl FnOnce(&mut World)) -> bool {
    let mut world = World::new();
    spawn(&mut world);
    world.run_system_once(main_build_needed).expect("the condition runs")
}

fn built() -> PreprocessBindGroups {
    PreprocessBindGroups(Default::default())
}

#[test]
fn no_view_with_preprocess_bind_groups_builds_nothing() {
    assert!(!needed(|_| {}));
    assert!(!needed(|world| {
        world.spawn(DepthPrepass);
    }));
}

#[test]
fn a_prepass_view_lets_the_early_build_serve_every_view() {
    assert!(!needed(|world| {
        world.spawn((built(), DepthPrepass));
    }));
    assert!(!needed(|world| {
        world.spawn((built(), NormalPrepass));
        world.spawn(built());
    }));
}

#[test]
fn without_prepass_or_shadow_view_only_the_main_build_builds() {
    assert!(needed(|world| {
        world.spawn(built());
    }));
    assert!(needed(|world| {
        world.spawn(built());
        world.spawn((built(), DepthPrepass, SkipGpuPreprocess));
    }));
    assert!(needed(|world| {
        world.spawn(built());
        world.spawn((built(), MotionVectorPrepass, NoIndirectDrawing));
    }));
}

#[test]
fn occlusion_culling_keeps_the_main_build() {
    assert!(needed(|world| {
        world.spawn((built(), DepthPrepass, OcclusionCulling));
    }));
    assert!(needed(|world| {
        world.spawn((built(), DepthPrepass));
        world.spawn((built(), DeferredPrepass, OcclusionCulling));
    }));
}

struct MeshPreprocessing;

impl Plugin for MeshPreprocessing {
    fn build(&self, _app: &mut App) {}

    fn finish(&self, app: &mut App) {
        app.sub_app_mut(RenderApp).add_systems(Core3d, main_build_indirect_parameters.run_if(|| true));
    }
}

fn only_system(render: &mut SubApp) -> core::any::TypeId {
    render.world_mut().schedule_scope(Core3d, |world, schedule| {
        schedule.initialize(world).unwrap();
        let mut systems = schedule.systems().unwrap();
        let (_, system) = systems.next().unwrap();
        assert!(systems.next().is_none());
        system.system_type()
    })
}

#[test]
fn the_main_pass_reuses_the_early_build_before_the_renderer_leaves() {
    let mut app = App::new();
    app.insert_sub_app(RenderApp, SubApp::new());
    app.add_plugins((MeshPreprocessing, PreprocessReusePlugin));
    app.finish();
    let mut render = app.remove_sub_app(RenderApp).unwrap();
    app.cleanup();

    let graph = render.get_schedule(Core3d).unwrap().graph();
    let guarded = graph.systems.iter().any(|(_, system, gates)| {
        system.system_type() == main_build_indirect_parameters.system_type_id() && gates.iter().any(|gate| gate.condition.system_type() == main_build_needed.system_type_id())
    });
    assert!(guarded, "missing main pass condition");
    assert_eq!(only_system(&mut render), main_build_indirect_parameters.system_type_id());
}

#[test]
fn no_indirect_build_is_added_without_gpu_preprocessing() {
    let mut app = App::new();
    let mut render = SubApp::new();
    render.add_systems(Core3d, late_prepass_build_indirect_parameters);
    app.insert_sub_app(RenderApp, render);
    app.add_plugins(PreprocessReusePlugin);
    app.finish();
    let mut render = app.remove_sub_app(RenderApp).unwrap();
    app.cleanup();
    assert_eq!(only_system(&mut render), late_prepass_build_indirect_parameters.system_type_id());
}
