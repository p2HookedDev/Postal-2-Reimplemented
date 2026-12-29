use super::*;
use super::engine::{trace_package, trace_target};
use crate::FunctionProfiling::{Off, On};
use crate::classes::Actor;
use crate::enums::ENetRole;
use PropertyType as Ty;

const ROLE: &str = "Role";
const FIRE: &str = "FireHurtRadius";
const PUDDLE: &str = "FluidPuddle";
const SOURCE: &str = "Source";
const REMOVE: &str = "RemoveLater";
const HISTORY: [&str; 4] = ["Overflow", "First", "Second", "Latest"];
const BLASTS: [&str; 2] = ["HurtRadius", "HurtRadiusEX"];

fn damage_fixture(tag: &str) -> (Vm<Arc<Loader>>, ClassId, ObjectId) {
    let (mut p, actor, class, spatial) = trace_package();
    p.property(actor, ROLE, Ty::Byte, 0);
    p.class(PUDDLE, Some(class));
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
        assert_eq!(vm.call_native(FIRE, Some(source), &mut args).unwrap(), None);
        let seen = HISTORY.map(|field| vm.store.read_or(source, field, None));
        assert_eq!(seen, [None, None, Some(high), Some(low)]);
        assert!(vm.diagnostics.missing_natives.is_empty());
        vm.store.set(high, REMOVE, Object(Some(low)));
        for field in HISTORY {
            vm.store.set(source, field, Object(None));
        }
        vm.call_native(FIRE, Some(source), &mut args).unwrap();
        assert_eq!(HISTORY.map(|field| vm.store.read_or(source, field, None)), [None, None, None, Some(high)]);
        assert!(vm.store.is_deleted(low));
    }
}

const RECEIVED: [&str; 5] = ["Amount", "Credited", "Impact", "Impulse", "TypeSeen"];

fn fire_package() -> (PackageBuilder, i32) {
    let (mut p, actor, class, spatial) = trace_package();
    p.property(actor, ROLE, Ty::Byte, 0);
    let instigator = p.property(actor, "Instigator", Ty::Object, 0);
    let source = p.property(class, SOURCE, Ty::Object, 0);
    let (event, params) = radius_outputs::damage_event(&mut p, class, spatial);
    let mut code = Script::new();
    for ((name, ty), param) in RECEIVED.into_iter().zip([Ty::Int, Ty::Object, spatial, spatial, Ty::Object]).zip(params) {
        let field = p.property(class, name, ty, 0);
        code = code.token(Token::Let).token(Token::InstanceVariable).object(field).token(Token::LocalVariable).object(param);
    }
    p.script(event, code.token(Token::Let).context_field(source, instigator, 4)
        .token(Token::SelfObject).token(Token::Return).token(Token::Nothing));
    (p, class)
}

#[test]
fn fire_damage_reads_each_instigator_after_the_previous_callback() {
    for mode in [Off, On] {
        let (mut p, base) = fire_package();
        let puddle = p.class(PUDDLE, Some(base));
        let derived = "DerivedPuddle";
        p.class(derived, Some(puddle));
        let (mut vm, class, source) = fixture(p, "fire-arguments");
        vm.profile_functions(mode);
        let start = vector(32.0, 0.0, 0.0);
        let end = vector(256.0, 0.0, 0.0);
        let low = victim(&mut vm, class, source, start.clone());
        let high = victim(&mut vm, class, source, end.clone());
        let middle = vector(144.0, 0.0, 0.0);
        let missed = victim(&mut vm, class, source, middle.clone());
        let puddle_class = vm.find_class("Fixture", derived).unwrap();
        let wet = victim(&mut vm, puddle_class, source, middle.clone());
        let outside = victim(&mut vm, puddle_class, source, vector(400.0, 0.0, 0.0));
        vm.store.set(source, Actor::Instigator, Object(Some(missed)));
        vm.store.set(source, Actor::bCollideActors, Bool(true));
        vm.store.set(source, Actor::CollisionRadius, Float(24.0));
        vm.store.set(source, Actor::CollisionHeight, Float(10.0));
        for target in [low, high, wet] {
            vm.store.set(target, RECEIVED[3], vector(1.0, 2.0, 3.0));
        }
        let damage_type = Object(Some(vm.class_object(class)));
        let mut args = [Float(7.875), Float(400.0), damage_type.clone(), start.clone(), end.clone(), Float(8.0), Float(8.0)];
        assert_eq!(vm.call_native(FIRE, Some(source), &mut args).unwrap(), None);
        for (target, credit, at) in [(high, missed, end), (wet, high, middle), (low, wet, start)] {
            let actual = RECEIVED.map(|field| vm.store.get(target, field).unwrap());
            assert_eq!(actual, [Int(7), Object(Some(credit)), at, vector(0.0, 0.0, 0.0), damage_type.clone()]);
        }
        for skipped in [source, missed, outside] {
            assert_eq!(vm.store.get(skipped, RECEIVED[0]), Some(Int(0)));
        }
        assert_eq!(vm.store.read_or(source, Actor::Instigator, None), Some(low));
    }
}

#[test]
fn fire_damage_without_a_puddle_class_keeps_radius_hits_and_applies_the_minimum() {
    let (p, _) = fire_package();
    let (mut vm, class, source) = fixture(p, "fire-missing-class");
    let middle = victim(&mut vm, class, source, vector(100.0, 0.0, 0.0));
    for amount in [0.75, -2.0, f32::INFINITY, f32::NAN] {
        vm.store.set(middle, RECEIVED[0], Int(0));
        let mut args = [Float(amount), Float(200.0), Object(None), vector(0.0, 0.0, 0.0), vector(180.0, 0.0, 0.0), Float(1.0), Float(1.0)];
        vm.call_native(FIRE, Some(source), &mut args).unwrap();
        assert_eq!(vm.store.get(middle, RECEIVED[0]), Some(Int(1)));
    }
}

#[test]
fn fire_contact_includes_radial_tangency_but_excludes_height_and_the_middle() {
    let (p, _, _, _) = trace_package();
    let (mut vm, _, source) = fixture(p, "fire-contact");
    for (x, y, z, hits) in [(0.0, 5.0, 6.99, true), (50.0, -5.0, -6.99, true), (0.0, 5.01, 0.0, false),
        (50.0, 0.0, 7.0, false), (0.0, 0.0, -7.0, false), (25.0, 0.0, 0.0, false)] {
        let mut args = [vector(0.0, 0.0, 0.0), vector(50.0, 0.0, 0.0), Float(2.0), Float(3.0), vector(x, y, z), Float(3.0), Float(4.0)];
        assert_eq!(vm.call_native("ThickLineCylinderCollide", Some(source), &mut args).unwrap(), Some(Bool(hits)));
    }
}
