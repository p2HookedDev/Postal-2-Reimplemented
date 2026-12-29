use super::*;
use bevy::diagnostic::FrameCount;
use bevy::render::RenderApp;
use p2_host::frame_stats::{self, Stat};
use p2_render::asset_churn::AssetWrites;
use p2_render::gpu::compiling::CompilingPipelines;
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
    age: Option<f64>,
    job: Option<f64>,
    input: Option<f64>,
    repeats: u32,
}

impl Pacing {
    // Input starts at host collection, not device polling.
    fn at(now: Instant, report: Option<crate::play::ReportTiming>, ticks: u64, previous: Self) -> Self {
        let Some(report) = report else { return Self::default() };
        let elapsed = |at| now.saturating_duration_since(at).as_secs_f64() * 1000.0;
        let fresh = ticks > 0;
        Self {
            age: Some(elapsed(report.finished)),
            job: fresh.then(|| report.finished.saturating_duration_since(report.submitted).as_secs_f64() * 1000.0),
            input: if fresh { report.first_input.map(elapsed) } else { None },
            repeats: if fresh { 0 } else { previous.repeats.saturating_add(1) },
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
        let pacing = Pacing::at(start, report, ticks, prev.pacing);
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

fn report_pacing(frames: &VecDeque<Sample>, scratch: &mut Vec<f64>) {
    let mut distribution = |get: fn(&Pacing) -> Option<f64>| {
        scratch.clear();
        scratch.extend(frames.iter().filter_map(|s| get(&s.pacing)));
        percentiles(scratch)
    };
    let Some(age) = distribution(|p| p.age) else { return };
    let job = distribution(|p| p.job);
    let input = distribution(|p| p.input);
    let active = frames.iter().filter(|s| s.pacing.age.is_some()).count();
    let repeated = frames.iter().filter(|s| s.pacing.repeats > 0).count();
    let streak = frames.iter().map(|s| s.pacing.repeats).max().unwrap_or(0);
    bevy::log::info!("gameplay pacing frames={active} reused={repeated} longest_repeat={streak} ms[p50,p95,p99,max] report_age_at_extract={age:.2?} job={job:.2?} input_to_first_extract={input:.2?}");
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
    bevy::log::info!(
        "frame tails n={} dropped={} window_ms={:.2} over[8.33,16.67,33.33]={over:?} ms[p50,p95,p99,max] frame={frame:.2?} sort={sort:.2?} prepare={prepare:.2?} flush={flush:.2?}",
        history.frames.len(), history.dropped, history.elapsed
    );
    report_pacing(&history.frames, &mut scratch);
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
mod tests {
    use super::*;

    fn sample(ms: f64, prepare: f64, flush: f64) -> Sample {
        let mut sample = Sample { ms, ..Default::default() };
        sample.stages[6..10].fill(prepare / 4.0);
        sample.stages[10] = flush;
        sample
    }

    #[test]
    fn report_the_actual_resource_spikes_even_when_the_long_frame_has_neither() {
        let window = VecDeque::from([sample(43.06, 1.64, 2.10), sample(15.51, 10.31, 0.49), sample(12.0, 1.78, 8.33)]);
        let rows: Vec<_> = peak_frames(&window, [43.06, 10.31, 8.33]).collect();
        assert_eq!(rows, [(0, [true, false, false]), (1, [false, true, false]), (2, [false, false, true])]);
    }

    #[test]
    fn coincident_peaks_emit_one_row_and_ties_pick_the_last_sample() {
        let window = VecDeque::from([sample(18.0, 4.0, 6.0), sample(18.0, 4.0, 6.0)]);
        assert_eq!(peak_frames(&window, [18.0, 4.0, 6.0]).collect::<Vec<_>>(), [(1, [true, true, true])]);
        let fast = VecDeque::from([sample(7.0, 4.0, 2.0)]);
        assert_eq!(peak_frames(&fast, [7.0, 4.0, 2.0]).collect::<Vec<_>>(), [(0, [false, true, false])]);
        let quiet = VecDeque::from([sample(16.67, 3.999, 3.999)]);
        assert_eq!(peak_frames(&quiet, [16.67, 3.999, 3.999]).count(), 0);
    }

    #[test]
    fn report_age_keeps_growing_but_input_is_counted_once() {
        let start = Instant::now();
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let report = Some(crate::play::ReportTiming { first_input: Some(start), submitted: at(3), finished: at(11) });
        let first = Pacing::at(at(15), report, 1, Pacing::default());
        assert_eq!((first.age, first.job, first.input, first.repeats), (Some(4.0), Some(8.0), Some(15.0), 0));
        let next = Pacing::at(at(21), report, 0, first);
        assert_eq!((next.age, next.job, next.input, next.repeats), (Some(10.0), None, None, 1));
        assert_eq!(Pacing::at(at(24), report, 0, next).repeats, 2);
        let loading = Pacing::at(at(31), None, 0, next);
        assert_eq!((loading.age, loading.repeats), (None, 0));
    }

    #[test]
    fn nearest_rank_handles_empty_single_and_boundaries() {
        assert_eq!(percentiles(&mut []), None);
        assert_eq!(percentiles(&mut [3.0]), Some([3.0; 4]));
        let mut values: Vec<_> = (1..=100).rev().map(f64::from).collect();
        assert_eq!(percentiles(&mut values), Some([50.0, 95.0, 99.0, 100.0]));
        assert_eq!(percentiles(&mut [4.0, 2.0, 1.0, 3.0]), Some([2.0, 4.0, 4.0, 4.0]));
    }

    #[test]
    fn history_rejects_gaps_and_keeps_latest_across_wrap() {
        let mut h = History::default();
        h.push(Sample::default(), 2, 20.0);
        h.push(Sample::default(), 1, f64::NAN);
        h.push(Sample { main: u32::MAX, ..Default::default() }, 0, 20.0);
        for main in 0..LIMIT as u32 {
            h.push(Sample { main, ..Default::default() }, main + 1, 0.1);
        }
        assert_eq!(h.frames.len(), LIMIT);
        assert_eq!(h.dropped, 3);
        assert!((h.elapsed - LIMIT as f64 * 0.1).abs() < 1e-8);
        assert_eq!(h.frames.front().unwrap().main, 0);
        assert_eq!(h.frames.back().unwrap().main, LIMIT as u32 - 1);
    }

    #[test]
    fn legacy_total_excludes_queue_and_bind_groups() {
        assert_eq!(combined(&[0., 0., 0., 0., 99., 1., 0.5, 0.5, 0.5, 0.5, 4., 99., 99.]), 7.0);
    }

    #[test]
    fn summary_survives_a_window_reset() {
        let clock = Mutex::new(StageClock { frames: 2, spent: vec![0., 0., 0., 0., 30., 2., 1., 1., 1., 1., 8., 50., 70.], ..Default::default() });
        let line = stage_list(&clock, &RENDER_STAGES, 1);
        assert!(line.contains("phase sort 1.00, prepare resources 0.50, batch phases 0.50, write phase buffers 0.50, collect phase buffers 0.50, resource flush 4.00"));
        assert!(line.contains("resource preparation 2.00"));
        assert!(line.contains("sort and prepare 7.00"));
        assert!(stage_list(&clock, &RENDER_STAGES, 2).is_empty());
    }

    #[test]
    fn delayed_delta_pairs_with_previous_extract_and_multiple_ticks() {
        let mut app = App::new();
        app.insert_resource(FrameCount(8)).init_resource::<FrameTimes>().init_resource::<Time<Real>>();
        let mut render = bevy::app::SubApp::new();
        render.set_extract(|main, _| main.resource_mut::<FrameTimes>().vm_reports += 2);
        app.insert_sub_app(RenderApp, render);
        install(&mut app);
        let mut render = app.remove_sub_app(RenderApp).unwrap();
        render.extract(app.world_mut());
        assert!(app.world().resource::<History>().frames.is_empty());
        render.world_mut().resource_mut::<Pending>().ready = true;
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_millis(27));
        app.world_mut().resource_mut::<FrameCount>().0 += 1;
        render.extract(app.world_mut());
        let sample = app.world().resource::<History>().frames[0];
        assert_eq!((sample.main, sample.render, sample.vm, sample.ticks), (8, 1, 2, 2));
        assert_eq!(sample.ms, 27.0);
        assert!(sample.wait.is_none());
        assert_eq!(render.world().resource::<Pending>().sample.vm, 4);
    }
}
