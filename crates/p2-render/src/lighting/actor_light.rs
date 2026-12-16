use rustc_hash::FxHashMap;
use std::sync::Arc;

use bevy::app::{App, Plugin};
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::ecs::prelude::{ChildOf, Commands, Component, Entity, Has, Local, Query, Res, ResMut, With};
use bevy::ecs::system::SystemParam;
use bevy::time::Time;
use bevy::math::{Mat4, Vec3, Vec4};
use bevy::mesh::{Mesh, Mesh3d, MeshTag, MeshVertexAttribute, MeshVertexBufferLayoutRef, VertexFormat};
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, MeshMaterial3d, StandardMaterial};
use bevy::reflect::Reflect;
use bevy::render::render_resource::{RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError};
use bevy::shader::{Shader, ShaderDefVal, ShaderRef};
use p2_math::{Bounds, Rotator, Vector};
use p2_assets::{Model, StaticMesh, StaticMeshInstance};
use p2_render_cpu::{HardwareKind, HardwareLight, LightEffect, MeshLight, MeshPlacement, VertexLight, Walls, actor_ambient, ambient_glow, hardware_ambient, leaf_lights, leaves_ambient, relevant_lights, static_mesh_light};
use p2_bevy_assets::{lighting_colors, set_vertex_colors, to_bevy, unreal_mesh_matrix};
use p2_handoff::ObjectId;

use crate::lighting::lamps::LampClock;
use crate::lighting::map_lights::MapLights;
use crate::world::frame_facts::FrameFacts;
use crate::world::mesh_light::MeshLitMaterial;
use crate::world::view::{AnimatedMaterials, MaterialId};
use crate::world::components::{CanvasDrawn, OVERLAY_LAYERS, OverlayLook, SceneView};
use p2_host::settings::{ModernLevel, Settings};
use crate::world::view::{MainView, ShownScene};
use bevy::transform::components::Transform;
use crate::world::scene::SectionView;
use crate::world::level_collision::{LevelCollision, StaticCollision};
use crate::world::shader_layers::{Layers, ShaderLayers};
use crate::gpu::shaders::{Mark, ShaderDef, add_material, apply_marks};

use p2_render_cpu::MAX_HARDWARE_LIGHTS;
use crate::gpu::shaders::SkyKey;
use crate::hud::overlay_route::slot_of_layers;

mod view_model;
pub use view_model::view_model_lighting;
pub(crate) use view_model::reaches_sky;
use view_model::{WeaponReach, ease_reach, weapon_points, weapon_reach};

pub const DEFAULT_MAX_LIGHTS: u8 = 4;

pub struct LightEnvironment {
    pub lights: FxHashMap<i32, MeshLight>,
    pub zone_ambients: Vec<[f32; 3]>,
    pub level_brightness: f32,
    pub sun: Option<(MeshLight, HardwareLight)>,
    pub suns: Vec<MeshLight>,
    pub zone_suns: Vec<ZoneSuns>,
    pub terrain: Vec<crate::lighting::terrain_light::TerrainSector>,
}

pub struct ZoneSuns {
    zone: u8,
    sun: Option<(MeshLight, HardwareLight)>,
    suns: Vec<MeshLight>,
}

#[derive(Clone, Copy)]
pub(crate) struct SunSet<'a> {
    pub(crate) sun: Option<&'a (MeshLight, HardwareLight)>,
    pub(crate) suns: &'a [MeshLight],
    pub(crate) level_brightness: f32,
}

