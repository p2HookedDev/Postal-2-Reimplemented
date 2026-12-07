use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use p2_handoff::{FunctionTime, LoggedCall, ObjectId, ScriptFrame};
use rustc_hash::{FxHashMap, FxHashSet};

pub const SPAN_CAP: usize = 2_000_000;
pub const CALL_CAP: usize = 200_000;
pub const LIVE_WINDOW: Duration = Duration::from_secs(5);

static RECORDING: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicBool = AtomicBool::new(false);
static SINK: LazyLock<Mutex<Sink>> = LazyLock::new(Mutex::default);

thread_local! {
    static TRACKS: Cell<Option<[u32; 2]>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Work,
    Stages,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    EmptyMesh,
    Overdraw,
    PortalCap,
}

#[derive(Debug)]
pub struct Span {
    pub track: u32,
    pub name: Arc<str>,
    pub start: Instant,
    pub end: Instant,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SpanTotal {
    pub total: Duration,
    pub runs: u32,
    pub longest: Duration,
}

impl SpanTotal {
    pub fn merge(&mut self, other: Self) {
        (self.total, self.runs, self.longest) = (self.total + other.total, self.runs + other.runs, self.longest.max(other.longest));
    }
}

#[derive(Clone, Debug)]
pub struct Counter {
    pub name: Arc<str>,
    pub at: Instant,
    pub value: f64,
}

#[derive(Clone, Debug)]
pub struct Note {
    pub kind: NoteKind,
    pub at: Instant,
    pub text: String,
    pub actors: Vec<ObjectId>,
    pub value: f64,
}

#[derive(Debug, Default)]
pub struct Recording {
    pub started: Option<Instant>,
    pub ended: Option<Instant>,
    pub tracks: Vec<String>,
    pub frames: Vec<(Instant, Instant)>,
    /// Every frame's span totals, kept past the timeline's cap; one more than `frames` while a frame is open.
    pub frame_spans: Vec<FxHashMap<(u32, Arc<str>), SpanTotal>>,
    pub spans: Vec<Span>,
    pub counters: Vec<Counter>,
    pub calls: Vec<LoggedCall>,
    pub unlogged: FxHashMap<Arc<str>, u64>,
    pub functions: Vec<(Instant, Vec<(Arc<str>, FunctionTime)>)>,
    pub notes: Vec<Note>,
    pub actors: FxHashMap<ObjectId, String>,
    pub dropped_spans: u64,
    pub dropped_calls: u64,
}

#[derive(Default)]
struct Sink {
    recording: Recording,
    tracks: Vec<String>,
    names: FxHashSet<Arc<str>>,
    wanted: FxHashSet<ObjectId>,
}

impl Sink {
    fn intern(&mut self, name: &str) -> Arc<str> {
        if let Some(name) = self.names.get(name) {
            return name.clone();
        }
        let name: Arc<str> = name.into();
        self.names.insert(name.clone());
        name
    }

    fn push_span(&mut self, span: Span) {
        let recording = &mut self.recording;
        let frame = recording.frames.partition_point(|(_, end)| *end <= span.start);
        if recording.frame_spans.len() <= frame {
            recording.frame_spans.resize_with(frame + 1, FxHashMap::default);
        }
        let time = span.end.saturating_duration_since(span.start);
        recording.frame_spans[frame].entry((span.track, span.name.clone())).or_default().merge(SpanTotal { total: time, runs: 1, longest: time });
        if !is_recording() {
            return;
        }
        if recording.spans.len() < SPAN_CAP {
            recording.spans.push(span);
        } else {
            recording.dropped_spans += 1;
        }
    }

