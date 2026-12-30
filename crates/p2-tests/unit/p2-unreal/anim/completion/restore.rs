use super::super::{Playback, SavedReplay};
use super::*;
use crate::ai_move::LatentMove;
use crate::classes::{FPSPawn, ScriptedController};
use crate::save::callbacks::{save_fixture, saved_copy};
use crate::states::Latent;
use p2_math::Rotator;
use p2_script::flags::{CPF_OUT_PARM, CPF_TRANSIENT, FUNC_EVENT};
use Value::{Bool, Byte, Int, Name, Object, Vector};

const ACTOR: &str = "Actor";
const FAMILY: &str = "AnimalPawn";
const DERIVED: &str = "GrazingPawn";
const MOVING: &str = "ChangeAnimation";
const WAITING: &str = "PlayWaiting";
const SCRIPTED: &str = "ScriptedController";
const SCRIPTING: &str = "Scripting";
const WAIT_ACTION: &str = "WaitForSignal";
const TURNING: &str = "Turning";
const APPROACHING: &str = "Approaching";
const PLAYED: &str = "Played";
const NEXT: &str = "NextAction";
const STAGE: i32 = 2;

enum LoadScript { Movement, Action, QueuedAction, Skipped, OtherFamily }

fn movement_fixture(tag: &str, script: LoadScript) -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let actor = p.class(ACTOR, None);
    p.property(actor, Actor::Mesh.declared().name, Ty::Object, 0);
    p.property(actor, Actor::DrawType.declared().name, Ty::Byte, 0);
    for field in [Actor::Velocity, Actor::Acceleration, Actor::Location] {
        p.property(actor, field.declared().name, Ty::Struct(vector), 0);
    }
    p.post_increment(actor);
    let level = p.class("LevelInfo", Some(actor));
    p.object(level, "MapLevel");
    let controller = p.class(CONTROLLER, Some(actor));
    p.property(controller, Controller::bControlAnimations.declared().name, Ty::Bool, 0);
    p.property(controller, PAWN, Ty::Object, 0);
    let scripted = p.class(SCRIPTED, Some(controller));
    for field in [ScriptedController::CurrentAction, ScriptedController::CurrentAnimation] {
        p.property(scripted, field.declared().name, Ty::Object, 0);
    }
    let target = p.property(controller, Controller::MoveTarget.declared().name, Ty::Object, 0);
    p.property(controller, Controller::MoveTimer.declared().name, Ty::Float, 0);
    p.native_function(controller, "FinishRotation", 508);
    let toward = p.native_function(controller, "MoveToward", 502);
    p.property(toward, "NewTarget", Ty::Object, CPF_PARM);
    let resumed = p.int_property(scripted, RESUMED, 0);
    let resume = |code: Script| code.native(165).token(Token::InstanceVariable).object(resumed)
        .token(Token::EndFunctionParms).token(Token::Stop);
    let approach = resume(Script::new().token(Token::FinalFunction).object(toward)
        .token(Token::InstanceVariable).object(target).token(Token::EndFunctionParms));
    let turn = approach.offset();
    let labels = [(p.name(APPROACHING), 0), (p.name(TURNING), turn)];
    let scripting = p.state(scripted, SCRIPTING);
    p.script(scripting, resume(approach.native(508).token(Token::EndFunctionParms)).label_table(&labels));
    p.class(WAIT_ACTION, None);
    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, CONTROLLER, Ty::Object, 0);
    p.int_property(pawn, Pawn::Health.declared().name, 0);
    p.property(pawn, Pawn::bPhysicsAnimUpdate.declared().name, Ty::Bool, 0);
    p.property(pawn, Pawn::AccelRate.declared().name, Ty::Float, 0);
    let rotation = p.struct_type("Rotator");
    for axis in ["Pitch", "Yaw", "Roll"] {
        p.int_property(rotation, axis, 0);
    }
    for angle in [Actor::Rotation, Actor::DesiredRotation] {
        p.property(pawn, angle.declared().name, Ty::Struct(rotation), 0);
    }
    let fps = p.class("FPSPawn", Some(pawn));
    let called = p.property(fps, FPSPawn::bPostLoadCalled.declared().name, Ty::Bool, CPF_TRANSIENT);
    let animal = p.class(FAMILY, Some(fps));
    let base = if matches!(script, LoadScript::OtherFamily) { fps } else { animal };
    let derived = p.class(DERIVED, Some(base));
    let played = p.int_property(derived, PLAYED, 0);
    let read = p.native_function(actor, "GetAnimParams", 0);
    p.int_property(read, CHANNEL, CPF_PARM);
    let mut save = Script::new().token(Token::FinalFunction).object(read).token(Token::IntConst).int(0);
    let [sequence, frame, rate] = [("SaveAnim", Ty::Name), ("SaveFrame", Ty::Float), ("SaveRate", Ty::Float)].map(|(field, ty)| {
        p.property(read, field, ty, CPF_PARM | CPF_OUT_PARM);
        p.property(actor, field, ty, 0)
    });
    for field in [sequence, frame, rate] {
        save = save.token(Token::InstanceVariable).object(field);
    }
    let before = p.function(actor, "PreSaveGame", FUNC_EVENT);
    p.script(before, save.token(Token::EndFunctionParms).return_void());
    let after = p.function(base, "PostLoadGame", FUNC_EVENT);
    let mut load = Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(called).token(Token::True);
    let resume = p.native_function(actor, "PlayAnimAt", 0);
    for (field, ty) in [("Sequence", Ty::Name), ("Rate", Ty::Float), ("Tween", Ty::Float), (CHANNEL, Ty::Int), ("Frame", Ty::Float)] {
        p.property(resume, field, ty, CPF_PARM);
    }
    if matches!(script, LoadScript::Action | LoadScript::QueuedAction) {
        load = load.token(Token::FinalFunction).object(resume).token(Token::InstanceVariable).object(sequence)
            .token(Token::InstanceVariable).object(rate).token(Token::FloatConst).int(0).token(Token::IntConst).int(0)
            .token(Token::InstanceVariable).object(frame).token(Token::EndFunctionParms);
    }
    if matches!(script, LoadScript::Skipped) {
        load = Script::new();
    }
    p.script(after, load.return_void());

    let blend = p.native_function(actor, "AnimBlendParams", 0);
    p.int_property(blend, CHANNEL, CPF_PARM);
    p.property(blend, "Weight", Ty::Float, CPF_PARM);
    let looping = p.native_function(actor, "LoopAnim", 260);
    for (field, ty) in [("Sequence", Ty::Name), ("Rate", Ty::Float), ("Tween", Ty::Float), (CHANNEL, Ty::Int)] {
        p.property(looping, field, ty, CPF_PARM);
    }
    let clip = p.name(FOLLOW_UP);
    if matches!(script, LoadScript::QueuedAction) {
        let goto = p.native_function(actor, "GotoState", 113);
        for name in ["NewState", "Label"] {
            p.property(goto, name, Ty::Name, CPF_PARM | CPF_OPTIONAL_PARM);
        }
        let next = p.state(derived, NEXT);
        let (next_name, begin) = (p.name(NEXT), p.name("Begin"));
        p.script(next, Script::new().token(Token::FinalFunction).object(resume).token(Token::NameConst).object(clip as i32)
            .token(Token::FloatConst).int(1.0_f32.to_bits() as i32).token(Token::FloatConst).int(0).token(Token::IntConst).int(0)
            .token(Token::FloatConst).int(0).token(Token::EndFunctionParms).token(Token::Stop).label_table(&[(begin, 0)]));
        let ended = p.function(derived, "AnimEnd", FUNC_EVENT);
        p.int_property(ended, CHANNEL, CPF_PARM);
        for owner in [derived, next] {
            p.probe(owner, EProbe::AnimEnd as u32);
        }
        p.script(ended, Script::new().byte(113).token(Token::NameConst).object(next_name as i32).token(Token::EndFunctionParms).return_void());
    }
    for (name, mark, clip) in [(MOVING, 1, clip), (WAITING, 2, p.name(REST))] {
        let start = p.function(derived, name, FUNC_EVENT);
        p.script(start, Script::new().set_instance_int(played, mark)
            .token(Token::FinalFunction).object(blend).token(Token::IntConst).int(STAGE)
            .token(Token::FloatConst).int(1.0_f32.to_bits() as i32).token(Token::EndFunctionParms)
            .native(260).token(Token::NameConst).object(clip as i32).token(Token::FloatConst).int(1.0_f32.to_bits() as i32)
            .token(Token::FloatConst).int(0.15_f32.to_bits() as i32).token(Token::IntConst).int(STAGE)
            .token(Token::EndFunctionParms).return_void());
    }
    save_fixture(p, tag)
}

