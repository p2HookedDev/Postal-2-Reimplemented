use std::sync::Arc;

use p2_math::Vector;
use p2_package::Loader;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use crate::classes::{Actor, Controller, LevelInfo, NavigationPoint, Pawn, PlayerController};
use crate::enums::ENetMode;
use crate::states::{Event, probe_bit};
use crate::{ObjectId, Value::{Bool, Byte, Float, Object}, Vm};

const HEAR_NOISE: &str = "HearNoise";
const MAKE_NOISE: &str = "MakeNoise";
const OTHER: &str = "Other";
const PACKAGE: &str = "Fixture";
const CONTROLLER: &str = "Controller";
const PLAYER: &str = "PlayerController";
const PAWN: &str = "Pawn";
const NAVIGATION_POINT: &str = "NavigationPoint";
const ADD: &str = "AddController";
const REMOVE: &str = "RemoveController";
const CAN_SEE: &str = "CheckVision";
const LOS: &str = "CheckSightLine";
const SEEN: &str = "Seen";
const HEARD: &str = "Heard";
const HEARD_AT: &str = "HeardAt";
const HEARD_PARAMETERS: &str = "HeardParameters";
const AI_HEAR_SOUND: &str = "AIHearSound";
const PLAY_SOUND: &str = "PlaySound";
type TestVm = Vm<Arc<Loader>>;

