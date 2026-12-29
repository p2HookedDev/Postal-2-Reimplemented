use std::sync::Arc;

use p2_assets::{Bone, SKELETAL_MESH_CLASS, SkeletalMesh};
use p2_package::Loader;
use p2_test_package::{PackageBuilder, PropertyType as Ty};

use super::PosedMesh;
use crate::Value::{self, Float, Int, Name, Object, Rotator, Vector};
use crate::classes::{Actor, Pawn};
use crate::{NameId, ObjectId, Vm};

mod bounds;
mod canvas;
mod motion;

pub(crate) const PACKAGE: &str = "PoseProbe";
const CLASS: &str = "Actor";
const ROOT: &str = "root";
const TIP: &str = "tip";
const SOCKET: &str = "socket";
const MISSING: &str = "absent";
const SCALE: &str = "SetBoneScale";
const TURN: &str = "SetBoneRotation";
const TWIST: &str = "SetTwistLook";
const SHIFT: &str = "SetBoneLocation";
const AIM: &str = "SetBoneDirection";
const COORDS: &str = "GetBoneCoords";
const ROTATION: &str = "GetBoneRotation";
const QUARTER: i32 = 16384;

pub(crate) struct Rig {
    pub(crate) vm: Vm<Arc<Loader>>,
    pub(crate) actor: ObjectId,
    pub(crate) mesh: ObjectId,
}

impl Rig {
    fn new(tag: &str) -> Self {
        Self::with_fields(tag, |_, _, _| {})
    }

    pub(crate) fn with_fields(tag: &str, declare: impl FnOnce(&mut PackageBuilder, i32, i32)) -> Self {
        let mut p = PackageBuilder::new(PACKAGE);
        let vector = p.struct_type("Vector");
        for field in ["X", "Y", "Z"] {
            p.property(vector, field, Ty::Float, 0);
        }
        let class = p.class(CLASS, None);
        p.property(class, "Mesh", Ty::Object, 0);
        p.property(class, "DrawScale", Ty::Float, 0);
        p.property(class, "DrawType", Ty::Byte, 0);
        bounds::declare_bounds(&mut p, class, vector);
        for field in [Actor::DrawScale3D, Actor::Location, Actor::Acceleration, Actor::Velocity] {
            p.property(class, field.declared().name, Ty::Struct(vector), 0);
        }
        declare(&mut p, class, vector);
        let dir = p.write_to_temp(tag).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class(PACKAGE, CLASS).unwrap();
        let actor = vm.new_object(class, None);
        let mesh = vm.stub("Meshes.A", SKELETAL_MESH_CLASS);
        assert!(vm.store.set(actor, Actor::Mesh, Object(Some(mesh))));
        assert!(vm.store.set(actor, Actor::DrawType, Value::Byte(crate::enums::EDrawType::Mesh as u8)));
        assert!(vm.store.set(actor, Actor::DrawScale, Float(2.0)));
        assert!(vm.store.set(actor, Actor::DrawScale3D, Vector([1.0; 3].into())));
        assert!(vm.store.set(actor, Actor::Location, Vector([10.0, 0.0, 0.0].into())));
        let root = Bone { name: 0, parent: 0, num_children: 1, orientation: [0.0, 0.0, 0.0, 1.0], position: [0.0; 3] };
        let tip = Bone { name: 1, num_children: 0, position: [3.0, 0.0, 0.0], ..root };
        let posed = PosedMesh {
            mesh: SkeletalMesh {
                bones: vec![root, tip], scale: [1.0; 3].into(), origin: [0.0; 3].into(), rot_origin: [0, QUARTER, 0].into(),
                materials: vec![], positions: vec![], influences: vec![], influence_starts: vec![], wedges: vec![], indices: vec![],
                sections: vec![], default_animation: 0, attach_aliases: vec![],
            },
            names: vec![ROOT.into(), TIP.into()],
            parents: vec![0, 0],
            aliases: vec![(SOCKET.into(), TIP.into()), ("base".into(), ROOT.into()), ("none".into(), TIP.into())],
            reference: vec![],
        };
        vm.media.bone_data.meshes.insert(mesh, Some(Arc::new(posed)));
        Self { vm, actor, mesh }
    }

