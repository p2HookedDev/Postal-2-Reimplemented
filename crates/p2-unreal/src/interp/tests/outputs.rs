use super::*;
use crate::FunctionProfiling::{Off, On};
use Value::{Array, Struct};

const PACKAGE: &str = "Fixture";
const CLASS: &str = "Thing";
const ORDERED: &str = "Ordered";
const SUM: &str = "Sum";
const SNAPSHOT: &str = "Snapshot";
const SEEN: &str = "Seen";
const HEAD: &str = "Head";
const SOURCE: &str = "Source";
const LEFT: &str = "left";
const CURSOR: &str = "Cursor";
const ROWS: &str = "Rows";
const AXES: &str = "Axes";
const OUTPUT: u32 = CPF_PARM | CPF_OUT_PARM;

fn post_increment(p: &mut PackageBuilder, class: i32) {
    let step = p.native_function(class, "AddAdd_Int", 165);
    p.int_property(step, "A", OUTPUT);
}

#[test]
fn nested_script_destinations_capture_indices_once_in_argument_order() {
    let mut p = PackageBuilder::new(PACKAGE);
    let row = p.struct_type("Row");
    let field = p.int_property(row, "Value", 0);
    p.int_property(row, "Guard", 0);
    let class = p.class(CLASS, None);
    let rows = p.array_property(class, ROWS, PropertyType::Struct(row), 0);
    let cursor = p.int_property(class, CURSOR, 0);
    post_increment(&mut p, class);
    let pair = p.function(class, "Pair", 0);
    let a = p.int_property(pair, "A", OUTPUT | CPF_OPTIONAL_PARM);
    let b = p.int_property(pair, "B", OUTPUT | CPF_OPTIONAL_PARM);
    let seen = p.int_property(class, SEEN, 0);
    p.script(pair, Script::new()
        .token(Token::Let).token(Token::InstanceVariable).object(seen).token(Token::LocalVariable).object(a)
        .token(Token::Let).token(Token::LocalVariable).object(a).token(Token::IntConst).int(11)
        .token(Token::Let).token(Token::LocalVariable).object(b).token(Token::IntConst).int(22)
        .token(Token::Return).token(Token::Nothing));
    let cases = [
        ("Aliased", [Some(0), Some(0)], 3, 0, [11, 5]),
        (ORDERED, [Some(-1), Some(-1)], 3, 2, [11, 22]),
        ("Gap", [None, Some(-1)], 0, 1, [22, 5]),
        ("PastEnd", [Some(2), Some(1)], 0, 0, [3, 22]),
    ];
    for (name, indices, ..) in cases {
        let caller = p.function(class, name, 0);
        let mut code = Script::new().token(Token::FinalFunction).object(pair);
        for index in indices {
            let Some(index) = index else {
                code = code.token(Token::Nothing);
                continue;
            };
            code = code.token(Token::StructMember).object(field).token(Token::DynArrayElement);
            code = if index == -1 {
                code.byte(165).token(Token::InstanceVariable).object(cursor).token(Token::EndFunctionParms)
            } else {
                code.token(Token::IntConst).int(index)
            };
            code = code.token(Token::InstanceVariable).object(rows);
        }
        p.script(caller, code.token(Token::EndFunctionParms).token(Token::Return).token(Token::Nothing));
    }
    let (mut vm, class, object) = fixture(p, "nested-outputs");
    let data = |[x, y]: [i32; 2]| Array(vec![Struct(vec![Int(x), Int(99)]), Struct(vec![Int(y), Int(88)])]);
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (name, _, first, steps, result) in cases {
            assert!(vm.store.set(object, ROWS, data([3, 5])));
            assert!(vm.store.set(object, CURSOR, Int(0)));
            let f = vm.find_function(class, name).unwrap().unwrap();
            vm.call(&f, Some(object), class, []).unwrap();
            assert_eq!(vm.store.get(object, SEEN), Some(Int(first)), "{name}");
            assert_eq!(vm.store.get(object, CURSOR), Some(Int(steps)), "{name}");
            assert_eq!(vm.store.get(object, ROWS), Some(data(result)), "{name}");
        }
    }
}

