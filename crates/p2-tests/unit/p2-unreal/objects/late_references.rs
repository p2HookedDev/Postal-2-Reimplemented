use std::path::Path;

use p2_math::Vector;
use p2_package::{NAME_CLASS, NAME_CORE};
use p2_test_package::{DefaultValue, PropertyType};

use super::*;
use crate::{
    ClassId, HostCommand, SaveGame,
    bones::STATIC_MESH,
    classes::{self, Actor},
    native_id::group,
    test_dir::TestDir,
};

const MAP: &str = "Fixture";
const LATE: &str = "LateAssets";
const MATERIAL: &str = "Material";
const PAINT: &str = "Paint";
const COATING: &str = "Coating";
const LATE_BASE: &str = "LateBase";
const PRIMER: &str = "Primer";
const LATE_FINISH: &str = "LateFinish";
const FINISH: &str = "Finish";
const PANEL: &str = "Panel";
const WALL: &str = "Wall";
const WALL_PATH: &str = "fixture.wall";
const PAINT_SURFACE: u8 = 7;
const MAP_MESH_X: f32 = 64.0;
const LATE_MESH_X: f32 = 192.0;

fn corners(x: f32) -> [[f32; 3]; 3] {
    [[x - 16.0, -16.0, 0.0], [x, 16.0, 0.0], [x + 16.0, -16.0, 0.0]]
}

fn write_package(dir: &Path, name: &str, package: &PackageBuilder) {
    std::fs::write(dir.join(format!("{name}.u")), package.bytes()).unwrap();
}

fn write_map(dir: &Path) {
    let mut p = PackageBuilder::new(MAP);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, PropertyType::Float, 0);
    }
    let actor = p.class("Actor", None);
    let level = p.class("LevelInfo", Some(actor));
    p.object(level, "MapLevel");
    let solid = [Actor::bStatic, Actor::bWorldGeometry, Actor::bCollideActors, Actor::bBlockZeroExtentTraces, Actor::bBlockNonZeroExtentTraces];
    for flag in solid.into_iter().chain([Actor::bDeleteMe]) {
        p.property(actor, flag.declared().name, PropertyType::Bool, 0);
    }
    let [mesh_field, scale, scale_axes] = [Actor::StaticMesh.declared().name, Actor::DrawScale.declared().name, Actor::DrawScale3D.declared().name];
    p.property(actor, mesh_field, PropertyType::Object, 0);
    p.property(actor, scale, PropertyType::Float, 0);
    for field in [Actor::Location.declared().name, scale_axes] {
        p.property(actor, field, PropertyType::Struct(vector), 0);
    }
    p.array_property(actor, Actor::Skins.declared().name, PropertyType::Object, 0);
    let material = p.class(MATERIAL, None);
    p.property(material, classes::Material::SurfaceType.declared().name, PropertyType::Byte, 0);
    let mesh = p.class(STATIC_MESH, None);
    let mesh = p.static_mesh(mesh, "MapMesh", corners(MAP_MESH_X));
    let wall = p.class("WallActor", Some(actor));
    let wall = p.object(wall, WALL);
    for flag in solid {
        p.default_value(wall, flag.declared().name, DefaultValue::Bool(true));
    }
    p.default_value(wall, mesh_field, DefaultValue::Object(mesh));
    p.default_value(wall, scale, DefaultValue::Float(1.0));
    p.default_value(wall, scale_axes, DefaultValue::Vector([1.0; 3]));
    write_package(dir, MAP, &p);
}

fn write_late_assets(dir: &Path) {
    let mut p = PackageBuilder::new(LATE);
    let [material, mesh] = [MATERIAL, STATIC_MESH].map(|class| p.import(MAP, (NAME_CORE, NAME_CLASS), class));
    p.class(COATING, Some(material));
    let paint = p.object(material, PAINT);
    p.default_value(paint, classes::Material::SurfaceType.declared().name, DefaultValue::Byte(PAINT_SURFACE));
    p.static_mesh(mesh, PANEL, corners(LATE_MESH_X));
    write_package(dir, LATE, &p);
}

