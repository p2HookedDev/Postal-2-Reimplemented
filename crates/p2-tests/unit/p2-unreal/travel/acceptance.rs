use super::*;
use crate::{FunctionProfiling, NameId};
use crate::classes::{Actor, Controller, LevelInfo};
use p2_package::Loader;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use Value::{Array, Delegate, Int, Object, Struct};

const PACKAGE: &str = "Fixture";
const ACTOR: &str = "Actor";
const LEVEL: &str = "LevelInfo";
const PAWN: &str = "Pawn";
const ITEM: &str = "Inventory";
const FIRST: &str = "FirstItem";
const LAST: &str = "LastItem";
const LISTENER: &str = "Listener";
const LINKS: &str = "Links";
const PATHS: &str = "Paths";
const STORED: &str = "Stored";
const PORTABLE: &str = "Portable";
const DATA: &str = "Data";
const ROWS: &str = "Rows";
const ORDER: &str = "Order";
const EXISTING: &str = "Existing";
const REPLACE: &str = "Replacement";
const ACCEPTED: &str = "Accepted";
const PRE: &str = "TravelPreAccept";
const POST: &str = "TravelPostAccept";
const NEXT: &str = "NextMap";
type TestVm = Vm<Arc<Loader>>;

fn travel_package() -> PackageBuilder {
    let mut p = PackageBuilder::new(PACKAGE);
    let object = p.class("Object", None);
    let actor = p.class(ACTOR, Some(object));
    let level_slot = p.property(actor, "Level", Ty::Object, 0);
    p.property(actor, "bDeleteMe", Ty::Bool, 0);
    p.property(actor, "bTravel", Ty::Bool, 0);
    p.property(actor, "Owner", Ty::Object, 0);
    p.property(actor, ITEM, Ty::Object, 0);
    let level = p.class(LEVEL, Some(actor));
    p.property(level, "Game", Ty::Object, 0);
    p.property(level, "bBegunPlay", Ty::Bool, 0);
    let order = p.int_property(level, ORDER, 0);
    let controller = p.class(PLAYER_CONTROLLER, Some(actor));
    let current = p.property(controller, PAWN, Ty::Object, 0);
    let replacement = p.property(controller, REPLACE, Ty::Object, 0);
    let pawn = p.class(PAWN, Some(actor));
    let [source, target] = travel_layouts(&mut p, pawn);
    let item = p.class(ITEM, Some(actor));
    p.object(item, STORED);
    let first = p.class(FIRST, Some(item));
    let last = p.class(LAST, Some(item));
    for (name, from, to) in [
        (BROAD, Ty::ObjectOf(actor), Ty::ObjectOf(object)),
        (NARROW, Ty::ObjectOf(object), Ty::ObjectOf(actor)),
        (SPECIALIZED, Ty::ObjectOf(item), Ty::ObjectOf(last)),
        (BY_NAME, Ty::Name, Ty::ObjectOf(actor)),
    ] {
        p.property(source, name, from, CPF_TRAVEL);
        p.property(target, name, to, CPF_TRAVEL);
    }
    let links = p.property(pawn, LINKS, Ty::ObjectOf(actor), CPF_TRAVEL);
    p.array_dim(links, 2);
    p.array_property(pawn, PATHS, Ty::ObjectOf(actor), CPF_TRAVEL);
    let portable = p.struct_type("PortableRecord");
    p.int_property(portable, "Scratch", p2_script::flags::CPF_TRANSIENT);
    p.int_property(portable, AMOUNT, 0);
    p.int_property(portable, "Class", 0);
    p.array_property(pawn, PORTABLE, Ty::Struct(portable), CPF_TRAVEL);
    let signature = p.function(pawn, "OnNotify", 0);
    let listener = p.delegate_property(pawn, LISTENER, signature);
    p.property_flags(listener, CPF_TRAVEL);
    let data = p.struct_type("Record");
    p.int_property(data, "Number", 0);
    p.delegate_property(data, LISTENER, signature);
    p.property(pawn, DATA, Ty::Struct(data), CPF_TRAVEL);
    p.array_property(pawn, ROWS, Ty::Struct(data), CPF_TRAVEL);

    let game = p.class(GAME_INFO, Some(actor));
    let existing = p.property(game, EXISTING, Ty::Object, 0);
    let accepted = p.property(game, ACCEPTED, Ty::Object, 0);
    let login = p.function(game, "Login", FUNC_EVENT);
    p.property(login, "ReturnValue", Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    p.script(login, Script::new().token(Token::Return).token(Token::InstanceVariable).object(existing));
    for (name, index) in [("Multiply_IntInt", 144), ("Add_IntInt", 146)] {
        let op = p.native_function(actor, name, index);
        p.int_property(op, "A", CPF_PARM);
        p.int_property(op, "B", CPF_PARM);
    }
    let mark = |digit| Script::new().token(Token::Let).context_field(level_slot, order, 4)
        .byte(146).byte(144).context_field(level_slot, order, 4).token(Token::IntConstByte).byte(10)
        .token(Token::EndFunctionParms).token(Token::IntConstByte).byte(digit).token(Token::EndFunctionParms);
    let swap = p.function(controller, PRE, FUNC_EVENT);
    p.script(swap, mark(1).token(Token::Let).token(Token::InstanceVariable).object(current)
        .token(Token::InstanceVariable).object(replacement).return_void());
    for (class, name, digit) in [(pawn, PRE, 2), (last, PRE, 3), (first, PRE, 4), (last, POST, 6), (first, POST, 7), (pawn, POST, 8), (controller, POST, 9)] {
        let f = p.function(class, name, FUNC_EVENT);
        p.script(f, mark(digit).return_void());
    }
    let accept = p.function(game, "AcceptInventory", FUNC_EVENT);
    let input = p.property(accept, "PlayerPawn", Ty::Object, CPF_PARM);
    p.script(accept, mark(5).token(Token::Let).token(Token::InstanceVariable).object(accepted)
        .token(Token::LocalVariable).object(input).return_void());

    p
}

fn travel_fixture(tag: &str) -> TestVm {
    let dir = travel_package().write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

fn make(vm: &mut TestVm, name: &str) -> ObjectId {
    let class = vm.find_class(PACKAGE, name).unwrap();
    vm.new_object(class, None)
}

fn carrying(vm: &mut TestVm, classes: [&str; 2]) -> [ObjectId; 2] {
    let [pawn, item] = classes.map(|name| make(vm, name));
    for id in [pawn, item] {
        assert!(vm.store.set(id, Actor::bTravel, Value::Bool(true)));
    }
    assert!(vm.store.set(pawn, Actor::Inventory, Object(Some(item))));
    [pawn, item]
}

fn possessed(vm: &mut TestVm, kind: &str) -> [ObjectId; 2] {
    let [pc, pawn] = [PLAYER_CONTROLLER, kind].map(|name| make(vm, name));
    assert!(vm.store.set(pc, Controller::Pawn, Object(Some(pawn))));
    [pc, pawn]
}

fn leave_with_inventory(vm: &mut TestVm, pawn: ObjectId) {
    let pc = make(vm, PLAYER_CONTROLLER);
    vm.set_player(pc).unwrap();
    assert!(vm.store.set(pc, Controller::Pawn, Object(Some(pawn))));
    vm.travel_items = TravelItems::Carried;
    vm.leave_level(NEXT).unwrap();
    vm.set_loader(Arc::new((*vm.loader).clone()));
}

#[test]
fn travel_preserves_destination_delegates_and_starts_dynamic_elements_unbound() {
    let mut vm = travel_fixture("travel-delegates");
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        let [pawn, item] = carrying(&mut vm, [PAWN, ITEM]);
        let omitted = make(&mut vm, ITEM);
        let function = vm.intern("Notify");
        let bound = |id| Delegate { object: Some(id), function };
        let empty = Delegate { object: None, function: NameId::NONE };
        assert!(vm.store.set(pawn, LISTENER, bound(item)));
        assert!(vm.store.set(pawn, DATA, Struct(vec![Int(37), bound(omitted)])));
        assert!(vm.store.set(pawn, ROWS, Array(vec![Struct(vec![Int(42), bound(item)]), Struct(vec![Int(43), bound(omitted)])])));
        leave_with_inventory(&mut vm, pawn);
        let [pc, new] = possessed(&mut vm, PAWN);
        let target = make(&mut vm, ITEM);
        assert!(vm.store.set(new, LISTENER, bound(target)));
        assert!(vm.store.set(new, DATA, Struct(vec![Int(0), bound(target)])));
        assert!(vm.store.set(new, ROWS, Array(vec![Struct(vec![Int(0), bound(target)])])));
        let actors = vm.arrive(pc).unwrap();
        assert_eq!(actors.len(), 2);
        assert_ne!(actors[1], item);
        assert_eq!(vm.store.get(new, LISTENER), Some(bound(target)));
        assert_eq!(vm.store.get(new, DATA), Some(Struct(vec![Int(37), bound(target)])));
        assert_eq!(vm.store.get(new, ROWS), Some(Array(vec![Struct(vec![Int(42), empty])])));
    }
}

#[test]
fn travel_reloads_possession_and_accepts_only_carried_items_in_reverse_order() {
    let mut vm = travel_fixture("travel-acceptance");
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        let [old, first, omitted, failed, last] = [PAWN, FIRST, ITEM, ITEM, LAST].map(|name| make(&mut vm, name));
        for (actor, next) in [(old, first), (first, omitted), (omitted, failed), (failed, last), (last, first)] {
            assert!(vm.store.set(actor, Actor::Inventory, Object(Some(next))));
            assert!(vm.store.set(actor, Actor::bTravel, Value::Bool(actor != omitted)));
        }
        assert!(vm.store.set(first, Actor::bDeleteMe, Value::Bool(true)));
        assert!(vm.store.set(old, LINKS, Array(vec![Object(Some(last)), Object(Some(failed))])));
        leave_with_inventory(&mut vm, old);
        let names = [old, first, failed, last].map(|id| vm.store.object(id).name);
        assert_eq!(vm.travelling.iter().map(|t| t.name).collect::<Vec<_>>(), names);
        let unspawnable = vm.find_class(PACKAGE, ITEM).unwrap();
        vm.store.classes[unspawnable.0 as usize].abstract_class = true;
        let [level, game, pc, original, pawn] = [LEVEL, GAME_INFO, PLAYER_CONTROLLER, PAWN, PAWN].map(|name| make(&mut vm, name));
        vm.level = Some(level);
        assert!(vm.store.set(level, LevelInfo::bBegunPlay, Value::Bool(true)));
        for actor in [game, pc, original, pawn] {
            assert!(vm.store.set(actor, Actor::Level, Object(Some(level))));
        }
        assert!(vm.store.set(level, LevelInfo::Game, Object(Some(game))));
        assert!(vm.store.set(game, EXISTING, Object(Some(pc))));
        assert!(vm.store.set(pc, Controller::Pawn, Object(Some(original))));
        assert!(vm.store.set(pc, REPLACE, Object(Some(pawn))));
        assert!(vm.store.set(pawn, LINKS, Array(vec![Object(None), Object(Some(original))])));
        assert_eq!(vm.login("").unwrap(), Some((pc, Some(pawn))));
        assert_eq!(vm.store.get(game, ACCEPTED), Some(Object(Some(pawn))));
        assert_eq!(vm.store.get(level, ORDER), Some(Int(1_234_256_789)));
        let items: Vec<_> = vm.actors().filter(|&id| vm.store.is_a(id, ITEM)).collect();
        assert_eq!(items.len(), 2);
        assert!(vm.store.is_a(items[1], LAST));
        assert_ne!(items[1], last);
        for &id in &items {
            assert_eq!(vm.store.get(id, Actor::Owner), Some(Object(Some(pawn))));
        }
        assert_eq!(vm.store.get(pawn, LINKS), Some(Array(vec![Object(Some(items[1])), Object(Some(original))])));
    }
}