#[test]
fn later_argument_edits_keep_the_captured_slot_or_discard_a_removed_destination() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let rows = p.array_property(class, ROWS, PropertyType::Int, 0);
    let add = p.native_function(class, "AddEqual_IntInt", 161);
    p.int_property(add, "A", OUTPUT);
    p.int_property(add, "B", CPF_PARM);
    let update = p.function(class, SUM, 0);
    let a = p.int_property(update, "Slot", OUTPUT);
    let b = p.int_property(update, "Amount", CPF_PARM);
    p.script(update, Script::new().token(Token::Return).byte(161)
        .token(Token::LocalVariable).object(a).token(Token::LocalVariable).object(b).token(Token::EndFunctionParms));
    let cases = [
        ("Insert", Token::DynArrayInsert, 0, 1, vec![0, 12, 5, 9], vec![0, 10, 5, 9]),
        ("Shift", Token::DynArrayRemove, 0, 1, vec![5, 12], vec![5, 16]),
        ("Drop", Token::DynArrayRemove, 1, 2, vec![3], vec![3]),
        ("Expand", Token::DynArrayInsert, 3, 512, vec![3, 12, 9], vec![3, 12, 9]),
    ];
    for &(name, op, start, count, ..) in &cases {
        let edit = p.function(class, name, 0);
        p.script(edit, Script::new().token(op).token(Token::InstanceVariable).object(rows)
            .token(Token::IntConst).int(start).token(Token::IntConst).int(count)
            .token(Token::Return).token(Token::IntConst).int(7));
        for prefix in [SNAPSHOT, ORDERED] {
            let f = p.function(class, &format!("{prefix}{name}"), 0);
            let code = if prefix == SNAPSHOT { Script::new().token(Token::FinalFunction).object(update) } else { Script::new().byte(161) };
            p.script(f, code.token(Token::DynArrayElement).token(Token::IntOne).token(Token::InstanceVariable).object(rows)
                .token(Token::FinalFunction).object(edit).token(Token::EndFunctionParms).token(Token::EndFunctionParms)
                .token(Token::Return).token(Token::Nothing));
        }
    }
    let (mut vm, class, this) = fixture(p, "array-out-mutation");
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (name, _, _, count, snapshot, ordered) in &cases {
            for (prefix, expected) in [(SNAPSHOT, snapshot), (ORDERED, ordered)] {
                let f = vm.find_function(class, &format!("{prefix}{name}")).unwrap().unwrap();
                assert!(vm.store.set(this, ROWS, Array(vec![Int(3), Int(5), Int(9)])));
                vm.call(&f, Some(this), class, []).unwrap();
                let mut expected = expected.clone();
                if *count == 512 {
                    expected.resize(515, 0);
                }
                assert_eq!(vm.store.get(this, ROWS), Some(Array(expected.into_iter().map(Int).collect())), "{prefix}{name}");
            }
        }
    }
}

#[test]
fn compound_assignment_reads_the_destination_after_the_rhs() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let cursor = p.int_property(class, CURSOR, 0);
    post_increment(&mut p, class);
    let add = p.native_function(class, "AddEqual_IntInt", 161);
    p.int_property(add, "A", OUTPUT);
    p.int_property(add, "B", CPF_PARM);
    let sum = p.function(class, SUM, 0);
    p.script(sum, Script::new().token(Token::Return).byte(161).token(Token::InstanceVariable).object(cursor)
        .byte(165).token(Token::InstanceVariable).object(cursor).token(Token::EndFunctionParms).token(Token::EndFunctionParms));
    let copy = p.function(class, "Copy", 0);
    let first = p.int_property(copy, "First", OUTPUT);
    p.int_property(copy, "Second", CPF_PARM);
    p.script(copy, Script::new().token(Token::Return).token(Token::LocalVariable).object(first));
    let script = p.function(class, SNAPSHOT, 0);
    p.script(script, Script::new().token(Token::Return).token(Token::FinalFunction).object(copy)
        .token(Token::InstanceVariable).object(cursor).byte(165).token(Token::InstanceVariable).object(cursor)
        .token(Token::EndFunctionParms).token(Token::EndFunctionParms));
    let (mut vm, class, object) = fixture(p, "compound-outputs");
    let f = vm.find_function(class, SUM).unwrap().unwrap();
    let snapshot = vm.find_function(class, SNAPSHOT).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(object, CURSOR, Int(3)));
        assert_eq!(vm.call(&snapshot, Some(object), class, []).unwrap(), Some(Int(3)));
        assert_eq!(vm.store.get(object, CURSOR), Some(Int(3)));
        assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Int(7)));
        assert_eq!(vm.store.get(object, CURSOR), Some(Int(7)));
    }
}

