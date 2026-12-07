use p2_math::{Rotator, Vector};
use crate::interp::{float, int};
use crate::native_id::Native;
use crate::natives::{bool_arg, float_arg, int_arg, name_arg, object_arg, orthogonal_rotation, rot3, vec3};
use crate::Value;

pub(crate) fn operate(native: Native, args: &mut [Value]) -> Option<Value> {
    scalar_operator(native, args)
        .or_else(|| spatial(native, args))
        .or_else(|| assignment(native, args))
        .or_else(|| increment(native, args))
        .or_else(|| vector_out(native, args))
        .or_else(|| crate::natives::pure_text(native, args))
}

fn scalar_operator(native: Native, args: &[Value]) -> Option<Value> {
    let v = |n: usize| vec3(args.get(n));
    let color = |n: usize| match args.get(n) {
        Some(Value::Struct(members)) => [0, 1, 2, 3].map(|i| members.get(i).map_or(0, int) as u8),
        _ => [0; 4],
    };
    let colour = |bytes: [u8; 4]| Value::Struct(bytes.map(Value::Byte).to_vec());
    Some(match native {
        Native::Not_PreBool => Value::Bool(!bool_arg(args, 0)),
        Native::EqualEqual_BoolBool => Value::Bool(bool_arg(args, 0) == bool_arg(args, 1)),
        Native::NotEqual_BoolBool | Native::XorXor_BoolBool => Value::Bool(bool_arg(args, 0) != bool_arg(args, 1)),
        Native::AndAnd_BoolBool => Value::Bool(bool_arg(args, 0) && bool_arg(args, 1)),
        Native::OrOr_BoolBool => Value::Bool(bool_arg(args, 0) || bool_arg(args, 1)),
        Native::Subtract_PreInt => Value::Int(int_arg(args, 0).wrapping_neg()),
        Native::Complement_PreInt => Value::Int(!int_arg(args, 0)),
        Native::Add_IntInt => Value::Int(int_arg(args, 0).wrapping_add(int_arg(args, 1))),
        Native::Subtract_IntInt => Value::Int(int_arg(args, 0).wrapping_sub(int_arg(args, 1))),
        Native::Multiply_IntInt => Value::Int(int_arg(args, 0).wrapping_mul(int_arg(args, 1))),
        Native::Divide_IntInt => Value::Int(if int_arg(args, 1) == 0 { 0 } else { int_arg(args, 0).wrapping_div(int_arg(args, 1)) }),
        Native::LessLess_IntInt => Value::Int(int_arg(args, 0).wrapping_shl(int_arg(args, 1) as u32)),
        Native::GreaterGreater_IntInt => Value::Int(int_arg(args, 0).wrapping_shr(int_arg(args, 1) as u32)),
        Native::GreaterGreaterGreater_IntInt => Value::Int((int_arg(args, 0) as u32).wrapping_shr(int_arg(args, 1) as u32) as i32),
        Native::And_IntInt => Value::Int(int_arg(args, 0) & int_arg(args, 1)),
        Native::Or_IntInt => Value::Int(int_arg(args, 0) | int_arg(args, 1)),
        Native::Xor_IntInt => Value::Int(int_arg(args, 0) ^ int_arg(args, 1)),
        Native::Less_IntInt => Value::Bool(int_arg(args, 0) < int_arg(args, 1)),
        Native::Greater_IntInt => Value::Bool(int_arg(args, 0) > int_arg(args, 1)),
        Native::LessEqual_IntInt => Value::Bool(int_arg(args, 0) <= int_arg(args, 1)),
        Native::GreaterEqual_IntInt => Value::Bool(int_arg(args, 0) >= int_arg(args, 1)),
        Native::EqualEqual_IntInt => Value::Bool(int_arg(args, 0) == int_arg(args, 1)),
        Native::NotEqual_IntInt => Value::Bool(int_arg(args, 0) != int_arg(args, 1)),
        Native::Min => Value::Int(int_arg(args, 0).min(int_arg(args, 1))),
        Native::Max => Value::Int(int_arg(args, 0).max(int_arg(args, 1))),
        Native::Clamp => Value::Int(int_arg(args, 0).max(int_arg(args, 1)).min(int_arg(args, 2))),
        Native::ClockwiseFrom_IntInt => {
            let (a, b) = (int_arg(args, 0) & 0xffff, int_arg(args, 1) & 0xffff);
            Value::Bool(if (a - b).abs() > 32768 { a < b } else { a > b })
        }
        Native::Subtract_PreFloat => Value::Float(-float_arg(args, 0)),
        Native::Add_FloatFloat => Value::Float(float_arg(args, 0) + float_arg(args, 1)),
        Native::Subtract_FloatFloat => Value::Float(float_arg(args, 0) - float_arg(args, 1)),
        Native::Multiply_FloatFloat => Value::Float(float_arg(args, 0) * float_arg(args, 1)),
        Native::Divide_FloatFloat => Value::Float(if float_arg(args, 1) == 0.0 { 0.0 } else { float_arg(args, 0) / float_arg(args, 1) }),
        Native::Percent_FloatFloat => Value::Float(float_arg(args, 0) % float_arg(args, 1)),
        Native::MultiplyMultiply_FloatFloat => Value::Float(float_arg(args, 0).powf(float_arg(args, 1))),
        Native::Less_FloatFloat => Value::Bool(float_arg(args, 0) < float_arg(args, 1)),
        Native::Greater_FloatFloat => Value::Bool(float_arg(args, 0) > float_arg(args, 1)),
        Native::LessEqual_FloatFloat => Value::Bool(float_arg(args, 0) <= float_arg(args, 1)),
        Native::GreaterEqual_FloatFloat => Value::Bool(float_arg(args, 0) >= float_arg(args, 1)),
        Native::EqualEqual_FloatFloat => Value::Bool(float_arg(args, 0) == float_arg(args, 1)),
        Native::NotEqual_FloatFloat => Value::Bool(float_arg(args, 0) != float_arg(args, 1)),
        Native::ComplementEqual_FloatFloat => Value::Bool((float_arg(args, 0) - float_arg(args, 1)).abs() < 1e-4),
        Native::Abs => Value::Float(float_arg(args, 0).abs()),
        Native::Sqrt => Value::Float(float_arg(args, 0).sqrt()),
        Native::Square => Value::Float(float_arg(args, 0) * float_arg(args, 0)),
        Native::Sin => Value::Float(float_arg(args, 0).sin()),
        Native::Cos => Value::Float(float_arg(args, 0).cos()),
        Native::Tan => Value::Float(float_arg(args, 0).tan()),
        Native::Atan => Value::Float(float_arg(args, 0).atan()),
        Native::Asin => Value::Float(float_arg(args, 0).asin()),
        Native::Acos => Value::Float(float_arg(args, 0).acos()),
        Native::Atan2 => Value::Float(float_arg(args, 0).atan2(float_arg(args, 1))),
        Native::Exp => Value::Float(float_arg(args, 0).exp()),
        Native::Loge => Value::Float(float_arg(args, 0).ln()),
        Native::Log10 => Value::Float(float_arg(args, 0).log10()),
        Native::Ceil => Value::Float(float_arg(args, 0).ceil()),
        Native::FMin => Value::Float(float_arg(args, 0).min(float_arg(args, 1))),
        Native::FMax => Value::Float(float_arg(args, 0).max(float_arg(args, 1))),
        Native::FClamp => Value::Float(float_arg(args, 0).max(float_arg(args, 1)).min(float_arg(args, 2))),
        Native::Lerp => Value::Float(float_arg(args, 1) + (float_arg(args, 2) - float_arg(args, 1)) * float_arg(args, 0)),
        Native::Smerp => {
            let alpha = float_arg(args, 0);
            Value::Float(float_arg(args, 1) + (3.0 * alpha * alpha - 2.0 * alpha * alpha * alpha) * (float_arg(args, 2) - float_arg(args, 1)))
        }
        Native::FloatSpringInterp => Value::Float(spring(float_arg(args, 0), float_arg(args, 1), float_arg(args, 2), float_arg(args, 3))),
        Native::VectorSpringInterp => {
            let (dest, current) = (v(0), v(1));
            Value::Vector([0, 1, 2].map(|i| spring(dest[i], current[i], float_arg(args, 2), float_arg(args, 3))).into())
        }
        Native::EqualEqual_ObjectObject => Value::Bool(object_arg(args, 0) == object_arg(args, 1)),
        Native::NotEqual_ObjectObject => Value::Bool(object_arg(args, 0) != object_arg(args, 1)),
        Native::EqualEqual_NameName => Value::Bool(name_arg(args, 0) == name_arg(args, 1)),
        Native::NotEqual_NameName => Value::Bool(name_arg(args, 0) != name_arg(args, 1)),
        Native::Subtract_ColorColor => {
            let (a, c) = (color(0), color(1));
            colour([0, 1, 2, 3].map(|k| a[k].wrapping_sub(c[k])))
        }
        Native::Add_ColorColor => {
            let (a, c) = (color(0), color(1));
            colour([0, 1, 2, 3].map(|k| a[k].wrapping_add(c[k])))
        }
        Native::Multiply_FloatColor => {
            let scale = float_arg(args, 0);
            colour(color(1).map(|c| (f32::from(c) * scale) as u8))
        }
        Native::Multiply_ColorFloat => {
            let scale = float_arg(args, 1);
            colour(color(0).map(|c| (f32::from(c) * scale) as u8))
        }
        _ => return None,
    })
}

