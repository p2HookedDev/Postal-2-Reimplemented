use p2_math::{Rotator, Vector};
use p2_script::FieldLayout;

use super::*;

fn field(name: &str, ty: Type, array_dim: u32) -> FieldLayout {
    FieldLayout { name: Arc::from(name), array_dim, flags: 0, ty }
}

fn vector() -> Arc<StructLayout> {
    let properties = ["X", "Y", "Z"].map(|n| field(n, Type::Float, 1)).to_vec();
    Arc::new(StructLayout::new("Vector".to_owned(), properties, 0, None))
}

fn sample() -> Arc<StructLayout> {
    let inner = Arc::new(StructLayout::new("Item".to_owned(), vec![field("Label", Type::Str, 1), field("At", Type::Struct(vector()), 1), field("Tags", Type::Array(Box::new(Type::Name)), 1)], 0, None));
    Arc::new(StructLayout::new("Sample".to_owned(), vec![
            field("Count", Type::Int, 1),
            field("Flags", Type::Bool, 3),
            field("Location", Type::Struct(vector()), 1),
            field("Name", Type::Str, 1),
            field("Items", Type::Array(Box::new(Type::Struct(inner))), 1),
            field("Owner", Type::Object, 1),
            field("Speed", Type::Float, 1),
        ], 0, None))
}

#[test]
fn offsets_follow_one_another_with_structs_inline() {
    let mut layouts = MemLayouts::default();
    let id = layouts.of(&sample());
    let layout = layouts.get(id);
    let offsets: Vec<(u32, u32)> = layout.fields.iter().map(|f| (f.word, f.heap)).collect();
    assert_eq!(offsets, [(0, 0), (1, 0), (4, 0), (7, 0), (7, 1), (7, 2), (8, 2)]);
    assert_eq!((layout.words, layout.heaps), (9, 2));
    let zero = layouts.zero(id);
    assert_eq!(zero.words, vec![0; 9]);
    assert_eq!(zero.heap, [Heap::Str(String::new().into()), Heap::Array(Array::default())]);
}

#[test]
fn values_round_trip() {
    let mut layouts = MemLayouts::default();
    let id = layouts.of(&sample());
    let mut mem = layouts.zero(id);
    let item = |label: &str, x: f32, tags: &[u32]| {
        Value::Struct(vec![
            Value::Str(label.into()),
            Value::Vector(Vector::new(x, 2.0, -3.5)),
            Value::Array(tags.iter().map(|&t| Value::Name(NameId(t))).collect()),
        ])
    };
    let values = [
        Value::Int(-7),
        Value::Array(vec![Value::Bool(true), Value::Bool(false), Value::Bool(true)]),
        Value::Vector(Vector::new(1.5, -0.0, 1e30)),
        Value::Str("dude".into()),
        Value::Array(vec![item("a", 1.0, &[3, 4]), item("b", 9.0, &[])]),
        Value::Object(Some(ObjectId(0))),
        Value::Float(f32::MIN_POSITIVE),
    ];
    let fields = layouts.get(id).fields.clone();
    for (field, value) in fields.iter().zip(values.clone()) {
        layouts.write_field(field, &mut mem, value);
    }
    for (field, value) in fields.iter().zip(values) {
        assert_eq!(layouts.read_field(field, &mem), value);
    }
}

#[test]
fn writes_convert_to_the_declared_type() {
    let mut layouts = MemLayouts::default();
    let id = layouts.of(&sample());
    let mut mem = layouts.zero(id);
    let fields = layouts.get(id).fields.clone();
    layouts.write_field(&fields[6], &mut mem, Value::Int(3));
    assert_eq!(layouts.read_field(&fields[6], &mem), Value::Float(3.0));
    layouts.write_field(&fields[0], &mut mem, Value::Float(2.9));
    assert_eq!(layouts.read_field(&fields[0], &mem), Value::Int(2));
    layouts.write_field(&fields[2], &mut mem, Value::Int(0));
    assert_eq!(layouts.read_field(&fields[2], &mem), Value::Vector(Vector::ZERO));
    layouts.write_field(&fields[5], &mut mem, Value::Int(0));
    assert_eq!(layouts.read_field(&fields[5], &mem), Value::Object(None));
}

#[test]
fn vectors_and_rotators_read_inline() {
    let mut layouts = MemLayouts::default();
    let ints = ["Pitch", "Yaw", "Roll"].map(|n| field(n, Type::Int, 1)).to_vec();
    let rotator = Arc::new(StructLayout::new("Rotator".to_owned(), ints.clone(), 0, None));
    let other = Arc::new(StructLayout::new("Triple".to_owned(), ints, 0, None));
    let outer = Arc::new(StructLayout::new("Outer".to_owned(), vec![field("At", Type::Struct(vector()), 1), field("Facing", Type::Struct(rotator), 1), field("Other", Type::Struct(other), 1)], 0, None));
    let id = layouts.of(&outer);
    let mut mem = layouts.zero(id);
    let fields = layouts.get(id).fields.clone();
    layouts.write_field(&fields[0], &mut mem, Value::Struct(vec![Value::Float(1.0), Value::Int(2), Value::Float(3.5)]));
    assert_eq!(layouts.read_field(&fields[0], &mem), Value::Vector(Vector::new(1.0, 2.0, 3.5)));
    layouts.write_field(&fields[1], &mut mem, Value::Rotator(Rotator::new(-1, 16384, 70000)));
    assert_eq!(layouts.read_field(&fields[1], &mem), Value::Rotator(Rotator::new(-1, 16384, 70000)));
    layouts.write_field(&fields[1], &mut mem, Value::Vector(Vector::new(1.9, -2.5, 3.0)));
    assert_eq!(layouts.read_field(&fields[1], &mem), Value::Rotator(Rotator::new(1, -2, 3)));
    layouts.write_field(&fields[2], &mut mem, Value::Rotator(Rotator::new(4, 5, 6)));
    assert_eq!(layouts.read_field(&fields[2], &mem), Value::Struct(vec![Value::Int(4), Value::Int(5), Value::Int(6)]));
}

