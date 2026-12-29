use std::sync::Arc;

use bevy::app::{App, Plugin, Update};
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::{Mat4, Quat, Vec3};
use bevy::time::Time;
use p2_assets::SkeletalMesh;
use p2_assets::pose::subtree;
use p2_bevy_assets::rotator_matrix;
use p2_math::Vector;
use p2_unreal::ObjectId;
use rustc_hash::FxHashSet;

use super::drawn_pose::{Layer, apply_layers, base_pose, mesh_place, posed_origin, turn_about};
use super::{Animated, AnimatedMesh, AnimationSystems, Poses, animate};
use p2_host::settings::{ModernLevel, modern_on, modern_turned_off};
use crate::play::{LevelStatics, Play};

const STEP: f32 = 24.0;
const RANGE: f32 = 2048.0;
const PLANT_FULL: f32 = 4.0;
const PLANT_NONE: f32 = 16.0;
const MAX_TILT: f32 = 25.0 * std::f32::consts::PI / 180.0;
const MIN_GROUND_Z: f32 = 0.7;
const BLEND_RATE: f32 = 15.0;
const SETTLED: f32 = 0.05;
const HAND_OVER: f32 = 0.5;
pub(super) const SIDES: [[&str; 3]; 2] =[[" l thigh", " l calf", " l foot"], [" r thigh", " r calf", " r foot"]];

pub(super) struct FootPlacementPlugin;

impl Plugin for FootPlacementPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Feet>().add_systems(
            Update,
            (
                place_feet.run_if(modern_on(ModernLevel::FootPlacement)),
                (|mut feet: ResMut<Feet>, mut poses: ResMut<Poses>| feet.layer.drop_all(&mut poses)).run_if(modern_turned_off(ModernLevel::FootPlacement)),
            )
                .after(animate)
                .before(apply_layers)
                .in_set(AnimationSystems::Pose),
        );
    }
}

struct Leg {
    thigh: usize,
    calf: usize,
    foot: usize,
    thigh_tree: Vec<bool>,
    calf_tree: Vec<bool>,
    foot_tree: Vec<bool>,
}

struct Rig {
    legs: [Leg; 2],
    sole: Vec3,
    bind_ankles: [Vec3; 2],
    bind_hips: [Vec3; 2],
}

type Shown = ([f32; 2], [Vec3; 2]);

const REST: Shown = ([0.0; 2], [Vec3::Z; 2]);

struct Person {
    mesh: Arc<SkeletalMesh>,
    rig: Option<Rig>,
    place: Mat4,
    shown: Shown,
    handed: Option<(Shown, f32)>,
}

impl Person {
    fn new(item: &AnimatedMesh) -> Self {
        Self { mesh: Arc::clone(&item.mesh), rig: leg_rig(item), place: Mat4::IDENTITY, shown: REST, handed: None }
    }
}

#[derive(Resource, Default)]
pub(super) struct Feet {
    layer: Layer<Person>,
    visited: FxHashSet<ObjectId>,
    drawn: FxHashSet<ObjectId>,
    drawn_before: FxHashSet<ObjectId>,
}

impl Feet {
    pub(super) fn apply(&self, actor: ObjectId, bones: &mut [Mat4]) -> bool {
        if let Some(person) = self.layer.people.get(&actor)
            && let Some(rig) = &person.rig
            && person.shown != REST
        {
            rig.apply(bones, person.place, person.shown);
            return true;
        }
        false
    }
}