fn spatial(native: Native, args: &[Value]) -> Option<Value> {
    let v = |n: usize| vec3(args.get(n));
    let r = |n: usize| rot3(args.get(n));
    Some(match native {
        Native::Subtract_PreVector => Value::Vector(-v(0)),
        Native::Add_VectorVector => Value::Vector(v(0) + v(1)),
        Native::Subtract_VectorVector => Value::Vector(v(0) - v(1)),
        Native::Multiply_VectorVector => Value::Vector(v(0) * v(1)),
        Native::Multiply_VectorFloat => Value::Vector(v(0) * float_arg(args, 1)),
        Native::Multiply_FloatVector => Value::Vector(v(1) * float_arg(args, 0)),
        Native::Divide_VectorFloat => Value::Vector(reciprocal(float_arg(args, 1)).map_or(Vector::ZERO, |s| v(0) * s)),
        Native::Dot_VectorVector => Value::Float(v(0).dot(v(1))),
        Native::Cross_VectorVector => Value::Vector(v(0).cross(v(1))),
        Native::EqualEqual_VectorVector => Value::Bool(v(0) == v(1)),
        Native::NotEqual_VectorVector => Value::Bool(v(0) != v(1)),
        Native::VSize => Value::Float(v(0).size()),
        Native::Normal => Value::Vector(v(0).safe_normal()),
        Native::VLerp => Value::Vector(v(0).lerp(v(1), float_arg(args, 2))),
        Native::MirrorVectorByNormal => Value::Vector(v(0).mirror_by_normal(v(1))),
        Native::GreaterGreater_VectorRotator => Value::Vector(r(1).rotate(v(0))),
        Native::LessLess_VectorRotator => Value::Vector(r(1).unrotate(v(0))),
        Native::Normalize => Value::Rotator(r(0).map(|c| {
            let c = c & 0xffff;
            if c > 32767 { c - 0x10000 } else { c }
        })),
        Native::RLerp => {
            let (a, b, alpha) = (r(0), r(1), float_arg(args, 2));
            Value::Rotator([0, 1, 2].map(|i| a[i] + (alpha * (b[i] - a[i]) as f32) as i32).into())
        }
        Native::OrthoRotation => Value::Rotator(orthogonal_rotation(v(0), v(1), v(2))),
        Native::Add_RotatorRotator => Value::Rotator(r(0) + r(1)),
        Native::Subtract_RotatorRotator => Value::Rotator(r(0) - r(1)),
        Native::Multiply_RotatorFloat => Value::Rotator(r(0).scale(float_arg(args, 1))),
        Native::Multiply_FloatRotator => Value::Rotator(r(1).scale(float_arg(args, 0))),
        Native::Divide_RotatorFloat => Value::Rotator(reciprocal(float_arg(args, 1)).map_or(Rotator::ZERO, |s| r(0).scale(s))),
        Native::EqualEqual_RotatorRotator => Value::Bool(r(0) == r(1)),
        Native::NotEqual_RotatorRotator => Value::Bool(r(0) != r(1)),
        _ => return None,
    })
}

