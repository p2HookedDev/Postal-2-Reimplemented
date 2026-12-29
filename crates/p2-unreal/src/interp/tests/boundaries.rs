use super::*;
use crate::FunctionProfiling::{Off, On};
use Value::Array;

const PACKAGE: &str = "Fixture";
const CLASS: &str = "Thing";
const CURSOR: &str = "Cursor";
const ITEMS: &str = "Items";
const SLOTS: &str = "Slots";
const RUN: &str = "Run";
const HITS: &str = "Hits";
const ACTOR: &str = "Actor";
const OTHER: &str = "Other";
const SHORT: &str = "Short";
const BAD_END: &str = "BadEnd";
const INSERT: &str = "Insert";
const BASE: &str = "BaseClass";
const CURRENT: &str = "Current";
const RESULT: &str = "ReturnValue";

fn counted_class(p: &mut PackageBuilder, parent: Option<i32>) -> (i32, i32) {
    let class = p.class(CLASS, parent);
    let cursor = p.int_property(class, CURSOR, 0);
    let step = p.native_function(class, "AddAdd_Int", 165);
    p.int_property(step, "A", CPF_PARM | CPF_OUT_PARM);
    (class, cursor)
}

fn vector_type(p: &mut PackageBuilder) -> i32 {
    let vec = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vec, axis, PropertyType::Float, 0);
    }
    vec
}

fn all_actors(p: &mut PackageBuilder, class: i32) {
    let each = p.native_function(class, "AllActors", 304);
    p.property(each, BASE, PropertyType::Object, CPF_PARM);
    p.property(each, "Item", PropertyType::Object, CPF_PARM | CPF_OUT_PARM);
}

fn step(code: Script, cursor: i32) -> Script {
    code.byte(165).token(Token::InstanceVariable).object(cursor).token(Token::EndFunctionParms)
}

#[test]
fn assignments_capture_the_index_and_grow_a_direct_element_before_the_rhs() {
    let mut p = PackageBuilder::new(PACKAGE);
    let (class, cursor) = counted_class(&mut p, None);
    let items = p.array_property(class, ITEMS, PropertyType::Int, 0);
    let f = p.function(class, RUN, 0);
    let code = step(Script::new().token(Token::Let).token(Token::DynArrayElement), cursor)
        .token(Token::InstanceVariable).object(items).token(Token::InstanceVariable).object(cursor)
        .token(Token::Let).token(Token::DynArrayElement).token(Token::IntConst).int(3)
        .token(Token::InstanceVariable).object(items).token(Token::DynArrayLength).token(Token::InstanceVariable).object(items);
    let code = code.token(Token::Let).token(Token::DynArrayElement).token(Token::IntConst).int(-1)
        .token(Token::InstanceVariable).object(items);
    p.script(f, step(code, cursor).token(Token::Return).token(Token::DynArrayElement)
        .token(Token::IntConst).int(4).token(Token::InstanceVariable).object(items));
    let (mut vm, class, object) = fixture(p, "array-order");
    let f = vm.find_function(class, RUN).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(object, CURSOR, Int(0)));
        assert!(vm.store.set(object, ITEMS, Array(vec![])));
        assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Int(0)));
        assert_eq!(vm.store.get(object, CURSOR), Some(Int(2)));
        assert_eq!(vm.store.get(object, ITEMS), Some(Array(vec![Int(1), Int(0), Int(0), Int(4)])));
    }
}

