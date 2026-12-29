#[test]
fn the_clock_since_2000_moves_one_day_across_a_month_end() {
    let at = |year, month, day| since_2000([year, month, 0, day, 12, 0, 0, 0])[0];
    assert_eq!(at(2000, 1, 1), 0.0);
    assert_eq!(at(2024, 2, 1) - at(2024, 1, 31), 1.0);
    assert_eq!(at(2024, 3, 1) - at(2024, 2, 29), 1.0);
    assert_eq!(at(2025, 1, 1) - at(2024, 12, 31), 1.0);
}

use p2_package::Loader;

use super::*;

#[test]
fn every_native_keeps_its_route() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut unrouted = Vec::new();
    for &native in Native::ALL.iter().filter(|native| !matches!(native.group(), NativeGroup::Iterator(_))) {
        let name = format!("{native:?}");
        let mut vm = Vm::new(&loader);
        let mut args = vec![Value::Int(0); 8];
        if matches!(native, Native::AtEqual_StrStr | Native::ConcatEqual_StrStr) {
            args[..2].fill(Value::Str("x".into()));
        }
        if matches!(call(&mut vm, Source::Known(native), None, &mut args), Err(Error::UnknownNative(_))) {
            unrouted.push(name);
        }
    }
    assert_eq!(unrouted, ["Initialize"]);
}

#[test]
fn iterators_match_the_class_itself_and_child_actors_follow_the_owner_chain() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let dirs = ["Alpha", "Beta"].map(|name| {
        let mut package = PackageBuilder::new(name);
        let actor = package.class("Actor", None);
        package.property(actor, "Owner", PropertyType::Object, 0);
        package.class("Checkpoint", Some(actor));
        package.write_to_temp("iterator-class-identity").unwrap()
    });
    let mut loader = Loader::new(&dirs[0], &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [actor, ours, theirs] = [("Alpha", "Actor"), ("Alpha", "Checkpoint"), ("Beta", "Checkpoint")].map(|(package, name)| vm.find_class(package, name).unwrap());
    let [pawn, weapon, ammo, stranger] = [(); 4].map(|()| vm.new_object(actor, None));
    let [checkpoint, other] = [ours, theirs].map(|class| vm.new_object(class, None));
    for (item, owner) in [(weapon, pawn), (ammo, weapon), (checkpoint, pawn), (other, pawn)] {
        vm.store.set(item, classes::Actor::Owner, Value::Object(Some(owner)));
    }
    let found = |vm: &mut Vm<std::sync::Arc<Loader>>, native: group::Iterator, this: Option<ObjectId>, class: ClassId| {
        let args = [Value::Object(Some(vm.class_object(class))), Value::Name(NameId::NONE)];
        let items = iterate(vm, native, this, &args, ObjectId(0));
        items.into_iter().filter(|item| matches!(item, &Value::Object(Some(object)) if walk_admits(vm, native, this, &args, object))).collect::<Vec<_>>()
    };
    assert_eq!(found(&mut vm, group::Iterator::AllActors, None, ours), [Value::Object(Some(checkpoint))]);
    let children = [pawn, weapon, ammo, checkpoint].map(|object| Value::Object(Some(object)));
    assert_eq!(found(&mut vm, group::Iterator::ChildActors, Some(pawn), actor), children);
    let every_actor = [Value::Object(Some(vm.class_object(actor)))];
    assert!(iterate(&mut vm, group::Iterator::ChildActors, Some(pawn), &every_actor, ObjectId(0)).contains(&Value::Object(Some(stranger))));
}

#[test]
fn a_walk_from_an_id_yields_the_tail_of_the_whole_walk() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
    package.property(actor, "bStatic", PropertyType::Bool, 0);
    let dir = package.write_to_temp("walk-from-id").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let actors = [(); 6].map(|()| vm.new_object(class, None));
    vm.store.set(actors[4], classes::Actor::bDeleteMe, Value::Bool(true));
    vm.store.set(actors[2], classes::Actor::bStatic, Value::Bool(true));
    let args = [Value::Object(Some(vm.class_object(class)))];
    for native in [group::Iterator::AllActors, group::Iterator::DynamicActors] {
        let whole = iterate(&mut vm, native, None, &args, ObjectId(0));
        let include_static = native == group::Iterator::AllActors;
        assert_eq!(whole.len(), if include_static { 5 } else { 4 });
        assert_eq!(whole.contains(&Value::Object(Some(actors[2]))), include_static);
        for from in actors {
            let tail: Vec<Value> = whole.iter().filter(|item| matches!(item, &&Value::Object(Some(object)) if object >= from)).cloned().collect();
            assert_eq!(iterate(&mut vm, native, None, &args, from), tail);
        }
    }
}

#[test]
fn a_list_walk_tests_the_tag_when_it_reaches_each_actor() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "Tag", PropertyType::Name, 0);
    let dir = package.write_to_temp("list-walk-per-step").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [first, second] = [(); 2].map(|()| vm.new_object(class, None));
    let wanted = vm.intern("Wanted");
    vm.store.set(first, classes::Actor::Tag, Value::Name(wanted));
    let args = [Value::Object(None), Value::Name(wanted)];
    let items = iterate(&mut vm, group::Iterator::AllActors, None, &args, ObjectId(0));
    assert!([first, second].iter().all(|&object| items.contains(&Value::Object(Some(object)))));
    assert!(!walk_admits(&mut vm, group::Iterator::AllActors, None, &args, second));
    vm.store.set(second, classes::Actor::Tag, Value::Name(wanted));
    assert!(walk_admits(&mut vm, group::Iterator::AllActors, None, &args, second));
}

#[test]
fn touching_actors_reads_the_live_list_at_each_step() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.array_property(actor, "Touching", PropertyType::Object, 0);
    package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
    let dir = package.write_to_temp("touching-live-walk").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [trigger, a, b, c, d, e] = [(); 6].map(|()| vm.new_object(class, None));
    let touching = [Some(a), Some(b), None, Some(c), Some(d)].map(Value::Object);
    vm.store.set(trigger, classes::Actor::Touching, Value::Array(touching.into()));
    vm.store.set(c, classes::Actor::bDeleteMe, Value::Bool(true));
    let mut walk = TouchingWalk::of(&mut vm, Some(Native::TouchingActors), Some(trigger), &[Value::Object(None)]).unwrap();
    let mut index = 0;
    assert_eq!(walk.next(&vm.store, &mut index), Some(a));
    vm.store.edit_words(trigger, classes::Actor::Touching, |words| {
        words.remove(0);
    });
    assert_eq!(walk.next(&vm.store, &mut index), Some(d));
    vm.store.edit_words(trigger, classes::Actor::Touching, |words| words.push(crate::memory::object_word(Some(e))));
    assert_eq!(walk.next(&vm.store, &mut index), Some(e));
    assert_eq!(walk.next(&vm.store, &mut index), None);
}
