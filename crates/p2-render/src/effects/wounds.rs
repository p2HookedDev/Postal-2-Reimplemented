use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::prelude::{Commands, Component, Entity, Local, Query, Res, ResMut, Resource, With, Without};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::light::{ClusteredDecal, SimulationLightSystems};
use bevy::math::{Affine3A, Mat4, Vec3};
use bevy::mesh::skinning::SkinnedMesh;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::transform::TransformSystems;
use bevy::transform::components::{GlobalTransform, Transform};
use p2_bevy_assets::to_bevy;
use p2_handoff::ObjectId;
use rustc_hash::FxHashMap;

use crate::world::components::{FollowActor, MapScoped};
use p2_host::settings::{ModernLevel, Settings, modern_on, modern_turned_off};
use crate::world::frame_facts::FrameFacts;
use crate::modern::modern_level;
use crate::effects::decal_tag::{DRY_SHIFT, FADE_SHIFT, PROJECTOR, TARGET_ACTOR, WOUND};

const DRY_STEPS: f32 = 15.0;
const DRYING_SECONDS: f32 = 20.0;
const WOUND_TAG: u32 = PROJECTOR | TARGET_ACTOR | WOUND;
const SPLAT_BLEND: u32 = 0x7 | 0x300 | 0x3fe0_0000;
const WOUNDS_PER_BODY: usize = 8;
const WOUND_SIZE: f32 = 12.0;
const WOUND_GROWTH: f32 = 8.0;
const WOUND_SIZES: u32 = 5;
const BONE_REACH: f32 = 48.0;
const BACK_REACH: f32 = 2.0;

fn dryness(age: f32) -> f32 {
    1.0 - (-age.max(0.0) / DRYING_SECONDS).exp()
}

const FADE_STEPS: f32 = 31.0;

fn fade(life: f32, age: f32) -> f32 {
    if life <= 0.0 {
        return 0.0;
    }
    (1.0 - (life - age)).clamp(0.0, 1.0)
}

pub(crate) fn aged_tag(tag: u32, life: f32, age: f32, blood_age: Option<f32>) -> u32 {
    let fade = (fade(life, age) * FADE_STEPS).round() as u32;
    let dry = blood_age.map_or(0, |age| (dryness(age) * DRY_STEPS).round() as u32);
    tag | fade << FADE_SHIFT | dry << DRY_SHIFT
}

pub struct WoundsPlugin;

#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct WoundsSystems;

impl Plugin for WoundsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Wounds>().init_resource::<WoundSplats>().add_systems(
            PostUpdate,
            (
                present_wounds.run_if(modern_on(ModernLevel::Wounds)).in_set(WoundsSystems),
                drop_wounds.run_if(modern_turned_off(ModernLevel::Wounds)).in_set(WoundsSystems),
                age_decals.run_if(modern_on(ModernLevel::DecalAging)).in_set(WoundsSystems),
                restore_decal_tags.run_if(modern_turned_off(ModernLevel::DecalAging)).in_set(WoundsSystems),
                mark_blood_decals.in_set(WoundsSystems),
                place_wounds.after(TransformSystems::Propagate).before(SimulationLightSystems::AssignLightsToClusters)),
        );
    }
}

#[derive(Resource, Default)]
pub struct WoundSplats(pub Vec<(Handle<Image>, u32)>);

struct Wound {
    decal: Entity,
    joint: Entity,
    local: Mat4,
    tag: u32,
    age: f32,
}

#[derive(Resource, Default)]
pub struct Wounds {
    bodies: FxHashMap<ObjectId, Vec<Wound>>,
    made: u32,
}

fn add_oldest_out<T>(list: &mut Vec<T>, item: T, age: impl Fn(&T) -> f32) -> Option<T> {
    if list.len() < WOUNDS_PER_BODY {
        list.push(item);
        return None;
    }
    let oldest = list.iter_mut().max_by(|a, b| age(a).total_cmp(&age(b)))?;
    Some(std::mem::replace(oldest, item))
}

fn wound_frame(joints: &[Mat4], hit: Vec3, toward: Vec3, size: f32, roll: f32) -> Option<(usize, Mat4)> {
    let distance = |joint: &Mat4| joint.w_axis.truncate().distance(hit);
    let (index, joint) = joints.iter().enumerate().min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))?;
    if distance(joint) > BONE_REACH {
        return None;
    }
    let depth = (joint.w_axis.truncate() - hit).dot(toward).max(size / 2.0) + BACK_REACH;
    let (side, lift) = toward.any_orthonormal_pair();
    let (sin, cos) = roll.sin_cos();
    let (across, up) = (side * cos + lift * sin, lift * cos - side * sin);
    let centre = hit + toward * (depth / 2.0 - BACK_REACH);
    let projector = Mat4::from_cols((across * size).extend(0.0), (up * size).extend(0.0), (-toward * depth).extend(0.0), centre.extend(1.0));
    Some((index, joint.inverse() * projector))
}

fn wound_tag(splat: u32, age: f32) -> u32 {
    WOUND_TAG | splat & SPLAT_BLEND | ((dryness(age) * DRY_STEPS).round() as u32) << DRY_SHIFT
}

fn place_wounds(wounds: Res<Wounds>, joints: Query<&GlobalTransform, Without<ClusteredDecal>>, mut decals: Query<(&mut Transform, &mut GlobalTransform), With<ClusteredDecal>>) {
    for wound in wounds.bodies.values().flatten() {
        let (Ok(joint), Ok((mut transform, mut global))) = (joints.get(wound.joint), decals.get_mut(wound.decal)) else { continue };
        let placed = joint.affine() * Affine3A::from_mat4(wound.local);
        transform.set_if_neq(Transform::from_matrix(Mat4::from(placed)));
        global.set_if_neq(GlobalTransform::from(placed));
    }
}

