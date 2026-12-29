use super::*;

fn operate(native: Native, args: &mut [Value]) -> Option<Value> {
    dispatch(native, args, |_| true)
}

#[test]
fn extra_string_assignments_return_and_write_the_combined_text() {
    for (native, expected) in [(Native::ConcatEqual_StrStr, "ab"), (Native::AtEqual_StrStr, "a b")] {
        let mut args = [Value::Str("a".into()), Value::Str("b".into())];
        let result = Value::Str(expected.into());
        assert_eq!(operate(native, &mut args), Some(result.clone()));
        assert_eq!(args, [result, Value::Str("b".into())]);
    }
}

#[test]
fn assignment_and_increment_write_their_first_argument() {
    let mut args = [Value::Int(5), Value::Int(3)];
    assert_eq!(operate(Native::AddEqual_IntInt, &mut args), Some(Value::Int(8)));
    assert_eq!(args[0], Value::Int(8));
    let mut args = [Value::Byte(255)];
    assert_eq!(operate(Native::AddAdd_Byte, &mut args), Some(Value::Byte(255)));
    assert_eq!(args[0], Value::Byte(0));
}

#[test]
fn vector_operators() {
    let mut args = [Value::Vector(Vector::new(3.0, 4.0, 0.0)), Value::Float(2.0)];
    assert_eq!(operate(Native::VSize, &mut args), Some(Value::Float(5.0)));
    assert_eq!(operate(Native::Multiply_VectorFloat, &mut args), Some(Value::Vector(Vector::new(6.0, 8.0, 0.0))));
}

#[test]
fn text_slices_match_char_by_char() {
    let text = |value: Option<Value>| match value {
        Some(Value::Str(text)) => text,
        other => panic!("{other:?}"),
    };
    for source in ["", "MW__001__FatMale", "ÄbçДé", "a"] {
        for start in [-2, 0, 1, 2, 4, 5, 40] {
            let retail_mid = |count: i32| {
                let len = source.chars().count() as u32;
                let (from, end) = ((start as u32).min(len), (start as u32).wrapping_add(count as u32));
                let to = if end < from { from } else { end.min(len) };
                source.chars().skip(from as usize).take((to - from) as usize).collect::<String>()
            };
            for count in [-1, 0, 1, 2, 3, 100] {
                let expected = retail_mid(count);
                let mut args = [Value::Str(source.into()), Value::Int(start), Value::Int(count)];
                assert_eq!(text(operate(Native::Mid, &mut args)), expected.into(), "Mid({source:?}, {start}, {count})");
            }
            let mut args = [Value::Str(source.into()), Value::Int(start)];
            assert_eq!(text(operate(Native::Mid, &mut args)), retail_mid(65535).into());
            let left: String = source.chars().take(start.max(0) as usize).collect();
            assert_eq!(text(operate(Native::Left, &mut args)), left.into(), "Left({source:?}, {start})");
            let skip = source.chars().count().saturating_sub(start.max(0) as usize);
            let right: String = source.chars().skip(skip).collect();
            assert_eq!(text(operate(Native::Right, &mut args)), right.into(), "Right({source:?}, {start})");
        }
    }
    let mut args = [Value::Str("Fat".into()), Value::Str("Male".into())];
    assert_eq!(text(operate(Native::At_StrStr, &mut args)), "Fat Male".into());
    assert_eq!(text(operate(Native::Concat_StrStr, &mut args)), "FatMale".into());
    let mut args = [Value::Str("fAT".into()), Value::Str("Fat".into())];
    assert_eq!(operate(Native::ComplementEqual_StrStr, &mut args), Some(Value::Bool(true)));
    assert_eq!(operate(Native::SplitString, &mut args), None);
}

#[test]
fn text_natives_read_up_to_a_nul_alike_for_ascii_and_wider_text() {
    for first in ["a", "Ä"] {
        let source = Value::Str(format!("{first}b\0cd").into());
        let call = |native: Native, rest: &[Value]| operate(native, &mut [[source.clone()].as_slice(), rest].concat());
        let string = |text: &str| Some(Value::Str(text.into()));
        assert_eq!(call(Native::Mid, &[Value::Int(1), Value::Int(4)]), string("b\0\0\0"));
        assert_eq!(call(Native::Left, &[Value::Int(4)]), string(&format!("{first}b\0\0")));
        assert_eq!(call(Native::Right, &[Value::Int(4)]), string("b"));
        assert_eq!(call(Native::InStr, &[Value::Str("c".into())]), Some(Value::Int(-1)));
        assert_eq!(call(Native::InStr, &[Value::Str("b".into())]), Some(Value::Int(1)));
        assert_eq!(call(Native::Len, &[]), Some(Value::Int(5)));
        assert_eq!(call(Native::Caps, &[]), string(&format!("{}B", first.to_uppercase())));
    }
}

#[test]
fn unordered_floats_fail_ordered_comparisons_and_vector_equality() {
    use Value::{Bool, Float, Vector as Vec3};
    for native in [
        Native::Less_FloatFloat, Native::Greater_FloatFloat, Native::LessEqual_FloatFloat,
        Native::GreaterEqual_FloatFloat, Native::EqualEqual_FloatFloat, Native::NotEqual_FloatFloat,
    ] {
        for args in [[f32::NAN, 1.0], [1.0, f32::NAN]] {
            assert_eq!(operate(native, &mut args.map(Float)), Some(Bool(native == Native::NotEqual_FloatFloat)));
        }
    }
    for (a, b, same) in [(0.0, -0.0, true), (f32::NAN, f32::NAN, false)] {
        let mut args = [a, b].map(|z| Vec3(Vector::new(1.0, -2.0, z)));
        assert_eq!(operate(Native::EqualEqual_VectorVector, &mut args), Some(Bool(same)));
        assert_eq!(operate(Native::NotEqual_VectorVector, &mut args), Some(Bool(!same)));
    }
}

