use std::sync::Arc;

use p2_math::Vector;
use p2_package::Loader;
use p2_test_package::{PropertyType as Ty, Script, token::Token};

use super::{BEGIN, CONTROLLER, ENTER, EXIT, PACKAGE, PAWN, TRACE, handler, load, package, record};
use crate::classes::{Actor, Controller, Pawn};
use crate::enums::ENetRole;
use crate::{FunctionProfiling, NameId, ObjectId, Value, Vm};

const TRACK: &str = "Tracking";
const SEARCH: &str = "Searching";
const LOST: &str = "EnemyNotVisible";
const ALERT: &str = "MonitoredPawnAlert";
const MOVER: &str = "Mover";
const FREEZE: &str = "Freeze";
const STEP: f32 = 0.03125;

fn sight_fixture(tag: &str) -> (Vm<Arc<Loader>>, ObjectId, ObjectId, ObjectId) {
    let (mut p, base, history) = package();
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let actor = p.class("Actor", None);
    p.property(actor, "Location", Ty::Struct(vector), 0);
    let body = p.class(PAWN, Some(actor));
    p.property(body, "BaseEyeHeight", Ty::Float, 0);
    let door = p.class(MOVER, Some(actor));
    for flag in ["bCollideActors", "bBlockZeroExtentTraces"] {
        p.property(door, flag, Ty::Bool, 0);
    }
    for field in ["CollisionRadius", "CollisionHeight"] {
        p.property(door, field, Ty::Float, 0);
    }
    let bot = p.class(CONTROLLER, Some(base));
    for field in [PAWN, "Enemy", "MonitoredPawn"] {
        p.property(bot, field, Ty::Object, 0);
    }
    for field in ["LastSeeingPos", "LastSeenPos"] {
        p.property(bot, field, Ty::Struct(vector), 0);
    }
    p.property(bot, "bEnemyInfoValid", Ty::Bool, 0);
    p.property(bot, "Role", Ty::Byte, 0);
    let freeze = p.property(bot, FREEZE, Ty::Bool, 0);
    let stasis = p.property(bot, "bStasis", Ty::Bool, 0);
    let counter = p.property(bot, "SightCounter", Ty::Float, 0);
    let tracking = p.state(bot, TRACK);
    let searching = p.state(bot, SEARCH);
    let search = p.name(SEARCH);
    let begin = p.name(BEGIN);
    let start = record(Script::new(), history, 1)
        .token(Token::LetBool).token(Token::InstanceVariable).object(stasis)
        .token(Token::InstanceVariable).object(freeze).byte(0x61).byte(0)
        .token(Token::FloatConst).int(1.0_f32.to_bits() as i32).token(Token::EndFunctionParms);
    p.script(tracking, record(start, history, 9).token(Token::Stop).label_table(&[(begin, 0)]));
    let lost = record(Script::new(), history, 2).token(Token::Let).token(Token::InstanceVariable).object(counter)
        .token(Token::FloatConst).int(0.5_f32.to_bits() as i32)
        .byte(113).token(Token::NameConst).object(search as i32).token(Token::EndFunctionParms);
    handler(&mut p, tracking, LOST, lost);
    handler(&mut p, tracking, EXIT, record(Script::new(), history, 3));
    handler(&mut p, searching, ENTER, record(Script::new(), history, 4));
    p.script(searching, record(Script::new(), history, 6).token(Token::Stop).label_table(&[(begin, 0)]));
    for (state, digit) in [(tracking, 7), (searching, 5)] {
        let alert = p.function(state, ALERT, 0);
        p.script(alert, record(Script::new(), history, digit).token(Token::Return).token(Token::Nothing));
    }

    let mut vm = load(&p, tag);
    let [bot, pawn, door] = [CONTROLLER, PAWN, MOVER].map(|name| vm.find_class(PACKAGE, name).unwrap());
    let [owner, viewer, enemy, wall] = [bot, pawn, pawn, door].map(|class| vm.new_object(class, None));
    for flag in [Actor::bCollideActors, Actor::bBlockZeroExtentTraces] {
        assert!(vm.store.set(wall, flag, Value::Bool(true)));
    }
    assert!(vm.store.set(wall, Actor::CollisionRadius, Value::Float(8.0)));
    assert!(vm.store.set(wall, Actor::CollisionHeight, Value::Float(8.0)));
    vm.relocate(wall);
    vm.store.set_vector(viewer, Actor::Location, Vector::new(-64.0, 0.0, 0.0));
    vm.store.set_vector(enemy, Actor::Location, Vector::new(64.0, 0.0, 0.0));
    assert!(vm.store.set(owner, Controller::Pawn, Value::Object(Some(viewer))));
    assert!(vm.store.set(owner, Controller::Enemy, Value::Object(Some(enemy))));
    assert!(vm.store.set(owner, Actor::Role, Value::Byte(ENetRole::Authority as u8)));
    assert!(vm.store.set(owner, Controller::SightCounter, Value::Float(-STEP)));
    assert!(!vm.line_of_sight_to(owner, enemy, crate::senses::SightCheck::Full));
    vm.init_execution(owner);
    let tracking = vm.intern(TRACK);
    vm.goto_state(owner, tracking, NameId::NONE).unwrap();
    (vm, owner, viewer, enemy)
}