pub(super) fn place_feet(
    time: Res<Time>,
    play: Res<Play>,
    statics: Option<Res<LevelStatics>>,
    animated: Res<Animated>,
    mut poses: ResMut<Poses>,
    mut feet: ResMut<Feet>,
) {
    let poses = &mut *poses;
    let feet = &mut *feet;
    let (Some(world), Some(statics)) = (play.world(), statics.as_deref()) else {
        feet.layer.drop_all(poses);
        return;
    };
    if feet.layer.restarted(play.generation()) {
        feet.drawn.clear();
    }
    std::mem::swap(&mut feet.drawn, &mut feet.drawn_before);
    feet.drawn.clear();
    let eye = world.view_location().map(|location| Vec3::from_array(location.into()));
    let cutscene = world.cutscene();
    let blend = 1.0 - (-time.delta_secs() * BLEND_RATE).exp();
    let seconds = world.game_seconds(time.delta_secs());
    feet.visited.clear();
    for item in &animated.0 {
        let Some(actor) = item.actor else { continue };
        if !feet.visited.insert(actor) {
            continue;
        }
        let near = |place: &Mat4| eye.is_some_and(|eye| eye.distance(place.w_axis.truncate()) <= RANGE);
        let drawn = world.drawn(actor);
        if drawn {
            feet.drawn.insert(actor);
        }
        let placed = if cutscene || !drawn { None } else { mesh_place(world, item, actor).filter(near) };
        let known = feet.layer.people.contains_key(&actor);
        if placed.is_none() && !known {
            continue;
        }
        let snap = !known && !feet.drawn_before.contains(&actor);
        let Some(pose) = base_pose(poses, actor) else {
            feet.layer.people.remove(&actor);
            continue;
        };
        let fresh = poses.changed.contains(&actor);
        let person = feet.layer.people.entry(actor).or_insert_with(|| Person::new(item));
        let before = person.shown;
        if !Arc::ptr_eq(&person.mesh, &item.mesh) {
            *person = Person::new(item);
        }
        let Some(rig) = &person.rig else {
            if placed.is_none() {
                feet.layer.people.remove(&actor);
            }
            continue;
        };
        let target = match placed {
            Some(place) => {
                person.place = place;
                rig.targets(pose, place, statics)
            }
            None => REST,
        };
        person.handed = match (world.ragdolled(actor), person.handed) {
            (false, _) => None,
            (true, Some((from, age))) => Some((from, age + seconds)),
            (true, None) => Some((person.shown, 0.0)),
        };
        person.shown = match person.handed {
            Some((from, age)) => hand_over(from, age),
            None if snap => target,
            None => ease(person.shown, target, blend),
        };
        let rest = person.shown == REST;
        if person.shown != before || (fresh && !rest) {
            poses.relayer.insert(actor);
        }
        if rest && placed.is_none() {
            feet.layer.people.remove(&actor);
        }
    }
    feet.layer.people.retain(|actor, _| poses.bones.contains_key(actor));
}

fn leg_rig(item: &AnimatedMesh) -> Option<Rig> {
    let parents = &item.parents;
    let leg = |[thigh, calf, foot]: [&str; 3]| {
        let find = |suffix: &str| item.bone_names.iter().position(|name| name.ends_with(suffix));
        let (thigh, calf, foot) = (find(thigh)?, find(calf)?, find(foot)?);
        (parents.get(foot) == Some(&calf) && parents.get(calf) == Some(&thigh)).then(|| Leg {
            thigh,
            calf,
            foot,
            thigh_tree: subtree(parents, Some(thigh)),
            calf_tree: subtree(parents, Some(calf)),
            foot_tree: subtree(parents, Some(foot)),
        })
    };
    let legs = [leg(SIDES[0])?, leg(SIDES[1])?];
    let bind_origin = |bone: usize| item.inverse_bind.get(bone).map(|inverse| inverse.inverse().w_axis.truncate());
    let bind_ankles = [bind_origin(legs[0].foot)?, bind_origin(legs[1].foot)?];
    let bind_hips = [bind_origin(legs[0].thigh)?, bind_origin(legs[1].thigh)?];
    let upright = rotator_matrix(item.mesh.rot_origin) * Mat4::from_scale(Vec3::from_array(item.mesh.scale.into()));
    let height = |point: &[f32; 3]| upright.transform_point3(Vec3::from(*point)).z;
    let sole = item.mesh.positions.iter().min_by(|a, b| height(a).total_cmp(&height(b))).map(|point| Vec3::from(*point))?;
    Some(Rig { legs, sole, bind_ankles, bind_hips })
}

impl Rig {
    fn standing(&self, pose: &[Mat4], place: Mat4) -> bool {
        let height = |point: Vec3| place.transform_point3(point).z - place.transform_point3(self.sole).z;
        self.legs.iter().zip(self.bind_hips).all(|(leg, hip)| pose.get(leg.thigh).is_some_and(|bone| height(bone.w_axis.truncate()) >= 0.5 * height(hip)))
    }

    fn targets(&self, pose: &[Mat4], place: Mat4, statics: &LevelStatics) -> Shown {
        let floor = place.transform_point3(self.sole).z;
        let mut shown = REST;
        if !self.standing(pose, place) {
            return shown;
        }
        for (side, leg) in self.legs.iter().enumerate() {
            let Some(bone) = pose.get(leg.foot) else { continue };
            let ankle = place.transform_point3(bone.w_axis.truncate());
            let weight = plant(ankle.z - place.transform_point3(self.bind_ankles[side]).z);
            if weight == 0.0 {
                continue;
            }
            let (start, end) = (Vector::new(ankle.x, ankle.y, floor + STEP), Vector::new(ankle.x, ankle.y, floor - STEP));
            let Some(hit) = statics.ground(start, end) else { continue };
            let normal = Vec3::from_array(hit.normal.into());
            if normal.z < MIN_GROUND_Z {
                continue;
            }
            shown.0[side] = foot_offset(hit.location.z, floor, weight);
            shown.1[side] = limit_tilt(normal, weight);
        }
        shown
    }

