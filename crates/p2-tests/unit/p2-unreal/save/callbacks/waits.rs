use super::*;
use crate::classes::{Actor, Controller, LevelInfo, Pawn};
use crate::enums::EPhysics;
use p2_math::{Rotator, Vector};
use p2_script::flags::CPF_OPTIONAL_PARM;

const PAWN: &str = "Pawn";
const CONTROLLER: &str = "Controller";
const AI: &str = "AIController";
const TRAVELLING: &str = "Travelling";
const IN_LATENT: &str = "InLatentExecution";
const WAIT_FOR_LANDING: &str = "WaitForLanding";
const FALLS: &str = "Falls";
const REDIRECT: &str = "Redirect";
const RECOVER: &str = "Recover";
type TestVm = Vm<Arc<Loader>>;

fn waiting_controller(tag: &str, wait: Script) -> (TestVm, ObjectId) {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let level = p.class(LEVEL, Some(actor));
    p.object(level, "LiftLevel");
    p.property(level, CHILD, Ty::Object, 0);
    p.property(level, LevelInfo::TimeSeconds.declared().name, Ty::Float, 0);
    p.property(actor, Actor::bInterpolating.declared().name, Ty::Bool, 0);
    p.property(actor, Actor::LatentFloat.declared().name, Ty::Float, 0);
    p.native_function(actor, "FinishInterpolation", 301);
    let sleep = p.native_function(actor, "Sleep", 256);
    p.property(sleep, "Seconds", Ty::Float, CPF_PARM);
    p.post_increment(actor);
    let rotation = p.struct_type("Rotator");
    for axis in ["Pitch", "Yaw", "Roll"] {
        p.int_property(rotation, axis, 0);
    }
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, Actor::Physics.declared().name, Ty::Byte, 0);
    for angle in [Actor::Rotation, Actor::DesiredRotation, Actor::RotationRate] {
        p.property(pawn, angle.declared().name, Ty::Struct(rotation), 0);
    }
    for flag in [Actor::bRotateToDesired, Pawn::bCanStrafe] {
        p.property(pawn, flag.declared().name, Ty::Bool, 0);
    }
    p.property(pawn, Pawn::Controller.declared().name, Ty::Object, 0);
    let controller = p.class(CONTROLLER, Some(actor));
    for field in [Controller::Pawn, Controller::Enemy, Controller::Focus] {
        p.property(controller, field.declared().name, Ty::Object, 0);
    }
    p.property(controller, Controller::FocalPoint.declared().name, Ty::Struct(vector), 0);
    p.property(controller, Controller::LastSeenTime.declared().name, Ty::Float, 0);
    let ai = p.class(AI, Some(controller));
    p.native_function(ai, "WaitToSeeEnemy", 510);
    p.native_function(controller, "FinishRotation", 508);
    p.native_function(controller, WAIT_FOR_LANDING, 527);
    let phase = p.int_property(controller, PHASE, 0);
    let state = p.state(controller, "Transit");
    p.derived_state(controller, TRAVELLING, state);
    let begin = p.name("Begin");
    p.script(state, wait.native(165).token(Token::InstanceVariable).object(phase).token(Token::EndFunctionParms)
        .token(Token::Stop).label_table(&[(begin, 0)]));
    let falls = p.int_property(controller, FALLS, 0);
    let redirect = p.property(controller, REDIRECT, Ty::Bool, 0);
    let goto = p.native_function(actor, "GotoState", 113);
    for name in ["NewState", "Label"] {
        p.property(goto, name, Ty::Name, CPF_PARM | CPF_OPTIONAL_PARM);
    }
    let recover = p.state(controller, RECOVER);
    p.script(recover, Script::new().set_instance_int(phase, 7).token(Token::Stop).label_table(&[(begin, 0)]));
    let destination = p.name(RECOVER);
    let fall = p.function(controller, "LongFall", FUNC_EVENT);
    p.script(fall, Script::new().native(165).token(Token::InstanceVariable).object(falls).token(Token::EndFunctionParms)
        .token(Token::JumpIfNot).word(22).token(Token::InstanceVariable).object(redirect)
        .native(113).token(Token::NameConst).object(destination as i32).token(Token::EndFunctionParms).return_void());
    let mut vm = save_fixture(p, tag);
    let class = vm.find_class(PACKAGE, AI).unwrap();
    let original = vm.new_object(class, None);
    let state = vm.intern(TRAVELLING);
    let level = vm.level().unwrap();
    assert!(vm.store.set(level, CHILD, Object(Some(original))));
    vm.goto_state(original, state, NameId::NONE).unwrap();
    (vm, original)
}

