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
        group::Scalar::Floor => Value::Float(trunc_i32(float_arg(args, 0).floor()) as f32),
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
        group::Scalar::FloatSpringInterp | group::Scalar::VectorSpringInterp => {
            let (delta, constant) = (float_arg(args, 2), float_arg(args, 3));
            let constant = if constant == 0.0 { 2048.0 } else { constant };
            let step = |dest: f32, current: f32| (dest - current) * constant * delta * delta + current;
            if native == group::Scalar::FloatSpringInterp {
                let (dest, current) = (float_arg(args, 0), float_arg(args, 1));
                let next = step(dest, current);
                // Only the descending scalar branch takes the destination on ties and keeps an unordered step.
                Value::Float(if current > dest {
                    if next <= dest { dest } else { next }
                } else if next <= dest { next } else { dest })
            } else {
                let (dest, current) = (v(0), v(1));
                Value::Vector([0, 1, 2].map(|i| {
                    let next = step(dest[i], current[i]);
                    let keep = if current[i] > dest[i] { next >= dest[i] } else { next <= dest[i] };
                    if keep { next } else { dest[i] }
                }).into())
            }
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
                *channel = trunc_i32(f32::from(*channel) * scale) as u8;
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

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/operators.rs"]
mod tests;
