use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_PARM};
use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};

use super::{Event, Latent, fixture_tests::load, probe_bit};
use crate::{FunctionProfiling, NameId, Value};

mod first_step;
mod probes;
mod roles;
mod sight;
mod waiting;

const PACKAGE: &str = "Fixture";
const CONTINUE: &str = "Continue";
const CONTROLLER: &str = "Controller";
const IN_LATENT: &str = "InLatentExecution";
const PAWN: &str = "Pawn";
const JUMP: &str = "Jump";
const TOUCH: &str = "Touch";
const TRACE: &str = "History";
const BEGIN: &str = "Begin";
const ENTER: &str = "BeginState";
const EXIT: &str = "EndState";
const DOOR: &str = "Door";
const OPEN: &str = "Open";
const CLOSED: &str = "Closed";
const REDIRECT: &str = "Redirect";
const DELETED: &str = "bDeleteMe";

fn package() -> (PackageBuilder, i32, i32) {
    transition_package(DOOR)
}

fn transition_package(base: &str) -> (PackageBuilder, i32, i32) {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(base, None);
    let history = p.int_property(class, TRACE, 0);
    for (name, index) in [("Multiply_IntInt", 144), ("Add_IntInt", 146)] {
        let op = p.native_function(class, name, index);
        p.int_property(op, "A", CPF_PARM);
        p.int_property(op, "B", CPF_PARM);
    }
    let goto = p.native_function(class, "GotoState", 113);
    for name in ["NewState", "Label"] {
        p.property(goto, name, PropertyType::Name, CPF_PARM | CPF_OPTIONAL_PARM);
    }
    let sleep = p.native_function(class, "Sleep", 256);
    p.property(sleep, "Seconds", PropertyType::Float, CPF_PARM);
    (p, class, history)
}

fn declare_latent_check(p: &mut PackageBuilder, controller: i32) -> i32 {
    use p2_script::flags::{CPF_RETURN_PARM, FUNC_NATIVE};

    let check = p.function(controller, IN_LATENT, FUNC_NATIVE);
    p.int_property(check, "Number", CPF_PARM);
    p.property(check, "ReturnValue", PropertyType::Bool, CPF_PARM | CPF_RETURN_PARM);
    check
}

fn if_field(code: Script, field: i32, body: impl Fn(Script) -> Script) -> Script {
    let branch = |s: Script, end| body(s.token(Token::JumpIfNot).word(end).token(Token::InstanceVariable).object(field));
    let end = code.offset() + branch(Script::new(), 0).offset();
    branch(code, u16::try_from(end).unwrap())
}

fn record(code: Script, history: i32, digit: i32) -> Script {
    code.token(Token::Let).token(Token::InstanceVariable).object(history)
        .byte(146).byte(144).token(Token::InstanceVariable).object(history)
        .token(Token::IntConst).int(10).token(Token::EndFunctionParms)
        .token(Token::IntConst).int(digit).token(Token::EndFunctionParms)
}

fn handler(p: &mut PackageBuilder, state: i32, event: &str, body: Script) {
    p.probe(state, probe_bit(event).unwrap());
    let f = p.function(state, event, 0);
    p.script(f, body.token(Token::Return).token(Token::Nothing));
}

#[test]
fn interaction_initialize_discards_the_old_frame_before_the_callback_enters_a_state() {
    let interaction = "Interaction";
    let (mut p, class, history) = transition_package(interaction);
    let open = p.state(class, OPEN);
    let target = p.name(OPEN);
    let initialized = p.function(class, "Initialized", p2_script::flags::FUNC_EVENT);
    p.script(initialized, record(Script::new(), history, 1)
        .byte(113).token(Token::NameConst).object(target as i32).token(Token::EndFunctionParms)
        .token(Token::Return).token(Token::Nothing));
    handler(&mut p, open, ENTER, record(Script::new(), history, 2));
    handler(&mut p, open, EXIT, record(Script::new(), history, 9));
    let mut vm = load(&p, "interaction-initialize");
    let class = vm.find_class(PACKAGE, interaction).unwrap();
    let open = vm.intern(OPEN);
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        let object = vm.new_object(class, None);
        for expected in [12, 1212] {
            vm.script.states.set_latent(object, Latent::Sleep(3.0));
            vm.script.states.set_probes_disabled(object, u64::MAX);
            assert_eq!(vm.call_native("Initialize", Some(object), &mut []).unwrap(), None);
            assert_eq!(vm.store.get(object, TRACE), Some(Value::Int(expected)));
            assert_eq!(vm.state_name(object), open);
            assert_eq!(vm.script.states.latent(object), Latent::Idle);
            assert_eq!(vm.script.states.probes_disabled(object), 0);
        }
    }
}

