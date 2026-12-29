use super::missing_from;
use crate::ObjectId;

#[test]
fn ended_and_begun_keep_list_order() {
    let ids = |list: &[u32]| list.iter().map(|&i| ObjectId(i)).collect::<Vec<_>>();
    let (before, now) = (ids(&[5, 1, 4, 2]), ids(&[3, 2, 6, 5]));
    assert_eq!(missing_from(&before, &now).collect::<Vec<_>>(), ids(&[1, 4]));
    assert_eq!(missing_from(&now, &before).collect::<Vec<_>>(), ids(&[3, 6]));
    assert_eq!(missing_from(&before, &ids(&[2, 4, 1, 5])).count(), 0);
    assert_eq!(missing_from(&[], &now).count(), 0);
    assert_eq!(missing_from(&now, &[]).collect::<Vec<_>>(), now);
}

#[test]
fn an_actor_may_overlap_its_owner_but_not_its_base() {
    use p2_test_package::{PackageBuilder, PropertyType};
    use crate::{Value, Vm, classes};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Actor", None);
    for name in ["Owner", "Base"] {
        package.property(class, name, PropertyType::Object, 0);
    }
    package.property(class, "bBlockNonZeroExtentTraces", PropertyType::Bool, 0);
    let dir = package.write_to_temp("overlap-owner").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [item, owner] = [(); 2].map(|()| vm.new_object(class, None));
    for actor in [item, owner] {
        vm.store.set(actor, classes::Actor::bBlockNonZeroExtentTraces, Value::Bool(true));
    }
    vm.store.set(item, classes::Actor::Owner, Value::Object(Some(owner)));
    assert!(vm.may_overlap(item, owner) && vm.may_overlap(owner, item));
    vm.store.set(item, classes::Actor::Base, Value::Object(Some(owner)));
    assert!(!vm.may_overlap(item, owner) && !vm.may_overlap(owner, item));
}