pub fn present_wounds(
    (facts, splats): (Res<FrameFacts>, Res<WoundSplats>),
    mut wounds: ResMut<Wounds>,
    mut commands: Commands,
    skins: Query<(&FollowActor, &SkinnedMesh)>,
    joints: Query<&GlobalTransform>,
    mut decals: Query<&mut ClusteredDecal>,
) {
    let wounds = &mut *wounds;
    if !facts.in_play {
        return;
    }
    let step = facts.step();
    wounds.bodies.retain(|_, body| {
        body.retain_mut(|wound| {
            let Ok(mut decal) = decals.get_mut(wound.decal) else { return false };
            let Ok(_) = joints.get(wound.joint) else {
                commands.entity(wound.decal).despawn();
                return false;
            };
            wound.age += step;
            let tag = wound_tag(wound.tag, wound.age);
            if decal.tag != tag {
                decal.tag = tag;
            }
            true
        });
        !body.is_empty()
    });
    if splats.0.is_empty() {
        return;
    }
    let origin = facts.origin;
    for hit in facts.person_hits.iter().filter(|hit| hit.damage > 0.0) {
        let Some(toward) = Vec3::from(to_bevy(hit.momentum)).try_normalize() else { continue };
        let Some((_, skin)) = skins.iter().find(|(follow, _)| follow.actor == hit.person) else { continue };
        let placed: Vec<(Entity, Mat4)> = skin.joints.iter().filter_map(|&joint| Some((joint, Mat4::from(joints.get(joint).ok()?.affine())))).collect();
        let frames: Vec<Mat4> = placed.iter().map(|&(_, frame)| frame).collect();
        wounds.made = wounds.made.wrapping_add(1);
        let seed = wounds.made;
        let (image, splat) = &splats.0[seed as usize % splats.0.len()];
        let size = WOUND_SIZE + WOUND_GROWTH * (seed.wrapping_mul(7) % WOUND_SIZES) as f32 / (WOUND_SIZES - 1) as f32;
        let roll = seed.wrapping_mul(2_654_435_761) as f32 / u32::MAX as f32 * std::f32::consts::TAU;
        let Some((index, local)) = wound_frame(&frames, origin + Vec3::from(to_bevy(hit.at)), toward, size, roll) else { continue };
        let decal = ClusteredDecal { base_color_texture: Some(image.clone()), tag: wound_tag(*splat, 0.0), ..Default::default() };
        let decal = commands.spawn((MapScoped, decal, Transform::from_matrix(frames[index] * local))).id();
        let wound = Wound { decal, joint: placed[index].0, local, tag: *splat, age: 0.0 };
        if let Some(old) = add_oldest_out(wounds.bodies.entry(hit.person).or_default(), wound, |wound| wound.age)
            && let Ok(mut old) = commands.get_entity(old.decal)
        {
            old.despawn();
        }
    }
}

fn drop_wounds(mut wounds: ResMut<Wounds>, mut commands: Commands) {
    for wound in wounds.bodies.drain().flat_map(|(_, body)| body) {
        if let Ok(mut decal) = commands.get_entity(wound.decal) {
            decal.despawn();
        }
    }
}

#[derive(Component)]
pub struct DecalAge {
    tag: u32,
    life: f32,
    age: f32,
    blood: bool,
}

impl DecalAge {
    pub fn new(tag: u32, life: f32, texture: &str) -> Self {
        Self { tag, life, age: 0.0, blood: is_blood(texture) }
    }

    pub fn end_in(&mut self, seconds: f32) {
        self.life = if seconds > 0.0 { self.age + seconds } else { 0.0 };
    }
}

pub(crate) fn is_blood(texture: &str) -> bool {
    texture.to_ascii_lowercase().contains("blood")
}

fn age_decals(facts: Res<FrameFacts>, mut decals: Query<(&mut ClusteredDecal, &mut DecalAge)>) {
    let step = facts.step();
    for (mut decal, mut age) in &mut decals {
        age.age += step;
        let tag = aged_tag(age.tag, age.life, age.age, age.blood.then_some(age.age));
        if decal.tag != tag {
            decal.tag = tag;
        }
    }
}

fn restore_decal_tags(mut decals: Query<(&mut ClusteredDecal, &DecalAge)>) {
    for (mut decal, age) in &mut decals {
        decal.tag = age.tag;
    }
}

fn mark_blood_decals(
    settings: Option<Res<Settings>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut marker: Local<Option<Handle<Image>>>,
    mut decals: Query<(&mut ClusteredDecal, Option<&DecalAge>)>,
) {
    let on = modern_level(settings.as_deref(), ModernLevel::Liquids) > 0;
    if on && marker.is_none() {
        let Some(images) = images.as_deref_mut() else { return };
        let flat = Image::new_fill(Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, TextureDimension::D2, &[128, 128, 255, 255], TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD);
        *marker = Some(images.add(flat));
    }
    for (mut decal, age) in &mut decals {
        let wound = decal.tag & WOUND_TAG == WOUND_TAG && decal.metallic_roughness_texture.is_none();
        let blood = age.is_some_and(|age| age.blood) || wound;
        let wanted = marker.as_ref().filter(|_| on && blood);
        if decal.normal_map_texture.as_ref() != wanted {
            decal.normal_map_texture = wanted.cloned();
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/effects/wounds.rs"]
mod tests;
