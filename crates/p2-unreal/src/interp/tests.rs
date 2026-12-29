use super::*;
use p2_package::Loader;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};
use Value::{Bool, Byte, Float, Int, Name, Object, Str};

fn fixture(package: PackageBuilder, tag: &str) -> (Vm<Arc<Loader>>, ClassId, ObjectId) {
    let dir = package.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Thing").unwrap();
    let object = vm.new_object(class, None);
    (vm, class, object)
}

fn vector(x: f32, y: f32, z: f32) -> Value {
    Value::Vector(Vector::new(x, y, z))
}

fn rot(pitch: i32, yaw: i32, roll: i32) -> Value {
    Value::Rotator(Rotator::new(pitch, yaw, roll))
}

fn text(s: &str) -> Value {
    Str(s.into())
}

#[test]
fn every_primitive_cast_has_a_value_case() {
    let mut vm = Vm::new(Arc::new(Loader::new(&std::env::temp_dir(), &[]).unwrap()));
    let name = vm.intern("FixtureName");
    let object = vm.stub("Fixture.Asset", "Texture");
    let cases = [
        (0x39, rot(3, 3, 3), vector(1.0, 0.0, 0.0)),
        (0x3a, Byte(255), Int(255)),
        (0x3b, Byte(128), Bool(true)),
        (0x3c, Byte(240), Float(240.0)),
        (0x3d, Int(-2), Byte(254)),
        (0x3e, Int(-1), Bool(true)),
        (0x3f, Int(-20), Float(-20.0)),
        (0x40, Bool(true), Byte(1)),
        (0x41, Bool(false), Int(0)),
        (0x42, Bool(true), Float(1.0)),
        (0x43, Float(-2.75), Byte(254)),
        (0x44, Float(-2.75), Int(-2)),
        (0x45, Float(-0.25), Bool(true)),
        (0x47, Object(Some(object)), Bool(true)),
        (0x48, Name(NameId::NONE), Bool(false)),
        (0x49, text("\t-257px"), Byte(255)),
        (0x4a, text("12abc"), Int(12)),
        (0x4b, text(" -3.2"), Bool(true)),
        (0x4c, text("2.5abc"), Float(2.5)),
        (0x4d, text("-.5x, +1e2,,99"), vector(-0.5, 100.0, 0.0)),
        (0x4e, text("16777217,2e3,-4.5"), rot(16777217, 2, -4)),
        (0x4f, vector(0.0, -0.5, 0.0), Bool(true)),
        (0x50, vector(1.0, 0.0, 0.0), rot(0, 0, 0)),
        (0x51, rot(-65536, 0, 131072), Bool(false)),
        (0x52, Byte(255), text("255")),
        (0x53, Int(-42), text("-42")),
        (0x54, Bool(true), text("True")),
        (0x55, Float(12.5), text("12.50")),
        (0x56, Object(Some(object)), text("Fixture.Asset")),
        (0x57, Name(name), text("FixtureName")),
        (0x58, vector(-1.25, 0.0, 2.0), text("-1.25,0.00,2.00")),
        (0x59, rot(-1, 65536, 65539), text("65535,0,3")),
    ];
    let mut cases = cases.into_iter();
    for kind in 0..=u8::MAX {
        let to = PrimCast::of(kind);
        if let Some(name) = p2_script::cast_name(kind) {
            let (slot, input, expected) = cases.next().unwrap();
            assert_eq!(slot, kind, "{name}");
            assert_eq!(cast(&vm, to, input).unwrap(), expected, "{name}");
        } else {
            assert!(matches!(cast(&vm, to, Int(0)), Err(Error::Unsupported(_))), "{kind:#x}");
        }
    }
    assert!(cases.next().is_none());
}

#[test]
fn prefix_casts_and_empty_context_values() {
    let vm = Vm::new(Arc::new(Loader::new(&std::env::temp_dir(), &[]).unwrap()));
    for (kind, input, expected) in [
        (0x4a, text("1e3"), Int(1)),
        (0x4a, text("   +123.5"), Int(123)),
        (0x4b, text("TrUe"), Bool(true)),
        (0x4b, text("False"), Bool(false)),
        (0x4b, text("0.5"), Bool(false)),
        (0x4c, text("1e3"), Float(1000.0)),
        (0x4c, text(" -3.5e+oops"), Float(-3.5)),
        (0x4d, text("bad,2"), vector(0.0, 2.0, 0.0)),
        (0x4e, text("123"), rot(123, 0, 0)),
        (0x4d, Int(0), vector(0.0, 0.0, 0.0)),
        (0x4e, Int(0), rot(0, 0, 0)),
        (0x51, Value::Struct(vec![Int(0), Int(-65535), Int(0)]), Bool(true)),
        (0x56, Object(None), text("None")),
        (0x59, Value::Struct(vec![Int(0), Int(-2), Int(0)]), text("0,65534,0")),
    ] {
        assert_eq!(cast(&vm, PrimCast::of(kind), input).unwrap(), expected, "{kind:#x}");
    }
}

