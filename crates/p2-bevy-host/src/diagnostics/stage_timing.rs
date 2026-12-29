use bevy::camera::visibility::VisibleEntities;
use bevy::mesh::Mesh;
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use super::*;

mod tails;

pub struct StageTimingPlugin;

const MAIN_STAGES: [&str; 8] = ["present", "HUD and menus pass", "transforms", "bounds and frusta", "camera culling", "clusters", "cascades and frusta", "light visibility"];
const UPDATE_STAGES: [&str; 2] = ["whole update", "wait for render thread and extract"];
const RENDER_STAGES: [&str; 13] = ["wait for main and extract", "assets and views", "specialize", "views and the wait for a frame", "queue", "phase sort", "prepare resources", "batch phases", "write phase buffers", "collect phase buffers", "resource flush", "bind groups", "render"];
const GRAPH_STAGES: [&str; 5] = ["all cameras", "finish encoders", "submit", "gpu timers", "last submit and present"];
const PASS_STAGES: [&str; 3] = ["shadows and prepass", "main", "post"];
const CLOCK_STAGES: [&[&str]; 5] = [&MAIN_STAGES, &UPDATE_STAGES, &RENDER_STAGES, &GRAPH_STAGES, &PASS_STAGES];

#[derive(Default)]
struct StageClock {
    last: Option<Instant>,
    spent: Vec<f64>,
    latest: [f64; RENDER_STAGES.len()],
    frames: u32,
}

#[derive(Clone, Copy, Default)]
struct DrawGroups {
    opaque: usize,
    masked: usize,
    prepass: usize,
    masked_prepass: usize,
    shadow: usize,
    blended: usize,
    views: usize,
    shadow_views_drawing: usize,
    command_buffers: usize,
    textures: usize,
    buffers: usize,
    bind_groups: usize,
    texture_views: usize,
}

#[derive(Resource, Clone, Default)]
struct StageClocks {
    main: Arc<Mutex<StageClock>>,
    update: Arc<Mutex<StageClock>>,
    render: Arc<Mutex<StageClock>>,
    graph: Arc<Mutex<StageClock>>,
    passes: Arc<Mutex<StageClock>>,
    draw_groups: Arc<Mutex<DrawGroups>>,
}

const MAIN_CLOCK: u8 = 0;
const UPDATE_CLOCK: u8 = 1;
const RENDER_CLOCK: u8 = 2;
const GRAPH_CLOCK: u8 = 3;
const PASS_CLOCK: u8 = 4;

#[derive(Resource)]
struct Clock<const WHICH: u8>(Arc<Mutex<StageClock>>);

#[derive(Resource, Clone, Default)]
struct RenderDrawGroups(Arc<Mutex<DrawGroups>>);

fn tick(clock: &Mutex<StageClock>, stage: Option<usize>, names: &[&str]) {
    let mut clock = clock.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    if let (Some(stage), Some(last)) = (stage, clock.last) {
        if clock.spent.len() <= stage {
            clock.spent.resize(stage + 1, 0.0);
        }
        let ms = now.duration_since(last).as_secs_f64() * 1000.0;
        clock.latest[stage] = ms;
        clock.spent[stage] += ms;
        if let Some(name) = names.get(stage) {
            p2_host::trace_sink::record_span(p2_host::trace_sink::Lane::Stages, name, last, now);
        }
    }
    clock.last = Some(now);
    if stage.is_none() {
        clock.frames += 1;
    }
}

fn mark<const WHICH: u8, const STAGE: i32>(clock: Res<Clock<WHICH>>) {
    tick(&clock.0, usize::try_from(STAGE).ok(), CLOCK_STAGES[usize::from(WHICH)]);
}