#[test]
fn travel_matches_the_first_accepted_name_and_leaves_an_unmatched_none_alone() {
    let mut vm = travel_fixture("travel-names");
    let item = vm.find_class(PACKAGE, ITEM).unwrap();
    let [first, second] = ["Shared", "sHARED"].map(|name| vm.new_object(item, Some(name)));
    let class = vm.find_class(PACKAGE, PAWN).unwrap();
    let index = vm.store.property_index(class, LINKS).unwrap();
    let field = vm.store.memory.get(vm.store.class(class).mem).fields[index];
    let defaults = Array(vec![Object(None), Object(Some(first))]);
    vm.store.memory.write_field(&field, &mut vm.store.classes[class.0 as usize].defaults, defaults);
    let old = vm.new_object(class, None);
    for id in [old, first, second] {
        assert!(vm.store.set(id, Actor::bTravel, Value::Bool(true)));
    }
    assert!(vm.store.set(old, Actor::Inventory, Object(Some(first))));
    assert!(vm.store.set(first, Actor::Inventory, Object(Some(second))));
    assert!(vm.store.set(old, LINKS, Array(vec![Object(Some(second)), Object(None)])));
    leave_with_inventory(&mut vm, old);
    let [pc, pawn] = possessed(&mut vm, PAWN);
    let existing = make(&mut vm, ITEM);
    assert!(vm.store.set(pawn, LINKS, Array(vec![Object(None), Object(Some(existing))])));
    let accepted = vm.arrive(pc).unwrap();
    assert_eq!(accepted.len(), 3);
    assert_eq!(vm.store.get(pawn, LINKS), Some(Array(vec![Object(Some(accepted[1])), Object(Some(existing))])));
}

