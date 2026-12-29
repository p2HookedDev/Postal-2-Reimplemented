use super::{relative_rotation, world_rotation};
use p2_math::Rotator;

fn close(a: Rotator, b: Rotator) -> bool {
    a.axes().iter().zip(b.axes()).all(|(x, y)| (*x - y).size() < 1e-3)
}

#[test]
fn relative_rotation_turns_with_the_base() {
    let relative = Rotator::new(2000, 4000, 1000);
    assert!(close(world_rotation(Rotator::default(), relative), relative));
    assert!(close(world_rotation(Rotator::new(0, 16384, 0), Rotator::new(0, 16384, 0)), Rotator::new(0, 32768, 0)));
    let base = Rotator::new(0, 8192, 0);
    let world = world_rotation(base, Rotator::new(4096, 0, 0));
    assert!((world.axes()[0] - base.rotate(Rotator::new(4096, 0, 0).axes()[0])).size() < 1e-3);
}

fn fixture_vm<const N: usize>(dir: &str, properties: [(&str, p2_test_package::PropertyType); N]) -> crate::Vm<std::sync::Arc<p2_package::Loader>> {
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    for (name, ty) in properties {
        package.property(actor, name, ty, 0);
    }
    package.class("SkeletalMesh", None);
    let dir = package.write_to_temp(dir).unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    crate::Vm::new(std::sync::Arc::new(loader))
}

#[test]
fn attach_to_bone_takes_an_attachment_destroyed_this_tick() {
    use crate::{Value, classes, native_id::group};
    use p2_test_package::PropertyType;
    let mut vm = fixture_vm("attach-destroyed", [("Mesh", PropertyType::Object), ("Base", PropertyType::Object), ("AttachmentBone", PropertyType::Name), ("bDeleteMe", PropertyType::Bool)]);
    let [actor, skeletal] = [("Fixture", "Actor"), ("Fixture", "SkeletalMesh")].map(|(package, name)| vm.find_class(package, name).unwrap());
    let [pawn, weapon] = [(); 2].map(|()| vm.new_object(actor, None));
    let mesh = vm.new_object(skeletal, None);
    vm.store.set(pawn, classes::Actor::Mesh, Value::Object(Some(mesh)));
    vm.store.set(weapon, classes::Actor::bDeleteMe, Value::Bool(true));
    let mut args = [Value::Object(Some(weapon)), Value::Name(vm.intern("weapon_bone"))];
    assert_eq!(super::placement_native(&mut vm, group::Placement::AttachToBone, Some(pawn), &mut args, super::OutputPair::Distinct).unwrap(), Some(Value::Bool(true)));
    assert_eq!(vm.store.read_or(weapon, classes::Actor::Base, None), Some(pawn));
}

#[test]
fn setters_mark_the_actor_net_dirty_and_the_same_static_mesh_does_nothing() {
    use crate::{Value, classes, native_id::group};
    use p2_test_package::PropertyType;
    let mut vm = fixture_vm("setters-net-dirty", [("StaticMesh", PropertyType::Object), ("DrawScale", PropertyType::Float), ("bNetDirty", PropertyType::Bool)]);
    let actor = vm.find_class("Fixture", "Actor").unwrap();
    let [prop, mesh] = [(); 2].map(|()| vm.new_object(actor, None));
    let set = |vm: &mut crate::Vm<std::sync::Arc<p2_package::Loader>>, native: group::Placement, value: Value| {
        vm.store.set(prop, classes::Actor::bNetDirty, Value::Bool(false));
        super::placement_native(vm, native, Some(prop), &mut [value], super::OutputPair::Distinct).unwrap();
        vm.store.read_or(prop, classes::Actor::bNetDirty, false)
    };
    assert!(!set(&mut vm, group::Placement::SetStaticMesh, Value::Object(None)));
    assert!(set(&mut vm, group::Placement::SetStaticMesh, Value::Object(Some(mesh))));
    assert_eq!(vm.store.read_or(prop, classes::Actor::StaticMesh, None), Some(mesh));
    assert!(set(&mut vm, group::Placement::SetDrawScale, Value::Float(2.0)));
}

#[test]
fn relative_rotation_undoes_world_rotation() {
    let base = Rotator::new(1500, 9000, -3000);
    let relative = Rotator::new(2000, 4000, 1000);
    assert!(close(relative_rotation(base, world_rotation(base, relative)), relative));
    assert!(close(relative_rotation(Rotator::new(0, 16384, 0), Rotator::new(0, 32768, 0)), Rotator::new(0, 16384, 0)));
}
