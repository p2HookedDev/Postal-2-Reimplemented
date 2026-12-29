use p2_package::{Package, Reader};
use p2_script::{Objects, PropertyKind, Resolve, ScriptObject, Source, StoredValue, read_export};

use super::*;

struct NoImports;

impl Resolve for NoImports {
    fn resolve_import(&self, _: &Package, _: usize) -> Option<(Source<'_>, usize)> {
        None
    }
}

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
fn nested_structs_keep_missing_and_zero_members_apart_and_leave_the_next_tag_readable() {
    const AXES: [&str; 4] = ["X", "Y", "Z", "W"];
    let rows = [
        ("XPlane", Some([Some(2.5), Some(0.0), None, Some(-1.0)])),
        ("YPlane", Some([None, None, Some(4.0), None])),
        ("ZPlane", None),
        ("WPlane", Some([None; 4])),
    ];
    for earlier_names in [0, 64, 8192] {
        let mut builder = PackageBuilder::new("Fixture");
        builder.names.extend((0..earlier_names).map(|i| format!("Filler{i}")));
        let [vector, matrix] = ["Vector", "Matrix"].map(|name| builder.struct_type(name));
        let plane = builder.derived_struct("Plane", vector);
        for (axis, owner) in AXES.into_iter().zip([vector, vector, vector, plane]) {
            builder.property(owner, axis, PropertyType::Float, 0);
        }
        for (row, _) in rows {
            builder.property(matrix, row, PropertyType::Struct(plane), 0);
        }
        let class = builder.class("TexMatrix", None);
        builder.property(class, "Matrix", PropertyType::Struct(matrix), 0);
        builder.int_property(class, "Count", 0);
        let object = builder.object(class, "Turned");
        let fields = rows.into_iter().filter_map(|(row, values)| {
            let fields = AXES.into_iter().zip(values?).filter_map(|(axis, value)| Some((axis, DefaultValue::Float(value?)))).collect();
            Some((row, DefaultValue::Struct { name: "Plane", fields }))
        });
        builder.default_value(object, "Matrix", DefaultValue::Struct { name: "Matrix", fields: fields.collect() });
        builder.default_int(object, "Count", 3);
        let bytes = builder.bytes();
        let package = Package::parse(&bytes).unwrap();

        let read = Objects::new(&NoImports).read(Source { package: &package, data: &bytes }, object as usize - 1).unwrap();
        assert!(read.saved.properties.skipped.is_empty());
        for (row, values) in rows {
            let found = read.member("Matrix", 0, row).map(|(_, plane)| {
                let StoredValue::Struct(members) = plane else { panic!("{row} is not a struct") };
                assert!(members.skipped.is_empty());
                AXES.map(|axis| members.values.iter().find(|member| &*member.name == axis).map(|member| member.value.clone()))
            });
            assert_eq!(found, values.map(|values| values.map(|value| value.map(StoredValue::Float))), "{row} after {earlier_names} names");
        }
        assert_eq!(read.int("Count"), 3);
        let export = &package.exports[object as usize - 1];
        assert_eq!(read.native_offset, export.serial_offset + export.serial_size);
    }
}

#[test]
fn struct_members_are_encoded_like_the_tags_of_an_object() {
    let values = || {
        vec![
            ("Text", DefaultValue::Str("Wall".to_owned())),
            ("Count", DefaultValue::Int(-7)),
            ("Scale", DefaultValue::Float(0.5)),
            ("Kind", DefaultValue::Byte(9)),
            ("Lit", DefaultValue::Bool(true)),
            ("Dark", DefaultValue::Bool(false)),
            ("Label", DefaultValue::Name(1)),
            ("Link", DefaultValue::Object(-64)),
            ("Place", DefaultValue::Vector([1.0, 2.0, 3.0])),
            ("Turn", DefaultValue::Rotator([4, 5, 6])),
            ("Tint", DefaultValue::Color([1, 2, 3, 4])),
            ("Inner", DefaultValue::Struct { name: "Pair", fields: vec![("Count", DefaultValue::Int(8))] }),
        ]
    };
    let mut builder = PackageBuilder::new("Fixture");
    let class = builder.class("Holder", None);
    let [plain, nested] = ["Plain", "Nested"].map(|name| builder.object(class, name));
    for (property, value) in values() {
        builder.default_value(plain, property, value);
    }
    builder.default_value(nested, "Held", DefaultValue::Struct { name: "Holder", fields: values() });
    let bytes = builder.bytes();
    let package = Package::parse(&bytes).unwrap();
    let [plain, nested] = [plain, nested].map(|object| &package.exports[object as usize - 1]);
    let mut r = package.export_reader(&bytes, nested).unwrap();
    let tag = package.read_tag(&mut r).unwrap().unwrap();
    assert_eq!((tag.kind, tag.struct_name.map(|name| package.name(name))), (Some(TagKind::Struct), Some("Holder")));
    assert_eq!(r.bytes(tag.size).unwrap(), &bytes[plain.serial_offset..][..plain.serial_size]);
    assert!(package.read_tag(&mut r).unwrap().is_none());
    assert!(r.at_end());
}

