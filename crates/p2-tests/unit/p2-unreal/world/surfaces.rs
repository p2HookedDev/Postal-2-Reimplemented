use std::sync::Arc;

use p2_assets::Terrain;
use p2_collision::{MeshCollision, Primitive, StaticShape, StaticWorld};
use p2_math::{Rotator, Vector};
use p2_package::Loader;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

use crate::{ObjectId, Value, Vm, classes, native_id::group};

const TERRAIN: &str = "TerrainInfo";
const MATERIAL: &str = "Material";
const ENGINE: &str = "Engine";
const FLOOR: &str = "Floor";
const MOVER: &str = "Mover";
const ACTOR: &str = "Actor";
const FLUID: &str = "FluidSurfaceInfo";

fn surface_vm(package: &PackageBuilder, tag: &str) -> Vm<Arc<Loader>> {
    let dir = package.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

fn terrain_world(tag: &str) -> (Vm<Arc<Loader>>, ObjectId, [ObjectId; 2]) {
    let mut package = PackageBuilder::new(ENGINE);
    let layer = package.struct_type("TerrainLayer");
    for name in ["Texture", "AlphaMap"] {
        package.property(layer, name, PropertyType::Object, 0);
    }
    let actor = package.class(TERRAIN, None);
    let base = package.class(ACTOR, None);
    let mover = package.class(MOVER, Some(base));
    let rotation = package.struct_type("Rotator");
    for axis in ["Pitch", "Yaw", "Roll"] {
        package.property(rotation, axis, PropertyType::Int, 0);
    }
    package.property(base, classes::Actor::Rotation.declared().name, PropertyType::Struct(rotation), 0);
    let vector = package.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        package.property(vector, axis, PropertyType::Float, 0);
    }
    for field in [classes::Actor::Location, classes::Actor::RelativeLocation] {
        package.property(base, field.declared().name, PropertyType::Struct(vector), 0);
    }
    package.property(base, classes::Actor::Base.declared().name, PropertyType::Object, 0);
    package.array_property(base, "Attached", PropertyType::Object, 0);
    for field in [classes::Actor::CollisionRadius, classes::Actor::CollisionHeight] {
        package.property(mover, field.declared().name, PropertyType::Float, 0);
    }
    for flag in [classes::Actor::bMovable, classes::Actor::bCollideActors, classes::Actor::bBlockZeroExtentTraces, classes::Actor::bBlockNonZeroExtentTraces, classes::Actor::bWorldGeometry] {
        package.property(base, flag.declared().name, PropertyType::Bool, 0);
    }
    let layers = package.property(actor, "Layers", PropertyType::Struct(layer), 0);
    package.array_dim(layers, 32);
    package.class(MATERIAL, None);
    let mut vm = surface_vm(&package, tag);
    let class = vm.find_class(ENGINE, TERRAIN).unwrap();
    let actor = vm.new_object(class, None);
    let material = vm.find_class(ENGINE, MATERIAL).unwrap();
    let textures = [(); 2].map(|()| vm.new_object(material, None));
    for i in 0..3 {
        let map = vm.new_object(material, None);
        let mut pixels = vec![0; 8];
        pixels[i] = 255;
        vm.world.terrain_alphas.insert(map, Some(Arc::new((4, 2, pixels))));
        let row = Value::Struct(vec![Value::Object(Some(textures[i % 2])), Value::Object(Some(map))]);
        assert!(vm.store.set_element(actor, classes::TerrainInfo::Layers, i, row));
    }
    let mut terrain = Terrain {
        width: 4, height: 2, heightmap: 0, location: Vector::ZERO, scale: Vector::new(8.0, 8.0, 1.0),
        vertices: Vec::new(), vertex_colors: Vec::new(), quad_visibility: Vec::new(), edge_turn: Vec::new(),
        layers: Vec::new(), sector_size: 1, inverted: false, deco_layers: Vec::new(),
    };
    terrain.vertices = terrain.vertices_from_heights(&[32768; 8]);
    vm.world.statics = Arc::new(StaticWorld::new(None, vec![Some(7)], None).with_terrains([(terrain, actor.0)], |_| true));
    (vm, actor, textures)
}

fn trace(vm: &mut Vm<Arc<Loader>>, x: f32, delta: f32, extent: Vector) -> (Value, Value, Value) {
    let start = Vector::new(x - delta, -4.0, 10.0);
    let end = Vector::new(x + delta, -4.0, -10.0);
    let mut args = [Value::Map, Value::Map, Value::Vector(end), Value::Vector(start), Value::Map, Value::Vector(extent), Value::Object(None)];
    let actor = vm.trace_native(group::Trace::Trace, None, &mut args).unwrap().unwrap();
    let [location, _, _, _, _, _, material] = args;
    (actor, location, material)
}

