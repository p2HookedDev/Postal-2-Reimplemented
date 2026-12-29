use super::*;
use bevy::ecs::world::World;
use bevy::render::sync_world::MainEntity;
use bevy::render::view::RetainedViewEntity;

#[test]
fn only_attempts_after_reveal_count_and_the_first_miss_is_reported_once() {
    let mut item = InPlay::new(1, 200, Instant::now(), Some(246));
    assert_eq!(item.observe(246), (0, false));
    assert_eq!(item.observe(249), (3, true));
    assert_eq!(item.observe(249), (0, false));
    assert_eq!(item.observe(256), (7, false));
    assert_eq!(item.skipped(), 10);
}

#[test]
fn a_new_request_reports_its_descriptor_even_when_no_phase_item_waited() {
    let mut item = InPlay::new(1, 200, Instant::now(), None);
    assert_eq!(item.observe(0), (0, false));
    assert_eq!(item.skipped(), 0);
    assert_eq!(item.observe(4), (4, false));
    assert_eq!(item.skipped(), 4);
}

#[test]
fn screenshot_and_debug_view_variants_stay_out_of_gameplay_counters() {
    let debug = |enabled| ShaderDefVal::Bool("DEBUG_VIEWS".into(), enabled);
    assert!(diagnostic("screenshot-to-screen", &[]));
    assert!(diagnostic("opaque", &[&debug(true)]));
    assert!(!diagnostic("opaque", &[&debug(false)]));
    assert!(!diagnostic("hud_slot_depth", &[]));
}

#[test]
fn unavailable_shader_imports_remain_pending_until_bevy_retries() {
    assert!(pending_pipeline(&CachedPipelineState::Queued));
    assert!(pending_pipeline(&CachedPipelineState::Err(ShaderCacheError::ShaderImportNotYetAvailable)));
    assert!(!pending_pipeline(&CachedPipelineState::Err(ShaderCacheError::CreateShaderModule("invalid shader".into()))));
}

#[test]
fn the_scene_camera_culls_nothing_while_the_load_holds() {
    let mut world = World::new();
    world.init_resource::<LoadHold>();
    let camera = world.spawn(SceneView::default()).id();
    let culls = |world: &World| !world.entity(camera).contains::<NoCpuCulling>();
    for (hold, culling) in [(true, false), (false, true)] {
        world.insert_resource(LoadHold(hold));
        world.run_system_cached(follow_load_hold).expect("following the hold");
        assert_eq!(culls(&world), culling);
    }
}

#[test]
fn meshes_skipped_for_their_materials_are_counted_over_every_view() {
    let mut world = World::new();
    let shared = CompilingPipelines::default();
    world.insert_resource(shared.clone());
    world.run_system_cached(count_waiting).expect("counting without the queues");
    assert_eq!(shared.waiting_draws(), 0);

    let mut queues = PendingMeshMaterialQueues::default();
    let entities: Vec<_> = (0..3).map(|_| world.spawn_empty().id()).collect();
    for (subview, skipped) in [(0, &entities[..2]), (1, &entities[2..])] {
        let view = queues.0.prepare_for_new_frame(RetainedViewEntity::new(MainEntity::from(entities[0]), None, subview));
        view.current_frame.extend(skipped.iter().map(|&entity| (entity, MainEntity::from(entity))));
    }
    world.insert_resource(queues);
    world.run_system_cached(count_waiting).expect("counting the skipped meshes");
    assert_eq!(shared.waiting_draws(), 3);
    shared.set_world_pending(12);
    assert_eq!(shared.waiting_draws(), 15);
    assert_eq!(shared.count(), 0);

    for view in world.resource_mut::<PendingMeshMaterialQueues>().0.values_mut() {
        view.current_frame.clear();
    }
    world.run_system_cached(count_waiting).expect("counting once they are drawn");
    assert_eq!(shared.waiting_draws(), 12);
    shared.set_world_pending(0);
    assert_eq!(shared.waiting_draws(), 0);
}
