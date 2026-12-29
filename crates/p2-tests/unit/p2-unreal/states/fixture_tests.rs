use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::CPF_PARM;
use p2_test_package::token::Token;
use p2_test_package::{PackageBuilder, PropertyType, Script};

use crate::{NameId, Value, Vm};

pub(super) fn load(package: &PackageBuilder, dir: &str) -> Vm<Arc<Loader>> {
    let dir = package.write_to_temp(dir).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

#[test]
fn a_goto_to_the_current_state_keeps_disabled_probes_and_one_to_a_missing_state_leaves_the_state() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Door", None);
    let state = package.state(class, "Open");
    let begin = package.name("Begin");
    package.script(state, Script::new().token(Token::Stop).label_table(&[(begin, 0)]));

    let mut vm = load(&package, "goto-state");
    let class = vm.find_class("Fixture", "Door").unwrap();
    let door = vm.new_object(class, None);
    let (open, missing) = (vm.intern("Open"), vm.intern("Missing"));
    let touch = 1_u64 << 13;
    vm.goto_state(door, open, NameId::NONE).unwrap();
    vm.script.states.set_probes_disabled(door, touch);
    vm.script.states.changed.clear();
    vm.goto_state(door, open, NameId::NONE).unwrap();
    assert_eq!(vm.script.states.probes_disabled(door), touch);
    assert!(!vm.script.states.changed.contains(&door));
    assert_eq!(vm.script.states.of(door).and_then(|s| s.code), Some(0));

    vm.goto_state(door, missing, NameId::NONE).unwrap();
    assert_eq!(vm.state_name(door), NameId::NONE);
    assert_eq!(vm.script.states.probes_disabled(door), 0);
    assert!(!vm.script.states.changed.contains(&door));
}

#[test]
fn a_fresh_frame_probes_every_name_then_the_class_masks_apply_outside_a_state_and_the_states_inside_it() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Door", None);
    package.probe(class, 13);
    let open = package.state(class, "Open");
    package.probe(open, 36);
    let shut = package.state(class, "Shut");
    let begin = package.name("Begin");
    for state in [open, shut] {
        package.script(state, Script::new().token(Token::Stop).label_table(&[(begin, 0)]));
    }

    let mut vm = load(&package, "probe-masks");
    let class = vm.find_class("Fixture", "Door").unwrap();
    let doors = [(); 2].map(|()| vm.new_object(class, None));
    let (open, shut) = (vm.intern("Open"), vm.intern("Shut"));
    let probing = |vm: &mut Vm<Arc<Loader>>, door| [13, 15, 36].map(|bit| vm.is_probing(door, bit));
    for door in doors {
        vm.init_execution(door);
        assert_eq!(probing(&mut vm, door), [true; 3]);
    }
    for door in doors {
        vm.goto_state(door, open, NameId::NONE).unwrap();
        assert_eq!(probing(&mut vm, door), [true, false, true]);
    }
    vm.goto_state(doors[0], shut, NameId::NONE).unwrap();
    assert_eq!(probing(&mut vm, doors[0]), [false; 3]);
    vm.goto_state(doors[0], NameId::NONE, NameId::NONE).unwrap();
    assert_eq!(probing(&mut vm, doors[0]), [true, false, false]);
    vm.script.states.set_probes_disabled(doors[1], 1 << 36);
    assert_eq!(probing(&mut vm, doors[1]), [true, false, false]);
}

#[test]
fn an_event_skips_a_deleted_object_and_a_direct_call_does_not() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    let count = package.int_property(class, "Count", 0);
    package.property(class, "bDeleteMe", PropertyType::Bool, 0);
    package.default_int(class, "Count", 1);
    let set_count = package.function(class, "SetCount", 0);
    let new_count = package.int_property(set_count, "NewCount", CPF_PARM);
    let assign = Script::new().token(Token::Let).token(Token::InstanceVariable).object(count).token(Token::LocalVariable).object(new_count);
    package.script(set_count, assign.token(Token::Return).token(Token::Nothing));

    let mut vm = load(&package, "deleted-events");
    let class = vm.find_class("Fixture", "Thing").unwrap();
    let thing = vm.new_object(class, None);
    assert!(vm.store.set(thing, "bDeleteMe", Value::Bool(true)));
    vm.event(thing, "SetCount", [Value::Int(5)]).unwrap();
    assert_eq!(vm.store.get(thing, "Count"), Some(Value::Int(1)));

    let function = vm.find_function(class, "SetCount").unwrap().unwrap();
    vm.call(&function, Some(thing), class, [Value::Int(5)]).unwrap();
    assert_eq!(vm.store.get(thing, "Count"), Some(Value::Int(5)));
}

#[test]
fn an_actor_gets_events_only_once_its_level_has_begun_play() {
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "Level", PropertyType::Object, 0);
    let count = package.int_property(actor, "Count", 0);
    let level = package.class("LevelInfo", Some(actor));
    package.property(level, "bBegunPlay", PropertyType::Bool, 0);
    let set_count = package.function(actor, "SetCount", 0);
    let new_count = package.int_property(set_count, "NewCount", CPF_PARM);
    let assign = Script::new().token(Token::Let).token(Token::InstanceVariable).object(count).token(Token::LocalVariable).object(new_count);
    package.script(set_count, assign.token(Token::Return).token(Token::Nothing));

    let mut vm = load(&package, "begun-play-events");
    let level_class = vm.find_class("Fixture", "LevelInfo").unwrap();
    let level = vm.new_object(level_class, None);
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let thing = vm.new_object(class, None);
    assert!(vm.store.set(thing, "Level", Value::Object(Some(level))));
    vm.event(thing, "SetCount", [Value::Int(5)]).unwrap();
    assert_eq!(vm.store.get(thing, "Count"), Some(Value::Int(0)));
    assert!(vm.store.set(level, "bBegunPlay", Value::Bool(true)));
    vm.event(thing, "SetCount", [Value::Int(5)]).unwrap();
    assert_eq!(vm.store.get(thing, "Count"), Some(Value::Int(5)));
}
