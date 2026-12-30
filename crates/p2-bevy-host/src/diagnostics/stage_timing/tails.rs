use super::*;
use bevy::diagnostic::FrameCount;
use bevy::render::RenderApp;
use p2_host::frame_stats::{self, Stat};
use p2_render::asset_churn::AssetWrites;
use p2_render::gpu::compiling::CompilingPipelines;
use p2_unreal::Pointer;
use std::collections::VecDeque;

const LIMIT: usize = 2048;
const SPIKE_MS: f64 = 4.0;

#[derive(Default, Clone, Copy)]
struct Sample {
    main: u32,
    render: u64,
    vm: u64,
    ticks: u64,
    pacing: Pacing,
    wait: Option<f64>,
    extract: f64,
    ms: f64,
    stages: [f64; RENDER_STAGES.len()],
    graph: [f64; GRAPH_STAGES.len()],
    atlas: [u64; 4],
    world: [u64; 5],
    groups: [usize; 5],
    command_buffers: usize,
    blended: usize,
    views: usize,
    cameras: [(u64, usize, usize); 8],
    camera_count: usize,
    writes: Option<[u32; 4]>,
    pending: Option<(usize, usize)>,
    particles: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Default)]
struct Pacing {
    paused: Option<Pointer>,
    age: Option<f64>,
    job: Option<f64>,
    input: Option<f64>,
    repeats: u32,
}

impl Pacing {
    // Input starts at host collection, not device polling.
    fn at(now: Instant, report: Option<crate::play::ReportTiming>, ticks: u64, previous: Self, paused: Option<Pointer>) -> Self {
        let Some(report) = report else { return Self::default() };
        let elapsed = |at| now.saturating_duration_since(at).as_secs_f64() * 1000.0;
        let fresh = ticks > 0;
        Self {
            paused,
            age: Some(elapsed(report.finished)),
            job: fresh.then(|| report.finished.saturating_duration_since(report.submitted).as_secs_f64() * 1000.0),
            input: if fresh { report.first_input.map(elapsed) } else { None },
            repeats: if fresh { 0 } else if paused == previous.paused { previous.repeats.saturating_add(1) } else { 1 },
        }
    }
}

#[derive(Resource, Default)]
pub(super) struct Pending {
    sample: Sample,
    ready: bool,
}

#[derive(Resource, Default)]
struct History {
    wait_start: Option<Instant>,
    frames: VecDeque<Sample>,
    dropped: usize,
    elapsed: f64,
    since_report: f64,
}

impl History {
    fn push(&mut self, mut sample: Sample, next: u32, ms: f64) {
        if next != sample.main.wrapping_add(1) || !ms.is_finite() || ms <= 0.0 {
            self.dropped += 1;
            return;
        }
        if self.frames.len() == LIMIT {
            if let Some(oldest) = self.frames.pop_front() {
                self.elapsed -= oldest.ms;
            }
            self.dropped += 1;
        }
        sample.ms = ms;
        self.elapsed += ms;
        self.since_report += ms;
        self.frames.push_back(sample);
    }
}

// The outer callback waits for the render world. The inner one executes extraction.
pub(super) fn install(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    app.init_resource::<History>().add_systems(Update, report);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(outer) = app.get_sub_app_mut(bevy::render::pipelined_rendering::RenderExtractApp)
        && let Some(mut receive) = outer.take_extract()
    {
        outer.set_extract(move |main, sub| {
            main.resource_mut::<History>().wait_start = Some(Instant::now());
            receive(main, sub);
        });
    }
    let render = app.sub_app_mut(RenderApp);
    render.init_resource::<Pending>();
    let Some(mut extract) = render.take_extract() else { return };
    render.set_extract(move |main, sub| {
        let start = Instant::now();
        let wait = main.resource_mut::<History>().wait_start.take().map(|t| (start - t).as_secs_f64() * 1000.0);
        let begin = Instant::now();
        extract(main, sub);
        let elapsed = begin.elapsed().as_secs_f64() * 1000.0;
        let mut pending = sub.resource_mut::<Pending>();
        let prev = pending.sample;
        let id = main.get_resource::<FrameCount>().map_or(prev.main.wrapping_add(1), |id| id.0);
        // The previous frame's render work can overlap this update, so never sum the two.
        if pending.ready {
            let ms = main.get_resource::<Time<Real>>().map_or(0.0, |time| time.delta_secs_f64() * 1000.0);
            main.resource_mut::<History>().push(prev, id, ms);
        } else if prev.render != 0 {
            main.resource_mut::<History>().dropped += 1;
        }
        let vm = main.get_resource::<FrameTimes>().map_or(0, |t| t.vm_reports);
        let ticks = vm.wrapping_sub(prev.vm);
        let world = main.get_resource::<Play>().and_then(Play::world);
        let report = world.and_then(crate::play::PlayWorld::report_timing);
        let paused = world.filter(|w| w.game_paused()).map(crate::play::PlayWorld::pointer);
        let pacing = Pacing::at(start, report, ticks, prev.pacing, paused);
        if ticks > 0 && world.and_then(crate::play::PlayWorld::weapon_shot).is_some() && p2_host::trace_sink::is_collecting() {
            use p2_host::trace_sink::counter;
            counter("shot frame", f64::from(id));
            if let Some(age) = pacing.age {
                counter("shot VM ready to extract ms", age);
            }
            if let Some(input) = pacing.input {
                counter("shot input batch to extract ms", input);
            }
            if let Some(job) = pacing.job {
                counter("shot VM job ms", job);
            }
        }
        pending.ready = false;
        pending.sample = Sample {
            main: id,
            render: prev.render.wrapping_add(1),
            vm,
            ticks,
            pacing,
            wait,
            extract: elapsed,
            writes: main.get_resource::<AssetWrites>().map(|writes| writes.0),
            particles: main.get_resource::<Particles>().map(Particles::particle_counts),
            ..Default::default()
        };
    });
}