#[test]
fn same_class_travel_rebuilds_only_portable_members_in_an_empty_default_array() {
    let mut vm = travel_fixture("travel-portable");
    let old = make(&mut vm, PAWN);
    assert!(vm.store.set(old, Actor::bTravel, Value::Bool(true)));
    let row = |a, b, c| Struct(vec![Int(a), Int(b), Int(c)]);
    assert!(vm.store.set(old, PORTABLE, Array(vec![row(2, 3, 4), row(5, 6, 7)])));
    leave_with_inventory(&mut vm, old);
    let [pc, pawn] = possessed(&mut vm, PAWN);
    vm.arrive(pc).unwrap();
    assert_eq!(vm.store.get(pawn, PORTABLE), Some(Array(vec![row(0, 3, 0), row(0, 6, 0)])));
}

#[test]
fn travel_reloads_a_nested_actor_reference_from_the_package_after_unload() {
    let mut vm = travel_fixture("travel-reload");
    let old = make(&mut vm, PAWN);
    let path = format!("{PACKAGE}.{STORED}");
    let (package, export) = vm.loader.loaded_export_by_path(&path).unwrap();
    let placed = vm.load_object(package, export).unwrap();
    assert!(vm.store.set(old, Actor::bTravel, Value::Bool(true)));
    assert!(vm.store.set(old, PATHS, Array(vec![Object(Some(placed))])));
    leave_with_inventory(&mut vm, old);
    assert!(vm.store.is_deleted(placed));
    let item = vm.find_class(PACKAGE, ITEM).unwrap();
    let filter = vm.class_object(item);
    let find = |vm: &mut TestVm| vm.call_native("FindObject", None, &mut [Value::Str(path.as_str().into()), Object(Some(filter))]).unwrap();
    assert_eq!(find(&mut vm), Some(Object(None)));
    let [pc, pawn] = possessed(&mut vm, PAWN);
    vm.arrive(pc).unwrap();
    let Some(Array(items)) = vm.store.get(pawn, PATHS) else { panic!() };
    let [Object(Some(found))] = items.as_slice() else { panic!("{items:?}") };
    assert_ne!(*found, placed);
    assert_eq!(find(&mut vm), Some(Object(Some(*found))));
    assert_eq!(vm.store.object(*found).path, path);
    vm.load_stub(*found);
    assert!(vm.store.is_a(*found, ITEM));
}