    fn apply(&self, bones: &mut [Mat4], place: Mat4, (offsets, normals): Shown) {
        let inverse = place.inverse();
        let up = inverse.transform_vector3(Vec3::Z);
        let Some(up_direction) = up.try_normalize() else { return };
        let ankles: [Option<Vec3>; 2] = std::array::from_fn(|side| posed_origin(bones, self.legs[side].foot));
        let body = offsets[0].min(offsets[1]).min(0.0);
        if body < 0.0 {
            let shift = Mat4::from_translation(up * body);
            bones.iter_mut().for_each(|bone| *bone = shift * *bone);
        }
        for (side, leg) in self.legs.iter().enumerate() {
            let Some(ankle) = ankles[side] else { continue };
            let normal = inverse.transform_vector3(normals[side]).normalize_or(up_direction);
            solve_leg(bones, leg, ankle + up * offsets[side], Quat::from_rotation_arc(up_direction, normal));
        }
    }
}

fn ease((offsets, normals): Shown, (to_offsets, to_normals): Shown, blend: f32) -> Shown {
    let offsets = std::array::from_fn(|side| {
        let offset = offsets[side] + (to_offsets[side] - offsets[side]) * blend;
        if offset.abs() < SETTLED && to_offsets[side] == 0.0 { 0.0 } else { offset }
    });
    let normals = std::array::from_fn(|side| {
        let normal = normals[side].lerp(to_normals[side], blend).normalize_or(Vec3::Z);
        if normal.dot(to_normals[side]) > 0.9999 && to_normals[side] == Vec3::Z { Vec3::Z } else { normal }
    });
    (offsets, normals)
}

fn hand_over((offsets, normals): Shown, age: f32) -> Shown {
    let t = (age / HAND_OVER).clamp(0.0, 1.0);
    let left = 1.0 - t * t * (3.0 - 2.0 * t);
    if left <= 0.0 {
        return REST;
    }
    (offsets.map(|offset| offset * left), normals.map(|normal| Vec3::Z.lerp(normal, left).normalize_or(Vec3::Z)))
}

fn plant(lift: f32) -> f32 {
    1.0 - ((lift - PLANT_FULL) / (PLANT_NONE - PLANT_FULL)).clamp(0.0, 1.0)
}

fn foot_offset(ground: f32, floor: f32, weight: f32) -> f32 {
    (ground - floor).clamp(-STEP, STEP) * weight
}

fn limit_tilt(normal: Vec3, weight: f32) -> Vec3 {
    let angle = Vec3::Z.angle_between(normal);
    if angle < 1e-4 || weight <= 0.0 {
        return Vec3::Z;
    }
    let turn = Quat::from_rotation_arc(Vec3::Z, normal);
    Quat::IDENTITY.slerp(turn, weight * angle.min(MAX_TILT) / angle) * Vec3::Z
}

fn knee_for(hip: Vec3, knee: Vec3, ankle: Vec3, target: Vec3) -> Option<(Vec3, Vec3)> {
    let (upper, lower) = (hip.distance(knee), knee.distance(ankle));
    if upper < 0.1 || lower < 0.1 {
        return None;
    }
    let toward = (target - hip).try_normalize()?;
    let reach = hip.distance(target).clamp((upper - lower).abs() + 0.01, upper + lower - 0.01);
    let along = (ankle - hip).normalize_or(toward);
    let pole = (knee - hip) - along * (knee - hip).dot(along);
    let bend = (pole - toward * pole.dot(toward)).normalize_or(toward.any_orthonormal_vector());
    let cos = ((upper * upper + reach * reach - lower * lower) / (2.0 * upper * reach)).clamp(-1.0, 1.0);
    Some((hip + toward * (upper * cos) + bend * (upper * (1.0 - cos * cos).sqrt()), hip + toward * reach))
}

fn solve_leg(bones: &mut [Mat4], leg: &Leg, target: Vec3, tilt: Quat) {
    let (Some(hip), Some(knee), Some(ankle)) = (posed_origin(bones, leg.thigh), posed_origin(bones, leg.calf), posed_origin(bones, leg.foot)) else { return };
    let Some((new_knee, reached)) = knee_for(hip, knee, ankle, target) else { return };
    let thigh_turn = Quat::from_rotation_arc((knee - hip).normalize(), (new_knee - hip).normalize());
    turn_about(bones, &leg.thigh_tree, hip, thigh_turn);
    let Some(ankle) = posed_origin(bones, leg.foot) else { return };
    let (Some(from), Some(to)) = ((ankle - new_knee).try_normalize(), (reached - new_knee).try_normalize()) else { return };
    let calf_turn = Quat::from_rotation_arc(from, to);
    turn_about(bones, &leg.calf_tree, new_knee, calf_turn);
    turn_about(bones, &leg.foot_tree, reached, tilt * (calf_turn * thigh_turn).inverse());
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/animation/foot_placement.rs"]
mod tests;