#[test]
fn array_edits_resolve_the_receiver_first_and_clamp_the_range() {
    let mut p = PackageBuilder::new(PACKAGE);
    let (class, cursor) = counted_class(&mut p, None);
    let slots = p.property(class, SLOTS, PropertyType::Object, 0);
    p.array_dim(slots, 2);
    let items = p.array_property(class, ITEMS, PropertyType::Int, 0);
    let cases = [
        (INSERT, Token::DynArrayInsert, None, 1, vec![1, 0, 2, 3]),
        ("Remove", Token::DynArrayRemove, None, 1, vec![1, 3]),
        ("Append", Token::DynArrayInsert, Some(99), 1, vec![1, 2, 3, 0]),
        ("Trim", Token::DynArrayRemove, Some(1), 99, vec![1]),
        ("Front", Token::DynArrayRemove, Some(-1), 1, vec![2, 3]),
        ("Negative", Token::DynArrayInsert, Some(1), -1, vec![1, 2, 3]),
    ];
    for &(name, op, index, count, _) in &cases {
        let f = p.function(class, name, 0);
        let code = step(Script::new().token(op).token(Token::Context).token(Token::ArrayElement), cursor)
            .token(Token::InstanceVariable).object(slots).word(5).byte(12).token(Token::InstanceVariable).object(items);
        let code = match index {
            Some(i) => code.token(Token::IntConst).int(i),
            None => code.token(Token::InstanceVariable).object(cursor),
        };
        p.script(f, code.token(Token::IntConst).int(count).token(Token::Return).token(Token::Nothing));
    }
    let (mut vm, class, object) = fixture(p, "array-edits");
    let other = vm.new_object(class, None);
    assert!(vm.store.set(object, SLOTS, Array(vec![Object(Some(other)), Object(None)])));
    for (name, _, _, _, expected) in cases {
        let f = vm.find_function(class, name).unwrap().unwrap();
        assert!(vm.store.set(object, CURSOR, Int(0)));
        assert!(vm.store.set(other, ITEMS, Array(vec![Int(1), Int(2), Int(3)])));
        vm.call(&f, Some(object), class, []).unwrap();
        assert_eq!(vm.store.get(object, CURSOR), Some(Int(1)));
        assert_eq!(vm.store.get(other, ITEMS), Some(Array(expected.into_iter().map(Int).collect())), "{name}");
    }
}

#[test]
fn nested_switches_evaluate_fallthrough_cases_without_testing_them_again() {
    let mut p = PackageBuilder::new(PACKAGE);
    let (class, cursor) = counted_class(&mut p, None);
    let f = p.function(class, RUN, 0);
    let code = Script::new().token(Token::Switch).byte(4).token(Token::IntOne)
        .token(Token::Case).word(19).token(Token::IntOne)
        .token(Token::Switch).byte(4).token(Token::IntZero)
        .token(Token::Case).word(16).token(Token::IntOne)
        .token(Token::Return).token(Token::IntZero)
        .token(Token::Case).word(u16::MAX);
    assert_eq!(code.offset(), 19);
    let code = step(code.token(Token::Case).word(35), cursor)
        .token(Token::Return).token(Token::InstanceVariable).object(cursor);
    assert_eq!(code.offset(), 35);
    p.script(f, code.token(Token::Case).word(u16::MAX).token(Token::Return).token(Token::IntZero));
    let (mut vm, class, object) = fixture(p, "nested-switch");
    let f = vm.find_function(class, RUN).unwrap().unwrap();
    for n in 1..=3 {
        assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Int(n)));
        assert_eq!(vm.store.get(object, CURSOR), Some(Int(n)));
    }
}

#[test]
fn iterators_capture_outputs_once_and_keep_the_last_hit_only_on_break() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let (class, cursor) = counted_class(&mut p, Some(actor));
    let slots = p.property(class, SLOTS, PropertyType::Object, 0);
    p.array_dim(slots, 3);
    let hits = p.int_property(class, HITS, 0);
    all_actors(&mut p, class);
    let cases = [("Exhaust", Token::IteratorNext), ("Break", Token::IteratorPop)];
    for (name, finish) in cases {
        let f = p.function(class, name, 0);
        let code = Script::new().token(Token::Iterator).byte(0x61).byte(48).token(Token::NoObject).token(Token::ArrayElement);
        let code = step(code, cursor).token(Token::InstanceVariable).object(slots).token(Token::EndFunctionParms);
        let end = code.offset() as u16 + 2 + 7 + u16::from(finish == Token::IteratorNext);
        let code = step(code.word(end), hits).token(finish);
        let code = if finish == Token::IteratorNext { code.token(Token::IteratorPop) } else { code };
        p.script(f, code.token(Token::Return).token(Token::InstanceVariable).object(hits));
    }
    let (mut vm, class, object) = fixture(p, "iterator-outputs");
    let other = vm.new_object(class, None);
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (name, finish) in cases {
            let f = vm.find_function(class, name).unwrap().unwrap();
            let guard = Object(Some(other));
            assert!(vm.store.set(object, SLOTS, Array(vec![guard.clone(); 3])));
            assert!(vm.store.set(object, CURSOR, Int(0)));
            assert!(vm.store.set(object, HITS, Int(0)));
            let (count, left) = if finish == Token::IteratorNext { (2, None) } else { (1, Some(object)) };
            assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Int(count)));
            assert_eq!(vm.store.get(object, CURSOR), Some(Int(1)), "{name}");
            assert_eq!(vm.store.get(object, SLOTS), Some(Array(vec![Object(left), guard.clone(), guard])));
        }
    }
}

