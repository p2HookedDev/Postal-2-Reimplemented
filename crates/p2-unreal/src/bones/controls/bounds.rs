use p2_assets::{SKELETAL_MESH_CLASS, VERT_MESH_CLASS};
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::{ROOT, Rig, SHIFT};
use crate::Value::{Byte, Float, Int, Name, Object, Struct, Vector};
use crate::bones::STATIC_MESH;
use crate::classes::Actor;
use crate::enums::EDrawType;

const SET: &str = "SetLodStaticMesh";
const DELETE: &str = "DeleteLodStaticMesh";
const CLEAR: &str = "ClearLodStaticMesh";
const BOUNDS: &str = "GetRenderBoundingSphere";
const RADIUS: &str = "ShadowRadius";
const BASE: &str = "Meshes.Base";
const VERTEX: &str = "Meshes.Vertex";

pub(super) fn declare_bounds(p: &mut PackageBuilder, actor: i32, vector: i32) {
    p.property(actor, STATIC_MESH, Ty::Object, 0);
    p.property(actor, "PrePivot", Ty::Struct(vector), 0);
    for field in [Actor::CollisionRadius, Actor::CollisionHeight] {
        p.property(actor, field.declared().name, Ty::Float, 0);
    }
    let lod = p.struct_type("LodSM");
    p.property(lod, "Distance", Ty::Float, 0);
    p.property(lod, STATIC_MESH, Ty::Object, 0);
    p.array_property(actor, "StaticMeshLOD", Ty::Struct(lod), 0);
    let plane = p.derived_struct("Plane", vector);
    let w = p.property(plane, "W", Ty::Float, 0);
    let native = p.native_function(actor, BOUNDS, 0);
    let radius = p.function(actor, RADIUS, 0);
    for (function, ty) in [(native, Ty::Struct(plane)), (radius, Ty::Float)] {
        p.property(function, "ReturnValue", ty, CPF_PARM | CPF_RETURN_PARM);
    }
    p.script(radius, Script::new().token(Token::Return).token(Token::StructMember).object(w)
        .token(Token::FinalFunction).object(native).token(Token::EndFunctionParms));
}

impl Rig {
    fn check_sphere(&mut self, center: [f32; 3], radius: f32) {
        let Some(Struct(fields)) = self.call(BOUNDS, &mut []) else { panic!() };
        let [Float(w), Float(x), Float(y), Float(z)] = fields[..] else { panic!() };
        assert!((w - radius).abs() < 0.001, "radius {w} expected {radius}");
        for (actual, expected) in [x, y, z].into_iter().zip(center) {
            assert!((actual - expected).abs() < 0.001, "{fields:?} expected {center:?}");
        }
    }
}

#[test]
fn lod_calls_replace_in_place_delete_the_union_and_leave_the_base_mesh_alone() {
    let mut rig = Rig::new("mesh-lod-edits");
    let base = rig.vm.stub(BASE, STATIC_MESH);
    let near = rig.vm.stub("Meshes.Near", STATIC_MESH);
    let far = rig.vm.stub("Meshes.Far", STATIC_MESH);
    assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(None)));
    assert!(rig.vm.store.set(rig.actor, Actor::StaticMesh, Object(Some(base))));
    rig.vm.media.bone_data.spheres.insert((base, STATIC_MESH), [1.0, 2.0, 3.0, 4.0]);
    for (distance, mesh) in [(800.0, Some(far)), (0.0, None), (400.0, Some(near)), (100.0, Some(near)), (400.0, Some(far))] {
        assert_eq!(rig.call(SET, &mut [Float(distance), Object(mesh)]), None);
    }
    assert_eq!(rig.vm.static_mesh_lods(rig.actor), [(800.0, Some(far)), (0.0, None), (400.0, Some(far)), (100.0, Some(near))]);
    assert_eq!(rig.vm.draw_type_of(rig.actor), Some(EDrawType::Mesh));
    rig.check_sphere([12.0, 4.0, 6.0], 8.0);
    assert_eq!(rig.call(DELETE, &mut []), Some(Int(0)));
    assert_eq!(rig.call(DELETE, &mut [Float(100.0), Object(Some(far))]), Some(Int(3)));
    assert_eq!(rig.vm.static_mesh_lods(rig.actor), [(0.0, None)]);
    assert_eq!(rig.call(CLEAR, &mut []), None);
    assert!(rig.vm.static_mesh_lods(rig.actor).is_empty());
    assert_eq!(rig.vm.store.read_or(rig.actor, Actor::StaticMesh, None), Some(base));
}