#[test]
fn skip_bytecode_evaluates_a_nested_cast_and_side_effect_only_when_needed() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    let flag = package.int_property(class, "Called", 0);
    let rhs = package.function(class, "Rhs", 0);
    let body = Script::new().token(Token::Let).token(Token::InstanceVariable).object(flag).token(Token::IntOne)
        .token(Token::Return).token(Token::PrimitiveCast).byte(0x4b).token(Token::StringConst).byte(b'1').byte(b'x').byte(0);
    package.script(rhs, body);
    for (op, prefix, index) in [("AndAnd_BoolBool", "And", 130u8), ("OrOr_BoolBool", "Or", 132)] {
        let native = package.native_function(class, op, u16::from(index));
        package.property(native, "A", PropertyType::Bool, CPF_PARM);
        package.property(native, "B", PropertyType::Bool, CPF_PARM);
        for (lhs, suffix) in [(Token::False, "False"), (Token::True, "True")] {
            let function = package.function(class, &format!("{prefix}{suffix}"), 0);
            let body = Script::new().token(Token::Return).byte(index)
                .token(lhs).token(Token::Skip).byte(7).byte(0).token(Token::FinalFunction).object(rhs)
                .token(Token::EndFunctionParms).token(Token::EndFunctionParms);
            package.script(function, body);
        }
    }
    let (mut vm, class, object) = fixture(package, "skip-cast");
    for (name, result, called) in [("AndFalse", false, 0), ("AndTrue", true, 1), ("OrFalse", true, 1), ("OrTrue", true, 0)] {
        let function = vm.find_function(class, name).unwrap().unwrap();
        assert!(vm.store.set(object, "Called", Int(0)));
        assert_eq!(vm.call(&function, Some(object), class, []).unwrap(), Some(Bool(result)), "{name}");
        assert_eq!(vm.store.get(object, "Called"), Some(Int(called)), "{name}");
    }
}

#[test]
fn new_evaluates_flags_and_exposes_only_script_bits() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    package.int_property(class, "ObjectFlags", 0);
    package.property(class, "Outer", PropertyType::Object, 0);
    let flag = package.int_property(class, "Called", 0);
    let flags = package.function(class, "GetFlags", 0);
    package.script(flags, Script::new().token(Token::Let).token(Token::InstanceVariable).object(flag).token(Token::IntOne)
        .token(Token::Return).token(Token::IntConst).int(0x4000_4004));
    let make = package.function(class, "Make", 0);
    package.script(make, Script::new().token(Token::Return).token(Token::New).token(Token::SelfObject).token(Token::Nothing)
        .token(Token::FinalFunction).object(flags).token(Token::EndFunctionParms).token(Token::ObjectConst).object(class));
    let (mut vm, class, owner) = fixture(package, "new-flags");
    let function = vm.find_function(class, "Make").unwrap().unwrap();
    let result = vm.call(&function, Some(owner), class, []).unwrap();
    assert_eq!(vm.store.get(owner, "Called"), Some(Int(1)));
    let Some(Object(Some(made))) = result else { panic!("expected a new instance, got {result:?}") };
    assert_eq!(vm.store.get(made, crate::classes::Object::ObjectFlags), Some(Int(0x4004)));
    assert_eq!(vm.store.get(made, crate::classes::Object::Outer), Some(Object(Some(owner))));
}

