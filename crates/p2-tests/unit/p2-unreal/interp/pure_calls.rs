use super::*;
use crate::FunctionProfiling::{Off, On};
use crate::native_id::Native;
use p2_math::Rng;
use PropertyType as Ty;

type Case = (Native, u16, Vec<Value>, Value);

fn check_value(name: &str, actual: &Value, expected: &Value) {
    match (actual, expected) {
        (Float(a), Float(b)) => assert_eq!(a.to_bits(), b.to_bits(), "{name}: {a} vs {b}"),
        (Value::Vector(a), Value::Vector(b)) => {
            let bits = |v: Vector| [v.x, v.y, v.z].map(f32::to_bits);
            assert_eq!(bits(*a), bits(*b), "{name}: {a:?} vs {b:?}");
        }
        (Value::Struct(a), Value::Struct(b)) | (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{name}");
            for (a, b) in a.iter().zip(b) {
                check_value(name, a, b);
            }
        }
        _ => assert_eq!(actual, expected, "{name}"),
    }
}

fn check_calls(tag: &str, cases: &[Case]) {
    check_seeded(tag, cases.iter().map(|case| (1, case, 41)));
}

fn check_seeded<'a>(tag: &str, cases: impl Iterator<Item = (u32, &'a Case, i32)>) {
    let mut p = PackageBuilder::new("Fixture");
    let class = p.class("Thing", None);
    let vector = structure(&mut p, "Vector", &["X", "Y", "Z"], Ty::Float);
    let rotation = structure(&mut p, "Rotator", &["Pitch", "Yaw", "Roll"], Ty::Int);
    let color = structure(&mut p, "Color", &["B", "G", "R", "A"], Ty::Byte);
    let point = structure(&mut p, "InterpCurvePoint", &["InVal", "OutVal"], Ty::Float);
    let curve = p.struct_type("InterpCurve");
    p.array_property(curve, "Points", point, 0);
    let ty = |value: &Value| match value {
        Bool(_) => Ty::Bool,
        Value::Struct(fields) if matches!(fields.as_slice(), [Byte(_), Byte(_), Byte(_), Byte(_)]) => color,
        Value::Struct(_) => Ty::Struct(curve),
        Int(_) => Ty::Int,
        Float(_) => Ty::Float,
        Str(_) => Ty::Str,
        Value::Vector(_) => vector,
        Value::Rotator(_) => rotation,
        _ => panic!("unsupported native input {value:?}"),
    };
    let mut declared = std::collections::BTreeMap::new();
    let mut probes = std::collections::BTreeSet::new();
    let probe_name = |name, count| format!("Probe{name}_{count}");
    let field_name = |name, count, i| format!("{name}{count}Arg{i}");
    let cases: Vec<_> = cases.map(|(seed, (op, index, input, result), next)| {
        let name = format!("{op:?}");
        let (package, owner) = match op {
            Native::Add_ColorColor | Native::Subtract_ColorColor | Native::Multiply_ColorFloat | Native::Multiply_FloatColor => ("Engine", "Actor"),
            _ => ("Core", "Object"),
        };
        let row = crate::native::FUNCTIONS.iter().find(|r| r.package == package && r.class == owner && r.name == name).unwrap();
        assert_eq!(row.index, *index, "{name}");
        (row, input, result, seed, next)
    }).collect();
    for &(row, input, result, ..) in &cases {
        let (name, index) = (row.name, row.index);
        let native = *declared.entry(name).or_insert_with(|| {
            let native = p.native_function(class, name, index);
            let optional = match (index, row.params) {
                (320, 1) => Some(Ty::Bool), // RotRand roll
                (127, 3) => Some(Ty::Int), // Mid count
                (0, 4) => Some(Ty::Float), // Spring constant
                _ => None,
            };
            let required = usize::from(row.params) - usize::from(optional.is_some());
            for (i, value) in input[..required].iter().enumerate() {
                p.property(native, &format!("Arg{i}"), ty(value), CPF_PARM);
            }
            if let Some(kind) = optional {
                p.property(native, "Optional", kind, CPF_PARM | CPF_OPTIONAL_PARM);
            }
            p.property(native, "ReturnValue", ty(result), CPF_PARM | CPF_RETURN_PARM);
            native
        });
        if !probes.insert((name, input.len())) {
            continue;
        }
        let probe = p.function(class, &probe_name(name, input.len()), 0);
        let code = Script::new().token(Token::Return);
        let mut code = if index == 0 { code.token(Token::FinalFunction).object(native) } else { code.native(index) };
        for (i, value) in input.iter().enumerate() {
            let field = p.property(class, &field_name(name, input.len(), i), ty(value), 0);
            code = code.token(Token::InstanceVariable).object(field);
        }
        p.script(probe, code.token(Token::EndFunctionParms));
    }
    let (mut vm, class, this) = fixture(p, tag);
    for (row, input, expected, seed, next) in cases {
        let name = row.name;
        let function = vm.find_function(class, &probe_name(name, input.len())).unwrap().unwrap();
        let check_result = |actual: Value| {
            if matches!(expected, Float(x) if x.to_bits() == f32::NAN.to_bits()) {
                assert!(matches!(actual, Float(x) if x.is_nan()), "{name}: {actual:?}");
            } else {
                check_value(name, &actual, expected);
            }
        };
        vm.rng = Rng::new(seed);
        let mut args = input.clone();
        check_result(vm.call_native(name, None, &mut args).unwrap().unwrap());
        assert_eq!(vm.rng.rand(), next, "{name} after seed {seed}");
        for (a, b) in args.iter().zip(input) {
            check_value(name, a, b);
        }
        for mode in [Off, On] {
            vm.profile_functions(mode);
            vm.rng = Rng::new(seed);
            for (i, value) in input.iter().enumerate() {
                assert!(vm.store.set(this, field_name(name, input.len(), i).as_str(), value.clone()));
            }
            check_result(vm.call(&function, Some(this), class, []).unwrap().unwrap());
            assert_eq!(vm.rng.rand(), next, "{name} after seed {seed}");
            for (i, value) in input.iter().enumerate() {
                check_value(name, &vm.store.get(this, field_name(name, input.len(), i).as_str()).unwrap(), value);
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn color_operators_wrap_three_bytes_and_keep_the_color_alpha() {
    let rgba = |r, g, b, a| Value::Struct(vec![Byte(b), Byte(g), Byte(r), Byte(a)]);
    let left = rgba(255, 7, 0, 93);
    let right = rgba(5, 11, 1, 240);
    let mut cases = vec![
        (Native::Add_ColorColor, 551, vec![left.clone(), right.clone()], rgba(4, 18, 1, 93)),
        (Native::Subtract_ColorColor, 549, vec![left.clone(), right], rgba(250, 252, 255, 93)),
    ];
    for (factor, expected) in [
        (-1.5, rgba(130, 246, 0, 93)),
        (1.5, rgba(126, 10, 0, 93)),
        (10_000_000.0, rgba(0, 128, 0, 93)),
        (f32::INFINITY, rgba(0, 0, 0, 93)),
        (f32::NAN, rgba(0, 0, 0, 93)),
    ] {
        cases.push((Native::Multiply_ColorFloat, 552, vec![left.clone(), Float(factor)], expected.clone()));
        cases.push((Native::Multiply_FloatColor, 550, vec![Float(factor), left.clone()], expected));
    }
    check_calls("color-operators", &cases);
}

#[test]
fn indexed_string_natives_match_named_calls_and_preserve_inputs() {
    let source = text("a\u{1f9ed}bc");
    let suffix = text("bc");
    check_calls("indexed-text", &[
        (Native::Len, 125, vec![source.clone()], Int(5)),
        (Native::InStr, 126, vec![source.clone(), suffix.clone()], Int(3)),
        (Native::Mid, 127, vec![source.clone(), Int(1)], text("\u{1f9ed}bc")),
        (Native::Left, 128, vec![source.clone(), Int(3)], text("a\u{1f9ed}")),
        (Native::Right, 234, vec![source.clone(), Int(2)], suffix),
        (Native::Caps, 235, vec![source], text("A\u{1f9ed}BC")),
        (Native::Chr, 236, vec![Int(0x10041)], text("A")),
        (Native::Asc, 237, vec![text("\u{1f9ed}")], Int(0xd83e)),
    ]);
}

#[test]
fn bounds_and_rounding() {
    let invalid = Float(i32::MIN as f32);
    let nan = Float(f32::from_bits(0xffc0_1234));
    let mut cases = vec![
        (Native::Min, 249, vec![Int(i32::MAX), Int(i32::MIN)], Int(i32::MIN)),
        (Native::Max, 250, vec![Int(i32::MIN), Int(i32::MAX)], Int(i32::MAX)),
        (Native::Clamp, 251, vec![Int(2), Int(0), Int(4)], Int(2)),
        (Native::Clamp, 251, vec![Int(-1), Int(0), Int(-1)], Int(0)),
        (Native::Clamp, 251, vec![Int(5), Int(3), Int(1)], Int(1)),
        (Native::FClamp, 246, vec![Float(-1.0), Float(0.0), Float(-1.0)], Float(0.0)),
        (Native::FClamp, 246, vec![Float(9.0), Float(2.0), Float(3.0)], Float(3.0)),
        (Native::Clamp, 251, vec![Int(3), Int(3), Int(1)], Int(1)),
        (Native::FClamp, 246, vec![Float(3.0), Float(3.0), Float(1.0)], Float(1.0)),
        (Native::FClamp, 246, vec![Float(-0.0), Float(0.0), Float(1.0)], Float(-0.0)),
        (Native::FClamp, 246, vec![Float(-0.0), Float(-1.0), Float(0.0)], Float(0.0)),
        (Native::FClamp, 246, vec![nan.clone(), Float(1.0), Float(2.0)], Float(1.0)),
        (Native::FClamp, 246, vec![Float(1.0), nan.clone(), Float(2.0)], nan.clone()),
        (Native::FClamp, 246, vec![Float(1.0), Float(0.0), nan.clone()], nan.clone()),
        (Native::Abs, 186, vec![nan.clone()], Float(f32::from_bits(0x7fc0_1234))),
        (Native::Abs, 186, vec![Float(-0.0)], Float(0.0)),
        (Native::Ceil, 0, vec![Float(-0.5)], Float(0.0)),
    ];
    for (name, index, ordered) in [(Native::FMin, 244, -3.0), (Native::FMax, 245, 4.0)] {
        for (a, b, result) in [
            (Float(-3.0), Float(4.0), Float(ordered)),
            (Float(4.0), Float(-3.0), Float(ordered)),
            (Float(-0.0), Float(0.0), Float(-0.0)),
            (Float(0.0), Float(-0.0), Float(0.0)),
            (Float(f32::NAN), nan.clone(), nan.clone()),
            (nan.clone(), Float(2.0), Float(2.0)),
            (Float(2.0), nan.clone(), nan.clone()),
        ] {
            cases.push((name, index, vec![a, b], result));
        }
    }
    for (name, fraction, positive) in [(Native::Floor, -2.0, 1.0), (Native::Ceil, -1.0, 2.0)] {
        for (input, result) in [(-1.5, fraction), (1.5, positive), (-0.0, 0.0), (2147483520.0, 2147483520.0)] {
            cases.push((name, 0, vec![Float(input)], Float(result)));
        }
        for input in [2147483648.0, 1e10, -1e10, f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            cases.push((name, 0, vec![Float(input)], invalid.clone()));
        }
    }
    check_calls("bounds-rounding", &cases);
}

#[test]
fn angles_powers_and_domains() {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let mut cases = vec![
        (Native::Atan, 190, vec![Float(1.0)], Float(FRAC_PI_4)),
        (Native::Atan2, 0, vec![Float(1.0), Float(0.0)], Float(FRAC_PI_2)),
        (Native::Atan2, 0, vec![Float(-0.0), Float(-1.0)], Float(-PI)),
        (Native::Atan2, 0, vec![Float(0.0), Float(-1.0)], Float(PI)),
        (Native::Tan, 189, vec![Float(-0.0)], Float(-0.0)),
        (Native::Tan, 189, vec![Float(FRAC_PI_4)], Float(1.0)),
        (Native::Asin, 0, vec![Float(-1.0)], Float(-FRAC_PI_2)),
        (Native::Acos, 0, vec![Float(-1.0)], Float(PI)),
        (Native::Exp, 191, vec![Float(0.0)], Float(1.0)),
        (Native::Exp, 191, vec![Float(100.0)], Float(f32::INFINITY)),
        (Native::Loge, 192, vec![Float(0.0)], Float(f32::NEG_INFINITY)),
        (Native::Log10, 0, vec![Float(1000.0)], Float(3.0)),
        (Native::Log10, 0, vec![Float(0.0)], Float(f32::NEG_INFINITY)),
        (Native::MultiplyMultiply_FloatFloat, 170, vec![Float(-2.0), Float(3.0)], Float(-8.0)),
        (Native::Square, 194, vec![Float(-0.0)], Float(0.0)),
        (Native::Square, 194, vec![Float(-3.5)], Float(12.25)),
        (Native::Square, 194, vec![Float(f32::MAX)], Float(f32::INFINITY)),
        (Native::Sqrt, 193, vec![Float(-0.0)], Float(-0.0)),
        (Native::Sqrt, 193, vec![Float(6.25)], Float(2.5)),
    ];
    for (name, index, numerator, bits) in [
        (Native::Sin, 187, 711, 0x3f23_cedd), (Native::Cos, 188, 715, 0x3f44_16d6),
        (Native::Log10, 0, 718, 0xbe1d_e02f), (Native::Loge, 192, 457, 0xbf4e_89af),
        (Native::Asin, 0, 243, 0x3e75_572b), (Native::Acos, 0, 568, 0x3f7b_995f),
    ] {
        cases.push((name, index, vec![Float(numerator as f32 / 1024.0)], Float(f32::from_bits(bits))));
    }
    for (name, index, input) in [(Native::Asin, 0, -2.0), (Native::Acos, 0, 2.0), (Native::Loge, 192, -1.0), (Native::Log10, 0, -1.0), (Native::Sqrt, 193, -1.0)] {
        cases.push((name, index, vec![Float(input)], Float(f32::NAN)));
    }
    check_calls("angles-domains", &cases);
}

#[test]
fn interpolation_and_rotations() {
    check_calls("native-interpolation", &[
        (Native::Lerp, 247, vec![Float(1.5), Float(4.0), Float(8.0)], Float(10.0)),
        (Native::Smerp, 248, vec![Float(0.25), Float(1.0), Float(33.0)], Float(6.0)),
        (Native::Smerp, 248, vec![Float(2.0), Float(1.0), Float(2.0)], Float(-3.0)),
        (Native::VLerp, 0, vec![vector(0.0, 0.0, 0.0), vector(2.0, 4.0, -6.0), Float(-0.5)], vector(-1.0, -2.0, 3.0)),
        (Native::RLerp, 0, vec![rot(i32::MAX, i32::MIN, 65535), rot(i32::MIN + 2, i32::MAX - 2, 0), Float(0.5)], rot(i32::MIN, i32::MAX, 32768)),
        (Native::Normalize, 0, vec![rot(32768, 65535, -65537)], rot(-32768, -1, -1)),
        (Native::OrthoRotation, 0, vec![vector(1.0, 0.0003, 0.0), vector(0.0, 1.0, 0.0), vector(1.0, 0.0, 1.0)], rot(0, 3, 0)),
        (Native::VSize, 225, vec![vector(3.0, 4.0, 0.0)], Float(5.0)),
        (Native::Normal, 226, vec![vector(0.0, -2.0, 0.0)], vector(0.0, -1.0, 0.0)),
        (Native::Normal, 226, vec![vector(0.00005, 0.0, 0.0)], vector(0.0, 0.0, 0.0)),
        (Native::MirrorVectorByNormal, 300, vec![vector(3.0, -4.0, 2.0), vector(2.0, 0.0, 0.0)], vector(-3.0, -4.0, 2.0)),
    ]);
}

#[test]
fn scalar_spring_defaults_and_descending_ties() {
    check_calls("scalar-spring", &[
        (Native::FloatSpringInterp, 0, vec![Float(8.0), Float(0.0), Float(1.0 / 64.0), Float(0.0)], Float(4.0)),
        (Native::FloatSpringInterp, 0, vec![Float(8.0), Float(0.0), Float(1.0 / 64.0)], Float(4.0)),
        (Native::FloatSpringInterp, 0, vec![Float(-0.0), Float(1.0), Float(1.0), Float(1.0)], Float(-0.0)),
        (Native::FloatSpringInterp, 0, vec![Float(8.0), Float(1.0), Float(1.0), Float(2.0)], Float(8.0)),
        (Native::FloatSpringInterp, 0, vec![Float(1.0), Float(2.0), Float(f32::NAN)], Float(f32::NAN)),
        (Native::FloatSpringInterp, 0, vec![Float(2.0), Float(1.0), Float(f32::NAN)], Float(2.0)),
    ]);
}

#[test]
fn vector_spring_compares_each_axis_strictly() {
    let dest = vector(8.0, -8.0, 4.0);
    let current = vector(0.0, 0.0, 4.0);
    check_calls("vector-spring", &[
        (Native::VectorSpringInterp, 0, vec![dest.clone(), current.clone(), Float(1.0 / 64.0), Float(0.0)], vector(4.0, -4.0, 4.0)),
        (Native::VectorSpringInterp, 0, vec![dest.clone(), current.clone(), Float(1.0 / 64.0)], vector(4.0, -4.0, 4.0)),
        (Native::VectorSpringInterp, 0, vec![dest.clone(), current.clone(), Float(1.0), Float(2.0)], dest.clone()),
        (Native::VectorSpringInterp, 0, vec![vector(-0.0, -0.0, -0.0), vector(1.0, -1.0, 0.0), Float(1.0), Float(1.0)], vector(0.0, 0.0, 0.0)),
        (Native::VectorSpringInterp, 0, vec![dest.clone(), current, Float(f32::NAN)], dest),
    ]);
}

#[test]
fn random_results_and_following_draws() {
    let direction = |bits: [u32; 3]| Value::Vector(bits.map(f32::from_bits).into());
    let cases = [
        (1, &(Native::Rand, 167, vec![Int(i32::MIN)], Int(0)), 41),
        (1, &(Native::Rand, 167, vec![Int(0)], Int(0)), 41),
        (1, &(Native::Rand, 167, vec![Int(1)], Int(0)), 18467),
        (1, &(Native::Rand, 167, vec![Int(10)], Int(1)), 18467),
        (30091, &(Native::Rand, 167, vec![Int(i32::MAX)], Int(32767)), 17856),
        (20057, &(Native::FRand, 195, vec![], Float(0.0)), 7834),
        (30091, &(Native::FRand, 195, vec![], Float(1.0)), 17856),
        (1, &(Native::FRand, 195, vec![], Float(f32::from_bits(0x3aa4_0148))), 18467),
        (1, &(Native::RotRand, 320, vec![], rot(36934, 82, 0)), 6334),
        (1, &(Native::RotRand, 320, vec![Bool(false)], rot(36934, 82, 0)), 6334),
        (1, &(Native::RotRand, 320, vec![Bool(true)], rot(36934, 82, 12668)), 26500),
        (30091, &(Native::RotRand, 320, vec![], rot(35712, 65534, 0)), 12981),
        (4778, &(Native::VRand, 252, vec![], direction([0xbf2d_1368, 0xbe5a_a579, 0xbf34_88f4])), 26806),
        (1, &(Native::VRand, 252, vec![], direction([0x3f76_5433, 0x3e87_a64a, 0xbd80_7771])), 11478),
        (86, &(Native::VRand, 252, vec![], direction([0xbf7d_d5c7, 0xbde4_3ac1, 0x3d88_3461])), 7498),
        (60, &(Native::VRand, 252, vec![], direction([0x3f75_452e, 0x3e87_4432, 0x3de2_e093])), 22176),
    ];
    check_seeded("random-sequence", cases.into_iter());
}

#[test]
fn curves_use_the_first_matching_segment_and_divide_before_scaling() {
    use Value::{Array, Struct};
    let mut cases = Vec::new();
    let mut curve = |points: &[(f32, f32)], samples: &[(f32, f32)]| {
        let data = points.iter().map(|&(x, y)| Struct(vec![Float(x), Float(y)])).collect();
        let value = Struct(vec![Array(data)]);
        for &(x, expected) in samples {
            cases.push((Native::InterpCurveEval, 0, vec![value.clone(), Float(x)], Float(expected)));
        }
    };
    curve(&[], &[(1.0, 0.0)]);
    curve(&[(0.0, 5.0)], &[(0.0, 0.0)]);
    curve(&[(0.0, 5.0), (1.0, 10.0), (3.0, 30.0)], &[
        (-1.0, 0.0), (0.0, 5.0), (1.0, 10.0), (2.0, 20.0), (3.0, 30.0), (9.0, 0.0), (f32::NAN, 0.0),
    ]);
    curve(&[(0.0, 0.0), (3.0, 5.0)], &[(1.0, f32::from_bits(0x3fd5_5556))]);
    curve(&[(0.0, 0.0), (1.0, 2.0), (1.0, 10.0), (3.0, 30.0)], &[(1.0, 2.0), (2.0, 20.0)]);
    curve(&[(0.0, 0.0), (2.0, 8.0), (1.0, 1.0), (3.0, 3.0)], &[(1.5, 6.0)]);
    curve(&[(0.0, 0.0), (2.0, 8.0), (f32::NAN, 4.0)], &[(1.0, 4.0)]);
    check_calls("curve-eval", &cases);
}

#[test]
fn desktop_platform_answers_use_the_windows_profile() {
    check_calls("desktop-profile", &[
        (Native::PlatformIsWindows, 0, vec![], Bool(true)),
        (Native::PlatformIsUnix, 0, vec![], Bool(false)),
        (Native::PlatformIsMacOS, 0, vec![], Bool(false)),
        (Native::PlatformIsSteamDeck, 0, vec![], Bool(false)),
        (Native::GetBuildDate, 0, vec![], text("Apr 17 2023 17:33:07")),
    ]);
}