fn make_pawn(vm: &mut Vm<Arc<Loader>>) -> ObjectId {
    let mesh = animated_body(vm);
    let class = vm.find_class(PACKAGE, DERIVED).unwrap();
    let pawn = vm.new_object(class, None);
    assert!(vm.store.set(pawn, Actor::Mesh, Object(Some(mesh))));
    assert!(vm.store.set(pawn, Actor::DrawType, Byte(EDrawType::Mesh as u8)));
    assert!(vm.store.set(pawn, Pawn::Health, Int(300)));
    pawn
}

fn add_controller(vm: &mut Vm<Arc<Loader>>, pawn: ObjectId, kind: &str) -> ObjectId {
    let class = vm.find_class(PACKAGE, kind).unwrap();
    let controller = vm.new_object(class, None);
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(controller))));
    assert!(vm.store.set(controller, Controller::Pawn, Object(Some(pawn))));
    controller
}

fn load_moving_base(tag: &str, script: LoadScript) -> (Vm<Arc<Loader>>, ObjectId) {
    let mut vm = movement_fixture(tag, script);
    let pawn = make_pawn(&mut vm);
    let clip = vm.intern(FOLLOW_UP);
    assert!(vm.play(pawn, 0, clip, 1.0, 0.0, Playback::Looping));
    vm.event(pawn, MOVING, []).unwrap();
    vm.update_animation(pawn, 0.25).unwrap();
    assert!(vm.channel(pawn, 0).unwrap().looping);
    assert_eq!(vm.pose_sample(pawn).unwrap().blends.len(), 1);
    let frame = vm.channel(pawn, 0).unwrap().frame;
    assert!(vm.store.set(pawn, PLAYED, Int(0)));
    let mut vm = saved_copy(&mut vm, |loading| { animated_body(loading); });
    let pawn = vm.actors().find(|&id| vm.store.is_a(id, DERIVED)).unwrap();
    assert!(vm.finish_load().is_empty());
    let base = vm.channel(pawn, 0).unwrap();
    assert_eq!((vm.store.name(base.sequence), base.looping, base.rate, base.frame), (FOLLOW_UP, false, 1.0, frame));
    assert_eq!(base.saved_replay, SavedReplay::Playing);
    assert!(vm.channel(pawn, STAGE).is_none());
    (vm, pawn)
}

