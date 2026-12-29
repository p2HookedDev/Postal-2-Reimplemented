use std::sync::Arc;

use p2_package::Loader;
use p2_test_package::{PackageBuilder, PropertyType};

use crate::{ObjectId, Value, Vm, classes};

pub(crate) fn actor_vm(dir: &str) -> (Vm<Arc<Loader>>, ObjectId) {
    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let actor = package.class("Actor", None);
    for name in ["Location", "Acceleration"] {
        package.property(actor, name, PropertyType::Struct(vector), 0);
    }
    for name in ["TimerCounter", "MoveTimer", "OldZ", "LastRenderTime", "TimeSeconds"] {
        package.property(actor, name, PropertyType::Float, 0);
    }
    package.array_property(actor, "Skins", PropertyType::Object, 0);
    let dir = package.write_to_temp(dir).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let object = vm.new_object(class, None);
    vm.store.next_stamp();
    (vm, object)
}

fn stamps(vm: &Vm<Arc<Loader>>, object: ObjectId) -> (u64, u64) {
    let object = vm.store.object(object);
    (object.written(), object.drawn())
}

#[test]
fn render_feedback_is_readable_without_invalidating_actor_caches() {
    let (mut vm, actor) = actor_vm("render-feedback-stamp");
    let level = vm.new_object(vm.store.object(actor).class.unwrap(), None);
    vm.level = Some(level);
    assert!(vm.store.set(level, classes::LevelInfo::TimeSeconds, Value::Float(3.25)));
    vm.store.next_stamp();
    let before = stamps(&vm, actor);
    vm.mark_rendered(actor).unwrap();
    assert_eq!(vm.store.read_or(actor, classes::Actor::LastRenderTime, 0.0), 3.25);
    assert_eq!(stamps(&vm, actor), before);
    assert!(vm.store.set(actor, classes::Actor::LastRenderTime, Value::Float(0.0)));
    assert!(stamps(&vm, actor).0 > before.0);
}

#[test]
fn only_a_changed_drawn_property_moves_drawn() {
    let (mut vm, actor) = actor_vm("drawn-stamp-store");
    for name in [classes::Actor::TimerCounter, classes::Controller::MoveTimer, classes::Pawn::OldZ] {
        assert!(vm.store.set(actor, name, Value::Float(2.0)));
    }
    vm.store.set_vector(actor, classes::Actor::Acceleration, [1.0, 2.0, 3.0].into());
    vm.store.set_vector(actor, classes::Actor::Location, [0.0; 3].into());
    assert_eq!(stamps(&vm, actor), (1, 0));
    vm.store.next_stamp();
    vm.store.set_vector(actor, classes::Actor::Location, [0.0, 5.0, 0.0].into());
    assert_eq!(stamps(&vm, actor), (2, 2));
    vm.store.next_stamp();
    assert!(vm.store.set_path(actor, &["Location", "Z"], Value::Float(1.0)));
    assert_eq!(stamps(&vm, actor), (3, 3));
    vm.store.next_stamp();
    assert!(vm.store.set_undrawn(actor, classes::Actor::Location, Value::Vector([7.0; 3].into())));
    assert_eq!(stamps(&vm, actor), (4, 3));
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "not on the drawn list")]
fn a_host_read_off_the_drawn_list_fails_in_debug_builds() {
    let (vm, actor) = actor_vm("drawn-stamp-guard");
    vm.store.reading_drawn(|| vm.store.vector(actor, classes::Actor::Location));
    vm.store.reading_drawn(|| vm.store.read_or(actor, classes::Actor::TimerCounter, 0.0));
}
