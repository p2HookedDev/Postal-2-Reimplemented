use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use p2_host::trace_sink::{Lane, NoteKind, Recording, SpanTotal, lane_of};
use p2_vm::{FunctionTime, LoggedCall};
use rustc_hash::FxHashMap;

use super::OVERDRAW_COUNTER;

const SLOWEST: usize = 10;
const FRAME_SPANS: usize = 40;
const LINE_SPANS: usize = 4;
const HOT: usize = 80;
const HEAVIEST: usize = 10;
const FRAME_FUNCTIONS: usize = 25;
const SMOOTH_MS: f32 = 1000.0 / 60.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Recording,
    Live,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Summary,
    Slowest,
    Frames,
    HotSpans,
    Functions,
    Calls,
    Overdraw,
    EmptyMeshes,
    PortalWalk,
}

impl Section {
    pub(super) const ALL: [Self; 9] =
        [Self::Summary, Self::Slowest, Self::Frames, Self::HotSpans, Self::Functions, Self::Calls, Self::Overdraw, Self::EmptyMeshes, Self::PortalWalk];

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Summary => "Summary",
            Self::Slowest => "Slowest frames",
            Self::Frames => "Frames",
            Self::HotSpans => "Hot spans",
            Self::Functions => "Script functions",
            Self::Calls => "Script calls",
            Self::Overdraw => "Overdraw",
            Self::EmptyMeshes => "Empty meshes",
            Self::PortalWalk => "Portal walk",
        }
    }
}

#[derive(Default)]
struct FrameIndex {
    calls: Vec<u32>,
    functions: Vec<u32>,
    counters: Vec<u32>,
    notes: Vec<u32>,
}

pub(super) struct TraceReport {
    recording: Recording,
    source: Source,
    title: String,
    index: Vec<FrameIndex>,
    pub(super) frame_ms: Vec<f32>,
    sections: Vec<Vec<String>>,
}

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