#[test]
fn travel_does_not_find_a_departed_actor_behind_an_unrelated_path_replacement() {
    const SHARED: &str = "Reused";
    let mut vm = travel_fixture("travel-stale");
    let old = make(&mut vm, PAWN);
    let item = vm.find_class(PACKAGE, ITEM).unwrap();
    let departed = vm.new_object(item, Some(SHARED));
    assert!(vm.store.set(old, Actor::bTravel, Value::Bool(true)));
    assert!(vm.store.set(old, PATHS, Array(vec![Object(Some(departed))])));
    leave_with_inventory(&mut vm, old);
    let class = vm.find_class(PACKAGE, PAWN).unwrap();
    let pawn = vm.new_object(class, Some(SHARED));
    assert_eq!(vm.store.object(pawn).path, vm.store.object(departed).path);
    let pc = make(&mut vm, PLAYER_CONTROLLER);
    assert!(vm.store.set(pc, Controller::Pawn, Object(Some(pawn))));
    vm.arrive(pc).unwrap();
    assert_eq!(vm.store.get(pawn, PATHS), Some(Array(vec![Object(None)])));
}

#[test]
fn nested_actor_references_resolve_by_path_instead_of_inventory_position() {
    const KEPT: &str = "SharedName";
    let mut vm = travel_fixture("travel-paths");
    let [old, carried] = carrying(&mut vm, [PAWN, ITEM]);
    let class = vm.find_class(PACKAGE, ITEM).unwrap();
    let omitted = vm.new_object(class, Some(KEPT));
    assert!(vm.store.set(old, PATHS, Array(vec![Object(Some(omitted)), Object(Some(carried)), Object(Some(omitted))])));
    assert!(vm.store.set(old, LINKS, Array(vec![Object(Some(carried)), Object(Some(omitted))])));
    leave_with_inventory(&mut vm, old);
    let [pc, pawn] = possessed(&mut vm, PAWN);
    let replacement = vm.new_object(class, Some(KEPT));
    let accepted = vm.arrive(pc).unwrap();
    assert_eq!(vm.store.get(pawn, LINKS), Some(Array(vec![Object(Some(accepted[1])), Object(None)])));
    assert_eq!(vm.store.get(pawn, PATHS), Some(Array(vec![Object(Some(replacement)), Object(None)])));
}

