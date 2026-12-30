use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::primitives::Aabb;
use bevy::image::{Image, ImageSampler};
use bevy::math::{Mat4, Vec3, Vec3A, Vec4};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::render::storage::ShaderBuffer;
use bevy::shape::Aabb3d;
use bevy::transform::components::Transform;
use p2_bevy_assets::to_bevy;
use p2_math::Vector;
use p2_particles::SpriteParticle;
use p2_render_cpu::{LightEffect, MeshLight};

use super::bounds::occlusion_aabb;
use super::{ActorDraw, EmitterMesh, MeshWrites};
use crate::effects::particle_frame::{DrawnActor, DrawnEmitter};
use bevy::mesh::MeshTag;
use crate::effects::particle_material::RECORD_WORDS;

#[derive(Clone, Copy, Debug)]
pub(crate) struct SpriteGrid {
    pub(crate) quads: u32,
    pub(crate) first: Option<u32>,
}

pub(crate) const MIN_QUADS: u32 = 16;

const UNLIT: Vec3 = Vec3::NEG_ONE;

#[derive(bevy::ecs::prelude::Resource, Default)]
pub struct ParticleProjectors {
    pub list: Vec<ParticleProjector>,
    pub(crate) textures: Option<Handle<Image>>,
    layers: Vec<String>,
    pixels: Vec<u8>,
}

pub struct ParticleProjector {
    pub tag: p2_handoff::NameId,
    pub bounds: [Vector; 2],
    pub decal: bevy::ecs::entity::Entity,
    pub record: [u32; RECORD_WORDS],
}

const LAYER_SIDE: u32 = 256;

impl ParticleProjectors {
    pub fn layer(&mut self, images: &mut Assets<Image>, path: &str, picture: impl FnOnce() -> Option<(u32, u32, Vec<[u8; 4]>)>) -> Option<u32> {
        if let Some(at) = self.layers.iter().position(|held| held == path) {
            return u32::try_from(at).ok();
        }
        let (width, height, rgba) = picture()?;
        let (side, width, height) = (LAYER_SIDE as usize, width.max(1) as usize, height.max(1) as usize);
        self.pixels.extend((0..side * side).flat_map(|i| rgba.get(i / side * height / side * width + i % side * width / side).copied().unwrap_or_default()));
        self.layers.push(path.to_owned());
        let layers = u32::try_from(self.layers.len()).ok()?;
        let size = Extent3d { width: LAYER_SIDE, height: LAYER_SIDE, depth_or_array_layers: layers };
        let mut image = Image::new(size, TextureDimension::D2, self.pixels.clone(), TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD);
        image.texture_view_descriptor = Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..Default::default() });
        image.sampler = ImageSampler::linear();
        self.textures = Some(images.add(image));
        Some(layers - 1)
    }
}

pub fn projector_record(rows: [[f32; 4]; 3], origin: Vec3, blending: u32, projected: bool, layer: u32) -> [u32; RECORD_WORDS] {
    let [u, v, depth] = rows.map(Vec4::from_array);
    let from_world = Mat4::from_cols(u, v, depth, Vec4::W).transpose() * p2_bevy_assets::AXIS_SWAP * Mat4::from_translation(-origin);
    let mut record = [0; RECORD_WORDS];
    for (row, words) in record.as_chunks_mut::<4>().0.iter_mut().take(3).enumerate() {
        *words = from_world.row(row).to_array().map(f32::to_bits);
    }
    record[16..19].copy_from_slice(&[blending, u32::from(projected), layer]);
    record
}

const PROJECTOR_WORD: usize = 11;

fn pack_projectors(picked: impl IntoIterator<Item = usize>) -> u32 {
    picked
        .into_iter()
        .take(p2_handoff::projector::PARTICLE_PROJECTORS)
        .enumerate()
        .fold(0, |word, (slot, index)| word | (u32::try_from(index + 1).ok().filter(|&n| n <= 0xff).unwrap_or(0) << (8 * slot)))
}

fn picked_projectors(projectors: &[ParticleProjector], slot: &DrawnActor, drawn: Option<(Vec3, Vec3)>) -> u32 {
    let (Some(location), Some((min, max))) = (slot.place.filter(|_| !projectors.is_empty()), drawn) else { return 0 };
    let extent = Vector::from(p2_bevy_assets::AXIS_SWAP.transform_vector3((max - min) / 2.0).to_array());
    let candidates = projectors.iter().enumerate().map(|(index, projector)| (index, projector.tag, projector.bounds));
    pack_projectors(p2_handoff::projector::particle_projectors(location, extent, slot.tag, candidates))
}