fn end_replay(vm: &mut Vm<Arc<Loader>>, pawn: ObjectId) {
    for _ in 0..2 {
        assert!(vm.channel(pawn, 0).unwrap().rate > 0.0);
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)));
        vm.update_animation(pawn, 0.25).unwrap();
    }
    let base = vm.channel(pawn, 0).unwrap();
    assert_eq!((base.rate, base.frame), (0.0, base.last));
    assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)));
}

#[test]
fn a_saved_movement_loop_with_no_base_restarts_through_its_script() {
    for speed in [0.0, 20.0] {
        let mut vm = movement_fixture("save-movement-layer", LoadScript::Movement);
        let pawn = make_pawn(&mut vm);
        assert!(vm.store.set(pawn, Actor::Velocity, Vector([speed, 0.0, 0.0].into())));
        vm.event(pawn, MOVING, []).unwrap();
        vm.update_animation(pawn, 0.4).unwrap();
        assert_eq!(vm.pose_sample(pawn).unwrap().blends.len(), 1);
        assert!(vm.store.set(pawn, PLAYED, Int(0)));
        let mut vm = saved_copy(&mut vm, |loading| { animated_body(loading); });
        let pawn = vm.actors().find(|&id| vm.store.is_a(id, DERIVED)).unwrap();
        let spawned = make_pawn(&mut vm);
        assert_eq!(vm.store.get(pawn, Actor::SaveAnim), Some(Name(NameId::NONE)));
        assert!(vm.pose_sample(pawn).is_none());
        assert!(vm.finish_load().is_empty());
        assert_eq!(vm.store.get(pawn, FPSPawn::bPostLoadCalled), Some(Bool(true)));
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(1)));
        assert_eq!(vm.store.get(spawned, FPSPawn::bPostLoadCalled), Some(Bool(true)));
        assert_eq!(vm.store.get(spawned, PLAYED), Some(Int(0)));
        assert!(vm.store.set(pawn, Actor::Velocity, Vector([20.0, 0.0, 0.0].into())));
        vm.update_animation(pawn, 0.4).unwrap();
        let pose = vm.pose_sample(pawn).unwrap();
        assert!(pose.base.is_none());
        let [(channel, weight, _)] = pose.blends.as_slice() else { panic!() };
        assert_eq!((*weight, channel.looping, channel.sequence), (1.0, true, vm.intern(FOLLOW_UP)));
        assert!((channel.frame - 0.25).abs() < 1e-5);
        assert!(vm.finish_load().is_empty());
        assert_eq!(vm.channel(pawn, STAGE).unwrap().frame, channel.frame);
    }
}

