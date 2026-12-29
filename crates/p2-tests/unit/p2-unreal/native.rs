use std::sync::Arc;

use p2_test_package::{PackageBuilder, PropertyType};

use crate::{PropertyName, Vm, classes};

#[test]
fn a_header_field_in_a_class_without_its_native_class_takes_the_by_name_slot() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    package.int_property(class, "Count", 0);
    package.property(class, "bdeleteme", PropertyType::Bool, 0);
    package.property(class, "Tag", PropertyType::Name, 0);
    let dir = package.write_to_temp("foreign-native-slots").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Thing").unwrap();
    let deleted = classes::Actor::bDeleteMe;
    let timer = classes::Actor::LatentFloat;
    let cached = || vm.store.class(class).foreign_slots.0.each_ref().map(|slot| slot.load(super::Ordering::Relaxed));
    assert!(deleted.slot_in(&vm.store, class).is_some());
    assert_eq!(timer.slot_in(&vm.store, class), None);
    let warm = cached();
    assert!(deleted.slot_in(&vm.store, class).is_some());
    assert_eq!(cached(), warm);

    for (native, header) in super::CLASSES.iter().enumerate() {
        for (own, declared) in header.fields.iter().enumerate() {
            let field = super::Field::<super::Untyped>::new(native as u16, own as u16, declared.word);
            let expected = vm.store.property_index(class, declared.name);
            for _ in 0..2 {
                assert_eq!(field.slot_in(&vm.store, class), expected, "{}.{}", header.name, declared.name);
            }
        }
    }
    assert!(classes::Actor::bDeleteMe.slot_in(&vm.store, class).is_some());
    assert!(classes::Actor::Location.slot_in(&vm.store, class).is_none());
}