#[test]
fn mirror_normalizes_the_plane_and_ignores_tiny_normals() {
    let input = Vector::new(3.0, -4.0, 2.0);
    for (x, expected) in [(2.0, -3.0), (-1.0, -3.0), (0.0, 3.0), (0.00005, 3.0)] {
        let mut args = [Value::Vector(input), Value::Vector(Vector::new(x, 0.0, 0.0))];
        assert_eq!(operate(Native::MirrorVectorByNormal, &mut args), Some(Value::Vector(Vector::new(expected, -4.0, 2.0))));
    }
}

#[test]
fn orthogonal_rotation_truncates_double_angles_and_steps_the_roll_reference() {
    let rotation = |x, y, z| operate(Native::OrthoRotation, &mut [x, y, z].map(Value::Vector));
    let forward = Vector::new(1.0, 0.0003, 0.0);
    let right = Vector::new(0.0, 1.0, 0.0);
    assert_eq!(rotation(forward, right, Vector::new(1.0, 0.0, 1.0)), Some(Value::Rotator(Rotator::new(0, 3, 0))));
    let x = Vector::new(1e-8, 1.0, 0.0);
    let y = Vector::new(-1.0, 1e-8, 0.0);
    assert_eq!(rotation(x, y, Vector::new(0.0, 0.0, 1.0)), Some(Value::Rotator(Rotator::new(0, 16383, 0))));
}

#[test]
fn rotators_wrap_before_and_after_scaling() {
    use Value::{Float, Rotator as Rot};
    let a = Rotator::new(i32::MAX, i32::MIN, 65535);
    let b = Rotator::new(i32::MIN + 2, i32::MAX - 2, 0);
    let expected = Rotator::new(i32::MIN, i32::MAX, 32768);
    assert_eq!(operate(Native::RLerp, &mut [Rot(a), Rot(b), Float(0.5)]), Some(Rot(expected)));
    let delta = Rotator::new(3, -3, -65535);
    assert_eq!(operate(Native::Subtract_RotatorRotator, &mut [Rot(b), Rot(a)]), Some(Rot(delta)));
    assert_eq!(operate(Native::Add_RotatorRotator, &mut [Rot(a), Rot(delta)]), Some(Rot(b)));
}

#[test]
fn invalid_scaled_integers_use_the_same_result_in_return_values_and_out_parameters() {
    use Value::{Float, Int, Rotator as Rot};
    let r = Rot(Rotator::new(1 << 30, -3, 1));
    let scaled = Rot(Rotator::new(i32::MIN, -6, 2));
    assert_eq!(operate(Native::Multiply_RotatorFloat, &mut [r.clone(), Float(2.0)]), Some(scaled.clone()));
    assert_eq!(operate(Native::Multiply_FloatRotator, &mut [Float(2.0), r.clone()]), Some(scaled.clone()));
    for (native, left, right, expected) in [
        (Native::MultiplyEqual_IntFloat, Int(1 << 30), 2.0, Int(i32::MIN)),
        (Native::DivideEqual_IntFloat, Int(1), f32::NAN, Int(i32::MIN)),
        (Native::MultiplyEqual_RotatorFloat, r.clone(), 2.0, scaled.clone()),
        (Native::DivideEqual_RotatorFloat, r, 0.5, scaled),
    ] {
        let mut args = [left, Float(right)];
        assert_eq!(operate(native, &mut args), Some(expected.clone()));
        assert_eq!(args[0], expected);
    }
}

#[test]
fn axes_use_the_sine_table_and_invert_is_the_true_inverse() {
    let axes = |native: Native, rotation: Rotator| {
        let mut args = [Value::Rotator(rotation), Value::Int(0), Value::Int(0), Value::Int(0)];
        assert_eq!(operate(native, &mut args), Some(Value::Int(0)));
        [1, 2, 3].map(|i| vec3(args.get(i)))
    };
    let near = |a: Vector, b: Vector| (a - b).size() < 4e-4;
    assert_eq!(axes(Native::GetAxes, Rotator::new(0, 3, 0))[0], Vector::new(1.0, 0.0, 0.0));
    for rotation in [Rotator::new(4000, -9000, 2000), Rotator::new(-12000, 30000, -15000), Rotator::new(8192, 16384, 32000)] {
        let (got, unaxes) = (axes(Native::GetAxes, rotation), axes(Native::GetUnAxes, rotation));
        assert!((0..3).all(|k| near(got[k], rotation.axes()[k])), "{rotation:?}");
        assert!((0..3).all(|k| near(unaxes[k], transpose(got)[k])), "{rotation:?}");
    }
    let mut args = [Vector::new(1.0, 1.0, 0.0), Vector::new(0.0, 4.0, 0.0), Vector::new(0.0, 0.0, 1.0)].map(Value::Vector);
    assert_eq!(operate(Native::Invert, &mut args), Some(Value::Int(0)));
    assert_eq!(args, [Vector::new(1.0, -0.25, 0.0), Vector::new(0.0, 0.25, 0.0), Vector::new(0.0, 0.0, 1.0)].map(Value::Vector));
    let mut args = [Vector::ZERO; 3].map(Value::Vector);
    operate(Native::Invert, &mut args);
    assert_eq!(args, [Vector::ZERO; 3].map(Value::Vector));
}

#[test]
fn other_natives_are_not_operators() {
    assert_eq!(operate(Native::Spawn, &mut []), None);
    assert_eq!(operate(Native::GetAxes, &mut [Value::Int(0)]), None);
}