fn restore_controller(mut vm: TestVm, original: ObjectId) -> (TestVm, ObjectId) {
    let mut restored = saved_copy(&mut vm, |loading| {
        let class = loading.find_class(PACKAGE, CONTROLLER).unwrap();
        loading.new_object(class, Some("Unrelated"));
    });
    let Some(Object(Some(id))) = restored.store.get(restored.level().unwrap(), CHILD) else { panic!() };
    assert_ne!(id, original);
    assert!(restored.finish_load().is_empty());
    (restored, id)
}

#[track_caller]
fn check_wait(vm: &mut TestVm, id: ObjectId, action: i32, count: i32) {
    assert_eq!(vm.call_native(IN_LATENT, Some(id), &mut [Int(action)]).unwrap(), Some(Value::Bool(true)));
    assert_eq!(vm.store.get(id, PHASE), Some(Int(count)));
}

#[test]
fn restored_sleep_preserves_action_and_first_poll_in_inherited_code() {
    for (seconds, resume) in [(None, 1), (Some(0.0_f32), 1), (Some(-1.0), 1), (Some(0.25), 2)] {
        let wait = seconds.map_or_else(Script::new, |s| Script::new().sleep(s));
        let (mut vm, original) = waiting_controller("save-sleep", wait);
        if seconds.is_some() {
            vm.tick(original, 0.125).unwrap();
        }
        let (mut restored, id) = restore_controller(vm, original);
        assert_eq!(restored.store.get(id, Actor::LatentFloat), Some(Value::Float(seconds.unwrap_or_default())));
        for tick in 0..=3 {
            if tick > 0 {
                restored.tick(id, 0.125).unwrap();
            }
            let action = if seconds.is_some() && tick < resume { 384 } else { 0 };
            check_wait(&mut restored, id, action, i32::from(tick >= resume));
        }
    }
}

#[test]
fn sleep_wakes_only_below_half_a_tick() {
    for (time, action) in [(0.1875_f32, 384), (0.18749999, 0), (f32::NAN, 384), (f32::from_bits(1), 0)] {
        let (mut vm, id) = waiting_controller("sleep-boundary", Script::new().sleep(time));
        vm.tick(id, 0.125).unwrap();
        vm.tick(id, if time.is_subnormal() { time } else { 0.125 }).unwrap();
        check_wait(&mut vm, id, action, i32::from(action == 0));
    }
}

#[test]
fn sleep_uses_the_timer_written_by_a_non_falling_landing_check() {
    for reload in [false, true] {
        let (mut vm, id) = waiting_controller("landing-timer", Script::new().sleep(0.0));
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.call_native(WAIT_FOR_LANDING, Some(id), &mut []).unwrap(), None);
        check_wait(&mut vm, id, 384, 0);
        let (mut vm, id) = if reload { restore_controller(vm, id) } else { (vm, id) };
        assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Value::Float(4.0)));
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Value::Float(3.875)));
        check_wait(&mut vm, id, 384, 0);
        vm.tick(id, 3.875).unwrap();
        check_wait(&mut vm, id, 0, 1);
    }
}

#[test]
fn restored_interpolation_polls_the_remapped_actor_and_resumes_once() {
    let wait = Script::new().native(301).token(Token::EndFunctionParms);
    let (mut vm, original) = waiting_controller("save-interpolation", wait);
    assert!(vm.store.set(original, Actor::bInterpolating, Value::Bool(true)));
    vm.tick(original, 0.125).unwrap();
    let (mut restored, id) = restore_controller(vm, original);
    for (tick, action, count) in [(0, 302, 0), (1, 302, 0), (2, 0, 1), (3, 0, 1)] {
        if tick == 2 {
            assert!(restored.store.set(id, Actor::bInterpolating, Value::Bool(false)));
        }
        if tick > 0 {
            restored.tick(id, 0.125).unwrap();
        }
        check_wait(&mut restored, id, action, count);
    }
}

