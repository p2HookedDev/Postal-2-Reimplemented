use super::*;
use p2_host::trace_sink::{Counter, Note, Span};

fn totals(spans: &[(u32, &str, u64)]) -> FxHashMap<(u32, Arc<str>), SpanTotal> {
    spans.iter().map(|&(track, name, ms)| ((track, name.into()), SpanTotal { total: Duration::from_millis(ms), runs: 1, longest: Duration::from_millis(ms) })).collect()
}

const EMITTER: p2_unreal::ObjectId = p2_unreal::ObjectId::from_index(7);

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