#[test]
fn nested_transition_preempts_the_outer_label_and_preserves_event_order() {
    for redirect_from in [ENTER, EXIT] {
        let (mut p, class, history) = package();
        let start = p.state(class, CLOSED);
        let middle = p.state(class, OPEN);
        let end = p.state(class, REDIRECT);
        let begin = p.name(BEGIN);
        let target = p.name(REDIRECT);
        let label = p.name(CONTINUE);
        for (state, event, digit) in [(start, ENTER, 1), (start, EXIT, 2), (middle, ENTER, 3), (middle, EXIT, 4), (end, ENTER, 5)] {
            let mut body = record(Script::new(), history, digit);
            if (state == start && event == EXIT && redirect_from == EXIT) || (state == middle && event == ENTER && redirect_from == ENTER) {
                body = body.byte(113).token(Token::NameConst).object(target as i32)
                    .token(Token::NameConst).object(label as i32).token(Token::EndFunctionParms);
            }
            handler(&mut p, state, event, body);
        }
        let code = record(Script::new(), history, 9).token(Token::Stop);
        let resume = code.offset();
        p.script(end, record(code, history, 6).token(Token::Stop).label_table(&[(begin, 0), (label, resume)]));
        let mut vm = load(&p, "reentrant-transition");
        let class = vm.find_class(PACKAGE, DOOR).unwrap();
        let [closed, open, redirect] = [CLOSED, OPEN, REDIRECT].map(|s| vm.intern(s));
        for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
            vm.profile_functions(mode);
            let door = vm.new_object(class, None);
            vm.init_execution(door);
            vm.goto_state(door, closed, NameId::NONE).unwrap();
            vm.goto_state(door, open, NameId::NONE).unwrap();
            let trace = if redirect_from == EXIT { 125 } else { 12345 };
            assert_eq!(vm.store.get(door, TRACE), Some(Value::Int(trace)));
            assert_eq!(vm.state_name(door), redirect);
            assert_eq!(vm.script.states.of(door).unwrap().code, Some(2));
            vm.tick(door, 0.125).unwrap();
            assert_eq!(vm.store.get(door, TRACE), Some(Value::Int(trace * 10 + 6)));
            assert_eq!(vm.script.states.of(door).unwrap().code, None);
        }
    }
}

#[test]
fn inherited_labels_keep_child_dispatch_and_same_state_jumps_cancel_sleep() {
    let (mut p, class, history) = package();
    let base = p.state(class, "Base");
    let child = p.derived_state(class, OPEN, base);
    let begin = p.name(BEGIN);
    let label = p.name(CONTINUE);
    handler(&mut p, base, ENTER, record(Script::new(), history, 1));
    p.probe(child, probe_bit(ENTER).unwrap());
    handler(&mut p, child, "Timer", record(Script::new(), history, 2));
    let ignored = p.function(class, TOUCH, 0);
    p.script(ignored, record(Script::new(), history, 9).token(Token::Return).token(Token::Nothing));
    let code = Script::new().sleep(1.0);
    let code = record(code, history, 8).token(Token::Stop);
    let resume = code.offset();
    p.script(base, record(code, history, 3).token(Token::Stop).label_table(&[(begin, 0), (label, resume)]));
    let jump = p.function(class, JUMP, 0);
    p.script(jump, Script::new().byte(113).token(Token::Nothing).token(Token::NameConst).object(label as i32)
        .token(Token::EndFunctionParms).token(Token::Return).token(Token::Nothing));
    let mut vm = load(&p, "inherited-transition");
    let class = vm.find_class(PACKAGE, DOOR).unwrap();
    let door = vm.new_object(class, None);
    vm.init_execution(door);
    let open = vm.intern(OPEN);
    vm.goto_state(door, open, NameId::NONE).unwrap();
    vm.tick(door, 0.125).unwrap();
    let state = vm.script.states.of(door).unwrap();
    assert_eq!((state.code, state.latent), (Some(1), Latent::Sleep(1.0)));
    assert_ne!(state.state, state.code_state);
    vm.event(door, Event::Touch, []).unwrap();
    vm.event(door, Event::Timer, []).unwrap();
    vm.event(door, JUMP, []).unwrap();
    assert_eq!(vm.state_name(door), open);
    let state = vm.script.states.of(door).unwrap();
    assert_eq!((state.code, state.latent), (Some(3), Latent::Idle));
    vm.tick(door, 0.125).unwrap();
    vm.tick(door, 2.0).unwrap();
    assert_eq!(vm.store.get(door, TRACE), Some(Value::Int(123)));
    assert_eq!(vm.script.states.of(door).unwrap().code, None);
}