pub(super) fn write_sprite_records(writes: &mut MeshWrites, actor: &mut ActorDraw, slot: &DrawnActor, drawn: Option<(Vec3, Vec3)>, projectors: &[ParticleProjector]) {
    let grid_at = drawn.map_or(Vec3::ZERO, |(min, max)| (min + max) / 2.0);
    let [light, lamps_alone] = actor.light.header().unwrap_or([if writes.lit { UNLIT } else { Vec3::ZERO }, Vec3::ZERO]);
    let lamps = if slot.overlay.is_some() { UNLIT } else { light };
    let seed = slot.puddle_seed.filter(|_| writes.liquid_flow).unwrap_or(0) & SEED_BITS;
    let accepts = actor.emitters.iter().filter_map(|draw| draw.mesh.as_ref()).any(|mesh| mesh.look.accepts_projectors);
    let projected = if accepts { picked_projectors(projectors, slot, drawn) } else { 0 };
    for (draw, DrawnEmitter { sprites, .. }) in actor.emitters.iter_mut().zip(&slot.emitters) {
        let (Some(EmitterMesh { entity, shown: true, look, .. }), Some(grid)) = (&draw.mesh, &mut draw.grid) else { continue };
        let first = u32::try_from(writes.records.len()).unwrap_or(u32::MAX);
        let mut header = header_record(sprites.len(), lamps, lamps_alone);
        if look.accepts_projectors {
            header[PROJECTOR_WORD] = projected;
        }
        writes.records.push(header);
        let sprites_at = writes.records.len();
        writes.records.extend(sprites.iter().map(|sprite| sprite_record(sprite, grid_at)));
        if seed != 0 {
            writes.records[sprites_at..].iter_mut().for_each(|record| record[11] = seed);
        }
        if grid.first != Some(first) {
            grid.first = Some(first);
            writes.commands.entity(*entity).insert(MeshTag::new(first));
        }
    }
}

const SEED_BITS: u32 = 0x3ff;

pub(crate) fn sprite_box(sprite: &SpriteParticle) -> (Vec3, Vec3) {
    let (at, reach) = (Vec3::from(to_bevy(sprite.location)), Vec3::from(to_bevy(sprite.up)).abs() + Vec3::from(to_bevy(sprite.right)).abs());
    (at - reach, at + reach)
}

pub(crate) fn sprite_grid(quads: u32) -> Mesh {
    let positions: Vec<[f32; 3]> = (0..quads).flat_map(|quad| (0..4).map(move |corner| [quad as f32, corner as f32, 0.0])).collect();
    let indices = (0..quads).flat_map(|quad| [0, 1, 2, 0, 2, 3].map(|i| quad * 4 + i)).collect();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_indices(Indices::U32(indices));
    mesh.final_aabb = Some(Aabb3d { min: Vec3A::ZERO, max: Vec3A::ZERO });
    mesh
}

pub(crate) fn grid_place(min: Vec3, max: Vec3) -> (Transform, Aabb) {
    let centre = (min + max) / 2.0;
    (Transform::from_translation(centre), occlusion_aabb(min - centre, max - centre))
}

pub(crate) fn grid_capacity(current: u32, count: usize) -> u32 {
    let count = u32::try_from(count).unwrap_or(u32::MAX);
    if count <= current { current } else { count.next_power_of_two().max(MIN_QUADS) }
}

pub(crate) fn sprite_record(sprite: &SpriteParticle, grid_at: Vec3) -> [u32; RECORD_WORDS] {
    let [r, g, b, a] = sprite.color;
    let (next, alpha) = sprite.blend.unwrap_or((sprite.uv, a));
    let mut record = [0; RECORD_WORDS];
    let floats = |v: Vector| to_bevy(v).map(f32::to_bits);
    record[0..3].copy_from_slice(&(Vec3::from(to_bevy(sprite.location)) - grid_at).to_array().map(f32::to_bits));
    record[3] = u32::from_le_bytes([r, g, b, alpha]);
    record[4..7].copy_from_slice(&floats(sprite.up));
    record[8..11].copy_from_slice(&floats(sprite.right));
    record[12..16].copy_from_slice(&sprite.uv.map(f32::to_bits));
    record[16..20].copy_from_slice(&next.map(f32::to_bits));
    record
}

pub(crate) fn emitter_light(zone_ambient: Vec3, lamps: Vec3) -> Vec3 {
    zone_ambient + lamps_shown(lamps)
}

pub(crate) fn lamps_shown(lamps: Vec3) -> Vec3 {
    lamps.max(Vec3::ZERO).powf(1.0 / 2.2)
}

pub(crate) fn glow_at<'a>(lights: impl IntoIterator<Item = &'a MeshLight>, location: Vector, level_brightness: f32) -> Vec3 {
    let points = lights.into_iter().filter(|light| light.dynamic && !matches!(light.effect, LightEffect::Sunlight | LightEffect::Spotlight | LightEffect::StaticSpot));
    points
        .map(|light| {
            let a = ((light.location - location).size() / light.world_radius()).min(1.0);
            Vec3::from(light.color(level_brightness)) * (0.5 * (2.0 * a * a * a - 3.0 * a * a + 1.0))
        })
        .sum()
}

pub(crate) fn header_record(count: usize, light: Vec3, lamps: Vec3) -> [u32; RECORD_WORDS] {
    let mut record = [0; RECORD_WORDS];
    record[0..3].copy_from_slice(&light.to_array().map(f32::to_bits));
    record[4..7].copy_from_slice(&lamps.to_array().map(f32::to_bits));
    record[7] = u32::try_from(count).unwrap_or(u32::MAX);
    record
}

pub(crate) fn reserve_records<T>(buffers: &mut Assets<ShaderBuffer>, handle: &Handle<ShaderBuffer>, records: &[T]) {
    let Some(buffer) = buffers.get(handle.id()) else { return };
    let stride = size_of::<T>() as u64;
    let available = buffer.buffer_size() / stride;
    if records.len() as u64 > available && let Some(mut buffer) = buffers.get_mut(handle.id()) {
        buffer.resize_buffer(u64::from(grid_capacity(0, records.len())) * stride);
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/effects/particle_draw/sprites.rs"]
mod tests;

#[cfg(test)]
include!("../../../../p2-tests/unit/p2-render/effects/particle_draw/sprites/support.rs");
