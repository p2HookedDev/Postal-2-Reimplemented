use super::*;

const PAWN: &str = "Pawn";
const CYLINDER_RADIUS: f32 = 1.0;
const CYLINDER_HEIGHT: f32 = 3.0;
const CYLINDER_EXTENTS: [Vector; 2] = [Vector::ZERO, Vector::new(0.25, 0.25, 0.5)];

struct Cylinders {
    vm: Vm<Arc<Loader>>,
    bodies: [ObjectId; 3],
    skins: [Option<ObjectId>; 2],
}

struct CylinderTrace {
    actor: Option<ObjectId>,
    location: Vector,
    normal: Vector,
    material: Option<ObjectId>,
}

impl Cylinders {
    fn new(tag: &str) -> Self {
        use classes::Actor;
        let mut package = PackageBuilder::new(ENGINE);
        let base = trace_actor(&mut package);
        package.property(base, Actor::bUseCylinderCollision.declared().name, PropertyType::Bool, 0);
        for size in [Actor::CollisionRadius, Actor::CollisionHeight] {
            package.property(base, size.declared().name, PropertyType::Float, 0);
        }
        for shape in [Actor::Mesh, Actor::StaticMesh] {
            package.property(base, shape.declared().name, PropertyType::Object, 0);
        }
        package.class(PAWN, Some(base));
        let material = package.class(MATERIAL, None);
        let section = package.object(material, "Paint");
        let mut vm = surface_vm(&package, tag);
        let package = vm.loader.loaded_id(ENGINE).unwrap();
        let mut row = 0.0;
        let bodies = [ACTOR, PAWN, ACTOR].map(|name| {
            let class = vm.find_class(ENGINE, name).unwrap();
            let id = vm.new_object(class, None);
            for flag in TRACE_FLAGS {
                assert!(vm.store.set(id, flag, Value::Bool(true)));
            }
            vm.store.set_vector(id, Actor::Location, Vector::new(0.0, row, 0.0));
            row += 4096.0;
            id
        });
        let [_, pawn, static_mesh] = bodies;
        let body = vm.stub("Engine.TestBody", p2_assets::SKELETAL_MESH_CLASS);
        assert!(vm.store.set(pawn, Actor::Mesh, Value::Object(Some(body))));
        let mesh = vm.stub("Engine.TestMesh", crate::bones::STATIC_MESH);
        vm.world.set_test_materials(mesh, package, [section, section]);
        assert!(vm.store.set(static_mesh, Actor::StaticMesh, Value::Object(Some(mesh))));
        assert!(vm.store.set(static_mesh, Actor::bUseCylinderCollision, Value::Bool(true)));
        let class = vm.find_class(ENGINE, MATERIAL).unwrap();
        let skins = [(); 2].map(|()| Some(vm.new_object(class, None)));
        let mut cylinders = Self { vm, bodies, skins };
        for id in bodies {
            cylinders.set_skins(id, &skins);
        }
        cylinders
    }

    fn set_skins(&mut self, id: ObjectId, skins: &[Option<ObjectId>]) {
        assert!(self.vm.store.set(id, classes::Actor::Skins, Value::Array(skins.iter().copied().map(Value::Object).collect())));
    }

    fn trace(&mut self, id: ObjectId, [start, end]: [[f32; 3]; 2], extent: Vector) -> CylinderTrace {
        assert!(self.vm.store.set(id, classes::Actor::CollisionRadius, Value::Float(CYLINDER_RADIUS - extent.x)));
        assert!(self.vm.store.set(id, classes::Actor::CollisionHeight, Value::Float(CYLINDER_HEIGHT - extent.z)));
        let center = self.vm.store.location(id);
        let [start, end] = [start, end].map(|offset| Value::Vector(center + Vector::from(offset)));
        let mut args = [Value::Map, Value::Map, end, start, Value::Bool(true), Value::Vector(extent), Value::Object(self.skins[1])];
        let hit = self.vm.trace_native(group::Trace::Trace, None, &mut args).unwrap();
        let (Some(Value::Object(actor)), [Value::Vector(location), Value::Vector(normal), _, _, _, _, Value::Object(material)]) = (hit, args) else { panic!() };
        CylinderTrace { actor, location, normal, material }
    }
}

