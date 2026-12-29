use bevy::app::{App, Plugin, Update};
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::{Mat4, Quat, Vec3};
use bevy::time::Time;
use p2_assets::pose::subtree;
use p2_unreal::{ObjectId, PersonHit};

use super::drawn_pose::{Layer, apply_layers, base_pose, mesh_place, posed_origin, turn_about};
use super::foot_placement::{Feet, SIDES, place_feet};
use super::{Animated, AnimatedMesh, AnimationSystems, Poses, animate};
use p2_host::settings::{ModernLevel, Settings, modern_on, modern_turned_off};
use crate::play::{Play, PlayWorld};

const STIFFNESS: f32 = 256.0;
const DAMPING: f32 = 24.0;
const SUBSTEP: f32 = 1.0 / 240.0;
const LONGEST_STEP: f32 = 0.1;
const KICK: f32 = 4.5;
const MAX_ANGLE: f32 = 0.2;
const FULL_MOMENTUM: f32 = 50_000.0;
const LIGHTEST: f32 = 0.48;
const CHAIN: usize = 4;
const FALLOFF: f32 = 0.5;
const REACH: f32 = 48.0;
const LIFE: f32 = 1.0;
const SETTLED: f32 = 1e-3;

pub(super) struct HitReactionPlugin;

impl Plugin for HitReactionPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Flinches>().add_systems(
            Update,
            (
                flinch.run_if(modern_on(ModernLevel::HitReactions)).after(place_feet),
                (|mut flinches: ResMut<Flinches>, mut poses: ResMut<Poses>| flinches.layer.drop_all(&mut poses)).run_if(modern_turned_off(ModernLevel::HitReactions)),
            )
                .after(animate)
                .before(apply_layers)
                .in_set(AnimationSystems::Pose),
        );
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Spring {
    angle: Vec3,
    speed: Vec3,
}

impl Spring {
    fn kick(&mut self, speed: Vec3, reach: f32) {
        self.speed = (self.speed + speed).clamp_length_max(2.0 * KICK * reach);
    }

    fn step(&mut self, seconds: f32, reach: f32) {
        let seconds = seconds.min(LONGEST_STEP);
        let steps = (seconds / SUBSTEP).ceil().max(1.0);
        let h = seconds / steps;
        for _ in 0..steps as u32 {
            self.speed -= (self.angle * STIFFNESS + self.speed * DAMPING) * h;
            self.angle = (self.angle + self.speed * h).clamp_length_max(2.0 * MAX_ANGLE * reach);
        }
    }

    fn shown(&self, reach: f32) -> Vec3 {
        let (angle, limit) = (self.angle.length(), MAX_ANGLE * reach);
        if angle < 1e-6 || limit <= 0.0 {
            return self.angle;
        }
        self.angle * (limit * (angle / limit).tanh() / angle)
    }

    fn settled(&self) -> bool {
        self.angle.length() < SETTLED && self.speed.length() < SETTLED * 10.0
    }
}

struct Bone {
    index: usize,
    tree: Vec<bool>,
    share: f32,
    spring: Spring,
}

#[derive(Default)]
struct Flinch {
    bones: Vec<Bone>,
    age: f32,
}

#[derive(Resource, Default)]
pub(super) struct Flinches {
    layer: Layer<Flinch>,
    grouped: Vec<PersonHit>,
    strength: f32,
}

impl Flinches {
    pub(super) fn apply(&self, actor: ObjectId, bones: &mut [Mat4]) -> bool {
        let Some(person) = self.layer.people.get(&actor) else { return false };
        turn_bones(bones, &person.bones, self.strength);
        true
    }
}

fn group_hits(hits: &[PersonHit], grouped: &mut Vec<PersonHit>) {
    grouped.clear();
    for hit in hits.iter().filter(|hit| hit.damage > 0.0) {
        if let Some(kept) = grouped.iter_mut().find(|kept| kept.person == hit.person) {
            kept.damage += hit.damage;
            kept.at = kept.at.lerp(hit.at, hit.damage / kept.damage);
            kept.momentum += hit.momentum;
            kept.alive &= hit.alive;
            kept.headshot |= hit.headshot;
        } else {
            grouped.push(*hit);
        }
    }
}