fn assignment(native: Native, args: &mut [Value]) -> Option<Value> {
    let [left, right, ..] = args else { return None };
    let byte = |v: &Value| int(v) as u8;
    let (v, r) = (|v: &Value| vec3(Some(v)), |v: &Value| rot3(Some(v)));
    let result = match native {
        Native::AddEqual_ByteByte => Value::Byte(byte(left).wrapping_add(byte(right))),
        Native::SubtractEqual_ByteByte => Value::Byte(byte(left).wrapping_sub(byte(right))),
        Native::MultiplyEqual_ByteByte => Value::Byte(byte(left).wrapping_mul(byte(right))),
        Native::DivideEqual_ByteByte => Value::Byte(byte(left).checked_div(byte(right)).unwrap_or(0)),
        Native::MultiplyEqual_VectorFloat => Value::Vector(v(left) * float(right)),
        Native::MultiplyEqual_VectorVector => Value::Vector(v(left) * v(right)),
        Native::DivideEqual_VectorFloat => Value::Vector(reciprocal(float(right)).map_or(v(left), |s| v(left) * s)),
        Native::AddEqual_VectorVector => Value::Vector(v(left) + v(right)),
        Native::SubtractEqual_VectorVector => Value::Vector(v(left) - v(right)),
        Native::MultiplyEqual_RotatorFloat => Value::Rotator(r(left).scale(float(right))),
        Native::DivideEqual_RotatorFloat => Value::Rotator(reciprocal(float(right)).map_or(r(left), |s| r(left).scale(s))),
        Native::AddEqual_RotatorRotator => Value::Rotator(r(left) + r(right)),
        Native::SubtractEqual_RotatorRotator => Value::Rotator(r(left) - r(right)),
        Native::AddEqual_IntInt => Value::Int(int(left).wrapping_add(int(right))),
        Native::SubtractEqual_IntInt => Value::Int(int(left).wrapping_sub(int(right))),
        Native::MultiplyEqual_IntFloat => Value::Int((int(left) as f32 * float(right)) as i32),
        Native::DivideEqual_IntFloat => Value::Int((int(left) as f32 / float(right)) as i32),
        Native::AddEqual_FloatFloat => Value::Float(float(left) + float(right)),
        Native::SubtractEqual_FloatFloat => Value::Float(float(left) - float(right)),
        Native::MultiplyEqual_FloatFloat => Value::Float(float(left) * float(right)),
        Native::DivideEqual_FloatFloat => Value::Float(if float(right) == 0.0 { float(left) } else { float(left) / float(right) }),
        Native::ConcatEqual_StrStr | Native::AtEqual_StrStr => {
            let (Value::Str(a), Value::Str(b)) = (&*left, &*right) else { return None };
            let separator = if native == Native::AtEqual_StrStr { " " } else { "" };
            Value::Str(format!("{a}{separator}{b}").into())
        }
        _ => return None,
    };
    *left = result.clone();
    Some(result)
}

