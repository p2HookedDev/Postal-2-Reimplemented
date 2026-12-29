use super::*;
use crate::FunctionProfiling::{Off, On};
use crate::classes::Actor;
use PropertyType as Ty;

const PACKAGE: &str = "Fixture";
const COLLISION: &str = "KarmaParamsCollision";
const BODY: &str = "KarmaParams";
const MASS: &str = "KMass";
const FIELDS: [(&str, f32); 4] = [
    ("KFriction", -0.75),
    ("KRestitution", 1.25),
    ("KImpactThreshold", -44.0),
    (MASS, -2.0),
];
const READ: &str = "ReadParams";
const WRITE: &str = "WriteParams";
const RESULT: &str = "Result";
const TARGET: &str = "Target";
const PROBE: &str = "ProbeMass";
const SAVED: &str = "SavedMass";

fn scalar_params_package() -> PackageBuilder {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class("Actor", None);
    p.property(actor, "KParams", Ty::Object, 0);
    let class = p.class("Thing", Some(actor));
    let collision = p.class(COLLISION, None);
    let body = p.class(BODY, Some(collision));
    let read = p.function(class, READ, 0);
    let write = p.function(class, WRITE, 0);
    let target = p.property(read, TARGET, Ty::Object, CPF_PARM);
    let add = p.native_function(actor, "Add_FloatFloat", 174);
    for arg in ["A", "B"] {
        p.property(add, arg, Ty::Float, CPF_PARM);
    }
    let mut reads = Script::new();
    let mut writes = Script::new();
    for (field, value) in FIELDS {
        p.property(if field == MASS { body } else { collision }, field, Ty::Float, 0);
        let out = p.property(class, &format!("{RESULT}{field}"), Ty::Float, 0);
        let suffix = &field[1..];
        let get = p.native_function(actor, &format!("KGet{suffix}"), 0);
        p.property(get, "ReturnValue", Ty::Float, CPF_PARM | CPF_RETURN_PARM);
        if field == MASS {
            let saved = p.property(class, SAVED, Ty::Float, 0);
            let probe = p.function(class, PROBE, 0);
            let mass = |code: Script| code.token(Token::FinalFunction).object(get).token(Token::EndFunctionParms);
            let code = mass(Script::new().token(Token::Let).token(Token::InstanceVariable).object(saved));
            let code = mass(code.token(Token::Return).native(174));
            p.script(probe, code.token(Token::FloatConst).int(1.0_f32.to_bits() as i32).token(Token::EndFunctionParms));
        }
        let set = p.native_function(actor, &format!("KSet{suffix}"), 0);
        p.property(set, "Input", Ty::Float, CPF_PARM);
        reads = reads.token(Token::Let).token(Token::InstanceVariable).object(out)
            .token(Token::Context).token(Token::LocalVariable).object(target).word(6).byte(4)
            .token(Token::FinalFunction).object(get).token(Token::EndFunctionParms);
        writes = writes.token(Token::FinalFunction).object(set).token(Token::FloatConst).int(value.to_bits() as i32)
            .token(Token::EndFunctionParms);
    }
    p.script(write, writes.return_void());
    p.script(read, reads.return_void());
    p
}

#[test]
fn missing_mass_keeps_an_assignment_but_an_arithmetic_operand_starts_at_zero() {
    let (mut vm, class, caller) = fixture(scalar_params_package(), "mass-operand");
    let probe = vm.find_function(class, PROBE).unwrap().unwrap();
    assert!(vm.store.set(caller, SAVED, Float(77.0)));
    assert_eq!(vm.call(&probe, Some(caller), class, []).unwrap(), Some(Float(1.0)));
    assert_eq!(vm.store.get(caller, SAVED), Some(Float(77.0)));
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn karma_scalars_only_write_the_fields_available_on_the_parameter_class() {
    let (mut vm, class, caller) = fixture(scalar_params_package(), "karma-scalars");
    let target = vm.new_object(class, None);
    let read = vm.find_function(class, READ).unwrap().unwrap();
    let write = vm.find_function(class, WRITE).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for kind in [Some(BODY), Some(COLLISION), None] {
            let params = kind.map(|name| {
                let class = vm.find_class(PACKAGE, name).unwrap();
                vm.new_object(class, None)
            });
            assert!(vm.store.set(target, Actor::KParams, Object(params)));
            assert_eq!(vm.call(&write, Some(target), class, []).unwrap(), None);
            for (field, _) in FIELDS {
                assert!(vm.store.set(caller, format!("{RESULT}{field}").as_str(), Float(77.0)));
            }
            vm.call(&read, Some(caller), class, [Object(Some(target))]).unwrap();
            for (field, value) in FIELDS {
                let result = format!("{RESULT}{field}");
                let available = params.filter(|_| field != MASS || kind == Some(BODY));
                if let Some(params) = available {
                    assert_eq!(vm.store.get(params, field), Some(Float(value)));
                }
                let expected = available.map(|_| Float(value));
                assert_eq!(vm.store.get(caller, result.as_str()), Some(expected.clone().unwrap_or(Float(77.0))), "{kind:?} {field}");
                assert_eq!(vm.call_native(&format!("KGet{}", &field[1..]), Some(target), &mut []).unwrap(), expected);
            }
        }
        vm.call(&read, Some(caller), class, [Object(None)]).unwrap();
        for (field, _) in FIELDS {
            assert_eq!(vm.store.get(caller, format!("{RESULT}{field}").as_str()), Some(Float(0.0)));
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
