use std::f32::consts::FRAC_1_SQRT_2;
use std::sync::Arc;

use p2_assets::{AnalogTrack, AnimSequence, MeshAnimation, NamedBone, SKELETAL_MESH_CLASS, VERT_MESH_CLASS};

use super::{QUARTER, ROOT, Rig};
use crate::Value::{Float, Int, Name, Object, Rotator, Vector};
use crate::bones::{MESH_ANIMATION, PosedAnimation};
use crate::classes::Actor;

const LOCK: &str = "LockRootMotion";
const LOCATION: &str = "GetRootLocation";
const ROTATION: &str = "GetRootRotation";
const MOVE: &str = "GetRootLocationDelta";
const TURN: &str = "GetRootRotationDelta";
const FREEZE: &str = "FreezeAnimAt";
const VERTEX: &str = "Meshes.Vertex";

impl Rig {
    fn moving(tag: &str) -> Self {
        let mut rig = Self::new(tag);
        let object = rig.vm.stub("Moves.Root", MESH_ANIMATION);
        let name = rig.vm.intern("Stride");
        let track = AnalogTrack {
            rotations: vec![[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, -FRAC_1_SQRT_2, FRAC_1_SQRT_2]],
            positions: vec![[1.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
            times: vec![0.0, 2.0],
            times_sorted: true,
            ..AnalogTrack::default()
        };
        let clip = AnimSequence {
            name: 1, groups: vec![], start_frame: 0, num_frames: 4, rate: 4.0, notifies: vec![], root_speed: [0.0; 3].into(),
            track_time: 4.0, start_bone: 0, flags: 0, bone_indices: vec![], tracks: vec![track], root_track: AnalogTrack::default(),
        };
        rig.vm.media.anims.seed_root_sequence(rig.mesh, object, name, &clip);
        let animation = MeshAnimation { version: 1, bones: vec![NamedBone { name: 0, parent: 0, flags: 0 }], sequences: vec![clip] };
        let posed = PosedAnimation { animation: Arc::new(animation), bones: vec![ROOT.into()] };
        rig.vm.media.bone_data.animations.insert(object, Some(Arc::new(posed)));
        rig.call("PlayAnimAt", &mut [Name(name), Float(1.0), Float(0.0), Int(0), Float(0.0)]);
        rig
    }

    fn check_root(&mut self, query: &str, expected: [f32; 3]) {
        let Some(Vector(actual)) = self.call(query, &mut []) else { panic!() };
        assert!((actual - expected.into()).size() < 0.001, "{query} gave {actual:?}, expected {expected:?}");
    }
}

#[test]
fn root_queries_share_a_sample_and_only_location_delta_consumes_motion() {
    let mut rig = Rig::moving("root-deltas");
    rig.check_root(LOCATION, [0.0; 3]);
    rig.check_root(MOVE, [0.0; 3]);
    assert_eq!(rig.call(LOCK, &mut [Int(1)]), None);
    rig.check_root(LOCATION, [10.0, 2.0, 0.0]);
    let Some(Rotator(initial)) = rig.call(ROTATION, &mut []) else { panic!() };
    assert!((initial.yaw - QUARTER).abs() <= 1);
    assert!(rig.vm.store.set(rig.actor, Actor::Location, Vector([50.0, 0.0, 0.0].into())));
    rig.vm.update_animation(rig.actor, 0.5).unwrap();
    assert_eq!(rig.call(TURN, &mut []), Some(Rotator([0; 3].into())));
    rig.check_root(LOCATION, [10.0, 10.0, 0.0]);
    let Some(Rotator(turned)) = rig.call(ROTATION, &mut []) else { panic!() };
    assert!(turned.yaw.abs() <= 1);
    rig.check_root(MOVE, [0.0, 8.0, 0.0]);
    rig.check_root(MOVE, [0.0; 3]);
    assert_eq!(rig.vm.root_pin(rig.actor), Some([1.0, 0.0, 0.0]));
    rig.call(LOCK, &mut [Int(0)]);
    assert_eq!(rig.vm.root_pin(rig.actor), None);
    rig.check_root(LOCATION, [50.0, 10.0, 0.0]);
    rig.check_root(MOVE, [0.0; 3]);
}

#[test]
fn changing_the_frame_does_not_invalidate_a_fresh_root_read() {
    let mut rig = Rig::moving("root-cache");
    rig.call(LOCK, &mut [Int(0)]);
    rig.call(FREEZE, &mut [Float(2.0)]);
    rig.check_root(LOCATION, [10.0, 2.0, 0.0]);
    rig.vm.update_animation(rig.actor, 0.1).unwrap();
    rig.check_root(LOCATION, [10.0, 10.0, 0.0]);
    rig.check_root(MOVE, [0.0, 8.0, 0.0]);
}

#[test]
fn rewinding_does_not_pin_an_unlocked_root() {
    let mut rig = Rig::moving("root-rewind");
    rig.call(LOCK, &mut [Int(0)]);
    rig.vm.update_animation(rig.actor, 0.5).unwrap();
    rig.check_root(MOVE, [0.0, 8.0, 0.0]);
    rig.call(FREEZE, &mut [Float(0.0)]);
    rig.vm.update_animation(rig.actor, 0.1).unwrap();
    rig.check_root(MOVE, [0.0, -8.0, 0.0]);
    assert_eq!(rig.vm.root_pin(rig.actor), None);
    rig.check_root(MOVE, [0.0; 3]);
}

#[test]
fn root_calls_select_even_an_unreadable_skeletal_mesh_before_returning() {
    let mut rig = Rig::new("root-swap");
    let other = rig.vm.stub("Meshes.Other", SKELETAL_MESH_CLASS);
    for query in [LOCATION, MOVE, ROTATION, TURN, LOCK] {
        rig.call(LOCK, &mut [Int(1)]);
        assert!(rig.vm.root_pin(rig.actor).is_some());
        assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(other))));
        match query {
            LOCATION | MOVE => rig.check_root(query, [0.0; 3]),
            LOCK => assert_eq!(rig.call(query, &mut [Int(1)]), None),
            _ => assert_eq!(rig.call(query, &mut []), Some(Rotator([0; 3].into()))),
        }
        assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(rig.mesh))));
        assert_eq!(rig.vm.root_pin(rig.actor), None, "{query}");
    }
}

#[test]
fn root_physics_rejects_vertex_meshes_without_selecting_their_instances() {
    let mut rig = Rig::new("root-physics");
    let vertex = rig.vm.stub(VERTEX, VERT_MESH_CLASS);
    rig.call(LOCK, &mut [Int(1)]);
    assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(vertex))));
    for field in [Actor::Velocity, Actor::Acceleration] {
        assert!(rig.vm.store.set(rig.actor, field, Vector([1.0; 3].into())));
    }
    rig.check_root(LOCATION, [0.0; 3]);
    rig.call(LOCK, &mut [Int(0)]);
    rig.vm.phys_root_motion(rig.actor);
    for field in [Actor::Velocity, Actor::Acceleration] {
        assert_eq!(rig.vm.store.vector(rig.actor, field), p2_math::Vector::ZERO);
    }
    assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(Some(rig.mesh))));
    assert!(rig.vm.root_pin(rig.actor).is_some());
}