#[test]
fn hinged_mover_carries_an_attachment_until_detached() {
    use classes::Actor;
    let (mut vm, _, _) = terrain_world("hinged-mover");
    let [door, rider] = [MOVER, ACTOR].map(|name| {
        let class = vm.find_class(ENGINE, name).unwrap();
        let id = vm.new_object(class, None);
        assert!(vm.store.set(id, Actor::bMovable, Value::Bool(true)));
        id
    });
    let offset = Vector::new(4.0, 0.0, 3.0);
    vm.store.set_vector(rider, Actor::Location, offset);
    vm.set_base(rider, Some(door), Vector::new(0.0, 0.0, 1.0)).unwrap();
    let open = Vector::new(128.0, -4.0, 5.0);
    let quarter = Rotator { yaw: 16384, ..Rotator::ZERO };
    for _ in 0..2 {
        assert!(vm.move_encroacher(door, open, quarter).unwrap());
        assert!((vm.store.location(rider) - open - Vector::new(0.0, 4.0, 3.0)).size() < 0.001);
        assert_eq!(vm.store.get(rider, Actor::Base), Some(Value::Object(Some(door))));
        assert!(vm.move_encroacher(door, Vector::ZERO, Rotator::ZERO).unwrap());
        assert!((vm.store.location(rider) - offset).size() < 0.001);
    }
    vm.set_base(rider, None, Vector::ZERO).unwrap();
    assert!(vm.move_encroacher(door, open, quarter).unwrap());
    assert!((vm.store.location(rider) - offset).size() < 0.001);
}

#[test]
fn opening_a_mover_restores_terrain_contacts_across_a_seam() {
    use classes::Actor;
    let (mut vm, terrain, [right, left]) = terrain_world("terrain-door");
    let class = vm.find_class(ENGINE, MOVER).unwrap();
    let door = vm.new_object(class, None);
    for flag in [Actor::bMovable, Actor::bCollideActors, Actor::bBlockZeroExtentTraces, Actor::bBlockNonZeroExtentTraces, Actor::bWorldGeometry] {
        assert!(vm.store.set(door, flag, Value::Bool(true)));
    }
    assert!(vm.store.set(door, Actor::CollisionRadius, Value::Float(8.0)));
    assert!(vm.store.set(door, Actor::CollisionHeight, Value::Float(2.0)));
    for open in [false, true, false, true] {
        let location = Vector::new(if open { 128.0 } else { 0.0 }, -4.0, 5.0);
        assert!(vm.move_encroacher(door, location, Rotator::ZERO).unwrap());
        for extent in [Vector::ZERO, Vector::new(0.5, 0.5, 0.5)] {
            for (x, paint) in [(-4.0, left), (4.0, right)] {
                let (actor, _, material) = trace(&mut vm, x, 0.0, extent);
                assert_eq!(actor, Value::Object(Some(if open { terrain } else { door })), "open={open} extent={extent:?} x={x}");
                assert_eq!(material, Value::Object(open.then_some(paint)));
            }
        }
    }
}

#[test]
fn terrain_samples_the_struck_quad_even_when_pullback_crosses_a_layer_boundary() {
    let (mut vm, terrain, [right, left]) = terrain_world("terrain-contact");
    let actor = Value::Object(Some(terrain));
    for (x, expected) in [(-12.0, None), (-4.0, Some(left)), (4.0, Some(right))] {
        let (hit, _, material) = trace(&mut vm, x, 0.0, Vector::ZERO);
        assert_eq!(hit, actor);
        assert_eq!(material, Value::Object(expected));
    }
    let (hit, location, material) = trace(&mut vm, 0.1, 6.0, Vector::ZERO);
    assert_eq!(hit, actor);
    assert!(matches!(location, Value::Vector(p) if p.x < 0.0));
    assert_eq!(material, Value::Object(Some(right)));
    let (hit, _, material) = trace(&mut vm, -4.0, 0.0, Vector::new(0.5, 0.5, 0.5));
    assert_eq!(hit, actor);
    assert_eq!(material, Value::Object(Some(left)));
    let first = vm.store.element_of(terrain, classes::TerrainInfo::Layers, 0).unwrap();
    assert!(vm.store.set_element(terrain, classes::TerrainInfo::Layers, 31, first));
    assert_eq!(trace(&mut vm, -12.0, 0.0, Vector::ZERO).2, Value::Object(Some(right)));
}