#[test]
fn comparisons_recheck_function_results_after_the_deletion_tick() {
    use crate::FunctionProfiling;
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    package.property(class, "bDeleteMe", PropertyType::Bool, 0);
    package.int_property(class, "DeletedOnTick", 0);
    let get = package.function(class, "GetSelf", 0);
    package.script(get, Script::new().token(Token::Return).token(Token::SelfObject));
    for (name, op) in [("Gone", "EqualEqual_ObjectObject"), ("Live", "NotEqual_ObjectObject")] {
        let native = package.function(class, op, FUNC_NATIVE);
        package.property(native, "A", PropertyType::Object, CPF_PARM);
        package.property(native, "B", PropertyType::Object, CPF_PARM);
        let function = package.function(class, name, 0);
        package.script(function, Script::new().token(Token::Return).token(Token::FinalFunction).object(native)
            .token(Token::FinalFunction).object(get).token(Token::EndFunctionParms).token(Token::NoObject).token(Token::EndFunctionParms));
    }
    let (mut vm, class, object) = fixture(package, "object-comparison");
    assert!(vm.store.set(object, crate::classes::Actor::DeletedOnTick, Int(42)));
    assert!(vm.store.set(object, crate::classes::Actor::bDeleteMe, Bool(true)));
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (frame, gone) in [(42, false), (43, true)] {
            vm.world.frame = frame;
            for (name, expected) in [("Gone", gone), ("Live", !gone)] {
                let function = vm.find_function(class, name).unwrap().unwrap();
                assert_eq!(vm.call(&function, Some(object), class, []).unwrap(), Some(Bool(expected)), "{name} at {frame}");
            }
            let mut args = [Object(None), Object(Some(object))];
            assert_eq!(vm.call_native("EqualEqual_ObjectObject", None, &mut args).unwrap(), Some(Bool(gone)));
            assert_eq!(args[1], Object(Some(object)));
            let mut absent = [Object(Some(ObjectId(u32::MAX))), Object(None)];
            assert_eq!(vm.call_native("EqualEqual_ObjectObject", None, &mut absent).unwrap(), Some(Bool(true)));
        }
    }
}

struct Operators {
    vm: Vm<Arc<Loader>>,
    pending: std::collections::BTreeMap<&'static str, u8>,
}

impl Operators {
    fn check(&mut self, name: &str, args: &[Value], result: Value, written: Option<Value>) {
        assert_eq!(self.pending.remove(name), Some(args.len() as u8), "missing, repeated or wrong arity for {name}");
        let mut actual = args.to_vec();
        assert_eq!(self.vm.call_native(name, None, &mut actual).unwrap(), Some(result), "{name}");
        let mut expected = args.to_vec();
        if let Some(value) = written {
            expected[0] = value;
        }
        assert_eq!(actual, expected, "{name} arguments");
    }

    fn pure(&mut self, args: &[Value], cases: &[(&str, Value)]) {
        for (name, result) in cases {
            self.check(name, args, result.clone(), None);
        }
    }

    fn assign(&mut self, args: &[Value], cases: &[(&str, Value)]) {
        for (name, result) in cases {
            self.check(name, args, result.clone(), Some(result.clone()));
        }
    }

    fn scalar_cases(&mut self) {
        self.pure(&[Bool(true)], &[("Not_PreBool", Bool(false))]);
        self.pure(&[Bool(false), Bool(true)], &[
            ("AndAnd_BoolBool", Bool(false)), ("OrOr_BoolBool", Bool(true)), ("XorXor_BoolBool", Bool(true)),
            ("EqualEqual_BoolBool", Bool(false)), ("NotEqual_BoolBool", Bool(true)),
        ]);
        self.pure(&[Int(7)], &[("Subtract_PreInt", Int(-7)), ("Complement_PreInt", Int(-8))]);
        self.pure(&[Int(7), Int(2)], &[
            ("Add_IntInt", Int(9)), ("Subtract_IntInt", Int(5)), ("Multiply_IntInt", Int(14)), ("Divide_IntInt", Int(3)),
            ("And_IntInt", Int(2)), ("Or_IntInt", Int(7)), ("Xor_IntInt", Int(5)),
            ("EqualEqual_IntInt", Bool(false)), ("NotEqual_IntInt", Bool(true)),
            ("Less_IntInt", Bool(false)), ("Greater_IntInt", Bool(true)),
        ]);
        self.pure(&[Int(2), Int(2)], &[("LessEqual_IntInt", Bool(true)), ("GreaterEqual_IntInt", Bool(true))]);
        self.pure(&[Int(-8), Int(33)], &[
            ("LessLess_IntInt", Int(-16)), ("GreaterGreater_IntInt", Int(-4)), ("GreaterGreaterGreater_IntInt", Int(2147483644)),
        ]);
        self.pure(&[Int(2), Int(65535)], &[("ClockwiseFrom_IntInt", Bool(true))]);
        self.pure(&[Float(3.5)], &[("Subtract_PreFloat", Float(-3.5))]);
        self.pure(&[Float(3.5), Float(2.0)], &[
            ("Add_FloatFloat", Float(5.5)), ("Subtract_FloatFloat", Float(1.5)), ("Multiply_FloatFloat", Float(7.0)),
            ("Divide_FloatFloat", Float(1.75)), ("Percent_FloatFloat", Float(1.5)), ("MultiplyMultiply_FloatFloat", Float(12.25)),
            ("EqualEqual_FloatFloat", Bool(false)), ("NotEqual_FloatFloat", Bool(true)),
            ("Less_FloatFloat", Bool(false)), ("Greater_FloatFloat", Bool(true)),
        ]);
        self.pure(&[Float(2.0), Float(2.0)], &[("LessEqual_FloatFloat", Bool(true)), ("GreaterEqual_FloatFloat", Bool(true))]);
        // The nearest f32 to 0.0001 lies just inside the retail double-precision threshold.
        self.pure(&[Float(0.0), Float(1e-4)], &[("ComplementEqual_FloatFloat", Bool(true))]);
    }

