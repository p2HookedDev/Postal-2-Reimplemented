use super::*;
use Value::{Bool, Int, Name};

const SLIDING: &str = "Sliding";
const MISSING: &str = "Missing";
const TICK: &str = "Tick";
const BASE: &str = "Base";
const ACTIVE: &str = "Current";
const IN_STATE: &str = "Matches";
const ENABLE: &str = "Unmute";
const DISABLE: &str = "Mute";

#[test]
fn indexed_native_is_callable_but_cannot_be_entered_as_an_engine_event() {
    let (mut p, class, _) = package();
    p.state(class, OPEN);
    let open = p.name(OPEN) as i32;
    let jump = p.function(class, JUMP, 0);
    p.script(jump, Script::new().native(113).token(Token::NameConst).object(open).token(Token::EndFunctionParms).return_void());
    let mut vm = load(&p, "indexed-event");
    let class = vm.find_class(PACKAGE, DOOR).unwrap();
    let door = vm.new_object(class, None);
    vm.init_execution(door);
    let open = vm.intern(OPEN);
    let goto = "GotoState";
    let function = vm.find_function(class, goto).unwrap().unwrap();
    assert_eq!(function.native, 113);
    vm.event(door, goto, [Name(open)]).unwrap();
    assert_eq!(vm.state_name(door), NameId::NONE);
    assert!(vm.event_outs(door, goto, vec![Name(open)]).unwrap().is_none());
    vm.event(door, JUMP, []).unwrap();
    assert_eq!(vm.state_name(door), open);
}

#[test]
fn failed_goto_reports_the_caller_receiver_and_both_names() {
    let (mut p, class, _) = package();
    p.state(class, OPEN);
    const TARGET: &str = "Target";
    let target = p.property(class, TARGET, PropertyType::Object, 0);
    for (entry, state) in [(JUMP, MISSING), (REDIRECT, OPEN)] {
        let f = p.function(class, entry, 0);
        let [state, label] = [state, CONTINUE].map(|s| p.name(s) as i32);
        p.script(f, Script::new().token(Token::Context).token(Token::InstanceVariable).object(target).word(12).byte(0)
            .native(113).token(Token::NameConst).object(state).token(Token::NameConst).object(label).token(Token::EndFunctionParms).return_void());
    }
    let mut vm = load(&p, "state-diagnostic");
    let class = vm.find_class(PACKAGE, DOOR).unwrap();
    let caller = vm.new_object(class, Some("Caller"));
    let receiver = vm.new_object(class, Some("Receiver"));
    assert!(vm.store.set(caller, TARGET, Value::Object(Some(receiver))));
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for suppress in ["", "eRRoR"] {
            let mut config = p2_package::Ini::default();
            config.set("Core.System", "Suppress", suppress);
            vm.add_config("System", config);
            for (entry, state, reason) in [(JUMP, MISSING, "State"), (REDIRECT, OPEN, "Label")] {
                if entry == REDIRECT {
                    vm.init_execution(receiver);
                }
                let f = vm.find_function(class, entry).unwrap().unwrap();
                let start = vm.diagnostics.log.len();
                vm.call(&f, Some(caller), class, []).unwrap();
                let lines = &vm.diagnostics.log[start..];
                if suppress.is_empty() {
                    assert_eq!(lines.len(), 1);
                    let from = &vm.store.object(caller).path;
                    let to = &vm.store.object(receiver).path;
                    assert_eq!(lines[0], format!("Error: Door {from} (Function Fixture.Door.{entry}:0015) Door {to}: GotoState ({state}::Continue) FAILED ({reason} not found)"));
                } else {
                    assert!(lines.is_empty());
                }
            }
        }
    }
}

#[test]
fn an_end_state_redirect_preempts_the_missing_state_error() {
    let (mut p, class, _) = package();
    let closed = p.state(class, CLOSED);
    p.state(class, OPEN);
    let open = p.name(OPEN) as i32;
    handler(&mut p, closed, EXIT, Script::new().native(113).token(Token::NameConst).object(open).token(Token::EndFunctionParms));
    let mut vm = load(&p, "state-redirect-missing");
    let class = vm.find_class(PACKAGE, DOOR).unwrap();
    let door = vm.new_object(class, None);
    vm.init_execution(door);
    let [closed, open, missing] = [CLOSED, OPEN, MISSING].map(|s| vm.intern(s));
    vm.goto_state(door, closed, NameId::NONE).unwrap();
    let start = vm.diagnostics.log.len();
    vm.goto_state(door, missing, NameId::NONE).unwrap();
    assert_eq!(vm.state_name(door), open);
    assert!(vm.diagnostics.log[start..].is_empty());
}