    fn forget_before(&mut self, cutoff: Instant) {
        let recording = &mut self.recording;
        let old = recording.frames.partition_point(|(_, end)| *end <= cutoff);
        recording.frames.drain(..old);
        recording.frame_spans.drain(..old.min(recording.frame_spans.len()));
        recording.counters.retain(|counter| counter.at >= cutoff);
        recording.notes.retain(|note| note.at >= cutoff);
        recording.functions.retain(|(at, _)| *at >= cutoff);
    }
}

fn sink() -> MutexGuard<'static, Sink> {
    SINK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn thread_track(lane: Lane) -> u32 {
    let tracks = TRACKS.get().unwrap_or_else(|| {
        let thread = std::thread::current();
        let name = thread.name().map_or_else(|| format!("{:?}", thread.id()), str::to_owned);
        let mut sink = sink();
        let first = u32::try_from(sink.tracks.len()).unwrap_or(u32::MAX - 1);
        sink.tracks.push(name.clone());
        sink.tracks.push(format!("{name} stages"));
        TRACKS.set(Some([first, first + 1]));
        [first, first + 1]
    });
    tracks[lane as usize]
}

pub fn lane_of(track: u32) -> Lane {
    if track.is_multiple_of(2) { Lane::Work } else { Lane::Stages }
}

pub fn is_recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

pub fn is_collecting() -> bool {
    is_recording() || LIVE.load(Ordering::Relaxed)
}

pub fn set_live(on: bool) {
    if LIVE.swap(on, Ordering::Relaxed) && !on && !is_recording() {
        sink().recording = Recording::default();
    }
}

pub fn live_snapshot() -> Recording {
    let sink = sink();
    let recording = &sink.recording;
    let Some(&(_, last)) = recording.frames.last() else { return Recording::default() };
    let first = last.checked_sub(LIVE_WINDOW).map_or(0, |cutoff| recording.frames.partition_point(|(_, end)| *end <= cutoff));
    let started = recording.frames[first].0;
    let kept = |at: Instant| at >= started && at < last;
    Recording {
        started: Some(started),
        ended: Some(last),
        tracks: sink.tracks.clone(),
        frames: recording.frames[first..].to_vec(),
        frame_spans: recording.frame_spans.iter().take(recording.frames.len()).skip(first).cloned().collect(),
        counters: recording.counters.iter().filter(|counter| kept(counter.at)).cloned().collect(),
        functions: recording.functions.iter().filter(|(at, _)| kept(*at)).cloned().collect(),
        notes: recording.notes.iter().filter(|note| kept(note.at)).cloned().collect(),
        actors: recording.actors.clone(),
        ..Recording::default()
    }
}

pub fn start_recording() {
    let mut sink = sink();
    sink.recording = Recording { started: Some(Instant::now()), ..Recording::default() };
    sink.wanted.clear();
    RECORDING.store(true, Ordering::Relaxed);
}

pub fn stop_recording() -> Recording {
    RECORDING.store(false, Ordering::Relaxed);
    let mut sink = sink();
    let mut recording = std::mem::take(&mut sink.recording);
    recording.ended = Some(Instant::now());
    recording.tracks.clone_from(&sink.tracks);
    recording
}

pub fn record_span(lane: Lane, name: &str, start: Instant, end: Instant) {
    if !is_collecting() {
        return;
    }
    let track = thread_track(lane);
    let mut sink = sink();
    let name = sink.intern(name);
    sink.push_span(Span { track, name, start, end });
}

pub fn record_frame(start: Instant, end: Instant) {
    if !is_collecting() {
        return;
    }
    let mut sink = sink();
    sink.recording.frames.push((start, end));
    let stale = sink.recording.frames.first().is_some_and(|&(_, first)| end.saturating_duration_since(first) > 2 * LIVE_WINDOW);
    if stale
        && !is_recording()
        && let Some(cutoff) = end.checked_sub(LIVE_WINDOW)
    {
        sink.forget_before(cutoff);
    }
}

pub fn counter(name: &str, value: f64) {
    if !is_collecting() {
        return;
    }
    let at = Instant::now();
    let mut sink = sink();
    let name = sink.intern(name);
    sink.recording.counters.push(Counter { name, at, value });
}

pub fn note(kind: NoteKind, text: String, actors: Vec<ObjectId>, value: f64) {
    if !is_collecting() {
        return;
    }
    let mut sink = sink();
    let Sink { recording, wanted, .. } = &mut *sink;
    wanted.extend(actors.iter().filter(|actor| !recording.actors.contains_key(actor)));
    recording.notes.push(Note { kind, at: Instant::now(), text, actors, value });
}

pub fn wanted_actors() -> Vec<ObjectId> {
    if !is_collecting() {
        return Vec::new();
    }
    sink().wanted.drain().collect()
}

pub fn name_actors(names: impl IntoIterator<Item = (ObjectId, String)>) {
    sink().recording.actors.extend(names);
}

pub fn script_frame(frame: Option<ScriptFrame>, functions: &[(String, FunctionTime)]) {
    if !is_collecting() {
        return;
    }
    let track = thread_track(Lane::Work);
    let mut sink = sink();
    if let Some(frame) = frame {
        for slice in frame.slices {
            sink.push_span(Span { track, name: slice.name, start: slice.start, end: slice.end });
        }
        let recording = &mut sink.recording;
        let room = CALL_CAP.saturating_sub(recording.calls.len());
        recording.dropped_calls += frame.calls.len().saturating_sub(room) as u64;
        recording.calls.extend(frame.calls.into_iter().take(room));
        for (name, calls) in frame.unlogged {
            *recording.unlogged.entry(name).or_default() += u64::from(calls);
        }
    }
    if !functions.is_empty() {
        let functions = functions.iter().map(|(name, time)| (sink.intern(name), *time)).collect();
        sink.recording.functions.push((Instant::now(), functions));
    }
}

#[cfg(test)]
mod tests {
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
}
