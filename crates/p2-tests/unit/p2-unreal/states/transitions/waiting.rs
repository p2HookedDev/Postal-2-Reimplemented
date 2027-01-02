use super::*;
use crate::classes::Actor;
use Value::{Bool, Float, Int};

mod callbacks;

const ACTOR: &str = "Actor";

#[test]
fn a_redirect_during_a_latent_poll_counts_towards_the_five_state_changes() {
    use crate::ai_move::LatentMove;
    let (mut p, controller, history) = transition_package(CONTROLLER);
    p.property(controller, Actor::LatentFloat.declared().name, PropertyType::Float, 0);
    let begin = p.name(BEGIN);
    let chain = ["First", "Second", "Third", "Fourth", "Fifth", "Sixth"];
    let jump = |code: Script, target: i32| code.native(113).token(Token::NameConst).object(target).token(Token::EndFunctionParms);
    for (index, name) in chain.iter().enumerate() {
        let state = p.state(controller, name);
        let mut code = record(Script::new(), history, index as i32 + 1);
        if let Some(next) = chain.get(index + 1) {
            code = jump(code, p.name(next) as i32);
        }
        p.script(state, code.token(Token::Stop).label_table(&[(begin, 0)]));
    }
    let waiting = p.state(controller, OPEN);
    p.script(waiting, Script::new().token(Token::Stop).label_table(&[(begin, 0)]));
    let fall = p.function(controller, "LongFall", p2_script::flags::FUNC_EVENT);
    let first = p.name(chain[0]) as i32;
    p.script(fall, jump(Script::new(), first).return_void());
    let mut vm = load(&p, "poll-change-budget");
    let class = vm.find_class(PACKAGE, CONTROLLER).unwrap();
    for (start, expected, next) in [(chain[0], 12345, chain[5]), (OPEN, 1234, chain[4])] {
        let id = vm.new_object(class, None);
        vm.init_execution(id);
        let state = vm.intern(start);
        vm.goto_state(id, state, NameId::NONE).unwrap();
        if start == OPEN {
            vm.script.states.set_latent(id, Latent::Move(LatentMove::WaitForLanding));
        }
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.store.get(id, TRACE), Some(Int(expected)), "{start}");
        assert_eq!(vm.state_name(id), vm.intern(next));
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.store.get(id, TRACE), Some(Int(123456)));
    }
}

#[test]
fn stop_waiting_changes_the_sleep_time_until_poll_unless_the_state_overrides_it() {
    const STOP: &str = "StopWaiting";
    const INTERRUPT: &str = "Interrupt";
    let (mut p, base, history) = package();
    let time = p.property(base, Actor::LatentFloat.declared().name, PropertyType::Float, 0);
    let controller = p.class(CONTROLLER, Some(base));
    let stop = p.native_function(controller, STOP, 0);
    let name = p.name(STOP);
    let interrupt = p.function(controller, INTERRUPT, 0);
    p.script(interrupt, Script::new().token(Token::VirtualFunction).object(name as i32).token(Token::EndFunctionParms)
        .token(Token::Return).token(Token::InstanceVariable).object(time));
    let begin = p.name(BEGIN);
    let open = p.state(controller, OPEN);
    let closed = p.state(controller, CLOSED);
    let replacement = p.override_function(closed, STOP, 0, stop);
    p.script(replacement, record(Script::new(), history, 1).return_void());
    for state in [open, closed] {
        let body = record(Script::new().sleep(0.375), history, 2);
        p.script(state, body.token(Token::Stop).label_table(&[(begin, 0)]));
    }

    let mut vm = load(&p, "stop-waiting");
    let class = vm.find_class(PACKAGE, CONTROLLER).unwrap();
    let interrupt = vm.find_function(class, INTERRUPT).unwrap().unwrap();
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (state, remaining, trace) in [(OPEN, -1.0, [0, 2, 2]), (CLOSED, 0.25, [1, 1, 12])] {
            let bot = vm.new_object(class, None);
            vm.init_execution(bot);
            assert!(vm.store.set(bot, Actor::LatentFloat, Float(0.625)));
            assert_eq!(vm.call(&interrupt, Some(bot), class, []).unwrap(), Some(Float(0.625)));
            let state = vm.intern(state);
            vm.goto_state(bot, state, NameId::NONE).unwrap();
            for expected in [0.375, 0.25] {
                vm.tick(bot, 0.125).unwrap();
                assert_eq!(vm.store.get(bot, Actor::LatentFloat), Some(Float(expected)));
            }
            assert_eq!(vm.call(&interrupt, Some(bot), class, []).unwrap(), Some(Float(remaining)));
            assert_eq!(vm.call_native(IN_LATENT, Some(bot), &mut [Int(384)]).unwrap(), Some(Bool(true)));
            assert_eq!(vm.store.get(bot, TRACE), Some(Int(trace[0])));
            vm.tick(bot, 0.125).unwrap();
            assert_eq!(vm.store.get(bot, Actor::LatentFloat), Some(Float(remaining - 0.125)));
            assert_eq!(vm.store.get(bot, TRACE), Some(Int(trace[1])));
            vm.tick(bot, 0.125).unwrap();
            assert_eq!(vm.store.get(bot, TRACE), Some(Int(trace[2])));
            assert_eq!(vm.call_native(IN_LATENT, Some(bot), &mut [Int(0)]).unwrap(), Some(Bool(true)));
        }
    }
}

