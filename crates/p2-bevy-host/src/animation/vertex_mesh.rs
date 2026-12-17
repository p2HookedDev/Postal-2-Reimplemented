use std::sync::Arc;

use bevy::asset::{AssetId, Assets, Handle};
use bevy::camera::primitives::{Aabb, MeshAabb};
use bevy::camera::visibility::NoAutoAabb;
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::prelude::{Added, Changed, Commands, Entity, Query, Res, ResMut, Resource, With, Without};
use bevy::math::Vec3;
use bevy::mesh::{Mesh, Mesh3d};
use rustc_hash::FxHashSet;
use p2_host::frame_times::FrameTimes;
use p2_render::world::level::{FrameMix, VertexModel, frame_points, point_normals};
use p2_unreal::ObjectId;

use crate::play::{ActorPose, Play};

#[derive(Resource, Default)]
pub struct VertexMeshes(pub Vec<VertexMeshItem>);

pub struct VertexMeshItem {
    pub actor: ObjectId,
    model: Arc<VertexModel>,
    handles: Vec<Handle<Mesh>>,
    shown: Option<Shape>,
    kept: Vec<Vec3>,
    tween: Tween,
}

/// A mesh whose shape never changes keeps its first bounds; else every mesh asset change (particles change some
/// each frame) makes Bevy look up every mesh entity's asset.
pub(super) fn freeze_bounds(mut commands: Commands, new: Query<(Entity, &Mesh3d), (Added<Aabb>, Without<NoAutoAabb>)>, morphed: Res<VertexMeshes>) {
    if new.is_empty() {
        return;
    }
    let morphing: FxHashSet<AssetId<Mesh>> = morphed.0.iter().flat_map(|item| item.handles.iter().map(Handle::id)).collect();
    for (entity, mesh) in &new {
        if !morphing.contains(&mesh.id()) {
            commands.entity(entity).try_insert(NoAutoAabb);
        }
    }
}

pub(super) fn refit_swapped(meshes: Res<Assets<Mesh>>, mut swapped: Query<(&Mesh3d, &mut Aabb), (With<NoAutoAabb>, Changed<Mesh3d>)>) {
    for (mesh, mut aabb) in &mut swapped {
        if let Some(fitted) = meshes.get(mesh).and_then(MeshAabb::get_aabb) {
            aabb.set_if_neq(fitted);
        }
    }
}

impl VertexMeshItem {
    pub fn new(actor: ObjectId, model: Arc<VertexModel>, handles: Vec<Handle<Mesh>>) -> Self {
        Self { actor, model, handles, shown: None, kept: Vec::new(), tween: Tween::default() }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Shape {
    Frame(FrameMix),
    Tween(Arc<str>, f32),
}

const TWEEN_HELD_AFTER: f32 = 0.97;

#[derive(Default)]
struct Tween {
    sequence: Option<Arc<str>>,
    last_frame: f32,
    done: f32,
}

impl Tween {
    fn step(&mut self, points: &mut [Vec3], first: &[Vec3], sequence: &Arc<str>, frame: f32, start: f32) {
        let mut share = 1.0 - frame / self.last_frame;
        let other = self.sequence.as_ref() != Some(sequence);
        if other {
            self.done = 0.0;
        }
        if other || !(0.0..=1.0).contains(&share) {
            self.last_frame = start;
            self.sequence = Some(sequence.clone());
            share = 0.0;
        }
        self.done += (1.0 - self.done) * share;
        if self.done <= TWEEN_HELD_AFTER && share > 0.0 {
            for (point, &target) in points.iter_mut().zip(first) {
                *point = point.lerp(target, share);
            }
        }
        self.last_frame = frame;
    }
}

fn wanted_shape(model: &VertexModel, pose: Option<Option<&ActorPose>>) -> Option<Shape> {
    let channel = pose?.and_then(|pose| pose.vertex.as_ref());
    Some(match channel {
        Some(channel) if channel.fraction < 0.0 => Shape::Tween(channel.sequence.clone(), channel.fraction),
        channel => Shape::Frame(channel.map_or(FrameMix::FIRST, |channel| model.frame_mix(&channel.sequence, channel.fraction))),
    })
}

pub(super) fn morph_vertex_meshes(play: Res<Play>, mut items: ResMut<VertexMeshes>, mut meshes: ResMut<Assets<Mesh>>, mut times: ResMut<FrameTimes>) {
    let started = std::time::Instant::now();
    let Some(world) = play.world() else { return };
    items.0.retain(|item| !world.is_gone(item.actor));
    for item in &mut items.0 {
        if !world.drawn(item.actor) {
            continue;
        }
        let Some(shape) = wanted_shape(&item.model, world.pose(item.actor)).filter(|shape| item.shown.as_ref() != Some(shape)) else { continue };
        match &shape {
            Shape::Tween(sequence, frame) if !item.kept.is_empty() => {
                let first = frame_points(&item.model.mesh, item.model.frame_mix(sequence, 0.0));
                let start = item.model.sequence(sequence).map_or(0.0, |s| -1.0 / s.frames as f32);
                item.tween.step(&mut item.kept, &first, sequence, *frame, start);
            }
            Shape::Tween(sequence, _) => item.kept = frame_points(&item.model.mesh, item.model.frame_mix(sequence, 0.0)),
            Shape::Frame(mix) => item.kept = frame_points(&item.model.mesh, *mix),
        }
        item.shown = Some(shape);
        let normals = point_normals(&item.model.mesh, &item.kept);
        for (part, handle) in item.model.parts.iter().zip(&item.handles) {
            if let Some(mut mesh) = meshes.get_mut(handle) {
                mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, part.pick(&item.kept));
                mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, part.pick(&normals));
            }
        }
    }
    times.add("vertex meshes", started);
}

#[cfg(test)]
mod tests {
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
}