#[test]
fn an_event_wait_restores_the_scripts_waiting_loop_without_advancing_its_action() {
    enum Case { Waiting, Replaying, Animating, NoAction, OtherState }
    for case in [Case::Waiting, Case::Replaying, Case::Animating, Case::NoAction, Case::OtherState] {
        let mut vm = movement_fixture("save-scripted-wait", LoadScript::Action);
        let pawn = make_pawn(&mut vm);
        let controller = add_controller(&mut vm, pawn, SCRIPTED);
        let class = vm.find_class(PACKAGE, WAIT_ACTION).unwrap();
        let action = vm.new_object(class, None);
        if !matches!(case, Case::NoAction) {
            assert!(vm.store.set(controller, ScriptedController::CurrentAction, Object(Some(action))));
        }
        if !matches!(case, Case::OtherState) {
            let state = vm.intern(SCRIPTING);
            vm.goto_state(controller, state, NameId::NONE).unwrap();
        }
        if matches!(case, Case::Animating) {
            assert!(vm.store.set(controller, ScriptedController::CurrentAnimation, Object(Some(action))));
        }
        if matches!(case, Case::Replaying) {
            let clip = vm.intern(FOLLOW_UP);
            assert!(vm.play(pawn, 0, clip, 1.0, 0.0, Playback::Looping));
        }
        vm.event(pawn, WAITING, []).unwrap();
        assert!(vm.store.set(pawn, PLAYED, Int(0)));
        let mut vm = saved_copy(&mut vm, |loading| { animated_body(loading); });
        let pawn = vm.actors().find(|&id| vm.store.is_a(id, DERIVED)).unwrap();
        let controller = vm.store.read_or(pawn, Pawn::Controller, None).unwrap();
        let action = vm.store.read_or(controller, ScriptedController::CurrentAction, None);
        assert_eq!(action.is_some(), !matches!(case, Case::NoAction));
        assert!(vm.finish_load().is_empty());
        match case {
            Case::Animating => assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0))),
            Case::OtherState | Case::NoAction => assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(1))),
            Case::Waiting | Case::Replaying => {
                if matches!(case, Case::Replaying) {
                    assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)));
                    for _ in 0..4 {
                        vm.update_animation(pawn, 0.25).unwrap();
                    }
                }
                assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(2)));
                assert_eq!(vm.store.name(vm.state_name(controller)), SCRIPTING);
                assert_eq!(vm.store.read_or(controller, ScriptedController::CurrentAction, None), action);
                vm.update_animation(pawn, 0.4).unwrap();
                let layer = vm.channel(pawn, STAGE).unwrap();
                assert!(layer.looping && layer.frame > 0.0);
                assert_eq!(vm.store.name(layer.sequence), REST);
                vm.event(pawn, MOVING, []).unwrap();
                assert_eq!(vm.store.name(vm.channel(pawn, STAGE).unwrap().sequence), FOLLOW_UP);
            }
        }
    }
}

