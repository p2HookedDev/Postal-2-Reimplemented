use super::*;
use bevy::app::SubApp;
use bevy::ecs::world::World;
use bevy::render::RenderStartup;
use bevy::render::sync_world::MainEntity;
use bevy::render::view::RetainedViewEntity;

#[path = "shader_modules.rs"]
mod shader_modules;

#[test]
fn reveal_totals_exclude_previous_loads_unfinished_jobs_and_requests_in_play() {
    let ms = Duration::from_millis;
    let sample = |scale: u64| PipelineTimings { start_delay: ms(scale), module_wait: ms(2 * scale), module_active: ms(3 * scale), driver: ms(4 * scale) };
    let pipelines = [Some(sample(100)), Some(sample(1)), None, Some(sample(2)), Some(sample(200))];
    let progress = PipelineProgress { load_start: 1, known: 4, ..Default::default() };
    let costs = progress.load_costs(pipelines.iter().map(Option::as_ref));
    assert_eq!(costs.count, 2);
    assert_eq!((costs.dispatch, costs.waiting, costs.modules, costs.driver), (ms(3), ms(6), ms(9), ms(12)));
}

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
fn a_restarted_renderer_forgets_its_progress_and_still_reports_to_the_main_world() {
    let mut app = App::new();
    app.insert_sub_app(RenderApp, SubApp::new());
    app.add_plugins(CompilingPipelinesPlugin);
    for pending in [3, 5] {
        let world = app.sub_app_mut(RenderApp).world_mut();
        world.run_schedule(RenderStartup);
        let mut progress = world.resource_mut::<PipelineProgress>();
        assert_eq!((progress.known, progress.load_start, progress.frame, progress.shown), (0, 0, 0, false));
        assert!(progress.watching.is_empty() && progress.last_report.is_none());
        let at = Instant::now();
        *progress = PipelineProgress { known: 800, load_start: 700, frame: 90, shown: true, watching: vec![InPlay::new(750, 80, at, None)], last_report: Some(at) };
        world.resource::<CompilingPipelines>().creating.store(pending, Ordering::Relaxed);
        assert_eq!(app.world().resource::<CompilingPipelines>().count(), pending);
    }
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
