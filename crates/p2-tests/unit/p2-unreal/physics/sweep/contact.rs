use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::*;
use crate::FunctionProfiling::{Off, On};
use crate::NameId;
use crate::classes::{Actor, Pawn};
use crate::save::callbacks::{save_fixture, saved_copy};
use crate::states::probe_bit;

const PACKAGE: &str = "Fixture";
const PAWN: &str = "Pawn";
const CONTROLLER: &str = "Controller";
const POUNCE: &str = "Pounce";
const TOUCH: &str = "Touch";
const UNTOUCH: &str = "UnTouch";
const BUMP: &str = "Bump";
const NOTIFY: &str = "NotifyBump";
const ENTER: &str = "BeginState";

const ENTERED: &str = "Entered";
const EXITED: &str = "Exited";
const BUMPED: &str = "Bumped";

const TARGET: &str = "Target";
const ARMED: &str = "bArmed";
const HANDLED: &str = "bHandled";
const PASSED: &str = "Passed";
const WATCHES: &str = "bWatches";
const CLOSES: &str = "bCloses";
const SAW_BLOCKING: &str = "bSawBlocking";
const EDITS: &str = "bEdits";
const NEW_BLOCKING: &str = "bNewBlocking";
const NEW_TAG: &str = "NewTag";
const NOTICES: &str = "Notices";
const BUMPS: &str = "Bumps";
const CLASS_TOUCHES: &str = "ClassTouches";
const STATE_TOUCHES: &str = "StateTouches";
const HITS: &str = "Hits";

fn append(s: Script, list: i32, other: i32) -> Script {
    s.token(Token::Let).token(Token::DynArrayElement)
        .token(Token::DynArrayLength).token(Token::InstanceVariable).object(list)
        .token(Token::InstanceVariable).object(list).token(Token::LocalVariable).object(other)
}

fn call(s: Script, name: i32, other: i32) -> Script {
    s.token(Token::VirtualFunction).object(name).token(Token::LocalVariable).object(other).token(Token::EndFunctionParms)
}

fn when(code: Script, test: impl Fn(Script) -> Script, body: impl Fn(Script) -> Script) -> Script {
    let branch = |s: Script, end| body(test(s.token(Token::JumpIfNot).word(end)));
    let end = code.offset() + branch(Script::new(), 0).offset();
    branch(code, u16::try_from(end).unwrap())
}

fn event(p: &mut PackageBuilder, owner: i32, name: &str) -> (i32, i32) {
    p.probe(owner, probe_bit(name).unwrap());
    let f = p.function(owner, name, FUNC_EVENT);
    (f, p.property(f, "Other", Ty::Object, CPF_PARM))
}

fn add_pawn(p: &mut PackageBuilder, actor: i32) {
    let pawn = p.class(PAWN, Some(actor));
    for flag in ["bCollideActors", "bMovable", "bBlockNonZeroExtentTraces"] {
        p.default_value(pawn, flag, DefaultValue::Bool(true));
    }
    for size in ["CollisionRadius", "CollisionHeight"] {
        p.default_value(pawn, size, DefaultValue::Float(10.0));
    }
    let controller = p.property(pawn, CONTROLLER, Ty::Object, 0);
    for (name, log, forwards) in [(TOUCH, ENTERED, true), (UNTOUCH, EXITED, false), (BUMP, BUMPED, true)] {
        let log = p.array_property(pawn, log, Ty::Object, 0);
        let (f, other) = event(p, pawn, name);
        let name = p.name(name) as i32;
        let mut code = append(Script::new(), log, other);
        if forwards {
            let skip = call(Script::new(), name, other).offset();
            code = code.token(Token::Context).token(Token::InstanceVariable).object(controller).word(skip as u16).byte(0);
            code = call(code, name, other);
        }
        p.script(f, code.return_void());
    }
}