#[test]
fn sleep_wakes_strictly_below_half_a_tick_and_only_once() {
    let (mut p, class, history) = package();
    let begin = p.name(BEGIN);
    let cases = [("Zero", 0.0_f32, 1), ("Negative", -1.0, 1), ("Below", 0.15625, 1), ("Tie", 0.1875, 2)];
    for (name, seconds, _) in cases {
        let state = p.state(class, name);
        let code = Script::new().sleep(seconds);
        p.script(state, record(code, history, 1).token(Token::Stop).label_table(&[(begin, 0)]));
    }
    let mut vm = load(&p, "sleep-threshold");
    let class = vm.find_class(PACKAGE, DOOR).unwrap();
    for (name, _, wake) in cases {
        let door = vm.new_object(class, None);
        let state = vm.intern(name);
        vm.goto_state(door, state, NameId::NONE).unwrap();
        for tick in 0..4 {
            vm.tick(door, 0.125).unwrap();
            assert_eq!(vm.store.get(door, TRACE), Some(Value::Int(i32::from(tick >= wake))), "{name} tick {tick}");
            assert_eq!(vm.script.states.of(door).unwrap().code, (tick < wake).then_some(1));
        }
    }
}

#[test]
fn a_skipped_state_keeps_its_sleep_and_ignores_masked_class_events() {
    let (mut p, class, history) = package();
    handler(&mut p, class, TOUCH, record(Script::new(), history, 9));
    let state = p.state(class, CLOSED);
    let begin = p.name(BEGIN);
    let code = Script::new().sleep(0.25);
    p.script(state, record(code, history, 1).token(Token::Stop).label_table(&[(begin, 0)]));
    let mut vm = load(&p, "skipped-state");
    let class = vm.find_class(PACKAGE, DOOR).unwrap();
    let [first, skipped] = [(); 2].map(|()| vm.new_object(class, None));
    let closed = vm.intern(CLOSED);
    for door in [first, skipped] {
        vm.init_execution(door);
        vm.goto_state(door, closed, NameId::NONE).unwrap();
        vm.tick(door, 0.125).unwrap();
    }
    vm.event(skipped, Event::Touch, []).unwrap();
    vm.tick(first, 0.125).unwrap();
    vm.tick(first, 0.125).unwrap();
    assert_eq!(vm.store.get(first, TRACE), Some(Value::Int(1)));
    assert_eq!(vm.script.states.of(skipped).unwrap().latent, Latent::Sleep(0.25));
    vm.tick(skipped, 0.125).unwrap();
    assert_eq!(vm.store.get(skipped, TRACE), Some(Value::Int(0)));
    vm.goto_state(skipped, NameId::NONE, NameId::NONE).unwrap();
    vm.event(skipped, Event::Touch, []).unwrap();
    vm.tick(skipped, 1.0).unwrap();
    assert_eq!(vm.store.get(skipped, TRACE), Some(Value::Int(9)));
}