#[track_caller]
fn assert_scripted_wait(vm: &Vm<Arc<Loader>>, controller: ObjectId, wait: LatentMove) {
    let state = vm.script.states.of(controller).unwrap();
    assert_eq!((vm.store.name(state.name), state.code.is_some(), state.latent), (SCRIPTING, true, Latent::Move(wait)));
    let action = vm.store.read_or(controller, ScriptedController::CurrentAction, None).unwrap();
    assert!(vm.store.is_a(action, WAIT_ACTION));
    assert_eq!(vm.store.get(controller, RESUMED), Some(Int(0)));
}

#[track_caller]
fn assert_moving_layer(vm: &mut Vm<Arc<Loader>>, pawn: ObjectId, clip: &str) {
    let mut frames = [0.0; 2];
    for frame in &mut frames {
        vm.update_animation(pawn, 0.2).unwrap();
        let pose = vm.pose_sample(pawn).unwrap();
        assert!(pose.base.is_none());
        let [(layer, weight, _)] = pose.blends.as_slice() else { panic!() };
        assert_eq!((vm.store.name(layer.sequence), layer.looping, *weight), (clip, true, 1.0));
        *frame = layer.frame;
    }
    assert!(0.0 < frames[0] && frames[0] < frames[1], "{frames:?}");
}

fn load_scripted_wait(
    label: &str, wait: LatentMove, setup: impl FnOnce(&mut Vm<Arc<Loader>>, ObjectId, ObjectId),
) -> (Vm<Arc<Loader>>, ObjectId, ObjectId) {
    let mut vm = movement_fixture("save-scripted-latent", LoadScript::Movement);
    let pawn = make_pawn(&mut vm);
    let controller = add_controller(&mut vm, pawn, SCRIPTED);
    let class = vm.find_class(PACKAGE, WAIT_ACTION).unwrap();
    let action = vm.new_object(class, None);
    assert!(vm.store.set(controller, ScriptedController::CurrentAction, Object(Some(action))));
    setup(&mut vm, pawn, controller);
    let [state, label] = [SCRIPTING, label].map(|name| vm.intern(name));
    vm.goto_state(controller, state, label).unwrap();
    vm.event(pawn, WAITING, []).unwrap();
    vm.tick(controller, 0.125).unwrap();
    assert_scripted_wait(&vm, controller, wait);
    assert!(vm.store.set(pawn, PLAYED, Int(0)));
    let mut vm = saved_copy(&mut vm, |loading| { animated_body(loading); });
    let pawn = vm.actors().find(|&id| vm.store.is_a(id, DERIVED)).unwrap();
    let controller = vm.store.read_or(pawn, Pawn::Controller, None).unwrap();
    assert!(vm.finish_load().is_empty());
    assert_scripted_wait(&vm, controller, wait);
    (vm, pawn, controller)
}

#[test]
fn a_scripted_turn_restores_the_waiting_loop_and_resumes_once_facing_its_goal() {
    for (yaw, speed) in [(0, 0.0), (8192, 0.0), (8192, 20.0)] {
        let facing = Value::Rotator(Rotator::new(0, yaw, 0));
        let (mut vm, pawn, controller) = load_scripted_wait(TURNING, LatentMove::FinishRotation, |vm, pawn, _| {
            assert!(vm.store.set(pawn, Actor::DesiredRotation, facing.clone()));
            assert!(vm.store.set(pawn, Actor::Velocity, Vector([speed, 0.0, 0.0].into())));
        });
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(2)), "yaw {yaw}, speed {speed}");
        assert_moving_layer(&mut vm, pawn, REST);
        if yaw != 0 {
            vm.tick(controller, 0.125).unwrap();
            assert_scripted_wait(&vm, controller, LatentMove::FinishRotation);
            assert!(vm.store.set(pawn, Actor::Rotation, facing));
        }
        for _ in 0..2 {
            vm.tick(controller, 0.125).unwrap();
            let state = vm.script.states.of(controller).unwrap();
            assert_eq!((vm.store.name(state.name), state.code, state.latent), (SCRIPTING, None, Latent::Idle));
            assert_eq!(vm.store.get(controller, RESUMED), Some(Int(1)));
        }
        assert!(vm.store.read_or(controller, ScriptedController::CurrentAction, None).is_some());
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(2)));
        assert_eq!(vm.store.name(vm.channel(pawn, STAGE).unwrap().sequence), REST);
    }
}