#[test]
fn travel_missing_nested_class_stops_at_the_zeroed_slot_and_keeps_other_properties() {
    let mut vm = travel_fixture("travel-missing-class");
    let old = make(&mut vm, PAWN);
    let absent = vm.stub("MissingMap.Unloaded", "UnloadedActor");
    assert!(vm.store.set(old, Actor::bTravel, Value::Bool(true)));
    assert!(vm.store.set(old, PATHS, Array(vec![Object(Some(absent)), Object(None)])));
    let row = Struct(vec![Int(0), Int(19), Int(0)]);
    assert!(vm.store.set(old, PORTABLE, Array(vec![row.clone()])));
    leave_with_inventory(&mut vm, old);
    let [pc, pawn] = possessed(&mut vm, PAWN);
    vm.arrive(pc).unwrap();
    assert_eq!(vm.store.get(pawn, PATHS), Some(Array(vec![Object(None)])));
    assert_eq!(vm.store.get(pawn, PORTABLE), Some(Array(vec![row])));
}

const SOURCE_PAWN: &str = "OutboundPawn";
const TARGET_PAWN: &str = "InboundPawn";
const CHANGED: &str = "Progress";
const HISTORY: &str = "History";
const ERROR_CASE: &str = "Partial";
const SCORES: &str = "Scores";
const AMOUNT: &str = "Amount";
const ACTIVE: &str = "Active";
const UNCHANGED: &str = "BaseValue";
const TRAILING: &str = "Trailing";
const BROAD: &str = "Broad";
const NARROW: &str = "Narrow";
const SPECIALIZED: &str = "Specialized";
const BY_NAME: &str = "ByName";

fn travel_layouts(p: &mut PackageBuilder, pawn: i32) -> [i32; 2] {
    let source = p.class(SOURCE_PAWN, Some(pawn));
    let target = p.class(TARGET_PAWN, Some(pawn));
    let old = p.struct_type("OldProgress");
    p.int_property(old, UNCHANGED, 0);
    p.int_property(old, "Removed", 0);
    let scores = p.int_property(old, SCORES, 0);
    p.array_dim(scores, 3);
    p.int_property(old, AMOUNT, 0);
    let new = p.struct_type("NewProgress");
    p.int_property(new, "Added", 0);
    p.int_property(new, AMOUNT, 0);
    p.int_property(new, UNCHANGED, 0);
    let scores = p.int_property(new, SCORES, 0);
    p.array_dim(scores, 2);
    for (owner, record) in [(source, old), (target, new)] {
        p.property(owner, CHANGED, Ty::Struct(record), CPF_TRAVEL);
        p.array_property(owner, HISTORY, Ty::Struct(record), CPF_TRAVEL);
    }
    for (owner, name, ty) in [(source, "BadSource", Ty::Str), (target, "BadTarget", Ty::Bool)] {
        let record = p.struct_type(name);
        p.int_property(record, AMOUNT, 0);
        p.property(record, ACTIVE, ty, 0);
        p.int_property(record, TRAILING, 0);
        p.property(owner, ERROR_CASE, Ty::Struct(record), CPF_TRAVEL);
    }
    [source, target]
}

