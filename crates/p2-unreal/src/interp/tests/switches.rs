use super::*;
use crate::FunctionProfiling::{Off, On};
use Value::Struct;

const PACKAGE: &str = "Fixture";
const CLASS: &str = "Thing";
const SELECTOR: &str = "Selector";

#[test]
fn text_cases_fold_ascii_before_nul_and_preserve_non_ascii_units() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let latin = "Latin";
    let wide = "Wide";
    for (name, literal, bytes) in [
        (latin, Token::StringConst, &[b'C', b'A', b'F', 0xe9, 0][..]),
        (wide, Token::UnicodeStringConst, &[0x3d, 0xd8, 0, 0xde, 0, 0][..]),
    ] {
        let f = p.function(class, name, 0);
        let selector = p.property(f, SELECTOR, PropertyType::Str, CPF_PARM);
        let code = Script::new().token(Token::Switch).byte(0).token(Token::LocalVariable).object(selector);
        let default = code.offset() as u16 + 4 + bytes.len() as u16 + 2;
        let mut code = code.token(Token::Case).word(default).token(literal);
        for &byte in bytes {
            code = code.byte(byte);
        }
        p.script(f, code.token(Token::Return).token(Token::IntOne)
            .token(Token::Case).word(u16::MAX).token(Token::Return).token(Token::IntZero));
    }
    let (mut vm, class, this) = fixture(p, "switch-text");
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (name, input, expected) in [
            (latin, "caf\u{e9}\0suffix", 1),
            (latin, "caf\u{c9}", 0),
            (latin, "cafe\u{301}", 0),
            (latin, "", 0),
            (wide, "\u{1f600}", 1),
            (wide, "\u{1f601}", 0),
        ] {
            let f = vm.find_function(class, name).unwrap().unwrap();
            assert_eq!(vm.call(&f, Some(this), class, [text(input)]).unwrap(), Some(Int(expected)), "{input:?}");
        }
    }
}

#[test]
fn aggregate_cases_compare_only_the_requested_little_endian_bytes() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let mut structure = |name, fields: &[&str], ty| {
        let id = p.struct_type(name);
        for &field in fields {
            p.property(id, field, ty, 0);
        }
        PropertyType::Struct(id)
    };
    let axes = ["X", "Y", "Z"];
    let v = structure("Vector", &axes, PropertyType::Float);
    let r = structure("Rotator", &["Pitch", "Yaw", "Roll"], PropertyType::Int);
    let color = structure("Color", &["B", "G", "R", "A"], PropertyType::Byte);
    let range = structure("Range", &["Min", "Max"], PropertyType::Float);
    let ranges = structure("RangeVector", &axes, range);
    let nan = f32::from_bits(0x7fc0_0001);
    let pair = |x, y| Struct(vec![Float(x), Float(y)]);
    let nested = |y, z| Struct(vec![pair(0.0, 1.0), pair(0.0, y), pair(0.0, z)]);
    let rgb = |a| Struct(vec![Byte(1), Byte(2), Byte(3), Byte(a)]);
    let cases = [
        ("VectorTail", v, 8, vector(1.0, 2.0, 3.0), vector(1.0, 2.0, 4.0), 1),
        ("VectorSign", v, 8, vector(1.0, -0.0, 3.0), vector(1.0, 0.0, 3.0), 0),
        ("VectorPrefix", v, 7, vector(1.0, -0.0, 3.0), vector(1.0, 0.0, 3.0), 1),
        ("RotationLow", r, 5, rot(3, 257, 9), rot(3, 1, 0), 1),
        ("RotationHigh", r, 6, rot(3, 257, 9), rot(3, 1, 0), 0),
        ("WithoutAlpha", color, 3, rgb(5), rgb(6), 1),
        ("WithAlpha", color, 4, rgb(5), rgb(6), 0),
        ("StructSign", range, 8, pair(1.0, -0.0), pair(1.0, 0.0), 0),
        ("StructNaN", range, 8, pair(nan, 1.0), pair(nan, 1.0), 1),
        ("NestedTail", ranges, 16, nested(1.0, 2.0), nested(1.0, 3.0), 1),
        ("NestedSign", ranges, 16, nested(-0.0, 2.0), nested(0.0, 2.0), 0),
    ];
    for &(name, ty, width, ..) in &cases {
        let f = p.function(class, name, 0);
        let selector = p.property(f, SELECTOR, ty, CPF_PARM);
        let candidate = p.property(f, "Candidate", ty, CPF_PARM);
        p.script(f, Script::new().token(Token::Switch).byte(width).token(Token::LocalVariable).object(selector)
            .token(Token::Case).word(17).token(Token::LocalVariable).object(candidate)
            .token(Token::Return).token(Token::IntOne)
            .token(Token::Case).word(u16::MAX).token(Token::Return).token(Token::IntZero));
    }
    let (mut vm, class, this) = fixture(p, "switch-aggregate");
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (name, _, _, left, right, expected) in &cases {
            let f = vm.find_function(class, name).unwrap().unwrap();
            let result = vm.call(&f, Some(this), class, [left.clone(), right.clone()]).unwrap();
            assert_eq!(result, Some(Int(*expected)), "{name}");
        }
    }
}