fn write_late_class_chain(dir: &Path) {
    let mut base = PackageBuilder::new(LATE_BASE);
    let material = base.import(MAP, (NAME_CORE, NAME_CLASS), MATERIAL);
    base.class(PRIMER, Some(material));
    write_package(dir, LATE_BASE, &base);
    let mut finish = PackageBuilder::new(LATE_FINISH);
    let primer = finish.import(LATE_BASE, (NAME_CORE, NAME_CLASS), PRIMER);
    let class = finish.class(FINISH, Some(primer));
    finish.default_value(class, classes::Material::SurfaceType.declared().name, DefaultValue::Byte(PAINT_SURFACE));
    write_package(dir, LATE_FINISH, &finish);
}

fn vm_with_only_the_map(dir: &Path) -> Vm<Arc<Loader>> {
    let mut loader = Loader::new(dir, &["*.u".into()]).unwrap();
    loader.load(MAP).unwrap();
    assert!(loader.loaded_id(LATE).is_none());
    Vm::new(Arc::new(loader))
}

fn playing(dir: &Path) -> (Vm<Arc<Loader>>, ObjectId) {
    write_map(dir);
    write_late_assets(dir);
    let mut vm = vm_with_only_the_map(dir);
    let map = vm.loader.loaded_id(MAP).unwrap();
    vm.load_level(map).unwrap();
    let wall = vm.store.object_ids[WALL_PATH];
    (vm, wall)
}

fn load_late(vm: &mut Vm<Arc<Loader>>, class: &str, name: &str) -> ObjectId {
    let class = vm.find_class(MAP, class).unwrap();
    let class = vm.class_object(class);
    let mut args = [Value::Str(format!("{LATE}.{name}").into()), Value::Object(Some(class))];
    let Some(Value::Object(Some(found))) = vm.call_native("DynamicLoadObject", None, &mut args).unwrap() else { panic!("{name} was not loaded") };
    assert!(vm.loader.loaded_id(LATE).is_some());
    found
}

fn load_late_class(vm: &mut Vm<Arc<Loader>>, package: &str, name: &str) -> ClassId {
    let class = vm.stub("Core.Class", NAME_CLASS);
    let mut args = [Value::Str(format!("{package}.{name}").into()), Value::Object(Some(class))];
    let Some(Value::Object(Some(found))) = vm.call_native("DynamicLoadObject", None, &mut args).unwrap() else { panic!("class {name} was not loaded") };
    vm.class_of_object(found).unwrap().unwrap()
}

fn save(vm: &mut Vm<Arc<Loader>>) -> SaveGame {
    assert!(vm.save_game(3).unwrap());
    let Some(HostCommand::SaveGame { slot: 3, save, .. }) = vm.host.commands.pop() else { panic!("no save was queued") };
    SaveGame::decode(&save.encode().unwrap()).unwrap()
}

fn restore(dir: &Path, save: &SaveGame) -> (Vm<Arc<Loader>>, ObjectId) {
    let mut vm = vm_with_only_the_map(dir);
    let map = vm.loader.loaded_id(MAP).unwrap();
    vm.restore(map, save).unwrap();
    let wall = vm.store.object_ids[WALL_PATH];
    (vm, wall)
}

fn trace(vm: &mut Vm<Arc<Loader>>, x: f32) -> (Option<ObjectId>, Option<ObjectId>) {
    let [start, end] = [32.0, -32.0].map(|z| Value::Vector(Vector::new(x, 0.0, z)));
    let mut args = [Value::Map, Value::Map, end, start, Value::Map, Value::Vector(Vector::ZERO), Value::Object(None)];
    let hit = vm.trace_native(group::Trace::Trace, None, &mut args).unwrap();
    let (Some(Value::Object(actor)), Value::Object(material)) = (hit, &args[6]) else { panic!("the trace returned no object values") };
    (actor, *material)
}

fn surface_under(vm: &mut Vm<Arc<Loader>>, wall: ObjectId) -> Option<Value> {
    let (actor, material) = trace(vm, MAP_MESH_X);
    assert_eq!(actor, Some(wall));
    material.and_then(|material| vm.store.get(material, classes::Material::SurfaceType))
}

fn walls_struck(vm: &mut Vm<Arc<Loader>>) -> [Option<ObjectId>; 2] {
    [MAP_MESH_X, LATE_MESH_X].map(|x| trace(vm, x).0)
}

