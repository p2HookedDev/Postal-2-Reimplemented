use bevy::ecs::prelude::{Res, ResMut};
use bevy::math::{Mat4, Quat, Vec3};
use p2_unreal::ObjectId;
use rustc_hash::FxHashMap;

use super::foot_placement::Feet;
use super::hit_reaction::Flinches;
use super::{AnimatedMesh, Poses};
use p2_render::world::components::FollowActor;
use crate::play::{PlayWorld, Seen};

pub(super) struct Layer<T> {
    pub(super) people: FxHashMap<ObjectId, T>,
    generation: u64,
}

impl<T> Default for Layer<T> {
    fn default() -> Self {
        Self { people: FxHashMap::default(), generation: 0 }
    }
}

impl<T> Layer<T> {
    pub(super) fn drop_all(&mut self, poses: &mut Poses) {
        poses.relayer.extend(self.people.drain().map(|(actor, _)| actor));
    }

    pub(super) fn restarted(&mut self, generation: u64) -> bool {
        let restarted = std::mem::replace(&mut self.generation, generation) != generation;
        if restarted {
            self.people.clear();
        }
        restarted
    }
}

pub(super) fn base_pose(poses: &Poses, actor: ObjectId) -> Option<&Vec<Mat4>> {
    poses.animated.get(&actor).or_else(|| poses.bones.get(&actor))
}

pub(super) fn apply_layers(feet: Res<Feet>, flinches: Res<Flinches>, mut poses: ResMut<Poses>) {
    let Poses { bones, animated, changed, relayer, .. } = &mut *poses;
    for actor in relayer.drain() {
        let Some(pose) = bones.get_mut(&actor) else { continue };
        let base = keep_for_game(animated, actor, pose);
        pose.clone_from(base);
        let feet_planted = feet.apply(actor, pose);
        if !flinches.apply(actor, pose) && !feet_planted {
            animated.remove(&actor);
        }
        changed.insert(actor);
    }
}

pub(super) fn mesh_place(world: &PlayWorld, item: &AnimatedMesh, actor: ObjectId) -> Option<Mat4> {
    world.actor(actor).filter(|frame| frame.seen != Seen::Nowhere && !frame.gone)?;
    if world.ragdolled(actor) || !matches!(world.pose(actor), Some(Some(_))) {
        return None;
    }
    let (location, rotation) = world.place(actor)?;
    let mesh = &item.mesh;
    let follow = FollowActor { actor, scale: world.scale(actor), pre_pivot: world.natives.read(actor, p2_unreal::classes::Actor::PrePivot), skeletal: Some((mesh.scale, mesh.origin, mesh.rot_origin)) };
    follow.mesh_matrix(location, rotation)
}

fn keep_for_game<'a>(animated: &'a mut FxHashMap<ObjectId, Vec<Mat4>>, actor: ObjectId, pose: &[Mat4]) -> &'a Vec<Mat4> {
    animated.entry(actor).or_insert_with(|| pose.to_vec())
}

pub(super) fn told_bone(animated: &FxHashMap<ObjectId, Vec<Mat4>>, actor: ObjectId, bone: usize, drawn: Mat4) -> Mat4 {
    animated.get(&actor).and_then(|pose| pose.get(bone)).copied().unwrap_or(drawn)
}

pub(super) fn posed_origin(bones: &[Mat4], bone: usize) -> Option<Vec3> {
    Some(bones.get(bone)?.w_axis.truncate())
}

pub(super) fn turn_about(bones: &mut [Mat4], tree: &[bool], pivot: Vec3, rotation: Quat) {
    let about = Mat4::from_translation(pivot) * Mat4::from_quat(rotation) * Mat4::from_translation(-pivot);
    for (bone, _) in bones.iter_mut().zip(tree).filter(|(_, inside)| **inside) {
        *bone = about * *bone;
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/animation/drawn_pose.rs"]
mod tests;
