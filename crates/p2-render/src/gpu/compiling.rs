use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use bevy::app::{App, Plugin};
use bevy::app::PostUpdate;
use bevy::camera::visibility::{NoCpuCulling, VisibilitySystems};
use bevy::ecs::prelude::{Commands, Entity, Has, Or, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::pbr::PendingMeshMaterialQueues;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor};
use bevy::shader::ShaderDefVal;
use bevy::render::{Render, RenderApp, RenderSystems};

use crate::world::components::SceneView;
use crate::world::view::ChildCamera;

#[derive(Resource, Clone, Default)]
pub struct CompilingPipelines {
    creating: Arc<AtomicUsize>,
    waiting: Arc<AtomicUsize>,
    world_sections: Arc<AtomicUsize>,
    shadows: Arc<AtomicUsize>,
    bakes: Arc<AtomicUsize>,
    shown: Arc<AtomicBool>,
}

impl CompilingPipelines {
    pub fn count(&self) -> usize {
        self.creating.load(Ordering::Relaxed)
    }

    pub fn waiting_draws(&self) -> usize {
        self.waiting.load(Ordering::Relaxed) + self.world_sections.load(Ordering::Relaxed)
    }

    pub(crate) fn set_world_pending(&self, sections: usize) {
        self.world_sections.store(sections, Ordering::Relaxed);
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

    pub fn set_shown(&self, shown: bool) {
        self.shown.store(shown, Ordering::Relaxed);
    }

    pub(crate) fn shown(&self) -> bool {
        self.shown.load(Ordering::Relaxed)
    }
}

#[derive(Resource, Default, PartialEq)]
pub struct LoadHold(pub bool);

/// Zero-area draws that exercise the real mesh and material layouts during load.
#[derive(Default)]
pub(crate) struct LoadProxies(Vec<Entity>);

impl LoadProxies {
    pub(crate) fn needed(&mut self, commands: &mut Commands, holding: bool) -> bool {
        if !holding {
            for entity in self.0.drain(..) {
                commands.entity(entity).despawn();
            }
        }
        holding && self.0.is_empty()
    }

    pub(crate) fn add<M: bevy::pbr::Material>(
        &mut self, commands: &mut Commands, meshes: &mut bevy::asset::Assets<bevy::mesh::Mesh>, mut mesh: bevy::mesh::Mesh, material: bevy::asset::Handle<M>,
    ) -> Entity {
        mesh.insert_indices(bevy::mesh::Indices::U32(vec![0; 3]));
        let entity = commands.spawn((
            bevy::mesh::Mesh3d(meshes.add(mesh)),
            bevy::pbr::MeshMaterial3d(material),
            bevy::camera::visibility::NoFrustumCulling,
            bevy::light::NotShadowCaster,
        )).id();
        self.0.push(entity);
        entity
    }
}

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
            .add_systems(Render, start_pipelines.after(RenderSystems::PrepareBindGroups).before(RenderSystems::Render))
            .add_systems(Render, (count_compiling, count_waiting).in_set(RenderSystems::Cleanup));
    }
}

fn follow_load_hold(mut commands: Commands, hold: Res<LoadHold>, cameras: Query<(Entity, Has<NoCpuCulling>), Or<(With<SceneView>, With<ChildCamera>)>>) {
    for (camera, unculled) in &cameras {
        if hold.0 && !unculled {
            commands.entity(camera).insert(NoCpuCulling);
        } else if !hold.0 && unculled {
            commands.entity(camera).remove::<NoCpuCulling>();
        }
    }
}

const SLOW_START: Duration = Duration::from_millis(50);

fn start_pipelines(mut cache: ResMut<PipelineCache>, shared: Res<CompilingPipelines>) {
    let (started, known) = (std::time::Instant::now(), cache.pipelines().count());
    cache.process_queue();
    if started.elapsed() > SLOW_START {
        bevy::log::warn!("pipelines: {} started in {:.0} ms", cache.pipelines().count() - known, started.elapsed().as_secs_f64() * 1000.0);
    }
    if shared.shown() {
        for pipeline in cache.pipelines().skip(known) {
            let (label, defs) = described(&pipeline.descriptor);
            bevy::log::warn!("pipelines: built in play, its draws wait for it: {label} {defs:?}");
        }
    }
}

fn described(descriptor: &PipelineDescriptor) -> (&str, Vec<&ShaderDefVal>) {
    match descriptor {
        PipelineDescriptor::RenderPipelineDescriptor(render) => {
            let defs = render.vertex.shader_defs.iter().chain(render.fragment.iter().flat_map(|fragment| &fragment.shader_defs)).collect();
            (render.label.as_deref().unwrap_or_default(), defs)
        }
        PipelineDescriptor::ComputePipelineDescriptor(compute) => (compute.label.as_deref().unwrap_or_default(), compute.shader_defs.iter().collect()),
        PipelineDescriptor::MeshPipelineDescriptor(mesh) => (mesh.label.as_deref().unwrap_or_default(), Vec::new()),
    }
}

fn count_compiling(cache: Res<PipelineCache>, shared: Res<CompilingPipelines>) {
    let compiling = cache.pipelines().filter(|pipeline| matches!(pipeline.state, CachedPipelineState::Queued | CachedPipelineState::Creating(_))).count();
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
}
