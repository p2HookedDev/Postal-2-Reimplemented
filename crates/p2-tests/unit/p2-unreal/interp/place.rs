use std::sync::Arc;

use p2_package::Loader;

use super::*;
use crate::object_store::tests::actor_vm;

fn stamp_of(vm: &Vm<Arc<Loader>>, actor: ObjectId, target: Target) -> Stamp {
    match target {
        Target::Place(place) => vm.store.stamp_at(actor, vm.span(&place)),
        Target::Nowhere | Target::Constant(_) => panic!("no place"),
    }
}

#[test]
fn script_places_inside_a_drawn_property_are_drawn() {
    let (vm, actor) = actor_vm("drawn-stamp-places");
    let class = vm.store.object(actor).class.unwrap();
    let property = |name: &str| vm.instance_target(actor, class, vm.store.property_index(class, name).unwrap());
    assert_eq!(stamp_of(&vm, actor, vm.struct_member_target(property("Location"), 1)), Stamp::Drawn);
    assert_eq!(stamp_of(&vm, actor, vm.struct_member_target(property("Acceleration"), 1)), Stamp::Written);
    assert_eq!(stamp_of(&vm, actor, property("TimerCounter")), Stamp::Written);
    let Target::Place(skins) = property("Skins") else { panic!("Skins") };
    assert_eq!(stamp_of(&vm, actor, vm.element(skins, 2)), Stamp::Drawn);
}