pub(crate) fn brightest_sun<'a>(lights: impl IntoIterator<Item = &'a MeshLight>, level_brightness: f32) -> Option<(MeshLight, HardwareLight)> {
    let strength = |light: &HardwareLight| light.color.iter().sum::<f32>();
    lights
        .into_iter()
        .filter(|light| light.effect == LightEffect::Sunlight)
        .filter_map(|light| Some((*light, HardwareLight::new(light, level_brightness, Vector::default(), 0.0)?)))
        // Equal suns by location: the lights come in hash order, which differs between runs.
        .max_by(|(light_a, a), (light_b, b)| {
            strength(a)
                .total_cmp(&strength(b))
                .then_with(|| light_a.location.x.total_cmp(&light_b.location.x))
                .then_with(|| light_a.location.y.total_cmp(&light_b.location.y))
                .then_with(|| light_a.location.z.total_cmp(&light_b.location.z))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightPick {
    pub special_lit: bool,
    pub baked: bool,
}

impl LightPick {
    pub const PLAIN: Self = Self { special_lit: false, baked: false };

    fn takes(self, light: &MeshLight) -> bool {
        light.special_lit == self.special_lit && !(self.baked && light.bakes())
    }
}

#[derive(Clone, Copy)]
pub struct MeshLighting {
    pub placement: MeshPlacement,
    pub zone: u8,
    pub glow: u8,
    pub special_lit: bool,
    pub baked: bool,
}

pub fn mesh_sphere(mesh: &StaticMesh) -> (Vector, f32) {
    let (center, radius) = points_sphere(&mesh.positions);
    (center.into(), radius)
}

pub fn points_sphere(points: &[[f32; 3]]) -> ([f32; 3], f32) {
    if points.is_empty() {
        return ([0.0; 3], 0.0);
    }
    let Bounds { min, max } = Bounds::from_points(points.iter().map(|&p| Vector::from(p)));
    let center = [0, 1, 2].map(|i| (min[i] + max[i]) / 2.0);
    let half = [0, 1, 2].map(|i| (max[i] - min[i]) / 2.0);
    (center, (half[0] * half[0] + half[1] * half[1] + half[2] * half[2]).sqrt())
}

fn sphere_leaves(model: &Model, center: Vector, radius: f32) -> Vec<usize> {
    let reach = Vector::new(radius, radius, radius);
    p2_collision::box_leaves(model, center - reach, center + reach)
}

fn placed_sphere((center, radius): (Vector, f32), placement: &MeshPlacement) -> (Vector, f32) {
    let scale = <[f32; 3]>::from(placement.scale).iter().fold(0.0f32, |m, s| m.max(s.abs()));
    (placement.transform_point(center), radius * scale)
}

impl LightEnvironment {
    pub fn new(lights: FxHashMap<i32, MeshLight>, zone_ambients: Vec<[f32; 3]>, level_brightness: f32) -> Self {
        let mut ordered: Vec<(&i32, &MeshLight)> = lights.iter().collect();
        ordered.sort_unstable_by_key(|&(&key, _)| std::cmp::Reverse(key));
        let sun = brightest_sun(ordered.into_iter().map(|(_, light)| light), level_brightness);
        let suns = lights.values().filter(|light| light.effect == LightEffect::Sunlight && !light.dynamic).copied().collect();
        Self { lights, zone_ambients, level_brightness, sun, suns, zone_suns: Vec::new(), terrain: Vec::new() }
    }

    /// Maps copy their suns into each outdoor zone (unverified), so only the picked sun's zone counts.
    pub fn suns_of_one_zone(mut self, zone_of: impl Fn(Vector) -> u8) -> Self {
        for light in self.suns.iter().filter(|light| !light.special_lit) {
            let zone = zone_of(light.location);
            match self.zone_suns.iter_mut().find(|set| set.zone == zone) {
                Some(set) => set.suns.push(*light),
                None => self.zone_suns.push(ZoneSuns { zone, sun: None, suns: vec![*light] }),
            }
        }
        for set in &mut self.zone_suns {
            set.sun = brightest_sun(&set.suns, self.level_brightness);
        }
        if let Some((sun, _)) = self.sun {
            let zone = zone_of(sun.location);
            self.suns.retain(|light| light.special_lit == sun.special_lit && zone_of(light.location) == zone);
        }
        self
    }

    pub(crate) fn sun_set(&self) -> SunSet<'_> {
        SunSet { sun: self.sun.as_ref(), suns: &self.suns, level_brightness: self.level_brightness }
    }

    pub(crate) fn zone_sun_set(&self, zone: u8) -> Option<SunSet<'_>> {
        let set = self.zone_suns.iter().find(|set| set.zone == zone)?;
        Some(SunSet { sun: set.sun.as_ref(), suns: &set.suns, level_brightness: self.level_brightness })
    }

    pub fn with_terrain(self, terrain: Vec<crate::lighting::terrain_light::TerrainSector>) -> Self {
        Self { terrain, ..self }
    }

    pub fn zone_ambient(&self, zone: u8) -> [f32; 3] {
        self.zone_ambients.get(usize::from(zone)).copied().unwrap_or_default()
    }

    pub fn ambient(&self, zone: u8, glow: f32) -> [f32; 3] {
        actor_ambient(self.zone_ambient(zone), glow)
    }

    #[expect(clippy::too_many_arguments, reason = "the lit sphere, its leaves and the actor's light pick")]
    pub fn hardware_lights(&self, model: &Model, leaves: &[usize], center: Vector, radius: f32, max: usize, walls: Walls, pick: LightPick) -> Vec<HardwareLight> {
        let listed = leaf_lights(model, leaves);
        let candidates = listed.iter().filter_map(|light| self.lights.get(light)).filter(|light| pick.takes(light));
        relevant_lights(model, candidates, center, radius, max, walls)
            .iter()
            .filter_map(|light| HardwareLight::new(light, self.level_brightness, center, radius))
            .collect()
    }

    pub fn mesh_colors(&self, model: &Model, mesh: &StaticMesh, sphere: (Vector, f32), instance: Option<&StaticMeshInstance>, lighting: &MeshLighting, level_time: f32) -> Vec<[u8; 4]> {
        let ambient = hardware_ambient(self.ambient(lighting.zone, ambient_glow(lighting.glow, level_time)));
        self.mesh_light(model, mesh, sphere, instance, &lighting.placement, LightPick { special_lit: lighting.special_lit, baked: lighting.baked }).iter().map(|vertex| vertex.with_ambient(ambient)).collect()
    }

    pub fn mesh_light(&self, model: &Model, mesh: &StaticMesh, sphere: (Vector, f32), instance: Option<&StaticMeshInstance>, placement: &MeshPlacement, pick: LightPick) -> Vec<VertexLight> {
        let lights: Vec<Option<MeshLight>> =
            instance.map_or_else(Vec::new, |i| i.lights.iter().map(|l| self.lights.get(&l.actor).copied()).collect());
        let (center, radius) = placed_sphere(sphere, placement);
        let hardware = self.hardware_lights(model, &sphere_leaves(model, center, radius), center, radius, MAX_HARDWARE_LIGHTS, Walls::Ignored, pick);
        static_mesh_light(mesh, instance, &lights, placement, self.level_brightness, &hardware)
    }

    pub fn skinned_lighting(&self, model: &Model, center: Vector, radius: f32, glow: f32, max_lights: usize, origin: Vec3) -> SkinnedLighting {
        let leaves = sphere_leaves(model, center, radius);
        let ambient = actor_ambient(leaves_ambient(model, &leaves, &self.zone_ambients), glow);
        let [r, g, b] = hardware_ambient(ambient).map(|c| c / 255.0);
        // Skinned actors do not carry their `bSpecialLit` yet; the default (off) takes only plain lights.
        let lights = self.hardware_lights(model, &leaves, center, radius, max_lights, Walls::Checked, LightPick::PLAIN);
        let mut out = SkinnedLighting { ambient: Vec3::new(r, g, b), count: lights.len() as u32, lights: [HardwareLightUniform::default(); MAX_HARDWARE_LIGHTS] };
        for (gpu, light) in out.lights.iter_mut().zip(&lights) {
            *gpu = HardwareLightUniform::new(light, origin);
        }
        out
    }
}

pub type ActorLitMaterial = ExtendedMaterial<StandardMaterial, HardwareLighting>;

crate::world::shader_layers::layered_material!(
    #[data(100, ActorShading, binding_array(107))]
    HardwareLighting {
        pub lighting: SkinnedLighting,
        pub layers: ShaderLayers,
        pub overlay: u32,
        pub reach: f32,
        pub free: f32,
        pub glow: f32,
    }
);

impl From<&HardwareLighting> for SkyKey {
    fn from(extension: &HardwareLighting) -> Self {
        Self { pass: extension.pass, overlay: extension.overlay != OverlayMark::Scene as u32, ..Self::of_layers(extension.sky, &extension.layers) }
    }
}

impl HardwareLighting {
    pub fn new(lighting: SkinnedLighting, layers: &Layers) -> Self {
        Self { lighting, layers: layers.params, ..Self::default() }.with_images(layers)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum OverlayMark {
    #[default]
    Scene = 0,
    Flat = 1,
    WorldLit = 2,
}

pub(crate) fn overlay_mark(layers: Option<&RenderLayers>, canvas_below: [bool; OVERLAY_LAYERS.len()]) -> OverlayMark {
    match layers.and_then(slot_of_layers) {
        None => OverlayMark::Scene,
        Some(slot) if canvas_below[slot] => OverlayMark::Flat,
        Some(_) => OverlayMark::WorldLit,
    }
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default, PartialEq)]
pub struct ActorShading {
    pub lighting: SkinnedLighting,
    pub layers: ShaderLayers,
    pub overlay: u32,
    pub reach: f32,
    pub free: f32,
    pub glow: f32,
}

impl From<&HardwareLighting> for ActorShading {
    fn from(extension: &HardwareLighting) -> Self {
        Self {
            lighting: extension.lighting,
            layers: extension.layers,
            overlay: extension.overlay,
            reach: extension.reach,
            free: extension.free,
            glow: extension.glow,
        }
    }
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default, PartialEq)]
pub struct SkinnedLighting {
    pub ambient: Vec3,
    pub count: u32,
    pub lights: [HardwareLightUniform; MAX_HARDWARE_LIGHTS],
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default, PartialEq)]
pub struct HardwareLightUniform {
    pub position: Vec4,
    pub direction: Vec3,
    pub kind: u32,
    pub color: Vec4,
    pub attenuation: Vec4,
}

