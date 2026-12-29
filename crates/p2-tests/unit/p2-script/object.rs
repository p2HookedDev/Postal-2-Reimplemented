use p2_package::Summary;

use super::*;
use crate::PropertyValue;

fn package() -> Package {
    let summary = Summary {
        version: 128,
        licensee: 0,
        package_flags: 0,
        name_count: 0,
        name_offset: 0,
        export_count: 0,
        export_offset: 0,
        import_count: 0,
        import_offset: 0,
        guid: [0; 16],
        generations: Vec::new(),
    };
    Package { summary, names: Vec::new(), imports: Vec::new(), exports: Vec::new() }
}

fn tags(values: &[(&str, u32, StoredValue)]) -> Properties {
    let values = values
        .iter()
        .map(|(name, array_index, value)| PropertyValue { name: Arc::from(*name), array_index: *array_index, value: value.clone() })
        .collect();
    Properties { values, skipped: Vec::new() }
}

#[test]
fn saved_tags_override_defaults_by_element_and_struct_member() {
    let (class_pkg, object_pkg) = (package(), package());
    let range = |min: f32, max: Option<f32>| {
        let mut members = vec![("Min", 0, StoredValue::Float(min))];
        members.extend(max.map(|max| ("Max", 0, StoredValue::Float(max))));
        StoredValue::Struct(tags(&members))
    };
    let root = Layer { package: &class_pkg, properties: tags(&[("Format", 0, StoredValue::Byte(3)), ("Skins", 1, StoredValue::Object(-4))]) };
    let class = Layer { package: &class_pkg, properties: tags(&[("bMasked", 0, StoredValue::Bool(true)), ("Range", 0, range(1.0, Some(2.0)))]) };
    let saved = Layer {
        package: &object_pkg,
        properties: tags(&[("format", 0, StoredValue::Byte(5)), ("Skins", 0, StoredValue::Object(7)), ("Range", 0, range(9.0, None))]),
    };
    let object = ObjectProperties { defaults: vec![Arc::new(root), Arc::new(class)].into(), saved, native_offset: 0 };

    let at = |found: Option<(&Package, &StoredValue)>| found.map(|(pkg, value)| (std::ptr::eq(pkg, &object_pkg), value.clone()));
    assert_eq!(at(object.get("Format", 0)), Some((true, StoredValue::Byte(5))));
    assert_eq!(at(object.get("bMasked", 0)), Some((false, StoredValue::Bool(true))));
    assert_eq!(at(object.get("Skins", 0)), Some((true, StoredValue::Object(7))));
    assert_eq!(at(object.get("Skins", 1)), Some((false, StoredValue::Object(-4))));
    assert_eq!(at(object.get("Missing", 0)), None);
    assert_eq!(at(object.member("Range", 0, "Min")), Some((true, StoredValue::Float(9.0))));
    assert_eq!(at(object.member("Range", 0, "Max")), Some((false, StoredValue::Float(2.0))));
    assert_eq!((object.byte("Format"), object.bool("bMasked"), object.float("Missing")), (5, true, 0.0));
    assert!(object.object("Skins").is_some_and(|(pkg, reference)| std::ptr::eq(pkg, &object_pkg) && reference == 7));
}
