use p2_math::{QUARTER_TURN, Rotator, Vector, table_sin, trunc_i32};
use crate::native_id::group;
use crate::interp::{float, int};
use crate::native_id::{Native, NativeGroup};
use crate::natives::{bool_arg, built_text, float_arg, int_arg, name_arg, object_arg, orthogonal_rotation, rot3, vec3};
use crate::{LoaderRef, ObjectId, Value, Vm};

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn operate(&self, native: Native, args: &mut [Value]) -> Option<Value> {
        dispatch(native, args, |object| (object.0 as usize) < self.store.objects.len() && !self.gone_for_script(object))
    }
}

fn dispatch(native: Native, args: &mut [Value], valid: impl Fn(ObjectId) -> bool) -> Option<Value> {
    match native.group() {
        NativeGroup::Scalar(native) => Some(scalar_operator(native, args, valid)),
        NativeGroup::Spatial(native) => Some(spatial(native, args)),
        NativeGroup::Assignment(native) => assignment(native, args),
        NativeGroup::Increment(native) => increment(native, args),
        NativeGroup::VectorOut(native) => vector_out(native, args),
        NativeGroup::PureText(native) => Some(crate::natives::pure_text(native, args)),
        _ => None,
    }
}

fn scalar_operator(native: group::Scalar, args: &[Value], valid: impl Fn(ObjectId) -> bool) -> Value {
    let object = |n| object_arg(args, n).filter(|&id| valid(id));
    let double = |n| f64::from(float_arg(args, n));
    let v = |n: usize| vec3(args.get(n));
    let color = |n: usize| match args.get(n) {
        Some(Value::Struct(members)) => [0, 1, 2, 3].map(|i| members.get(i).map_or(0, int) as u8),
        _ => [0; 4],
    };
    let colour = |bytes: [u8; 4]| Value::Struct(bytes.map(Value::Byte).to_vec());
    match native {
        group::Scalar::Not_PreBool => Value::Bool(!bool_arg(args, 0)),
        group::Scalar::EqualEqual_BoolBool => Value::Bool(bool_arg(args, 0) == bool_arg(args, 1)),
        group::Scalar::NotEqual_BoolBool | group::Scalar::XorXor_BoolBool => Value::Bool(bool_arg(args, 0) != bool_arg(args, 1)),
        group::Scalar::AndAnd_BoolBool => Value::Bool(bool_arg(args, 0) && bool_arg(args, 1)),
        group::Scalar::OrOr_BoolBool => Value::Bool(bool_arg(args, 0) || bool_arg(args, 1)),
        group::Scalar::Subtract_PreInt => Value::Int(int_arg(args, 0).wrapping_neg()),
        group::Scalar::Complement_PreInt => Value::Int(!int_arg(args, 0)),
        group::Scalar::Add_IntInt => Value::Int(int_arg(args, 0).wrapping_add(int_arg(args, 1))),
        group::Scalar::Subtract_IntInt => Value::Int(int_arg(args, 0).wrapping_sub(int_arg(args, 1))),
        group::Scalar::Multiply_IntInt => Value::Int(int_arg(args, 0).wrapping_mul(int_arg(args, 1))),
        group::Scalar::Divide_IntInt => Value::Int(if int_arg(args, 1) == 0 { 0 } else { int_arg(args, 0).wrapping_div(int_arg(args, 1)) }),
        group::Scalar::LessLess_IntInt => Value::Int(int_arg(args, 0).wrapping_shl(int_arg(args, 1) as u32)),
        group::Scalar::GreaterGreater_IntInt => Value::Int(int_arg(args, 0).wrapping_shr(int_arg(args, 1) as u32)),
        group::Scalar::GreaterGreaterGreater_IntInt => Value::Int((int_arg(args, 0) as u32).wrapping_shr(int_arg(args, 1) as u32) as i32),
        group::Scalar::And_IntInt => Value::Int(int_arg(args, 0) & int_arg(args, 1)),
        group::Scalar::Or_IntInt => Value::Int(int_arg(args, 0) | int_arg(args, 1)),
        group::Scalar::Xor_IntInt => Value::Int(int_arg(args, 0) ^ int_arg(args, 1)),
        group::Scalar::Less_IntInt => Value::Bool(int_arg(args, 0) < int_arg(args, 1)),
        group::Scalar::Greater_IntInt => Value::Bool(int_arg(args, 0) > int_arg(args, 1)),
        group::Scalar::LessEqual_IntInt => Value::Bool(int_arg(args, 0) <= int_arg(args, 1)),
        group::Scalar::GreaterEqual_IntInt => Value::Bool(int_arg(args, 0) >= int_arg(args, 1)),
        group::Scalar::EqualEqual_IntInt => Value::Bool(int_arg(args, 0) == int_arg(args, 1)),
        group::Scalar::NotEqual_IntInt => Value::Bool(int_arg(args, 0) != int_arg(args, 1)),
        group::Scalar::Min => Value::Int(int_arg(args, 0).min(int_arg(args, 1))),
        group::Scalar::Max => Value::Int(int_arg(args, 0).max(int_arg(args, 1))),
        group::Scalar::Clamp => Value::Int(clamp(int_arg(args, 0), int_arg(args, 1), int_arg(args, 2))),
        group::Scalar::ClockwiseFrom_IntInt => {
            let (a, b) = (int_arg(args, 0) & 0xffff, int_arg(args, 1) & 0xffff);
            Value::Bool(if (a - b).abs() > 32768 { a < b } else { a > b })
        }
        group::Scalar::Subtract_PreFloat => Value::Float(-float_arg(args, 0)),
        group::Scalar::Add_FloatFloat => Value::Float(float_arg(args, 0) + float_arg(args, 1)),
        group::Scalar::Subtract_FloatFloat => Value::Float(float_arg(args, 0) - float_arg(args, 1)),
        group::Scalar::Multiply_FloatFloat => Value::Float(float_arg(args, 0) * float_arg(args, 1)),
        group::Scalar::Divide_FloatFloat => Value::Float(if float_arg(args, 1) == 0.0 { 0.0 } else { float_arg(args, 0) / float_arg(args, 1) }),
        group::Scalar::Percent_FloatFloat => Value::Float(float_arg(args, 0) % float_arg(args, 1)),
        group::Scalar::MultiplyMultiply_FloatFloat => Value::Float(double(0).powf(double(1)) as f32),
        group::Scalar::Less_FloatFloat => Value::Bool(float_arg(args, 0) < float_arg(args, 1)),
        group::Scalar::Greater_FloatFloat => Value::Bool(float_arg(args, 0) > float_arg(args, 1)),
        group::Scalar::LessEqual_FloatFloat => Value::Bool(float_arg(args, 0) <= float_arg(args, 1)),
        group::Scalar::GreaterEqual_FloatFloat => Value::Bool(float_arg(args, 0) >= float_arg(args, 1)),
        group::Scalar::EqualEqual_FloatFloat => Value::Bool(float_arg(args, 0) == float_arg(args, 1)),
        group::Scalar::NotEqual_FloatFloat => Value::Bool(float_arg(args, 0) != float_arg(args, 1)),
        group::Scalar::ComplementEqual_FloatFloat => Value::Bool(f64::from((float_arg(args, 0) - float_arg(args, 1)).abs()) < 1e-4),
        group::Scalar::Abs => Value::Float(float_arg(args, 0).abs()),
        group::Scalar::Sqrt => Value::Float(double(0).sqrt() as f32),
        group::Scalar::Square => Value::Float(float_arg(args, 0) * float_arg(args, 0)),
        group::Scalar::Sin => Value::Float(double(0).sin() as f32),
        group::Scalar::Cos => Value::Float(double(0).cos() as f32),
        group::Scalar::Tan => Value::Float(double(0).tan() as f32),
        group::Scalar::Atan => Value::Float(double(0).atan() as f32),
        group::Scalar::Asin => Value::Float(double(0).asin() as f32),
        group::Scalar::Acos => Value::Float(double(0).acos() as f32),
        group::Scalar::Atan2 => Value::Float(double(0).atan2(double(1)) as f32),
        group::Scalar::Exp => Value::Float(double(0).exp() as f32),
        group::Scalar::Loge => Value::Float(double(0).ln() as f32),
        group::Scalar::Log10 => Value::Float(double(0).log10() as f32),
        group::Scalar::Ceil => Value::Float(trunc_i32(float_arg(args, 0).ceil()) as f32),
        group::Scalar::FMin | group::Scalar::FMax => {
            let (a, b) = (float_arg(args, 0), float_arg(args, 1));
            // Ties preserve the first sign bit. Unordered comparisons select the second operand.
            let first = if matches!(native, group::Scalar::FMin) { a <= b } else { a >= b };
            Value::Float(if first { a } else { b })
        }
        group::Scalar::FClamp => Value::Float(clamp(float_arg(args, 0), float_arg(args, 1), float_arg(args, 2))),
        group::Scalar::Lerp => Value::Float(float_arg(args, 1) + (float_arg(args, 2) - float_arg(args, 1)) * float_arg(args, 0)),
        group::Scalar::Smerp => {
            let alpha = float_arg(args, 0);
            Value::Float(float_arg(args, 1) + (3.0 * alpha * alpha - 2.0 * alpha * alpha * alpha) * (float_arg(args, 2) - float_arg(args, 1)))
        }
        group::Scalar::FloatSpringInterp => Value::Float(spring(float_arg(args, 0), float_arg(args, 1), float_arg(args, 2), float_arg(args, 3))),
        group::Scalar::VectorSpringInterp => {
            let (dest, current) = (v(0), v(1));
            Value::Vector([0, 1, 2].map(|i| spring(dest[i], current[i], float_arg(args, 2), float_arg(args, 3))).into())
        }
        group::Scalar::EqualEqual_ObjectObject => Value::Bool(object(0) == object(1)),
        group::Scalar::NotEqual_ObjectObject => Value::Bool(object(0) != object(1)),
        group::Scalar::EqualEqual_NameName => Value::Bool(name_arg(args, 0) == name_arg(args, 1)),
        group::Scalar::NotEqual_NameName => Value::Bool(name_arg(args, 0) != name_arg(args, 1)),
        group::Scalar::Subtract_ColorColor | group::Scalar::Add_ColorColor => {
            let (mut a, b) = (color(0), color(1));
            let op = if native == group::Scalar::Add_ColorColor { u8::wrapping_add } else { u8::wrapping_sub };
            for i in 0..3 {
                a[i] = op(a[i], b[i]);
            }
            colour(a)
        }
        group::Scalar::Multiply_FloatColor | group::Scalar::Multiply_ColorFloat => {
            let index = usize::from(native == group::Scalar::Multiply_FloatColor);
            let mut channels = color(index);
            let scale = float_arg(args, 1 - index);
            for channel in &mut channels[..3] {
                *channel = (f32::from(*channel) * scale) as i32 as u8;
            }
            colour(channels)
        }
    }
}