#[test]
fn sight_loss_redirects_before_monitoring_and_replaces_the_wait() {
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        for role in [ENetRole::Authority, ENetRole::SimulatedProxy, ENetRole::AutonomousProxy] {
            let (mut vm, owner, _, enemy) = sight_fixture("sight-loss");
            vm.profile_functions(mode);
            assert!(vm.store.set(owner, Actor::Role, Value::Byte(role as u8)));
            assert!(vm.store.set(owner, Controller::MonitoredPawn, Value::Object(Some(enemy))));
            vm.tick_actor(owner, STEP).unwrap();
            let counter = |vm: &Vm<Arc<Loader>>| vm.store.get(owner, Controller::SightCounter);
            if role != ENetRole::Authority {
                assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(17)), "{role:?}");
                assert_eq!(counter(&vm), Some(Value::Float(-STEP)));
                continue;
            }
            assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(12345)));
            assert_eq!(counter(&vm), Some(Value::Float(0.5 + 0.1 - STEP)));
            assert!(vm.script.states.of(owner).unwrap().sleep.is_none());
            assert!(vm.store.set(owner, Controller::MonitoredPawn, Value::Object(None)));
            assert!(vm.store.set(owner, Controller::SightCounter, Value::Float(-STEP)));
            vm.tick_actor(owner, STEP).unwrap();
            assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(123456)));
            assert_eq!(counter(&vm), Some(Value::Float(0.2 - STEP - STEP)));
            vm.tick_actor(owner, 2.0).unwrap();
            assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(123456)));
        }
    }
}

#[test]
fn sight_and_monitoring_finish_the_tick_that_enters_stasis() {
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        let (mut vm, owner, _, enemy) = sight_fixture("sight-stasis");
        vm.profile_functions(mode);
        assert!(vm.store.set(owner, FREEZE, Value::Bool(true)));
        assert!(vm.store.set(owner, Controller::MonitoredPawn, Value::Object(Some(enemy))));
        vm.tick_actor(owner, STEP).unwrap();
        assert_eq!(vm.store.get(owner, Actor::bStasis), Some(Value::Bool(true)));
        assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(12345)));
        vm.tick_actor(owner, STEP).unwrap();
        assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(12345)));
        assert_eq!(vm.store.get(owner, Controller::SightCounter), Some(Value::Float(0.5 + 0.1 - STEP)));
    }
}

#[test]
fn sight_at_zero_waits_one_tick_then_checks_the_enemy_eyes_over_cover() {
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        let (mut vm, owner, viewer, enemy) = sight_fixture("sight-cover");
        vm.profile_functions(mode);
        assert!(vm.store.set(owner, Controller::SightCounter, Value::Float(0.0)));
        vm.tick_actor(owner, STEP).unwrap();
        assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(1)));
        assert_eq!(vm.store.get(owner, Controller::SightCounter), Some(Value::Float(-STEP)));
        assert!(vm.store.set(enemy, Pawn::BaseEyeHeight, Value::Float(32.0)));
        vm.tick_actor(owner, STEP).unwrap();
        assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(1)));
        assert_eq!(vm.store.get(owner, Controller::SightCounter), Some(Value::Float(0.1 - STEP - STEP)));
        assert_eq!(vm.store.get(owner, Controller::bEnemyInfoValid), Some(Value::Bool(true)));
        assert_eq!(vm.store.vector(owner, Controller::LastSeeingPos), vm.store.vector(viewer, Actor::Location));
        assert_eq!(vm.store.vector(owner, Controller::LastSeenPos), vm.store.vector(enemy, Actor::Location));
    }
}