#[test]
fn finish_interpolation_and_zero_sleep_each_yield_until_their_own_poll() {
    use crate::classes::Actor;

    let (mut p, base, history) = package();
    let controller = p.class(CONTROLLER, Some(base));
    p.property(controller, Actor::bInterpolating.declared().name, PropertyType::Bool, 0);
    p.native_function(base, "FinishInterpolation", 301);
    let state = p.state(controller, OPEN);
    let begin = p.name(BEGIN);
    let wait = Script::new().native(301).token(Token::EndFunctionParms);
    let body = record(wait, history, 1).sleep(0.0);
    p.script(state, record(body, history, 2).token(Token::Stop).label_table(&[(begin, 0)]));
    let mut vm = load(&p, "interpolation-sleep");
    let class = vm.find_class(PACKAGE, CONTROLLER).unwrap();
    let open = vm.intern(OPEN);
    for moving_ticks in [0, 2] {
        let actor = vm.new_object(class, None);
        vm.goto_state(actor, open, NameId::NONE).unwrap();
        let waits = std::iter::repeat_n((302, 0), moving_ticks.max(1));
        for (tick, (action, trace)) in waits.chain([(384, 1), (0, 12), (0, 12)]).enumerate() {
            assert!(vm.store.set(actor, Actor::bInterpolating, Value::Bool(tick < moving_ticks)));
            vm.tick(actor, 0.125).unwrap();
            assert_eq!(vm.call_native(IN_LATENT, Some(actor), &mut [Value::Int(action)]).unwrap(), Some(Value::Bool(true)));
            assert_eq!(vm.store.get(actor, TRACE), Some(Value::Int(trace)));
        }
    }
}

#[test]
fn animation_and_movement_resume_only_the_current_state() {
    use crate::{classes, enums::EDrawType};

    let (mut p, class, history) = package();
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, PropertyType::Float, 0);
    }
    let pawn = p.class(PAWN, None);
    p.property(pawn, "Location", PropertyType::Struct(vector), 0);
    p.property(pawn, CONTROLLER, PropertyType::Object, 0);
    p.property(pawn, "Mesh", PropertyType::Object, 0);
    p.property(pawn, "DrawType", PropertyType::Byte, 0);
    let controller = p.class(CONTROLLER, Some(class));
    p.property(controller, PAWN, PropertyType::Object, 0);
    p.property(controller, "Destination", PropertyType::Struct(vector), 0);
    p.property(controller, "MoveTimer", PropertyType::Float, 0);
    let finish = p.native_function(controller, "FinishAnim", 261);
    p.int_property(finish, "Channel", CPF_PARM | CPF_OPTIONAL_PARM);
    let movement = p.native_function(controller, "MoveTo", 500);
    p.property(movement, "NewDestination", PropertyType::Struct(vector), CPF_PARM);
    let active = p.state(controller, OPEN);
    let cancel = p.state(controller, CLOSED);
    let begin = p.name(BEGIN);
    let body = Script::new().native(261).token(Token::IntConst).int(1).token(Token::EndFunctionParms);
    let body = record(body, history, 1).native(500).token(Token::VectorConst)
        .int(100.0_f32.to_bits() as i32).int(0).int(0).token(Token::EndFunctionParms);
    p.script(active, record(body, history, 2).token(Token::Stop).label_table(&[(begin, 0)]));
    p.script(cancel, record(Script::new(), history, 3).token(Token::Stop).label_table(&[(begin, 0)]));
    let mut vm = load(&p, "latent-continuations");
    let pawn = vm.find_class(PACKAGE, PAWN).unwrap();
    let controller = vm.find_class(PACKAGE, CONTROLLER).unwrap();
    let mesh = vm.stub("Fixture.Body", p2_assets::SKELETAL_MESH_CLASS);
    let sequence = vm.intern("Wave");
    let [open, closed] = [OPEN, CLOSED].map(|s| vm.intern(s));
    for cancel_at in [None, Some(1), Some(3)] {
        let actor = vm.new_object(pawn, None);
        let owner = vm.new_object(controller, None);
        vm.store.set(owner, classes::Controller::Pawn, Value::Object(Some(actor)));
        vm.store.set(actor, classes::Pawn::Controller, Value::Object(Some(owner)));
        vm.store.set(actor, classes::Actor::Mesh, Value::Object(Some(mesh)));
        vm.store.set(actor, classes::Actor::DrawType, Value::Byte(EDrawType::Mesh as u8));
        let channel = vm.valid_channel(actor, 1).unwrap();
        channel.sequence = sequence;
        channel.rate = 1.0;
        channel.last = 0.75;
        channel.looping = true;
        vm.goto_state(owner, open, NameId::NONE).unwrap();
        for _ in 0..2 {
            vm.tick(owner, 0.125).unwrap();
            let state = vm.script.states.of(owner).unwrap();
            assert_eq!((state.code, state.latent), (Some(1), Latent::Animation(owner, 1)));
            assert!(!vm.channel(actor, 1).unwrap().looping);
        }
        if cancel_at == Some(1) {
            vm.goto_state(owner, closed, NameId::NONE).unwrap();
        }
        vm.channel_mut(actor, 1).unwrap().frame = 0.75;
        if cancel_at != Some(1) {
            for _ in 0..2 {
                vm.tick(owner, 0.125).unwrap();
                let state = vm.script.states.of(owner).unwrap();
                assert_eq!(state.code, Some(3));
                assert!(matches!(state.latent, Latent::Move(_)));
                assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(1)));
            }
            if cancel_at == Some(3) {
                vm.goto_state(owner, closed, NameId::NONE).unwrap();
            }
        }
        vm.store.set_vector(actor, classes::Actor::Location, p2_math::Vector::new(100.0, 0.0, 0.0));
        for _ in 0..2 {
            vm.tick(owner, 0.125).unwrap();
            let state = vm.script.states.of(owner).unwrap();
            assert!(state.code.is_none() && state.latent == Latent::Idle);
            let expected = match cancel_at { None => 12, Some(1) => 3, _ => 13 };
            assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(expected)));
        }
    }
}