fn spatial(native: group::Spatial, args: &[Value]) -> Value {
    let v = |n: usize| vec3(args.get(n));
    let r = |n: usize| rot3(args.get(n));
    match native {
        group::Spatial::Subtract_PreVector => Value::Vector(-v(0)),
        group::Spatial::Add_VectorVector => Value::Vector(v(0) + v(1)),
        group::Spatial::Subtract_VectorVector => Value::Vector(v(0) - v(1)),
        group::Spatial::Multiply_VectorVector => Value::Vector(v(0) * v(1)),
        group::Spatial::Multiply_VectorFloat => Value::Vector(v(0) * float_arg(args, 1)),
        group::Spatial::Multiply_FloatVector => Value::Vector(v(1) * float_arg(args, 0)),
        group::Spatial::Divide_VectorFloat => Value::Vector(reciprocal(float_arg(args, 1)).map_or(Vector::ZERO, |s| v(0) * s)),
        group::Spatial::Dot_VectorVector => Value::Float(v(0).dot(v(1))),
        group::Spatial::Cross_VectorVector => Value::Vector(v(0).cross(v(1))),
        group::Spatial::EqualEqual_VectorVector => Value::Bool(v(0) == v(1)),
        group::Spatial::NotEqual_VectorVector => Value::Bool(v(0) != v(1)),
        group::Spatial::VSize => Value::Float(v(0).size()),
        group::Spatial::Normal => Value::Vector(v(0).safe_normal()),
        group::Spatial::VLerp => Value::Vector(v(0).lerp(v(1), float_arg(args, 2))),
        group::Spatial::MirrorVectorByNormal => {
            let (input, normal) = (v(0), v(1).safe_normal());
            Value::Vector(input - normal * 2.0 * input.dot(normal))
        }
        group::Spatial::GreaterGreater_VectorRotator => Value::Vector(transform(v(0), unaxes(r(1)))),
        group::Spatial::LessLess_VectorRotator => Value::Vector(transform(v(0), axes(r(1)))),
        group::Spatial::Normalize => Value::Rotator(r(0).map(|c| {
            let c = c & 0xffff;
            if c > 32767 { c - 0x10000 } else { c }
        })),
        group::Spatial::RLerp => {
            let (a, b, alpha) = (r(0), r(1), float_arg(args, 2));
            Value::Rotator(a + (b - a).scale(alpha))
        }
        group::Spatial::OrthoRotation => Value::Rotator(orthogonal_rotation(v(0), v(1), v(2))),
        group::Spatial::Add_RotatorRotator => Value::Rotator(r(0) + r(1)),
        group::Spatial::Subtract_RotatorRotator => Value::Rotator(r(0) - r(1)),
        group::Spatial::Multiply_RotatorFloat => Value::Rotator(r(0).scale(float_arg(args, 1))),
        group::Spatial::Multiply_FloatRotator => Value::Rotator(r(1).scale(float_arg(args, 0))),
        group::Spatial::Divide_RotatorFloat => Value::Rotator(reciprocal(float_arg(args, 1)).map_or(Rotator::ZERO, |s| r(0).scale(s))),
        group::Spatial::EqualEqual_RotatorRotator => Value::Bool(r(0) == r(1)),
        group::Spatial::NotEqual_RotatorRotator => Value::Bool(r(0) != r(1)),
    }
}