fn json_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_event(kind: char, track: u32, name: &str, at: f64, rest: &str) -> String {
    format!(r#"{{"ph":"{kind}","pid":1,"tid":{track},"name":{},"ts":{at:.3}{rest}}}"#, json_text(name))
}

fn json_args(pairs: &[(&str, String)]) -> String {
    let pairs: Vec<String> = pairs.iter().map(|(key, value)| format!("{}:{value}", json_text(key))).collect();
    format!(r#","args":{{{}}}"#, pairs.join(","))
}

fn lasting(time: Duration) -> String {
    format!(r#","dur":{:.3}"#, time.as_secs_f64() * 1e6)
}

fn frame_of(frames: &[(Instant, Instant)], at: Instant) -> Option<usize> {
    let index = frames.partition_point(|(start, _)| *start <= at).checked_sub(1)?;
    (at < frames[index].1).then_some(index)
}

fn percentile(sorted: &[f32], share: f32) -> f32 {
    sorted.get(((sorted.len().saturating_sub(1)) as f32 * share).round() as usize).copied().unwrap_or_default()
}

/// Longest total first.
fn summed<'a>(frames: impl Iterator<Item = &'a FxHashMap<(u32, Arc<str>), SpanTotal>>) -> Vec<((u32, Arc<str>), SpanTotal)> {
    let mut sums: FxHashMap<(u32, Arc<str>), SpanTotal> = FxHashMap::default();
    for (key, total) in frames.flatten() {
        sums.entry(key.clone()).or_default().merge(*total);
    }
    let mut list: Vec<_> = sums.into_iter().collect();
    list.sort_by_key(|(_, total)| std::cmp::Reverse(total.total));
    list
}

fn add_functions(sums: &mut FxHashMap<Arc<str>, FunctionTime>, list: &[(Arc<str>, FunctionTime)]) {
    for (name, time) in list {
        let sum = sums.entry(name.clone()).or_default();
        (sum.calls, sum.total, sum.own, sum.native) = (sum.calls + time.calls, sum.total + time.total, sum.own + time.own, time.native);
    }
}

fn function_lines(sums: FxHashMap<Arc<str>, FunctionTime>, per: f64, count: usize) -> Vec<String> {
    let mut list: Vec<_> = sums.into_iter().collect();
    list.sort_by_key(|(_, time)| std::cmp::Reverse(time.own));
    list.into_iter()
        .take(count)
        .map(|(name, time)| {
            let native = if time.native { " (native)" } else { "" };
            format!("{:>9.3} own {:>9.3} total ms {:>9.1} calls  {name}{native}", ms(time.own) / per, ms(time.total) / per, time.calls as f64 / per)
        })
        .collect()
}

impl TraceReport {
    pub(super) fn build(recording: Recording, source: Source, title: String) -> Self {
        let frames = &recording.frames;
        let mut index: Vec<FrameIndex> = frames.iter().map(|_| FrameIndex::default()).collect();
        let mut place = |at: Instant, list: fn(&mut FrameIndex) -> &mut Vec<u32>, item: usize| {
            if let Some(frame) = frame_of(frames, at) {
                list(&mut index[frame]).push(item as u32);
            }
        };
        for (item, call) in recording.calls.iter().enumerate() {
            place(call.at, |frame| &mut frame.calls, item);
        }
        for (item, (at, _)) in recording.functions.iter().enumerate() {
            place(*at, |frame| &mut frame.functions, item);
        }
        for (item, counter) in recording.counters.iter().enumerate() {
            place(counter.at, |frame| &mut frame.counters, item);
        }
        for (item, note) in recording.notes.iter().enumerate() {
            place(note.at, |frame| &mut frame.notes, item);
        }
        let frame_ms = frames.iter().map(|(start, end)| ms(*end - *start) as f32).collect();
        let mut report = Self { recording, source, title, index, frame_ms, sections: Vec::new() };
        report.sections = Section::ALL.iter().map(|&section| report.section_lines(section)).collect();
        report
    }

    pub(super) fn lines(&self, section: Section) -> &[String] {
        &self.sections[section as usize]
    }

    fn section_lines(&self, section: Section) -> Vec<String> {
        match section {
            Section::Summary => self.summary(),
            Section::Slowest => self.slowest_frames().into_iter().flat_map(|frame| self.frame_detail(frame).into_iter().chain([String::new()])).collect(),
            Section::Frames => (0..self.frame_ms.len()).map(|frame| self.frame_line(frame)).collect(),
            Section::HotSpans => self.hot_spans(),
            Section::Functions => {
                let mut sums = FxHashMap::default();
                for (_, list) in &self.recording.functions {
                    add_functions(&mut sums, list);
                }
                function_lines(sums, self.recording.functions.len().max(1) as f64, HOT)
            }
            Section::Calls => self.calls(),
            Section::Overdraw => self.overdraw(),
            Section::EmptyMeshes => self.repeated_notes(NoteKind::EmptyMesh, "No mesh without vertices was added or changed while recording."),
            Section::PortalWalk => self.repeated_notes(NoteKind::PortalCap, "The portal walk stayed under its cap in every frame."),
        }
    }

    fn seconds(&self, at: Instant) -> f64 {
        self.recording.started.map_or(0.0, |started| at.saturating_duration_since(started).as_secs_f64())
    }

    fn track(&self, track: u32) -> &str {
        self.recording.tracks.get(track as usize).map_or("?", String::as_str)
    }

    pub(super) fn ended(&self) -> Option<Instant> {
        self.recording.frames.last().map(|&(_, end)| end)
    }

    pub(super) fn slowest_after(&self, after: Option<Instant>) -> Option<usize> {
        (0..self.frame_ms.len())
            .filter(|&frame| after.is_none_or(|after| self.recording.frames[frame].1 > after))
            .max_by(|&a, &b| self.frame_ms[a].total_cmp(&self.frame_ms[b]))
    }

    pub(super) fn slowest_frames(&self) -> Vec<usize> {
        let mut frames: Vec<usize> = (0..self.frame_ms.len()).collect();
        frames.sort_by(|&a, &b| self.frame_ms[b].total_cmp(&self.frame_ms[a]));
        frames.truncate(SLOWEST);
        frames
    }

    fn summary(&self) -> Vec<String> {
        let recording = &self.recording;
        let seconds = match (recording.started, recording.ended) {
            (Some(started), Some(ended)) => (ended - started).as_secs_f64(),
            _ => 0.0,
        };
        let mut sorted = self.frame_ms.clone();
        sorted.sort_by(f32::total_cmp);
        let average = sorted.iter().sum::<f32>() / sorted.len().max(1) as f32;
        let over = sorted.iter().filter(|&&frame| frame > SMOOTH_MS).count();
        let systems = if cfg!(feature = "profile") { "recorded" } else { "not in this build: only the profile build records Bevy's own systems" };
        let span = match self.source {
            Source::Recording => "Recorded",
            Source::Live => "The last",
        };
        let mut lines = vec![
            self.title.clone(),
            format!(
                "{span} {seconds:.2} s, {} frames: average {average:.2} ms ({:.0} fps), median {:.2}, 95th {:.2}, 99th {:.2}, slowest {:.2} ms; {over} frames over {SMOOTH_MS:.1} ms",
                sorted.len(),
                1000.0 / average.max(0.001),
                percentile(&sorted, 0.5),
                percentile(&sorted, 0.95),
                percentile(&sorted, 0.99),
                sorted.last().copied().unwrap_or_default()
            ),
            format!("Bevy's per-system spans: {systems}"),
            format!("Tracks: {}", recording.tracks.join(", ")),
        ];
        if self.source == Source::Recording {
            lines.push(format!(
                "Timeline: {} spans ({} past its cap: in every frame's totals here, not in the .json), {} script calls logged ({} dropped), {} VM frames profiled",
                recording.spans.len(),
                recording.dropped_spans,
                recording.calls.len(),
                recording.dropped_calls,
                recording.functions.len()
            ));
            lines.push("The .json beside this file is the timeline: open it in ui.perfetto.dev or chrome://tracing.".into());
        }
        lines
    }

    fn frame_spans(&self, frame: usize) -> Vec<((u32, Arc<str>), SpanTotal)> {
        summed(self.recording.frame_spans.get(frame).into_iter())
    }

    fn counters(&self, frame: usize) -> String {
        let mut last: Vec<(&str, f64)> = Vec::new();
        for &item in &self.index[frame].counters {
            let counter = &self.recording.counters[item as usize];
            match last.iter_mut().find(|(name, _)| *name == &*counter.name) {
                Some((_, value)) => *value = counter.value,
                None => last.push((&counter.name, counter.value)),
            }
        }
        last.iter().map(|(name, value)| format!("{name} {value:.2}")).collect::<Vec<_>>().join(", ")
    }

    fn frame_line(&self, frame: usize) -> String {
        let spans = self.frame_spans(frame);
        let lane = |lane: Lane| {
            spans
                .iter()
                .filter(|((track, _), _)| lane_of(*track) == lane)
                .take(LINE_SPANS)
                .map(|((_, name), total)| format!("{name} {:.2}", ms(total.total)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "f{frame:<5} {:>8.3}s {:>7.2} ms | stages: {} | work: {} | calls {} | {}",
            self.seconds(self.recording.frames[frame].0),
            self.frame_ms[frame],
            lane(Lane::Stages),
            lane(Lane::Work),
            self.index[frame].calls.len(),
            self.counters(frame)
        )
    }

    pub(super) fn frame_detail(&self, frame: usize) -> Vec<String> {
        let Some(index) = self.index.get(frame) else { return Vec::new() };
        let mut lines = vec![format!("-- frame {frame} at {:.3} s: {:.2} ms", self.seconds(self.recording.frames[frame].0), self.frame_ms[frame])];
        lines.push("spans, longest first (ms, runs, thread, name):".into());
        lines.extend(self.frame_spans(frame).into_iter().take(FRAME_SPANS).map(|((track, name), total)| format!("{:>9.3} {:>5}  {}: {name}", ms(total.total), total.runs, self.track(track))));
        let mut functions = FxHashMap::default();
        for &item in &index.functions {
            add_functions(&mut functions, &self.recording.functions[item as usize].1);
        }
        if !functions.is_empty() {
            lines.push("script functions (own, total, calls):".into());
            lines.extend(function_lines(functions, 1.0, FRAME_FUNCTIONS));
        }
        if !index.calls.is_empty() {
            lines.push("script calls logged:".into());
            lines.extend(index.calls.iter().map(|&item| self.call_line(&self.recording.calls[item as usize])));
        }
        let counters = self.counters(frame);
        if !counters.is_empty() {
            lines.push(format!("counters: {counters}"));
        }
        lines.extend(index.notes.iter().map(|&item| format!("note: {}", self.note_text(item as usize))));
        lines
    }

    fn hot_spans(&self) -> Vec<String> {
        let per = self.frame_ms.len().max(1) as f64;
        let spans = summed(self.recording.frame_spans.iter().take(self.frame_ms.len()));
        let mut lines = vec!["ms per frame, runs per frame, longest single run, thread: name".to_owned()];
        lines.extend(
            spans
                .into_iter()
                .take(HOT)
                .map(|((track, name), total)| format!("{:>9.3} {:>9.1} {:>9.3}  {}: {name}", ms(total.total) / per, f64::from(total.runs) / per, ms(total.longest), self.track(track))),
        );
        lines
    }

    fn frame_label(&self, at: Instant) -> String {
        frame_of(&self.recording.frames, at).map_or_else(|| "f-".to_owned(), |frame| format!("f{frame}"))
    }

    fn call_line(&self, call: &LoggedCall) -> String {
        let callers = if call.callers.is_empty() { String::new() } else { format!("  < {}", call.callers) };
        format!(
            "{} +{:.4}s {:>8.3} ms depth {}  {}  {}({}){callers}",
            self.frame_label(call.at),
            self.seconds(call.at),
            ms(call.took),
            call.depth,
            call.object,
            call.function,
            call.args
        )
    }

    fn calls(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.recording.calls.iter().map(|call| self.call_line(call)).collect();
        let mut steady: Vec<_> = self.recording.unlogged.iter().collect();
        steady.sort_by(|a, b| b.1.cmp(a.1));
        if !steady.is_empty() {
            let per = self.recording.functions.len().max(1) as f64;
            lines.push(String::new());
            lines.push("Counted, not logged (each ran more than twice a frame on average):".into());
            lines.extend(steady.into_iter().map(|(name, calls)| format!("{calls:>9} ({:.1} a frame)  {name}", *calls as f64 / per)));
        }
        lines
    }

    fn note_text(&self, item: usize) -> String {
        let note = &self.recording.notes[item];
        let mut text = note.text.clone();
        for (at, actor) in note.actors.iter().enumerate().rev() {
            let name = self.recording.actors.get(actor).cloned().unwrap_or_else(|| format!("actor {actor:?}"));
            text = text.replace(&format!("@{at}"), &name);
        }
        text
    }

    fn notes_of(&self, kind: NoteKind) -> impl Iterator<Item = usize> {
        self.recording.notes.iter().enumerate().filter(move |(_, note)| note.kind == kind).map(|(item, _)| item)
    }

    fn overdraw(&self) -> Vec<String> {
        let mut lines = vec!["Each view's blended items, summed by the share of the screen their bounds cover (an upper bound):".to_owned()];
        let mut views: Vec<(&str, f64, u32, f64)> = Vec::new();
        for counter in self.recording.counters.iter().filter(|counter| counter.name.starts_with(OVERDRAW_COUNTER)) {
            match views.iter_mut().find(|(name, ..)| *name == &*counter.name) {
                Some((_, sum, samples, most)) => (*sum, *samples, *most) = (*sum + counter.value, *samples + 1, most.max(counter.value)),
                None => views.push((&counter.name, counter.value, 1, counter.value)),
            }
        }
        lines.extend(views.into_iter().map(|(name, sum, samples, most)| format!("{name}: average {:.2}, most {most:.2}", sum / f64::from(samples))));
        let mut heaviest: Vec<usize> = self.notes_of(NoteKind::Overdraw).collect();
        heaviest.sort_by(|&a, &b| self.recording.notes[b].value.total_cmp(&self.recording.notes[a].value));
        lines.push(format!("The {HEAVIEST} heaviest, with their largest items (share of the screen):"));
        lines.extend(heaviest.into_iter().take(HEAVIEST).map(|item| format!("{} {}", self.frame_label(self.recording.notes[item].at), self.note_text(item))));
        lines
    }

    fn repeated_notes(&self, kind: NoteKind, none: &str) -> Vec<String> {
        let mut seen: Vec<(String, u32, String)> = Vec::new();
        for item in self.notes_of(kind) {
            let text = self.note_text(item);
            match seen.iter_mut().find(|(seen, ..)| *seen == text) {
                Some((_, count, _)) => *count += 1,
                None => seen.push((text, 1, self.frame_label(self.recording.notes[item].at))),
            }
        }
        if seen.is_empty() {
            return vec![none.to_owned()];
        }
        seen.into_iter().map(|(text, count, first)| format!("{count}x, first {first}: {text}")).collect()
    }

    pub(super) fn text(&self) -> String {
        let mut text = String::new();
        for section in Section::ALL {
            let _ = writeln!(text, "== {}", section.title());
            for line in self.lines(section) {
                text.push_str(line);
                text.push('\n');
            }
            text.push('\n');
        }
        text
    }

    fn write_json(&self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        let recording = &self.recording;
        let started = recording.started.unwrap_or_else(Instant::now);
        let us = |at: Instant| at.saturating_duration_since(started).as_secs_f64() * 1e6;
        let length = |start: Instant, end: Instant| lasting(end.saturating_duration_since(start));
        let tracks = recording.tracks.len() as u32;
        let [frames_track, calls_track, notes_track] = [tracks + 1, tracks + 2, tracks + 3];
        let mut events: Vec<String> = Vec::new();
        let named = recording.tracks.iter().map(String::as_str).chain(["frames", "script calls", "notes"]);
        for (track, name) in named.enumerate() {
            events.push(json_event('M', track as u32 + 1, "thread_name", 0.0, &json_args(&[("name", json_text(name))])));
        }
        for (frame, &(start, end)) in recording.frames.iter().enumerate() {
            events.push(json_event('X', frames_track, &format!("frame {frame}"), us(start), &length(start, end)));
        }
        for span in &recording.spans {
            events.push(json_event('X', span.track + 1, &span.name, us(span.start), &length(span.start, span.end)));
        }
        for call in &recording.calls {
            let details = [("object", json_text(&call.object)), ("arguments", json_text(&call.args)), ("callers", json_text(&call.callers)), ("depth", call.depth.to_string())];
            events.push(json_event('X', calls_track, &call.function, us(call.at), &format!("{}{}", lasting(call.took), json_args(&details))));
        }
        for counter in &recording.counters {
            events.push(json_event('C', 0, &counter.name, us(counter.at), &json_args(&[("value", counter.value.to_string())])));
        }
        for (item, note) in recording.notes.iter().enumerate() {
            events.push(json_event('i', notes_track, &format!("{:?}", note.kind), us(note.at), &format!(r#","s":"t"{}"#, json_args(&[("text", json_text(&self.note_text(item)))]))));
        }
        write!(out, r#"{{"displayTimeUnit":"ms","traceEvents":["#)?;
        for (at, event) in events.iter().enumerate() {
            if at > 0 {
                out.write_all(b",\n")?;
            }
            out.write_all(event.as_bytes())?;
        }
        out.write_all(b"]}\n")
    }

    pub(super) fn write_files(&self, dir: &Path) -> std::io::Result<[PathBuf; 2]> {
        std::fs::create_dir_all(dir)?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let text = dir.join(format!("trace-{stamp}.txt"));
        std::fs::write(&text, self.text())?;
        let json = dir.join(format!("trace-{stamp}.json"));
        let mut out = std::io::BufWriter::new(std::fs::File::create(&json)?);
        self.write_json(&mut out)?;
        out.flush()?;
        Ok([text, json])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2_host::trace_sink::{Counter, Note, Span};

    fn totals(spans: &[(u32, &str, u64)]) -> FxHashMap<(u32, Arc<str>), SpanTotal> {
        spans.iter().map(|&(track, name, ms)| ((track, name.into()), SpanTotal { total: Duration::from_millis(ms), runs: 1, longest: Duration::from_millis(ms) })).collect()
    }

    const EMITTER: p2_vm::ObjectId = p2_vm::ObjectId::from_index(7);

    fn recording() -> Recording {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let call = LoggedCall {
            at: at(12),
            took: Duration::from_micros(40),
            depth: 2,
            function: "Pawn.TakeDamage".into(),
            object: "Map.Bystander0".into(),
            args: "Damage=12".into(),
            callers: "P2Weapon.ProcessTraceHit".into(),
        };
        Recording {
            started: Some(start),
            ended: Some(at(30)),
            tracks: vec!["main".into(), "main stages".into()],
            frames: vec![(at(0), at(10)), (at(10), at(30))],
            frame_spans: vec![totals(&[(0, "vm tick", 3)]), totals(&[(1, "whole update", 18)]), totals(&[(0, "after \"quoted\"", 1)])],
            spans: vec![
                Span { track: 0, name: "vm tick".into(), start: at(1), end: at(4) },
                Span { track: 1, name: "whole update".into(), start: at(10), end: at(28) },
                Span { track: 0, name: "after \"quoted\"".into(), start: at(31), end: at(32) },
            ],
            counters: vec![Counter { name: format!("{OVERDRAW_COUNTER}: main view").into(), at: at(15), value: 1.5 }],
            calls: vec![call],
            notes: vec![Note { kind: NoteKind::Overdraw, at: at(15), text: "main view 1.50 screens, 1 items: 1.50 particles smoke @0".into(), actors: vec![EMITTER], value: 1.5 }],
            actors: [(EMITTER, "Map.Emitter0".to_owned())].into_iter().collect(),
            ..Recording::default()
        }
    }

    #[test]
    fn items_land_in_the_frame_their_start_falls_in() {
        let report = TraceReport::build(recording(), Source::Recording, "test".into());
        assert!(report.frame_ms.iter().zip([10.0, 20.0]).all(|(ms, expected)| (ms - expected).abs() < 1e-3), "{:?}", report.frame_ms);
        assert_eq!(report.slowest_frames(), [1, 0]);
        assert!(report.frame_detail(0).join("\n").contains("3.000     1  main: vm tick"), "{:?}", report.frame_detail(0));
        assert_eq!(report.index[1].calls, [0]);
        let detail = report.frame_detail(1).join("\n");
        assert!(detail.contains("main stages: whole update"), "{detail}");
        assert!(detail.contains("f1 +0.0120s    0.040 ms depth 2  Map.Bystander0  Pawn.TakeDamage(Damage=12)  < P2Weapon.ProcessTraceHit"), "{detail}");
        assert!(detail.contains("particles smoke Map.Emitter0"), "{detail}");
        let overdraw = report.lines(Section::Overdraw).join("\n");
        assert!(overdraw.contains("main view: average 1.50, most 1.50"), "{overdraw}");
    }

    #[test]
    fn the_timeline_is_one_json_event_per_line_with_text_escaped() {
        let report = TraceReport::build(recording(), Source::Recording, "test".into());
        let mut out = Vec::new();
        report.write_json(&mut out).unwrap();
        let json = String::from_utf8(out).unwrap();
        assert!(json.starts_with(r#"{"displayTimeUnit":"ms","traceEvents":["#));
        assert!(json.trim_end().ends_with("]}"));
        assert!(json.contains(r#""name":"after \"quoted\"""#), "{json}");
        assert!(json.contains(r#""name":"frame 1","ts":10000.000,"dur":20000.000"#), "{json}");
        assert!(json.contains(r#""dur":40.000,"args":{"object":"Map.Bystander0","arguments":"Damage=12""#), "{json}");
        assert_eq!(json_text("a\u{1}\n"), r#""a\u0001\n""#);
    }
}