#[test]
fn draw_type_selects_the_matrix_and_the_primitive_selects_the_saved_sphere() {
    let mut rig = Rig::new("mesh-sphere-transforms");
    let base = rig.vm.stub(BASE, STATIC_MESH);
    let vertex = rig.vm.stub(VERTEX, VERT_MESH_CLASS);
    let data = &mut rig.vm.media.bone_data;
    data.spheres.insert((base, STATIC_MESH), [1.0, 1.0, 1.0, 2.0]);
    data.spheres.insert((rig.mesh, SKELETAL_MESH_CLASS), [2.0, 1.0, -1.0, 5.0]);
    data.spheres.insert((vertex, VERT_MESH_CLASS), [2.0, 1.0, -1.0, 3.0]);
    data.vertex_frames.insert(vertex, Some(([2.0, 1.0, 1.0].into(), [1.0, 0.0, 0.0].into(), [0; 3].into())));
    assert!(rig.vm.store.set(rig.actor, Actor::StaticMesh, Object(Some(base))));
    assert!(rig.vm.store.set(rig.actor, Actor::PrePivot, Vector([1.0, 0.0, 0.0].into())));
    assert!(rig.vm.store.set(rig.actor, Actor::DrawScale3D, Vector([-1.0, 2.0, 3.0].into())));
    let root = rig.vm.intern(ROOT);
    rig.call(SHIFT, &mut [Name(root), Vector([50.0; 3].into()), Float(1.0)]);
    rig.check_sphere([7.0, -4.0, -6.0], 30.0);
    assert!(rig.vm.store.set(rig.actor, Actor::DrawType, Byte(EDrawType::StaticMesh as u8)));
    rig.check_sphere([8.0, 4.0, -6.0], 30.0);
    assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(None)));
    rig.check_sphere([10.0, 4.0, 6.0], 12.0);
    assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(vertex))));
    assert!(rig.vm.store.set(rig.actor, Actor::DrawType, Byte(EDrawType::Mesh as u8)));
    rig.check_sphere([7.0, 4.0, -6.0], 18.0);
}

#[test]
fn a_shadow_script_reads_the_transformed_sphere_radius_from_plane_w() {
    let mut rig = Rig::new("mesh-sphere-radius");
    assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(None)));
    assert!(rig.vm.store.set(rig.actor, Actor::CollisionRadius, Float(3.0)));
    assert!(rig.vm.store.set(rig.actor, Actor::CollisionHeight, Float(4.0)));
    assert!(rig.vm.store.set(rig.actor, Actor::Location, Vector([21.0, 8.0, 6.0].into())));
    rig.check_sphere([21.0, 8.0, 6.0], 10.0);
    let class = rig.vm.store.object(rig.actor).class.unwrap();
    let probe = rig.vm.find_function(class, RADIUS).unwrap().unwrap();
    assert_eq!(rig.vm.call(&probe, Some(rig.actor), class, []).unwrap(), Some(Float(10.0)));
    assert!(rig.vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn querying_an_intermediate_mesh_retires_the_previous_instance_for_either_draw_type() {
    let mut rig = Rig::new("mesh-sphere-swap");
    let root = rig.vm.intern(ROOT);
    let other = rig.vm.stub("Meshes.Other", SKELETAL_MESH_CLASS);
    let vertex = rig.vm.stub(VERTEX, VERT_MESH_CLASS);
    rig.call(SHIFT, &mut [Name(root), Vector([1.0; 3].into()), Float(1.0)]);
    assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(None)));
    rig.check_sphere([10.0, 0.0, 0.0], 0.0);
    assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(rig.mesh))));
    assert_eq!(rig.vm.bone_controls(rig.actor).count(), 1);
    for mesh in [other, vertex] {
        for draw in [EDrawType::StaticMesh, EDrawType::Mesh] {
            rig.call(SHIFT, &mut [Name(root), Vector([1.0; 3].into()), Float(1.0)]);
            assert_eq!(rig.vm.bone_controls(rig.actor).count(), 1);
            assert!(rig.vm.store.set(rig.actor, Actor::DrawType, Byte(draw as u8)));
            assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(mesh))));
            rig.check_sphere([10.0, 0.0, 0.0], 0.0);
            assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(rig.mesh))));
            assert_eq!(rig.vm.bone_controls(rig.actor).count(), 0, "{draw:?}");
        }
    }
}