fn binned<P: BinnedPhaseItem>(phases: &ViewBinnedRenderPhases<P>) -> usize {
    phases.values().map(|phase| phase.multidrawable_meshes.len() + phase.batchable_meshes.len() + phase.unbatchable_meshes.len() + phase.non_mesh_items.len()).sum()
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn count_draw_groups(
    groups: Res<RenderDrawGroups>,
    opaque: Res<ViewBinnedRenderPhases<Opaque3d>>,
    masked: Res<ViewBinnedRenderPhases<AlphaMask3d>>,
    prepass: Res<ViewBinnedRenderPhases<Opaque3dPrepass>>,
    masked_prepass: Res<ViewBinnedRenderPhases<AlphaMask3dPrepass>>,
    shadow: Res<ViewBinnedRenderPhases<Shadow>>,
    blended: Res<ViewSortedRenderPhases<Transparent3d>>,
    views: Query<(), With<ExtractedView>>,
    (instance, mut frames): (Res<RenderInstance>, Local<u32>),
) {
    let mut groups = groups.0.lock().unwrap_or_else(PoisonError::into_inner);
    groups.opaque = binned(&opaque);
    groups.masked = binned(&masked);
    groups.prepass = binned(&prepass);
    groups.masked_prepass = binned(&masked_prepass);
    groups.shadow = binned(&shadow);
    groups.blended = blended.values().map(|phase| phase.items.len()).sum();
    groups.views = views.iter().len();
    groups.shadow_views_drawing = shadow.values().filter(|phase| !phase.is_empty()).count();
    if p2_host::trace_sink::is_collecting() {
        let counted = [("opaque draws", groups.opaque), ("masked draws", groups.masked), ("prepass draws", groups.prepass), ("masked prepass draws", groups.masked_prepass), ("shadow draws", groups.shadow), ("blended draws", groups.blended), ("views", groups.views)];
        for (name, count) in counted {
            p2_host::trace_sink::counter(name, count as f64);
        }
    }
    *frames = frames.wrapping_add(1);
    if *frames % 30 == 1
        && let Some(report) = instance.generate_report()
    {
        let hub = &report.hub;
        [groups.textures, groups.buffers, groups.bind_groups, groups.texture_views] = [&hub.textures, &hub.buffers, &hub.bind_groups, &hub.texture_views].map(|kind| kind.num_allocated);
    }
}

fn finish_encoders(groups: Res<RenderDrawGroups>, mut pending: ResMut<bevy::render::renderer::PendingCommandBuffers>) {
    groups.0.lock().unwrap_or_else(PoisonError::into_inner).command_buffers = pending.len();
    let finished: Vec<_> = pending.finish().collect();
    pending.push(finished);
}

fn stage_list(clock: &Mutex<StageClock>, names: &[&str], frames: u32) -> String {
    let mut clock = clock.lock().unwrap_or_else(PoisonError::into_inner);
    // The render thread can finish another frame between frames_of and this lock.
    let frames = f64::from(if names == RENDER_STAGES { clock.frames } else { frames }.max(1));
    let mut list: Vec<String> = names.iter().zip(&clock.spent).map(|(name, spent)| format!("{name} {:.2}", spent / frames)).collect();
    if names == RENDER_STAGES && clock.spent.len() >= 11 {
        list.push(format!("resource preparation {:.2}", preparation(&clock.spent) / frames));
        list.push(format!("sort and prepare {:.2}", combined(&clock.spent) / frames));
    }
    clock.spent.clear();
    clock.frames = 0;
    list.join(", ")
}

fn preparation(stages: &[f64]) -> f64 {
    stages[6..10].iter().sum()
}

fn combined(stages: &[f64]) -> f64 {
    stages[5] + preparation(stages) + stages[10]
}

fn frames_of(clock: &Mutex<StageClock>) -> u32 {
    clock.lock().unwrap_or_else(PoisonError::into_inner).frames
}

pub(super) fn a_second_passed(since: &mut f32, delta: f32) -> bool {
    *since += delta;
    *since >= 1.0
}

#[derive(Default)]
pub struct FrameWindow {
    seconds: f32,
    frames: u32,
    shortest: f32,
    longest: f32,
}

pub fn log_frame_times(mut times: ResMut<FrameTimes>, time: Res<Time<Real>>, mut since: Local<FrameWindow>) {
    let delta = time.delta_secs();
    if since.frames == 0 {
        (since.shortest, since.longest) = (delta, delta);
    }
    since.frames += 1;
    (since.shortest, since.longest) = (since.shortest.min(delta), since.longest.max(delta));
    if !a_second_passed(&mut since.seconds, delta) {
        return;
    }
    let frames = f64::from(since.frames);
    let jobs = std::mem::take(&mut times.vm_frames);
    let ticks = std::mem::take(&mut times.vm_steps);
    let dropped = std::mem::take(&mut times.vm_dropped);
    if ticks != jobs || !dropped.is_zero() {
        bevy::log::info!("VM scheduling: {jobs} jobs, {ticks} steps, {:.2} ms dropped", dropped.as_secs_f64() * 1000.0);
    }
    let per_tick = f64::from(ticks.max(1));
    let ms = |time: &std::time::Duration| time.as_secs_f64() * 1000.0;
    let list = |parts: &mut dyn Iterator<Item = (&str, std::time::Duration)>, per: f64| {
        parts.map(|(name, time)| format!("{name} {:.2}", ms(&time) / per)).collect::<Vec<_>>().join(", ")
    };
    bevy::log::info!(
        "{} frames {:.2} to {:.2} ms, {ticks} game ticks; per frame (ms), main thread: {}; per game tick (ms), vm thread: {}",
        since.frames,
        since.shortest * 1000.0,
        since.longest * 1000.0,
        list(&mut times.totals.iter().map(|(n, t)| (*n, *t)), frames),
        list(&mut times.vm_totals.iter().map(|(n, t)| (*n, *t)), per_tick)
    );
    let sampled = std::mem::take(&mut times.profiled_ticks);
    if sampled > 0 {
        let mut vm: Vec<_> = times.vm_parts.drain().collect();
        vm.sort_by(|(a, a_total), (b, b_total)| b_total.cmp(a_total).then_with(|| a.cmp(b)));
        bevy::log::info!("vm tick by class and phase (ms per profiled job, {sampled} of {jobs}, overlapping): {}", list(&mut vm.iter().take(16).map(|(n, t)| (n.as_str(), *t)), f64::from(sampled)));
    }
    if let Some(mut slowest) = times.take_slowest() {
        slowest.main.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
        slowest.vm.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
        let named: std::time::Duration = slowest.main.iter().map(|(_, time)| *time).sum();
        bevy::log::info!(
            "slowest frame {:.2} ms: main thread: {}, rest (Bevy, render) {:.2}; its vm frame: {}{}",
            ms(&slowest.length),
            list(&mut slowest.main.iter().take(6).map(|(n, t)| (*n, *t)), 1.0),
            ms(&slowest.length.saturating_sub(named)),
            list(&mut slowest.vm.iter().map(|(n, t)| (*n, *t)), 1.0),
            if slowest.profile.is_empty() {
                String::new()
            } else {
                format!("; vm tick: {}", list(&mut slowest.profile.iter().take(8).map(|(n, t)| (n.as_str(), *t)), 1.0))
            }
        );
    }
    times.totals.clear();
    times.vm_totals.clear();
    *since = Default::default();
}

fn log_stage_timing(clocks: Res<StageClocks>, spans: Option<Res<SystemSpans>>, time: Res<Time<Real>>, mut since: Local<f32>) {
    if a_second_passed(&mut since, time.delta_secs()) {
        *since = 0.0;
        let render_frames = frames_of(&clocks.render);
        let main_frames = frames_of(&clocks.main);
        let spans = spans.map(|spans| spans.take_second(60, 10, main_frames)).unwrap_or_default();
        if !spans.slowest.is_empty() {
            let list = |systems: &[(Arc<str>, f64, f64)]| systems.iter().map(|(name, ms, _)| format!("{name} {ms:.3}")).collect::<Vec<_>>().join(", ");
            bevy::log::info!("systems ms per frame, all threads: {}", list(&spans.slowest));
            bevy::log::info!("longest single run of a system this second (ms): {}", list(&spans.longest));
        }
        if !spans.wgpu.is_empty() {
            let list: Vec<String> = spans.wgpu.iter().map(|(name, ms, runs)| format!("{} {ms:.3} ({runs:.1})", name.strip_prefix(WGPU).unwrap_or(name))).collect();
            bevy::log::info!("wgpu ms per frame (calls a frame), all threads, nested scopes overlap: {}", list.join(", "));
        }
        let update = stage_list(&clocks.update, &UPDATE_STAGES, main_frames);
        let main = stage_list(&clocks.main, &MAIN_STAGES, main_frames);
        let render = stage_list(&clocks.render, &RENDER_STAGES, render_frames);
        let graph = stage_list(&clocks.graph, &GRAPH_STAGES, render_frames);
        bevy::log::info!("cpu ms per frame: {update}; {main}; render world: {render}; of render: {graph}; recording: {}", stage_list(&clocks.passes, &PASS_STAGES, render_frames));
    }
}

pub(super) fn settings_line(settings: &Settings) -> String {
    format!(
        "modern {}, shadow quality {}, distance {}, softness {}, contact {}, ao {}, indirect {}, anti-aliasing {}, AA quality {}, render scale {}%, filtering {}, bloom {}, sharpen {}, relief {}, specular {}, msaa {}",
        settings.modern_graphics(),
        settings.modern_level(ModernLevel::ShadowQuality),
        settings.modern_level(ModernLevel::ShadowDistance),
        settings.modern_level(ModernLevel::ShadowSoftness),
        settings.modern_level(ModernLevel::ContactShadows),
        settings.modern_level(ModernLevel::Ao),
        settings.modern_level(ModernLevel::Indirect),
        settings.modern_level(ModernLevel::AntiAliasing),
        settings.modern_level(ModernLevel::AaQuality),
        settings.render_percent(),
        settings.modern_level(ModernLevel::Filtering),
        settings.modern_level(ModernLevel::Bloom),
        settings.modern_level(ModernLevel::Sharpen),
        settings.modern_effect(MODERN_RELIEF),
        settings.modern_effect(MODERN_SPECULAR),
        settings.msaa_samples()
    )
}

// Runs every frame so `Changed` covers one frame, but walks the tables once a second.
fn sample_transforms(
    time: Res<Time<Real>>,
    mut since: Local<f32>,
    local: Query<(), bevy::ecs::query::Changed<Transform>>,
    global: Query<(Has<Mesh3d>, Has<FollowActor>, Has<FollowBone>, Has<bevy::ecs::hierarchy::ChildOf>), bevy::ecs::query::Changed<bevy::transform::components::GlobalTransform>>,
) {
    if !a_second_passed(&mut since, time.delta_secs()) {
        return;
    }
    *since = 0.0;
    let start = Instant::now();
    let local_count = local.iter().count();
    let (mut total, mut mesh, mut actor, mut bone, mut child) = (0, 0, 0, 0, 0);
    for (m, a, b, c) in &global {
        total += 1;
        mesh += usize::from(m);
        actor += usize::from(a);
        bone += usize::from(b);
        child += usize::from(c);
    }
    bevy::log::info!("transform sample: {local_count} local, {total} global changes, overlapping groups: meshes {mesh}, follow actor {actor}, follow bone {bone}, children {child}, sample {} us", start.elapsed().as_micros());
}

fn log_scene_counts(
    clocks: Res<StageClocks>,
    settings: Option<Res<Settings>>,
    time: Res<Time<Real>>,
    (meshes, culled): (Query<(&ViewVisibility, Has<FollowActor>, Has<FollowBone>, Has<StaticActor>), With<Mesh3d>>, Query<&InheritedVisibility, Without<NoCpuCulling>>),
    (cameras, windows): (Query<&Camera>, Query<&Window>),
    mover_casts: Option<Res<p2_render::lighting::lamps::MoverCasts>>,
    mut since: Local<f32>,
) {
    if let Some(settings) = settings.as_ref().filter(|settings| settings.is_changed()) {
        bevy::log::info!("settings: {}", settings_line(settings));
    }
    if !a_second_passed(&mut since, time.delta_secs()) {
        return;
    }
    *since = 0.0;
    let shown = |visible: &ViewVisibility| visible.get();
    let window = windows.iter().next().map_or([0, 0], |window| [window.physical_width(), window.physical_height()]);
    let DrawGroups { opaque, masked, prepass, masked_prepass, shadow, blended, views, shadow_views_drawing, command_buffers, textures, buffers, bind_groups, texture_views } = *clocks.draw_groups.lock().unwrap_or_else(PoisonError::into_inner);
    let movers = meshes.iter().filter(|(_, actor, bone, fixed)| (*actor || *bone) && !*fixed);
    let (lamp_lit, most_on_a_lamp) = mover_casts.map_or((0, 0), |casts| casts.counts());
    let (movers_all, movers_shown) = movers.fold((0, 0), |(all, on), (visible, ..)| (all + 1, on + usize::from(shown(visible))));
    bevy::log::info!(
        "scene: {} mesh entities, {} of them shown, movers {movers_all} with {movers_shown} shown; culling walks {} entities a camera, {} not hidden; {views} views, {shadow_views_drawing} shadow views with something to draw; {} cameras active, {command_buffers} command buffers submitted; window {} x {}; draw groups: opaque {opaque}, masked {masked}, prepass {prepass}, masked prepass {masked_prepass}, shadow {shadow}, blended {blended}; lamp-shadowed movers {lamp_lit}, {most_on_a_lamp} on the lamp with the most; live on the GPU: textures {textures}, buffers {buffers}, bind groups {bind_groups}, texture views {texture_views}",
        meshes.iter().len(),
        meshes.iter().filter(|(visible, ..)| shown(visible)).count(),
        culled.iter().len(),
        culled.iter().filter(|inherited| inherited.get()).count(),
        cameras.iter().filter(|camera| camera.is_active).count(),
        window[0],
        window[1],
    );
}

fn log_frame_stats(
    time: Res<Time<Real>>,
    mut since: Local<f32>,
    layer: Option<Res<p2_render::effects::liquids::layer::LayerFrame>>,
    particles: Option<Res<p2_render::effects::particle_frame::DrawnParticles>>,
    simulations: Option<Res<Particles>>,
    mut totals: Local<[usize; 13]>,
) {
    if let Some(frame) = layer.as_deref().filter(|frame| frame.capacity > 0) {
        totals[0] += 1;
        totals[1] += frame.active.len();
        totals[2] += frame.sources.len();
        totals[3] = totals[3].max(frame.sources.len());
        totals[4] += frame.cleared.len();
        for (sum, n) in totals[5..].iter_mut().zip(frame.route_stats.into_iter().chain(frame.stream_stats)) {
            *sum += n;
        }
    }
    if !a_second_passed(&mut since, time.delta_secs()) {
        return;
    }
    *since = 0.0;
    let [samples, tiles, sources, peak, cleared, floor, wall, misses, evicted, arcs, contacts, matched, beads] = std::mem::take(&mut *totals);
    if samples != 0 {
        use p2_render::effects::particle_frame::LiquidRole;
        let mut trails = 0;
        let mut drawn = 0;
        for actor in particles.iter().flat_map(|p| &p.actors) {
            if actor.liquid.is_some_and(|liquid| matches!(liquid.role, LiquidRole::Trail | LiquidRole::Flow)) {
                trails += 1;
                drawn += usize::from(actor.drawn && actor.overlay.is_none());
            }
        }
        let avg = |n: usize| n as f64 / samples as f64;
        if arcs != 0 {
            bevy::log::info!("Modern streams over {samples} frames: {arcs} arcs, {contacts} surface contacts, {matched} matched script hits, {beads} impact beads");
        }
        bevy::log::info!("liquid routes per frame: floor hits {:.1}, wall hits {:.1}, misses {:.1}, evictions {:.2}", avg(floor), avg(wall), avg(misses), avg(evicted));
        bevy::log::info!(
            "liquids over {samples} frames: active tiles {:.1}, sources {:.1} (peak {peak}), slots cleared {:.1} per frame, trail actors now {trails} ({drawn} drawn)",
            avg(tiles), avg(sources), avg(cleared)
        );
    }
    if let Some(simulations) = simulations {
        let a = simulations.trail_activity();
        bevy::log::info!("trail emitter bounds at sample: reused={} unsupported={} invalidated={} scaling={} expiring={} moving={}", a.stationary, a.unsupported, a.invalidated, a.scaling, a.expiring, a.moving);
        bevy::log::info!(
            "trail activity: {} tracked, {} undrawn, {} cacheable, {} awaiting removal, {} disabled or past inactivity timeout",
            a.total, a.undrawn, a.cached, a.retiring, a.inactive
        );
        bevy::log::info!(
            "undrawn trails: {} no timeout, {} counting down, {} draining after kill, {} empty",
            a.no_timeout, a.counting_down, a.draining, a.empty
        );
    }
    let (frames, stats) = p2_host::frame_stats::take();
    for group in p2_host::frame_stats::Group::ALL {
        let line: Vec<String> = stats.iter().filter(|(stat, ..)| stat.group() == group).map(|(stat, average, most)| format!("{} {average:.1}/{most}", stat.name())).collect();
        bevy::log::info!("{} a frame (average/most over {frames} render frames): {}", group.name(), line.join(", "));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DrawnKind {
    Lightmapped,
    VertexLit,
    Actor,
    Terrain,
    TerrainLayer,
    Particle,
    Standard,
    Other,
}

impl DrawnKind {
    const ALL: [Self; 8] = [Self::Lightmapped, Self::VertexLit, Self::Actor, Self::Terrain, Self::TerrainLayer, Self::Particle, Self::Standard, Self::Other];

    fn name(self) -> &'static str {
        match self {
            Self::Lightmapped => "lightmapped",
            Self::VertexLit => "vertex lit",
            Self::Actor => "actor",
            Self::Terrain => "terrain",
            Self::TerrainLayer => "terrain layer",
            Self::Particle => "particle",
            Self::Standard => "standard",
            Self::Other => "other",
        }
    }
}

type DrawnMaterials = (
    Has<MeshMaterial3d<p2_render::world::lightmapped::LightmappedMaterial>>,
    Has<MeshMaterial3d<p2_render::world::mesh_light::MeshLitMaterial>>,
    Has<MeshMaterial3d<p2_render::lighting::actor_light::ActorLitMaterial>>,
    Has<MeshMaterial3d<p2_render::world::terrain_material::TerrainMaterial>>,
    Has<MeshMaterial3d<p2_render::world::terrain_material::TerrainLayerMaterial>>,
    Has<MeshMaterial3d<p2_render::effects::particle_material::ParticleMaterial>>,
    Has<MeshMaterial3d<StandardMaterial>>,
);

fn drawn_kind((lightmapped, vertex_lit, actor, terrain, layer, particle, standard): (bool, bool, bool, bool, bool, bool, bool)) -> DrawnKind {
    [(lightmapped, DrawnKind::Lightmapped), (vertex_lit, DrawnKind::VertexLit), (actor, DrawnKind::Actor), (terrain, DrawnKind::Terrain), (layer, DrawnKind::TerrainLayer), (particle, DrawnKind::Particle), (standard, DrawnKind::Standard)]
        .into_iter()
        .find_map(|(has, kind)| has.then_some(kind))
        .unwrap_or(DrawnKind::Other)
}

#[derive(Resource, Clone, Default)]
struct MeshTriangles(Arc<Mutex<FxHashMap<bevy::asset::AssetId<Mesh>, usize>>>);

const TRIANGLES_EVERY_FRAMES: u32 = 60;

fn count_mesh_triangles(meshes: Res<bevy::render::render_asset::RenderAssets<bevy::render::mesh::RenderMesh>>, shared: Res<MeshTriangles>, mut frames: Local<u32>) {
    *frames += 1;
    if !(*frames).is_multiple_of(TRIANGLES_EVERY_FRAMES) {
        return;
    }
    let mut held = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
    held.clear();
    held.extend(meshes.iter().map(|(id, mesh)| {
        let corners = match mesh.buffer_info {
            bevy::render::mesh::RenderMeshBufferInfo::Indexed { count, .. } => count,
            bevy::render::mesh::RenderMeshBufferInfo::NonIndexed => mesh.vertex_count,
        };
        (id, corners as usize / 3)
    }));
}

fn log_drawn_kinds(
    time: Res<Time<Real>>,
    triangles: Res<MeshTriangles>,
    drawn: Query<(&ViewVisibility, &Mesh3d, DrawnMaterials)>,
    cameras: Query<(&Camera, &VisibleEntities, Has<SceneView>, Has<p2_render::world::view::ChildCamera>)>,
    mut since: Local<f32>,
) {
    if !a_second_passed(&mut since, time.delta_secs()) {
        return;
    }
    *since = 0.0;
    let triangles = triangles.0.lock().unwrap_or_else(PoisonError::into_inner);
    let mut counts = [(0usize, 0usize); DrawnKind::ALL.len()];
    for (visible, mesh, materials) in &drawn {
        if !visible.get() {
            continue;
        }
        let shown_triangles = triangles.get(&mesh.id()).copied().unwrap_or(0);
        let at = DrawnKind::ALL.iter().position(|&kind| kind == drawn_kind(materials)).unwrap_or(0);
        counts[at].0 += 1;
        counts[at].1 += shown_triangles;
    }
    let kinds: Vec<String> = DrawnKind::ALL.iter().zip(counts).filter(|(_, (shown, _))| *shown > 0).map(|(kind, (shown, triangles))| format!("{} {shown} ({}k triangles)", kind.name(), triangles / 1000)).collect();
    let views: Vec<String> = cameras
        .iter()
        .filter(|(camera, ..)| camera.is_active)
        .map(|(camera, visible, scene, child)| format!("{}#{} {}", if scene { "scene" } else if child { "mirror" } else { "other" }, camera.order, visible.len(std::any::TypeId::of::<Mesh3d>())))
        .collect();
    bevy::log::info!("shown meshes by material: {}; meshes each active camera keeps: {}", kinds.join(", "), views.join(", "));
}
#[cfg(any(feature = "gpu-timers", debug_assertions))]
#[derive(Default)]
struct GpuPassSums {
    seen: Option<Instant>,
    frames: usize,
    spent: FxHashMap<String, f64>,
    synced: Vec<Instant>,
}

#[cfg(any(feature = "gpu-timers", debug_assertions))]
impl GpuPassSums {
    fn add(&mut self, store: &DiagnosticsStore) {
        let seen = self.seen;
        self.synced.clear();
        for diagnostic in store.iter() {
            let Some(name) = diagnostic.path().as_str().strip_prefix("render/").and_then(|path| path.strip_suffix("/elapsed_gpu")) else {
                continue;
            };
            for sample in diagnostic.measurements().filter(|sample| seen.is_some_and(|seen| sample.time > seen)) {
                *self.spent.entry(name.to_owned()).or_default() += sample.value;
                self.synced.push(sample.time);
            }
            self.seen = self.seen.max(diagnostic.measurements().last().map(|sample| sample.time));
        }
        self.synced.sort_unstable();
        self.synced.dedup();
        self.frames += self.synced.len();
    }
}

#[cfg(any(feature = "gpu-timers", debug_assertions))]
fn log_gpu_timing(store: Option<Res<DiagnosticsStore>>, clock: Option<Res<p2_render::gpu::frame_timer::GpuFrameClock>>, time: Res<Time<Real>>, mut since: Local<f32>, mut sums: Local<GpuPassSums>) {
    if let Some(store) = store {
        sums.add(&store);
    }
    if !a_second_passed(&mut since, time.delta_secs()) {
        return;
    }
    *since = 0.0;
    let frames_read = std::mem::take(&mut sums.frames).max(1) as f64;
    let mut list: Vec<(f64, String)> = sums.spent.drain().map(|(name, spent)| (spent / frames_read, name)).collect();
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut rank = 0;
    let (shown, rest): (Vec<_>, Vec<_>) = list.into_iter().partition(|(_, name)| {
        rank += 1;
        rank <= 14 || name == p2_render::lighting::lamps::LAMP_SHADOW_SPAN
    });
    let shown: Vec<String> = shown.iter().map(|(ms, name)| format!("{name} {ms:.2}")).collect();
    let rest_ms: f64 = rest.iter().map(|(ms, _)| ms).sum();
    let whole = clock.map(|clock| clock.take()).filter(|times| times.frames > 0);
    let whole = whole.map_or_else(String::new, |times| format!("; whole frame from first to last command {:.2} ({} frames read)", times.milliseconds / f64::from(times.frames), times.frames));
    bevy::log::info!("gpu ms per frame by pass, nested passes overlap: {}; {} other passes {rest_ms:.2}{whole}", shown.join(", "), rest.len());
}

impl Plugin for StageTimingPlugin {
    fn build(&self, app: &mut App) {
        use bevy::camera::CameraUpdateSystems;
        use bevy::camera::visibility::VisibilitySystems as Visibility;
        use bevy::light::SimulationLightSystems as Light;
        use bevy::transform::TransformSystems;
        use crate::play::PlaySystems;
        use p2_render::world::view::SceneViewSystems;
        use bevy::render::RenderSystems as Stage;
        use bevy_egui::EguiPostUpdateSet;
        let frame_tails = std::env::var_os("P2_FRAME_TAILS").is_none_or(|value| value != "0");
        if frame_tails {
            tails::install(app);
        }
        let clocks = StageClocks::default();
        let render_clock = Clock::<RENDER_CLOCK>(clocks.render.clone());
        let graph_clock = Clock::<GRAPH_CLOCK>(clocks.graph.clone());
        let pass_clock = Clock::<PASS_CLOCK>(clocks.passes.clone());
        let draw_groups = RenderDrawGroups(clocks.draw_groups.clone());
        app.insert_resource(Clock::<MAIN_CLOCK>(clocks.main.clone()));
        app.insert_resource(Clock::<UPDATE_CLOCK>(clocks.update.clone()));
        app.insert_resource(clocks);
        #[cfg(any(feature = "gpu-timers", debug_assertions))]
        {
            if !app.is_plugin_added::<RenderDiagnosticsPlugin>() {
                app.add_plugins(RenderDiagnosticsPlugin);
            }
            app.add_plugins(p2_render::gpu::frame_timer::FrameTimerPlugin);
            app.add_systems(Update, log_gpu_timing);
        }
        let triangles = MeshTriangles::default();
        app.insert_resource(triangles.clone());
        app.add_systems(Update, (log_stage_timing, log_scene_counts, log_frame_times, log_frame_stats, log_drawn_kinds));
        #[cfg(all(debug_assertions, not(feature = "profile")))]
        if frame_tails {
            app.world_mut().get_resource_or_init::<FrameTimes>().vm_profile = VmProfile::Sampled;
        }
        #[cfg(feature = "profile")]
        {
            app.world_mut().get_resource_or_init::<FrameTimes>().vm_profile = VmProfile::TickByClass;
        }
        app.add_systems(First, mark::<UPDATE_CLOCK, 1>);
        app.add_systems(Last, (sample_transforms, mark::<UPDATE_CLOCK, 0>).chain());
        app.add_systems(
            PostUpdate,
            (
                mark::<MAIN_CLOCK, -1>.before(PlaySystems::Present),
                mark::<MAIN_CLOCK, 0>.after(PlaySystems::Present).before(EguiPostUpdateSet::EndPass),
                mark::<MAIN_CLOCK, 1>.after(EguiPostUpdateSet::EndPass).after(SceneViewSystems::Overlays).before(TransformSystems::Propagate),
                mark::<MAIN_CLOCK, 2>.after(TransformSystems::Propagate).before(Visibility::CalculateBounds).before(Visibility::UpdateFrusta).before(Visibility::VisibilityPropagate),
                mark::<MAIN_CLOCK, 3>.after(Visibility::CalculateBounds).after(Visibility::UpdateFrusta).after(Visibility::VisibilityPropagate).before(Visibility::CheckVisibility),
                mark::<MAIN_CLOCK, 4>.after(Visibility::CheckVisibility).after(CameraUpdateSystems).before(Light::AssignLightsToClusters),
                mark::<MAIN_CLOCK, 5>.after(Light::AssignLightsToClusters).before(Light::UpdateDirectionalLightCascades),
                mark::<MAIN_CLOCK, 6>.after(Light::UpdateLightFrusta).before(Light::CheckLightVisibility),
                mark::<MAIN_CLOCK, 7>.after(Light::CheckLightVisibility),
            ),
        );
        let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) else { return };
        render.insert_resource(render_clock);
        render.insert_resource(graph_clock);
        render.insert_resource(pass_clock);
        render.insert_resource(draw_groups);
        render.insert_resource(triangles);
        render.add_systems(bevy::render::Render, count_mesh_triangles.in_set(Stage::Cleanup));
        render.add_systems(bevy::render::Render, count_draw_groups.after(Stage::PhaseSort).before(Stage::Render));
        if frame_tails {
            render.add_systems(bevy::render::Render, tails::count_views.after_ignore_deferred(Stage::PhaseSort).before_ignore_deferred(Stage::Render));
            render.add_systems(bevy::render::Render, tails::finish_render_sample.after(Stage::Cleanup).before(Stage::PostCleanup));
        } else {
            render.add_systems(bevy::render::Render, p2_host::frame_stats::close_frame.after(Stage::Cleanup).before(Stage::PostCleanup));
        }
        render.add_systems(
            RenderGraph,
            (
                mark::<GRAPH_CLOCK, -1>.before(RenderGraphSystems::Begin),
                (mark::<GRAPH_CLOCK, 0>, finish_encoders, mark::<GRAPH_CLOCK, 1>).chain().after(RenderGraphSystems::Render).before(RenderGraphSystems::Submit),
                mark::<GRAPH_CLOCK, 2>.after(RenderGraphSystems::Submit).before(RenderGraphSystems::Finish),
                mark::<GRAPH_CLOCK, 3>.after(RenderGraphSystems::Finish),
            ),
        );
        render.add_systems(
            Core3d,
            (
                mark::<PASS_CLOCK, -1>.before(Core3dSystems::Prepass),
                mark::<PASS_CLOCK, 0>.after(Core3dSystems::Prepass).before(Core3dSystems::MainPass),
                mark::<PASS_CLOCK, 1>.after(Core3dSystems::MainPass).before(Core3dSystems::EarlyPostProcess),
                mark::<PASS_CLOCK, 2>.after(Core3dSystems::PostProcess),
            ),
        );
        render.add_systems(
            bevy::render::Render,
            (
                mark::<RENDER_CLOCK, 0>.before(Stage::ExtractCommands),
                mark::<RENDER_CLOCK, 1>.after(Stage::CreateViews).before(Stage::Specialize),
                mark::<RENDER_CLOCK, 2>.after(Stage::Specialize).before(Stage::PrepareViews),
                mark::<RENDER_CLOCK, 3>.after(Stage::PrepareViews).before(Stage::Queue),
                mark::<RENDER_CLOCK, 4>.after(Stage::QueueSweep).before(Stage::PhaseSort),
                mark::<RENDER_CLOCK, 5>.after_ignore_deferred(Stage::PhaseSort).before_ignore_deferred(Stage::PrepareResources).before_ignore_deferred(mark::<RENDER_CLOCK, 6>),
                mark::<RENDER_CLOCK, 6>.after_ignore_deferred(Stage::PrepareResources).before_ignore_deferred(Stage::PrepareResourcesBatchPhases).before_ignore_deferred(mark::<RENDER_CLOCK, 7>),
                mark::<RENDER_CLOCK, 7>.after_ignore_deferred(Stage::PrepareResourcesBatchPhases).before_ignore_deferred(Stage::PrepareResourcesWritePhaseBuffers).before_ignore_deferred(mark::<RENDER_CLOCK, 8>),
                mark::<RENDER_CLOCK, 8>.after_ignore_deferred(Stage::PrepareResourcesWritePhaseBuffers).before_ignore_deferred(Stage::PrepareResourcesCollectPhaseBuffers).before_ignore_deferred(mark::<RENDER_CLOCK, 9>),
                mark::<RENDER_CLOCK, 9>.after_ignore_deferred(Stage::PrepareResourcesCollectPhaseBuffers).before_ignore_deferred(Stage::PrepareResourcesFlush).before_ignore_deferred(mark::<RENDER_CLOCK, 10>),
                mark::<RENDER_CLOCK, 10>.after(Stage::PrepareResourcesFlush).before(Stage::PrepareBindGroups),
                mark::<RENDER_CLOCK, 11>.after(Stage::PrepareBindGroups).before(Stage::Render),
                mark::<RENDER_CLOCK, 12>.after(Stage::Render).before(Stage::Cleanup),
                mark::<GRAPH_CLOCK, 4>.after(Stage::Render).before(Stage::Cleanup),
                mark::<RENDER_CLOCK, -1>.after(Stage::PostCleanup),
            ),
        );
    }
}