pub(super) fn finish_render_sample(
    mut pending: ResMut<Pending>,
    clock: Res<Clock<RENDER_CLOCK>>,
    graph: Res<Clock<GRAPH_CLOCK>>,
    groups: Res<RenderDrawGroups>,
    pipelines: Option<Res<CompilingPipelines>>,
) {
    let sample = &mut pending.sample;
    sample.stages = clock.0.lock().unwrap_or_else(PoisonError::into_inner).latest;
    {
        let mut graph = graph.0.lock().unwrap_or_else(PoisonError::into_inner);
        sample.graph.copy_from_slice(&graph.latest[..GRAPH_STAGES.len()]);
        graph.latest.fill(0.0);
    }
    let groups = *groups.0.lock().unwrap_or_else(PoisonError::into_inner);
    sample.groups = [groups.opaque, groups.masked, groups.prepass, groups.masked_prepass, groups.shadow];
    sample.command_buffers = groups.command_buffers;
    sample.blended = groups.blended;
    sample.views = groups.views;
    sample.pending = pipelines.map(|p| (p.count(), p.waiting_draws()));
    sample.atlas = [Stat::AtlasCpuMicros, Stat::AtlasPlanMicros, Stat::AtlasListMicros, Stat::AtlasSubmitMicros].map(frame_stats::current);
    sample.world = [Stat::WorldCullBytes, Stat::WorldBindGroups, Stat::RecordBytes, Stat::RecordSaved, Stat::LiquidSourceBytes].map(frame_stats::current);
    pending.ready = true;
    frame_stats::close_frame();
}

fn percentiles(values: &mut [f64]) -> Option<[f64; 4]> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    Some([50, 95, 99, 100].map(|p| values[(values.len() * p).div_ceil(100) - 1]))
}

pub(super) fn count_views(
    mut pending: ResMut<Pending>,
    views: Query<(&ExtractedView, &bevy::render::view::RenderVisibleEntities)>,
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
) {
    let sample = &mut pending.sample;
    for (view, visible) in &views {
        let id = view.retained_view_entity;
        if let Some(slot) = sample.cameras.get_mut(sample.camera_count) {
            let meshes = visible.get::<Mesh3d>().map_or(0, |v| v.entities_cpu_culling.len() + v.entities_gpu_culling.len());
            *slot = (id.main_entity.to_bits(), meshes, phases.get(&id).map_or(0, |p| p.items.len()));
        }
        sample.camera_count += 1;
    }
}

fn pacing_summary(frames: &VecDeque<Sample>, scratch: &mut Vec<f64>, paused: Option<Pointer>) -> Option<String> {
    let samples = frames.iter().map(|s| s.pacing).filter(|p| p.paused == paused && p.age.is_some());
    let mut distribution = |get: fn(Pacing) -> Option<f64>| {
        scratch.clear();
        scratch.extend(samples.clone().filter_map(get));
        percentiles(scratch)
    };
    let age = distribution(|p| p.age)?;
    let job = distribution(|p| p.job);
    let input = distribution(|p| p.input);
    let active = samples.clone().count();
    let repeated = samples.clone().filter(|p| p.repeats > 0).count();
    let streak = samples.map(|p| p.repeats).max().unwrap_or(0);
    Some(format!("frames={active} reused={repeated} longest_repeat={streak} ms[p50,p95,p99,max] report_age_at_extract={age:.2?} job={job:.2?} input_to_first_extract={input:.2?}"))
}

