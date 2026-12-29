use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::AnimChannel;
use crate::classes::{Actor, Pawn};
use crate::enums::{EDrawType, EProbe};
use crate::{FunctionProfiling, NameId, Value, Vm};

#[path = "weapon_switch/attachments.rs"]
mod attachments;

const PACKAGE: &str = "Fixture";
const PAWN: &str = "Pawn";
const INVENTORY: &str = "Inventory";
const WEAPON: &str = "Weapon";
const MOD: &str = "ModWeapon";
const DOWN: &str = "DownWeapon";
const ACTIVE: &str = "Active";
const IDLE: &str = "Idle";
const LISTENING: &str = "Listening";
const CHANGED: &str = "ChangedWeapon";
const OWNER_EVENT: &str = "OwnerEvent";
const PUT_DOWN: &str = "PutDown";
const LOCKED: &str = "Locked";
const REQUEST: &str = "RequestWeapon";
const SELECTED: &str = "SelectedItem";
const HISTORY: &str = "History";
const QUEUED: &str = "Queued";
const PREVIOUS: &str = "Previous";
const SEEN: &str = "SeenWeapon";
const PENDING: &str = "SeenPending";
const EVENT: &str = "SeenEvent";

fn branch(code: Script, block: impl Fn(Script, u16) -> Script) -> Script {
    let code = code.token(Token::JumpIfNot);
    let end = code.offset() + block(Script::new(), 0).offset();
    block(code, end as u16)
}