#[test]
#[ignore = "CPU timing for the terrain material trace"]
#[expect(clippy::print_stdout, reason = "Report the opt-in benchmark")]
fn measure_terrain_trace() {
    let (mut vm, _, [right, left]) = terrain_world("terrain-timing");
    let mut batch = || {
        let mut matches = 0;
        for i in 0..1000 {
            let (x, expected) = if i % 2 == 0 { (-4.0, left) } else { (4.0, right) };
            let (_, _, material) = trace(&mut vm, std::hint::black_box(x), 0.0, Vector::ZERO);
            matches += usize::from(material == Value::Object(Some(expected)));
        }
        assert_eq!(matches, 1000);
    };
    batch();
    let mut samples = [0; 51];
    let mut allocations = 0;
    for sample in &mut samples {
        allocations += allocation_counter::measure(|| {
            let start = std::time::Instant::now();
            batch();
            *sample = start.elapsed().as_nanos() / 1000;
        }).count_total;
    }
    samples.sort_unstable();
    println!("Terrain trace median {} ns, p95 {} ns, {} allocations / 51000", samples[25], samples[48], allocations);
}

impl super::World {
    pub(crate) fn set_test_materials(&mut self, mesh: ObjectId, package: p2_package::PackageId, materials: [i32; 2]) {
        self.mesh_materials.insert(mesh, Some((package, Arc::from(materials))));
    }

    pub(crate) fn set_test_mesh<const N: usize>(&mut self, actor: ObjectId, triangles: [[[f32; 3]; 3]; N], slots: [u32; N]) {
        let mesh = MeshCollision::placed(triangles, Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO).with_slots(slots);
        let line = StaticShape { shape: Arc::new(mesh), primitive: Primitive::StaticMesh, owner: actor.0 };
        self.statics = Arc::new(StaticWorld::new(None, Vec::new(), None).with_shapes(vec![line.clone()], vec![line]));
    }
}

#[test]
fn mesh_trace_follows_live_skins_section_materials_and_the_class_default() {
    let mut package = PackageBuilder::new(ENGINE);
    let material = package.class(MATERIAL, None);
    let default = package.object(material, "Fallback");
    let section = package.object(material, "Paint");
    let field = classes::Material::DefaultMaterial;
    package.property(material, field.declared().name, PropertyType::Object, 0);
    package.default_value(material, field.declared().name, DefaultValue::Object(default));
    let floor = package.class(FLOOR, None);
    for flag in ["bCollideActors", "bBlockZeroExtentTraces"] {
        package.property(floor, flag, PropertyType::Bool, 0);
    }
    package.property(floor, crate::bones::STATIC_MESH, PropertyType::Object, 0);
    package.array_property(floor, "Skins", PropertyType::Object, 0);
    let mover = package.class(MOVER, Some(floor));
    for name in ["CollisionRadius", "CollisionHeight"] {
        package.property(mover, name, PropertyType::Float, 0);
    }
    let mut vm = surface_vm(&package, "mesh-trace-skins");
    let package = vm.loader.loaded_id(ENGINE).unwrap();
    let class = vm.find_class(ENGINE, FLOOR).unwrap();
    let actor = vm.new_object(class, None);
    let mesh = vm.stub("Engine.TestMesh", crate::bones::STATIC_MESH);
    let skin = vm.stub("Engine.TestSkin", MATERIAL);
    let fallback = vm.load_object(package, default as usize - 1).unwrap();
    let paint = vm.load_object(package, section as usize - 1).unwrap();
    vm.world.set_test_materials(mesh, package, [0, section]);
    assert!(vm.store.set(actor, classes::Actor::StaticMesh, Value::Object(Some(mesh))));
    for flag in [classes::Actor::bCollideActors, classes::Actor::bBlockZeroExtentTraces] {
        assert!(vm.store.set(actor, flag, Value::Bool(true)));
    }
    let triangle = |x: f32| [[x - 3.0, -8.0, 0.0], [x + 3.0, -8.0, 0.0], [x, 0.0, 0.0]];
    vm.world.set_test_mesh(actor, [triangle(-4.0), triangle(4.0)], [1, 0]);
    for (x, override_skin, expected) in [(-4.0, None, paint), (-4.0, Some(skin), skin), (-4.0, None, paint), (4.0, Some(skin), fallback)] {
        assert!(vm.store.set(actor, classes::Actor::Skins, Value::Array(vec![Value::Object(None), Value::Object(override_skin)])));
        let (hit, _, material) = trace(&mut vm, x, 0.0, Vector::ZERO);
        assert_eq!(hit, Value::Object(Some(actor)));
        assert_eq!(material, Value::Object(Some(expected)));
    }
    let class = vm.find_class(ENGINE, MOVER).unwrap();
    let mover = vm.new_object(class, None);
    for flag in [classes::Actor::bCollideActors, classes::Actor::bBlockZeroExtentTraces] {
        assert!(vm.store.set(mover, flag, Value::Bool(true)));
    }
    assert!(vm.store.set(mover, classes::Actor::CollisionRadius, Value::Float(8.0)));
    assert!(vm.store.set(mover, classes::Actor::CollisionHeight, Value::Float(3.0)));
    vm.relocate(mover);
    let (hit, _, material) = trace(&mut vm, -4.0, 0.0, Vector::ZERO);
    assert_eq!(hit, Value::Object(Some(mover)));
    assert_eq!(material, Value::Object(None));
}