fn observer_fixture(tag: &str) -> TestVm {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let region = p.struct_type("PointRegion");
    for (name, ty) in [("Zone", Ty::Object), ("iLeaf", Ty::Int), ("ZoneNumber", Ty::Byte)] {
        p.property(region, name, ty, 0);
    }
    let actor = p.class("Actor", None);
    p.property(actor, Actor::Region.declared().name, Ty::Struct(region), 0);
    p.property(actor, Actor::Level.declared().name, Ty::Object, 0);
    p.property(actor, Actor::Tag.declared().name, Ty::Name, 0);
    p.property(actor, Actor::Location.declared().name, Ty::Struct(vector), 0);
    for field in [Actor::LastRenderTime, Actor::CollisionRadius] {
        p.property(actor, field.declared().name, Ty::Float, 0);
    }
    for field in [Actor::Owner, Actor::Instigator] {
        p.property(actor, field.declared().name, Ty::Object, 0);
    }
    let level = p.class("LevelInfo", Some(actor));
    p.object(level, "MapLevel");
    for field in [LevelInfo::ControllerList, LevelInfo::NavigationPointList] {
        p.property(level, field.declared().name, Ty::Object, 0);
    }
    p.property(level, LevelInfo::bBegunPlay.declared().name, Ty::Bool, 0);
    p.property(level, LevelInfo::TimeSeconds.declared().name, Ty::Float, 0);
    p.property(level, LevelInfo::NetMode.declared().name, Ty::Byte, 0);
    let point = p.class(NAVIGATION_POINT, Some(actor));
    p.property(point, NavigationPoint::nextNavigationPoint.declared().name, Ty::Object, 0);
    p.property(point, NavigationPoint::bPropagatesSound.declared().name, Ty::Bool, 0);
    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, Pawn::Visibility.declared().name, Ty::Byte, 0);
    for field in [Pawn::SightRadius, Pawn::PeripheralVision, Pawn::HearingThreshold, Pawn::Alertness] {
        p.property(pawn, field.declared().name, Ty::Float, 0);
    }
    p.property(pawn, Pawn::Controller.declared().name, Ty::Object, 0);
    p.property(pawn, Pawn::SoundDampening.declared().name, Ty::Float, 0);
    for flag in [Pawn::bLOSHearing, Pawn::bSameZoneHearing, Pawn::bAdjacentZoneHearing, Pawn::bMuffledHearing, Pawn::bAroundCornerHearing] {
        p.property(pawn, flag.declared().name, Ty::Bool, 0);
    }
    for (spot, time, loud) in super::NOISE_SLOTS {
        p.property(pawn, spot.declared().name, Ty::Struct(vector), 0);
        p.property(pawn, time.declared().name, Ty::Float, 0);
        p.property(pawn, loud.declared().name, Ty::Float, 0);
    }
    let controller = p.class(CONTROLLER, Some(actor));
    for field in [Controller::nextController, Controller::Pawn, Controller::Enemy] {
        p.property(controller, field.declared().name, Ty::Object, 0);
    }
    for field in [Controller::Stimulus, Controller::LastSeenTime] {
        p.property(controller, field.declared().name, Ty::Float, 0);
    }
    for field in [Controller::bLOSflag, Controller::bEnemyInfoValid] {
        p.property(controller, field.declared().name, Ty::Bool, 0);
    }
    p.property(controller, Controller::bIsPlayer.declared().name, Ty::Bool, 0);
    let player = p.class(PLAYER, Some(controller));
    p.property(player, PlayerController::ViewTarget.declared().name, Ty::Object, 0);
    p.property(player, PlayerController::bBehindView.declared().name, Ty::Bool, 0);
    for (name, index, event) in [(ADD, 529, "PreBeginPlay"), (REMOVE, 530, "Destroyed")] {
        p.native_function(controller, name, index);
        if let Some(bit) = probe_bit(event) {
            p.probe(controller, bit);
            p.probe(player, bit);
        }
        let handler = p.function(controller, event, FUNC_EVENT);
        p.script(handler, Script::new().native(index).token(Token::EndFunctionParms).return_void());
    }
    for (owner, name, index, caller) in [
        (controller, "CanSee", 533, CAN_SEE),
        (controller, "LineOfSightTo", 514, LOS),
        (actor, "PlayerCanSeeMe", 532, SEEN),
    ] {
        let native = p.native_function(owner, name, index);
        let wrapper = p.function(owner, caller, 0);
        let mut code = Script::new().token(Token::Return).native(index);
        if owner == controller {
            p.property(native, OTHER, Ty::Object, CPF_PARM);
            let other = p.property(wrapper, OTHER, Ty::Object, CPF_PARM);
            code = code.token(Token::LocalVariable).object(other);
        }
        for f in [native, wrapper] {
            p.property(f, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
        }
        p.script(wrapper, code.token(Token::EndFunctionParms));
    }
    let heard = p.property(controller, HEARD, Ty::Float, 0);
    let unlink = p.property(controller, "RemoveOnHearing", Ty::Object, 0);
    let event = p.function(controller, HEAR_NOISE, FUNC_EVENT);
    p.probe(controller, probe_bit(HEAR_NOISE).unwrap());
    let volume = p.property(event, "Loudness", Ty::Float, CPF_PARM);
    p.property(event, "NoiseMaker", Ty::Object, CPF_PARM);
    let record = || Script::new().token(Token::Let).token(Token::InstanceVariable).object(heard);
    let remove = |s: Script| s.token(Token::Context).token(Token::InstanceVariable).object(unlink)
        .word(3).byte(0).native(530).token(Token::EndFunctionParms).return_void();
    p.script(event, remove(record().token(Token::LocalVariable).object(volume)));
    let heard_at = p.property(controller, HEARD_AT, Ty::Struct(vector), 0);
    let heard_parameters = p.property(controller, HEARD_PARAMETERS, Ty::Struct(vector), 0);
    let ai_hear = p.function(controller, AI_HEAR_SOUND, FUNC_EVENT);
    p.probe(controller, probe_bit(AI_HEAR_SOUND).unwrap());
    for (name, ty) in [("Maker", Ty::Object), ("Id", Ty::Int), ("S", Ty::Object)] {
        p.property(ai_hear, name, ty, CPF_PARM);
    }
    let at = p.property(ai_hear, "Location", Ty::Struct(vector), CPF_PARM);
    let parameters = p.property(ai_hear, "Parameters", Ty::Struct(vector), CPF_PARM);
    p.property(ai_hear, "Attenuate", Ty::Bool, CPF_PARM);
    p.script(ai_hear, Script::new().token(Token::Let).token(Token::InstanceVariable).object(heard_at)
        .token(Token::LocalVariable).object(at)
        .token(Token::Let).token(Token::InstanceVariable).object(heard_parameters)
        .token(Token::LocalVariable).object(parameters).return_void());
    let sound = p.function(player, "ClientHearSound", FUNC_EVENT);
    for (name, ty) in [("Source", Ty::Object), ("Id", Ty::Int), ("S", Ty::Object), ("Location", Ty::Struct(vector)),
        ("Parameters", Ty::Struct(vector)), ("Attenuate", Ty::Bool), ("AllowPause", Ty::Bool), ("Priority", Ty::Bool)] {
        p.property(sound, name, ty, CPF_PARM);
    }
    p.script(sound, remove(record().token(Token::FloatConst).int(1.0_f32.to_bits() as i32)));
    let mut vm = crate::save::callbacks::save_fixture(p, tag);
    assert!(vm.store.set(vm.level().unwrap(), LevelInfo::bBegunPlay, Bool(true)));
    vm
}