#[test]
fn a_struct_tag_takes_the_shortest_size_that_holds_its_members() {
    let text = |length| vec![("Text", DefaultValue::Str("a".repeat(length)))];
    let cases = [
        (Vec::new(), 1, 0),
        (vec![("Flag", DefaultValue::Byte(7))], 4, 0),
        (vec![("Flag", DefaultValue::Byte(7)), ("Label", DefaultValue::Name(1)), ("Other", DefaultValue::Object(-1))], 12, 0),
        (vec![("Flag", DefaultValue::Byte(7)), ("X", DefaultValue::Float(1.0)), ("Y", DefaultValue::Float(2.0))], 16, 0),
        (text(245), 255, 1),
        (text(246), 256, 2),
        (text(65524), 65535, 2),
        (text(65525), 65536, 4),
    ];
    for (fields, size, width) in cases {
        let mut builder = PackageBuilder::new("Fixture");
        let class = builder.class("Holder", None);
        let object = builder.object(class, "Held");
        builder.default_value(object, "Note", DefaultValue::Struct { name: "Note", fields });
        builder.default_int(object, "Count", 3);
        let bytes = builder.bytes();
        let package = Package::parse(&bytes).unwrap();
        let mut r = package.export_reader(&bytes, &package.exports[object as usize - 1]).unwrap();
        let start = r.pos();
        let tag = package.read_tag(&mut r).unwrap().unwrap();
        assert_eq!((tag.kind, tag.size, r.pos() - start), (Some(TagKind::Struct), size, 3 + width));
        r.bytes(size).unwrap();
        let tag = package.read_tag(&mut r).unwrap().unwrap();
        assert_eq!((package.name(tag.name), tag.kind), ("Count", Some(TagKind::Int)));
        assert_eq!(r.i32().unwrap(), 3);
        assert!(package.read_tag(&mut r).unwrap().is_none());
        assert!(r.at_end());
    }
}

#[test]
fn each_size_code_reads_back_its_whole_length_before_the_array_index() {
    let mut builder = PackageBuilder::new("Fixture");
    builder.class("Holder", None);
    let package = Package::parse(&builder.bytes()).unwrap();
    let name = package.names.iter().position(|name| name.text == "Holder").unwrap() as i32;
    let cases = [
        (1_u32, 0_u8, 0), (2, 1, 0), (4, 2, 0), (12, 3, 0), (16, 4, 0),
        (0, 5, 1), (3, 5, 1), (0xff, 5, 1), (0x100, 6, 2), (0xffff, 6, 2), (0x1_0000, 7, 4), (u32::MAX, 7, 4),
    ];
    for (size, code, width) in cases {
        let info = TagKind::Object.info(TagSize::shortest(size as usize));
        assert_eq!(info, 5 | code << 4, "{size}");
        let mut bytes = Vec::new();
        compact(&mut bytes, name);
        bytes.push(info | TAG_HAS_INDEX);
        bytes.extend_from_slice(&size.to_le_bytes()[..width]);
        bytes.push(9);
        let mut r = Reader::new(&bytes);
        let tag = package.read_tag(&mut r).unwrap().unwrap();
        assert_eq!((tag.kind, tag.size, tag.array_index), (Some(TagKind::Object), size as usize, 9));
        assert!(r.at_end());
    }
}

#[test]
fn values_keep_their_own_size_codes_on_disk() {
    let mut builder = PackageBuilder::new("Fixture");
    for (value, expected) in [
        (DefaultValue::Str("Hi".to_owned()), vec![0x7d, 4, 0, 0, 0, 3, b'H', b'i', 0]),
        (DefaultValue::Bool(true), vec![0xd3, 0]),
        (DefaultValue::Bool(false), vec![0x53, 0]),
        (DefaultValue::Byte(9), vec![0x01, 9]),
        (DefaultValue::Int(3), vec![0x22, 3, 0, 0, 0]),
        (DefaultValue::Name(1), vec![0x56, 1, 1]),
        (DefaultValue::Object(-64), vec![0x55, 2, 0xc0, 1]),
    ] {
        assert_eq!(builder.tag(value), expected);
    }
    let mut indexed = Vec::new();
    sized_tag(&mut indexed, TagKind::Object, 5, -64);
    assert_eq!(indexed, [0xd5, 2, 5, 0xc0, 1]);
}

#[test]
fn indexed_references_fill_their_own_elements_and_leave_the_next_tag_readable() {
    let mut builder = PackageBuilder::new("Fixture");
    let class = builder.class("Cubemap", None);
    let faces = builder.property(class, "Faces", PropertyType::Object, 0);
    builder.array_dim(faces, 6);
    builder.int_property(class, "Count", 0);
    let object = builder.object(class, "Sky");
    let references = [63, 64, -1, -64, 8192, -8192];
    for (index, reference) in (0..).zip(references) {
        builder.default_object_at(object, "Faces", index, reference);
    }
    builder.default_int(object, "Count", 3);
    let bytes = builder.bytes();
    let package = Package::parse(&bytes).unwrap();

    let read = Objects::new(&NoImports).read(Source { package: &package, data: &bytes }, object as usize - 1).unwrap();
    assert!(read.saved.properties.skipped.is_empty());
    for (index, reference) in (0..).zip(references) {
        assert_eq!(read.get("Faces", index).map(|(_, value)| value), Some(&StoredValue::Object(reference)), "{index}");
    }
    assert_eq!(read.int("Count"), 3);
}

