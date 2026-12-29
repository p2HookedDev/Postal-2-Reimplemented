use super::*;
use crate::classes::FPSPawn;
use crate::save::callbacks::{save_fixture, saved_copy};
use p2_script::flags::{CPF_OUT_PARM, CPF_TRANSIENT, FUNC_EVENT};
use Value::{Bool, Byte, Int, Name, Object, Vector};

const FAMILY: &str = "AnimalPawn";
const DERIVED: &str = "GrazingPawn";
const MOVING: &str = "ChangeAnimation";
const PLAYED: &str = "Played";
const STAGE: i32 = 2;

enum LoadScript { Movement, Action, Skipped, OtherFamily }

fn movement_fixture(tag: &str, script: LoadScript) -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let actor = p.class("Actor", None);
    p.property(actor, Actor::Mesh.declared().name, Ty::Object, 0);
    p.property(actor, Actor::DrawType.declared().name, Ty::Byte, 0);
    p.property(actor, Actor::Velocity.declared().name, Ty::Struct(vector), 0);
    let level = p.class("LevelInfo", Some(actor));
    p.object(level, "MapLevel");
    let controller = p.class(CONTROLLER, Some(actor));
    p.property(controller, Controller::bControlAnimations.declared().name, Ty::Bool, 0);
    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, CONTROLLER, Ty::Object, 0);
    p.int_property(pawn, Pawn::Health.declared().name, 0);
    p.property(pawn, Pawn::bPhysicsAnimUpdate.declared().name, Ty::Bool, 0);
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
    if matches!(script, LoadScript::Action) {
        let resume = p.native_function(actor, "PlayAnimAt", 0);
        for (field, ty) in [("Sequence", Ty::Name), ("Rate", Ty::Float), ("Tween", Ty::Float), (CHANNEL, Ty::Int), ("Frame", Ty::Float)] {
            p.property(resume, field, ty, CPF_PARM);
        }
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
    let start = p.function(derived, MOVING, FUNC_EVENT);
    p.script(start, Script::new().set_instance_int(played, 1)
        .token(Token::FinalFunction).object(blend).token(Token::IntConst).int(STAGE)
        .token(Token::FloatConst).int(1.0_f32.to_bits() as i32).token(Token::EndFunctionParms)
        .native(260).token(Token::NameConst).object(clip as i32).token(Token::FloatConst).int(1.0_f32.to_bits() as i32)
        .token(Token::FloatConst).int(0.15_f32.to_bits() as i32).token(Token::IntConst).int(STAGE)
        .token(Token::EndFunctionParms).return_void());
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
fn recovery_respects_saved_actions_controller_ownership_death_and_existing_poses() {
    enum Case { Saved, Controlled, Physics, Dead, Posed(i32) }
    for case in [Case::Saved, Case::Controlled, Case::Physics, Case::Dead, Case::Posed(0), Case::Posed(2)] {
        let mut vm = movement_fixture("save-keep-poses", LoadScript::Movement);
        let pawn = make_pawn(&mut vm);
        let clip = vm.intern(FOLLOW_UP);
        match case {
            Case::Saved => assert!(vm.play(pawn, 0, clip, 1.0, 0.0, super::super::Playback::Once)),
            Case::Controlled => {
                let class = vm.find_class(PACKAGE, CONTROLLER).unwrap();
                let controller = vm.new_object(class, None);
                assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(controller))));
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
            assert!(vm.play(pawn, stage, clip, 0.0, 0.0, super::super::Playback::Once));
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
        assert!(vm.play(pawn, 0, clip, 1.0, 0.0, super::super::Playback::Once));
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