fn controllers(vm: &mut TestVm) -> Vec<ObjectId> {
    let mut list = Vec::new();
    vm.visit_controllers(|_, id| {
        list.push(id);
        Ok(())
    }).unwrap();
    list
}

fn spawn(vm: &mut TestVm, name: &str) -> ObjectId {
    let class = vm.find_class(PACKAGE, name).unwrap();
    let id = vm.new_object(class, None);
    assert!(vm.store.set(id, Actor::Level, Object(vm.level())));
    vm.event(id, Event::PreBeginPlay, []).unwrap();
    id
}

#[test]
fn controller_list_preserves_the_removed_link_and_never_chains_a_controller_twice() {
    let mut vm = observer_fixture("controller-list");
    let level = vm.level().unwrap();
    let [a, b, c] = std::array::from_fn(|_| spawn(&mut vm, CONTROLLER));
    assert_eq!(controllers(&mut vm), [c, b, a]);
    vm.event(b, Event::Destroyed, []).unwrap();
    assert_eq!(controllers(&mut vm), [c, a]);
    assert_eq!(vm.store.get(b, Controller::nextController), Some(Object(Some(a))));
    assert_eq!(vm.call_native(REMOVE, Some(b), &mut []).unwrap(), None);
    assert_eq!(controllers(&mut vm), [c, a]);

    for id in [b, a, a] {
        assert_eq!(vm.call_native(ADD, Some(id), &mut []).unwrap(), None);
    }
    assert_eq!(controllers(&mut vm), [a, b, c]);
    assert_eq!(vm.store.get(c, Controller::nextController), Some(Object(None)));
    vm.event(a, Event::Destroyed, []).unwrap();
    assert_eq!(vm.store.get(a, Controller::nextController), Some(Object(Some(b))));
    vm.event(c, Event::Destroyed, []).unwrap();
    assert_eq!(controllers(&mut vm), [b]);
    vm.event(b, Event::Destroyed, []).unwrap();
    assert_eq!(vm.store.get(level, LevelInfo::ControllerList), Some(Object(None)));
}