#[test]
fn a_scripted_approach_restores_movement_and_keeps_heading_for_its_target() {
    let (mut vm, pawn, controller) = load_scripted_wait(APPROACHING, LatentMove::MoveToward, |vm, pawn, controller| {
        let class = vm.find_class(PACKAGE, ACTOR).unwrap();
        let goal = vm.new_object(class, None);
        vm.store.set_vector(goal, Actor::Location, [0.0, 128.0, 0.0].into());
        assert!(vm.store.set(controller, Controller::MoveTarget, Object(Some(goal))));
        assert!(vm.store.set(pawn, Pawn::AccelRate, Value::Float(96.0)));
    });
    assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(1)));
    assert_moving_layer(&mut vm, pawn, FOLLOW_UP);
    vm.store.set_vector(pawn, Actor::Acceleration, [0.0; 3].into());
    vm.tick(controller, 0.125).unwrap();
    assert_scripted_wait(&vm, controller, LatentMove::MoveToward);
    assert_eq!(vm.store.vector(pawn, Actor::Acceleration), [0.0, 96.0, 0.0].into());
    assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(1)));
}

#[test]
fn a_scripted_turn_leaves_an_action_animation_to_its_owner() {
    let (mut vm, pawn, controller) = load_scripted_wait(TURNING, LatentMove::FinishRotation, |vm, _, controller| {
        let owner = vm.store.read_or(controller, ScriptedController::CurrentAction, None);
        assert!(vm.store.set(controller, ScriptedController::CurrentAnimation, Object(owner)));
    });
    vm.tick(controller, 0.125).unwrap();
    assert_eq!(vm.store.get(controller, RESUMED), Some(Int(1)));
    assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)));
    assert!(vm.pose_sample(pawn).is_none());
}

#[test]
fn recovery_respects_saved_actions_controller_ownership_death_and_existing_poses() {
    enum Case { Saved, Controlled, Physics, Dead, Posed(i32) }
    for case in [Case::Saved, Case::Controlled, Case::Physics, Case::Dead, Case::Posed(0), Case::Posed(2)] {
        let mut vm = movement_fixture("save-keep-poses", LoadScript::Movement);
        let pawn = make_pawn(&mut vm);
        let clip = vm.intern(FOLLOW_UP);
        match case {
            Case::Saved => assert!(vm.play(pawn, 0, clip, 1.0, 0.0, Playback::Once)),
            Case::Controlled => {
                let controller = add_controller(&mut vm, pawn, CONTROLLER);
                assert!(vm.store.set(controller, Controller::bControlAnimations, Bool(true)));
            }
            Case::Physics => assert!(vm.store.set(pawn, Pawn::bPhysicsAnimUpdate, Bool(true))),
            Case::Dead => assert!(vm.store.set(pawn, Pawn::Health, Int(0))),
            Case::Posed(_) => {}
        }
        let mut vm = saved_copy(&mut vm, |loading| { animated_body(loading); });
        let pawn = vm.actors().find(|&id| vm.store.is_a(id, DERIVED)).unwrap();
        if let Case::Posed(stage) = case {
            let clip = vm.intern(FOLLOW_UP);
            assert!(vm.play(pawn, stage, clip, 0.0, 0.0, Playback::Once));
        }
        assert!(vm.finish_load().is_empty());
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)));
        if let Case::Posed(stage) = case {
            let held = vm.channel(pawn, stage).unwrap();
            assert!(!held.looping && held.rate == 0.0);
        }
    }
}

#[test]
fn only_a_completed_action_can_give_way_to_movement_after_load() {
    for (time, freeze, recover) in [(0.8, false, true), (0.25, false, false), (0.25, true, false), (0.0, true, false)] {
        let mut vm = movement_fixture("save-ended-action", LoadScript::Action);
        let pawn = make_pawn(&mut vm);
        let clip = vm.intern(FOLLOW_UP);
        assert!(vm.play(pawn, 0, clip, 1.0, 0.0, Playback::Once));
        vm.update_animation(pawn, time).unwrap();
        if freeze {
            vm.freeze_anim_at(pawn, time * 4.0, 0);
        }
        let base = vm.channel(pawn, 0).unwrap().clone();
        let mut vm = saved_copy(&mut vm, |loading| { animated_body(loading); });
        let pawn = vm.actors().find(|&id| vm.store.is_a(id, DERIVED)).unwrap();
        assert!(vm.finish_load().is_empty());
        let restored = vm.channel(pawn, 0).unwrap();
        assert_eq!((restored.rate, restored.frame), (base.rate, base.frame));
        assert_eq!(vm.store.name(restored.sequence), FOLLOW_UP);
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(i32::from(recover))));
        vm.update_animation(pawn, 0.4).unwrap();
        assert_eq!(vm.pose_sample(pawn).unwrap().blends.len(), usize::from(recover));
    }
}