#[test]
fn split_string_stores_the_head_last_when_outputs_alias() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let source = p.property(class, SOURCE, PropertyType::Str, 0);
    let head = p.property(class, HEAD, PropertyType::Str, 0);
    let split = p.native_function(class, "SplitStringSingle", 0);
    p.property(split, "S", PropertyType::Str, OUTPUT);
    p.property(split, "Delim", PropertyType::Str, CPF_PARM);
    p.property(split, "Res", PropertyType::Str, OUTPUT);
    let cases = [("Separate", head, "right", LEFT), ("Shared", source, LEFT, "untouched")];
    for (name, dest, ..) in cases {
        let caller = p.function(class, name, 0);
        p.script(caller, Script::new().token(Token::Return).token(Token::FinalFunction).object(split)
            .token(Token::InstanceVariable).object(source).token(Token::StringConst).byte(b'|').byte(0)
            .token(Token::InstanceVariable).object(dest).token(Token::EndFunctionParms));
    }
    let (mut vm, class, object) = fixture(p, "split-outputs");
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (name, _, rest, result) in cases {
            assert!(vm.store.set(object, SOURCE, text("left|right")));
            assert!(vm.store.set(object, HEAD, text("untouched")));
            let f = vm.find_function(class, name).unwrap().unwrap();
            assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Bool(true)));
            assert_eq!(vm.store.get(object, SOURCE), Some(text(rest)));
            assert_eq!(vm.store.get(object, HEAD), Some(text(result)));
        }
    }
}

#[test]
fn vector_natives_write_shared_static_elements_in_xyz_order() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let vec = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vec, axis, PropertyType::Float, 0);
    }
    let rotation = p.struct_type("Rotator");
    for axis in ["Pitch", "Yaw", "Roll"] {
        p.int_property(rotation, axis, 0);
    }
    let axes = p.property(class, AXES, PropertyType::Struct(vec), 0);
    p.array_dim(axes, 3);
    let cursor = p.int_property(class, CURSOR, 0);
    post_increment(&mut p, class);
    let ordered = p.function(class, ORDERED, 0);
    let mut code = Script::new().byte(229).token(Token::RotationConst).int(0).int(0).int(0);
    for _ in 0..3 {
        code = code.token(Token::ArrayElement).byte(165).token(Token::InstanceVariable).object(cursor)
            .token(Token::EndFunctionParms).token(Token::InstanceVariable).object(axes);
    }
    p.script(ordered, code.token(Token::EndFunctionParms).token(Token::Return).token(Token::Nothing));
    let cases = [("Forward", "GetAxes", 229), ("Backward", "GetUnAxes", 230), ("Inverse", "Invert", 227)];
    for (name, native, index) in cases {
        let op = p.native_function(class, native, index);
        let caller = p.function(class, name, 0);
        let mut code = Script::new().byte(index as u8);
        if index != 227 {
            p.property(op, "A", PropertyType::Struct(rotation), CPF_PARM);
            code = code.token(Token::RotationConst).int(0).int(0).int(0);
        }
        for (axis, slot) in [("X", 0), ("Y", 1), ("Z", 0)] {
            p.property(op, axis, PropertyType::Struct(vec), OUTPUT);
            code = code.token(Token::ArrayElement).token(Token::IntConst).int(slot).token(Token::InstanceVariable).object(axes);
        }
        p.script(caller, code.token(Token::EndFunctionParms).token(Token::Return).token(Token::Nothing));
    }
    let (mut vm, class, object) = fixture(p, "axis-outputs");
    let guard = vector(8.0, 9.0, 10.0);
    for mode in [Off, On] {
        vm.profile_functions(mode);
        let f = vm.find_function(class, ORDERED).unwrap().unwrap();
        assert!(vm.store.set(object, CURSOR, Int(0)));
        vm.call(&f, Some(object), class, []).unwrap();
        assert_eq!(vm.store.get(object, CURSOR), Some(Int(3)));
        assert_eq!(vm.store.get(object, AXES), Some(Array(vec![
            vector(1.0, 0.0, 0.0), vector(0.0, 1.0, 0.0), vector(0.0, 0.0, 1.0),
        ])));
        for (name, _, index) in cases {
            let f = vm.find_function(class, name).unwrap().unwrap();
            let input = Array(vec![vector(1.0, 0.0, 0.0), vector(0.0, 1.0, 0.0), guard.clone()]);
            assert!(vm.store.set(object, AXES, input));
            vm.call(&f, Some(object), class, []).unwrap();
            let (z, y) = if index == 227 {
                (vector(-1.0, 0.0, 1.0), vector(0.0, 0.0, 0.0))
            } else {
                (vector(0.0, 0.0, 1.0), vector(0.0, 1.0, 0.0))
            };
            assert_eq!(vm.store.get(object, AXES), Some(Array(vec![z, y, guard.clone()])), "{name}");
        }
    }
}