#[test]
fn can_see_applies_perception_to_strangers_and_refreshes_enemy_information() {
    let mut vm = observer_fixture("controller-sight");
    let id = spawn(&mut vm, CONTROLLER);
    let [viewer, target] = std::array::from_fn(|_| spawn(&mut vm, PAWN));
    let class = vm.find_class(PACKAGE, CONTROLLER).unwrap();
    let [vision, line] = [CAN_SEE, LOS].map(|name| vm.find_function(class, name).unwrap().unwrap());
    let check = |vm: &mut TestVm, f, other| vm.call(f, Some(id), class, [Object(other)]).unwrap();
    assert!(vm.store.set(vm.level().unwrap(), LevelInfo::TimeSeconds, Float(12.5)));
    assert!(vm.store.set(viewer, Pawn::SightRadius, Float(256.0)));
    assert!(vm.store.set(viewer, Pawn::PeripheralVision, Float(0.5)));
    assert!(vm.store.set(target, Pawn::Visibility, Byte(64)));
    assert!(vm.store.set(id, Controller::Stimulus, Float(0.25)));
    assert_eq!(check(&mut vm, &vision, Some(target)), Some(Bool(false)));
    assert!(vm.store.set(id, Controller::Pawn, Object(Some(viewer))));
    assert_eq!(check(&mut vm, &line, None), Some(Bool(false)));
    assert_eq!(check(&mut vm, &vision, None), Some(Bool(false)));
    for (x, visible, flag, stimulus) in [
        (129.0, false, true, 0.25),
        (-128.0, false, false, -1.0),
        (128.0, true, true, 1.0),
        (-512.0, false, false, 1.0),
    ] {
        vm.store.set_vector(target, Actor::Location, Vector::new(x, 0.0, 0.0));
        assert_eq!(check(&mut vm, &line, Some(target)), Some(Bool(true)));
        assert_eq!(check(&mut vm, &vision, Some(target)), Some(Bool(visible)));
        assert_eq!(vm.store.get(id, Controller::bLOSflag), Some(Bool(flag)));
        assert_eq!(vm.store.get(id, Controller::Stimulus), Some(Float(stimulus)));
        assert_eq!(vm.store.get(id, Controller::bEnemyInfoValid), Some(Bool(false)));
    }
    assert!(vm.store.set(id, Controller::Enemy, Object(Some(target))));
    assert_eq!(check(&mut vm, &vision, Some(target)), Some(Bool(true)));
    assert_eq!(vm.store.get(id, Controller::bLOSflag), Some(Bool(false)));
    assert_eq!(vm.store.get(id, Controller::bEnemyInfoValid), Some(Bool(true)));
    assert_eq!(vm.store.get(id, Controller::LastSeenTime), Some(Float(12.5)));
}

#[test]
fn player_visibility_uses_render_age_locally_and_the_controller_list_on_servers() {
    let mut vm = observer_fixture("player-visibility");
    let level = vm.level().unwrap();
    let actor = spawn(&mut vm, PAWN);
    let class = vm.find_class(PACKAGE, PAWN).unwrap();
    let query = vm.find_function(class, SEEN).unwrap().unwrap();
    let visible = |vm: &mut TestVm| vm.call(&query, Some(actor), class, []).unwrap();
    vm.advance_level_time(1.0);
    for mode in [ENetMode::Standalone, ENetMode::Client] {
        assert!(vm.store.set(level, LevelInfo::NetMode, Byte(mode as u8)));
        for (rendered, recent) in [(0.0, false), (f32::EPSILON / 8.0, true), (1.0, true)] {
            assert!(vm.store.set(actor, Actor::LastRenderTime, Float(rendered)));
            assert_eq!(visible(&mut vm), Some(Bool(recent)), "{mode:?} at {rendered}");
        }
    }
    let fraction = f32::EPSILON / 8.0;
    assert!(vm.store.set(actor, Actor::LastRenderTime, Float(fraction)));
    vm.advance_level_time(fraction);
    assert_eq!(vm.level_seconds(), 1.0);
    assert_eq!(visible(&mut vm), Some(Bool(false)));
    assert!(vm.store.set(actor, Actor::LastRenderTime, Float(1.0)));
    for mode in [ENetMode::DedicatedServer, ENetMode::ListenServer] {
        assert!(vm.store.set(level, LevelInfo::NetMode, Byte(mode as u8)));
        assert_eq!(vm.net_mode(), Some(mode));
        assert_eq!(visible(&mut vm), Some(Bool(false)), "{mode:?} without players");
        let player = spawn(&mut vm, PLAYER);
        vm.store.set_vector(actor, Actor::Location, Vector::new(0.0, 100.0, 0.0));
        assert_eq!(visible(&mut vm), Some(Bool(false)));
        assert_eq!(vm.store.get(player, PlayerController::ViewTarget), Some(Object(Some(player))));
        assert!(vm.store.set(player, PlayerController::bBehindView, Bool(true)));
        assert_eq!(visible(&mut vm), Some(Bool(true)));
        vm.store.set_vector(actor, Actor::Location, Vector::new(0.0, 600.0, 0.0));
        assert_eq!(visible(&mut vm), Some(Bool(false)));
        assert!(vm.store.set(player, PlayerController::ViewTarget, Object(Some(actor))));
        assert_eq!(visible(&mut vm), Some(Bool(true)));
        vm.event(player, Event::Destroyed, []).unwrap();
        assert!(controllers(&mut vm).is_empty());
    }
}