#[derive(Clone, Copy)]
#[repr(u32)]
enum LightKind {
    Point = 0,
    Spot = 1,
    Sun = 2,
    Lamp = 3,
    Fill = 4,
}

impl HardwareLightUniform {
    fn new(light: &HardwareLight, origin: Vec3) -> Self {
        let kind = match light.kind {
            HardwareKind::Point => LightKind::Point,
            HardwareKind::Spot => LightKind::Spot,
            HardwareKind::Directional => LightKind::Sun,
        };
        let position = Vec3::from(to_bevy(light.position)) + origin;
        let [r, g, b] = light.color;
        Self {
            position: position.extend(light.range),
            direction: Vec3::from(to_bevy(light.direction)),
            kind: kind as u32,
            color: Vec4::new(r, g, b, 0.0),
            attenuation: Vec4::new(light.attenuation[0], light.attenuation[1], 0.0, 0.0),
        }
    }
}

const FILE: &str = "actor_light.wesl";
const ACTOR_LIGHT_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);

impl MaterialExtension for HardwareLighting {
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        apply_marks(descriptor, key.mesh_key, key.bind_group_data, Mark::ACTOR);
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(ACTOR_LIGHT_SHADER)
    }
}

/// Holds the zone ambient (rgb) and the vertex tint as r * 65536 + g * 256 + b, exact in a float.
pub const ATTRIBUTE_ZONE_TINT: MeshVertexAttribute = MeshVertexAttribute::new("P2ZoneTint", 0x7032_7a6f_6e65_7469, VertexFormat::Float32x4);
/// Glow sits in the tag's top half as 32768 plus a share of `GLOW_SWING`; the bottom half is the projectors'.
pub const GLOW_TAG_SHIFT: u32 = 16;
const GLOW_MIDDLE: f32 = 0.1;
const GLOW_SWING: f32 = 0.15;
const GLOW_VERTEX_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(crate::gpu::shaders::GLOW_VERTEX_FILE);
const GLOW_LIFT: &str = "GLOW_LIFT";