fn increment(native: Native, args: &mut [Value]) -> Option<Value> {
    let (step, prefix) = match native {
        Native::AddAdd_PreInt | Native::AddAdd_PreByte => (1, true),
        Native::AddAdd_Int | Native::AddAdd_Byte => (1, false),
        Native::SubtractSubtract_PreInt | Native::SubtractSubtract_PreByte => (-1, true),
        Native::SubtractSubtract_Int | Native::SubtractSubtract_Byte => (-1, false),
        _ => return None,
    };
    let slot = args.first_mut()?;
    let old = slot.clone();
    let new = match old {
        Value::Byte(v) => Value::Byte(v.wrapping_add_signed(step as i8)),
        ref other => Value::Int(int(other).wrapping_add(step)),
    };
    *slot = new.clone();
    Some(if prefix { new } else { old })
}

fn vector_out(native: Native, args: &mut [Value]) -> Option<Value> {
    match native {
        Native::GetAxes if args.len() >= 4 => {
            let [x, y, z] = rot3(args.first()).axes();
            args[1] = Value::Vector(x);
            args[2] = Value::Vector(y);
            args[3] = Value::Vector(z);
        }
        Native::GetUnAxes if args.len() >= 4 => {
            let m = rot3(args.first()).axes();
            for (k, slot) in args.iter_mut().skip(1).take(3).enumerate() {
                *slot = Value::Vector([m[0][k], m[1][k], m[2][k]].into());
            }
        }
        Native::Invert if args.len() >= 3 => {
            let m = [vec3(args.first()), vec3(args.get(1)), vec3(args.get(2))];
            for (k, slot) in args.iter_mut().take(3).enumerate() {
                *slot = Value::Vector([m[0][k], m[1][k], m[2][k]].into());
            }
        }
        _ => return None,
    }
    Some(Value::Int(0))
}

/// The game divides by multiplying with the reciprocal; a zero divisor only warns and writes no result.
fn reciprocal(divisor: f32) -> Option<f32> {
    (divisor != 0.0).then(|| 1.0 / divisor)
}

fn spring(dest: f32, current: f32, delta: f32, constant: f32) -> f32 {
    let constant = if constant == 0.0 { 2048.0 } else { constant };
    let next = (dest - current) * constant * delta * delta + current;
    let past = if current <= dest { dest < next } else { next <= dest };
    if past { dest } else { next }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn other_natives_are_not_operators() {
        assert_eq!(operate(Native::Spawn, &mut []), None);
        assert_eq!(operate(Native::GetAxes, &mut [Value::Int(0)]), None);
    }
}
