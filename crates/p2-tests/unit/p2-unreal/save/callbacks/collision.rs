use super::*;
use crate::classes::Actor;
use p2_math::Vector;
use p2_test_package::DefaultValue;

const WALL: &str = "Wall";
const WALL_PATH: &str = "fixture.wall";
const OTHER_MESH_PATH: &str = "fixture.othermesh";
const MESHES: [(&str, f32); 2] = [("FirstMesh", 64.0), ("OtherMesh", 192.0)];
const COLUMNS: [f32; 3] = [64.0, 128.0, 192.0];

#[derive(Clone, Copy, PartialEq)]
enum Geometry {
    Static,
    Dynamic,
}

fn wall_vm(geometry: Geometry, tag: &str) -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let actor = p.class(ACTOR, None);
    let level = p.class(LEVEL, Some(actor));
    p.object(level, "WallLevel");
    let solid = [Actor::bWorldGeometry, Actor::bCollideActors, Actor::bBlockZeroExtentTraces, Actor::bBlockNonZeroExtentTraces];
    for flag in solid.into_iter().chain([Actor::bStatic, Actor::bDeleteMe]) {
        p.property(actor, flag.declared().name, Ty::Bool, 0);
    }
    let [mesh_field, scale, scale_axes] = [Actor::StaticMesh.declared().name, Actor::DrawScale.declared().name, Actor::DrawScale3D.declared().name];
    p.property(actor, mesh_field, Ty::Object, 0);
    p.property(actor, scale, Ty::Float, 0);
    for field in [Actor::Location.declared().name, scale_axes] {
        p.property(actor, field, Ty::Struct(vector), 0);
    }
    let mesh = p.class(crate::bones::STATIC_MESH, None);
    let [first, _] = MESHES.map(|(name, x)| p.static_mesh(mesh, name, [[x - 16.0, -16.0, 0.0], [x, 16.0, 0.0], [x + 16.0, -16.0, 0.0]]));
    let wall = p.class("WallActor", Some(actor));
    let wall = p.object(wall, WALL);
    for flag in solid {
        p.default_value(wall, flag.declared().name, DefaultValue::Bool(true));
    }
    p.default_value(wall, Actor::bStatic.declared().name, DefaultValue::Bool(geometry == Geometry::Static));
    p.default_value(wall, mesh_field, DefaultValue::Object(first));
    p.default_value(wall, scale, DefaultValue::Float(1.0));
    p.default_value(wall, scale_axes, DefaultValue::Vector([1.0; 3]));
    save_fixture(p, tag)
}

fn struck(vm: &mut Vm<Arc<Loader>>) -> [[Option<ObjectId>; 3]; 2] {
    [Vector::ZERO, Vector::new(1.0, 1.0, 1.0)].map(|extent| {
        COLUMNS.map(|x| {
            let [above, below] = [32.0, -32.0].map(|z| Vector::new(x, 0.0, z));
            vm.first_hit(above, below, extent, None, crate::world::trace::WORLD).and_then(|(actor, _)| actor)
        })
    })
}

fn check_restored(geometry: Geometry, tag: &str, change: impl FnOnce(&mut Vm<Arc<Loader>>, ObjectId), expected: [bool; 3]) {
    let mut vm = wall_vm(geometry, tag);
    let wall = vm.store.object_ids[WALL_PATH];
    assert_eq!(struck(&mut vm), [[Some(wall), None, None]; 2], "the map's own mesh");
    change(&mut vm, wall);
    assert_eq!(struck(&mut vm), [expected.map(|hit| hit.then_some(wall)); 2], "before saving, lines then boxes at x = {COLUMNS:?}");
    let mut restored = saved_copy(&mut vm, |_| {});
    let wall = restored.store.object_ids[WALL_PATH];
    assert_eq!(struck(&mut restored), [expected.map(|hit| hit.then_some(wall)); 2], "after restoring, lines then boxes at x = {COLUMNS:?}");
}

fn set_mesh(vm: &mut Vm<Arc<Loader>>, wall: ObjectId, mesh: Option<ObjectId>) {
    vm.call_native("SetStaticMesh", Some(wall), &mut [Object(mesh)]).unwrap();
}

fn use_other_mesh(vm: &mut Vm<Arc<Loader>>, wall: ObjectId) {
    let mesh = vm.store.object_ids[OTHER_MESH_PATH];
    set_mesh(vm, wall, Some(mesh));
}

#[test]
fn a_restored_wall_with_no_changes_is_hit_where_the_map_put_it() {
    check_restored(Geometry::Static, "restore-static-same", |_, _| {}, [true, false, false]);
    check_restored(Geometry::Dynamic, "restore-dynamic-same", |_, _| {}, [true, false, false]);
}

#[test]
fn a_restored_static_wall_is_hit_at_its_saved_mesh() {
    check_restored(Geometry::Static, "restore-static-mesh", use_other_mesh, [false, false, true]);
}

#[test]
fn a_restored_dynamic_wall_is_hit_at_its_saved_mesh() {
    check_restored(Geometry::Dynamic, "restore-dynamic-mesh", use_other_mesh, [false, false, true]);
}

#[test]
fn a_restored_static_wall_is_hit_at_its_saved_scale() {
    let grow = |vm: &mut Vm<Arc<Loader>>, wall| {
        vm.call_native("SetDrawScale", Some(wall), &mut [Value::Float(2.0)]).unwrap();
    };
    check_restored(Geometry::Static, "restore-static-scale", grow, [false, true, false]);
}

#[test]
fn a_restored_static_wall_saved_without_a_mesh_is_not_hit() {
    check_restored(Geometry::Static, "restore-static-clear", |vm, wall| set_mesh(vm, wall, None), [false; 3]);
}
