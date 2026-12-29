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

#[test]
fn a_color_is_tagged_with_its_struct_name_and_stored_blue_first() {
    let mut builder = PackageBuilder::new("Fixture");
    let class = builder.class("Paint", None);
    let object = builder.object(class, "Red");
    builder.default_value(object, "Color", DefaultValue::Color([1, 2, 3, 4]));
    let bytes = builder.bytes();
    let package = Package::parse(&bytes).unwrap();
    let mut r = package.export_reader(&bytes, &package.exports[object as usize - 1]).unwrap();
    let tag = package.read_tag(&mut r).unwrap().unwrap();
    assert_eq!((tag.kind, tag.size), (Some(TagKind::Struct), 4));
    assert_eq!(tag.struct_name.map(|name| package.name(name)), Some("Color"));
    assert_eq!(r.bytes(tag.size).unwrap(), [3, 2, 1, 4]);
}

#[test]
fn texture_mips_skip_to_their_dimensions_after_the_object_tags() {
    let mut builder = PackageBuilder::new("Fixture");
    let class = builder.class("Texture", None);
    let mips = vec![([8, 4], vec![12; 128]), ([4, 2], vec![20; 32])];
    let texture = builder.texture(class, "Wall", mips.clone());
    let bytes = builder.bytes();
    let package = Package::parse(&bytes).unwrap();
    let mut r = package.export_reader(&bytes, &package.exports[texture as usize - 1]).unwrap();
    assert!(package.read_tag(&mut r).unwrap().is_none());
    assert_eq!(r.count().unwrap(), mips.len());
    for (size, pixels) in mips {
        let skip = r.u32().unwrap();
        let size_bytes = r.count().unwrap();
        assert_eq!(r.bytes(size_bytes).unwrap(), pixels);
        assert_eq!(r.pos(), skip as usize);
        assert_eq!([r.u32().unwrap(), r.u32().unwrap()], size);
        assert_eq!(r.bytes(2).unwrap(), size.map(|d| d.ilog2() as u8));
    }
    assert!(r.at_end());
}
