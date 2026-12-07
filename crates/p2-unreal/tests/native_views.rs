mod common;

use common::load_fixture;
use p2_package::flags::RF_NATIVE;
use p2_test_package::{PackageBuilder, PropertyType};
use p2_unreal::classes::Actor;
use p2_unreal::{Error, Value};

#[test]
fn a_class_the_header_does_not_hold_reads_native_fields_by_name() {
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.int_property(actor, "Padding", 0);
    package.property(actor, "DrawScale", PropertyType::Float, 0);

    let mut vm = load_fixture(&package, "native-views-by-name");
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let object = vm.new_object(class, None);
    assert!(vm.store.set(object, Actor::DrawScale, Value::Float(2.5)));
    assert_eq!(vm.store.read(object, Actor::DrawScale), 2.5);
    assert_eq!(vm.store.get(object, "DrawScale"), Some(Value::Float(2.5)));
}

#[test]
fn a_native_class_that_differs_from_the_header_does_not_load() {
    let mut package = PackageBuilder::new("Engine");
    let actor = package.class("Actor", None);
    package.object_flags(actor, RF_NATIVE);
    package.int_property(actor, "Padding", 0);

    let mut vm = load_fixture(&package, "native-views-mismatch");
    assert!(matches!(vm.find_class("Engine", "Actor"), Err(Error::NativeLayout(_))));
}
