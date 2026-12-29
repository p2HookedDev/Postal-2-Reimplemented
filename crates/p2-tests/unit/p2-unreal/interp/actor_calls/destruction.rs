use super::*;

const REPORT: &str = "Report";
const REMOVE: &str = "Remove";
const PENDING: &str = "PendingOnDestroy";
const OLD_OWNER: &str = "OwnerOnLoss";
const EXIT_OWNER: &str = "OwnerOnExit";
const DIRTY: &str = "DirtyOnExit";
const END: &str = "EndState";
const DESTROYED: &str = "Destroyed";
const LOST: &str = "LostChild";
const EXIT: &str = "UnTouch";
const ERROR_LINE: &str = "Log: Thing Transient.Thing0 (Function Fixture.Thing.Report:0011) stop";

fn destruction_package() -> PackageBuilder {
    let (mut p, actor, class, _) = trace_package();
    p.property(actor, "bStatic", Ty::Bool, 0);
    p.property(actor, NO_DELETE, Ty::Bool, 0);
    let pending = p.property(actor, "bPendingDelete", Ty::Bool, 0);
    let owner = p.property(actor, "Owner", Ty::Object, 0);
    let dirty = p.property(actor, "bNetDirty", Ty::Bool, 0);
    p.array_property(actor, "Touching", Ty::Object, 0);
    let log = p.native_function(actor, "Log", 231);
    let error = p.native_function(actor, "Error", 233);
    for f in [log, error] {
        p.property(f, "S", Ty::Str, CPF_PARM);
    }
    let destroy = p.native_function(actor, DESTROY, 279);
    p.property(destroy, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    let report = p.function(class, REPORT, 0);
    let target = p.property(report, "Target", Ty::Object, CPF_PARM);
    p.script(report, Script::new().token(Token::Context).token(Token::LocalVariable).object(target).word(8).byte(0)
        .native(233).ascii("stop").token(Token::EndFunctionParms).return_void());
    let remove = p.function(class, REMOVE, 0);
    p.script(remove, Script::new().token(Token::Return).native(279).token(Token::EndFunctionParms));
    for event in [END, DESTROYED, LOST, EXIT] {
        if let Some(bit) = crate::states::probe_bit(event) {
            p.probe(class, bit);
        }
        let f = p.function(class, event, p2_script::flags::FUNC_EVENT);
        let mut code = Script::new().native(231).ascii(event).token(Token::EndFunctionParms);
        let other = "Other";
        match event {
            LOST => {
                let child = p.property(f, other, Ty::Object, CPF_PARM);
                let observed = p.property(class, OLD_OWNER, Ty::Object, 0);
                code = code.token(Token::Let).token(Token::InstanceVariable).object(observed)
                    .token(Token::Context).token(Token::LocalVariable).object(child).word(5).byte(4)
                    .token(Token::InstanceVariable).object(owner);
            }
            EXIT => {
                p.property(f, other, Ty::Object, CPF_PARM);
                let observed = p.property(class, EXIT_OWNER, Ty::Object, 0);
                code = code.token(Token::Let).token(Token::InstanceVariable).object(observed)
                    .token(Token::InstanceVariable).object(owner);
            }
            _ => {}
        }
        if matches!(event, DESTROYED | EXIT) {
            let (field, value) = if event == DESTROYED { (PENDING, pending) } else { (DIRTY, dirty) };
            let observed = p.property(class, field, Ty::Bool, 0);
            code = code.token(Token::LetBool).token(Token::InstanceVariable).object(observed)
                .token(Token::InstanceVariable).object(value);
        }
        p.script(f, code.return_void());
    }
    p
}

#[test]
fn actor_error_logs_the_calling_frame_even_when_destruction_is_refused() {
    let (mut vm, class, caller) = fixture(destruction_package(), "error-refused");
    let report = vm.find_function(class, REPORT).unwrap().unwrap();
    let remove = vm.find_function(class, REMOVE).unwrap().unwrap();
    for flag in [Actor::bStatic, Actor::bNoDelete] {
        let target = vm.new_object(class, None);
        assert!(vm.store.set(target, flag, Bool(true)));
        let start = vm.diagnostics.log.len();
        assert_eq!(vm.call(&report, Some(caller), class, [Object(Some(target))]).unwrap(), None);
        assert_eq!(vm.call(&remove, Some(target), class, []).unwrap(), Some(Bool(false)));
        assert_eq!(&vm.diagnostics.log[start..], [ERROR_LINE]);
        assert_eq!(vm.store.get(target, Actor::bPendingDelete), Some(Bool(false)));
        assert!(!vm.store.is_deleted(target));
    }
}

#[test]
fn suppressing_the_error_log_still_destroys_the_receiver() {
    let (mut vm, class, caller) = fixture(destruction_package(), "error-suppression");
    let mut config = p2_package::Ini::default();
    config.set("Core.System", "Suppress", "lOg");
    vm.add_config("System", config);
    let target = vm.new_object(class, None);
    let report = vm.find_function(class, REPORT).unwrap().unwrap();
    vm.call(&report, Some(caller), class, [Object(Some(target))]).unwrap();
    assert!(vm.store.is_deleted(target));
    assert!(!vm.store.is_deleted(caller));
    assert_eq!(vm.diagnostics.log, ["ScriptLog: EndState", "ScriptLog: Destroyed"]);
}

#[test]
fn error_and_destroy_clear_ownership_before_the_child_gets_untouch() {
    for mode in [Off, On] {
        let (mut vm, class, caller) = fixture(destruction_package(), "destroy-order");
        vm.profile_functions(mode);
        for action in [REPORT, REMOVE] {
            let target = vm.new_object(class, None);
            let child = vm.new_object(class, None);
            assert!(vm.store.set(target, Actor::Owner, Object(Some(caller))));
            assert!(vm.store.set(child, Actor::Owner, Object(Some(target))));
            assert!(vm.link_touching(target, child));
            assert!(vm.link_touching(child, target));
            let f = vm.find_function(class, action).unwrap().unwrap();
            let start = vm.diagnostics.log.len();
            let mut expected = Vec::new();
            if action == REPORT {
                assert_eq!(vm.call(&f, Some(caller), class, [Object(Some(target))]).unwrap(), None);
                expected.push(ERROR_LINE.to_owned());
            } else {
                assert_eq!(vm.call(&f, Some(target), class, []).unwrap(), Some(Bool(true)));
            }
            assert_eq!(vm.call_native(DESTROY, Some(target), &mut []).unwrap(), Some(Bool(true)));
            expected.extend([END, DESTROYED, LOST, EXIT, LOST].map(|event| format!("ScriptLog: {event}")));
            assert_eq!(&vm.diagnostics.log[start..], expected);
            assert!(vm.store.is_deleted(target));
            assert_eq!(vm.store.get(target, PENDING), Some(Bool(true)));
            assert_eq!(vm.store.get(target, OLD_OWNER), Some(Object(Some(target))));
            assert_eq!(vm.store.get(caller, OLD_OWNER), Some(Object(Some(caller))));
            assert_eq!(vm.store.get(child, Actor::Owner), Some(Object(None)));
            assert_eq!(vm.store.get(child, EXIT_OWNER), Some(Object(None)));
            assert_eq!(vm.store.get(child, DIRTY), Some(Bool(true)));
            assert!(vm.store.object_list(child, Actor::Touching).is_empty());
            assert!(vm.diagnostics.missing_natives.is_empty());
        }
    }
}