fn glow_tag(tag: u32, glow: Option<f32>) -> u32 {
    let held = glow.map_or(0, |glow| ((((glow - GLOW_MIDDLE) / GLOW_SWING).clamp(-1.0, 1.0) * 32767.0).round() + 32768.0) as u32);
    (tag & !(u32::MAX << GLOW_TAG_SHIFT)) | (held << GLOW_TAG_SHIFT)
}

fn pulse_dropped(settings: Option<&Settings>) -> bool {
    settings.is_some_and(|settings| settings.modern_graphics() && settings.modern_level(ModernLevel::PickupGlow) == 0)
}

fn shown_glow(glow: u8, level_time: f32, settings: Option<&Settings>) -> f32 {
    if glow == 255 && pulse_dropped(settings) { 0.0 } else { ambient_glow(glow, level_time) }
}

fn glow_vertices(light: &[VertexLight], [zr, zg, zb]: [f32; 3]) -> VertexColors {
    let tint = |[r, g, b]: [u8; 3]| f32::from(r) * 65536.0 + f32::from(g) * 256.0 + f32::from(b);
    VertexColors {
        color: light.iter().map(|vertex| [vertex.rest[0], vertex.rest[1], vertex.rest[2], 1.0]).collect(),
        zone_tint: Some(light.iter().map(|vertex| [zr, zg, zb, tint(vertex.tint)]).collect()),
    }
}

pub(crate) fn glow_vertex(descriptor: &mut RenderPipelineDescriptor, layout: &MeshVertexBufferLayoutRef) {
    let main = !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from(ShaderDef::PrepassPipeline));
    let Ok(zone_tint) = layout.0.get_layout(&[ATTRIBUTE_ZONE_TINT.at_shader_location(8)]) else { return };
    let Some(buffer) = descriptor.vertex.buffers.first_mut().filter(|_| main && layout.0.contains(Mesh::ATTRIBUTE_COLOR)) else { return };
    buffer.attributes.extend(zone_tint.attributes);
    descriptor.vertex.shader = GLOW_VERTEX_SHADER;
    descriptor.vertex.entry_point = Some("vertex".into());
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push(GLOW_LIFT.into());
    }
}

pub(crate) fn pulse_glow_tags(facts: Res<FrameFacts>, settings: Option<Res<Settings>>, mut tags: Query<(&ActorLit, &ActorFrame, &mut MeshTag)>) {
    let glow = (!pulse_dropped(settings.as_deref())).then(|| ambient_glow(255, facts.level_time));
    for (lit, frame, mut tag) in &mut tags {
        let glowing = matches!(lit.shading, Shading::Vertices { .. }) && frame.place.is_some_and(|place| place.glow == 255);
        let value = glow_tag(tag.value, glow);
        if glowing && tag.value != value {
            tag.value = value;
        }
    }
}

pub struct ActorLightPlugin;

impl Plugin for ActorLightPlugin {
    fn build(&self, app: &mut App) {
        add_material::<ActorLitMaterial>(app, Some(FILE));
    }
}

#[derive(Clone)]
pub enum Shading {
    Vertices { mesh: Arc<StaticMesh>, sphere: (Vector, f32), scale: Vector, pre_pivot: Vector },
    Tint,
}

#[derive(Component, Clone)]
#[require(ActorFrame, ActorLightCache, ActorLightFade)]
pub struct ActorLit {
    pub actor: ObjectId,
    pub max_lights: usize,
    pub radius: f32,
    pub shading: Shading,
    baked: Option<ActorPlace>,
    layers: Layers,
    bounds: Option<[Vec3; 2]>,
}

#[derive(Component, Clone, Copy, Default, PartialEq)]
pub struct ActorFrame {
    pub place: Option<ActorPlace>,
    pub base: Option<ObjectId>,
}

#[derive(Component)]
pub struct ActorLightCache {
    lit: Option<ActorPlace>,
    vertices_lit_at: f32,
    view_model: bool,
    mark: OverlayMark,
    unseen: bool,
}

impl Default for ActorLightCache {
    fn default() -> Self {
        Self { lit: None, vertices_lit_at: f32::MIN, view_model: false, mark: OverlayMark::Scene, unseen: false }
    }
}

#[derive(Component, Default)]
pub struct ActorLightFade {
    material: Option<Handle<ActorLitMaterial>>,
    target: Option<SkinnedLighting>,
    shown: Option<SkinnedLighting>,
    settling: bool,
    reach: Option<WeaponReach>,
}

impl ActorLit {
    pub(crate) fn new(actor: ObjectId, max_lights: usize, radius: f32, shading: Shading) -> Self {
        Self { actor, max_lights, radius, shading, baked: None, layers: Layers::default(), bounds: None }
    }

    pub fn with_layers(self, layers: Layers) -> Self {
        Self { layers, ..self }
    }

    pub fn baked_at(self, location: Vector, rotation: Rotator, glow: u8) -> Self {
        Self { baked: Some(ActorPlace { location, rotation, glow }), ..self }
    }

    pub fn is_lit(&self, cache: &ActorLightCache) -> bool {
        cache.lit.or(self.baked).is_some()
    }