fn load(p: &PackageBuilder, tag: &str) -> Vm<Arc<Loader>> {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

fn lowering(sequence: NameId) -> AnimChannel {
    AnimChannel { sequence, rate: 1.0, frame: 0.5, last: 0.75, ..AnimChannel::default() }
}

fn weapon_fixture(tag: &str) -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class("Actor", None);
    let owner = p.property(actor, "Owner", Ty::Object, 0);
    let inventory = p.property(actor, INVENTORY, Ty::Object, 0);
    p.property(actor, "Mesh", Ty::Object, 0);
    p.property(actor, "DrawType", Ty::Byte, 0);
    let goto = p.native_function(actor, "GotoState", 113);
    for arg in ["NewState", "Label"] {
        p.property(goto, arg, Ty::Name, CPF_PARM | CPF_OPTIONAL_PARM);
    }
    let in_state = p.native_function(actor, "IsInState", 281);
    p.property(in_state, "TestState", Ty::Name, CPF_PARM);
    for (name, index, ty) in [
        ("Multiply_IntInt", 144, Ty::Int), ("Add_IntInt", 146, Ty::Int),
        ("EqualEqual_ObjectObject", 114, Ty::Object), ("NotEqual_ObjectObject", 119, Ty::Object),
    ] {
        let op = p.native_function(actor, name, index);
        for arg in ["A", "B"] {
            p.property(op, arg, ty, CPF_PARM);
        }
    }
    let pawn = p.class(PAWN, Some(actor));
    let weapon = p.property(pawn, WEAPON, Ty::Object, 0);
    let pending = p.property(pawn, "PendingWeapon", Ty::Object, 0);
    let previous = p.property(pawn, PREVIOUS, Ty::Object, 0);
    let history = p.int_property(pawn, HISTORY, 0);
    let mark = p.function(pawn, "Record", 0);
    let digit = p.int_property(mark, "Digit", CPF_PARM);
    let code = Script::new().token(Token::Let).token(Token::InstanceVariable).object(history)
        .byte(146).byte(144).token(Token::InstanceVariable).object(history)
        .token(Token::IntConstByte).byte(10).token(Token::EndFunctionParms)
        .token(Token::LocalVariable).object(digit).token(Token::EndFunctionParms);
    p.script(mark, code.return_void());
    let record = |s: Script, digit| s.token(Token::FinalFunction).object(mark)
        .token(Token::IntConstByte).byte(digit).token(Token::EndFunctionParms);
    let [changed, notify, put_down] = [CHANGED, OWNER_EVENT, PUT_DOWN].map(|name| p.name(name) as i32);
    let [lowered, idle] = [DOWN, IDLE].map(|name| p.name(name) as i32);
    p.property(pawn, SELECTED, Ty::Object, 0);
    let request = p.function(pawn, REQUEST, 0);
    let candidate = p.property(request, "Candidate", Ty::Object, CPF_PARM);
    let code = Script::new().token(Token::Let).token(Token::InstanceVariable).object(pending).token(Token::LocalVariable).object(candidate);
    let code = branch(code, |s, next| s.word(next).token(Token::Context).token(Token::InstanceVariable).object(weapon).word(6).byte(4)
        .token(Token::VirtualFunction).object(put_down).token(Token::EndFunctionParms).return_void());
    p.script(request, code.token(Token::Let).token(Token::InstanceVariable).object(pending).token(Token::NoObject).return_void());
    let switch = p.function(pawn, CHANGED, 0);
    let old = p.property(switch, "OldWeapon", Ty::Object, 0);
    let code = record(Script::new(), 1).token(Token::Let).token(Token::LocalVariable).object(old)
        .token(Token::InstanceVariable).object(weapon);
    let code = branch(code, |s, next| s.word(next).byte(114).token(Token::InstanceVariable).object(weapon)
        .token(Token::InstanceVariable).object(pending).token(Token::EndFunctionParms)
        .token(Token::JumpIfNot).word(next).token(Token::Context).token(Token::InstanceVariable).object(weapon).word(8).byte(4)
        .byte(0x61).byte(25).token(Token::NameConst).object(lowered).token(Token::EndFunctionParms)
        .token(Token::Context).token(Token::InstanceVariable).object(weapon).word(7).byte(0)
        .byte(113).token(Token::NameConst).object(idle).token(Token::EndFunctionParms));
    let code = branch(code, |s, next| s.word(next).token(Token::InstanceVariable).object(pending)
        .token(Token::Let).token(Token::InstanceVariable).object(weapon).token(Token::InstanceVariable).object(pending));
    let code = code.token(Token::Let).token(Token::InstanceVariable).object(pending).token(Token::NoObject)
        .token(Token::Context).token(Token::InstanceVariable).object(inventory).word(11).byte(0)
        .token(Token::VirtualFunction).object(notify).token(Token::NameConst).object(changed).token(Token::EndFunctionParms);
    let code = branch(code, |s, next| s.word(next).byte(119).token(Token::LocalVariable).object(old)
        .token(Token::InstanceVariable).object(weapon).token(Token::EndFunctionParms)
        .token(Token::Context).token(Token::LocalVariable).object(old).word(6).byte(4)
        .token(Token::VirtualFunction).object(put_down).token(Token::EndFunctionParms));
    let code = code.token(Token::Let).token(Token::InstanceVariable).object(previous).token(Token::LocalVariable).object(old);
    p.script(switch, record(code, 3).return_void());

    let item = p.class(INVENTORY, Some(actor));
    let forward = p.function(item, OWNER_EVENT, 0);
    let event = p.property(forward, "EventName", Ty::Name, CPF_PARM);
    let code = branch(Script::new(), |s, next| s.word(next).token(Token::InstanceVariable).object(inventory)
        .token(Token::Context).token(Token::InstanceVariable).object(inventory).word(11).byte(0)
        .token(Token::VirtualFunction).object(notify).token(Token::LocalVariable).object(event).token(Token::EndFunctionParms));
    p.script(forward, code.return_void());
    let queued = p.property(item, QUEUED, Ty::Object, 0);
    let seen = p.property(item, SEEN, Ty::Object, 0);
    let request = p.property(item, PENDING, Ty::Object, 0);
    let received = p.property(item, EVENT, Ty::Name, 0);
    let listening = p.state(item, LISTENING);
    let observe = p.override_function(listening, OWNER_EVENT, 0, forward);
    let event = p.property(observe, "Reason", Ty::Name, CPF_PARM);
    let mut code = Script::new().token(Token::Let).token(Token::InstanceVariable).object(received)
        .token(Token::LocalVariable).object(event);
    for (dest, source) in [(seen, weapon), (request, pending)] {
        code = code.token(Token::Let).token(Token::InstanceVariable).object(dest).context_field(owner, source, 4);
    }
    let code = code.token(Token::Let).context_field(owner, pending, 4).token(Token::InstanceVariable).object(queued)
        .token(Token::Let).token(Token::InstanceVariable).object(queued).token(Token::NoObject)
        .token(Token::Context).token(Token::InstanceVariable).object(owner).word(8).byte(0);
    p.script(observe, record(code, 2).return_void());

    let base = p.class(WEAPON, Some(item));
    p.state(base, IDLE);
    let down = p.state(base, DOWN);
    let modified = p.class(MOD, Some(base));
    let locked = p.state(modified, LOCKED);
    let reject = p.function(locked, PUT_DOWN, 0);
    p.property(reject, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    p.script(reject, Script::new().token(Token::Return).token(Token::False));
    let derived = p.derived_state(modified, DOWN, down);
    let active = p.state(modified, ACTIVE);
    for state in [down, derived] {
        p.probe(state, EProbe::AnimEnd as u32);
    }
    let call_owner = || Script::new().token(Token::Context).token(Token::DynamicCast).object(pawn)
        .token(Token::InstanceVariable).object(owner).word(6).byte(0)
        .token(Token::VirtualFunction).object(changed).token(Token::EndFunctionParms);
    let end = p.function(down, "AnimEnd", 0);
    p.int_property(end, "Channel", CPF_PARM);
    p.script(end, call_owner().return_void());
    for receiver in [base, down, derived, active] {
        let put = p.function(receiver, PUT_DOWN, 0);
        p.property(put, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
        let mut code = if receiver == derived || receiver == active { call_owner() } else { Script::new() };
        if receiver == active {
            code = code.byte(113).token(Token::NameConst).object(0).token(Token::EndFunctionParms);
        }
        p.script(put, code.token(Token::Return).token(Token::True));
    }
    load(&p, tag)
}

#[test]
fn rejected_put_down_clears_only_the_queue_and_a_later_request_can_succeed() {
    let mut vm = weapon_fixture("rejected-put-down");
    let [owner, weapon, queued, selected] = [PAWN, MOD, WEAPON, INVENTORY].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    let object = |id| Value::Object(Some(id));
    assert!(vm.store.set(owner, Pawn::Weapon, object(weapon)));
    assert!(vm.store.set(owner, SELECTED, object(selected)));
    for (state, accepted) in [(LOCKED, false), (IDLE, true), (LOCKED, false)] {
        let state = vm.intern(state);
        vm.goto_state(weapon, state, NameId::NONE).unwrap();
        vm.event(owner, REQUEST, [object(queued)]).unwrap();
        assert_eq!(vm.store.get(owner, Pawn::PendingWeapon), Some(Value::Object(accepted.then_some(queued))));
        assert_eq!(vm.store.get(owner, Pawn::Weapon), Some(object(weapon)));
        assert_eq!(vm.store.get(owner, SELECTED), Some(object(selected)));
        assert_eq!(vm.store.get(owner, HISTORY), Some(Value::Int(0)));
        assert_eq!(vm.state_name(weapon), state);
    }
}

#[test]
fn weapon_switch_reenters_through_put_down_after_inventory_observes_the_change() {
    enum Request { Another, Same, Cleared }
    use Request::{Another, Cleared, Same};

    let mut vm = weapon_fixture("weapon-switch");
    let [pawn, item, base, modified] = [PAWN, INVENTORY, WEAPON, MOD].map(|class| vm.find_class(PACKAGE, class).unwrap());
    let [down, active, idle, listening, changed, sequence] = [DOWN, ACTIVE, IDLE, LISTENING, CHANGED, "Lower"].map(|s| vm.intern(s));
    let mesh = vm.stub("Fixture.Hand", p2_assets::SKELETAL_MESH_CLASS);
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (class, state, request) in [(base, down, Another), (modified, down, Another), (modified, active, Another),
            (modified, down, Same), (modified, down, Cleared)] {
            let [owner, old, new, third, observer] = [pawn, class, base, base, item].map(|class| vm.new_object(class, None));
            let object = |id| Value::Object(Some(id));
            for (who, field, target) in [(owner, Actor::Inventory, old), (old, Actor::Inventory, observer),
                (old, Actor::Owner, owner), (observer, Actor::Owner, owner), (old, Actor::Mesh, mesh)] {
                assert!(vm.store.set(who, field, object(target)));
            }
            assert!(vm.store.set(old, Actor::DrawType, Value::Byte(EDrawType::Mesh as u8)));
            assert!(vm.store.set(owner, Pawn::Weapon, object(old)));
            let pending = match request { Another => Some(new), Same => Some(old), Cleared => None };
            assert!(vm.store.set(owner, Pawn::PendingWeapon, Value::Object(pending)));
            assert!(vm.store.set(observer, QUEUED, object(third)));
            assert!(vm.store.set(observer, PENDING, object(old)));
            vm.goto_state(observer, listening, NameId::NONE).unwrap();
            vm.goto_state(old, state, NameId::NONE).unwrap();
            if state == down {
                *vm.valid_channel(old, 0).unwrap() = lowering(sequence);
                vm.update_animation(old, 0.125).unwrap();
                assert_eq!(vm.store.get(owner, HISTORY), Some(Value::Int(0)));
                vm.update_animation(old, 0.125).unwrap();
            } else {
                assert_eq!(vm.event_value(old, PUT_DOWN, []).unwrap(), Some(Value::Bool(true)));
                assert_eq!(vm.state_name(old), NameId::NONE);
            }
            if matches!(request, Same) {
                assert_eq!(vm.state_name(old), idle);
            }
            let nested = class == modified && matches!(request, Another);
            let current = if nested { third } else { pending.unwrap_or(old) };
            assert_eq!(vm.store.get(owner, HISTORY), Some(Value::Int(if nested { 121233 } else { 123 })));
            assert_eq!(vm.store.get(owner, PREVIOUS), Some(object(old)));
            assert_eq!(vm.store.get(owner, Pawn::Weapon), Some(object(current)));
            assert_eq!(vm.store.get(owner, Pawn::PendingWeapon), Some(Value::Object((!nested).then_some(third))));
            assert_eq!(vm.store.get(observer, EVENT), Some(Value::Name(changed)));
            assert_eq!(vm.store.get(observer, SEEN), Some(object(current)));
            assert_eq!(vm.store.get(observer, PENDING), Some(Value::Object(None)));
            assert_eq!(vm.store.get(observer, QUEUED), Some(Value::Object(None)));
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