fn restored_movement(tag: &str, native: u16, action: i32) -> (TestVm, ObjectId, ObjectId) {
    let (mut vm, id) = waiting_controller(tag, Script::new().native(native).token(Token::EndFunctionParms));
    let class = vm.find_class(PACKAGE, PAWN).unwrap();
    let pawn = vm.new_object(class, None);
    assert!(vm.store.set(id, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(pawn, Actor::DesiredRotation, Value::Rotator(Rotator::new(0, 2000, 0))));
    assert!(vm.store.set(pawn, Actor::Physics, Value::Byte(EPhysics::Falling as u8)));
    vm.tick(id, 0.125).unwrap();
    vm.tick(id, 0.125).unwrap();
    check_wait(&mut vm, id, action, 0);
    let (mut vm, id) = restore_controller(vm, id);
    let Some(Object(Some(current))) = vm.store.get(id, Controller::Pawn) else { panic!() };
    assert_ne!(current, pawn);
    check_wait(&mut vm, id, action, 0);
    vm.tick(id, 0.125).unwrap();
    check_wait(&mut vm, id, action, 0);
    (vm, id, current)
}

#[test]
fn restored_rotation_checks_current_pawn_and_yaw_on_each_poll() {
    for (yaw, current) in [(1999, 0), (2000, 65536), (63535, 0), (63536, 0), (i32::MIN, 0), (i32::MIN, 1)] {
        let (mut vm, id, pawn) = restored_movement("save-turn", 508, 509);
        assert!(vm.store.set(pawn, Actor::DesiredRotation, Value::Rotator(Rotator::new(0, yaw, 0))));
        assert!(vm.store.set(pawn, Actor::Rotation, Value::Rotator(Rotator::new(0, current, 0))));
        vm.tick(id, 0.125).unwrap();
        if (2000..=63535).contains(&yaw) {
            check_wait(&mut vm, id, 509, 0);
            assert!(vm.store.set(id, Controller::Pawn, Object(None)));
            vm.tick(id, 0.125).unwrap();
        }
        check_wait(&mut vm, id, 0, 1);
    }
}

fn turning_controller(tag: &str) -> (TestVm, ObjectId, ObjectId) {
    let (mut vm, id) = waiting_controller(tag, Script::new().native(508).token(Token::EndFunctionParms));
    let class = vm.find_class(PACKAGE, PAWN).unwrap();
    let pawn = vm.new_object(class, None);
    assert!(vm.store.set(id, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(id, Controller::FocalPoint, Value::Vector(Vector::new(0.0, 512.0, 0.0))));
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(id))));
    assert!(vm.store.set(pawn, Pawn::bCanStrafe, Value::Bool(true)));
    assert!(vm.store.set(pawn, Actor::bRotateToDesired, Value::Bool(true)));
    assert!(vm.store.set(pawn, Actor::RotationRate, Value::Rotator(Rotator::new(0, 8192, 0))));
    assert!(vm.store.set(pawn, Actor::Physics, Value::Byte(EPhysics::Flying as u8)));
    (vm, id, pawn)
}

fn turn_progress(vm: &mut TestVm, id: ObjectId, pawn: ObjectId) -> ([Rotator; 2], Option<Value>, Option<Value>) {
    let waiting = vm.call_native(IN_LATENT, Some(id), &mut [Int(509)]).unwrap();
    ([Actor::Rotation, Actor::DesiredRotation].map(|angle| vm.store.rotator_of(pawn, angle)), waiting, vm.store.get(id, PHASE))
}

#[test]
fn restored_rotation_turns_and_resumes_on_the_same_ticks_as_an_unsaved_controller() {
    const RESUMED: i32 = 16;
    const TARGET: i32 = 16383;
    for saved_after in [1, 8, 14, 15, 16] {
        let (mut control, control_id, control_pawn) = turning_controller("turn-control");
        let (mut vm, mut id, mut pawn) = turning_controller("turn-saved");
        for tick in 1..=RESUMED + 3 {
            assert!(control.tick_level(0.125).is_empty());
            assert!(vm.tick_level(0.125).is_empty());
            let expected = turn_progress(&mut control, control_id, control_pawn);
            let resumed = tick >= RESUMED;
            let yaws = [if resumed { TARGET } else { tick * 1024 }, TARGET];
            assert_eq!(expected, (yaws.map(|yaw| Rotator::new(0, yaw, 0)), Some(Value::Bool(!resumed)), Some(Int(i32::from(resumed)))), "tick {tick}");
            assert_eq!(turn_progress(&mut vm, id, pawn), expected, "saved after {saved_after}, tick {tick}");
            if tick == saved_after {
                let original = pawn;
                (vm, id) = restore_controller(vm, id);
                pawn = vm.store.read_or(id, Controller::Pawn, None).unwrap();
                assert_ne!(pawn, original);
                assert_eq!(vm.store.read_or(pawn, Pawn::Controller, None), Some(id));
                assert_eq!(turn_progress(&mut vm, id, pawn), expected, "restored after {saved_after}");
            }
        }
    }
}

