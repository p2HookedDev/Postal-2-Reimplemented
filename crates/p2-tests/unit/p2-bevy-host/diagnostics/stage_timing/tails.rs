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
    let first = Pacing::at(at(15), report, 1, Pacing::default(), None);
    assert_eq!((first.age, first.job, first.input, first.repeats), (Some(4.0), Some(8.0), Some(15.0), 0));
    let next = Pacing::at(at(21), report, 0, first, None);
    assert_eq!((next.age, next.job, next.input, next.repeats), (Some(10.0), None, None, 1));
    assert_eq!(Pacing::at(at(24), report, 0, next, None).repeats, 2);
    let loading = Pacing::at(at(31), None, 0, next, None);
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

#[test]
fn a_mixed_window_keeps_gameplay_and_each_paused_cursor_separate() {
    let now = Instant::now();
    let at = |ms| now + std::time::Duration::from_millis(ms);
    let play = Some(crate::play::ReportTiming { first_input: Some(at(1)), submitted: at(2), finished: at(4) });
    let menu = Some(crate::play::ReportTiming { first_input: Some(at(8)), submitted: at(9), finished: at(18) });
    let mut previous = Pacing::default();
    let mut frames = VecDeque::new();
    let mut scratch = Vec::new();
    for (ms, report, ticks, paused) in [
        (5, play, 1, None), (6, play, 0, None), (7, play, 0, None),
        (20, menu, 1, Some(Pointer::Drawn)), (25, menu, 0, Some(Pointer::Drawn)),
        (33, menu, 1, Some(Pointer::System)), (38, menu, 1, Some(Pointer::Captured)),
        (40, None, 0, None),
    ] {
        let pacing = Pacing::at(at(ms), report, ticks, previous, paused);
        frames.push_back(Sample { pacing, ..Default::default() });
        previous = pacing;
    }
    let gameplay = pacing_summary(&frames, &mut scratch, None).unwrap();
    assert!(gameplay.starts_with("frames=3 reused=2 longest_repeat=2 "));
    assert!(gameplay.contains("input_to_first_extract=Some([4.00, 4.00, 4.00, 4.00])"));
    let paused = paused_pacing(&frames, &mut scratch);
    assert!(paused.starts_with(" paused[Drawn] frames=2 reused=1 longest_repeat=1 "));
    assert!(paused.contains("report_age_at_extract=[2.00, 7.00, 7.00, 7.00] job=Some([9.00, 9.00, 9.00, 9.00]) input_to_first_extract=Some([12.00, 12.00, 12.00, 12.00])"));
    for pointer in [Pointer::System, Pointer::Captured] {
        assert!(paused.contains(&format!(" paused[{pointer:?}] frames=1 reused=0 longest_repeat=0 ")));
    }
    assert!(!paused.contains('\n'));
    let only_menus = frames.split_off(3);
    assert!(paused_pacing(&frames, &mut scratch).is_empty());
    assert!(pacing_summary(&only_menus, &mut scratch, None).is_none());
}
