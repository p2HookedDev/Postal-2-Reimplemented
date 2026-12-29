use std::sync::Arc;

use p2_package::Loader;
use p2_test_package::{PackageBuilder, PropertyType};

use crate::{ObjectId, Value, Vm, classes};

fn placed(vm: &mut Vm<Arc<Loader>>, class: &str, location: [f32; 3]) -> ObjectId {
    let class = vm.find_class("Fixture", class).unwrap();
    let actor = vm.new_object(class, None);
    vm.store.set_vector(actor, classes::Actor::Location, location.into());
    vm.store.set_vector(actor, classes::Actor::DrawScale3D, [1.0; 3].into());
    actor
}

fn sphere(vm: &mut Vm<Arc<Loader>>, actor: ObjectId) -> [f32; 4] {
    match vm.render_bounding_sphere(actor) {
        Value::Struct(members) => std::array::from_fn(|i| members.get(i).map_or(f32::NAN, crate::interp::float)),
        _ => [f32::NAN; 4],
    }
}

#[test]
fn the_render_sphere_takes_the_pre_pivot_off_before_the_turn_and_wraps_a_fluid_grid() {
    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let actor = package.class("Actor", None);
    for name in ["Location", "DrawScale3D", "PrePivot"] {
        package.property(actor, name, PropertyType::Struct(vector), 0);
    }
    for name in ["CollisionRadius", "CollisionHeight"] {
        package.property(actor, name, PropertyType::Float, 0);
    }
    let fluid = package.class("FluidSurfaceInfo", Some(actor));
    package.property(fluid, "FluidGridType", PropertyType::Byte, 0);
    package.property(fluid, "FluidGridSpacing", PropertyType::Float, 0);
    for name in ["FluidXSize", "FluidYSize"] {
        package.property(fluid, name, PropertyType::Int, 0);
    }
    let dir = package.write_to_temp("render-bounding-sphere").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));

    let plain = placed(&mut vm, "Actor", [100.0, 0.0, 0.0]);
    vm.store.set_vector(plain, classes::Actor::PrePivot, [0.0, 0.0, 10.0].into());
    vm.store.set(plain, classes::Actor::CollisionRadius, Value::Float(3.0));
    vm.store.set(plain, classes::Actor::CollisionHeight, Value::Float(4.0));
    assert_eq!(sphere(&mut vm, plain), [5.0, 100.0, 0.0, -10.0]);

    let fluid = placed(&mut vm, "FluidSurfaceInfo", [100.0, 200.0, 300.0]);
    vm.store.set(fluid, classes::FluidSurfaceInfo::FluidGridSpacing, Value::Float(20.0));
    vm.store.set(fluid, classes::FluidSurfaceInfo::FluidXSize, Value::Int(11));
    vm.store.set(fluid, classes::FluidSurfaceInfo::FluidYSize, Value::Int(5));
    let [radius, x, y, z] = sphere(&mut vm, fluid);
    assert!((radius - 11625f32.sqrt() * 1.001).abs() < 1e-3 && [x, y, z] == [100.0, 200.0, 300.0]);
}
