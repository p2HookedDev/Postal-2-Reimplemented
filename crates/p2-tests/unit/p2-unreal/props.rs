use super::{Field, Ordered, Resolved, Shape, Slot, Span, Stamp};

#[test]
fn drawn_flags_cover_each_element_and_the_heap_of_a_drawn_property() {
    let field = |word, heap, dim, shape, words, heaps| Field { word, heap, dim, shape, words, heaps };
    let fields = [
        field(0, 0, 1, Shape::Float, 1, 0),
        field(1, 0, 3, Shape::Float, 1, 0),
        field(4, 0, 1, Shape::Str, 0, 1),
        field(4, 1, 1, Shape::Int, 1, 0),
    ];
    let names = ["TimerCounter", "Location", "Skins", "MoveTimer"];
    let slot_of = |name: &str| names.iter().position(|n| *n == name);
    let resolved = Resolved::new(slot_of, &fields, ("Thing", &[]), 0);
    let scalar = |word, heap| resolved.stamp(Span::place(word, heap, (1, 0), 1));
    assert_eq!(scalar(0, 0), Stamp::Written);
    assert_eq!(scalar(2, 0), Stamp::Drawn);
    assert_eq!(scalar(3, 0), Stamp::Drawn);
    assert_eq!(scalar(4, 1), Stamp::Written);
    assert_eq!(resolved.stamp(Span::place(4, 0, (0, 1), 1)), Stamp::Drawn);
    assert_eq!(scalar(99, 0), Stamp::Drawn);
}

fn resolve(name: &str) -> Option<Slot> {
    name.strip_prefix('P').and_then(|i| i.parse().ok()).map(Slot)
}

#[test]
fn records_then_replays_in_order() {
    let first = Ordered::new(None);
    let asked: Vec<_> = ["P3", "Q", "P7"].iter().map(|name| first.slot(name, resolve)).collect();
    assert_eq!(asked, [Some(Slot(3)), None, Some(Slot(7))]);
    let list = first.into_recorded().expect("recording");
    let replay = Ordered::new(Some(&list[..]));
    let asked: Vec<_> = ["P3", "Q", "P7"].iter().map(|name| replay.slot(name, |_| panic!("resolved"))).collect();
    assert_eq!(asked, [Some(Slot(3)), None, Some(Slot(7))]);
    assert!(replay.into_recorded().is_none());
}

#[test]
fn other_order_or_more_names_resolve_by_name() {
    let first = Ordered::new(None);
    first.slot("P1", resolve);
    let list = first.into_recorded().expect("recording");
    let replay = Ordered::new(Some(&list[..]));
    assert_eq!(replay.slot("P2", resolve), Some(Slot(2)));
    assert_eq!(replay.slot("P5", resolve), Some(Slot(5)));
}