    pub(crate) fn set_socket(vm: &mut Vm<Arc<Loader>>, mesh: ObjectId, coords: [[f32; 3]; 4]) {
        let posed = vm.media.bone_data.meshes.get_mut(&mesh).unwrap().as_mut().unwrap();
        let posed = Arc::get_mut(posed).unwrap();
        assert_eq!(posed.aliases[0].0, SOCKET);
        posed.mesh.attach_aliases.push(p2_assets::AttachAlias { alias: 0, bone: 1, coords });
    }

    pub(crate) fn call(&mut self, native: &str, args: &mut [Value]) -> Option<Value> {
        let result = self.vm.call_native(native, Some(self.actor), args).unwrap();
        assert!(self.vm.diagnostics.missing_natives.is_empty());
        result
    }

    fn check_coords(&mut self, bone: NameId, origin: [f32; 3], axes: [[f32; 3]; 3]) {
        let Some(Value::Struct(fields)) = self.call(COORDS, &mut [Name(bone)]) else { panic!() };
        assert_eq!(fields.len(), 4);
        for (field, expected) in fields.iter().zip(std::iter::once(origin).chain(axes)) {
            let Vector(actual) = field else { panic!() };
            assert!((*actual - expected.into()).size() < 0.001, "{actual:?} expected {expected:?}");
        }
    }
}

const STRAIGHT: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
const TURNED: [[f32; 3]; 3] = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];

#[test]
fn aliases_move_the_resolved_bone_but_replace_only_the_requested_control() {
    let mut rig = Rig::new("pose-alias");
    let [tip, socket, missing] = [TIP, SOCKET, MISSING].map(|name| rig.vm.intern(name));
    let offset = Vector([2.0, 0.0, 0.0].into());
    rig.check_coords(socket, [10.0, 6.0, 0.0], TURNED);
    rig.call(SHIFT, &mut [Name(socket), offset.clone(), Float(0.5)]);
    rig.check_coords(tip, [10.0, 8.0, 0.0], TURNED);
    rig.call(TURN, &mut [Name(socket), Rotator([0, QUARTER, 0].into()), Int(1)]);
    assert_eq!(rig.vm.bone_controls(rig.actor).next().unwrap().space, 1);
    rig.call(SHIFT, &mut [Name(tip), offset.clone(), Float(1.0)]);
    rig.call(SHIFT, &mut [Name(missing), offset.clone(), Float(1.0)]);
    rig.check_coords(socket, [10.0, 12.0, 0.0], STRAIGHT);
    rig.call(SHIFT, &mut [Name(socket), offset]);
    rig.check_coords(tip, [10.0, 10.0, 0.0], STRAIGHT);
    rig.call(TURN, &mut [Name(socket), Rotator([0, QUARTER, 0].into()), Int(0), Float(0.0)]);
    rig.check_coords(tip, [10.0, 10.0, 0.0], TURNED);
    rig.call(TURN, &mut [Name(socket)]);
    rig.check_coords(tip, [10.0, 10.0, 0.0], TURNED);
    for space in [0, 1, 2] {
        let Some(Rotator(turn)) = rig.call(ROTATION, &mut [Name(socket), Int(space)]) else { panic!() };
        assert!((turn.yaw - QUARTER).abs() <= 1);
    }
}

#[test]
fn torso_look_replaces_script_rotation_and_skips_missing_bones() {
    let fields = [Pawn::HeadBone, Pawn::SpineBone1, Pawn::SpineBone2];
    let mut rig = Rig::with_fields("pose-torso", |p, actor, _| {
        p.property(actor, Pawn::bDoTorsoTwist.declared().name, Ty::Bool, 0);
        for field in fields {
            p.property(actor, field.declared().name, Ty::Name, 0);
        }
    });
    let [tip, missing] = [TIP, MISSING].map(|name| rig.vm.intern(name));
    for field in fields {
        assert!(rig.vm.store.set(rig.actor, field, Name(missing)));
    }
    assert!(rig.vm.store.set(rig.actor, Pawn::HeadBone, Name(tip)));
    rig.call(TWIST, &mut [Int(0), Int(101)]);
    assert_eq!(rig.vm.bone_controls(rig.actor).count(), 0);
    assert!(rig.vm.store.set(rig.actor, Pawn::bDoTorsoTwist, Value::Bool(true)));
    for (field, yaw) in fields.into_iter().zip([-45, -35, -20]) {
        assert!(rig.vm.store.set(rig.actor, field, Name(tip)));
        rig.call(TURN, &mut [Name(tip), Rotator([1, 2, 3].into()), Int(1), Float(0.5)]);
        for (twist, look, expected) in [(0, 101, yaw), (QUARTER, -101, -yaw), (QUARTER, 0, 0)] {
            assert_eq!(rig.call(TWIST, &mut [Int(twist), Int(look)]), None);
            let mut controls = rig.vm.bone_controls(rig.actor);
            let result = controls.next().unwrap();
            assert_eq!((result.bone, result.rotation), (tip, [0, expected, 0].into()));
            assert_eq!((result.space, result.rotation_alpha), (0, 1.0));
            assert!(controls.next().is_none());
        }
        assert!(rig.vm.store.set(rig.actor, field, Name(missing)));
    }
}