#[test]
fn empty_context_returns_the_declared_zero_and_only_validates_taken_skips() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let other = p.property(class, OTHER, PropertyType::Object, 0);
    let vec = vector_type(&mut p);
    let cases = [
        ("ObjectResult", PropertyType::Object, 4, Object(None)),
        ("TextResult", PropertyType::Str, 12, text("")),
        ("VectorResult", PropertyType::Struct(vec), 12, vector(0.0, 0.0, 0.0)),
        ("ByteResult", PropertyType::Byte, 1, Byte(0)),
    ];
    let mut expected = Vec::new();
    for (name, ty, size, zero) in cases {
        let f = p.function(class, name, 0);
        p.property(f, RESULT, ty, CPF_PARM | CPF_RETURN_PARM);
        let field = p.property(class, &format!("{name}Field"), ty, 0);
        let token = if matches!(ty, PropertyType::Str) { Token::ClassContext } else { Token::Context };
        p.script(f, Script::new().token(Token::Return).token(token).token(Token::NoObject)
            .word(5).byte(size).token(Token::InstanceVariable).object(field));
        expected.push((name, zero));
    }
    let malformed = [(SHORT, Token::Context, 1), ("Long", Token::ClassContext, u16::MAX)];
    for (name, token, length) in malformed {
        let f = p.function(class, name, 0);
        p.script(f, Script::new().token(Token::Return).token(token).token(Token::InstanceVariable).object(other)
            .word(length).byte(4).token(Token::IntConst).int(42));
    }
    let (mut vm, class, object) = fixture(p, "empty-context");
    for (name, expected) in expected {
        let f = vm.find_function(class, name).unwrap().unwrap();
        assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(expected), "{name}");
    }
    for (name, _, _) in malformed {
        let f = vm.find_function(class, name).unwrap().unwrap();
        assert!(matches!(vm.call(&f, Some(object), class, []), Err(Error::BadContextSkip { member_size: 5, .. })), "{name}");
    }
    assert!(vm.store.set(object, OTHER, Object(Some(object))));
    let f = vm.find_function(class, SHORT).unwrap().unwrap();
    assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Int(42)));
}

#[test]
fn skipped_context_temporaries_use_member_and_function_metadata_before_a_switch() {
    let mut p = PackageBuilder::new(PACKAGE);
    let vec = PropertyType::Struct(vector_type(&mut p));
    let class = p.class(CLASS, None);
    let other = p.property(class, OTHER, PropertyType::Object, 0);
    let words = p.property(class, "Words", PropertyType::Str, 0);
    let point = p.property(class, "Point", vec, 0);
    let points = p.array_property(class, "Points", vec, 0);
    let answer = p.function(class, "Answer", 0);
    p.property(answer, RESULT, vec, CPF_PARM | CPF_RETURN_PARM);
    p.script(answer, Script::new().token(Token::Return).token(Token::InstanceVariable).object(point));
    let cases = [
        ("ComparePoint", 12, vec, 5, Token::InstanceVariable, point),
        ("CompareText", 0, PropertyType::Str, 5, Token::InstanceVariable, words),
        ("CompareCall", 12, vec, 6, Token::FinalFunction, answer),
        ("CompareElement", 12, vec, 7, Token::DynArrayElement, points),
    ];
    for &(name, width, ty, skip, token, reference) in &cases {
        let f = p.function(class, name, 0);
        let candidate = p.property(f, "Candidate", ty, CPF_PARM);
        let mut code = Script::new().token(Token::Switch).byte(width).token(Token::Context)
            .token(Token::InstanceVariable).object(other).word(skip).byte(12).token(token);
        if token == Token::DynArrayElement {
            code = code.token(Token::IntZero).token(Token::InstanceVariable);
        }
        code = code.object(reference);
        if token == Token::FinalFunction {
            code = code.token(Token::EndFunctionParms);
        }
        let default = code.offset() as u16 + 10;
        p.script(f, code.token(Token::Case).word(default).token(Token::LocalVariable).object(candidate)
            .token(Token::Return).token(Token::IntOne)
            .token(Token::Case).word(u16::MAX).token(Token::Return).token(Token::IntZero));
    }
    let (mut vm, class, this) = fixture(p, "context-selector");
    let target = vm.new_object(class, None);
    let live = vector(1.0, 2.0, 3.0);
    assert!(vm.store.set(target, "Point", live.clone()));
    assert!(vm.store.set(target, "Points", Array(vec![live.clone()])));
    assert!(vm.store.set(target, "Words", text("Item")));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (name, width, ..) in cases {
            let f = vm.find_function(class, name).unwrap().unwrap();
            let samples = if width == 0 {
                [(None, text("\0after"), 1), (Some(target), text("ITEM"), 1), (None, text("other"), 0)]
            } else {
                [(None, vector(-0.0, 0.0, 0.0), 0), (Some(target), live.clone(), 1), (None, vector(0.0, 0.0, 0.0), 1)]
            };
            for (receiver, input, expected) in samples {
                assert!(vm.store.set(this, OTHER, Object(receiver)));
                assert_eq!(vm.call(&f, Some(this), class, [input]).unwrap(), Some(Int(expected)), "{name}");
            }
        }
    }
}

