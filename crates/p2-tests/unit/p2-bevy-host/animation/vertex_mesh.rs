use super::*;
use crate::play::VertexChannel;
use p2_assets::{VertMesh, VertSequence};
use p2_math::{Rotator, Vector};

fn flag() -> VertexModel {
    let sequence = |start_frame, num_frames| VertSequence { name: 0, groups: Vec::new(), start_frame, num_frames, rate: 10.0, notifies: Vec::new() };
    let mesh = VertMesh {
        materials: Vec::new(),
        scale: Vector::new(1.0, 1.0, 1.0),
        origin: Vector::ZERO,
        rot_origin: Rotator::default(),
        frame_verts: 0,
        frames: 6,
        positions: Vec::new(),
        wedges: Vec::new(),
        faces: Vec::new(),
        sequences: vec![sequence(0, 2), sequence(2, 4)],
    };
    let names = [("still", 0, 2), ("all", 2, 4)].map(|(name, start, frames)| p2_render::world::level::VertexSequence { name: name.to_owned(), start, frames });
    VertexModel::new(mesh, names.into(), |_| None)
}

fn posed(sequence: &str, fraction: f32) -> ActorPose {
    let vertex = VertexChannel { sequence: Arc::from(sequence), fraction };
    ActorPose { base: None, blends: Vec::new(), scales: Vec::new(), controls: Vec::new(), directions: Vec::new(), root_pin: None, vertex: Some(vertex) }
}

#[test]
fn the_channel_picks_frames_inside_its_named_sequence() {
    let model = flag();
    assert_eq!(wanted_shape(&model, Some(Some(&posed("all", 0.625)))), Some(Shape::Frame(FrameMix { from: 4, to: 5, t: 0.5 })));
    assert_eq!(wanted_shape(&model, Some(Some(&posed("all", 0.875)))), Some(Shape::Frame(FrameMix { from: 5, to: 2, t: 0.5 })));
    assert_eq!(wanted_shape(&model, Some(Some(&posed("all", -0.25)))), Some(Shape::Tween(Arc::from("all"), -0.25)));
}

#[test]
fn no_pose_keeps_the_shape_and_no_channel_or_an_unknown_sequence_draws_the_first_frame() {
    let model = flag();
    assert_eq!(wanted_shape(&model, None), None);
    assert_eq!(wanted_shape(&model, Some(None)), Some(Shape::Frame(FrameMix::FIRST)));
    assert_eq!(wanted_shape(&model, Some(Some(&posed("wave", 0.5)))), Some(Shape::Frame(FrameMix::FIRST)));
}

#[test]
fn a_tween_closes_on_the_first_frame_as_its_frame_climbs_to_zero() {
    let (mut tween, sequence) = (Tween::default(), Arc::from("all"));
    let (mut points, first) = (vec![Vec3::ZERO], [Vec3::new(4.0, 0.0, 0.0)]);
    tween.step(&mut points, &first, &sequence, -0.25, -0.25);
    assert_eq!(points[0], Vec3::ZERO);
    tween.step(&mut points, &first, &sequence, -0.125, -0.25);
    assert_eq!(points[0], Vec3::new(2.0, 0.0, 0.0));
    tween.step(&mut points, &first, &sequence, -0.0625, -0.25);
    assert_eq!(points[0], Vec3::new(3.0, 0.0, 0.0));
    tween.step(&mut points, &first, &sequence, -0.25, -0.25);
    assert_eq!(points[0], Vec3::new(3.0, 0.0, 0.0));
}

#[test]
fn a_tween_stops_moving_past_its_held_share() {
    let (mut tween, sequence) = (Tween::default(), Arc::from("all"));
    let (mut points, first) = (vec![Vec3::ZERO], [Vec3::new(100.0, 0.0, 0.0)]);
    tween.step(&mut points, &first, &sequence, -1.0, -1.0);
    tween.step(&mut points, &first, &sequence, -0.02, -1.0);
    assert_eq!(points[0], Vec3::ZERO);
}
#[test]
fn only_meshes_that_never_morph_keep_their_first_bounds() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = bevy::ecs::world::World::new();
    let morphing = Handle::<Mesh>::Uuid(bevy::asset::uuid::Uuid::from_u128(1), std::marker::PhantomData);
    let still = Handle::<Mesh>::Uuid(bevy::asset::uuid::Uuid::from_u128(2), std::marker::PhantomData);
    world.insert_resource(VertexMeshes(vec![VertexMeshItem::new(ObjectId::from_index(1), Arc::new(flag()), vec![morphing.clone()])]));
    let animated = world.spawn((Mesh3d(morphing), Aabb::default())).id();
    let fixed = world.spawn((Mesh3d(still), Aabb::default())).id();
    world.run_system_once(freeze_bounds).expect("the bounds freeze runs");
    assert!(!world.entity(animated).contains::<NoAutoAabb>());
    assert!(world.entity(fixed).contains::<NoAutoAabb>());
}
