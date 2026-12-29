use super::*;
use crate::{ObjectId, Vm, save::callbacks::{save_fixture, saved_copy}};
use p2_script::flags::FUNC_EVENT;

const IDLE: &str = "WasIdle";
const SEEN: &str = "SawExitWait";
const LOADED: &str = "LoadedWait";
const OWNER: &str = "OwnerRef";
const LEVEL: &str = "LevelInfo";
const MISSING: &str = "Missing";

type TestVm = Vm<std::sync::Arc<p2_package::Loader>>;

fn controller_fixture(tag: &str) -> (TestVm, ObjectId) {
    let (mut p, actor, history) = transition_package(ACTOR);
    p.property(actor, Actor::LatentFloat.declared().name, PropertyType::Float, 0);
    let level = p.class(LEVEL, Some(actor));
    p.object(level, "TestLevel");
    p.property(level, OWNER, PropertyType::Object, 0);
    let controller = p.class(CONTROLLER, Some(actor));
    let check = declare_latent_check(&mut p, controller);
    let [idle, seen, loaded, redirect] = [IDLE, SEEN, LOADED, REDIRECT].map(|key| p.property(controller, key, PropertyType::Bool, 0));
    let observe = |field, action| Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(field)
        .token(Token::FinalFunction).object(check).token(Token::IntConst).int(action).token(Token::EndFunctionParms);
    let [from, to, other] = [OPEN, CLOSED, CONTINUE].map(|name| p.state(controller, name));
    let begin = p.name(BEGIN);
    let target = p.name(CONTINUE);
    p.script(from, Script::new().sleep(1.0).token(Token::Stop).label_table(&[(begin, 0)]));
    handler(&mut p, from, EXIT, observe(idle, 0).sleep(0.5));
    let enter = if_field(observe(seen, 384).sleep(0.75), redirect, |s| s.native(113)
        .token(Token::NameConst).object(target as i32).token(Token::EndFunctionParms));
    handler(&mut p, to, ENTER, enter);
    for (state, digit) in [(to, 1), (other, 2)] {
        p.script(state, record(Script::new(), history, digit).token(Token::Stop).label_table(&[(begin, 0)]));
    }
    let post_load = p.function(controller, "PostLoadGame", FUNC_EVENT);
    p.script(post_load, observe(loaded, 384).return_void());
    let mut vm = save_fixture(p, tag);
    let class = vm.find_class(PACKAGE, CONTROLLER).unwrap();
    let id = vm.new_object(class, None);
    assert!(vm.store.set(vm.level().unwrap(), OWNER, Value::Object(Some(id))));
    vm.init_execution(id);
    let open = vm.intern(OPEN);
    vm.goto_state(id, open, NameId::NONE).unwrap();
    vm.tick(id, 0.125).unwrap();
    assert_action(&mut vm, id, 384, 1.0);
    (vm, id)
}

#[track_caller]
fn assert_action(vm: &mut TestVm, id: ObjectId, action: i32, timer: f32) {
    assert_eq!(vm.call_native(IN_LATENT, Some(id), &mut [Int(action)]).unwrap(), Some(Bool(true)));
    assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Float(timer)));
}

#[test]
fn transition_callbacks_share_the_wait_until_label_selection() {
    for (redirect, missing, digit) in [(false, false, 1), (false, true, 0), (true, true, 2)] {
        let (mut vm, id) = controller_fixture("enter-wait");
        let closed = vm.intern(CLOSED);
        let label = if missing { vm.intern(MISSING) } else { NameId::NONE };
        assert!(vm.store.set(id, REDIRECT, Bool(redirect)));
        vm.goto_state(id, closed, label).unwrap();
        assert_eq!(vm.store.get(id, IDLE), Some(Bool(true)));
        assert_eq!(vm.store.get(id, SEEN), Some(Bool(true)));
        assert_eq!(vm.state_name(id), if redirect { vm.intern(CONTINUE) } else { closed });
        assert_action(&mut vm, id, 0, 0.75);
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.store.get(id, TRACE), Some(Int(digit)));
        assert_action(&mut vm, id, 0, 0.75);
    }
}

#[test]
fn leaving_for_none_retains_the_exit_wait_until_label_selection() {
    let (mut vm, id) = controller_fixture("exit-wait");
    vm.goto_state(id, NameId::NONE, NameId::NONE).unwrap();
    assert_eq!(vm.store.get(id, IDLE), Some(Bool(true)));
    assert_eq!(vm.state_name(id), NameId::NONE);
    assert_action(&mut vm, id, 384, 0.5);
    vm.tick(id, 0.125).unwrap();
    assert_action(&mut vm, id, 384, 0.5);
    vm.goto_state(id, NameId::NONE, NameId::NONE).unwrap();
    assert_action(&mut vm, id, 0, 0.5);
}

#[test]
fn post_load_observes_sleep_with_and_without_a_selected_state() {
    for selected in [true, false] {
        let (mut vm, id) = controller_fixture("restore-wait");
        let timer = if selected { 1.0 } else {
            vm.goto_state(id, NameId::NONE, NameId::NONE).unwrap();
            0.5
        };
        assert_action(&mut vm, id, 384, timer);
        let mut vm = saved_copy(&mut vm, |loading| {
            let class = loading.find_class(PACKAGE, CONTROLLER).unwrap();
            loading.new_object(class, Some("Unrelated"));
        });
        let Some(Value::Object(Some(owner))) = vm.store.get(vm.level().unwrap(), OWNER) else { panic!() };
        assert_ne!(id, owner);
        assert_eq!(vm.state_name(owner), if selected { vm.intern(OPEN) } else { NameId::NONE });
        assert_action(&mut vm, owner, 384, timer);
        assert_eq!(vm.store.get(owner, LOADED), Some(Bool(false)));
        assert!(vm.finish_load().is_empty());
        assert_eq!(vm.store.get(owner, LOADED), Some(Bool(true)));
        vm.tick(owner, 0.125).unwrap();
        let remaining = if selected { timer - 0.125 } else { timer };
        assert_action(&mut vm, owner, 384, remaining);
        let closed = vm.intern(CLOSED);
        vm.goto_state(owner, closed, NameId::NONE).unwrap();
        assert_action(&mut vm, owner, 0, 0.75);
        vm.tick(owner, 0.125).unwrap();
        assert_eq!(vm.store.get(owner, TRACE), Some(Int(1)));
    }
}