fn flinch(
    time: Res<Time>,
    settings: Res<Settings>,
    play: Res<Play>,
    animated: Res<Animated>,
    feet: Res<Feet>,
    mut poses: ResMut<Poses>,
    mut flinches: ResMut<Flinches>,
) {
    let poses = &mut *poses;
    let flinches = &mut *flinches;
    let Some(world) = play.world() else {
        flinches.layer.drop_all(poses);
        return;
    };
    flinches.layer.restarted(play.generation());
    if flinches.layer.people.is_empty() && world.person_hits().is_empty() {
        return;
    }
    let strength = f32::from(settings.modern_level(ModernLevel::HitReactions)) / 10.0;
    flinches.strength = strength;
    group_hits(world.person_hits(), &mut flinches.grouped);
    for hit in flinches.grouped.iter().filter(|hit| hit.alive) {
        let Some(item) = animated.0.iter().find(|item| item.actor == Some(hit.person)) else { continue };
        let Some(base) = base_pose(poses, hit.person) else { continue };
        let mut standing = base.clone();
        feet.apply(hit.person, &mut standing);
        let kicks = kicks(world, item, &standing, hit, strength);
        if kicks.is_empty() {
            continue;
        }
        let person = flinches.layer.people.entry(hit.person).or_default();
        person.age = 0.0;
        for (index, speed, share) in kicks {
            let at = person.bones.binary_search_by_key(&index, |bone| bone.index).unwrap_or_else(|at| {
                person.bones.insert(at, Bone { index, tree: subtree(&item.parents, Some(index)), share, spring: Spring::default() });
                at
            });
            let bone = &mut person.bones[at];
            bone.share = bone.share.max(share);
            bone.spring.kick(speed, strength * bone.share);
        }
    }
    let seconds = world.game_seconds(time.delta_secs());
    flinches.layer.people.retain(|&actor, person| {
        person.age += seconds;
        person.bones.iter_mut().for_each(|bone| bone.spring.step(seconds, strength * bone.share));
        if !poses.bones.contains_key(&actor) {
            return false;
        }
        let settled = person.age > LIFE || person.bones.iter().all(|bone| bone.spring.settled());
        if settled || seconds > 0.0 || poses.changed.contains(&actor) {
            poses.relayer.insert(actor);
        }
        !settled
    });
}

fn visible(matrix: &Mat4) -> bool {
    [matrix.x_axis, matrix.y_axis, matrix.z_axis].iter().all(|axis| axis.truncate().length_squared() >= super::CUT_SCALE * super::CUT_SCALE)
}

fn visible_parent(mut bone: usize, parents: &[usize], pose: &[Mat4]) -> Option<usize> {
    for _ in 0..parents.len() {
        let matrix = pose.get(bone)?;
        if visible(matrix) {
            return Some(bone);
        }
        bone = *parents.get(bone)?;
        if bone == 0 { break; }
    }
    None
}

fn kicks(world: &PlayWorld, item: &AnimatedMesh, bones: &[Mat4], hit: &PersonHit, strength: f32) -> Vec<(usize, Vec3, f32)> {
    let Some(place) = mesh_place(world, item, hit.person) else { return Vec::new() };
    let (at, momentum) = (Vec3::from(<[f32; 3]>::from(hit.at)), Vec3::from(<[f32; 3]>::from(hit.momentum)));
    let Some(push) = momentum.try_normalize() else { return Vec::new() };
    let pivot = |bone: usize| bones.get(bone).map(|matrix| place.transform_point3(matrix.w_axis.truncate()));
    let nearest = (1..bones.len()).filter_map(|bone| Some((bone, pivot(bone)?.distance(at)))).min_by(|a, b| a.1.total_cmp(&b.1));
    let Some((bone, _)) = nearest.filter(|&(_, distance)| distance <= REACH) else { return Vec::new() };
    let struck = bone;
    let Some(bone) = visible_parent(struck, &item.parents, bones) else { return Vec::new() };
    let impulse = (momentum.length() / FULL_MOMENTUM).sqrt().clamp(LIGHTEST, 1.0);
    let speed = KICK * strength * if struck == bone { impulse } else { 1.6 };
    let feet: Vec<usize> = SIDES.iter().filter_map(|[.., foot]| item.bone_names.iter().position(|name| name.ends_with(foot))).collect();
    bone_chain(&item.parents, &feet, bone)
        .into_iter()
        .filter_map(|(bone, share)| {
            let axis = (at - pivot(bone)?).cross(push).try_normalize().unwrap_or_else(|| Vec3::Z.cross(push).normalize_or_zero());
            Some((bone, mesh_axis(place, axis) * speed * share, share))
        })
        .collect()
}

fn bone_chain(parents: &[usize], feet: &[usize], mut bone: usize) -> Vec<(usize, f32)> {
    let mut chain = Vec::new();
    let mut share = 1.0;
    while let Some(&parent) = parents.get(bone)
        && bone != 0
        && parent != 0
        && chain.len() < CHAIN
    {
        let tree = subtree(parents, Some(bone));
        if feet.iter().any(|&foot| tree.get(foot).copied().unwrap_or_default()) {
            break;
        }
        chain.push((bone, share));
        share *= FALLOFF;
        bone = parent;
    }
    chain
}

fn mesh_axis(place: Mat4, axis: Vec3) -> Vec3 {
    (place.inverse().transform_vector3(axis) * place.determinant().signum()).normalize_or_zero()
}

fn turn_bones(bones: &mut [Mat4], turned: &[Bone], strength: f32) {
    for bone in turned {
        if !bones.get(bone.index).is_some_and(visible) {
            continue;
        }
        let Some(pivot) = posed_origin(bones, bone.index) else { continue };
        turn_about(bones, &bone.tree, pivot, Quat::from_scaled_axis(bone.spring.shown(strength * bone.share)));
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/animation/hit_reaction.rs"]
mod tests;