const TRACE_FLAGS: [crate::native::Field<bool>; 4] = [classes::Actor::bCollideActors, classes::Actor::bProjTarget, classes::Actor::bBlockZeroExtentTraces, classes::Actor::bBlockNonZeroExtentTraces];

fn trace_actor(package: &mut PackageBuilder) -> i32 {
    let vector = package.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        package.property(vector, axis, PropertyType::Float, 0);
    }
    let base = package.class(ACTOR, None);
    package.property(base, classes::Actor::Location.declared().name, PropertyType::Struct(vector), 0);
    for flag in TRACE_FLAGS {
        package.property(base, flag.declared().name, PropertyType::Bool, 0);
    }
    package.array_property(base, classes::Actor::Skins.declared().name, PropertyType::Object, 0);
    base
}

#[test]
fn fluid_trace_reports_the_live_first_skin_for_lines_and_boxes() {
    let mut package = PackageBuilder::new(ENGINE);
    let base = trace_actor(&mut package);
    let surface = package.class(FLUID, Some(base));
    package.property(surface, classes::FluidSurfaceInfo::FluidGridSpacing.declared().name, PropertyType::Float, 0);
    let sides = [classes::FluidSurfaceInfo::FluidXSize, classes::FluidSurfaceInfo::FluidYSize];
    for side in sides {
        package.property(surface, side.declared().name, PropertyType::Int, 0);
    }
    package.class(MATERIAL, None);
    let mut vm = surface_vm(&package, "fluid-trace-skins");
    let class = vm.find_class(ENGINE, FLUID).unwrap();
    let fluid = vm.new_object(class, None);
    for flag in TRACE_FLAGS {
        assert!(vm.store.set(fluid, flag, Value::Bool(true)));
    }
    assert!(vm.store.set(fluid, classes::FluidSurfaceInfo::FluidGridSpacing, Value::Float(8.0)));
    for side in sides {
        assert!(vm.store.set(fluid, side, Value::Int(5)));
    }
    let material = vm.find_class(ENGINE, MATERIAL).unwrap();
    let [first, second] = [(); 2].map(|()| Some(vm.new_object(material, None)));
    let [start, end] = [10.0, -10.0].map(|z| Value::Vector(Vector::new(0.0, 0.0, z)));
    for extent in [Vector::ZERO, Vector::new(2.0, 2.0, 2.0)] {
        let query = |actors| [Value::Map, Value::Map, end.clone(), start.clone(), Value::Bool(actors), Value::Vector(extent), Value::Object(second)];
        for (skins, expected) in [
            (vec![first, second], first),
            (vec![second, first], second),
            (vec![None, second], None),
            (vec![], None),
            (vec![first], first),
        ] {
            assert!(vm.store.set(fluid, classes::Actor::Skins, Value::Array(skins.iter().copied().map(Value::Object).collect())));
            let mut args = query(true);
            let hit = vm.trace_native(group::Trace::Trace, None, &mut args).unwrap().unwrap();
            assert_eq!(hit, Value::Object(Some(fluid)), "extent {extent:?}, skins {skins:?}");
            assert_eq!(args[6], Value::Object(expected), "extent {extent:?}, skins {skins:?}");
        }
        let mut args = query(false);
        assert_eq!(vm.trace_native(group::Trace::Trace, None, &mut args).unwrap(), Some(Value::Object(None)));
        assert_eq!(args[6], Value::Object(None));
    }
}

#[path = "surfaces/cylinders.rs"]
mod cylinders;
#[path = "surfaces/simple_models.rs"]
mod simple_models;