    fn assignment_cases(&mut self) {
        self.assign(&[Byte(250), Byte(10)], &[
            ("AddEqual_ByteByte", Byte(4)), ("SubtractEqual_ByteByte", Byte(240)),
            ("MultiplyEqual_ByteByte", Byte(196)), ("DivideEqual_ByteByte", Byte(25)),
        ]);
        self.assign(&[Int(7), Int(2)], &[("AddEqual_IntInt", Int(9)), ("SubtractEqual_IntInt", Int(5))]);
        self.assign(&[Int(-7), Float(1.5)], &[("MultiplyEqual_IntFloat", Int(-10)), ("DivideEqual_IntFloat", Int(-4))]);
        self.assign(&[Float(7.0), Float(2.0)], &[
            ("AddEqual_FloatFloat", Float(9.0)), ("SubtractEqual_FloatFloat", Float(5.0)),
            ("MultiplyEqual_FloatFloat", Float(14.0)), ("DivideEqual_FloatFloat", Float(3.5)),
        ]);
        for (prefix, postfix, old, new) in [
            ("AddAdd_PreByte", "AddAdd_Byte", Byte(255), Byte(0)),
            ("SubtractSubtract_PreByte", "SubtractSubtract_Byte", Byte(0), Byte(255)),
            ("AddAdd_PreInt", "AddAdd_Int", Int(i32::MAX), Int(i32::MIN)),
            ("SubtractSubtract_PreInt", "SubtractSubtract_Int", Int(i32::MIN), Int(i32::MAX)),
        ] {
            self.check(prefix, std::slice::from_ref(&old), new.clone(), Some(new.clone()));
            self.check(postfix, std::slice::from_ref(&old), old.clone(), Some(new));
        }
    }