fn noise_source(tag: &str) -> (TestVm, ObjectId) {
    let mut vm = observer_fixture(tag);
    let source = spawn(&mut vm, PAWN);
    let id = spawn(&mut vm, CONTROLLER);
    assert!(vm.store.set(source, Actor::Instigator, Object(Some(source))));
    assert!(vm.store.set(source, Pawn::Controller, Object(Some(id))));
    assert!(vm.store.set(source, Pawn::SoundDampening, Float(0.5)));
    assert!(vm.store.set(id, Controller::Pawn, Object(Some(source))));
    vm.advance_level_time(1.0);
    (vm, source)
}

fn emit(vm: &mut TestVm, source: ObjectId, volume: f32) {
    assert_eq!(vm.call_native(MAKE_NOISE, Some(source), &mut [Float(volume)]).unwrap(), None);
}

#[test]
fn noise_memory_uses_native_time_and_suppresses_near_repeats_off_client() {
    let (mut vm, source) = noise_source("noise-memory");
    let level = vm.level().unwrap();
    assert!(vm.store.set(level, LevelInfo::NetMode, Byte(ENetMode::Client as u8)));
    emit(&mut vm, source, 2.0);
    assert_eq!(vm.store.get(source, Pawn::noise1time), Some(Float(0.0)));
    assert!(vm.store.set(level, LevelInfo::NetMode, Byte(ENetMode::ListenServer as u8)));
    assert!(vm.store.set(level, LevelInfo::TimeSeconds, Float(9.0)));
    emit(&mut vm, source, 2.0);
    assert_eq!(vm.store.get(source, Pawn::noise1time), Some(Float(1.0)));
    assert_eq!(vm.store.get(source, Pawn::noise1loudness), Some(Float(1.0)));
    for (x, second) in [(49.0, 0.0), (50.0, 1.0)] {
        vm.store.set_vector(source, Actor::Location, Vector::new(x, 0.0, 0.0));
        emit(&mut vm, source, 2.0);
        assert_eq!(vm.store.get(source, Pawn::noise2time), Some(Float(second)));
    }
    vm.advance_level_time(0.2);
    emit(&mut vm, source, 1.0);
    assert_eq!(vm.store.get(source, Pawn::noise1time), Some(Float(1.2)));
    assert_eq!(vm.store.get(source, Pawn::noise1loudness), Some(Float(0.5)));
}

#[test]
fn hearing_callbacks_unlink_a_later_listener_before_its_turn() {
    for name in [MAKE_NOISE, PLAY_SOUND, "PlayOwnedSound"] {
        let (mut vm, source) = noise_source(name);
        let noise = name == MAKE_NOISE;
        let [last, skipped, first] = std::array::from_fn(|_| spawn(&mut vm, if noise { CONTROLLER } else { PLAYER }));
        for listener in [first, skipped, last] {
            let pawn = spawn(&mut vm, PAWN);
            assert!(vm.store.set(listener, Controller::Pawn, Object(Some(pawn))));
            assert!(vm.store.set(listener, Controller::bIsPlayer, Bool(!noise)));
            assert!(vm.store.set(pawn, Pawn::bLOSHearing, Bool(true)));
            assert!(vm.store.set(listener, "RemoveOnHearing", Object(Some(skipped))));
        }
        let heard = if noise {
            emit(&mut vm, source, 1.5);
            Float(0.75)
        } else {
            assert_eq!(vm.call_native(name, Some(source), &mut [Object(Some(source))]).unwrap(), None);
            Float(1.0)
        };
        assert_eq!(vm.store.get(first, HEARD), Some(heard.clone()), "{name}");
        assert!(!controllers(&mut vm).contains(&skipped));
        assert_eq!(vm.store.get(skipped, HEARD), Some(Float(0.0)), "{name}");
        assert_eq!(vm.store.get(last, HEARD), Some(heard), "{name}");
    }
}

#[path = "observers/hearing.rs"]
mod hearing;