#[test]
fn move_preparation_observes_the_active_wait_and_can_redirect_the_controller() {
    use crate::classes::{Controller, NavigationPoint, Pawn};

    const POINT: &str = "NavigationPoint";
    const SEEN: &str = "Seen";
    const REPLACEMENT: &str = "Replacement";
    const EXPECTED: &str = "ExpectedAction";
    let (mut p, base, history) = package();
    let pawn = p.class(PAWN, None);
    p.property(pawn, CONTROLLER, PropertyType::Object, 0);
    p.property(pawn, "NextPathRadius", PropertyType::Float, 0);
    let point = p.class(POINT, None);
    let receiver = p.property(point, CONTROLLER, PropertyType::Object, 0);
    p.property(point, "bSpecialMove", PropertyType::Bool, 0);
    let controller = p.class(CONTROLLER, Some(base));
    let controlled = p.property(controller, PAWN, PropertyType::Object, 0);
    let replacement = p.property(controller, REPLACEMENT, PropertyType::Object, 0);
    p.property(controller, Controller::bPreparingMove.declared().name, PropertyType::Bool, 0);
    p.property(controller, Controller::MoveTimer.declared().name, PropertyType::Float, 0);
    let goal = p.property(controller, "MoveTarget", PropertyType::Object, 0);
    let seen = p.property(controller, SEEN, PropertyType::Bool, 0);
    let redirect = p.property(controller, REDIRECT, PropertyType::Bool, 0);
    let number = p.int_property(controller, EXPECTED, 0);
    let check = declare_latent_check(&mut p, controller);
    let closed = p.name(CLOSED);
    let inspect = p.function(controller, "InspectMove", 0);
    let code = Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(seen)
        .token(Token::FinalFunction).object(check).token(Token::InstanceVariable).object(number).token(Token::EndFunctionParms);
    let code = record(code, history, 1).token(Token::Let).token(Token::InstanceVariable).object(controlled)
        .token(Token::InstanceVariable).object(replacement);
    let code = if_field(code, redirect, |s| s.byte(113).token(Token::NameConst).object(closed as i32).token(Token::EndFunctionParms));
    p.script(inspect, code.return_void());
    let prepare = p.function(point, "SuggestMovePreparation", 0);
    p.property(prepare, "Other", PropertyType::Object, CPF_PARM);
    p.script(prepare, Script::new().token(Token::Context).token(Token::InstanceVariable).object(receiver)
        .word(6).byte(0).token(Token::FinalFunction).object(inspect).token(Token::EndFunctionParms)
        .token(Token::Return).token(Token::True));
    let begin = p.name(BEGIN);
    let cancel = p.state(controller, CLOSED);
    p.script(cancel, record(Script::new(), history, 3).token(Token::Stop).label_table(&[(begin, 0)]));
    for (name, index, state) in [("MoveToward", 502, OPEN), ("MoveTowardWithRadius", 1277, CONTINUE)] {
        let movement = p.native_function(controller, name, index);
        p.property(movement, "NewTarget", PropertyType::Object, CPF_PARM);
        let active = p.state(controller, state);
        let body = Script::new().token(Token::FinalFunction).object(movement)
            .token(Token::InstanceVariable).object(goal).token(Token::EndFunctionParms);
        p.script(active, record(body, history, 2).token(Token::Stop).label_table(&[(begin, 0)]));
    }
    let mut vm = load(&p, "move-preparation");
    let [bot, body, node] = [CONTROLLER, PAWN, POINT].map(|name| vm.find_class(PACKAGE, name).unwrap());
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (name, action) in [(OPEN, 503), (CONTINUE, 1278)] {
            let state = vm.intern(name);
            for redirect in [false, true] {
                let [owner, actor, target] = [bot, body, node].map(|class| vm.new_object(class, None));
                let replacement = if redirect { actor } else { vm.new_object(body, None) };
                assert!(vm.store.set(owner, REPLACEMENT, Value::Object(Some(replacement))));
                for moving in [actor, replacement] {
                    assert!(vm.store.set(moving, Pawn::Controller, Value::Object(Some(owner))));
                    assert!(vm.store.set(moving, Pawn::NextPathRadius, Value::Float(42.0)));
                }
                assert!(vm.store.set(owner, Controller::Pawn, Value::Object(Some(actor))));
                assert!(vm.store.set(target, CONTROLLER, Value::Object(Some(owner))));
                assert!(vm.store.set(target, NavigationPoint::bSpecialMove, Value::Bool(true)));
                assert!(vm.store.set(owner, Controller::MoveTarget, Value::Object(Some(target))));
                assert!(vm.store.set(owner, Controller::bPreparingMove, Value::Bool(true)));
                assert!(vm.store.set(owner, REDIRECT, Value::Bool(redirect)));
                assert!(vm.store.set(owner, EXPECTED, Value::Int(action)));
                vm.init_execution(owner);
                vm.goto_state(owner, state, NameId::NONE).unwrap();
                vm.tick(owner, 0.125).unwrap();
                assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(if redirect { 13 } else { 1 })));
                assert_eq!(vm.store.get(owner, SEEN), Some(Value::Bool(true)), "{name}");
                assert_eq!(matches!(vm.script.states.of(owner).unwrap().latent, Latent::Move(_)), !redirect);
                assert_eq!(vm.store.get(owner, Controller::Pawn), Some(Value::Object(Some(replacement))));
                assert_eq!(vm.store.get(replacement, Pawn::NextPathRadius), Some(Value::Float(0.0)));
                if actor != replacement {
                    assert_eq!(vm.store.get(actor, Pawn::NextPathRadius), Some(Value::Float(42.0)));
                }
                assert!(vm.store.set(owner, Controller::MoveTimer, Value::Float(-1.0)));
                vm.tick(owner, 0.125).unwrap();
                assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(if redirect { 13 } else { 12 })));
                assert_eq!(vm.script.states.of(owner).unwrap().latent, Latent::Idle);
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn deleted_objects_never_step_the_next_statement_or_resume_a_wait() {
    let (mut p, class, history) = package();
    let deleted = p.property(class, DELETED, PropertyType::Bool, 0);
    let begin = p.name(BEGIN);
    let remove = Script::new().token(Token::LetBool).token(Token::BoolVariable).token(Token::InstanceVariable).object(deleted).token(Token::True);
    let wait = Script::new().sleep(0.0);
    for (name, body) in [(OPEN, remove), (CLOSED, wait)] {
        let state = p.state(class, name);
        p.script(state, record(body, history, 9).token(Token::Stop).label_table(&[(begin, 0)]));
    }
    let mut vm = load(&p, "deleted-state");
    let class = vm.find_class(PACKAGE, DOOR).unwrap();
    for name in [OPEN, CLOSED] {
        let door = vm.new_object(class, None);
        let state = vm.intern(name);
        vm.goto_state(door, state, NameId::NONE).unwrap();
        vm.tick(door, 0.125).unwrap();
        if name == CLOSED {
            assert!(vm.store.set(door, DELETED, Value::Bool(true)));
        }
        assert!(vm.store.is_deleted(door));
        vm.tick(door, 0.125).unwrap();
        assert_eq!(vm.store.get(door, TRACE), Some(Value::Int(0)), "{name}");
    }
}
