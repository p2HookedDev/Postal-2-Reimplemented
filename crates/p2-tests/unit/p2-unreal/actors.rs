use super::{
    BEGUN_EVENTS, DynamicActors, OverlapSide, SPAWN_EVENTS, cylinders_meet, encroachment_tested,
    next_level_actor, overlap_allowed, same_members,
};
use crate::ObjectId;

#[test]
fn tick_probe_bit_is_the_tick_name_s() {
    assert_eq!(crate::states::probe_bit("Tick"), Some(crate::enums::EProbe::Tick as u32));
}

#[test]
fn destroy_level_walk() {
    let mut actors: std::collections::BTreeSet<ObjectId> = [1, 3, 5].map(ObjectId).into();
    assert_eq!(next_level_actor(&actors, None), Some(ObjectId(1)));
    actors.insert(ObjectId(9));
    actors.remove(&ObjectId(3));
    assert_eq!(next_level_actor(&actors, Some(ObjectId(1))), Some(ObjectId(5)));
    assert_eq!(next_level_actor(&actors, Some(ObjectId(5))), Some(ObjectId(9)));
    assert_eq!(next_level_actor(&actors, Some(ObjectId(9))), None);
    assert_eq!(next_level_actor(&std::collections::BTreeSet::new(), None), None);
}

#[test]
fn destroy_refuses_an_actor_without_authority_unless_it_is_net_temporary() {
    use crate::enums::ENetRole;
    use crate::{Value, classes};
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "Role", PropertyType::Byte, 0);
    package.property(actor, "bNetTemporary", PropertyType::Bool, 0);
    package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
    let dir = package.write_to_temp("destroy-role").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = crate::Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [proxy, temporary, owned] = [(); 3].map(|()| vm.new_object(class, None));
    for (actor, role) in [(proxy, ENetRole::SimulatedProxy), (temporary, ENetRole::SimulatedProxy), (owned, ENetRole::Authority)] {
        vm.store.set(actor, classes::Actor::Role, Value::Byte(role as u8));
    }
    vm.store.set(temporary, classes::Actor::bNetTemporary, Value::Bool(true));
    assert!(!vm.destroy(proxy).unwrap());
    assert!(!vm.store.is_deleted(proxy));
    assert!(vm.destroy(temporary).unwrap());
    assert!(vm.destroy(owned).unwrap());
    assert!(vm.store.is_deleted(owned));
}

#[test]
fn encroachment_test_gate() {
    assert!(!encroachment_tested([false, false, false, false]));
    assert!(encroachment_tested([true, false, false, false]));
    assert!(encroachment_tested([false, true, false, false]));
    assert!(encroachment_tested([false, false, true, false]));
    assert!(encroachment_tested([false, false, false, true]));
}

#[test]
fn spawn_event_order() {
    let names = |events: [crate::states::Event; 2]| events.map(|event| crate::states::EVENT_NAMES[event as usize]);
    assert_eq!(names(SPAWN_EVENTS), ["PreBeginPlay", "BeginPlay"]);
    assert_eq!(names(BEGUN_EVENTS), ["PostBeginPlay", "SetInitialState"]);
}

#[test]
fn overlap_rejects() {
    let plain = OverlapSide { blocks_extent: true, ..OverlapSide::default() };
    let allowed = overlap_allowed;
    assert!(allowed(plain, plain));
    let brush = OverlapSide { brush: true, ..plain };
    assert!(!allowed(brush, brush));
    assert!(allowed(brush, plain));
    let encroacher = OverlapSide { encroacher: true, ..plain };
    assert!(!allowed(encroacher, encroacher));
    assert!(allowed(encroacher, plain));
    let pawns_only = OverlapSide { only_affect_pawns: true, ..plain };
    let pawn = OverlapSide { pawn: true, ..plain };
    assert!(!allowed(pawns_only, plain));
    assert!(!allowed(plain, pawns_only));
    assert!(allowed(pawns_only, pawn));
    assert!(allowed(pawn, pawns_only));
    let no_extent = OverlapSide::default();
    assert!(!allowed(no_extent, plain));
    assert!(!allowed(plain, no_extent));
}

#[test]
fn cylinders_meet_strictly_inside() {
    let at = |x: f32, y: f32, z: f32| p2_math::Vector::from([x, y, z]);
    assert!(cylinders_meet(at(0.0, 0.0, 0.0), at(3.0, 4.0, 0.0), 5.5, 1.0));
    assert!(!cylinders_meet(at(0.0, 0.0, 0.0), at(3.0, 4.0, 0.0), 5.0, 1.0));
    assert!(cylinders_meet(at(0.0, 0.0, 10.0), at(0.0, 0.0, 0.5), 1.0, 10.0));
    assert!(!cylinders_meet(at(0.0, 0.0, 0.0), at(0.0, 0.0, -10.0), 1.0, 10.0));
}

#[test]
fn same_members_ignores_order() {
    let ids = |list: &[u32]| list.iter().map(|&i| ObjectId(i)).collect::<Vec<_>>();
    let (a, b) = (ids(&[1, 2, 3]), ids(&[3, 1, 2]));
    assert!(same_members(a.iter().copied(), &b));
    assert!(same_members(std::iter::empty(), &[]));
    assert!(!same_members(a.iter().copied(), &ids(&[1, 2])));
    assert!(!same_members(ids(&[1, 2]).into_iter(), &a));
    assert!(!same_members(std::iter::empty(), &ids(&[4])));
}

#[test]
fn dynamic_actors_keep_creation_order() {
    let mut list = DynamicActors::default();
    let is_static = |actor: ObjectId| actor == ObjectId(3);
    for id in [1, 2, 3, 4] {
        list.added(ObjectId(id));
    }
    assert_eq!(list.walk(is_static), [ObjectId(1), ObjectId(2), ObjectId(4)]);
    list.removed(ObjectId(2));
    list.added(ObjectId(5));
    list.added(ObjectId(6));
    list.removed(ObjectId(6));
    assert_eq!(list.walk(is_static), [ObjectId(1), ObjectId(4), ObjectId(5)]);
    list.added(ObjectId(5));
    assert_eq!(list.walk(is_static), [ObjectId(1), ObjectId(4), ObjectId(5)]);
    list.added(ObjectId(7));
    list.clear();
    assert!(list.walk(is_static).is_empty());
}

#[test]
fn the_destroy_walk_merges_linked_statics_in_level_order() {
    let mut list = DynamicActors::default();
    for id in [1, 3, 4, 7] {
        list.added(ObjectId(id));
    }
    list.sort_new(|actor| actor == ObjectId(3) || actor == ObjectId(4));
    list.linked_statics = Some([ObjectId(3), ObjectId(9)].into_iter().collect());
    let mut walked = Vec::new();
    let mut at = None;
    while let Some(actor) = list.next_after(at) {
        walked.push(actor);
        at = Some(actor);
        if actor == ObjectId(3) {
            list.removed(ObjectId(7));
            list.added(ObjectId(8));
            list.sort_new(|_| false);
        }
    }
    assert_eq!(walked, [ObjectId(1), ObjectId(3), ObjectId(8), ObjectId(9)]);
}
