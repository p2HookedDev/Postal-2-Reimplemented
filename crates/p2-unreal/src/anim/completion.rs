use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::{AnimChannel, START_ONCE, Sequence};
use crate::classes::{Actor, Controller, Pawn};
use crate::enums::{EDrawType, EProbe};
use crate::{FunctionProfiling, NameId, Value, Vm};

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

fn completion_fixture() -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class("Actor", None);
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
    let dir = p.write_to_temp("animation-completion").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

#[test]
fn finish_anim_observes_redirect_replay_and_suppressed_completion() {
    let mut vm = completion_fixture();
    let [pawn, controller] = [PAWN, CONTROLLER].map(|name| vm.find_class(PACKAGE, name).unwrap());
    let mesh = vm.stub("Fixture.Body", p2_assets::SKELETAL_MESH_CLASS);
    let [first, next, replay, catch, wait, done] = ["First", FOLLOW_UP, REPLAY, CATCH, WAIT, DONE].map(|s| vm.intern(s));
    let follow_up = Sequence { name: next, groups: Vec::new(), frames: 4.0, rate: 4.0, has_notifies: false, notifies: Vec::new() };
    vm.media.anims.default_anims.insert(mesh, Some(mesh));
    vm.media.anims.sequences.insert(mesh, Some(Arc::from([follow_up])));
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (state, channel, notify_disabled) in [(catch, 0, false), (catch, 1, false), (wait, 0, false), (catch, 0, true)] {
            let body = vm.new_object(pawn, None);
            let owner = vm.new_object(controller, None);
            assert!(vm.store.set(owner, Controller::Pawn, Value::Object(Some(body))));
            assert!(vm.store.set(owner, REQUESTED, Value::Int(channel)));
            assert!(vm.store.set(body, Pawn::Controller, Value::Object(Some(owner))));
            assert!(vm.store.set(body, Pawn::AnimAction, Value::Name(first)));
            assert!(vm.store.set(body, OBSERVED, Value::Name(first)));
            assert!(vm.store.set(body, Actor::Mesh, Value::Object(Some(mesh))));
            assert!(vm.store.set(body, Actor::DrawType, Value::Byte(EDrawType::Mesh as u8)));
            for actor in [body, owner] {
                assert!(vm.store.set(actor, RECEIVED, Value::Int(-1)));
            }
            *vm.valid_channel(body, channel).unwrap() = AnimChannel {
                sequence: first, rate: 1.0, frame: 0.625, last: 0.75, looping: true, notify_disabled, ..AnimChannel::default()
            };
            vm.goto_state(body, replay, NameId::NONE).unwrap();
            vm.goto_state(owner, state, NameId::NONE).unwrap();
            vm.tick(owner, 0.125).unwrap();
            assert_eq!(vm.script.states.of(owner).unwrap().finish_anim, Some((owner, channel)));
            assert!(!vm.channel(body, channel).unwrap().looping);

            vm.update_animation(body, 0.25).unwrap();
            let intercepted = state == catch && !notify_disabled;
            assert_eq!(vm.store.get(owner, RECEIVED), Some(Value::Int(if intercepted { channel } else { -1 })));
            assert_eq!(vm.store.get(body, RECEIVED), Some(Value::Int(if state == wait { channel } else { -1 })));
            let action = if channel == 0 && !notify_disabled { NameId::NONE } else { first };
            assert_eq!(vm.store.get(body, Pawn::AnimAction), Some(Value::Name(action)));
            assert_eq!(vm.state_name(owner), if intercepted { done } else { state });
            assert_eq!(vm.script.states.of(owner).unwrap().finish_anim.is_none(), intercepted);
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
                assert!(state.code.is_none() && state.finish_anim.is_none());
            }
        }
    }
}