    pub fn mesh_points(actor: ObjectId, positions: &[[f32; 3]], (mesh_scale, origin, rot_origin): (Vector, Vector, Rotator), scale: Vector, light: &ActorLighting) -> Option<Self> {
        if light.unlit {
            return None;
        }
        let largest = (0..3).fold(0.0f32, |m, i| m.max((scale[i] * mesh_scale[i]).abs()));
        let radius = points_sphere(positions).1 * largest;
        let to_actor = unreal_mesh_matrix(Vector::ZERO, Mat4::IDENTITY, scale, Vector::ZERO, mesh_scale, origin, rot_origin);
        let bounds = positions.iter().map(|&p| to_actor.transform_point3(Vec3::from(p))).fold(None, |held: Option<[Vec3; 2]>, p| Some(held.map_or([p, p], |[low, high]| [low.min(p), high.max(p)])));
        Some(Self { bounds, ..Self::new(actor, usize::from(light.max_lights), radius, Shading::Tint) })
    }

    pub fn static_mesh(actor: ObjectId, mesh: Arc<StaticMesh>, scale: Vector, pre_pivot: Vector) -> Self {
        let sphere = mesh_sphere(&mesh);
        // Not its `MaxLights`: retail sets every listed light and the driver takes the first 8.
        Self::new(actor, MAX_HARDWARE_LIGHTS, 0.0, Shading::Vertices { mesh, sphere, scale, pre_pivot })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ActorLighting {
    pub unlit: bool,
    pub glow: u8,
    pub max_lights: u8,
}

fn moved(old: (Vector, Rotator), new: (Vector, Rotator), rotation_counts: bool) -> bool {
    let d = [0, 1, 2].map(|i| old.0[i] - new.0[i]);
    let turned = (0..3).any(|i| (old.1[i] - new.1[i]).rem_euclid(65536).min((new.1[i] - old.1[i]).rem_euclid(65536)) > 256);
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > 16.0 || (rotation_counts && turned)
}

const VERTEX_UPDATES_PER_FRAME: usize = 64;
const VERTEX_RELIGHT_PERIOD: f32 = 1.0 / 60.0;

/// Retail snaps an actor's light at a zone crossing; ours fades in both looks.
const LIGHT_SETTLE_SECONDS: f32 = 0.3;
const REACH_SETTLE_SECONDS: f32 = 0.1;
const REACH_STEP: f32 = 0.25;

pub(crate) fn settle_step(dt: f32, seconds: f32) -> f32 {
    1.0 - (-dt / seconds).exp()
}

const SAME_LIGHT_DISTANCE: f32 = 8.0;

const LIGHT_EPSILON: f32 = 1.0 / 255.0;

fn same_light(a: &HardwareLightUniform, b: &HardwareLightUniform) -> bool {
    a.kind == b.kind && a.position.truncate().distance(b.position.truncate()) < SAME_LIGHT_DISTANCE
}

/// A lamp's light carries its number plus one in w; blending moves w, so tags are made after it.
fn tag_lamps(mut lighting: SkinnedLighting, lamps: Option<&LampClock>) -> SkinnedLighting {
    let Some(lamps) = lamps else { return lighting };
    let count = (lighting.count as usize).min(MAX_HARDWARE_LIGHTS);
    for light in &mut lighting.lights[..count] {
        if [LightKind::Point, LightKind::Spot, LightKind::Lamp].map(|kind| kind as u32).contains(&light.kind) {
            light.color.w = lamps.number(light.position.truncate()).map_or(0.0, |number| number as f32 + 1.0);
        }
    }
    lighting
}

pub fn blend_lighting(shown: &SkinnedLighting, target: &SkinnedLighting, t: f32) -> SkinnedLighting {
    let count = |lighting: &SkinnedLighting| (lighting.count as usize).min(MAX_HARDWARE_LIGHTS);
    let (old, new) = (&shown.lights[..count(shown)], &target.lights[..count(target)]);
    let mut matched = [false; MAX_HARDWARE_LIGHTS];
    let mut lights = [HardwareLightUniform::default(); MAX_HARDWARE_LIGHTS];
    let mut used = 0;
    for light in new {
        let from = match old.iter().enumerate().position(|(i, o)| !matched[i] && same_light(o, light)) {
            Some(i) => {
                matched[i] = true;
                old[i]
            }
            None => HardwareLightUniform { color: Vec4::ZERO, ..*light },
        };
        lights[used] = HardwareLightUniform {
            position: from.position.lerp(light.position, t),
            direction: from.direction.lerp(light.direction, t).normalize_or(light.direction),
            kind: light.kind,
            color: from.color.lerp(light.color, t),
            attenuation: from.attenuation.lerp(light.attenuation, t),
        };
        used += 1;
    }
    for (i, light) in old.iter().enumerate() {
        let color = light.color * (1.0 - t);
        if !matched[i] && used < MAX_HARDWARE_LIGHTS && color.abs().max_element() > LIGHT_EPSILON {
            lights[used] = HardwareLightUniform { color, ..*light };
            used += 1;
        }
    }
    let out = SkinnedLighting { ambient: shown.ambient.lerp(target.ambient, t), count: used as u32, lights };
    if looks_the_same(&out, target) { *target } else { out }
}

fn looks_the_same(a: &SkinnedLighting, b: &SkinnedLighting) -> bool {
    let close = |a: Vec4, b: Vec4| (a - b).abs().max_element() <= LIGHT_EPSILON;
    a.count == b.count
        && close(a.ambient.extend(0.0), b.ambient.extend(0.0))
        && a.lights.iter().zip(&b.lights).all(|(a, b)| {
            a.kind == b.kind && close(a.position, b.position) && close(a.direction.extend(0.0), b.direction.extend(0.0)) && close(a.color, b.color) && close(a.attenuation, b.attenuation)
        })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActorPlace {
    pub location: Vector,
    pub rotation: Rotator,
    pub glow: u8,
}

#[derive(SystemParam)]
pub(crate) struct ActorLightFrame<'w> {
    shown: Res<'w, ShownScene>,
    collision: Res<'w, LevelCollision>,
    time: Res<'w, Time>,
    facts: Res<'w, FrameFacts>,
    settings: Option<Res<'w, Settings>>,
    map_lights: Option<Res<'w, MapLights>>,
    view: Option<Res<'w, MainView>>,
    look: Option<Res<'w, OverlayLook>>,
    lamps: Option<Res<'w, LampClock>>,
}

#[derive(SystemParam)]
pub(crate) struct ActorLightAssets<'w> {
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: Res<'w, Assets<StandardMaterial>>,
    mesh_lit: Res<'w, Assets<MeshLitMaterial>>,
    lit_materials: ResMut<'w, Assets<ActorLitMaterial>>,
    animated: ResMut<'w, AnimatedMaterials>,
}

struct RelightWorld<'a> {
    environment: &'a LightEnvironment,
    level: &'a StaticCollision,
    model: &'a Model,
    origin: Vec3,
    map_lights: Option<&'a MapLights>,
    view_models: &'a mut Vec<((Vector, u8), SkinnedLighting)>,
    eye: Option<Vector>,
    level_time: f32,
    settings: Option<&'a Settings>,
    lamps: Option<&'a LampClock>,
}

