use super::*;

static SERIAL: Mutex<()> = Mutex::new(());

#[test]
fn nothing_is_kept_outside_a_recording_and_each_thread_gets_its_tracks() {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    record_span(Lane::Work, "before", now, now);
    start_recording();
    record_span(Lane::Work, "main work", now, now);
    record_span(Lane::Stages, "main stage", now, now);
    std::thread::Builder::new().name("helper".into()).spawn(move || record_span(Lane::Work, "helper work", now, now)).unwrap().join().unwrap();
    counter("draws", 3.0);
    let recording = stop_recording();
    record_span(Lane::Work, "after", now, now);
    let named: Vec<(&str, &str)> = recording.spans.iter().map(|span| (&*span.name, recording.tracks[span.track as usize].as_str())).collect();
    let main = std::thread::current().name().unwrap_or_default().to_owned();
    assert!(named.contains(&("main work", main.as_str())), "{named:?}");
    assert!(named.contains(&("main stage", format!("{main} stages").as_str())), "{named:?}");
    assert!(named.contains(&("helper work", "helper")), "{named:?}");
    assert!(!named.iter().any(|(name, _)| ["before", "after"].contains(name)), "{named:?}");
    assert_eq!(recording.counters.len(), 1);
    assert!(sink().recording.spans.is_empty());
}

#[test]
fn the_live_view_keeps_each_frames_totals_but_no_timeline_and_forgets_old_frames() {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    set_live(true);
    record_span(Lane::Work, "tick", at(1), at(3));
    record_span(Lane::Work, "tick", at(4), at(5));
    record_frame(at(0), at(10));
    record_span(Lane::Work, "tick", at(12), at(13));
    record_frame(at(10), at(20));
    let snapshot = live_snapshot();
    let tick = |frame: usize| snapshot.frame_spans[frame].iter().find(|((_, name), _)| &**name == "tick").map(|(_, total)| (total.runs, total.total));
    assert_eq!((tick(0), tick(1)), (Some((2, Duration::from_millis(3))), Some((1, Duration::from_millis(1)))));
    assert!(snapshot.spans.is_empty());
    record_frame(at(20), at(20) + 3 * LIVE_WINDOW);
    assert_eq!(live_snapshot().frames.len(), 1);
    set_live(false);
    assert!(sink().recording.frames.is_empty());
}