#[test]
fn a_saved_base_loop_gives_way_to_movement_once_after_its_replay_ends() {
    let (mut vm, pawn) = load_moving_base("save-moving-base", LoadScript::Action);
    let clip = vm.intern(FOLLOW_UP);
    let spawned = make_pawn(&mut vm);
    assert!(vm.store.set(spawned, FPSPawn::bPostLoadCalled, Bool(true)));
    assert!(vm.play(spawned, 0, clip, 1.0, 0.0, Playback::Once));

    end_replay(&mut vm, pawn);
    assert!(vm.channel(pawn, STAGE).is_none());
    vm.update_animation(pawn, 0.1).unwrap();
    assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(1)));
    let pose = vm.pose_sample(pawn).unwrap();
    let [(layer, weight, _)] = pose.blends.as_slice() else { panic!() };
    assert_eq!((layer.sequence, layer.looping, *weight), (clip, true, 1.0));

    assert!(vm.store.set(pawn, PLAYED, Int(0)));
    for _ in 0..8 {
        vm.update_animation(pawn, 0.25).unwrap();
        vm.update_animation(spawned, 0.25).unwrap();
        assert!(vm.is_animating(pawn, STAGE));
        assert_eq!([pawn, spawned].map(|id| vm.store.get(id, PLAYED)), [Some(Int(0)), Some(Int(0))]);
    }
    assert_eq!(vm.channel(spawned, 0).unwrap().rate, 0.0);
}

#[test]
fn replacing_the_replay_or_losing_eligibility_cancels_the_later_movement() {
    let changes: [(&str, fn(&mut Vm<Arc<Loader>>, ObjectId)); 12] = [
        ("same clip", |vm, pawn| {
            let clip = vm.intern(FOLLOW_UP);
            assert!(vm.play(pawn, 0, clip, 1.0, 0.0, Playback::Once));
        }),
        ("stop", |vm, pawn| vm.stop_animating(pawn)),
        ("freeze", |vm, pawn| vm.freeze_anim_at(pawn, 1.0, 0)),
        ("frame", |vm, pawn| vm.set_anim_frame(pawn, 0, 0.5)),
        ("sequence", |vm, pawn| {
            let clip = vm.intern(FOLLOW_UP);
            vm.set_anim_sequence(pawn, 0, clip);
        }),
        ("copy", |vm, pawn| {
            assert!(vm.valid_channel(pawn, 1).is_some());
            vm.copy_animation(pawn, 1, 0);
        }),
        ("mesh", |vm, pawn| {
            let mesh = vm.stub("Fixture.Other", p2_assets::SKELETAL_MESH_CLASS);
            assert!(vm.store.set(pawn, Actor::Mesh, Object(Some(mesh))));
        }),
        ("layer", |vm, pawn| {
            let clip = vm.intern(FOLLOW_UP);
            assert!(vm.play(pawn, 3, clip, 0.0, 0.0, Playback::Once));
        }),
        ("death", |vm, pawn| assert!(vm.store.set(pawn, Pawn::Health, Int(0)))),
        ("physics", |vm, pawn| assert!(vm.store.set(pawn, Pawn::bPhysicsAnimUpdate, Bool(true)))),
        ("draw type", |vm, pawn| assert!(vm.store.set(pawn, Actor::DrawType, Byte(EDrawType::Sprite as u8)))),
        ("controller", |vm, pawn| {
            let controller = add_controller(vm, pawn, CONTROLLER);
            assert!(vm.store.set(controller, Controller::bControlAnimations, Bool(true)));
        }),
    ];
    for (name, change) in changes {
        for ended in [false, true] {
            let (mut vm, pawn) = load_moving_base("save-replaced-base", LoadScript::Action);
            if ended {
                end_replay(&mut vm, pawn);
            }
            change(&mut vm, pawn);
            for _ in 0..6 {
                vm.update_animation(pawn, 0.25).unwrap();
            }
            assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)), "{name}, ended {ended}");
        }
    }
}

