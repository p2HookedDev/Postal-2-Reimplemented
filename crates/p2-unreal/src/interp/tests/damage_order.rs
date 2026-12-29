use super::*;
use super::engine::{trace_package, trace_target};
use crate::FunctionProfiling::{Off, On};
use crate::classes::Actor;
use crate::enums::ENetRole;
use PropertyType as Ty;

const SOURCE: &str = "Source";
const REMOVE: &str = "RemoveLater";
const HISTORY: [&str; 4] = ["Overflow", "First", "Second", "Latest"];
const BLASTS: [&str; 2] = ["HurtRadius", "HurtRadiusEX"];

fn damage_fixture(tag: &str) -> (Vm<Arc<Loader>>, ClassId, ObjectId) {
    let (mut p, actor, class, spatial) = trace_package();
    p.property(actor, "Role", Ty::Byte, 0);
    let destroy = p.native_function(actor, "Destroy", 279);
    p.property(destroy, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    let source = p.property(class, SOURCE, Ty::Object, 0);
    let remove = p.property(class, REMOVE, Ty::Object, 0);
    let history = HISTORY.map(|name| p.property(class, name, Ty::Object, 0));
    let (event, code) = radius_outputs::damage_recorder(&mut p, class, spatial, source, &history);
    let mut code = code.token(Token::SelfObject);
    let end = code.offset() + 22;
    code = code.token(Token::JumpIfNot).word(end as u16)
        .token(Token::PrimitiveCast).byte(0x47).token(Token::InstanceVariable).object(remove)
        .token(Token::Context).token(Token::InstanceVariable).object(remove).word(3).byte(4)
        .byte(0x61).byte(23).token(Token::EndFunctionParms);
    assert_eq!(code.offset(), end);
    p.script(event, code.token(Token::Return).token(Token::Nothing));
    fixture(p, tag)
}

fn victim(vm: &mut Vm<Arc<Loader>>, class: ClassId, source: ObjectId, at: Value) -> ObjectId {
    let actor = trace_target(vm, class);
    assert!(vm.store.set(actor, Actor::Role, Byte(ENetRole::Authority as u8)));
    assert!(vm.store.set(actor, Actor::Location, at));
    assert!(vm.store.set(actor, SOURCE, Object(Some(source))));
    actor
}

fn damage_history(vm: &mut Vm<Arc<Loader>>, source: ObjectId, name: &str, radius: f32) -> [Option<ObjectId>; 4] {
    for field in HISTORY {
        assert!(vm.store.set(source, field, Object(None)));
    }
    let mut args = [Float(100.0), Float(radius), Object(None), Float(0.0), vector(0.0, 0.0, 0.0)];
    let result = vm.call_native(name, Some(source), &mut args).unwrap();
    assert_eq!(result, (name == BLASTS[1]).then_some(Int(0)));
    assert!(vm.diagnostics.missing_natives.is_empty());
    HISTORY.map(|field| vm.store.read_or(source, field, None))
}

#[test]
fn radius_damage_visits_later_cells_first_and_skips_a_victim_destroyed_by_an_earlier_hit() {
    for mode in [Off, On] {
        for name in BLASTS {
            let (mut vm, class, source) = damage_fixture("damage-order");
            vm.profile_functions(mode);
            let [low, high, next] = [32.0, 256.0, 224.0].map(|x| victim(&mut vm, class, source, vector(x, 0.0, 0.0)));
            assert_eq!(damage_history(&mut vm, source, name, 400.0), [None, Some(high), Some(next), Some(low)]);
            assert!(vm.store.set(high, REMOVE, Object(Some(low))));
            assert_eq!(damage_history(&mut vm, source, name, 400.0), [None, None, Some(high), Some(next)]);
            assert!(vm.store.is_deleted(low));
        }
    }
}

#[test]
fn radius_damage_compares_squared_distances_before_square_root_rounding() {
    let (mut vm, class, source) = damage_fixture("damage-boundary");
    let radius = 626.0_f32.sqrt();
    assert!(626.0 < radius * radius);
    let inside = victim(&mut vm, class, source, vector(25.0, 1.0, 0.0));
    victim(&mut vm, class, source, vector(radius, 0.0, 0.0));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for name in BLASTS {
            assert_eq!(damage_history(&mut vm, source, name, radius), [None, None, None, Some(inside)]);
        }
    }
}

#[test]
fn fire_damage_keeps_cell_order_after_filtering_by_line_endpoints() {
    for mode in [Off, On] {
        let (mut vm, class, source) = damage_fixture("fire-order");
        vm.profile_functions(mode);
        let start = vector(32.0, 0.0, 0.0);
        let end = vector(256.0, 0.0, 0.0);
        let low = victim(&mut vm, class, source, start.clone());
        victim(&mut vm, class, source, vector(144.0, 0.0, 0.0));
        let high = victim(&mut vm, class, source, end.clone());
        let mut args = [Float(10.0), Float(400.0), Object(None), start, end, Float(8.0), Float(8.0)];
        assert_eq!(vm.call_native("FireHurtRadius", Some(source), &mut args).unwrap(), None);
        let seen = HISTORY.map(|field| vm.store.read_or(source, field, None));
        assert_eq!(seen, [None, None, Some(high), Some(low)]);
        assert!(vm.diagnostics.missing_natives.is_empty());
    }
}
