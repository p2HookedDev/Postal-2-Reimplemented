use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bevy::app::{App, Plugin};
use bevy::app::PostUpdate;
use bevy::camera::visibility::{NoCpuCulling, VisibilityRange, VisibilitySystems};
use bevy::ecs::prelude::{Commands, Entity, Has, Or, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::pbr::{MeshPipelineKey, PendingMeshMaterialQueues};
use bevy::render::render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor, PipelineTimings, RenderPipelineDescriptor, TextureFormat};
use bevy::shader::{ShaderCacheError, ShaderDefVal};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderSystems};

use p2_host::settings::{ModernLevel, Settings};
use rustc_hash::FxHashMap;
use crate::effects::particle_material::PARTICLE_SHADER;
use crate::gpu::shaders::ShaderDef;
use crate::world::components::SceneView;
use crate::world::view::ChildCamera;

pub(crate) const VIEW_OUTPUT_BITS: MeshPipelineKey = MeshPipelineKey::COLOR_TARGET_FORMAT_RESERVED_BITS.union(MeshPipelineKey::MSAA_RESERVED_BITS);

#[derive(Resource, Clone, Default)]
pub struct CompilingPipelines {
    creating: Arc<AtomicUsize>,
    waiting: Arc<AtomicUsize>,
    world_sections: Arc<AtomicUsize>,
    shadows: Arc<AtomicUsize>,
    bakes: Arc<AtomicUsize>,
    shown: Arc<AtomicBool>,
    other_mode: Arc<AtomicBool>,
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

    pub fn other_mode_pending(&self) -> bool {
        self.other_mode.load(Ordering::Relaxed)
    }

    pub(crate) fn set_other_mode_pending(&self, pending: bool) {
        self.other_mode.store(pending, Ordering::Relaxed);
    }
}

#[derive(Resource, Default, PartialEq)]
pub struct LoadHold(pub bool);

impl LoadHold {
    pub fn fades(&self, settings: Option<&Settings>) -> bool {
        self.0 && settings.is_some_and(|settings| settings.modern_level(ModernLevel::FadeIn) > 0)
    }
}

pub const PROXY_FADE: VisibilityRange = VisibilityRange { start_margin: 0.0..0.0, end_margin: 1.0e6..1.0e6 + 1.0, use_aabb: false };

/// Zero-area draws that exercise the real mesh and material layouts during load.
#[derive(Default)]
pub(crate) struct LoadProxies(Vec<Entity>);

impl LoadProxies {
    pub(crate) fn clear(&mut self, commands: &mut Commands) {
        for entity in self.0.drain(..) {
            commands.entity(entity).despawn();
        }
    }

    pub(crate) fn needed(&mut self, commands: &mut Commands, holding: bool) -> bool {
        if !holding {
            self.clear(commands);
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
            .init_gpu_resource::<PipelineProgress>()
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
    load_start: usize,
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
    fn load_report<'a>(&self, pipelines: impl Iterator<Item = (&'a PipelineDescriptor, Option<&'a PipelineTimings>)>) -> LoadReport {
        let mut report = LoadReport::default();
        let ready = pipelines.take(self.known).skip(self.load_start).filter_map(|(descriptor, timing)| {
            report.request(descriptor);
            timing
        });
        report.ready = CompileCosts::sum(ready);
        report
    }

    fn visibility(&mut self, cache: &PipelineCache, shown: bool, at: Instant) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        self.watching.clear();
        if !shown {
            self.load_start = self.known;
            return;
        }
        let LoadReport { requested, dithered, particles, ready: costs } = self.load_report(cache.pipelines().map(|pipeline| (&pipeline.descriptor, pipeline.timings())));
        bevy::log::info!("pipelines: {requested} new requests during load, {dithered} with distance fade, particles by (format, samples) {particles:?}");
        if costs.count != 0 {
            bevy::log::info!("pipelines: {} new pipelines ready at reveal, {} module slots, summed attempts {costs}", costs.count, cache.shader_module_slots());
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
                if let Some(times) = pipeline.timings() {
                    bevy::log::info!("pipelines: #{id} successful attempt {}", CompileCosts::sum([times]));
                }
            }
            false
        });
        if skips != 0 {
            p2_host::frame_stats::add(p2_host::frame_stats::Stat::PipelineSkips, skips as u64);
        }
        self.frame += 1;
    }
}

#[derive(Default)]
struct LoadReport {
    requested: usize,
    dithered: usize,
    particles: FxHashMap<(TextureFormat, u32), usize>,
    ready: CompileCosts,
}

impl LoadReport {
    fn request(&mut self, descriptor: &PipelineDescriptor) {
        self.requested += 1;
        let PipelineDescriptor::RenderPipelineDescriptor(render) = descriptor else { return };
        if render_defs(render).any(|def| matches!(def, ShaderDefVal::Bool(name, true) if name == ShaderDef::VisibilityRangeDither.name())) {
            self.dithered += 1;
        }
        if let Some(fragment) = &render.fragment
            && fragment.shader.id() == PARTICLE_SHADER.id()
            && let Some(Some(target)) = fragment.targets.first()
        {
            *self.particles.entry((target.format, render.multisample.count)).or_default() += 1;
        }
    }
}

#[derive(Default)]
struct CompileCosts {
    count: usize,
    dispatch: Duration,
    waiting: Duration,
    modules: Duration,
    driver: Duration,
}

impl CompileCosts {
    fn sum<'a>(attempts: impl IntoIterator<Item = &'a PipelineTimings>) -> Self {
        let mut costs = Self::default();
        for times in attempts {
            costs.count += 1;
            costs.dispatch += times.start_delay;
            costs.waiting += times.module_wait;
            costs.modules += times.module_active;
            costs.driver += times.driver;
        }
        costs
    }
}

impl std::fmt::Display for CompileCosts {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        write!(out, "(ms) dispatch {:.2}, module wait {:.2}, module work {:.2}, pipeline creation {:.2}",
            ms(self.dispatch), ms(self.waiting), ms(self.modules), ms(self.driver))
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

fn render_defs(render: &RenderPipelineDescriptor) -> impl Iterator<Item = &ShaderDefVal> {
    render.vertex.shader_defs.iter().chain(render.fragment.iter().flat_map(|fragment| &fragment.shader_defs))
}

fn described(descriptor: &PipelineDescriptor) -> (&str, Vec<&ShaderDefVal>) {
    match descriptor {
        PipelineDescriptor::RenderPipelineDescriptor(render) => (render.label.as_deref().unwrap_or_default(), render_defs(render).collect()),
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
#[path = "../../../p2-tests/unit/p2-render/gpu/compiling.rs"]
mod tests;
