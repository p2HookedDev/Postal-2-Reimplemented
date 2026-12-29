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
#[path = "../../../p2-tests/unit/p2-bevy-host/animation/vertex_mesh.rs"]
mod tests;
