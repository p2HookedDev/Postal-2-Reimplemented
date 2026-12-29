use p2_package::{Package, Reader};
use p2_script::{PropertyKind, ScriptObject, read_export};

use super::*;

#[test]
fn written_compact_reads_back() {
    for value in [0, 5, -1, 63, 64, -64, 8191, 8192, i32::MAX, i32::MIN] {
        let mut bytes = Vec::new();
        compact(&mut bytes, value);
        let mut r = Reader::new(&bytes);
        assert_eq!(r.compact().unwrap(), value);
        assert!(r.at_end());
    }
}

#[test]
fn written_package_parses() {
    let mut builder = PackageBuilder::new("Fixture");
    let base = builder.class("Base", None);
    let derived = builder.class("Derived", Some(base));
    let count = builder.int_property(derived, "Count", 0);
    let function = builder.function(derived, "Run", 0);
    builder.script(function, Script::new().token(Token::Let).token(Token::InstanceVariable).object(count).token(Token::IntConst).int(1));
    builder.default_int(derived, "Count", 3);
    let bytes = builder.bytes();

    let package = Package::parse(&bytes).unwrap();
    assert_eq!(package.summary.version, VERSION);
    assert_eq!(package.object_name(function), Some("Run"));
    assert_eq!(package.object_name(package.exports[function as usize - 1].class_index), Some("Function"));

    let Some(ScriptObject::Class(class)) = read_export(&package, &bytes, derived as usize - 1).unwrap() else { panic!("not a class") };
    assert_eq!(class.base.base.field.super_field, base);
    assert_eq!(class.base.base.children, count);
    let Some(ScriptObject::Property(property)) = read_export(&package, &bytes, count as usize - 1).unwrap() else { panic!("not a property") };
    assert_eq!((property.field.next, property.kind), (function, PropertyKind::Int));
    let Some(ScriptObject::Function(run)) = read_export(&package, &bytes, function as usize - 1).unwrap() else { panic!("not a function") };
    assert_eq!(run.base.script_size, 11);
    assert_eq!(run.base.script.len(), 8);
}
