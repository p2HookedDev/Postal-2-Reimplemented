use std::convert::identity;

use super::*;
use crate::ObjectId;
use crate::states::probe_bit;

const GRIP: &str = "Grip";
const TITLE: &str = "Title";
const PART: &str = "ThirdPersonActor";
const LEFT: &str = "LeftWeapon";
const HAND: &str = "Hand";

const ENTRIES: &str = "EntryRequests";
const WEAPONS: &str = "SeenWeapons";
const REQUESTS: &str = "SeenRequests";
const SELECTIONS: &str = "SeenSelections";
const PARTS: &str = "SeenParts";
const BASES: &str = "SeenBases";
const OWNERS: &str = "SeenOwners";
const BONES: &str = "SeenBones";

const FIRST: &str = "First";
const MAIN: &str = "Main";
const SIDE: &str = "Side";
const WATCHER: &str = "Watcher";
const SEEN: (Step, &str) = (Step::Notified, WATCHER);

const EQUAL: u16 = 114;
const NOT_EQUAL: u16 = 119;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step { Attached, Detached, Destroyed, Notified, PutDown, Raised }

#[derive(Clone, Copy)]
enum Drive { Call, AnimEnd, TickBoth(ObjectId) }

fn block<'a>(parts: &'a [&'a dyn Fn(Script) -> Script]) -> impl Fn(Script) -> Script + 'a {
    move |code| parts.iter().fold(code, |code, part| part(code))
}

fn field(property: i32) -> impl Fn(Script) -> Script + Copy {
    move |s| s.token(Token::InstanceVariable).object(property)
}

fn local(property: i32) -> impl Fn(Script) -> Script + Copy {
    move |s| s.token(Token::LocalVariable).object(property)
}

fn name(index: i32) -> impl Fn(Script) -> Script + Copy {
    move |s| s.token(Token::NameConst).object(index)
}

fn none(s: Script) -> Script {
    s.token(Token::NoObject)
}

fn assign(kind: Token, target: impl Fn(Script) -> Script, value: impl Fn(Script) -> Script) -> impl Fn(Script) -> Script {
    move |s| value(target(s.token(kind)))
}

fn append(array: i32, value: impl Fn(Script) -> Script) -> impl Fn(Script) -> Script {
    assign(Token::Let, move |s| field(array)(field(array)(s.token(Token::DynArrayElement).token(Token::DynArrayLength))), value)
}

fn on(receiver: impl Fn(Script) -> Script, width: u8, member: impl Fn(Script) -> Script) -> impl Fn(Script) -> Script {
    move |s| {
        let size = member(Script::new()).offset() as u16;
        member(receiver(s.token(Token::Context)).word(size).byte(width))
    }
}

fn native(index: u16, args: impl Fn(Script) -> Script) -> impl Fn(Script) -> Script {
    move |s| args(s.native(index)).token(Token::EndFunctionParms)
}

fn call(kind: Token, function: i32, args: impl Fn(Script) -> Script) -> impl Fn(Script) -> Script {
    move |s| args(s.token(kind).object(function)).token(Token::EndFunctionParms)
}

fn send(receiver: impl Fn(Script) -> Script, function: i32) -> impl Fn(Script) -> Script {
    on(receiver, 0, call(Token::VirtualFunction, function, identity))
}

fn when(condition: impl Fn(Script) -> Script, body: impl Fn(Script) -> Script) -> impl Fn(Script) -> Script {
    move |code| branch(code, |s, next| body(condition(s.word(next))))
}

fn say(step: Step, title: impl Fn(Script) -> Script) -> impl Fn(Script) -> Script {
    let text = format!("{step:?} ");
    native(231, native(112, move |s| title(s.ascii(&text))))
}

fn method(p: &mut PackageBuilder, owner: i32, name: &str, body: &[&dyn Fn(Script) -> Script]) {
    let f = p.function(owner, name, 0);
    p.script(f, block(body)(Script::new()).return_void());
}

fn declare_natives(p: &mut PackageBuilder, actor: i32) -> [i32; 2] {
    const REQUIRED: u32 = CPF_PARM;
    const OPTIONAL: u32 = CPF_PARM | CPF_OPTIONAL_PARM;
    let mut declare = |name, index, result: Option<Ty>, params: &[(&str, Ty, u32)]| {
        let f = p.native_function(actor, name, index);
        for &(param, ty, flags) in params {
            p.property(f, param, ty, flags);
        }
        if let Some(ty) = result {
            p.property(f, "ReturnValue", ty, CPF_PARM | CPF_RETURN_PARM);
        }
        f
    };
    declare("Spawn", 278, Some(Ty::Object), &[("SpawnClass", Ty::Object, REQUIRED), ("SpawnOwner", Ty::Object, OPTIONAL)]);
    declare("Destroy", 279, Some(Ty::Bool), &[]);
    declare("GotoState", 113, None, &[("NewState", Ty::Name, OPTIONAL), ("Label", Ty::Name, OPTIONAL)]);
    declare("IsInState", 281, Some(Ty::Bool), &[("TestState", Ty::Name, REQUIRED)]);
    declare("Log", 231, None, &[("S", Ty::Str, REQUIRED), ("Tag", Ty::Name, OPTIONAL)]);
    declare("Concat_StrStr", 112, Some(Ty::Str), &[("A", Ty::Str, REQUIRED), ("B", Ty::Str, REQUIRED)]);
    for (name, index) in [("EqualEqual_ObjectObject", EQUAL), ("NotEqual_ObjectObject", NOT_EQUAL)] {
        declare(name, index, Some(Ty::Bool), &[("A", Ty::Object, REQUIRED), ("B", Ty::Object, REQUIRED)]);
    }
    let attachment = ("Attachment", Ty::Object, REQUIRED);
    [
        declare("AttachToBone", 0, Some(Ty::Bool), &[attachment, ("BoneName", Ty::Name, REQUIRED)]),
        declare("DetachFromBone", 0, Some(Ty::Bool), &[attachment]),
    ]
}

fn attachment_fixture(tag: &str) -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class("Actor", None);
    let [owner, base, inventory, _] = ["Owner", "Base", "Inventory", "Mesh"].map(|name| p.property(actor, name, Ty::Object, 0));
    let bone = p.property(actor, "AttachmentBone", Ty::Name, 0);
    let title = p.property(actor, TITLE, Ty::Str, 0);
    p.property(actor, "DrawType", Ty::Byte, 0);
    p.property(actor, "bDeleteMe", Ty::Bool, 0);
    p.array_property(actor, "Attached", Ty::Object, 0);
    let [attach_bone, detach_bone] = declare_natives(&mut p, actor);

    let [grip, pawn, item] = [GRIP, PAWN, INVENTORY].map(|name| p.class(name, Some(actor)));
    let gun = p.class(WEAPON, Some(item));
    let [weapon, pending, selected] = ["Weapon", "PendingWeapon", SELECTED].map(|name| p.property(pawn, name, Ty::Object, 0));
    let [entries, weapons, requests, selections, parts, bases, owners] =
        [ENTRIES, WEAPONS, REQUESTS, SELECTIONS, PARTS, BASES, OWNERS].map(|name| p.array_property(pawn, name, Ty::Object, 0));
    let bones = p.array_property(pawn, BONES, Ty::Name, 0);
    let [part, left] = [PART, LEFT].map(|name| p.property(gun, name, Ty::Object, 0));
    let hand = p.property(gun, HAND, Ty::Name, 0);
    let dual = p.property(gun, "bDualWielding", Ty::Bool, 0);
    let down = p.state(gun, DOWN);
    let [lowered, idle, active] = [DOWN, IDLE, ACTIVE].map(|name| p.name(name) as i32);
    for state in [IDLE, ACTIVE] {
        p.state(gun, state);
    }
    const HOLD: &str = "AttachToPawn";
    const RELEASE: &str = "DetachFromPawn";
    const RAISE: &str = "BringUp";
    const OBSERVE: &str = "Observe";
    let [hold, release, raise, observe] = [HOLD, RELEASE, RAISE, OBSERVE].map(|name| p.name(name) as i32);
    let [changed, notify, put_down] = [CHANGED, OWNER_EVENT, PUT_DOWN].map(|name| p.name(name) as i32);
    let goto = |state| native(113, name(state));

    for (event, step) in [("Attach", Step::Attached), ("Detach", Step::Detached)] {
        p.probe(pawn, probe_bit(event).unwrap());
        let f = p.function(pawn, event, 0);
        let child = p.property(f, "Child", Ty::Object, CPF_PARM);
        p.script(f, say(step, on(local(child), 0, field(title)))(Script::new()).return_void());
    }
    const DESTROYED: &str = "Destroyed";
    p.probe(grip, probe_bit(DESTROYED).unwrap());
    method(&mut p, grip, DESTROYED, &[&say(Step::Destroyed, field(title))]);
    let f = p.function(item, OWNER_EVENT, 0);
    p.property(f, "EventName", Ty::Name, CPF_PARM);
    p.script(f, block(&[&say(Step::Notified, field(title)), &send(field(owner), observe)])(Script::new()).return_void());

    let held = || on(field(weapon), 4, field(part));
    method(&mut p, pawn, OBSERVE, &[
        &append(weapons, field(weapon)), &append(requests, field(pending)), &append(selections, field(selected)),
        &append(parts, held()), &append(bases, on(held(), 4, field(base))),
        &append(owners, on(held(), 4, field(owner))), &append(bones, on(held(), 4, field(bone))),
    ]);
    let is_lowered = || on(field(weapon), 4, native(281, name(lowered)));
    let switch = p.function(pawn, CHANGED, 0);
    let old = p.property(switch, "OldWeapon", Ty::Object, 0);
    p.script(switch, block(&[
        &append(entries, field(pending)),
        &assign(Token::Let, local(old), field(weapon)),
        &when(native(EQUAL, block(&[&field(weapon), &field(pending)])), when(is_lowered(), on(field(weapon), 0, goto(idle)))),
        &when(native(NOT_EQUAL, block(&[&field(pending), &none])), assign(Token::Let, field(weapon), field(pending))),
        &assign(Token::Let, field(pending), none),
        &when(native(NOT_EQUAL, block(&[&local(old), &none])), send(local(old), release)),
        &send(field(weapon), hold),
        &on(field(inventory), 0, call(Token::VirtualFunction, notify, name(changed))),
        &when(is_lowered(), block(&[&send(field(weapon), raise), &Script::return_void])),
        &when(native(EQUAL, block(&[&local(old), &field(weapon)])), Script::return_void),
        &when(native(NOT_EQUAL, block(&[&local(old), &none])),
            on(local(old), 4, call(Token::VirtualFunction, put_down, identity))),
        &send(field(weapon), raise),
    ])(Script::new()).return_void());

    method(&mut p, gun, HOLD, &[
        &assign(Token::Let, field(part), native(278, |s| field(owner)(s.token(Token::ObjectConst).object(grip)))),
        &assign(Token::Let, on(field(part), 0, field(title)), field(title)),
        &on(field(owner), 4, call(Token::FinalFunction, attach_bone, block(&[&field(part), &field(hand)]))),
        &when(field(dual), send(field(left), hold)),
    ]);
    method(&mut p, gun, RELEASE, &[
        &on(field(owner), 4, call(Token::FinalFunction, detach_bone, field(part))),
        &on(field(part), 4, native(279, identity)),
        &assign(Token::Let, field(part), none),
        &when(field(dual), send(field(left), release)),
    ]);
    method(&mut p, gun, RAISE, &[
        &assign(Token::LetBool, field(dual), native(NOT_EQUAL, block(&[&field(left), &none]))),
        &when(field(dual), send(field(left), raise)),
        &say(Step::Raised, field(title)), &send(field(owner), observe), &goto(active),
        &when(field(dual), send(field(left), hold)),
    ]);
    const BEGIN: &str = "BeginState";
    for bit in [EProbe::AnimEnd as u32, probe_bit(BEGIN).unwrap()] {
        p.probe(down, bit);
    }
    method(&mut p, down, BEGIN, &[&when(field(dual), block(&[
        &on(field(left), 0, goto(lowered)),
        &assign(Token::LetBool, field(dual), |s| s.token(Token::False)), &send(field(left), release),
    ]))]);
    let f = p.function(down, "AnimEnd", 0);
    p.int_property(f, "Channel", CPF_PARM);
    p.script(f, send(field(owner), changed)(Script::new()).return_void());
    let redirect = block(&[&say(Step::PutDown, field(title)), &send(field(owner), changed)])(Script::new());
    for (receiver, code) in [(gun, goto(lowered)(Script::new())), (down, redirect)] {
        let f = p.function(receiver, PUT_DOWN, 0);
        p.property(f, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
        p.script(f, code.token(Token::Return).token(Token::True));
    }
    load(&p, tag)
}

fn live_part(vm: &Vm<Arc<Loader>>, owner: ObjectId, weapon: ObjectId) -> ObjectId {
    let part = vm.store.read_or(weapon, PART, None::<ObjectId>).unwrap();
    assert!(!vm.store.is_deleted(part));
    assert_eq!(vm.store.read_or(part, Actor::Owner, None), Some(owner));
    assert_eq!(vm.bone_attachment(part), Some((owner, vm.store.read_or(weapon, HAND, NameId::NONE))));
    part
}

fn assert_retired(vm: &Vm<Arc<Loader>>, part: ObjectId) {
    assert!(vm.store.is_deleted(part));
    assert_eq!(vm.store.get(part, Actor::Base), Some(Value::Object(None)));
    assert_eq!(vm.store.get(part, Actor::AttachmentBone), Some(Value::Name(NameId::NONE)));
}

fn switch(vm: &mut Vm<Arc<Loader>>, owner: ObjectId, drive: Drive, request: Option<ObjectId>, shown: &[ObjectId], trace: &[(Step, &str)]) -> Vec<ObjectId> {
    let object = |id| Value::Object(Some(id));
    for list in [ENTRIES, WEAPONS, REQUESTS, SELECTIONS, PARTS, BASES, OWNERS, BONES] {
        assert!(vm.store.set(owner, list, Value::Array(Vec::new())));
    }
    let selected = vm.store.get(owner, Pawn::SelectedItem).unwrap();
    let prior = vm.store.object_list(owner, Actor::Attached);
    let start = vm.diagnostics.log.len();
    assert!(vm.store.set(owner, Pawn::PendingWeapon, Value::Object(request)));
    match drive {
        Drive::Call => vm.event(owner, CHANGED, []).unwrap(),
        Drive::AnimEnd | Drive::TickBoth(_) => {
            let old = vm.store.read_or(owner, Pawn::Weapon, None).unwrap();
            let part = live_part(vm, owner, old);
            assert_eq!(vm.event_value(old, PUT_DOWN, []).unwrap(), Some(Value::Bool(true)));
            assert_eq!(vm.store.get(owner, Pawn::Weapon), Some(object(old)));
            assert_eq!(vm.store.get(owner, Pawn::PendingWeapon), Some(Value::Object(request)));
            assert_eq!(live_part(vm, owner, old), part);
            assert_eq!(vm.store.object_list(owner, Actor::Attached), [part]);
            assert_eq!(vm.store.objects_of(owner, ENTRIES).count(), 0);
            let sequence = vm.intern("Lower");
            *vm.valid_channel(old, 0).unwrap() = lowering(sequence);
            if let Drive::TickBoth(side) = drive {
                assert_eq!([old, side].map(|gun| vm.store.name(vm.state_name(gun))), [DOWN; 2]);
                *vm.valid_channel(side, 0).unwrap() = lowering(sequence);
                assert!(vm.tick_level(0.125).is_empty());
                assert_eq!(vm.store.objects_of(owner, ENTRIES).count(), 0);
                assert!(vm.tick_level(0.125).is_empty());
                assert_eq!(vm.diagnostics.log.len() - start, trace.len(), "both hands must finish on the second tick");
                assert!(vm.tick_level(0.125).is_empty());
            } else {
                vm.update_animation(old, 0.25).unwrap();
            }
        }
    }
    let expected = trace.iter().map(|(step, title)| format!("ScriptLog: {step:?} {title}")).collect::<Vec<_>>();
    assert_eq!(&vm.diagnostics.log[start..], expected);
    let count = |wanted| trace.iter().filter(|&&(step, _)| step == wanted).count();
    let mut entries = vec![None; count(Step::Notified)];
    entries[0] = request;
    assert_eq!(vm.store.objects_of(owner, ENTRIES).collect::<Vec<_>>(), entries);

    let current = shown[0];
    assert_eq!(vm.store.get(owner, Pawn::Weapon), Some(object(current)));
    assert_eq!(vm.store.get(owner, Pawn::PendingWeapon), Some(Value::Object(None)));
    assert_eq!(vm.store.get(owner, Pawn::SelectedItem), Some(selected.clone()));
    let live = shown.iter().map(|&weapon| live_part(vm, owner, weapon)).collect::<Vec<_>>();
    assert_eq!(vm.store.object_list(owner, Actor::Attached), live);

    let observations = count(Step::Notified) + count(Step::Raised);
    for (list, value) in [(WEAPONS, object(current)), (REQUESTS, Value::Object(None)), (SELECTIONS, selected),
        (BASES, object(owner)), (OWNERS, object(owner)), (BONES, vm.store.get(current, HAND).unwrap())] {
        assert_eq!(vm.store.get(owner, list), Some(Value::Array(vec![value; observations])), "{list}");
    }
    let seen = vm.store.object_list(owner, PARTS);
    assert_eq!(seen.len(), observations);
    let settled = seen.iter().position(|&part| part == live[0]).unwrap();
    let (transient, rest) = seen.split_at(settled);
    assert!(rest.iter().all(|&part| part == live[0]));
    for &part in prior.iter().chain(transient) {
        assert_retired(vm, part);
    }
    assert!(prior.iter().all(|part| !seen.contains(part) && !live.contains(part)));
    transient.to_vec()
}

fn dropped(title: &str) -> [(Step, &str); 2] {
    [(Step::Detached, title), (Step::Destroyed, title)]
}

fn outfit(vm: &mut Vm<Arc<Loader>>, titles: [&str; 3]) -> (ObjectId, [ObjectId; 3]) {
    let object = |id| Value::Object(Some(id));
    let [pawn, gun, item] = [PAWN, WEAPON, INVENTORY].map(|class| vm.find_class(PACKAGE, class).unwrap());
    let [left_hand, right_hand] = ["LeftHand", "RightHand"].map(|bone| vm.intern(bone));
    let mesh = vm.stub("Fixture.Body", p2_assets::SKELETAL_MESH_CLASS);
    let owner = vm.new_object(pawn, None);
    let guns = titles.map(|_| vm.new_object(gun, None));
    let watcher = vm.new_object(item, None);
    for (who, title) in guns.into_iter().zip(titles).chain([(watcher, WATCHER)]) {
        assert!(vm.store.set(who, TITLE, Value::Str(title.into())));
        assert!(vm.store.set(who, Actor::Owner, object(owner)));
    }
    let ticked = vm.dynamic_actors().into_iter().filter(|actor| guns.contains(actor)).collect::<Vec<_>>();
    assert_eq!(ticked, guns);
    let [first, main, side] = [FIRST, MAIN, SIDE].map(|wanted| guns[titles.iter().position(|&title| title == wanted).unwrap()]);
    for weapon in guns {
        assert!(vm.store.set(weapon, HAND, Value::Name(if weapon == side { left_hand } else { right_hand })));
        assert!(vm.store.set(weapon, Actor::Mesh, object(mesh)));
        assert!(vm.store.set(weapon, Actor::DrawType, Value::Byte(EDrawType::Mesh as u8)));
    }
    assert!(vm.store.set(main, LEFT, object(side)));
    assert!(vm.store.set(owner, Actor::Mesh, object(mesh)));
    assert!(vm.store.set(owner, Actor::Inventory, object(watcher)));
    assert!(vm.store.set(owner, Pawn::SelectedItem, object(watcher)));
    (owner, [first, main, side])
}

#[test]
fn weapon_switches_replace_bone_attachments_before_inventory_and_bring_up_observe_them() {
    use Step::{Attached, PutDown, Raised};
    const PAIRED: [(Step, &str); 3] = [(Raised, SIDE), (Raised, MAIN), (Attached, SIDE)];
    let mut vm = attachment_fixture("weapon-attachments");
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        let (owner, [first, main, side]) = outfit(&mut vm, [FIRST, MAIN, SIDE]);

        let equip = [(Attached, FIRST), SEEN, (Raised, FIRST)];
        assert!(switch(&mut vm, owner, Drive::Call, Some(first), &[first], &equip).is_empty());

        let old_part = live_part(&vm, owner, first);
        let trace = [&dropped(FIRST)[..], &[(Attached, MAIN), SEEN, (PutDown, FIRST)],
            &dropped(MAIN), &[(Attached, MAIN), SEEN], &PAIRED].concat();
        let transient = switch(&mut vm, owner, Drive::AnimEnd, Some(main), &[main, side], &trace);
        assert_eq!(vm.store.get(first, PART), Some(Value::Object(None)));
        let [interim] = transient[..] else { panic!("one attachment should precede the final one: {transient:?}") };
        assert_ne!(interim, old_part);
        assert_ne!(interim, live_part(&vm, owner, main));

        let trace = [&dropped(MAIN)[..], &dropped(SIDE), &[(Attached, MAIN), (Attached, SIDE), SEEN]].concat();
        for request in [None, Some(main)] {
            assert!(switch(&mut vm, owner, Drive::Call, request, &[main, side], &trace).is_empty());
            assert_eq!(vm.store.name(vm.state_name(main)), ACTIVE);
        }

        let trace = [&dropped(SIDE)[..], &dropped(MAIN), &[(Attached, MAIN), SEEN]].concat();
        assert!(switch(&mut vm, owner, Drive::AnimEnd, Some(main), &[main], &trace).is_empty());
        assert_eq!(vm.store.name(vm.state_name(main)), IDLE);
        assert_eq!(vm.store.get(side, PART), Some(Value::Object(None)));

        let trace = [&dropped(MAIN)[..], &[(Attached, MAIN), SEEN], &PAIRED].concat();
        assert!(switch(&mut vm, owner, Drive::AnimEnd, None, &[main, side], &trace).is_empty());
        assert_eq!(vm.store.name(vm.state_name(main)), ACTIVE);

        assert_eq!(vm.store.name(vm.state_name(first)), DOWN);
        let trace = [&dropped(SIDE)[..], &dropped(MAIN), &equip].concat();
        assert!(switch(&mut vm, owner, Drive::AnimEnd, Some(first), &[first], &trace).is_empty());
        assert_eq!(vm.store.get(main, PART), Some(Value::Object(None)));
        assert_eq!(vm.store.get(side, PART), Some(Value::Object(None)));
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn both_hands_lowered_in_one_tick_leave_one_attachment_in_either_actor_order() {
    use Step::{Attached, PutDown, Raised};
    let mut vm = attachment_fixture("weapon-both-hands");
    let idle = vm.intern(IDLE);
    for titles in [[FIRST, MAIN, SIDE], [FIRST, SIDE, MAIN]] {
        let (owner, [first, main, side]) = outfit(&mut vm, titles);
        let trace = [(Attached, MAIN), SEEN, (Raised, SIDE), (Raised, MAIN), (Attached, SIDE)];
        assert!(switch(&mut vm, owner, Drive::Call, Some(main), &[main, side], &trace).is_empty());
        let old_parts = [main, side].map(|gun| live_part(&vm, owner, gun));
        vm.goto_state(main, idle, NameId::NONE).unwrap();

        let reattached = [&dropped(FIRST)[..], &[(Attached, FIRST), SEEN]].concat();
        let trace = [&dropped(SIDE)[..], &dropped(MAIN), &[(Attached, FIRST), SEEN, (PutDown, MAIN)],
            &reattached[..], &[(Raised, FIRST)], &reattached[..]].concat();
        let transient = switch(&mut vm, owner, Drive::TickBoth(side), Some(first), &[first], &trace);
        let [switched, nested, raised] = transient[..] else { panic!("two attachments should precede the final one: {transient:?}") };
        assert_eq!(nested, raised);
        assert_ne!(switched, nested);
        for part in old_parts {
            assert_retired(&vm, part);
        }
        for (gun, state) in [(first, ACTIVE), (main, DOWN), (side, DOWN)] {
            assert_eq!(vm.store.name(vm.state_name(gun)), state);
        }
        for gun in [main, side] {
            assert_eq!(vm.store.get(gun, PART), Some(Value::Object(None)));
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