#[test]
fn the_first_element_has_a_plain_tag_and_the_highest_index_takes_one_byte() {
    let mut builder = PackageBuilder::new("Fixture");
    let class = builder.class("Cubemap", None);
    let [plain, first, last] = ["Plain", "First", "Last"].map(|name| builder.object(class, name));
    builder.default_value(plain, "Faces", DefaultValue::Object(-64));
    builder.default_object_at(first, "Faces", 0, -64);
    builder.default_object_at(last, "Faces", 127, -64);
    let bytes = builder.bytes();
    let package = Package::parse(&bytes).unwrap();
    let saved = |reference: i32| {
        let mut r = package.export_reader(&bytes, &package.exports[reference as usize - 1]).unwrap();
        let tag = package.read_tag(&mut r).unwrap().unwrap();
        assert_eq!((package.name(tag.name), tag.kind, tag.size), ("Faces", Some(TagKind::Object), 2));
        assert_eq!(r.compact().unwrap(), -64);
        assert!(package.read_tag(&mut r).unwrap().is_none());
        assert!(r.at_end());
        (tag.array_index, package.exports[reference as usize - 1].serial_size)
    };
    let (_, plain_size) = saved(plain);
    assert_eq!(saved(first), (0, plain_size));
    assert_eq!(saved(last), (127, plain_size + 1));
}

#[test]
#[should_panic(expected = "array index 128 does not fit one byte")]
fn an_index_that_needs_two_bytes_is_refused() {
    let mut builder = PackageBuilder::new("Fixture");
    let class = builder.class("Cubemap", None);
    builder.default_object_at(class, "Faces", 128, 1);
}

#[test]
fn a_movie_inside_a_group_keeps_its_string_property_and_export_path() {
    for name in [String::new(), "Intro.roq".to_owned(), "\u{2605}".repeat(180)] {
        let mut builder = PackageBuilder::new("Fixture");
        let group = builder.class("Package", None);
        let class = builder.class("MovieTexture", None);
        builder.property(class, "MovieFilename", PropertyType::Str, 0);
        let group = builder.object(group, "Films");
        let movie = builder.texture(class, "Screen", Vec::new());
        builder.set_outer(movie, group);
        builder.default_value(movie, "MovieFilename", DefaultValue::Str(name.clone()));
        let bytes = builder.bytes();
        let package = Package::parse(&bytes).unwrap();
        let export = package.export_by_path("Films.Screen").unwrap();
        assert_eq!(export, movie as usize - 1);
        let source = Source { package: &package, data: &bytes };
        let mut objects = Objects::new(&NoImports);
        let object = objects.read(source, export).unwrap();
        assert!(matches!(object.get("MovieFilename", 0), Some((_, StoredValue::Str(value))) if value == &name));
    }
}

#[test]
fn a_palette_keeps_its_colors_and_tags_apart_from_the_texture_that_names_it() {
    let mut builder = PackageBuilder::new("Fixture");
    let [palette_class, texture_class] = ["Palette", "Texture"].map(|class| builder.class(class, None));
    let colors: Vec<[u8; 4]> = (0..=255).map(|i| [i, 255 - i, i / 2, 200]).collect();
    let palette = builder.palette(palette_class, "Ramp", colors.clone());
    let texture = builder.texture(texture_class, "Wall", vec![([2, 1], vec![7, 9])]);
    builder.default_value(texture, "Palette", DefaultValue::Object(palette));
    builder.default_int(palette, "Count", 3);
    let bare = builder.palette(palette_class, "Bare", Vec::new());
    let bytes = builder.bytes();
    let package = Package::parse(&bytes).unwrap();
    let export = |reference: i32| &package.exports[reference as usize - 1];

    for (reference, colors) in [(palette, colors), (bare, Vec::new())] {
        let mut r = package.native_reader(&bytes, export(reference)).unwrap();
        assert_eq!(r.count().unwrap(), colors.len());
        for color in colors {
            assert_eq!(r.array::<4>().unwrap(), color);
        }
        assert!(r.at_end());
    }

    let mut r = package.export_reader(&bytes, export(palette)).unwrap();
    let tag = package.read_tag(&mut r).unwrap().unwrap();
    assert_eq!((package.name(tag.name), tag.kind), ("Count", Some(TagKind::Int)));

    let mut r = package.export_reader(&bytes, export(texture)).unwrap();
    let tag = package.read_tag(&mut r).unwrap().unwrap();
    assert_eq!((package.name(tag.name), tag.kind), ("Palette", Some(TagKind::Object)));
    assert_eq!(r.compact().unwrap(), palette);
    assert!(package.read_tag(&mut r).unwrap().is_none());
    assert_eq!(r.count().unwrap(), 1);
    r.u32().unwrap();
    let size = r.count().unwrap();
    assert_eq!(r.bytes(size).unwrap(), [7, 9]);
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