fn assignment(native: group::Assignment, args: &mut [Value]) -> Option<Value> {
    let [left, right, ..] = args else { return None };
    let byte = |v: &Value| int(v) as u8;
    let (v, r) = (|v: &Value| vec3(Some(v)), |v: &Value| rot3(Some(v)));
    let result = match native {
        group::Assignment::AddEqual_ByteByte => Value::Byte(byte(left).wrapping_add(byte(right))),
        group::Assignment::SubtractEqual_ByteByte => Value::Byte(byte(left).wrapping_sub(byte(right))),
        group::Assignment::MultiplyEqual_ByteByte => Value::Byte(byte(left).wrapping_mul(byte(right))),
        // Byte division returns zero without changing the out argument on a zero divisor.
        group::Assignment::DivideEqual_ByteByte if byte(right) == 0 => return Some(Value::Byte(0)),
        group::Assignment::DivideEqual_ByteByte => Value::Byte(byte(left) / byte(right)),
        group::Assignment::MultiplyEqual_VectorFloat => Value::Vector(v(left) * float(right)),
        group::Assignment::MultiplyEqual_VectorVector => Value::Vector(v(left) * v(right)),
        group::Assignment::DivideEqual_VectorFloat => Value::Vector(reciprocal(float(right)).map_or(v(left), |s| v(left) * s)),
        group::Assignment::AddEqual_VectorVector => Value::Vector(v(left) + v(right)),
        group::Assignment::SubtractEqual_VectorVector => Value::Vector(v(left) - v(right)),
        group::Assignment::MultiplyEqual_RotatorFloat => Value::Rotator(r(left).scale(float(right))),
        group::Assignment::DivideEqual_RotatorFloat => Value::Rotator(reciprocal(float(right)).map_or(r(left), |s| r(left).scale(s))),
        group::Assignment::AddEqual_RotatorRotator => Value::Rotator(r(left) + r(right)),
        group::Assignment::SubtractEqual_RotatorRotator => Value::Rotator(r(left) - r(right)),
        group::Assignment::AddEqual_IntInt => Value::Int(int(left).wrapping_add(int(right))),
        group::Assignment::SubtractEqual_IntInt => Value::Int(int(left).wrapping_sub(int(right))),
        group::Assignment::MultiplyEqual_IntFloat => Value::Int(trunc_i32(int(left) as f32 * float(right))),
        group::Assignment::DivideEqual_IntFloat => Value::Int(if float(right) == 0.0 { 0 } else { trunc_i32(int(left) as f32 / float(right)) }),
        group::Assignment::AddEqual_FloatFloat => Value::Float(float(left) + float(right)),
        group::Assignment::SubtractEqual_FloatFloat => Value::Float(float(left) - float(right)),
        group::Assignment::MultiplyEqual_FloatFloat => Value::Float(float(left) * float(right)),
        group::Assignment::DivideEqual_FloatFloat => Value::Float(if float(right) == 0.0 { 0.0 } else { float(left) / float(right) }),
        group::Assignment::ConcatEqual_StrStr | group::Assignment::AtEqual_StrStr => {
            let (Value::Str(a), Value::Str(b)) = (&*left, &*right) else { return None };
            let separator = if native == group::Assignment::AtEqual_StrStr { " " } else { "" };
            Value::Str(built_text(|text| text.extend([&**a, separator, &**b])))
        }
    };
    *left = result.clone();
    Some(result)
}