#[test]
fn an_action_queued_by_anim_end_starts_instead_of_movement() {
    let (mut vm, pawn) = load_moving_base("save-queued-action", LoadScript::QueuedAction);
    let next = vm.intern(NEXT);
    end_replay(&mut vm, pawn);
    assert_eq!(vm.state_name(pawn), next);
    vm.tick(pawn, 0.25).unwrap();
    assert!(vm.channel(pawn, 0).unwrap().rate > 0.0);
    for _ in 0..6 {
        vm.update_animation(pawn, 0.25).unwrap();
        vm.tick(pawn, 0.25).unwrap();
        assert!(vm.channel(pawn, 0).unwrap().rate > 0.0);
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)));
    }
}

#[test]
fn a_base_loop_saved_while_tweening_replays_from_its_start_before_movement() {
    let mut vm = movement_fixture("save-tweening-base", LoadScript::Action);
    let pawn = make_pawn(&mut vm);
    let clip = vm.intern(FOLLOW_UP);
    assert!(vm.play(pawn, 0, clip, 1.0, 0.2, Playback::Looping));
    vm.event(pawn, MOVING, []).unwrap();
    assert!(vm.store.set(pawn, PLAYED, Int(0)));
    let mut vm = saved_copy(&mut vm, |loading| { animated_body(loading); });
    let pawn = vm.actors().find(|&id| vm.store.is_a(id, DERIVED)).unwrap();
    assert_eq!(vm.store.get(pawn, Actor::SaveRate), Some(Value::Float(1.0)));
    assert_eq!(vm.store.get(pawn, Actor::SaveFrame), Some(Value::Float(-0.25)));
    assert!(vm.store.set(pawn, Actor::SaveFrame, Value::Float(0.0)));
    assert!(vm.finish_load().is_empty());
    assert_eq!(vm.channel(pawn, 0).unwrap().saved_replay, SavedReplay::Playing);
    for _ in 0..3 {
        assert!(vm.channel(pawn, 0).unwrap().rate > 0.0);
        vm.update_animation(pawn, 0.25).unwrap();
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)));
    }
    vm.update_animation(pawn, 0.25).unwrap();
    assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(1)));
}

#[test]
fn state_code_waiting_for_the_replay_keeps_control_after_it_ends() {
    for controlled in [false, true] {
        let (mut vm, pawn) = load_moving_base("save-awaited-base", LoadScript::Action);
        let controller = add_controller(&mut vm, pawn, CONTROLLER);
        let waiter = if controlled { controller } else { pawn };
        vm.finish_anim(waiter, 0);
        let wait = Latent::Animation(waiter, 0);
        assert_eq!(vm.script.states.latent(waiter), wait);
        end_replay(&mut vm, pawn);
        for _ in 0..4 {
            vm.update_animation(pawn, 0.25).unwrap();
        }
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)));
        assert_eq!(vm.script.states.latent(waiter), wait);
        assert!(vm.anim_finished(waiter, 0));
    }
}

#[test]
fn the_load_repair_requires_the_family_and_its_post_load_flag() {
    for script in [LoadScript::Skipped, LoadScript::OtherFamily] {
        let mut vm = movement_fixture("save-without-animal-callback", script);
        let pawn = make_pawn(&mut vm);
        assert!(vm.store.set(pawn, FPSPawn::bPostLoadCalled, Bool(true)));
        let mut vm = saved_copy(&mut vm, |loading| { animated_body(loading); });
        let pawn = vm.actors().find(|&id| vm.store.is_a(id, DERIVED)).unwrap();
        assert_eq!(vm.store.get(pawn, FPSPawn::bPostLoadCalled), Some(Bool(false)));
        assert!(vm.finish_load().is_empty());
        assert_eq!(vm.store.get(pawn, PLAYED), Some(Int(0)));
        assert!(vm.pose_sample(pawn).is_none());
    }
}