    fn spatial_cases(&mut self) {
        let vectors = [vector(2.0, 4.0, 6.0), vector(3.0, 1.0, 2.0)];
        self.pure(&vectors[..1], &[("Subtract_PreVector", vector(-2.0, -4.0, -6.0))]);
        self.pure(&vectors, &[
            ("Add_VectorVector", vector(5.0, 5.0, 8.0)), ("Subtract_VectorVector", vector(-1.0, 3.0, 4.0)),
            ("Multiply_VectorVector", vector(6.0, 4.0, 12.0)), ("Cross_VectorVector", vector(2.0, 14.0, -10.0)),
            ("Dot_VectorVector", Float(22.0)), ("EqualEqual_VectorVector", Bool(false)), ("NotEqual_VectorVector", Bool(true)),
        ]);
        self.assign(&vectors, &[
            ("AddEqual_VectorVector", vector(5.0, 5.0, 8.0)), ("SubtractEqual_VectorVector", vector(-1.0, 3.0, 4.0)),
            ("MultiplyEqual_VectorVector", vector(6.0, 4.0, 12.0)),
        ]);
        let scale = [vector(2.0, 4.0, 6.0), Float(2.0)];
        self.pure(&scale, &[("Multiply_VectorFloat", vector(4.0, 8.0, 12.0)), ("Divide_VectorFloat", vector(1.0, 2.0, 3.0))]);
        self.assign(&scale, &[("MultiplyEqual_VectorFloat", vector(4.0, 8.0, 12.0)), ("DivideEqual_VectorFloat", vector(1.0, 2.0, 3.0))]);
        self.pure(&[Float(2.0), vector(2.0, 4.0, 6.0)], &[("Multiply_FloatVector", vector(4.0, 8.0, 12.0))]);
        self.pure(&[vector(1.0, 2.0, 3.0), rot(0, 16384, 0)], &[
            ("GreaterGreater_VectorRotator", vector(-2.0, 1.0, 3.0)), ("LessLess_VectorRotator", vector(2.0, -1.0, 3.0)),
        ]);
        let rotations = [rot(-2, 4, 6), rot(1, 2, 3)];
        self.pure(&rotations, &[("Add_RotatorRotator", rot(-1, 6, 9)), ("Subtract_RotatorRotator", rot(-3, 2, 3))]);
        self.assign(&rotations, &[("AddEqual_RotatorRotator", rot(-1, 6, 9)), ("SubtractEqual_RotatorRotator", rot(-3, 2, 3))]);
        self.pure(&[rot(0, 65536, 0), rot(0, 0, 0)], &[("EqualEqual_RotatorRotator", Bool(false)), ("NotEqual_RotatorRotator", Bool(true))]);
        let scale = [rot(-3, 4, 6), Float(2.0)];
        self.pure(&scale, &[("Multiply_RotatorFloat", rot(-6, 8, 12)), ("Divide_RotatorFloat", rot(-1, 2, 3))]);
        self.assign(&scale, &[("MultiplyEqual_RotatorFloat", rot(-6, 8, 12)), ("DivideEqual_RotatorFloat", rot(-1, 2, 3))]);
        self.pure(&[Float(2.0), rot(-3, 4, 6)], &[("Multiply_FloatRotator", rot(-6, 8, 12))]);
    }

    fn other_cases(&mut self) {
        let object = self.vm.stub("Fixture.Asset", "Texture");
        self.pure(&[Object(Some(object)), Object(None)], &[("EqualEqual_ObjectObject", Bool(false)), ("NotEqual_ObjectObject", Bool(true))]);
        let names = [Name(self.vm.intern("TestName")), Name(self.vm.intern("testname"))];
        self.pure(&names, &[("EqualEqual_NameName", Bool(true)), ("NotEqual_NameName", Bool(false))]);
        self.pure(&[text("A"), text("a")], &[
            ("At_StrStr", text("A a")), ("Concat_StrStr", text("Aa")), ("ComplementEqual_StrStr", Bool(true)),
            ("EqualEqual_StrStr", Bool(false)), ("NotEqual_StrStr", Bool(true)), ("Less_StrStr", Bool(true)), ("Greater_StrStr", Bool(false)),
        ]);
        self.pure(&[text("a"), text("a")], &[("LessEqual_StrStr", Bool(true)), ("GreaterEqual_StrStr", Bool(true))]);
        let color = |b, g, r, a| Value::Struct(vec![Byte(b), Byte(g), Byte(r), Byte(a)]);
        let a = color(200, 1, 8, 127);
        self.pure(&[a.clone(), color(70, 2, 3, 40)], &[
            ("Add_ColorColor", color(14, 3, 11, 127)), ("Subtract_ColorColor", color(130, 255, 5, 127)),
        ]);
        self.pure(&[a.clone(), Float(1.5)], &[("Multiply_ColorFloat", color(44, 1, 12, 127))]);
        self.pure(&[Float(-1.0), a], &[("Multiply_FloatColor", color(56, 255, 248, 127))]);
    }
}

#[test]
fn every_declared_operator_has_a_result_and_argument_check() {
    use p2_script::flags::{FUNC_OPERATOR, FUNC_PRE_OPERATOR};
    let mut cases = Operators {
        vm: Vm::new(Arc::new(Loader::new(&std::env::temp_dir(), &[]).unwrap())),
        pending: crate::native::FUNCTIONS.iter().filter(|row| row.flags & (FUNC_OPERATOR | FUNC_PRE_OPERATOR) != 0)
            .map(|row| (row.name, row.params)).collect(),
    };
    cases.scalar_cases();
    cases.assignment_cases();
    cases.spatial_cases();
    cases.other_cases();
    assert!(cases.pending.is_empty(), "untested operators: {:?}", cases.pending);
}

