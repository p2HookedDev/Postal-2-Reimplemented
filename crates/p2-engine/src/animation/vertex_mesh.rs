use std::sync::Arc;

use bevy::asset::{Assets, Handle};
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::mesh::Mesh;
use p2_host::frame_times::FrameTimes;
use p2_render::world::level::{FrameMix, VertexModel, frame_points, point_normals};
use p2_vm::ObjectId;

use crate::play::{ActorPose, Play};

#[derive(Resource, Default)]
pub struct VertexMeshes(pub Vec<VertexMeshItem>);

pub struct VertexMeshItem {
    pub actor: ObjectId,
    model: Arc<VertexModel>,
    handles: Vec<Handle<Mesh>>,
    shown: FrameMix,
}

impl VertexMeshItem {
    /// `handles` are the actor's own section meshes, one per part of `model`, built at its first frame.
    pub fn new(actor: ObjectId, model: Arc<VertexModel>, handles: Vec<Handle<Mesh>>) -> Self {
        Self { actor, model, handles, shown: FrameMix::FIRST }
    }
}

/// `None` keeps the drawn frame: the VM read no pose for the actor this frame.
fn wanted_frame(model: &VertexModel, pose: Option<Option<&ActorPose>>) -> Option<FrameMix> {
    let channel = pose?.and_then(|pose| pose.vertex.as_ref());
    Some(channel.map_or(FrameMix::FIRST, |channel| model.frame_mix(&channel.sequence, channel.fraction)))
}

/// Retail morphs a vertex mesh only when it draws it, so an actor no camera drew keeps its last shape.
pub(super) fn morph_vertex_meshes(play: Res<Play>, mut items: ResMut<VertexMeshes>, mut meshes: ResMut<Assets<Mesh>>, mut times: ResMut<FrameTimes>) {
    let started = std::time::Instant::now();
    let Some(world) = play.world() else { return };
    items.0.retain(|item| !world.is_gone(item.actor));
    for item in &mut items.0 {
        if !world.drawn(item.actor) {
            continue;
        }
        let Some(mix) = wanted_frame(&item.model, world.pose(item.actor)).filter(|&mix| mix != item.shown) else { continue };
        item.shown = mix;
        let points = frame_points(&item.model.mesh, mix);
        let normals = point_normals(&item.model.mesh, &points);
        for (part, handle) in item.model.parts.iter().zip(&item.handles) {
            if let Some(mut mesh) = meshes.get_mut(handle) {
                mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, part.pick(&points));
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
        assert_eq!(wanted_frame(&model, Some(Some(&posed("all", 0.625)))), Some(FrameMix { from: 4, to: 5, t: 0.5 }));
        assert_eq!(wanted_frame(&model, Some(Some(&posed("all", 0.875)))), Some(FrameMix { from: 5, to: 2, t: 0.5 }));
    }

    #[test]
    fn no_pose_keeps_the_shape_and_no_channel_or_an_unknown_sequence_draws_the_first_frame() {
        let model = flag();
        assert_eq!(wanted_frame(&model, None), None);
        assert_eq!(wanted_frame(&model, Some(None)), Some(FrameMix::FIRST));
        assert_eq!(wanted_frame(&model, Some(Some(&posed("wave", 0.5)))), Some(FrameMix::FIRST));
    }
}
