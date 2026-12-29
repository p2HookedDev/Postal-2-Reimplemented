use std::sync::Arc;

use p2_assets::Terrain;
use p2_collision::{MeshCollision, Primitive, StaticShape, StaticWorld};
use p2_math::{Rotator, Vector};
use p2_package::Loader;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

use crate::{ObjectId, Value, Vm, classes, native_id::group};

const TERRAIN: &str = "TerrainInfo";
const FIXTURE: &str = "Fixture";
const MATERIAL: &str = "Material";
const ENGINE: &str = "Engine";
const FLOOR: &str = "Floor";
const MOVER: &str = "Mover";

fn surface_vm(package: &PackageBuilder, tag: &str) -> Vm<Arc<Loader>> {
    let dir = package.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

fn terrain_world(tag: &str) -> (Vm<Arc<Loader>>, ObjectId, [ObjectId; 2]) {
    let mut package = PackageBuilder::new(FIXTURE);
    let layer = package.struct_type("TerrainLayer");
    for name in ["Texture", "AlphaMap"] {
        package.property(layer, name, PropertyType::Object, 0);
    }
    let actor = package.class(TERRAIN, None);
    let layers = package.property(actor, "Layers", PropertyType::Struct(layer), 0);
    package.array_dim(layers, 32);
    package.class(MATERIAL, None);
    let mut vm = surface_vm(&package, tag);
    let class = vm.find_class(FIXTURE, TERRAIN).unwrap();
    let actor = vm.new_object(class, None);
    let material = vm.find_class(FIXTURE, MATERIAL).unwrap();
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
        self.statics = Arc::new(StaticWorld::new(None, Vec::new(), None).with_shapes(vec![line], Vec::new()));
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