#[test]
fn restored_landing_keeps_counting_without_a_pawn_and_accepts_a_replacement() {
    let (mut vm, id, _) = restored_movement("save-fall", 527, 528);
    assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Value::Float(3.75)));
    assert!(vm.store.set(id, Controller::Pawn, Object(None)));
    vm.tick(id, 0.125).unwrap();
    check_wait(&mut vm, id, 528, 0);
    assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Value::Float(3.625)));
    let class = vm.find_class(PACKAGE, PAWN).unwrap();
    let replacement = vm.new_object(class, None);
    assert!(vm.store.set(id, Controller::Pawn, Object(Some(replacement))));
    vm.tick(id, 0.125).unwrap();
    check_wait(&mut vm, id, 0, 1);
    assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Value::Float(3.625)));
}

#[test]
fn restored_landing_repeats_long_fall_below_zero_until_the_event_redirects() {
    let (mut vm, id, _) = restored_movement("save-long-fall", 527, 528);
    for (delta, left, calls) in [(3.75, 0.0, 0), (0.125, -0.125, 1), (0.125, -0.25, 2)] {
        vm.tick(id, delta).unwrap();
        check_wait(&mut vm, id, 528, 0);
        assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Value::Float(left)));
        assert_eq!(vm.store.get(id, FALLS), Some(Int(calls)));
    }
    assert!(vm.store.set(id, REDIRECT, Value::Bool(true)));
    vm.tick(id, 0.125).unwrap();
    assert_eq!(vm.store.name(vm.state_name(id)), RECOVER);
    check_wait(&mut vm, id, 0, 7);
    vm.tick(id, 0.125).unwrap();
    assert_eq!(vm.store.get(id, FALLS), Some(Int(3)));
    check_wait(&mut vm, id, 0, 7);
}

fn sight_wait(tag: &str) -> (TestVm, ObjectId, ObjectId, ObjectId) {
    let (mut vm, id) = waiting_controller(tag, Script::new().native(510).token(Token::EndFunctionParms));
    let class = vm.find_class(PACKAGE, PAWN).unwrap();
    let pawn = vm.new_object(class, None);
    let enemy = vm.new_object(class, None);
    assert!(vm.store.set(id, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(id, Controller::Enemy, Object(Some(enemy))));
    assert!(vm.store.set(id, Controller::Focus, Object(Some(pawn))));
    (vm, id, pawn, enemy)
}

#[test]
fn restored_sight_wait_uses_the_current_pawn_but_does_not_refocus() {
    let (mut vm, original, pawn, enemy) = sight_wait("save-sight");
    assert!(vm.store.set(pawn, Actor::DesiredRotation, Value::Rotator(Rotator::new(0, 2000, 0))));
    vm.tick(original, 0.125).unwrap();
    check_wait(&mut vm, original, 511, 0);
    assert_eq!(vm.store.get(original, Controller::Focus), Some(Object(Some(enemy))));
    let (mut vm, id) = restore_controller(vm, original);
    let Some(Object(Some(focus))) = vm.store.get(id, Controller::Enemy) else { panic!() };
    assert_ne!(enemy, focus);
    let class = vm.find_class(PACKAGE, PAWN).unwrap();
    let replacement = vm.new_object(class, None);
    assert!(vm.store.set(id, Controller::Enemy, Object(Some(replacement))));
    let level = vm.level().unwrap();
    for (time, action) in [(0.0, 511), (0.1_f32.next_up(), 511), (0.1, 0)] {
        assert!(vm.store.set(level, LevelInfo::TimeSeconds, Value::Float(time)));
        vm.tick(id, 0.125).unwrap();
        check_wait(&mut vm, id, action, i32::from(action == 0));
        assert_eq!(vm.store.get(id, Controller::Focus), Some(Object(Some(focus))));
        if time == 0.0 {
            let turned = vm.new_object(class, None);
            assert!(vm.store.set(id, Controller::Pawn, Object(Some(turned))));
        }
    }
}

#[test]
fn sight_wait_requires_both_references_on_entry_and_after_restore() {
    for missing in [Controller::Enemy, Controller::Pawn] {
        let (mut vm, id, pawn, _) = sight_wait("skip-sight");
        assert!(vm.store.set(id, missing, Object(None)));
        vm.tick(id, 0.125).unwrap();
        check_wait(&mut vm, id, 0, 1);
        assert_eq!(vm.store.get(id, Controller::Focus), Some(Object(Some(pawn))));

        let (mut vm, id, _, _) = sight_wait("lose-sight");
        assert!(vm.store.set(id, Controller::LastSeenTime, Value::Float(-1.0)));
        vm.tick(id, 0.125).unwrap();
        let (mut vm, id) = restore_controller(vm, id);
        vm.tick(id, 0.125).unwrap();
        check_wait(&mut vm, id, 511, 0);
        assert!(vm.store.set(id, missing, Object(None)));
        vm.tick(id, 0.125).unwrap();
        check_wait(&mut vm, id, 0, 1);
    }
}