#[test]
fn indexed_state_queries_and_probe_changes_follow_the_receiving_frame() {
    let (mut p, class, history) = package();
    let derived = p.class(SLIDING, Some(class));
    let base = p.state(class, BASE);
    let child = p.derived_state(class, OPEN, base);
    let tick = p.name(TICK);
    for (name, index, entry) in [("GetStateName", 284, ACTIVE), ("IsInState", 281, IN_STATE), ("Enable", 117, ENABLE), ("Disable", 118, DISABLE)] {
        let native = p.native_function(class, name, index);
        let f = p.function(class, entry, 0);
        let query = matches!(entry, ACTIVE | IN_STATE);
        let mut code = if query { Script::new().token(Token::Return) } else { Script::new() }.native(index);
        if entry != ACTIVE {
            p.property(native, "Target", PropertyType::Name, CPF_PARM);
            let arg = p.property(f, "Input", PropertyType::Name, CPF_PARM);
            code = code.token(Token::LocalVariable).object(arg);
        }
        code = code.token(Token::EndFunctionParms);
        p.script(f, if query { code } else { code.return_void() });
    }
    handler(&mut p, derived, TOUCH, record(Script::new(), history, 9));
    p.ignore(child, probe_bit(TOUCH).unwrap());
    handler(&mut p, child, TICK, record(Script::new(), history, 2));
    handler(&mut p, child, ENTER, Script::new().native(118).token(Token::NameConst).object(tick as i32).token(Token::EndFunctionParms));
    let mut vm = load(&p, "indexed-probes");
    let class = vm.find_class(PACKAGE, SLIDING).unwrap();
    let [door, sliding, open, parent, touch, tick] = [DOOR, SLIDING, OPEN, BASE, TOUCH, TICK].map(|s| vm.intern(s));
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        let receiver = vm.new_object(class, None);
        let call = |vm: &mut crate::Vm<_>, entry: &str, arg: Option<NameId>| {
            let f = vm.find_function(class, entry).unwrap().unwrap();
            vm.call(&f, Some(receiver), class, arg.map(Name)).unwrap()
        };
        assert_eq!(call(&mut vm, ACTIVE, None), Some(Name(NameId::NONE)));
        assert_eq!(call(&mut vm, IN_STATE, Some(door)), Some(Bool(false)));
        let warnings = vm.diagnostics.log.len();
        call(&mut vm, DISABLE, Some(touch));
        vm.init_execution(receiver);
        call(&mut vm, ENABLE, Some(door));
        assert_eq!(vm.diagnostics.log.len(), warnings + 2);
        assert_eq!(call(&mut vm, ACTIVE, None), Some(Name(sliding)));
        assert_eq!(call(&mut vm, IN_STATE, Some(door)), Some(Bool(true)));
        vm.goto_state(receiver, open, NameId::NONE).unwrap();
        assert_eq!(call(&mut vm, ACTIVE, None), Some(Name(open)));
        for name in [parent, open, door] {
            assert_eq!(call(&mut vm, IN_STATE, Some(name)), Some(Bool(name != door)));
        }
        call(&mut vm, ENABLE, Some(touch));
        vm.event(receiver, TOUCH, []).unwrap();
        vm.event(receiver, TICK, []).unwrap();
        assert_eq!(vm.store.get(receiver, TRACE), Some(Int(0)));
        call(&mut vm, ENABLE, Some(tick));
        vm.event(receiver, TICK, []).unwrap();
        assert_eq!(vm.store.get(receiver, TRACE), Some(Int(2)));
    }
}

#[test]
fn goto_state_compares_against_the_state_before_argument_side_effects() {
    let (mut p, class, _) = package();
    p.state(class, CLOSED);
    p.state(class, OPEN);
    let [open, closed, missing] = [OPEN, CLOSED, MISSING].map(|s| p.name(s) as i32);
    let change = p.function(class, REDIRECT, 0);
    p.script(change, Script::new().native(113).token(Token::NameConst).object(open).token(Token::Nothing)
        .token(Token::EndFunctionParms).token(Token::Return).token(Token::NameConst).object(closed));
    let jump = p.function(class, JUMP, 0);
    p.script(jump, Script::new().native(113).token(Token::FinalFunction).object(change).token(Token::EndFunctionParms)
        .token(Token::NameConst).object(missing).token(Token::EndFunctionParms).return_void());
    let mut vm = load(&p, "state-argument");
    let class = vm.find_class(PACKAGE, DOOR).unwrap();
    let f = vm.find_function(class, JUMP).unwrap().unwrap();
    let [closed, open] = [CLOSED, OPEN].map(|s| vm.intern(s));
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        let door = vm.new_object(class, None);
        vm.init_execution(door);
        vm.goto_state(door, closed, NameId::NONE).unwrap();
        let warnings = vm.diagnostics.log.len();
        vm.call(&f, Some(door), class, []).unwrap();
        assert_eq!(vm.state_name(door), open);
        assert_eq!(vm.diagnostics.log.len(), warnings + 1);
        assert!(vm.diagnostics.log.last().unwrap().contains(MISSING));
    }
}