#[test]
fn zero_sized_skipped_context_does_not_clear_an_assignment_destination() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let other = p.property(class, OTHER, PropertyType::Object, 0);
    let count = p.int_property(class, CURSOR, 0);
    let flag = p.property(class, "Flag", PropertyType::Bool, 0);
    let assign = "AssignBool";
    let f = p.function(class, assign, 0);
    p.script(f, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(flag)
        .token(Token::Context).token(Token::NoObject).word(1).byte(0).token(Token::True)
        .token(Token::Return).token(Token::InstanceVariable).object(flag));
    let cases = [(SHORT, Token::Context, 0, 23), ("ClassSkip", Token::ClassContext, 0, 23), (RUN, Token::Context, 4, 0)];
    for (name, token, size, _) in cases {
        let f = p.function(class, name, 0);
        p.script(f, Script::new().token(Token::Let).token(Token::InstanceVariable).object(count)
            .token(token).token(Token::InstanceVariable).object(other).word(1).byte(size).token(Token::IntOne)
            .token(Token::Return).token(Token::InstanceVariable).object(count));
    }
    let (mut vm, class, this) = fixture(p, "context-no-write");
    let f = vm.find_function(class, assign).unwrap().unwrap();
    assert!(vm.store.set(this, "Flag", Bool(true)));
    assert_eq!(vm.call(&f, Some(this), class, []).unwrap(), Some(Bool(false)));
    for (name, _, _, expected) in cases {
        let f = vm.find_function(class, name).unwrap().unwrap();
        for (receiver, result) in [(None, expected), (Some(this), 1), (None, expected)] {
            assert!(vm.store.set(this, OTHER, Object(receiver)));
            assert!(vm.store.set(this, CURSOR, Int(23)));
            assert_eq!(vm.call(&f, Some(this), class, []).unwrap(), Some(Int(result)), "{name}");
        }
    }
}

#[test]
fn a_skipped_inner_iterator_preserves_the_outer_cursor() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let (class, cursor) = counted_class(&mut p, Some(actor));
    let out = p.property(class, CURRENT, PropertyType::Object, 0);
    all_actors(&mut p, class);
    let call = |code: Script| code.byte(0x61).byte(48).token(Token::NoObject)
        .token(Token::InstanceVariable).object(out).token(Token::EndFunctionParms);
    let f = p.function(class, RUN, 0);
    let code = call(Script::new().token(Token::Iterator)).word(39);
    let code = call(code.token(Token::Iterator).token(Token::Context).token(Token::NoObject).word(9).byte(0))
        .word(30).token(Token::IteratorNext);
    assert_eq!(code.offset(), 30);
    let code = step(code.token(Token::IteratorPop), cursor).token(Token::IteratorNext);
    assert_eq!(code.offset(), 39);
    p.script(f, code.token(Token::IteratorPop).token(Token::Return).token(Token::InstanceVariable).object(cursor));
    let bad = p.function(class, BAD_END, 0);
    p.script(bad, call(Script::new().token(Token::Iterator)).word(12).token(Token::Nothing).token(Token::IteratorPop));
    let (mut vm, class, object) = fixture(p, "nested-iterators");
    vm.new_object(class, None);
    let f = vm.find_function(class, RUN).unwrap().unwrap();
    assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Int(2)));
    let f = vm.find_function(class, BAD_END).unwrap().unwrap();
    assert!(matches!(vm.call(&f, Some(object), class, []), Err(Error::BadJump(12))));
}