fn increment(native: group::Increment, args: &mut [Value]) -> Option<Value> {
    let (step, prefix) = match native {
        group::Increment::AddAdd_PreInt | group::Increment::AddAdd_PreByte => (1, true),
        group::Increment::AddAdd_Int | group::Increment::AddAdd_Byte => (1, false),
        group::Increment::SubtractSubtract_PreInt | group::Increment::SubtractSubtract_PreByte => (-1, true),
        group::Increment::SubtractSubtract_Int | group::Increment::SubtractSubtract_Byte => (-1, false),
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

fn vector_out(native: group::VectorOut, args: &mut [Value]) -> Option<Value> {
    let (first, axes) = match native {
        group::VectorOut::GetAxes if args.len() >= 4 => (1, axes(rot3(args.first()))),
        group::VectorOut::GetUnAxes if args.len() >= 4 => (1, unaxes(rot3(args.first()))),
        group::VectorOut::Invert if args.len() >= 3 => (0, inverse([vec3(args.first()), vec3(args.get(1)), vec3(args.get(2))])),
        _ => return None,
    };
    for (slot, axis) in args.iter_mut().skip(first).zip(axes) {
        *slot = Value::Vector(axis);
    }
    Some(Value::Int(0))
}

const IDENTITY: [Vector; 3] = [Vector::new(1.0, 0.0, 0.0), Vector::new(0.0, 1.0, 0.0), Vector::new(0.0, 0.0, 1.0)];

pub(crate) fn axes(rotation: Rotator) -> [Vector; 3] {
    let [pitch, yaw, roll] = turn_matrices(rotation);
    [roll, pitch, yaw].into_iter().fold(IDENTITY, multiply_coords)
}

fn unaxes(rotation: Rotator) -> [Vector; 3] {
    let [pitch, yaw, roll] = turn_matrices(rotation).map(transpose);
    [yaw, pitch, roll].into_iter().fold(IDENTITY, multiply_coords)
}

fn turn_matrices(rotation: Rotator) -> [[Vector; 3]; 3] {
    let [(sp, cp), (sy, cy), (sr, cr)] = [rotation.pitch, rotation.yaw, rotation.roll].map(|units| (table_sin(units), table_sin(units.wrapping_add(QUARTER_TURN))));
    [
        [Vector::new(cp, 0.0, -sp), Vector::new(0.0, 1.0, 0.0), Vector::new(sp, 0.0, cp)],
        [Vector::new(cy, -sy, 0.0), Vector::new(sy, cy, 0.0), Vector::new(0.0, 0.0, 1.0)],
        [Vector::new(1.0, 0.0, 0.0), Vector::new(0.0, cr, sr), Vector::new(0.0, -sr, cr)],
    ]
}

fn multiply_coords(axes: [Vector; 3], rows: [Vector; 3]) -> [Vector; 3] {
    axes.map(|a| transform(a, rows))
}

fn transform(a: Vector, rows: [Vector; 3]) -> Vector {
    Vector::from(rows.map(|row| a.z * row.z + a.y * row.y + a.x * row.x))
}

fn transpose(m: [Vector; 3]) -> [Vector; 3] {
    [0, 1, 2].map(|k| Vector::new(m[0][k], m[1][k], m[2][k]))
}

fn inverse([x, y, z]: [Vector; 3]) -> [Vector; 3] {
    let cofactors = [y.cross(z), z.cross(x), x.cross(y)];
    let det = x.dot(cofactors[0]);
    let scale = 1.0 / if det == 0.0 { 1.0 } else { det };
    transpose(cofactors).map(|axis| axis * scale)
}

fn reciprocal(divisor: f32) -> Option<f32> {
    (divisor != 0.0).then(|| 1.0 / divisor)
}

fn clamp<T: PartialOrd>(value: T, low: T, high: T) -> T {
    match (low <= value, value < high) {
        (true, true) => value,
        (true, false) => high,
        (false, _) => low,
    }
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

    fn operate(native: Native, args: &mut [Value]) -> Option<Value> {
        dispatch(native, args, |_| true)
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
    fn float_extrema_keep_the_first_tie_and_the_second_unordered_operand() {
        let nan = f32::from_bits(0xffc0_1234);
        for (native, ordered) in [(Native::FMin, -3.0_f32), (Native::FMax, 4.0)] {
            for (a, b, expected) in [
                (-3.0, 4.0, ordered), (4.0, -3.0, ordered),
                (-0.0, 0.0, -0.0), (0.0, -0.0, 0.0),
                (nan, 2.0, 2.0), (2.0, nan, nan), (f32::NAN, nan, nan),
            ] {
                let mut args = [Value::Float(a), Value::Float(b)];
                let Some(Value::Float(value)) = operate(native, &mut args) else { panic!() };
                assert_eq!(value.to_bits(), expected.to_bits(), "{native:?}({a}, {b})");
            }
        }
    }

    #[test]
    fn transcendental_results_narrow_after_double_evaluation() {
        for (native, numerator, bits) in [
            (Native::Sin, 711, 0x3f23_cedd),
            (Native::Cos, 715, 0x3f44_16d6),
            (Native::Log10, 718, 0xbe1d_e02f),
            (Native::Asin, 243, 0x3e75_572b),
            (Native::Acos, 568, 0x3f7b_995f),
            (Native::Loge, 457, 0xbf4e_89af),
        ] {
            let Some(Value::Float(actual)) = operate(native, &mut [Value::Float(numerator as f32 / 1024.0)]) else { panic!() };
            assert_eq!(actual.to_bits(), bits, "{native:?}");
        }
        for (native, input) in [(Native::Asin, -2.0), (Native::Acos, 2.0), (Native::Loge, -1.0), (Native::Sqrt, -1.0)] {
            assert!(matches!(operate(native, &mut [Value::Float(input)]), Some(Value::Float(x)) if x.is_nan()));
        }
        for (native, args, expected) in [
            (Native::Atan, [1.0, 0.0], std::f32::consts::FRAC_PI_4),
            (Native::Atan2, [-0.0, -1.0], -std::f32::consts::PI),
            (Native::Tan, [-0.0, 0.0], -0.0),
            (Native::Exp, [0.0, 0.0], 1.0),
            (Native::Log10, [0.0, 0.0], f32::NEG_INFINITY),
            (Native::MultiplyMultiply_FloatFloat, [-2.0, 3.0], -8.0),
        ] {
            let Some(Value::Float(actual)) = operate(native, &mut args.map(Value::Float)) else { panic!() };
            assert_eq!(actual.to_bits(), expected.to_bits(), "{native:?}");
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
    fn interpolation_extrapolates_and_rotators_wrap_before_and_after_scaling() {
        use Value::{Float, Rotator as Rot, Vector as Vec3};
        assert_eq!(operate(Native::Lerp, &mut [Float(1.5), Float(4.0), Float(8.0)]), Some(Float(10.0)));
        assert_eq!(operate(Native::Smerp, &mut [Float(0.25), Float(1.0), Float(33.0)]), Some(Float(6.0)));
        assert_eq!(operate(Native::Smerp, &mut [Float(2.0), Float(1.0), Float(2.0)]), Some(Float(-3.0)));
        let v = Vector::new(2.0, 4.0, -6.0);
        assert_eq!(operate(Native::VLerp, &mut [Vec3(Vector::ZERO), Vec3(v), Float(-0.5)]), Some(Vec3(Vector::new(-1.0, -2.0, 3.0))));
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
    fn scalar_helpers_preserve_sign_rules_and_signed_integer_order() {
        for (native, input, expected) in [
            (Native::Abs, -0.0, 0.0_f32),
            (Native::Abs, f32::from_bits(0xffc0_1234), f32::from_bits(0x7fc0_1234)),
            (Native::Square, -0.0, 0.0),
            (Native::Square, -3.5, 12.25),
            (Native::Square, f32::MAX, f32::INFINITY),
            (Native::Ceil, -0.5, 0.0),
            (Native::Ceil, -1.5, -1.0),
            (Native::Ceil, f32::INFINITY, i32::MIN as f32),
            (Native::Sqrt, -0.0, -0.0),
            (Native::Sqrt, 6.25, 2.5),
        ] {
            let Some(Value::Float(value)) = operate(native, &mut [Value::Float(input)]) else { panic!() };
            assert_eq!(value.to_bits(), expected.to_bits());
        }
        let mut ends = [Value::Int(i32::MAX), Value::Int(i32::MIN)];
        assert_eq!(operate(Native::Min, &mut ends), Some(Value::Int(i32::MIN)));
        assert_eq!(operate(Native::Max, &mut ends), Some(Value::Int(i32::MAX)));
    }

    #[test]
    fn clamp_tests_the_low_bound_first() {
        assert_eq!(operate(Native::Clamp, &mut [Value::Int(-1), Value::Int(0), Value::Int(-1)]), Some(Value::Int(0)));
        assert_eq!(operate(Native::Clamp, &mut [Value::Int(5), Value::Int(3), Value::Int(1)]), Some(Value::Int(1)));
        assert_eq!(operate(Native::Clamp, &mut [Value::Int(2), Value::Int(0), Value::Int(4)]), Some(Value::Int(2)));
        assert_eq!(operate(Native::FClamp, &mut [Value::Float(-1.0), Value::Float(0.0), Value::Float(-1.0)]), Some(Value::Float(0.0)));
        assert_eq!(operate(Native::FClamp, &mut [Value::Float(f32::NAN), Value::Float(2.0), Value::Float(3.0)]), Some(Value::Float(2.0)));
        assert_eq!(operate(Native::FClamp, &mut [Value::Float(9.0), Value::Float(2.0), Value::Float(3.0)]), Some(Value::Float(3.0)));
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
}
