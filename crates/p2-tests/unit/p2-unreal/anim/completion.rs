use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::{AnimChannel, START_ONCE, Sequence};
use crate::classes::{Actor, Controller, Pawn};
use crate::enums::{EDrawType, EProbe};
use crate::{FunctionProfiling, NameId, ObjectId, Value, Vm};

#[path = "completion/restore.rs"]
mod restore;

const PACKAGE: &str = "Fixture";
const PAWN: &str = "Pawn";
const CONTROLLER: &str = "Controller";
const CHANNEL: &str = "Channel";
const REQUESTED: &str = "Requested";
const RECEIVED: &str = "Received";
const OBSERVED: &str = "ObservedAction";
const RESUMED: &str = "Resumed";
const CATCH: &str = "Catching";
const WAIT: &str = "Waiting";
const DONE: &str = "Completed";
const REPLAY: &str = "Replay";
const FOLLOW_UP: &str = "FollowUp";
const REST: &str = "Rest";

fn completion_fixture(tag: &str) -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class("Actor", None);
    p.property(actor, Actor::LatentFloat.declared().name, Ty::Float, 0);
    p.property(actor, "Mesh", Ty::Object, 0);
    p.property(actor, "DrawType", Ty::Byte, 0);
    let received = p.int_property(actor, RECEIVED, 0);
    let goto = p.native_function(actor, "GotoState", 113);
    for name in ["NewState", "Label"] {
        p.property(goto, name, Ty::Name, CPF_PARM | CPF_OPTIONAL_PARM);
    }
    let finish = p.native_function(actor, "FinishAnim", 261);
    p.int_property(finish, CHANNEL, CPF_PARM | CPF_OPTIONAL_PARM);
    let play = p.native_function(actor, "PlayAnim", 259);
    p.property(play, "Sequence", Ty::Name, CPF_PARM);
    for name in ["Rate", "TweenTime"] {
        p.property(play, name, Ty::Float, CPF_PARM | CPF_OPTIONAL_PARM);
    }
    p.int_property(play, CHANNEL, CPF_PARM | CPF_OPTIONAL_PARM);

    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, CONTROLLER, Ty::Object, 0);
    let action = p.property(pawn, "AnimAction", Ty::Name, 0);
    let observed = p.property(pawn, OBSERVED, Ty::Name, 0);
    let replay = p.state(pawn, REPLAY);
    p.state(pawn, DONE);
    let controller = p.class(CONTROLLER, Some(actor));
    p.property(controller, PAWN, Ty::Object, 0);
    let requested = p.int_property(controller, REQUESTED, 0);
    let resumed = p.int_property(controller, RESUMED, 0);
    let catching = p.state(controller, CATCH);
    let waiting = p.state(controller, WAIT);
    let completed = p.state(controller, DONE);
    let begin = p.name("Begin");
    let done = p.name(DONE);
    let follow_up = p.name(FOLLOW_UP);
    let resume = |code: Script, result| code.token(Token::Let).token(Token::InstanceVariable).object(resumed)
        .token(Token::IntConst).int(result).token(Token::Stop).label_table(&[(begin, 0)]);
    for state in [catching, waiting] {
        let code = Script::new().byte(0x61).byte(5).token(Token::InstanceVariable).object(requested).token(Token::EndFunctionParms);
        p.script(state, resume(code, 1));
    }
    p.script(completed, resume(Script::new(), 2));
    for state in [catching, replay] {
        p.probe(state, EProbe::AnimEnd as u32);
        let event = p.function(state, "AnimEnd", 0);
        let channel = p.int_property(event, CHANNEL, CPF_PARM);
        let mut code = Script::new().token(Token::Let).token(Token::InstanceVariable).object(received)
            .token(Token::LocalVariable).object(channel);
        if state == replay {
            code = code.token(Token::Let).token(Token::InstanceVariable).object(observed)
                .token(Token::InstanceVariable).object(action)
                .byte(0x61).byte(3).token(Token::NameConst).object(follow_up as i32).token(Token::EndFunctionParms);
        }
        p.script(event, code.byte(113).token(Token::NameConst).object(done as i32).token(Token::EndFunctionParms)
            .token(Token::Return).token(Token::Nothing));
    }
    let level = p.class("LevelInfo", Some(actor));
    p.object(level, "MapLevel");
    p.property(level, CONTROLLER, Ty::Object, 0);
    let loaded = p.function(pawn, "PostLoadGame", p2_script::flags::FUNC_EVENT);
    p.script(loaded, Script::new().native(259).token(Token::NameConst).object(follow_up as i32)
        .token(Token::EndFunctionParms).return_void());
    crate::save::callbacks::save_fixture(p, tag)
}