#[test]
fn impossible_array_growth_is_rejected_without_changing_storage() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let items = p.array_property(class, ITEMS, PropertyType::Int, 0);
    let cases = [
        ("Grow", Script::new().token(Token::Let).token(Token::DynArrayLength).token(Token::InstanceVariable).object(items)
            .token(Token::IntConst).int(i32::MAX)),
        ("Assign", Script::new().token(Token::Let).token(Token::DynArrayElement).token(Token::IntConst).int(i32::MAX)
            .token(Token::InstanceVariable).object(items).token(Token::IntOne)),
        (INSERT, Script::new().token(Token::DynArrayInsert).token(Token::InstanceVariable).object(items)
            .token(Token::IntZero).token(Token::IntConst).int(i32::MAX)),
    ];
    let names = cases.each_ref().map(|(name, _)| *name);
    for (name, code) in cases {
        let f = p.function(class, name, 0);
        p.script(f, code.token(Token::Return).token(Token::Nothing));
    }
    let (mut vm, class, object) = fixture(p, "array-limits");
    for name in names {
        let f = vm.find_function(class, name).unwrap().unwrap();
        assert!(matches!(vm.call(&f, Some(object), class, []), Err(Error::ArrayTooLarge(_))));
        assert_eq!(vm.store.get(object, ITEMS), Some(Array(vec![])));
    }
}

#[test]
fn switch_compares_the_declared_bytes_including_the_float_sign() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    assert!(case_matches(0, &text("Alpha\0tail"), &text("ALPHA")));
    assert!(!case_matches(0, &text("Alpha"), &text("Beta")));
    let cases = [("LowByte", 1, 257, 1, 1), ("WholeWord", 4, 257, 1, 0), ("SignedZero", 4, i32::MIN, 0, 0)];
    for (name, size, a, b, _) in cases {
        let f = p.function(class, name, 0);
        let token = if a == i32::MIN { Token::FloatConst } else { Token::IntConst };
        p.script(f, Script::new().token(Token::Switch).byte(size).token(token).int(a)
            .token(Token::Case).word(17).token(token).int(b).token(Token::Return).token(Token::IntOne)
            .token(Token::Case).word(u16::MAX).token(Token::Return).token(Token::IntZero));
    }
    let (mut vm, class, object) = fixture(p, "switch-width");
    for (name, _, _, _, expected) in cases {
        let f = vm.find_function(class, name).unwrap().unwrap();
        assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Int(expected)), "{name}");
    }
}

#[test]
fn empty_trace_captures_both_vector_indices_but_only_clears_the_actor() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let (class, cursor) = counted_class(&mut p, Some(actor));
    let vec = vector_type(&mut p);
    let out = p.property(class, CURRENT, PropertyType::Object, 0);
    let slots = p.property(class, SLOTS, PropertyType::Struct(vec), 0);
    p.array_dim(slots, 2);
    let each = p.native_function(actor, "TraceActors", 309);
    p.property(each, BASE, PropertyType::Object, CPF_PARM);
    p.property(each, ACTOR, PropertyType::Object, CPF_PARM | CPF_OUT_PARM);
    for name in ["HitLoc", "HitNorm"] {
        p.property(each, name, PropertyType::Struct(vec), CPF_PARM | CPF_OUT_PARM);
    }
    p.property(each, "End", PropertyType::Struct(vec), CPF_PARM);
    let f = p.function(class, RUN, 0);
    let mut code = Script::new().token(Token::Iterator).byte(0x61).byte(53).token(Token::NoObject)
        .token(Token::InstanceVariable).object(out);
    for _ in 0..2 {
        code = step(code.token(Token::ArrayElement), cursor).token(Token::InstanceVariable).object(slots);
    }
    let code = code.token(Token::VectorConst).int(0).int(0).int(0).token(Token::EndFunctionParms);
    let end = code.offset() as u16 + 5;
    p.script(f, code.word(end).token(Token::Return).token(Token::IntZero).token(Token::IteratorNext)
        .token(Token::IteratorPop).token(Token::Return).token(Token::InstanceVariable).object(cursor));
    let (mut vm, class, object) = fixture(p, "empty-trace");
    let f = vm.find_function(class, RUN).unwrap().unwrap();
    let guard = Array(vec![vector(1.0, 2.0, 3.0), vector(4.0, 5.0, 6.0)]);
    assert!(vm.store.set(object, CURRENT, Object(Some(object))));
    assert!(vm.store.set(object, SLOTS, guard.clone()));
    assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Int(2)));
    assert_eq!(vm.store.get(object, CURRENT), Some(Object(None)));
    assert_eq!(vm.store.get(object, SLOTS), Some(guard));
}

