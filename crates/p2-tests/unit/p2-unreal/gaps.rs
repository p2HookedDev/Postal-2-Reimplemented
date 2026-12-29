use p2_test_package::token::Token;
use p2_test_package::{PackageBuilder, Script};

use super::*;

#[test]
fn the_report_names_each_kind_of_gap_on_its_own_line() {
    let gaps = RetailGaps {
        properties: vec![GapUse { class: "Actor", property: "bLightChanged", reader: "the draw", objects: 3 }],
        unknown: vec![UnknownUse { class: "Mover".into(), property: "Thing".into(), objects: 2 }],
        natives: vec![("Foo".into(), 7)],
    };
    let lines = gaps.lines();
    assert_eq!(lines.len(), 4);
    assert!(lines[0].starts_with("retail gaps: 1 property gaps, 1 unknown"));
    assert_eq!(lines[1], "  gap Actor.bLightChanged: 3 objects; retail: the draw");
    assert_eq!(lines[3], "  native Foo: 7 calls");
}

#[test]
fn only_properties_script_code_names_count_as_read_by_script() {
    let mut builder = PackageBuilder::new("Fixture");
    let class = builder.class("Spawner", None);
    let rate = builder.int_property(class, "SpawnRate", 0);
    builder.int_property(class, "Unread", 0);
    let function = builder.function(class, "Run", 0);
    builder.script(function, Script::new().token(Token::Let).token(Token::InstanceVariable).object(rate).token(Token::IntConst).int(1));
    let bytes = builder.bytes();
    let package = Package::parse(&bytes).unwrap();
    let mut found = FxHashSet::default();
    script_properties(&package, &bytes, &mut found);
    assert_eq!(found, FxHashSet::from_iter([("spawner".to_owned(), "spawnrate".to_owned())]));
}