fn animated_body(vm: &mut Vm<Arc<Loader>>) -> ObjectId {
    let mesh = vm.stub("Fixture.Body", p2_assets::SKELETAL_MESH_CLASS);
    let follow_up = Sequence { name: vm.intern(FOLLOW_UP), groups: Vec::new(), frames: 4.0, rate: 4.0, has_notifies: false, notifies: Vec::new() };
    vm.media.anims.default_anims.insert(mesh, Some(mesh));
    let rest = Sequence { name: vm.intern(REST), ..follow_up.clone() };
    vm.media.anims.sequences.insert(mesh, Some(Arc::from([follow_up, rest])));
    mesh
}

fn animation_pair(vm: &mut Vm<Arc<Loader>>, mesh: ObjectId, channel: i32) -> (ObjectId, ObjectId) {
    let [pawn, controller] = [PAWN, CONTROLLER].map(|name| vm.find_class(PACKAGE, name).unwrap());
    let body = vm.new_object(pawn, None);
    let owner = vm.new_object(controller, None);
    assert!(vm.store.set(owner, Controller::Pawn, Value::Object(Some(body))));
    assert!(vm.store.set(owner, REQUESTED, Value::Int(channel)));
    assert!(vm.store.set(body, Pawn::Controller, Value::Object(Some(owner))));
    assert!(vm.store.set(body, Actor::Mesh, Value::Object(Some(mesh))));
    assert!(vm.store.set(body, Actor::DrawType, Value::Byte(EDrawType::Mesh as u8)));
    (body, owner)
}

#[test]
fn finish_anim_observes_redirect_replay_and_suppressed_completion() {
    let mut vm = completion_fixture("animation-completion");
    let mesh = animated_body(&mut vm);
    let [first, next, replay, catch, wait, done] = ["First", FOLLOW_UP, REPLAY, CATCH, WAIT, DONE].map(|s| vm.intern(s));
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (state, channel, notify_disabled) in [(catch, 0, false), (catch, 1, false), (wait, 0, false), (catch, 0, true)] {
            let (body, owner) = animation_pair(&mut vm, mesh, channel);
            assert!(vm.store.set(body, Pawn::AnimAction, Value::Name(first)));
            assert!(vm.store.set(body, OBSERVED, Value::Name(first)));
            for actor in [body, owner] {
                assert!(vm.store.set(actor, RECEIVED, Value::Int(-1)));
            }
            *vm.valid_channel(body, channel).unwrap() = AnimChannel {
                sequence: first, rate: 1.0, frame: 0.625, last: 0.75, looping: true, notify_disabled, ..AnimChannel::default()
            };
            vm.goto_state(body, replay, NameId::NONE).unwrap();
            vm.goto_state(owner, state, NameId::NONE).unwrap();
            vm.tick(owner, 0.125).unwrap();
            assert_eq!(vm.script.states.of(owner).unwrap().latent, crate::states::Latent::Animation(owner, channel));
            assert!(!vm.channel(body, channel).unwrap().looping);

            vm.update_animation(body, 0.25).unwrap();
            let intercepted = state == catch && !notify_disabled;
            assert_eq!(vm.store.get(owner, RECEIVED), Some(Value::Int(if intercepted { channel } else { -1 })));
            assert_eq!(vm.store.get(body, RECEIVED), Some(Value::Int(if state == wait { channel } else { -1 })));
            let action = if channel == 0 && !notify_disabled { NameId::NONE } else { first };
            assert_eq!(vm.store.get(body, Pawn::AnimAction), Some(Value::Name(action)));
            assert_eq!(vm.state_name(owner), if intercepted { done } else { state });
            assert_eq!(vm.script.states.of(owner).unwrap().latent == crate::states::Latent::Idle, intercepted);
            if state == wait {
                assert_eq!(vm.state_name(body), done);
                assert_eq!(vm.store.get(body, OBSERVED), Some(Value::Name(NameId::NONE)));
                let active = vm.channel(body, channel).unwrap();
                assert_eq!(active.sequence, next);
                assert_eq!(active.frame, START_ONCE + 0.125);
                vm.tick(owner, 0.125).unwrap();
                assert_eq!(vm.store.get(owner, RESUMED), Some(Value::Int(0)));
                vm.update_animation(body, 0.75).unwrap();
            }
            for _ in 0..2 {
                vm.tick(owner, 0.125).unwrap();
                assert_eq!(vm.store.get(owner, RESUMED), Some(Value::Int(if intercepted { 2 } else { 1 })));
                let state = vm.script.states.of(owner).unwrap();
                assert!(state.code.is_none() && state.latent == crate::states::Latent::Idle);
            }
        }
    }
}