#[test]
fn changed_pawn_resolves_references_by_the_receiving_declaration() {
    const TAG: &str = "travel-declarations";
    const OTHER: &str = "OtherPackage";
    let mut unrelated = PackageBuilder::new(OTHER);
    unrelated.class(LAST, None);
    unrelated.write_to_temp(TAG).unwrap();
    let mut vm = travel_fixture(TAG);
    let unrelated = vm.find_class(OTHER, LAST).unwrap();
    assert!(!vm.class_is_a(unrelated, Kind::Actor));
    let [old, item] = carrying(&mut vm, [SOURCE_PAWN, FIRST]);
    for key in [BROAD, NARROW, SPECIALIZED] {
        assert!(vm.store.set(old, key, Object(Some(item))));
    }
    let name = vm.store.object(item).name;
    assert!(vm.store.set(old, BY_NAME, Value::Name(name)));
    leave_with_inventory(&mut vm, old);
    let [pc, pawn] = possessed(&mut vm, TARGET_PAWN);
    let class = vm.find_class(PACKAGE, ITEM).unwrap();
    let old_name = vm.store.name(name).to_owned();
    let earlier = vm.stub(&format!("Other.{old_name}"), ITEM);
    assert!(vm.stub_is_a(earlier, "Object"));
    let replacement = vm.new_object(class, Some(&old_name));
    vm.stub(&format!("Missing.{old_name}"), "Unrelated");
    assert!(vm.store.set(pawn, NARROW, Object(Some(pawn))));
    let accepted = vm.arrive(pc).unwrap();
    assert_eq!(vm.store.get(pawn, BROAD), Some(Object(Some(replacement))));
    assert_eq!(vm.store.get(pawn, NARROW), Some(Object(Some(pawn))));
    for key in [SPECIALIZED, BY_NAME] {
        assert_eq!(vm.store.get(pawn, key), Some(Object(Some(accepted[1]))));
    }
}

#[test]
fn changed_pawn_imports_named_members_and_preserves_omitted_slots_across_restart() {
    let mut vm = travel_fixture("travel-reordered");
    let [old, item] = carrying(&mut vm, [SOURCE_PAWN, ITEM]);
    assert!(vm.store.set(old, LINKS, Array(vec![Object(Some(item)), Object(None)])));
    let progress = Struct(vec![Int(0), Int(99), Array(vec![Int(0), Int(7), Int(9)]), Int(21)]);
    assert!(vm.store.set(old, CHANGED, progress.clone()));
    assert!(vm.store.set(old, HISTORY, Array(vec![progress])));
    leave_with_inventory(&mut vm, old);
    let mut previous = item;
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        let [pc, pawn] = possessed(&mut vm, TARGET_PAWN);
        assert!(vm.store.set(pawn, CHANGED, Struct(vec![Int(51), Int(1), Int(52), Array(vec![Int(53), Int(54)])])));
        let actors = vm.arrive(pc).unwrap();
        assert_eq!(actors.len(), 2);
        let received = actors[1];
        assert_ne!(received, previous);
        assert!(vm.store.is_deleted(previous));
        assert_eq!(vm.store.get(pawn, LINKS), Some(Array(vec![Object(Some(received)), Object(None)])));
        assert_eq!(vm.store.get(pawn, CHANGED), Some(Struct(vec![Int(51), Int(21), Int(52), Array(vec![Int(53), Int(7)])])));
        assert_eq!(vm.store.get(pawn, HISTORY), Some(Array(vec![Struct(vec![Int(0), Int(21), Int(0), Array(vec![Int(0), Int(7)])])])));
        assert!(vm.store.set(pawn, CHANGED, Struct(vec![Int(0), Int(100), Int(0), Array(vec![Int(0), Int(0)])])));
        previous = received;
        vm.travel_items = TravelItems::ArrivedWith;
        vm.leave_level("?restart").unwrap();
        vm.set_loader(Arc::new((*vm.loader).clone()));
    }
}