#[test]
fn scale_slots_resolve_aliases_preserve_unknown_writes_and_clear() {
    let mut rig = Rig::new("pose-scales");
    let [base, tip, missing] = ["Base", TIP, MISSING].map(|name| rig.vm.intern(name));
    for slot in [-1, 256, 257] {
        rig.call(SCALE, &mut [Int(slot), Float(2.0), Name(base)]);
    }
    rig.call(SCALE, &mut [Int(256), Float(0.0), Name(missing)]);
    rig.check_coords(tip, [10.0, 12.0, 0.0], TURNED);
    rig.call(SCALE, &mut [Int(256)]);
    rig.check_coords(tip, [10.0, 6.0, 0.0], TURNED);
    rig.call(SCALE, &mut [Int(0), Float(0.5), Name(base)]);
    rig.check_coords(tip, [10.0, 3.0, 0.0], TURNED);
    rig.call(SCALE, &mut [Int(0), Float(2.0), Name(NameId::NONE)]);
    assert_eq!(rig.vm.bone_scales(rig.actor).count(), 0);
}

#[test]
fn direction_overrides_world_axes_and_adds_world_translation_until_disabled() {
    let mut rig = Rig::new("pose-direction");
    let [tip, socket] = [TIP, SOCKET].map(|name| rig.vm.intern(name));
    let zero = Rotator([0; 3].into());
    let shift = Vector([4.0, 0.0, 0.0].into());
    rig.call(AIM, &mut [Name(socket), zero.clone(), shift.clone()]);
    rig.check_coords(tip, [14.0, 6.0, 0.0], STRAIGHT);
    rig.call(AIM, &mut [Name(socket), zero.clone(), shift.clone(), Float(0.5)]);
    rig.check_coords(tip, [12.0, 6.0, 0.0], STRAIGHT);
    rig.call(AIM, &mut [Name(socket), zero, shift, Float(0.0)]);
    rig.check_coords(tip, [10.0, 6.0, 0.0], TURNED);
}

#[test]
fn missing_bone_queries_select_the_destination_instance_before_lookup() {
    let mut rig = Rig::new("pose-swap");
    let [tip, missing] = [TIP, MISSING].map(|name| rig.vm.intern(name));
    let other = rig.vm.stub("Meshes.B", SKELETAL_MESH_CLASS);
    let posed = rig.vm.posed_mesh(rig.mesh);
    rig.vm.media.bone_data.meshes.insert(other, posed);
    for query in [COORDS, ROTATION, SHIFT, AIM, TURN, SCALE] {
        rig.call(SHIFT, &mut [Name(tip), Vector([1.0; 3].into()), Float(1.0)]);
        assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(other))));
        match query {
            COORDS => rig.check_coords(missing, [0.0; 3], STRAIGHT),
            ROTATION => assert_eq!(rig.call(query, &mut [Name(missing)]), Some(Rotator([0; 3].into()))),
            SCALE => assert_eq!(rig.call(query, &mut [Int(0), Float(0.5), Name(missing)]), None),
            AIM => assert_eq!(rig.call(query, &mut [Name(missing), Rotator([0; 3].into())]), None),
            _ => assert_eq!(rig.call(query, &mut [Name(missing)]), None),
        }
        assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(rig.mesh))));
        rig.check_coords(tip, [10.0, 6.0, 0.0], TURNED);
    }
    rig.check_coords(NameId::NONE, [0.0; 3], STRAIGHT);
    assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(None)));
    rig.check_coords(tip, [0.0; 3], [[0.0; 3]; 3]);
}
