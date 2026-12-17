use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use bevy::app::{App, Plugin};
use bevy::app::PostUpdate;
use bevy::camera::visibility::{NoCpuCulling, VisibilitySystems};
use bevy::ecs::prelude::{Commands, DetectChanges, Entity, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::pbr::PendingMeshMaterialQueues;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache};
use bevy::render::renderer::render_system;
use bevy::render::{Render, RenderApp, RenderSystems};

#[derive(Resource, Clone, Default)]
pub struct CompilingPipelines {
    creating: Arc<AtomicUsize>,
    waiting: Arc<AtomicUsize>,
    shadows: Arc<AtomicUsize>,
    bakes: Arc<AtomicUsize>,
    shown: Arc<AtomicBool>,
}

impl CompilingPipelines {
    pub fn count(&self) -> usize {
        self.creating.load(Ordering::Relaxed)
    }

    pub fn waiting_draws(&self) -> usize {
        self.waiting.load(Ordering::Relaxed)
    }

    pub fn shadows_pending(&self) -> usize {
        self.shadows.load(Ordering::Relaxed) + self.bakes.load(Ordering::Relaxed)
    }

    pub(crate) fn set_shadow_work(&self, pending: usize) {
        self.shadows.store(pending, Ordering::Relaxed);
    }

    pub(crate) fn set_bake_work(&self, pending: usize) {
        self.bakes.store(pending, Ordering::Relaxed);
    }

    /// Once a map is shown, a pipeline still compiling stalls the frame instead of its draw being skipped.
    pub fn set_shown(&self, shown: bool) {
        self.shown.store(shown, Ordering::Relaxed);
    }
}

#[derive(Resource, Default, PartialEq)]
pub struct LoadHold(pub bool);

pub(crate) struct CompilingPipelinesPlugin;

impl Plugin for CompilingPipelinesPlugin {
    fn build(&self, app: &mut App) {
        let shared = CompilingPipelines::default();
        app.insert_resource(shared.clone()).init_resource::<LoadHold>().add_systems(PostUpdate, follow_load_hold.before(VisibilitySystems::CheckVisibility));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .insert_resource(shared)
            .add_systems(Render, finish_compiling.in_set(RenderSystems::Render).before(render_system))
            .add_systems(Render, (count_compiling, count_waiting).in_set(RenderSystems::Cleanup));
    }
}

fn follow_load_hold(mut commands: Commands, hold: Res<LoadHold>, cameras: Query<Entity, With<crate::world::components::SceneView>>) {
    if !hold.is_changed() {
        return;
    }
    for camera in &cameras {
        if hold.0 {
            commands.entity(camera).insert(NoCpuCulling);
        } else {
            commands.entity(camera).remove::<NoCpuCulling>();
        }
    }
}

fn finish_compiling(mut cache: ResMut<PipelineCache>, shared: Res<CompilingPipelines>) {
    if shared.shown.load(Ordering::Relaxed) {
        cache.finish_compiling();
    }
}

fn count_compiling(cache: Res<PipelineCache>, shared: Res<CompilingPipelines>) {
    let compiling = cache.pipelines().filter(|pipeline| matches!(pipeline.state, CachedPipelineState::Creating(_))).count();
    shared.creating.store(compiling, Ordering::Relaxed);
}

fn count_waiting(pending: Option<Res<PendingMeshMaterialQueues>>, shared: Res<CompilingPipelines>) {
    let waiting = pending.map_or(0, |queues| queues.0.values().map(|view| view.current_frame.len()).sum());
    shared.waiting.store(waiting, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::world::World;
    use bevy::render::sync_world::MainEntity;
    use bevy::render::view::RetainedViewEntity;

    #[test]
    fn the_scene_camera_culls_nothing_while_the_load_holds() {
        let mut world = World::new();
        world.init_resource::<LoadHold>();
        let camera = world.spawn(crate::world::components::SceneView::default()).id();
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
        assert_eq!(shared.count(), 0);

        for view in world.resource_mut::<PendingMeshMaterialQueues>().0.values_mut() {
            view.current_frame.clear();
        }
        world.run_system_cached(count_waiting).expect("counting once they are drawn");
        assert_eq!(shared.waiting_draws(), 0);
    }
}