fn paused_pacing(frames: &VecDeque<Sample>, scratch: &mut Vec<f64>) -> String {
    use std::fmt::Write;
    let mut summary = String::new();
    if frames.iter().any(|s| s.pacing.paused.is_some()) {
        for pointer in [Pointer::Drawn, Pointer::System, Pointer::Captured] {
            if let Some(stats) = pacing_summary(frames, scratch, Some(pointer)) {
                let _ = write!(summary, " paused[{pointer:?}] {stats}");
            }
        }
    }
    summary
}

fn peak_frames(frames: &VecDeque<Sample>, maxima: [f64; 3]) -> impl Iterator<Item = (usize, [bool; 3])> {
    let [frame, prepare, flush] = maxima;
    let peaks = [
        (frame > 16.67).then(|| frames.iter().rposition(|s| s.ms >= frame)).flatten(),
        (prepare >= SPIKE_MS).then(|| frames.iter().rposition(|s| preparation(&s.stages) >= prepare)).flatten(),
        (flush >= SPIKE_MS).then(|| frames.iter().rposition(|s| s.stages[10] >= flush)).flatten(),
    ];
    peaks.into_iter().enumerate().filter_map(move |(offset, peak)| {
        let index = peak?;
        if peaks[..offset].contains(&peak) {
            return None;
        }
        Some((index, peaks.map(|other| other == peak)))
    })
}

fn report(mut history: ResMut<History>, mut scratch: Local<Vec<f64>>) {
    if history.since_report < 1000.0 || history.frames.is_empty() {
        return;
    }
    let mut distribution = |get: fn(&Sample) -> f64| {
        scratch.clear();
        scratch.extend(history.frames.iter().map(get));
        percentiles(&mut scratch).unwrap_or_default()
    };
    let frame = distribution(|s| s.ms);
    let sort = distribution(|s| s.stages[5]);
    let prepare = distribution(|s| preparation(&s.stages));
    let flush = distribution(|s| s.stages[10]);
    let over = [8.33, 16.67, 33.33].map(|limit| history.frames.iter().filter(|s| s.ms > limit).count());
    let paused = paused_pacing(&history.frames, &mut scratch);
    bevy::log::info!(
        "frame tails n={} dropped={} window_ms={:.2} over[8.33,16.67,33.33]={over:?} ms[p50,p95,p99,max] frame={frame:.2?} sort={sort:.2?} prepare={prepare:.2?} flush={flush:.2?}{paused}",
        history.frames.len(), history.dropped, history.elapsed
    );
    if let Some(gameplay) = pacing_summary(&history.frames, &mut scratch, None) {
        bevy::log::info!("gameplay pacing {gameplay}");
    }
    for (index, [slow, peak_prepare, peak_flush]) in peak_frames(&history.frames, [frame[3], prepare[3], flush[3]]) {
        let s = &history.frames[index];
        let event = if slow { "slow frame" } else { "render spike" };
        let peaks = match (peak_prepare, peak_flush) {
            (true, true) => "prepare+flush",
            (true, false) => "prepare",
            (false, true) => "flush",
            (false, false) => "none",
        };
        bevy::log::info!(
            "{event} main={} render={} vm_report={} ticks={} report_age_ms={:.2?} repeats={} frame_ms={:.2} handoff_wait_ms={:.2?} extract_ms={:.2} queue/sort/resources/batch/write/collect/flush/bind/render_ms={:.2?} record/finish/submit/timers/present_ms={:.2?} views={} blended={} cameras={}[entity,mesh_candidates,blended]={:?} modified[mesh,image,actor,material]={:?} world[cull_bytes,groups,sprite_bytes,skipped_bytes,liquid_bytes]={:?} pipelines[creating,waiting_draws]={:?} particles[actors,live]={:?} atlas_us[cpu,plan,list,encode]={:?} peaks={peaks} prepare_ms={:.2} flush_ms={:.2} groups[opaque,masked,prepass,masked_prepass,shadow]={:?} command_buffers={} gpu=async/unpaired",
            s.main, s.render, s.vm, s.ticks, s.pacing.age, s.pacing.repeats, s.ms, s.wait, s.extract, &s.stages[4..], s.graph, s.views, s.blended, s.camera_count, &s.cameras[..s.camera_count.min(s.cameras.len())], s.writes, s.world, s.pending, s.particles, s.atlas, preparation(&s.stages), s.stages[10], s.groups, s.command_buffers
        );
    }
    history.elapsed = 0.0;
    history.since_report = 0.0;
    history.frames.clear();
    history.dropped = 0;
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/diagnostics/stage_timing/tails.rs"]
mod tests;