fn save_with_late_skin(dir: &Path) -> SaveGame {
    let (mut vm, wall) = playing(dir);
    let paint = load_late(&mut vm, MATERIAL, PAINT);
    assert!(vm.store.set(wall, Actor::Skins, Value::Array(vec![Value::Object(Some(paint))])));
    assert_eq!(surface_under(&mut vm, wall), Some(Value::Byte(PAINT_SURFACE)), "before saving");
    save(&mut vm)
}

fn save_with_late_mesh(dir: &Path) -> SaveGame {
    let (mut vm, wall) = playing(dir);
    assert_eq!(walls_struck(&mut vm), [Some(wall), None], "the map's own mesh");
    let panel = load_late(&mut vm, STATIC_MESH, PANEL);
    vm.call_native("SetStaticMesh", Some(wall), &mut [Value::Object(Some(panel))]).unwrap();
    assert_eq!(walls_struck(&mut vm), [None, Some(wall)], "before saving");
    save(&mut vm)
}

#[test]
fn a_restored_skin_from_a_late_package_keeps_its_surface_type() {
    let dir = TestDir::new("late-skin");
    let save = save_with_late_skin(&dir);
    let (mut vm, wall) = restore(&dir, &save);
    assert_eq!(surface_under(&mut vm, wall), Some(Value::Byte(PAINT_SURFACE)));
}

#[test]
fn the_class_of_a_runtime_skin_can_also_come_from_a_late_package() {
    let dir = TestDir::new("late-skin-class");
    let (mut vm, wall) = playing(&dir);
    let class = load_late_class(&mut vm, LATE, COATING);
    let skin = vm.new_object(class, None);
    assert!(vm.store.set(skin, classes::Material::SurfaceType, Value::Byte(PAINT_SURFACE)));
    assert!(vm.store.set(wall, Actor::Skins, Value::Array(vec![Value::Object(Some(skin))])));
    assert_eq!(surface_under(&mut vm, wall), Some(Value::Byte(PAINT_SURFACE)), "before saving");
    let (mut restored, wall) = restore(&dir, &save(&mut vm));
    assert_eq!(surface_under(&mut restored, wall), Some(Value::Byte(PAINT_SURFACE)));
}

#[test]
fn a_late_class_keeps_the_properties_of_a_parent_from_another_late_package() {
    let dir = TestDir::new("late-class-chain");
    write_map(&dir);
    write_late_class_chain(&dir);
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let all_loaded = Vm::new(Arc::new(loader));
    let only_the_map = vm_with_only_the_map(&dir);
    assert!([LATE_BASE, LATE_FINISH].iter().all(|package| only_the_map.loader.loaded_id(package).is_none()));
    for (mut vm, packages) in [(all_loaded, "loaded at the start"), (only_the_map, "loaded late")] {
        let class = load_late_class(&mut vm, LATE_FINISH, FINISH);
        assert!(vm.class_is_a(class, PRIMER) && vm.class_is_a(class, MATERIAL));
        let finish = vm.new_object(class, None);
        assert_eq!(vm.store.get(finish, classes::Material::SurfaceType), Some(Value::Byte(PAINT_SURFACE)), "packages {packages}");
    }
}

#[test]
fn a_restored_wall_is_hit_at_its_mesh_from_a_late_package() {
    let dir = TestDir::new("late-mesh");
    let save = save_with_late_mesh(&dir);
    let (mut vm, wall) = restore(&dir, &save);
    assert_eq!(walls_struck(&mut vm), [None, Some(wall)]);
}

#[test]
fn a_restored_skin_from_a_missing_package_has_no_surface_type() {
    let [dir, without_late] = ["missing-skin", "missing-skin-map"].map(TestDir::new);
    let save = save_with_late_skin(&dir);
    write_map(&without_late);
    let (mut vm, wall) = restore(&without_late, &save);
    for _ in 0..2 {
        assert_eq!(surface_under(&mut vm, wall), None);
    }
}

#[test]
fn a_restored_wall_with_a_mesh_from_a_missing_package_is_not_hit() {
    let [dir, without_late] = ["missing-mesh", "missing-mesh-map"].map(TestDir::new);
    let save = save_with_late_mesh(&dir);
    write_map(&without_late);
    let (mut vm, _) = restore(&without_late, &save);
    for _ in 0..2 {
        assert_eq!(walls_struck(&mut vm), [None; 2]);
    }
}