#[test]
fn sleep_through_an_object_context_suspends_only_the_receiver() {
    const RECEIVER: &str = "Receiver";
    let (mut p, actor, trace) = transition_package(ACTOR);
    p.property(actor, Actor::LatentFloat.declared().name, PropertyType::Float, 0);
    let receiver = p.property(actor, RECEIVER, PropertyType::Object, 0);
    let caller = p.state(actor, OPEN);
    let waiting = p.state(actor, CLOSED);
    let begin = p.name(BEGIN);
    let context = Script::new().token(Token::Context).token(Token::InstanceVariable).object(receiver)
        .word(Script::new().sleep(0.25).offset() as u16).byte(0);
    p.script(caller, record(context.sleep(0.25), trace, 1).token(Token::Stop).label_table(&[(begin, 0)]));
    p.script(waiting, record(Script::new(), trace, 2).token(Token::Stop).label_table(&[(begin, 0)]));
    let mut vm = load(&p, "receiver-sleep");
    let class = vm.find_class(PACKAGE, ACTOR).unwrap();
    let [caller, receiver] = [OPEN, CLOSED].map(|state| {
        let id = vm.new_object(class, None);
        let state = vm.intern(state);
        vm.goto_state(id, state, NameId::NONE).unwrap();
        id
    });
    assert!(vm.store.set(caller, RECEIVER, Value::Object(Some(receiver))));
    vm.tick(caller, 0.125).unwrap();
    assert_eq!(vm.store.get(caller, TRACE), Some(Int(1)));
    assert_eq!(vm.store.get(receiver, Actor::LatentFloat), Some(Float(0.25)));
    vm.tick(receiver, 0.125).unwrap();
    assert_eq!(vm.store.get(receiver, TRACE), Some(Int(0)));
    vm.tick(receiver, 0.125).unwrap();
    assert_eq!(vm.store.get(receiver, TRACE), Some(Int(2)));
}

#[test]
fn a_sleep_whose_argument_changes_state_holds_the_new_state_until_it_expires() {
    let (mut p, actor, history) = transition_package(ACTOR);
    p.property(actor, Actor::LatentFloat.declared().name, PropertyType::Float, 0);
    let [begin, target] = [BEGIN, CLOSED].map(|name| p.name(name));
    let redirect = p.function(actor, REDIRECT, 0);
    p.script(redirect, Script::new().native(113).token(Token::NameConst).object(target as i32).token(Token::EndFunctionParms)
        .token(Token::Return).token(Token::FloatConst).int(0.25_f32.to_bits() as i32));
    let abandoned = p.state(actor, OPEN);
    let wait = Script::new().native(256).token(Token::FinalFunction).object(redirect)
        .token(Token::EndFunctionParms).token(Token::EndFunctionParms);
    p.script(abandoned, record(wait, history, 9).token(Token::Stop).label_table(&[(begin, 0)]));
    let entered = p.state(actor, CLOSED);
    p.script(entered, record(Script::new(), history, 1).token(Token::Stop).label_table(&[(begin, 0)]));
    let mut vm = load(&p, "redirected-sleep");
    let class = vm.find_class(PACKAGE, ACTOR).unwrap();
    let [open, closed] = [OPEN, CLOSED].map(|name| vm.intern(name));
    let id = vm.new_object(class, None);
    vm.goto_state(id, open, NameId::NONE).unwrap();
    for (tick, (remaining, action, trace)) in [(0.25, 384, 0), (0.125, 384, 0), (0.0, 0, 1), (0.0, 0, 1)].into_iter().enumerate() {
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.state_name(id), closed);
        assert_eq!(vm.store.get(id, TRACE), Some(Int(trace)), "tick {tick}");
        assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Float(remaining)), "tick {tick}");
        assert_eq!(vm.call_native(IN_LATENT, Some(id), &mut [Int(action)]).unwrap(), Some(Bool(true)), "tick {tick}");
    }
}

#[test]
fn sleep_without_code_stays_visible_until_a_label_or_state_change() {
    let (mut p, actor, history) = transition_package(ACTOR);
    p.property(actor, Actor::LatentFloat.declared().name, PropertyType::Float, 0);
    let controller = p.class(CONTROLLER, Some(actor));
    let state = p.state(controller, OPEN);
    let begin = p.name(BEGIN);
    p.script(state, record(Script::new(), history, 1).token(Token::Stop).label_table(&[(begin, 0)]));
    let mut vm = load(&p, "stopped-receiver");
    let class = vm.find_class(PACKAGE, CONTROLLER).unwrap();
    let open = vm.intern(OPEN);
    let id = vm.new_object(class, None);
    vm.init_execution(id);
    for expected in [1, 11] {
        assert_eq!(vm.call_native("Sleep", Some(id), &mut [Float(0.25)]).unwrap(), None);
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Float(0.25)));
        assert_eq!(vm.call_native(IN_LATENT, Some(id), &mut [Int(384)]).unwrap(), Some(Bool(true)));
        vm.goto_state(id, open, NameId::NONE).unwrap();
        assert_eq!(vm.call_native(IN_LATENT, Some(id), &mut [Int(0)]).unwrap(), Some(Bool(true)));
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.store.get(id, TRACE), Some(Int(expected)));
    }
}
