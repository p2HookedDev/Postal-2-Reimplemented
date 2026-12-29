use bevy::ecs::system::RunSystemOnce;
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