#[test]
fn vec3_and_vector_round_trip() {
    let v = Vector::new(1.5, -2.0, 1e30);
    assert_eq!(crate::natives::vec3(Some(Value::Vector(v))), v);
    let r = Rotator::new(-5, 65535, 1 << 25);
    assert_eq!(crate::natives::rot3(Some(Value::Rotator(r))), r);
    assert_eq!(crate::natives::vec3(Some(Value::Struct(vec![Value::Float(1.0), Value::Int(2), Value::Float(3.0)]))), Vector::new(1.0, 2.0, 3.0));
    const { assert!(size_of::<Value>() <= 32) };
}

#[test]
fn arrays_grow_shrink_and_forget() {
    let mut layouts = MemLayouts::default();
    let id = layouts.of(&sample());
    let mut mem = layouts.zero(id);
    let items = layouts.get(id).fields[4];
    let Shape::Array(elem) = items.shape else { panic!("array") };
    let Heap::Array(array) = &mut mem.heap[items.heap as usize] else { panic!("array heap") };
    layouts.resize(elem, array, 2);
    layouts.insert(elem, array, 1, 2);
    assert_eq!((array.len, array.mem.words.len(), array.mem.heap.len()), (4, 12, 8));
    layouts.remove(elem, array, 0, 3);
    assert_eq!((array.len, array.mem.words.len(), array.mem.heap.len()), (1, 3, 2));
    let owner = layouts.get(id).fields[5];
    layouts.write_field(&owner, &mut mem, Value::Object(Some(ObjectId(4))));
    layouts.forget(id, &mut mem, &|o| o == ObjectId(4));
    assert_eq!(layouts.read_field(&owner, &mem), Value::Object(None));
}

#[test]
fn delegate_arrays_remap_both_words_and_clear_only_departing_bindings() {
    let mut layouts = MemLayouts::default();
    let fields = vec![field("Listeners", Type::Array(Box::new(Type::Delegate)), 1)];
    let id = layouts.of(&Arc::new(StructLayout::new("Events".to_owned(), fields, 0, None)));
    let mut mem = layouts.zero(id);
    let listeners = layouts.get(id).fields[0];
    let bound = |actor, name| Value::Delegate { object: Some(ObjectId(actor)), function: NameId(name) };
    layouts.write_field(&listeners, &mut mem, Value::Array(vec![bound(1, 2), bound(3, 4)]));
    layouts.visit_refs(id, &mut mem, &mut |shape, word| {
        *word += if shape == Shape::Object { 10 } else { 20 };
    });
    assert_eq!(layouts.read_field(&listeners, &mem), Value::Array(vec![bound(11, 22), bound(13, 24)]));
    layouts.forget(id, &mut mem, &|id| id == ObjectId(11));
    let empty = Value::Delegate { object: None, function: NameId::NONE };
    assert_eq!(layouts.read_field(&listeners, &mem), Value::Array(vec![empty, bound(13, 24)]));
}

#[test]
fn arrays_fit_checks_lengths() {
    let mut layouts = MemLayouts::default();
    let id = layouts.of(&sample());
    let mut mem = layouts.zero(id);
    let items = layouts.get(id).fields[4];
    let Shape::Array(elem) = items.shape else { panic!("array") };
    let Heap::Array(array) = &mut mem.heap[items.heap as usize] else { panic!("array heap") };
    layouts.resize(elem, array, 2);
    assert!(layouts.arrays_fit(id, &mem));
    let Heap::Array(array) = &mut mem.heap[items.heap as usize] else { panic!("array heap") };
    array.len = u32::MAX;
    assert!(!layouts.arrays_fit(id, &mem));
}

#[test]
fn subclass_keeps_the_superclass_offsets() {
    let mut layouts = MemLayouts::default();
    let base = vector();
    let base_id = layouts.of(&base);
    let mut properties = vec![field("W", Type::Float, 1)];
    properties.extend(base.properties.iter().cloned());
    let derived = Arc::new(StructLayout::new("Plane".to_owned(), properties, 0, None));
    let id = layouts.of_class(&derived, Some((base_id, 3)));
    let words: Vec<u32> = layouts.get(id).fields.iter().map(|f| f.word).collect();
    assert_eq!(words, [3, 0, 1, 2]);
}
