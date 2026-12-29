use super::*;
use p2_test_package::{PackageBuilder, PropertyType};
use p2_unreal::Value;

#[test]
fn the_overlay_is_sent_when_live_world_geometry_changes() {
    let mut package = PackageBuilder::new("Lines");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let class = package.class("Actor", None);
    package.property(class, "Location", PropertyType::Struct(vector), 0);
    for name in ["CollisionRadius", "CollisionHeight"] {
        package.property(class, name, PropertyType::Float, 0);
    }
    for name in ["bCollideActors", "bBlockZeroExtentTraces", "bWorldGeometry"] {
        package.property(class, name, PropertyType::Bool, 0);
    }
    let dir = package.write_to_temp("level-lines").expect("the package is written");
    let mut loader = Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
    loader.load("Lines").expect("the package loads");
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Lines", "Actor").expect("the class is found");
    let mut reads = LevelLineReads::default();
    let mut read = |vm: &mut Vm<Arc<Loader>>, new: &[ObjectId]| {
        let mut frame = ParticleFrame::default();
        reads.read(vm, new, &[], &mut frame);
        frame.level_lines
    };
    assert!(read(&mut vm, &[]).is_some());
    let bucket = vm.new_object(class, None);
    for flag in [classes::Actor::bCollideActors, classes::Actor::bBlockZeroExtentTraces, classes::Actor::bWorldGeometry] {
        vm.store.set(bucket, flag, Value::Bool(true));
    }
    vm.store.set(bucket, classes::Actor::CollisionRadius, Value::Float(10.0));
    vm.store.set(bucket, classes::Actor::CollisionHeight, Value::Float(10.0));
    let world = Arc::clone(vm.static_world());
    let (from, to) = (Vector::new(0.0, 0.0, 100.0), Vector::new(0.0, 0.0, -100.0));
    let lines = read(&mut vm, &[bucket]).expect("the bucket is world geometry the static world does not hold");
    assert!(world.line_now(from, to, &lines, None).is_some());
    assert!(read(&mut vm, &[]).is_none());
    vm.store.set(bucket, classes::Actor::bCollideActors, Value::Bool(false));
    let lines = read(&mut vm, &[bucket]).expect("the bucket stopped blocking");
    assert!(world.line_now(from, to, &lines, None).is_none());
}
