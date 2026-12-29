use std::sync::Arc;

use p2_collision::{LineShape, MeshCollision, Primitive, StaticShape, StaticWorld};
use p2_math::{Rotator, Vector};
use p2_test_package::{PackageBuilder, PropertyType};

use super::{actor_slot, cached};
use crate::{LineBlocking, Value, Vm, classes};

#[test]
fn script_trace_returns_the_floor_material_with_two_omitted_arguments_and_clears_it_on_a_miss() {
    use p2_assets::{BspNode, BspSurface, Model, Vert};
    use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_OUT_PARM, CPF_PARM, FUNC_NATIVE};
    use p2_test_package::{DefaultValue, Script, token::Token};

    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for component in ["X", "Y", "Z"] {
        package.property(vector, component, PropertyType::Float, 0);
    }
    const TYPE: &str = "SurfaceType";
    const OUTPUT: &str = "Surface";
    let material = package.class("Material", None);
    package.property(material, TYPE, PropertyType::Byte, 0);
    let floor = package.object(material, "Floor");
    package.default_value(floor, TYPE, DefaultValue::Byte(3));
    let next = package.object(material, "NextFloor");
    package.default_value(next, TYPE, DefaultValue::Byte(7));
    let actor = package.class("Actor", None);
    let surface = package.property(actor, OUTPUT, PropertyType::ObjectOf(material), 0);
    let trace = package.function(actor, "Trace", FUNC_NATIVE);
    let out = CPF_PARM | CPF_OUT_PARM;
    let opt = CPF_PARM | CPF_OPTIONAL_PARM;
    for (name, flags) in [("HitLocation", out), ("HitNormal", out), ("End", CPF_PARM), ("Start", opt)] {
        package.property(trace, name, PropertyType::Struct(vector), flags);
    }
    package.property(trace, "Actors", PropertyType::Bool, opt);
    package.property(trace, "Extent", PropertyType::Struct(vector), opt);
    package.property(trace, "Material", PropertyType::ObjectOf(material), opt | CPF_OUT_PARM);
    let probe = package.function(actor, "Probe", 0);
    let end = package.property(probe, "End", PropertyType::Struct(vector), CPF_PARM);
    let loc = package.property(probe, "Location", PropertyType::Struct(vector), 0);
    let normal = package.property(probe, "Normal", PropertyType::Struct(vector), 0);
    package.script(probe, Script::new().token(Token::Return).token(Token::FinalFunction).object(trace)
        .token(Token::LocalVariable).object(loc).token(Token::LocalVariable).object(normal)
        .token(Token::LocalVariable).object(end).token(Token::VectorConst).int(0).int(0).int(10f32.to_bits() as i32)
        .token(Token::Nothing).token(Token::Nothing).token(Token::InstanceVariable).object(surface).token(Token::EndFunctionParms));
    let dir = package.write_to_temp("script-floor-material").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let actor = vm.find_class("Fixture", "Actor").unwrap();
    let level = vm.new_object(actor, None);
    let walker = vm.new_object(actor, None);
    let probe = vm.find_function(actor, "Probe").unwrap().unwrap();
    let plane = [0.0, 0.0, 1.0, 0.0];
    let model = Model {
        root_outside: true,
        points: vec![[-20.0, 0.0, 0.0], [1.0, -20.0, 0.0], [1.0, 20.0, 0.0], [20.0, 0.0, 0.0]],
        verts: [0, 1, 2, 1, 3, 2].into_iter().map(|point| Vert { point, side: None }).collect(),
        nodes: (0..2).map(|surface| BspNode {
            plane, node_flags: 0, vert_pool: 3 * surface, surface, back: None, front: None, coplanar: (surface == 0).then_some(1), collision_bound: None,
            render_bound: None, zones: [0; 2], num_vertices: 3, leaves: [-1; 2], section: None, first_vertex: 0, light_map: None,
        }).collect(),
        surfaces: [floor, next].into_iter().map(|material| BspSurface {
            material, poly_flags: 0, base: 0, normal: 0, texture_u: 0, texture_v: 0, brush_poly: None, actor: 0, plane, light_map_scale: 32.0,
        }).collect(),
        ..Model::default()
    };
    vm.level = Some(level);
    vm.world.map = Some(probe.package);
    vm.world.statics = Arc::new(StaticWorld::new(Some(model), Vec::new(), Some(level.0)));
    let end = |x, z| [Value::Vector(Vector::new(x, 0.0, z))];
    for (x, expected) in [(0.0, 3), (2.04, 3), (3.0, 7)] {
        assert_eq!(vm.call(&probe, Some(walker), actor, end(x, -10.0)).unwrap(), Some(Value::Object(Some(level))));
        let Some(Value::Object(Some(hit))) = vm.store.get(walker, OUTPUT) else { panic!("no floor material") };
        assert_eq!(vm.store.get(hit, TYPE), Some(Value::Byte(expected)));
    }
    assert_eq!(vm.call(&probe, Some(walker), actor, end(0.0, 5.0)).unwrap(), Some(Value::Object(None)));
    assert_eq!(vm.store.get(walker, OUTPUT), Some(Value::Object(None)));
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn traces_and_the_particle_line_follow_the_live_collision_flags() {
    let mut package = PackageBuilder::new("Fixture");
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
    let dir = package.write_to_temp("live-collision-flags").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [wall, bucket] = [(); 2].map(|()| vm.new_object(class, None));
    for actor in [wall, bucket] {
        for flag in [classes::Actor::bCollideActors, classes::Actor::bBlockZeroExtentTraces, classes::Actor::bWorldGeometry] {
            vm.store.set(actor, flag, Value::Bool(true));
        }
    }
    let slab = Arc::new(MeshCollision::placed([[[-50.0, -50.0, -5.0], [50.0, -50.0, -5.0], [0.0, 50.0, -5.0]]], Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO));
    let line = StaticShape { shape: slab, primitive: Primitive::StaticMesh, owner: wall.0 };
    vm.world.statics = Arc::new(StaticWorld::new(None, Vec::new(), None).with_shapes(vec![line], Vec::new()));
    *actor_slot(&mut vm.world.static_actors, wall) |= cached::LINE;
    let (from, to) = (Vector::new(0.0, 0.0, 20.0), Vector::new(0.0, 0.0, -20.0));
    assert!(vm.trace_static_world(from, to, Vector::ZERO).is_some());
    assert!(vm.static_line_cached(wall) && !vm.static_line_cached(bucket));
    assert_eq!(vm.particle_line_blocking(wall), LineBlocking::Stops);
    vm.store.set(wall, classes::Actor::bBlockZeroExtentTraces, Value::Bool(false));
    assert!(vm.trace_static_world(from, to, Vector::ZERO).is_none());
    assert_eq!(vm.particle_line_blocking(wall), LineBlocking::Passes);

    vm.store.set(bucket, classes::Actor::Location, Value::Vector([0.0, 0.0, -30.0].into()));
    vm.store.set(bucket, classes::Actor::CollisionRadius, Value::Float(10.0));
    assert_eq!(vm.particle_line_blocking(bucket), LineBlocking::Stops);
    assert!(matches!(vm.line_shape(bucket), Some(LineShape::Cylinder(cylinder)) if cylinder.owner == bucket.0 && cylinder.location.z < -29.0 && cylinder.radius > 9.0));
    vm.store.set(bucket, classes::Actor::bCollideActors, Value::Bool(false));
    assert_eq!(vm.particle_line_blocking(bucket), LineBlocking::Passes);
}
