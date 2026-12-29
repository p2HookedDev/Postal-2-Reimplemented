use super::*;
use crate::classes::{Actor, KarmaParams};
use crate::FunctionProfiling::{Off, On};

#[test]
fn damping_reads_angular_after_storing_linear_into_the_selected_object() {
    let package = "Fixture";
    let params_class = "KarmaParams";
    let mut p = PackageBuilder::new(package);
    let actor = p.class("Actor", None);
    p.property(actor, "KParams", PropertyType::Object, 0);
    let params = p.class(params_class, None);
    let linear = p.property(params, "KLinearDamping", PropertyType::Float, 0);
    let angular = p.property(params, "KAngularDamping", PropertyType::Float, 0);
    let getter = p.native_function(actor, "KGetDampingProps", 0);
    for arg in ["LinDamp", "AngDamp"] {
        p.property(getter, arg, PropertyType::Float, CPF_PARM | CPF_OUT_PARM);
    }
    let class = p.class("Thing", Some(actor));
    let entry = "ReadDamping";
    let f = p.function(class, entry, 0);
    let dest = p.property(f, "Destination", PropertyType::Object, CPF_PARM);
    let mut code = Script::new().token(Token::FinalFunction).object(getter);
    for field in [angular, linear] {
        code = code.token(Token::Context).token(Token::LocalVariable).object(dest)
            .word(5).byte(4).token(Token::InstanceVariable).object(field);
    }
    p.script(f, code.token(Token::EndFunctionParms).token(Token::Return).token(Token::Nothing));

    let (mut vm, class, this) = fixture(p, "damping-overlap");
    let f = vm.find_function(class, entry).unwrap().unwrap();
    let params = vm.find_class(package, params_class).unwrap();
    let source = vm.new_object(params, None);
    assert!(vm.store.set(this, Actor::KParams, Object(Some(source))));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        let separate = vm.new_object(params, None);
        for (destination, expected_linear) in [(separate, 0.75), (source, 0.25)] {
            assert!(vm.store.set(source, KarmaParams::KLinearDamping, Float(0.25)));
            assert!(vm.store.set(source, KarmaParams::KAngularDamping, Float(0.75)));
            vm.call(&f, Some(this), class, [Object(Some(destination))]).unwrap();
            assert_eq!(vm.store.get(destination, KarmaParams::KAngularDamping), Some(Float(0.25)));
            assert_eq!(vm.store.get(destination, KarmaParams::KLinearDamping), Some(Float(expected_linear)));
            if destination == separate {
                assert_eq!(vm.store.get(source, KarmaParams::KLinearDamping), Some(Float(0.25)));
                assert_eq!(vm.store.get(source, KarmaParams::KAngularDamping), Some(Float(0.75)));
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