struct StartingMaterial<'a> {
    standard: Option<&'a MeshMaterial3d<StandardMaterial>>,
    vertex_lit: Option<&'a MeshMaterial3d<MeshLitMaterial>>,
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(crate) fn light_actors(
    mut commands: Commands,
    frames: ActorLightFrame,
    mut assets: ActorLightAssets,
    mut models: Query<(
        Entity,
        &mut ActorLit,
        &mut ActorLightCache,
        &mut ActorLightFade,
        &ActorFrame,
        &Mesh3d,
        Option<&MeshMaterial3d<StandardMaterial>>,
        Option<&MeshMaterial3d<MeshLitMaterial>>,
        Has<CanvasDrawn>,
        Option<&RenderLayers>,
        Option<&ChildOf>,
    )>,
    canvases: Query<(), With<CanvasDrawn>>,
    cameras: Query<&Transform, With<SceneView>>,
    visibility: Query<&Visibility>,
    mut buffers: Local<LightActorBuffers>,
) {
    let (Some(environment), Some(level)) = (frames.shown.lighting.as_ref(), frames.collision.0.as_deref()) else { return };
    let modern = frames.settings.as_deref().is_some_and(Settings::modern_graphics);
    let fresh;
    let map_lights = match frames.map_lights.as_deref().filter(|map| map.is_for(environment)) {
        _ if !modern => None,
        Some(map) => Some(map),
        None => {
            fresh = MapLights::new(environment);
            Some(&fresh)
        }
    };
    let steps = FadeSteps { light: settle_step(frames.time.delta_secs(), LIGHT_SETTLE_SECONDS), reach: settle_step(frames.time.delta_secs(), REACH_SETTLE_SECONDS) };
    let now = frames.time.elapsed_secs();
    let LightActorBuffers { colors, hud_bases, view_models } = &mut *buffers;
    colors.clear();
    hud_bases.clear();
    view_models.clear();
    let origin = frames.shown.origin;
    let eye = frames
        .look
        .as_deref()
        .and_then(|look| look.0)
        .or_else(|| cameras.iter().next().copied())
        .map(|view| p2_bevy_assets::scene_to_unreal(view.translation, origin));
    let mut world = RelightWorld { environment, level, model: &level.model, origin, map_lights, view_models, eye, level_time: frames.facts.level_time, settings: frames.settings.as_deref(), lamps: frames.lamps.as_deref() };
    let canvas_below = frames.view.as_deref().map_or([false; OVERLAY_LAYERS.len()], |view| view.canvas_below);
    if !canvases.is_empty() {
        hud_bases.extend(
            models
                .iter()
                .filter(|(_, lit, _, _, _, _, _, _, canvas, ..)| *canvas && matches!(lit.shading, Shading::Tint))
                .map(|(_, lit, _, _, own, ..)| (lit.actor, (own.place, (lit.radius, lit.max_lights, lit.bounds)))),
        );
    }
    let hidden = |entity: Entity| visibility.get(entity).is_ok_and(|shown| *shown == Visibility::Hidden);
    for (entity, mut lit, mut cache, mut fade, own, mesh, standard, vertex_lit, canvas, layers, parent) in &mut models {
        let mark = overlay_mark(layers, canvas_below);
        let overlay = mark != OverlayMark::Scene;
        let base = (!canvas && overlay)
            .then_some(own.base)
            .flatten()
            .and_then(|base| hud_bases.get(&base).copied());
        let Some(frame) = base.map_or(own.place, |(place, _)| place) else { continue };
        if let Some((_, sphere)) = base {
            attach_to_hud_base(&mut lit, &mut cache, mesh, sphere, &mut assets.meshes);
        }
        let vertices = matches!(lit.shading, Shading::Vertices { .. });
        let glowing = frame.glow == 255;
        let last = cache.lit.or(lit.baked.filter(|_| !(vertices && glowing)));
        if modern && !overlay && !cache.view_model && !glowing && last.is_some_and(|at| at.glow == frame.glow) && (vertices || fade.material.is_some()) {
            continue;
        }
        // Retail lights an actor only when it draws it; one shown again takes its light at once, unfaded.
        if !overlay && !canvas && last.is_some() && (vertices || fade.material.is_some()) && (hidden(entity) || parent.is_some_and(|parent| hidden(parent.parent()))) {
            cache.unseen = true;
            continue;
        }
        let steps = if cache.unseen {
            cache.unseen = false;
            FadeSteps::SNAP
        } else {
            steps
        };
        let pulsing = glowing && !vertices;
        let view_model = modern && overlay;
        let unmoved = !pulsing
            && cache.view_model == view_model
            && cache.mark == mark
            && last.is_some_and(|at| !moved((at.location, at.rotation), (frame.location, frame.rotation), vertices) && at.glow == frame.glow);
        let still = unmoved && !colors.contains_key(&lit.actor);
        if still && !fade.settling {
            continue;
        }
        if vertices {
            if last.is_some() && !colors.contains_key(&lit.actor) && now - cache.vertices_lit_at < VERTEX_RELIGHT_PERIOD {
                continue;
            }
            cache.vertices_lit_at = now;
            if !relight_vertices(&lit, frame, &mesh.0, &world, colors, &mut assets.meshes) {
                continue;
            }
        } else if let Some(handle) = relight_tint(&lit, &mut fade, still, mark, frame, steps, &mut world, &mut assets, StartingMaterial { standard, vertex_lit }) {
            commands
                .entity(entity)
                .remove::<(MeshMaterial3d<StandardMaterial>, MeshMaterial3d<MeshLitMaterial>)>()
                .insert(MeshMaterial3d(handle));
        }
        cache.lit = Some(frame);
        cache.view_model = view_model;
        cache.mark = mark;
    }
}