#[test]
fn zero_divisors_have_type_specific_results_and_writeback() {
    let mut vm = Vm::new(Arc::new(Loader::new(&std::env::temp_dir(), &[]).unwrap()));
    for (name, left, zero, result, after) in [
        ("DivideEqual_ByteByte", Byte(42), Byte(0), Byte(0), Byte(42)),
        ("DivideEqual_IntFloat", Int(-42), Float(0.0), Int(0), Int(0)),
        ("DivideEqual_FloatFloat", Float(42.0), Float(-0.0), Float(0.0), Float(0.0)),
        ("Divide_FloatFloat", Float(42.0), Float(0.0), Float(0.0), Float(42.0)),
        ("Divide_IntInt", Int(42), Int(0), Int(0), Int(42)),
    ] {
        let mut args = [left, zero];
        assert_eq!(vm.call_native(name, None, &mut args).unwrap(), Some(result), "{name}");
        assert_eq!(args[0], after, "{name}");
    }
}

#[test]
fn vector_shifts_and_forward_cast_share_the_four_unit_table_step() {
    let mut vm = Vm::new(Arc::new(Loader::new(&std::env::temp_dir(), &[]).unwrap()));
    let x = vector(1.0, 0.0, 0.0);
    for yaw in [3, 4] {
        let forward = cast(&vm, PrimCast::of(0x39), rot(0, yaw, 0)).unwrap();
        assert_eq!(forward == x, yaw == 3);
        for name in ["GreaterGreater_VectorRotator", "LessLess_VectorRotator"] {
            let mut args = [x.clone(), rot(0, yaw, 0)];
            let result = vm.call_native(name, None, &mut args).unwrap().unwrap();
            assert_eq!(result == x, yaw == 3, "{name}");
            if name == "GreaterGreater_VectorRotator" {
                assert_eq!(result, forward);
            }
        }
    }
}

#[test]
fn indexed_bytecode_preserves_out_arguments_and_extended_operator_indices() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    let count = package.property(class, "Count", PropertyType::Byte, 0);
    let divide = package.native_function(class, "DivideEqual_ByteByte", 134);
    package.property(divide, "A", PropertyType::Byte, CPF_PARM | CPF_OUT_PARM);
    package.property(divide, "B", PropertyType::Byte, CPF_PARM);
    for (name, divisor) in [("Zero", 0), ("Half", 2)] {
        let function = package.function(class, name, 0);
        package.script(function, Script::new().token(Token::Return).byte(134).token(Token::InstanceVariable).object(count)
            .token(Token::ByteConst).byte(divisor).token(Token::EndFunctionParms));
    }
    let rotation = package.struct_type("Rotator");
    for axis in ["Pitch", "Yaw", "Roll"] {
        package.int_property(rotation, axis, 0);
    }
    let add = package.native_function(class, "Add_RotatorRotator", 316);
    for arg in ["A", "B"] {
        package.property(add, arg, PropertyType::Struct(rotation), CPF_PARM);
    }
    let sum = package.function(class, "Sum", 0);
    package.script(sum, Script::new().token(Token::Return).byte(0x61).byte(0x3c)
        .token(Token::RotationConst).int(1).int(65535).int(-2)
        .token(Token::RotationConst).int(-3).int(1).int(4).token(Token::EndFunctionParms));
    let (mut vm, class, object) = fixture(package, "indexed-operators");
    for mode in [crate::FunctionProfiling::Off, crate::FunctionProfiling::On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(object, "Count", Byte(42)));
        for (name, result, after) in [("Zero", Byte(0), 42), ("Half", Byte(21), 21), ("Sum", rot(-2, 65536, 2), 21)] {
            let function = vm.find_function(class, name).unwrap().unwrap();
            assert_eq!(vm.call(&function, Some(object), class, []).unwrap(), Some(result), "{name}");
            assert_eq!(vm.store.get(object, "Count"), Some(Byte(after)), "{name}");
        }
    }
}