#[test]
fn travel_deltas_are_captured_before_class_defaults_change() {
    let mut vm = travel_fixture("travel-deltas");
    let class = vm.find_class(PACKAGE, SOURCE_PAWN).unwrap();
    let record = |base, amount| Struct(vec![Int(base), Int(0), Array(vec![Int(0); 3]), Int(amount)]);
    let defaults = |vm: &mut TestVm, base| {
        for (name, value) in [(CHANGED, record(base, 0)), (HISTORY, Array(vec![record(base, 0)]))] {
            let index = vm.store.property_index(class, name).unwrap();
            let field = vm.store.memory.get(vm.store.class(class).mem).fields[index];
            vm.store.memory.write_field(&field, &mut vm.store.classes[class.0 as usize].defaults, value);
        }
    };
    defaults(&mut vm, 38);
    let old = vm.new_object(class, None);
    assert!(vm.store.set(old, Actor::bTravel, Value::Bool(true)));
    assert!(vm.store.set(old, CHANGED, record(38, 17)));
    assert!(vm.store.set(old, HISTORY, Array(vec![record(38, 42)])));
    leave_with_inventory(&mut vm, old);
    defaults(&mut vm, 73);
    let [pc, pawn] = possessed(&mut vm, SOURCE_PAWN);
    assert_eq!(vm.arrive(pc).unwrap(), [pawn]);
    assert_eq!(vm.store.get(pawn, CHANGED), Some(record(73, 17)));
    assert_eq!(vm.store.get(pawn, HISTORY), Some(Array(vec![record(0, 42)])));
}

#[test]
fn a_failed_struct_member_stops_import_after_prior_writes() {
    let mut vm = travel_fixture("travel-partial");
    let old = make(&mut vm, SOURCE_PAWN);
    assert!(vm.store.set(old, Actor::bTravel, Value::Bool(true)));
    assert!(vm.store.set(old, ERROR_CASE, Struct(vec![Int(5), Value::Str("invalid".into()), Int(6)])));
    leave_with_inventory(&mut vm, old);
    let [pc, pawn] = possessed(&mut vm, TARGET_PAWN);
    assert!(vm.store.set(pawn, ERROR_CASE, Struct(vec![Int(10), Value::Bool(true), Int(11)])));
    assert_eq!(vm.arrive(pc).unwrap(), [pawn]);
    assert_eq!(vm.store.get(pawn, ERROR_CASE), Some(Struct(vec![Int(5), Value::Bool(true), Int(11)])));
}

#[test]
#[ignore = "opt-in CPU timing"]
#[expect(clippy::print_stdout, reason = "Report the opt-in benchmark")]
fn measure_travel_import() {
    for count in [1, 256] {
        let mut vm = travel_fixture("travel-cost");
        let pawn = make(&mut vm, PAWN);
        assert!(vm.store.set(pawn, Actor::bTravel, Value::Bool(true)));
        let rows = Array((0..count).map(|i| Struct(vec![Int(i), Delegate { object: None, function: NameId::NONE }])).collect());
        assert!(vm.store.set(pawn, ROWS, rows.clone()));
        leave_with_inventory(&mut vm, pawn);
        let [pc, new] = possessed(&mut vm, PAWN);
        assert_eq!(vm.arrive(pc).unwrap(), [new]);
        assert_eq!(vm.store.get(new, ROWS), Some(rows.clone()));
        let mut samples = [0; 51];
        let mut allocations = 0;
        for sample in &mut samples {
            allocations += allocation_counter::measure(|| {
                let start = std::time::Instant::now();
                for _ in 0..100 {
                    std::hint::black_box(vm.arrive(pc).unwrap());
                }
                *sample = start.elapsed().as_nanos() / 100;
            }).count_total;
        }
        assert_eq!(vm.store.get(new, ROWS), Some(rows));
        samples.sort_unstable();
        println!("Travel {count} median {} ns, p95 {} ns, {allocations} allocations / 5100", samples[25], samples[48]);
    }
}