#[derive(Default)]
pub(crate) struct LightActorBuffers {
    colors: FxHashMap<ObjectId, VertexColors>,
    hud_bases: FxHashMap<ObjectId, (Option<ActorPlace>, (f32, usize, Option<[Vec3; 2]>))>,
    view_models: Vec<((Vector, u8), SkinnedLighting)>,
}

fn attach_to_hud_base(lit: &mut ActorLit, cache: &mut ActorLightCache, mesh: &Mesh3d, (radius, max_lights, bounds): (f32, usize, Option<[Vec3; 2]>), meshes: &mut Assets<Mesh>) {
    if matches!(lit.shading, Shading::Vertices { .. }) {
        if let Some(mut source) = meshes.get_mut(&mesh.0) {
            let count = source.count_vertices();
            source.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; count]);
        }
        lit.shading = Shading::Tint;
        (lit.baked, cache.lit) = (None, None);
    }
    lit.radius = radius;
    lit.max_lights = max_lights;
    lit.bounds = bounds;
}

struct VertexColors {
    color: Vec<[f32; 4]>,
    zone_tint: Option<Vec<[f32; 4]>>,
}

fn relight_vertices(lit: &ActorLit, frame: ActorPlace, target: &Handle<Mesh>, world: &RelightWorld, colors: &mut FxHashMap<ObjectId, VertexColors>, meshes: &mut Assets<Mesh>) -> bool {
    let Shading::Vertices { mesh: source, sphere, scale, pre_pivot } = &lit.shading else { return true };
    if !colors.contains_key(&lit.actor) {
        if colors.len() >= VERTEX_UPDATES_PER_FRAME {
            return false;
        }
        let placement = MeshPlacement { location: frame.location, rotation: frame.rotation, scale: (*scale), pre_pivot: (*pre_pivot) };
        let zone = p2_collision::point_zone(world.model, frame.location);
        let vertices = if frame.glow == 255 {
            glow_vertices(&world.environment.mesh_light(world.model, source, *sphere, None, &placement, LightPick::PLAIN), world.environment.zone_ambient(zone))
        } else {
            let lighting = MeshLighting { placement, zone, glow: frame.glow, special_lit: false, baked: false };
            VertexColors { color: lighting_colors(&world.environment.mesh_colors(world.model, source, *sphere, None, &lighting, world.level_time)), zone_tint: None }
        };
        colors.insert(lit.actor, vertices);
    }
    if let (Some(colors), Some(mut mesh)) = (colors.get(&lit.actor), meshes.get_mut(target)) {
        p2_host::frame_times::mesh_written(p2_host::frame_times::MeshWrite::ActorLight);
        set_vertex_colors(&mut mesh, &lit.layers.vertex_colors(&colors.color, source));
        match &colors.zone_tint {
            Some(zone_tint) => mesh.insert_attribute(ATTRIBUTE_ZONE_TINT, zone_tint.clone()),
            None => {
                mesh.remove_attribute(ATTRIBUTE_ZONE_TINT);
            }
        }
    }
    true
}

