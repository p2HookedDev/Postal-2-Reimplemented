use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bevy::app::{App, Plugin};
use bevy::app::PostUpdate;
use bevy::camera::visibility::{NoCpuCulling, VisibilitySystems};
use bevy::ecs::prelude::{Commands, Entity, Has, Or, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::pbr::PendingMeshMaterialQueues;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor};
use bevy::shader::{ShaderCacheError, ShaderDefVal};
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
            .init_resource::<PipelineProgress>()
            .add_systems(Render, start_pipelines.after(RenderSystems::Queue).before(RenderSystems::PhaseSort))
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

#[derive(Resource, Default)]
pub(super) struct PipelineProgress {
    known: usize,
    frame: u64,
    shown: bool,
    watching: Vec<InPlay>,
    last_report: Option<Instant>,
}

struct InPlay {
    id: usize,
    frame: u64,
    at: Instant,
    at_reveal: Option<usize>,
    previous: usize,
}

impl InPlay {
    fn new(id: usize, frame: u64, at: Instant, at_reveal: Option<usize>) -> Self {
        Self { id, frame, at, at_reveal, previous: at_reveal.unwrap_or_default() }
    }

    fn observe(&mut self, now: usize) -> (usize, bool) {
        let first = self.at_reveal == Some(self.previous) && now > self.previous;
        let delta = now.saturating_sub(self.previous);
        self.previous = now;
        (delta, first)
    }

    fn skipped(&self) -> usize {
        self.previous.saturating_sub(self.at_reveal.unwrap_or_default())
    }
}

fn start_pipelines(mut cache: ResMut<PipelineCache>, shared: Res<CompilingPipelines>, mut progress: ResMut<PipelineProgress>) {
    let started = Instant::now();
    cache.process_queue();
    if started.elapsed() > SLOW_START {
        bevy::log::warn!("pipelines: {} started in {:.0} ms", cache.pipelines().count().saturating_sub(progress.known), started.elapsed().as_secs_f64() * 1000.0);
    }
    progress.visibility(&cache, shared.shown(), started);
    progress.requests(&cache, started);
}

impl PipelineProgress {
    fn visibility(&mut self, cache: &PipelineCache, shown: bool, at: Instant) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        self.watching.clear();
        if !shown {
            return;
        }
        for id in cache.waiting_pipelines().filter(|&id| id < self.known) {
            let Some(pipeline) = cache.pipelines().nth(id) else { continue };
            if pending_pipeline(&pipeline.state) {
                self.watching.push(InPlay::new(id, self.frame, at, Some(pipeline.skipped_phase_items())));
            }
        }
        if !self.watching.is_empty() {
            bevy::log::info!("pipelines: {} pending at reveal on render frame {}", self.watching.len(), self.frame);
        }
    }

    fn requests(&mut self, cache: &PipelineCache, at: Instant) {
        let known = self.known;
        self.known = cache.pipelines().count();
        if !self.shown || known == self.known {
            return;
        }
        for (id, pipeline) in cache.pipelines().enumerate().skip(known) {
            let (label, defs) = described(&pipeline.descriptor);
            if diagnostic(label, &defs) {
                bevy::log::info!("pipelines: diagnostic capture requested {label}");
                continue;
            }
            self.watching.push(InPlay::new(id, self.frame, at, None));
            p2_host::frame_stats::add(p2_host::frame_stats::Stat::LatePipelines, 1);
            report_request(id, self.frame, pipeline, "requested in play");
        }
    }

    fn completed(&mut self, cache: &PipelineCache) {
        let mut skips = 0;
        self.watching.retain_mut(|entry| {
            let id = entry.id;
            let Some(pipeline) = cache.pipelines().nth(id) else { return false };
            let (delta, first) = entry.observe(pipeline.skipped_phase_items());
            skips += delta;
            if first {
                report_request(id, self.frame, pipeline, "first skip after reveal");
            }
            if pending_pipeline(&pipeline.state) {
                return true;
            }
            let ready = matches!(pipeline.state, CachedPipelineState::Ok(_));
            if entry.at_reveal.is_none() || entry.skipped() != 0 || !ready {
                let status = if ready { "ready" } else { "failed" };
                bevy::log::info!("pipelines: #{id} {status} frame {} after {} render frames ({:.2} ms observed), {} phase items skipped in play",
                    self.frame, self.frame - entry.frame, entry.at.elapsed().as_secs_f64() * 1000.0, entry.skipped());
            }
            false
        });
        if skips != 0 {
            p2_host::frame_stats::add(p2_host::frame_stats::Stat::PipelineSkips, skips as u64);
        }
        self.frame += 1;
    }
}