#[test]
fn trace_moving_inward_from_inside_a_cylinder_reports_the_live_first_skin() {
    let mut cylinders = Cylinders::new("cylinder-inside-inward");
    let [first, second] = cylinders.skins;
    for id in cylinders.bodies {
        for extent in CYLINDER_EXTENTS {
            for (line, normal) in [
                ([[-0.5, 0.0, 0.0], [50.0, 0.0, 0.0]], Vector::new(-1.0, 0.0, 0.0)),
                ([[0.0, 0.5, 2.0], [0.0, -2.0, 50.0]], Vector::new(0.0, 1.0, 0.0)),
                ([[-1.25, 0.0, 0.0], [50.0, 0.0, 0.0]], Vector::new(-1.0, 0.0, 0.0)),
            ] {
                for (skins, expected) in [(vec![first, second], first), (vec![second, first], second), (vec![None, second], None), (vec![], None)] {
                    cylinders.set_skins(id, &skins);
                    let hit = cylinders.trace(id, line, extent);
                    let start = cylinders.vm.store.location(id) + Vector::from(line[0]);
                    let case = format!("body {id:?}, extent {extent:?}, line {line:?}, skins {skins:?}");
                    assert_eq!(hit.actor, Some(id), "{case}");
                    assert_eq!(hit.location, start, "{case}");
                    assert!((hit.normal - normal).size() < 0.001, "{case}");
                    assert_eq!(hit.material, expected, "{case}");
                }
            }
        }
    }
}

#[test]
fn trace_not_moving_inward_from_inside_a_cylinder_passes_through() {
    let mut cylinders = Cylinders::new("cylinder-inside-outward");
    for id in cylinders.bodies {
        for extent in CYLINDER_EXTENTS {
            for line in [
                [[-0.5, 0.0, 0.0], [-50.0, 0.0, 0.0]],
                [[-1.25, 0.0, 0.0], [-50.0, 0.0, 0.0]],
                [[-0.5, 0.0, 0.0], [-0.5, 0.0, 50.0]],
                [[-0.5, 0.0, 0.0], [-0.5, 0.0, -50.0]],
                [[-0.5, 0.0, 0.0], [-0.5, 50.0, 0.0]],
                [[0.0, 0.0, 0.0], [50.0, 0.0, 0.0]],
                [[-0.5, 0.0, 0.0], [-0.375, 0.0, 0.0]],
            ] {
                let hit = cylinders.trace(id, line, extent);
                let case = format!("body {id:?}, extent {extent:?}, line {line:?}");
                assert_eq!(hit.actor, None, "{case}");
                assert_eq!(hit.location, Vector::ZERO, "{case}");
                assert_eq!(hit.normal, Vector::ZERO, "{case}");
                assert_eq!(hit.material, None, "{case}");
            }
        }
    }
}

#[test]
fn trace_entering_a_cylinder_from_outside_reports_no_skin_even_at_time_zero() {
    let mut cylinders = Cylinders::new("cylinder-outside");
    for id in cylinders.bodies {
        for extent in CYLINDER_EXTENTS {
            for (line, contact, normal) in [
                ([[-10.0, 0.0, 0.0], [10.0, 0.0, 0.0]], [-1.02, 0.0, 0.0], Vector::new(-1.0, 0.0, 0.0)),
                ([[0.0, 0.0, 10.0], [0.0, 0.0, -10.0]], [0.0, 0.0, 3.02], Vector::new(0.0, 0.0, 1.0)),
                ([[-1.5, 0.0, 0.0], [998.5, 0.0, 0.0]], [-1.5, 0.0, 0.0], Vector::new(-1.0, 0.0, 0.0)),
                ([[-0.5, 0.0, 3.0], [0.0, 0.0, -1.0]], [-0.5, 0.0, 3.0], Vector::new(0.0, 0.0, 1.0)),
                ([[-0.5, 0.0, 3.25], [-0.5, 0.0, -996.75]], [-0.5, 0.0, 3.25], Vector::new(0.0, 0.0, 1.0)),
                ([[-0.5, 0.0, 3.25], [499.5, 0.0, -996.75]], [-0.5, 0.0, 3.25], Vector::new(0.0, 0.0, 1.0)),
            ] {
                let hit = cylinders.trace(id, line, extent);
                let contact = cylinders.vm.store.location(id) + Vector::from(contact);
                let case = format!("body {id:?}, extent {extent:?}, line {line:?}");
                assert_eq!(hit.actor, Some(id), "{case}");
                assert!((hit.location - contact).size() < 0.001, "{case}, location {:?}", hit.location);
                assert!((hit.normal - normal).size() < 0.001, "{case}, normal {:?}", hit.normal);
                assert_eq!(hit.material, None, "{case}");
            }
        }
    }
}