#[expect(clippy::too_many_arguments, reason = "the parts of one actor's light state and of the frame")]
fn relight_tint(lit: &ActorLit, fade: &mut ActorLightFade, still: bool, mark: OverlayMark, frame: ActorPlace, steps: FadeSteps, world: &mut RelightWorld, assets: &mut ActorLightAssets, start: StartingMaterial) -> Option<Handle<ActorLitMaterial>> {
    let view_model = world.map_lights.filter(|_| mark != OverlayMark::Scene);
    let lit_glow = shown_glow(frame.glow, world.level_time, world.settings);
    let target = match (fade.target, view_model) {
        (Some(target), _) if still => target,
        (_, Some(map)) => {
            let key = (frame.location, frame.glow);
            match world.view_models.iter().find(|(at, _)| *at == key) {
                Some(&(_, lighting)) => lighting,
                None => {
                    let lighting = view_model_lighting(world.environment, map, world.level, world.origin, frame.location, lit_glow);
                    world.view_models.push((key, lighting));
                    lighting
                }
            }
        }
        _ => world.environment.skinned_lighting(world.model, frame.location, lit.radius, lit_glow, lit.max_lights, world.origin),
    };
    let target = tag_lamps(target, world.lamps);
    fade.target = Some(target);
    let (reach, glow, reach_arrived) = match view_model {
        Some(_) if mark == OverlayMark::WorldLit => {
            let points = weapon_points(lit.bounds, frame.location, frame.rotation, lit.radius);
            let eye = world.eye.unwrap_or(frame.location);
            let target = weapon_reach(world.level, eye, &points);
            let farthest = points.iter().map(|&point| (point - eye).size()).fold(0.0, f32::max) + 1.0;
            let (eased, arrived) = ease_reach(fade.reach.unwrap_or(target), target, farthest, steps.reach);
            fade.reach = Some(eased);
            (eased, lit_glow.max(0.0), arrived)
        }
        _ => {
            fade.reach = None;
            let modern_pulse = frame.glow == 255 && world.map_lights.is_some();
            (WeaponReach::default(), if modern_pulse { lit_glow.max(0.0) } else { 0.0 }, true)
        }
    };
    let marks = (mark as u32, reach_step(reach.reach), reach_step(reach.free), glow);
    let Some(handle) = fade.material.as_ref() else {
        let vertex_lit = start.vertex_lit.and_then(|m| assets.mesh_lit.get(&m.0));
        let base = start.standard.and_then(|s| assets.materials.get(&s.0)).or_else(|| vertex_lit.map(|m| &m.base));
        let base = lit.layers.lit(base.cloned().unwrap_or_default());
        let (overlay, reach, free, glow) = marks;
        let handle = assets.lit_materials.add(ActorLitMaterial { base, extension: HardwareLighting { overlay, reach, free, glow, ..HardwareLighting::new(target, &lit.layers) } });
        let started = start.standard.map(|s| MaterialId::Standard(s.0.id())).or_else(|| start.vertex_lit.map(|m| MaterialId::MeshLit(m.0.id())));
        if let Some(started) = started {
            assets.animated.alias(started, MaterialId::ActorLit(handle.id()));
        }
        fade.material = Some(handle.clone());
        return Some(handle);
    };
    let drawn = assets.lit_materials.get(handle).map(|m| (&m.extension.lighting, (m.extension.overlay, m.extension.reach, m.extension.free, m.extension.glow)));
    let stepped = fade_step(drawn.map(|(lighting, _)| lighting), fade.shown.as_ref(), &target, steps.light, |lighting| tag_lamps(lighting, world.lamps));
    fade.shown = Some(stepped.shown);
    if (stepped.write || drawn.is_some_and(|(_, drawn)| drawn != marks)) && let Some(mut material) = assets.lit_materials.get_mut(handle) {
        material.extension.lighting = stepped.shown;
        (material.extension.overlay, material.extension.reach, material.extension.free, material.extension.glow) = marks;
    }
    fade.settling = !stepped.arrived || !reach_arrived;
    None
}

#[derive(Clone, Copy)]
struct FadeSteps {
    light: f32,
    reach: f32,
}

impl FadeSteps {
    const SNAP: Self = Self { light: 1.0, reach: 1.0 };
}

fn reach_step(units: f32) -> f32 {
    (units / REACH_STEP).round() * REACH_STEP
}

#[derive(Debug, PartialEq)]
struct LightFade {
    shown: SkinnedLighting,
    arrived: bool,
    write: bool,
}

fn fade_step(drawn: Option<&SkinnedLighting>, shown: Option<&SkinnedLighting>, target: &SkinnedLighting, step: f32, tag: impl Fn(SkinnedLighting) -> SkinnedLighting) -> LightFade {
    let lighting = tag(shown.or(drawn).map_or(*target, |shown| blend_lighting(shown, target, step)));
    let arrived = lighting == *target;
    let write = drawn.is_some_and(|drawn| if arrived { *drawn != lighting } else { !looks_the_same(drawn, &lighting) });
    LightFade { shown: lighting, arrived, write }
}

pub(crate) fn keep_for_relighting(mesh: &mut Mesh) {
    mesh.asset_usage = RenderAssetUsages::all();
}

pub fn keep_sections_for_relighting(meshes: &mut Assets<Mesh>, sections: &[SectionView]) {
    for section in sections {
        if let Some(mut mesh) = meshes.get_mut(&section.mesh) {
            keep_for_relighting(&mut mesh);
        }
    }
}

pub fn relit_sections(meshes: &mut Assets<Mesh>, sections: &[SectionView]) -> Vec<SectionView> {
    let mut sections = sections.to_vec();
    for section in &mut sections {
        if let Some(copy) = meshes.get(&section.mesh).cloned() {
            section.mesh = meshes.add(copy);
        }
    }
    sections
}

#[cfg(test)]
mod tests;
