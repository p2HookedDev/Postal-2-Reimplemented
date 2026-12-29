use super::*;
use super::engine::{trace_package, trace_target};
use crate::FunctionProfiling::{Off, On};
use crate::classes::Actor;
use crate::enums::ENetRole;
use PropertyType as Ty;

pub(super) fn damage_event(p: &mut PackageBuilder, class: i32, vector: Ty) -> (i32, [i32; 5]) {
    let event = p.function(class, "TakeDamage", p2_script::flags::FUNC_EVENT);
    let params = [("Damage", Ty::Int), ("InstigatedBy", Ty::Object), ("HitLocation", vector),
        ("Momentum", vector), ("DamageType", Ty::Object)].map(|(name, ty)| p.property(event, name, ty, CPF_PARM));
    (event, params)
}

pub(super) fn damage_recorder(p: &mut PackageBuilder, class: i32, vector: Ty, owner: i32, fields: &[i32]) -> (i32, Script) {
    let (event, _) = damage_event(p, class, vector);
    let mut code = Script::new();
    for pair in fields.windows(2) {
        code = code.token(Token::Let).context_field(owner, pair[0], 4).context_field(owner, pair[1], 4);
    }
    (event, code.token(Token::Let).context_field(owner, *fields.last().unwrap(), 4))
}

#[test]
fn radius_callbacks_see_the_class_flag_change_and_keep_unmatched_writes() {
    let (mut p, actor, class, vector) = trace_package();
    p.property(actor, "Role", Ty::Byte, 0);
    let source = "Source";
    let owner = p.property(class, source, Ty::Object, 0);
    let fields = ["Previous", "Latest", "Flag"];
    let [previous, latest, flag] = fields.map(|name| p.int_property(class, name, 0));
    let (event, code) = damage_recorder(&mut p, class, vector, owner, &[previous, latest, flag]);
    p.script(event, code.token(Token::IntConst).int(9)
        .token(Token::Return).token(Token::Nothing));

    let hurt = p.native_function(actor, "HurtRadiusEX", 0);
    let types = [Ty::Float, Ty::Float, Ty::Object, Ty::Float, vector, Ty::Bool, Ty::Float,
        Ty::Bool, Ty::Bool, Ty::Object, Ty::Object, Ty::Bool, Ty::Str, Ty::Int, Ty::Float];
    for (i, ty) in types.into_iter().enumerate() {
        let flags = match i {
            0..=4 => CPF_PARM,
            13 => CPF_PARM | CPF_OPTIONAL_PARM | CPF_OUT_PARM,
            _ => CPF_PARM | CPF_OPTIONAL_PARM,
        };
        p.property(hurt, &format!("Arg{i}"), ty, flags);
    }
    p.int_property(hurt, "ReturnValue", CPF_PARM | CPF_RETURN_PARM);
    let entry = "Blast";
    let probe = p.function(class, entry, 0);
    let radius = p.property(probe, "Radius", Ty::Float, CPF_PARM);
    let check = p.property(probe, "Check", Ty::Str, CPF_PARM);
    let mut code = Script::new().token(Token::Return).token(Token::FinalFunction).object(hurt)
        .token(Token::FloatConst).int(10.0_f32.to_bits() as i32).token(Token::LocalVariable).object(radius)
        .token(Token::NoObject).token(Token::FloatConst).int(0).token(Token::VectorConst).int(0).int(0).int(0);
    for _ in 5..12 {
        code = code.token(Token::Nothing);
    }
    p.script(probe, code.token(Token::LocalVariable).object(check)
        .token(Token::InstanceVariable).object(flag).token(Token::EndFunctionParms));

    let (mut vm, class, this) = fixture(p, "radius-outputs");
    let probe = vm.find_function(class, entry).unwrap().unwrap();
    let matching = vm.store.name(vm.store.object(this).class_name).to_owned();
    for _ in 0..2 {
        let victim = trace_target(&mut vm, class);
        assert!(vm.store.set(victim, Actor::Role, Byte(ENetRole::Authority as u8)));
        assert!(vm.store.set(victim, source, Object(Some(this))));
    }
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (reach, name, expected) in [(100.0, matching.as_str(), [0, 1, 1]), (100.0, "Other", [0, 9, 9]), (1.0, matching.as_str(), [-1, -1, 0])] {
            for (field, value) in fields.into_iter().zip([-1, -1, 7]) {
                assert!(vm.store.set(this, field, Int(value)));
            }
            assert_eq!(vm.call(&probe, Some(this), class, [Float(reach), text(name)]).unwrap(), Some(Int(0)));
            assert_eq!(fields.map(|field| vm.store.get(this, field).unwrap()), expected.map(Int), "{name} at {reach}");
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