fn diagnostic(label: &str, defs: &[&ShaderDefVal]) -> bool {
    label == "screenshot-to-screen" || defs.iter().any(|d| matches!(d, ShaderDefVal::Bool(name, true) if name == "DEBUG_VIEWS"))
}

fn report_request(id: usize, frame: u64, pipeline: &bevy::render::render_resource::CachedPipeline, reason: &str) {
    let (label, defs) = described(&pipeline.descriptor);
    let at = pipeline.requested_by;
    let file = at.file().rsplit(['/', '\\']).next().unwrap_or(at.file());
    let line = at.line();
    if let PipelineDescriptor::RenderPipelineDescriptor(render) = &pipeline.descriptor {
        let fragment = render.fragment.as_ref().map(|stage| (stage.shader.id(), &stage.entry_point, &stage.targets));
        let depth = render.depth_stencil.as_ref().map(|s| (s.format, s.depth_write_enabled, s.depth_compare));
        bevy::log::warn!("pipelines: {reason} #{id} {label} frame={frame} from={file}:{line} vertex={:?} buffers={:?} fragment={fragment:?} primitive={:?} samples={} depth={depth:?} {defs:?}",
            (render.vertex.shader.id(), &render.vertex.entry_point), render.vertex.buffers, render.primitive, render.multisample.count);
    } else {
        bevy::log::warn!("pipelines: {reason} #{id} {label} frame={frame} from={file}:{line} {defs:?}");
    }
}

fn pending_pipeline(state: &CachedPipelineState) -> bool {
    matches!(state, CachedPipelineState::Queued | CachedPipelineState::Creating(_)
        | CachedPipelineState::Err(ShaderCacheError::ShaderNotLoaded(_) | ShaderCacheError::ShaderImportNotYetAvailable))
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

pub(super) fn count_compiling(cache: Res<PipelineCache>, shared: Res<CompilingPipelines>, mut progress: ResMut<PipelineProgress>) {
    progress.requests(&cache, Instant::now());
    progress.completed(&cache);
    let report = !progress.shown && progress.last_report.is_none_or(|at| at.elapsed() >= Duration::from_secs(1));
    let mut families = std::collections::BTreeMap::new();
    let (mut queued, mut creating) = (0, 0);
    for id in cache.waiting_pipelines() {
        let Some(pipeline) = cache.pipelines().nth(id) else { continue };
        if !pending_pipeline(&pipeline.state) {
            continue;
        }
        if matches!(pipeline.state, CachedPipelineState::Creating(_)) {
            creating += 1;
        } else {
            queued += 1;
        }
        if report {
            let name = match &pipeline.descriptor {
                PipelineDescriptor::RenderPipelineDescriptor(d) => &d.label,
                PipelineDescriptor::ComputePipelineDescriptor(d) => &d.label,
                PipelineDescriptor::MeshPipelineDescriptor(d) => &d.label,
            };
            *families.entry(name.as_deref().unwrap_or("unnamed")).or_insert(0usize) += 1;
        }
    }
    shared.creating.store(queued + creating, Ordering::Relaxed);
    if queued + creating == 0 {
        progress.last_report = None;
    } else if report {
        progress.last_report = Some(Instant::now());
        bevy::log::info!("loading pipeline backlog: queued {queued}, compiling {creating}, families {families:?}");
    }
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
}