fn add_controller(p: &mut PackageBuilder, actor: i32, blocks: i32, joined: i32) -> i32 {
    let class = p.class(CONTROLLER, Some(actor));
    let [target, passed] = [TARGET, PASSED].map(|name| p.property(class, name, Ty::Object, 0));
    let [armed, handled, watches, closes, saw, edits, new_blocking] =
        [ARMED, HANDLED, WATCHES, CLOSES, SAW_BLOCKING, EDITS, NEW_BLOCKING].map(|name| p.property(class, name, Ty::Bool, 0));
    let new_tag = p.int_property(class, NEW_TAG, 0);
    let [notices, bumps, class_touches, state_touches, hits] =
        [NOTICES, BUMPS, CLASS_TOUCHES, STATE_TOUCHES, HITS].map(|name| p.array_property(class, name, Ty::Object, 0));

    let (notify, other) = event(p, class, NOTIFY);
    p.property(notify, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    p.script(notify, append(Script::new(), notices, other).token(Token::Return).token(Token::InstanceVariable).object(handled));
    let (bump, other) = event(p, class, BUMP);
    let touch = p.name(TOUCH) as i32;
    let is_watching = |s: Script| s.token(Token::InstanceVariable).object(watches);
    let is_closing = |s: Script| s.token(Token::InstanceVariable).object(closes);
    let close = |s: Script| s.token(Token::LetBool).context_field(passed, blocks, 4).token(Token::True);
    let look = |s: Script| s.token(Token::LetBool).token(Token::InstanceVariable).object(saw).context_field(passed, blocks, 4);
    let code = when(append(Script::new(), bumps, other), is_watching, |s| when(look(s), is_closing, close));
    p.script(bump, call(code, touch, other).return_void());
    let (touch, other) = event(p, class, TOUCH);
    let is_editing = |s: Script| s.token(Token::InstanceVariable).object(edits);
    let edit = |s: Script| s.token(Token::LetBool).context_field(passed, blocks, 4).token(Token::InstanceVariable).object(new_blocking)
        .token(Token::Let).context_field(passed, joined, 4).token(Token::InstanceVariable).object(new_tag);
    p.script(touch, when(append(Script::new(), class_touches, other), is_editing, edit).return_void());

    let pounce = p.state(class, POUNCE);
    p.probe(pounce, probe_bit(ENTER).unwrap());
    let enter = p.function(pounce, ENTER, FUNC_EVENT);
    p.script(enter, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(armed).token(Token::True).return_void());
    let (touch, other) = event(p, pounce, TOUCH);
    let is_armed = |s: Script| s.token(Token::InstanceVariable).object(armed);
    let is_target = |s: Script| s.native(114).token(Token::LocalVariable).object(other)
        .token(Token::InstanceVariable).object(target).token(Token::EndFunctionParms);
    let hit = |s: Script| append(s, hits, other).token(Token::LetBool).token(Token::InstanceVariable).object(armed).token(Token::False);
    p.script(touch, when(append(Script::new(), state_touches, other), is_armed, |s| when(s, is_target, hit)).return_void());
    class
}

fn contact_package() -> (PackageBuilder, i32, i32) {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let actor = p.class("Actor", None);
    p.property(actor, "Location", Ty::Struct(vector), 0);
    let [blocks, ..] = ["bBlockActors", "bDeleteMe", "bCollideActors", "bMovable", "bBlockNonZeroExtentTraces"]
        .map(|flag| p.property(actor, flag, Ty::Bool, 0));
    let joined = p.int_property(actor, "JoinedTag", 0);
    for size in ["CollisionRadius", "CollisionHeight"] {
        p.property(actor, size, Ty::Float, 0);
    }
    p.array_property(actor, "Touching", Ty::Object, 0);
    let equal = p.native_function(actor, "EqualEqual_ObjectObject", 114);
    for arg in ["A", "B"] {
        p.property(equal, arg, Ty::Object, CPF_PARM);
    }
    p.property(equal, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    add_pawn(&mut p, actor);
    let controller = add_controller(&mut p, actor, blocks, joined);
    (p, actor, controller)
}

fn contact_vm(tag: &str) -> Vm<Arc<Loader>> {
    let (p, ..) = contact_package();
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

fn spawn(vm: &mut Vm<Arc<Loader>>, x: f32) -> [ObjectId; 2] {
    let [pawn, controller] = [PAWN, CONTROLLER].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    assert!(vm.store.set(pawn, Actor::Location, Value::Vector(Vector::new(x, 0.0, 0.0))));
    assert!(vm.store.set(pawn, Pawn::Controller, Value::Object(Some(controller))));
    [pawn, controller]
}

fn start_pounce(vm: &mut Vm<Arc<Loader>>, controller: ObjectId, target: ObjectId) {
    assert!(vm.store.set(controller, TARGET, Value::Object(Some(target))));
    let pounce = vm.intern(POUNCE);
    for state in [NameId::NONE, pounce] {
        vm.goto_state(controller, state, NameId::NONE).unwrap();
    }
    assert_eq!(vm.state_name(controller), pounce);
}

fn leap(vm: &mut Vm<Arc<Loader>>, mover: ObjectId, distance: f32) -> MoveHit {
    vm.move_actor(mover, Vector::new(distance, 0.0, 0.0), Bases::Block).unwrap()
}

#[track_caller]
fn assert_lists(vm: &Vm<Arc<Loader>>, rows: &[(ObjectId, &str, &[ObjectId])]) {
    for &(object, list, expected) in rows {
        assert_eq!(vm.store.object_list(object, list), expected, "{list} of {object:?}");
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[track_caller]
fn assert_contacts(vm: &Vm<Arc<Loader>>, [mover, ai]: [ObjectId; 2], [target, target_ai]: [ObjectId; 2], [touches, exits, hits]: [usize; 3]) {
    for (pawn, controller, list, other) in [(mover, ai, STATE_TOUCHES, target), (target, target_ai, CLASS_TOUCHES, mover)] {
        assert_lists(vm, &[
            (pawn, ENTERED, &vec![other; touches]), (pawn, EXITED, &vec![other; exits]),
            (controller, list, &vec![other; touches]),
        ]);
        assert_eq!(vm.store.object_list(pawn, Actor::Touching), vec![other; touches - exits]);
    }
    assert_lists(vm, &[
        (ai, HITS, &vec![target; hits]), (ai, CLASS_TOUCHES, &[]),
        (target_ai, HITS, &[]), (target_ai, STATE_TOUCHES, &[]),
    ]);
}

#[test]
fn a_leap_through_pawns_enters_and_exits_each_one_and_the_state_hits_its_target_once() {
    for mode in [Off, On] {
        let mut vm = contact_vm("pounce-through");
        vm.profile_functions(mode);
        let [mover, ai] = spawn(&mut vm, 0.0);
        let [target, target_ai] = spawn(&mut vm, 100.0);
        let [near, near_ai] = spawn(&mut vm, 50.0);
        start_pounce(&mut vm, ai, target);

        let hit = leap(&mut vm, mover, 200.0);
        assert_eq!((hit.time, hit.actor), (1.0, None));
        assert_eq!(vm.store.vector(mover, Actor::Location), Vector::new(200.0, 0.0, 0.0));
        assert_lists(&vm, &[
            (mover, ENTERED, &[near, target]), (mover, EXITED, &[near, target]), (mover, BUMPED, &[]),
            (ai, STATE_TOUCHES, &[near, target]), (ai, CLASS_TOUCHES, &[]), (ai, HITS, &[target]),
            (ai, NOTICES, &[]), (ai, BUMPS, &[]),
        ]);
        for (pawn, controller) in [(near, near_ai), (target, target_ai)] {
            assert_lists(&vm, &[
                (pawn, ENTERED, &[mover]), (pawn, EXITED, &[mover]), (pawn, BUMPED, &[]),
                (controller, CLASS_TOUCHES, &[mover]), (controller, STATE_TOUCHES, &[]), (controller, HITS, &[]),
            ]);
        }
        for pawn in [mover, near, target] {
            assert!(vm.store.object_list(pawn, Actor::Touching).is_empty());
        }

        leap(&mut vm, mover, -200.0);
        let both_ways = [near, target, target, near];
        assert_lists(&vm, &[
            (mover, ENTERED, &both_ways), (mover, EXITED, &both_ways),
            (ai, STATE_TOUCHES, &both_ways), (ai, HITS, &[target]),
            (target, ENTERED, &[mover; 2]), (target_ai, CLASS_TOUCHES, &[mover; 2]),
        ]);

        start_pounce(&mut vm, ai, target);
        leap(&mut vm, mover, 200.0);
        assert_lists(&vm, &[
            (ai, STATE_TOUCHES, &[near, target, target, near, near, target]), (ai, HITS, &[target; 2]),
            (target_ai, CLASS_TOUCHES, &[mover; 3]),
        ]);
    }
}

#[test]
fn a_contact_held_across_moves_is_sent_once_until_the_pawn_leaves_and_returns() {
    for mode in [Off, On] {
        let mut vm = contact_vm("pounce-held");
        vm.profile_functions(mode);
        let [mover, ai] = spawn(&mut vm, 0.0);
        let [target, target_ai] = spawn(&mut vm, 100.0);
        start_pounce(&mut vm, ai, target);
        for (distance, touches, exits) in [(90.0, 1, 0), (5.0, 1, 0), (100.0, 1, 1), (-100.0, 2, 1)] {
            assert_eq!(leap(&mut vm, mover, distance).actor, None);
            assert_contacts(&vm, [mover, ai], [target, target_ai], [touches, exits, 1]);
        }
    }
}

#[test]
fn a_blocked_leap_bumps_both_pawns_and_a_handled_notice_stops_only_its_own_side() {
    for mode in [Off, On] {
        let mut vm = contact_vm("pounce-blocked");
        vm.profile_functions(mode);
        let [mover, ai] = spawn(&mut vm, 0.0);
        let [target, target_ai] = spawn(&mut vm, 100.0);
        for pawn in [mover, target] {
            assert!(vm.store.set(pawn, Actor::bBlockActors, Value::Bool(true)));
        }
        start_pounce(&mut vm, ai, target);
        for (leaps, handled, bumps) in [(1, false, 1), (2, false, 2), (3, true, 2)] {
            assert!(vm.store.set(ai, HANDLED, Value::Bool(handled)));
            let hit = leap(&mut vm, mover, 200.0);
            assert_eq!(hit.actor, Some(target));
            assert!(hit.time < 1.0);
            let x = vm.store.vector(mover, Actor::Location).x;
            assert!((70.0..80.0).contains(&x), "{x}");
            for (pawn, controller, touches, other, bumps) in [(mover, ai, STATE_TOUCHES, target, bumps), (target, target_ai, CLASS_TOUCHES, mover, leaps)] {
                let bumps = vec![other; bumps];
                assert_lists(&vm, &[
                    (controller, NOTICES, &vec![other; leaps]),
                    (pawn, BUMPED, &bumps), (controller, BUMPS, &bumps), (controller, touches, &bumps),
                    (pawn, ENTERED, &[]), (pawn, EXITED, &[]),
                ]);
                assert!(vm.store.object_list(pawn, Actor::Touching).is_empty());
            }
            assert_lists(&vm, &[(ai, HITS, &[target]), (ai, CLASS_TOUCHES, &[]), (target_ai, HITS, &[])]);
        }
    }
}

#[test]
fn a_pawn_made_blocking_by_a_bump_callback_gets_no_contact_from_the_same_leap() {
    for mode in [Off, On] {
        let mut control = None;
        for closes in [false, true] {
            let mut vm = contact_vm("pounce-closed");
            vm.profile_functions(mode);
            let [mover, ai] = spawn(&mut vm, 0.0);
            let [passed, passed_ai] = spawn(&mut vm, 50.0);
            let [bystander, bystander_ai] = spawn(&mut vm, 100.0);
            let [blocker, blocker_ai] = spawn(&mut vm, 200.0);
            for pawn in [mover, blocker] {
                assert!(vm.store.set(pawn, Actor::bBlockActors, Value::Bool(true)));
            }
            for controller in [ai, blocker_ai] {
                assert!(vm.store.set(controller, PASSED, Value::Object(Some(passed))));
                assert!(vm.store.set(controller, WATCHES, Value::Bool(true)));
            }
            assert!(vm.store.set(blocker_ai, CLOSES, Value::Bool(closes)));
            start_pounce(&mut vm, ai, passed);

            let hit = leap(&mut vm, mover, 300.0);
            assert_eq!(hit.actor, Some(blocker));
            let stop = (hit.time, vm.store.vector(mover, Actor::Location));
            assert_eq!(stop, *control.get_or_insert(stop));
            assert_eq!(vm.store.get(passed, Actor::bBlockActors), Some(Value::Bool(closes)));
            assert_eq!(vm.store.get(blocker_ai, SAW_BLOCKING), Some(Value::Bool(false)));
            assert_eq!(vm.store.get(ai, SAW_BLOCKING), Some(Value::Bool(closes)));
            assert_lists(&vm, &[
                (mover, BUMPED, &[blocker]), (ai, BUMPS, &[blocker]), (blocker, BUMPED, &[mover]), (blocker_ai, BUMPS, &[mover]),
                (passed, BUMPED, &[]), (bystander, BUMPED, &[]),
            ]);

            let skipped = usize::from(closes);
            let crossed = &[passed, bystander][skipped..];
            let by_passed = &[mover][skipped..];
            assert_lists(&vm, &[
                (passed, ENTERED, by_passed), (passed, EXITED, by_passed), (passed_ai, CLASS_TOUCHES, by_passed),
                (bystander, ENTERED, &[mover]), (bystander, EXITED, &[mover]), (bystander_ai, CLASS_TOUCHES, &[mover]),
                (mover, ENTERED, crossed), (mover, EXITED, crossed), (blocker, ENTERED, &[]), (blocker, EXITED, &[]),
                (ai, STATE_TOUCHES, &[&[blocker][..], crossed].concat()), (ai, HITS, &[passed][skipped..]),
            ]);
            for pawn in [mover, passed, bystander, blocker] {
                assert!(vm.store.object_list(pawn, Actor::Touching).is_empty());
            }
        }
    }
}

#[test]
fn each_contact_is_checked_after_the_touch_before_it() {
    const JOINED: i32 = 7;
    for mode in [Off, On] {
        for (case, (bases, old_tag, new_tag, blocks, delivered)) in [
            (Bases::Block, 0, 0, false, true),
            (Bases::Ignore, 0, 0, false, true),
            (Bases::Block, 0, 0, true, false),
            (Bases::Ignore, 0, 0, true, false),
            (Bases::Block, 0, JOINED, false, true),
            (Bases::Ignore, 0, JOINED, false, false),
            (Bases::Ignore, JOINED, JOINED, false, false),
            (Bases::Ignore, JOINED, 0, false, true),
        ].into_iter().enumerate() {
            let mut vm = contact_vm("pounce-touch-edit");
            vm.profile_functions(mode);
            let [mover, ai] = spawn(&mut vm, 0.0);
            let [later, later_ai] = spawn(&mut vm, 100.0);
            let [first, first_ai] = spawn(&mut vm, 50.0);
            assert!(vm.store.set(mover, Actor::bBlockActors, Value::Bool(true)));
            assert!(vm.store.set(mover, Actor::JoinedTag, Value::Int(JOINED)));
            assert!(vm.store.set(later, Actor::JoinedTag, Value::Int(old_tag)));
            assert!(vm.store.set(first_ai, PASSED, Value::Object(Some(later))));
            assert!(vm.store.set(first_ai, EDITS, Value::Bool(true)));
            assert!(vm.store.set(first_ai, NEW_BLOCKING, Value::Bool(blocks)));
            assert!(vm.store.set(first_ai, NEW_TAG, Value::Int(new_tag)));

            let hit = vm.move_actor(mover, Vector::new(200.0, 0.0, 0.0), bases).unwrap();
            assert_eq!((hit.time, hit.actor), (1.0, None), "case {case}");
            assert_eq!(vm.store.vector(mover, Actor::Location), Vector::new(200.0, 0.0, 0.0), "case {case}");
            assert_eq!(vm.store.get(later, Actor::bBlockActors), Some(Value::Bool(blocks)), "case {case}");
            assert_eq!(vm.store.get(later, Actor::JoinedTag), Some(Value::Int(new_tag)), "case {case}");
            let crossed = &[first, later][..1 + usize::from(delivered)];
            for (object, list) in [(mover, ENTERED), (mover, EXITED), (ai, CLASS_TOUCHES)] {
                assert_eq!(vm.store.object_list(object, list), crossed, "case {case}: {list}");
            }
            let by_later = &[mover][..usize::from(delivered)];
            for (object, list) in [(later, ENTERED), (later, EXITED), (later_ai, CLASS_TOUCHES)] {
                assert_eq!(vm.store.object_list(object, list), by_later, "case {case}: {list}");
            }
            assert_lists(&vm, &[(first, ENTERED, &[mover]), (first, EXITED, &[mover]), (first_ai, CLASS_TOUCHES, &[mover])]);
        }
    }
}

#[test]
fn a_save_made_during_a_contact_keeps_the_contact_and_the_spent_hit() {
    const MOVER: &str = "Mover";
    for mode in [Off, On] {
        let (mut p, actor, controller) = contact_package();
        p.default_value(controller, ARMED, DefaultValue::Bool(true));
        let level = p.class("LevelInfo", Some(actor));
        p.property(level, MOVER, Ty::Object, 0);
        p.object(level, "SavedLevel");
        let mut vm = save_fixture(p, "pounce-saved");
        vm.profile_functions(mode);
        let [mover, ai] = spawn(&mut vm, 0.0);
        let [target, target_ai] = spawn(&mut vm, 100.0);
        let level = vm.level().unwrap();
        assert!(vm.store.set(level, MOVER, Value::Object(Some(mover))));
        assert_eq!(vm.store.get(ai, ARMED), Some(Value::Bool(true)));
        start_pounce(&mut vm, ai, target);
        leap(&mut vm, mover, 90.0);
        assert_contacts(&vm, [mover, ai], [target, target_ai], [1, 0, 1]);
        assert_eq!(vm.store.get(ai, ARMED), Some(Value::Bool(false)));

        let mut restored = saved_copy(&mut vm, |loading| {
            let class = loading.find_class(PACKAGE, CONTROLLER).unwrap();
            for n in 0..8 {
                loading.new_object(class, Some(&format!("Unrelated{n}")));
            }
        });
        restored.profile_functions(mode);
        assert!(restored.finish_load().is_empty());
        let originals = [mover, ai, target, target_ai];
        let linked = |object: ObjectId, field: &str| restored.store.read_or(object, field, None::<ObjectId>).unwrap();
        let mover = linked(restored.level().unwrap(), MOVER);
        let ai = linked(mover, CONTROLLER);
        let target = linked(ai, TARGET);
        let target_ai = linked(target, CONTROLLER);
        for (id, original) in [mover, ai, target, target_ai].into_iter().zip(originals) {
            assert!(!originals.contains(&id), "{id:?}");
            assert_eq!(restored.store.object(id).path, vm.store.object(original).path);
        }
        let pounce = restored.intern(POUNCE);
        assert_eq!(restored.state_name(ai), pounce);
        assert_eq!(restored.state_name(target_ai), NameId::NONE);
        assert_eq!(restored.store.get(ai, ARMED), Some(Value::Bool(false)));
        assert_eq!(restored.store.vector(mover, Actor::Location), Vector::new(90.0, 0.0, 0.0));

        assert_contacts(&restored, [mover, ai], [target, target_ai], [1, 0, 1]);
        for (distance, touches, exits) in [(5.0, 1, 0), (100.0, 1, 1), (-100.0, 2, 1), (100.0, 2, 2)] {
            leap(&mut restored, mover, distance);
            assert_contacts(&restored, [mover, ai], [target, target_ai], [touches, exits, 1]);
        }
        start_pounce(&mut restored, ai, target);
        leap(&mut restored, mover, -100.0);
        assert_contacts(&restored, [mover, ai], [target, target_ai], [3, 2, 2]);
    }
}