#[test]
fn a_missed_case_must_jump_forward_to_another_case() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let cases = [("SelfLoop", 3), ("Operand", 5), ("Body", 7)];
    for (name, offset) in cases {
        let f = p.function(class, name, 0);
        p.script(f, Script::new().token(Token::Switch).byte(4).token(Token::IntOne)
            .token(Token::Case).word(offset).token(Token::IntZero).token(Token::Return).token(Token::IntOne));
    }
    let (mut vm, class, object) = fixture(p, "bad-case");
    for (name, offset) in cases {
        let f = vm.find_function(class, name).unwrap().unwrap();
        assert!(matches!(vm.call(&f, Some(object), class, []), Err(Error::BadJump(at)) if at == offset));
    }
}

#[test]
fn out_of_range_array_reads_preserve_the_element_type() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let items = p.array_property(class, ITEMS, PropertyType::Object, 0);
    let cases = [("Before", -1), ("After", i32::MAX)];
    for (name, index) in cases {
        let f = p.function(class, name, 0);
        p.property(f, RESULT, PropertyType::Object, CPF_PARM | CPF_RETURN_PARM);
        p.script(f, Script::new().token(Token::Return).token(Token::DynArrayElement)
            .token(Token::IntConst).int(index).token(Token::InstanceVariable).object(items));
    }
    let (mut vm, class, object) = fixture(p, "array-read");
    for (name, _) in cases {
        let f = vm.find_function(class, name).unwrap().unwrap();
        assert_eq!(vm.call(&f, Some(object), class, []).unwrap(), Some(Object(None)), "{name}");
        assert_eq!(vm.store.get(object, ITEMS), Some(Array(vec![])));
    }
}

#[test]
fn nested_class_defaults_follow_the_inner_receiver_across_nulls() {
    const TYPE: &str = "SelectedType";
    const CHILD: &str = "Child";
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let other = p.property(class, OTHER, PropertyType::Object, 0);
    let selected = p.property(class, TYPE, PropertyType::Object, 0);
    let cursor = p.int_property(class, CURSOR, 0);
    p.default_int(class, CURSOR, 7);
    let child = p.class(CHILD, Some(class));
    p.default_int(child, CURSOR, 19);
    let f = p.function(class, RUN, 0);
    p.script(f, Script::new().token(Token::Return)
        .token(Token::Context).token(Token::InstanceVariable).object(other).word(14).byte(4)
        .token(Token::ClassContext).token(Token::InstanceVariable).object(selected).word(5).byte(4)
        .token(Token::DefaultVariable).object(cursor));
    let (mut vm, class, caller) = fixture(p, "nested-defaults");
    let child = vm.find_class(PACKAGE, CHILD).unwrap();
    let base_type = vm.class_object(class);
    let child_type = vm.class_object(child);
    let receiver = vm.new_object(class, None);
    assert!(vm.store.set(receiver, CURSOR, Int(42)));
    assert!(vm.store.set(caller, TYPE, Object(Some(base_type))));
    let f = vm.find_function(class, RUN).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (outer, inner, expected) in [
            (None, Some(child_type), 0),
            (Some(receiver), Some(child_type), 19),
            (Some(receiver), None, 0),
            (Some(receiver), Some(base_type), 7),
            (Some(receiver), Some(child_type), 19),
        ] {
            assert!(vm.store.set(caller, OTHER, Object(outer)));
            assert!(vm.store.set(receiver, TYPE, Object(inner)));
            assert_eq!(vm.call(&f, Some(caller), class, []).unwrap(), Some(Int(expected)));
        }
    }
}