#[test]
fn restored_finish_anim_follows_the_channel_and_current_pawn_after_post_load() {
    use crate::states::Latent;
    use Value::{Float, Int, Object};

    for (channel, current) in [(0, 0), (1, 1), (0, 1)] {
        let mut vm = completion_fixture("animation-restore");
        let mesh = animated_body(&mut vm);
        let (body, owner) = animation_pair(&mut vm, mesh, channel);
        assert!(vm.store.set(vm.level().unwrap(), CONTROLLER, Object(Some(owner))));
        let sequence = vm.intern(FOLLOW_UP);
        *vm.valid_channel(body, channel).unwrap() = AnimChannel {
            sequence, rate: 1.0, last: 0.75, ..AnimChannel::default()
        };
        let wait = vm.intern(WAIT);
        vm.goto_state(owner, wait, NameId::NONE).unwrap();
        vm.tick(owner, 0.125).unwrap();
        assert_eq!(vm.store.get(owner, Actor::LatentFloat), Some(Float(channel as f32)));
        if channel != current {
            vm.finish_anim(owner, current);
            assert_eq!(vm.store.get(owner, Actor::LatentFloat), Some(Float(current as f32)));
            assert_eq!(vm.script.states.of(owner).unwrap().latent.number(), 385);
        }
        let mut vm = crate::save::callbacks::saved_copy(&mut vm, |loading| {
            animated_body(loading);
            let class = loading.find_class(PACKAGE, PAWN).unwrap();
            loading.new_object(class, Some("Unrelated"));
            loading.new_object(class, Some("Other"));
        });
        let Some(Object(Some(id))) = vm.store.get(vm.level().unwrap(), CONTROLLER) else { panic!() };
        let Some(Object(Some(target))) = vm.store.get(id, Controller::Pawn) else { panic!() };
        assert_ne!(id, owner);
        assert_eq!(vm.script.states.of(id).unwrap().latent, Latent::Animation(id, current));
        assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Float(current as f32)));
        assert!(vm.channel(target, channel).is_none());
        assert!(vm.finish_load().is_empty());
        assert!(vm.is_animating(target, 0));
        vm.tick(id, 0.125).unwrap();
        if current == 0 {
            assert_eq!(vm.store.get(id, RESUMED), Some(Int(0)));
            let class = vm.find_class(PACKAGE, PAWN).unwrap();
            let replacement = vm.new_object(class, None);
            assert!(vm.store.set(id, Controller::Pawn, Object(Some(replacement))));
            vm.tick(id, 0.125).unwrap();
        }
        assert_eq!(vm.store.get(id, RESUMED), Some(Int(1)));
        assert_eq!(vm.script.states.of(id).unwrap().latent, Latent::Idle);
        assert!(vm.is_animating(target, 0));
    }
}