#[test]
fn overriding_a_function_does_not_inherit_renamed_parameters_or_parent_locals() {
    let mut package = PackageBuilder::new("Fixture");
    let parent = package.class("Base", None);
    package.int_property(parent, "Inherited", 0);
    let base = package.function(parent, "Choose", 0);
    package.int_property(base, "OldName", CPF_PARM);
    package.int_property(base, "ReturnValue", CPF_PARM | CPF_RETURN_PARM);
    package.int_property(base, "PrivateLocal", 0);
    let child = package.class("Derived", Some(parent));
    let derived = package.override_function(child, "Choose", 0, base);
    let input = package.int_property(derived, "NewName", CPF_PARM);
    package.int_property(derived, "ReturnValue", CPF_PARM | CPF_RETURN_PARM);
    package.script(derived, Script::new().token(Token::Return).token(Token::LocalVariable).object(input));
    let dir = package.write_to_temp("override-frame").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Derived").unwrap();
    let object = vm.new_object(class, None);
    assert!(vm.store.set(object, "Inherited", Int(1)));
    let function = vm.find_function(class, "Choose").unwrap().unwrap();
    assert_eq!(function.layout.super_field, base);
    assert_eq!(function.params.len(), 1);
    assert_eq!(function.layout.properties.len(), 2);
    assert_eq!(vm.call(&function, Some(object), class, [Int(7)]).unwrap(), Some(Int(7)));
}

#[test]
fn typeless_zero_equals_any_zero() {
    let zero = Int(0);
    assert!(same_value(&zero, &Name(NameId::NONE)));
    assert!(same_value(&Value::Struct(vec![Float(0.0), Object(None)]), &zero));
    assert!(!same_value(&zero, &Float(1.0)));
    assert!(case_matches(&zero, &Name(NameId::NONE)));
}

#[test]
fn prim_casts_follow_the_cast_names() {
    for kind in 0..=u8::MAX {
        let cast = PrimCast::of(kind);
        let Some(name) = p2_script::cast_name(kind) else {
            assert!(matches!(cast, PrimCast::Unknown(unknown) if unknown == kind), "{kind:#x}");
            continue;
        };
        let to = match cast {
            PrimCast::ToInt => "Int",
            PrimCast::ToByte => "Byte",
            PrimCast::ToFloat => "Float",
            PrimCast::ToBool | PrimCast::RotatorToBool => "Bool",
            PrimCast::ToStr | PrimCast::ToStrOr(_) | PrimCast::VectorToStr => "String",
            PrimCast::RotatorToVector | PrimCast::StringToVector => "Vector",
            PrimCast::VectorToRotator | PrimCast::StringToRotator => "Rotator",
            PrimCast::Unknown(_) => "",
        };
        assert_eq!(name.split_once("To").map(|(_, to)| to), Some(to), "{name}");
        assert_eq!(matches!(cast, PrimCast::VectorToStr), name == "VectorToString", "{name}");
        assert_eq!(matches!(cast, PrimCast::RotatorToVector), name == "RotatorToVector", "{name}");
        assert_eq!(matches!(cast, PrimCast::VectorToRotator), name == "VectorToRotator", "{name}");
    }
}

#[test]
fn call_site_keys_tell_classes_and_states_apart() {
    let (pawn, head) = (ClassId(7), ClassId(8));
    let keys = [site_key(pawn, 0), site_key(pawn, 1), site_key(head, 0), site_key(head, 1)];
    for (n, key) in keys.iter().enumerate() {
        let key = key.unwrap();
        assert_eq!(key & SITE_FUNCTION_MASK, 0);
        assert_ne!(key | (SITE_FUNCTION_MASK - 1), UNLINKED);
        assert!(keys[n + 1..].iter().all(|other| other.unwrap() != key));
    }
    assert_eq!(site_key(ClassId(u32::MAX), 0), None);
    assert_eq!(site_key(pawn, u32::MAX), None);
}

#[test]
fn cast_link_holds_its_class_only() {
    let (pawn, head) = (ClassId(7), ClassId(8));
    for keeps in [false, true] {
        let value = cast_link(pawn, keeps);
        assert_ne!(value, UNLINKED);
        assert_eq!(cast_of_link(value, pawn), Some(keeps));
        assert_eq!(cast_of_link(value, head), None);
    }
    assert_eq!(cast_of_link(UNLINKED, ClassId(u32::MAX)), None);
}

#[test]
fn member_link_holds_its_class_only() {
    let (pawn, head) = (ClassId(7), ClassId(8));
    let value = member_link(pawn, Some(42));
    assert_ne!(value, UNLINKED);
    assert_eq!(member_of_link(value, pawn), Some(Some(42)));
    assert_eq!(member_of_link(value, head), None);
    assert_eq!(member_of_link(member_link(head, None), head), Some(None));
    assert_eq!(member_of_link(member_link(head, Some(0)), head), Some(Some(0)));
}
