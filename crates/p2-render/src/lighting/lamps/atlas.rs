use std::num::NonZero;
use std::ops::Range;
use std::sync::Arc;

use bevy::asset::{AssetId, Assets, Handle, RenderAssetUsages};
use bevy::ecs::prelude::{Local, Query, Res, ResMut, Resource, With, Without};
use bevy::image::Image;
use bevy::math::{UVec2, UVec4, Vec3, Vec4};
use bevy::mesh::VertexBufferLayout;
use bevy::render::diagnostic::{DiagnosticsRecorder, RecordDiagnostics};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer_sized};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferBinding, BufferId, BufferInitDescriptor, BufferUsages, CachedRenderPipelineId,
    CommandEncoder, Extent3d, IndexFormat, LoadOp, Operations, Origin3d, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline,
    SamplerBindingType, ShaderStages, StoreOp, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    VertexAttribute, VertexFormat, VertexStepMode,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::GpuImage;
use bevy::render::view::ExtractedView;
use bevy::shader::Shader;
use p2_assets::{Terrain, fan_triangles, poly_flags};
use p2_math::{Bounds, Vector};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use super::{LAMP_SHADOW_SPAN, LampAtlas, LampBrightness};
use super::book::{BookHeader, LampRecord, LampState, states_bytes};
use super::cells::BOOK_WIDTH;
use super::pages::{PAGE_TEXELS, pixel_band};
use super::faces::{DETAIL_UNIT, FaceSlot, atlas_height};
use super::mover_pass::{NEAREST, pipeline, view_rows};
use crate::gpu::stage_encoder::{Prepared, StageEncoder};
use crate::world::level_collision::{MaskedCaster, StaticCollision};
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

pub(super) const FILE: &str = "lamp_atlas.wesl";
pub(super) const ATLAS_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "lamp atlas";
const FACE_UNIFORM: Option<NonZero<u64>> = NonZero::new(96);
const IDENTITY_CROP: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

/// `lamp_visibility.wesl` reads a tile's corner in 8 bits an axis.
pub(super) const ATLAS_UNITS: u32 = 128;
const ATLAS_ROWS: u32 = ATLAS_UNITS * 3 / 4;
const TOP_LEVEL: u32 = 3;
const UNMAPPED_LEVEL: u32 = 7;

pub(super) const UNMAPPED: u32 = UNMAPPED_LEVEL << 16;

pub(super) const NEAR: f32 = 8.0;
pub(super) const GUARD_TEXELS: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Tile {
    x: u32,
    y: u32,
    level: u32,
}

impl Tile {
    fn size(self, unit: u32) -> u32 {
        unit << self.level
    }

    fn packed(self) -> u32 {
        self.x | (self.y << 8) | (self.level << 16)
    }
}

pub(super) fn wanted_level(radius: f32) -> u32 {
    if radius <= 256.0 {
        1
    } else if radius <= 1024.0 {
        2
    } else {
        TOP_LEVEL
    }
}

fn shelves(levels: &[u32]) -> Vec<Option<Tile>> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(levels[index]));
    let mut tiles = vec![None; levels.len()];
    let (mut x, mut y, mut shelf) = (0, 0, 0);
    for index in order {
        let level = levels[index];
        let (width, height) = (3 << level, 2 << level);
        if x + width > ATLAS_UNITS {
            x = 0;
            y += shelf;
            shelf = 0;
        }
        if y + height > ATLAS_ROWS {
            continue;
        }
        tiles[index] = Some(Tile { x, y, level });
        x += width;
        shelf = shelf.max(height);
    }
    tiles
}

fn pack(radii: &[f32]) -> Vec<Option<Tile>> {
    let mut tiles = Vec::new();
    for shrink in 0..=TOP_LEVEL {
        let levels: Vec<u32> = radii.iter().map(|&radius| wanted_level(radius).saturating_sub(shrink)).collect();
        tiles = shelves(&levels);
        if tiles.iter().all(Option::is_some) {
            break;
        }
    }
    tiles
}


pub(crate) fn terrain_triangles(terrain: &Terrain) -> impl Iterator<Item = [[f32; 3]; 3]> + '_ {
    let (width, height) = (terrain.width, terrain.height);
    let ready = terrain.vertices.len() == width * height;
    (0..height.saturating_sub(1)).filter(move |_| ready).flat_map(move |y| {
        (0..width.saturating_sub(1)).flat_map(move |x| {
            let at = |x: usize, y: usize| terrain.vertices[y * width + x];
            [[at(x, y), at(x + 1, y), at(x + 1, y + 1)], [at(x, y), at(x + 1, y + 1), at(x, y + 1)]]
        })
    })
}

fn point_bounds<const N: usize>(points: impl IntoIterator<Item = [f32; N]>) -> Bounds {
    Bounds::from_points(points.into_iter().map(|p| Vector::new(p[0], p[1], p[2])))
}

fn box_near_sphere(Bounds { min, max }: Bounds, center: [f32; 3], radius: f32) -> bool {
    let gap: f32 = (0..3).map(|axis| (min[axis] - center[axis]).max(center[axis] - max[axis]).max(0.0).powi(2)).sum();
    gap <= radius * radius
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct LampDraw {
    position: [f32; 3],
    radius: f32,
    first: u32,
    count: u32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct MaskedRange {
    lamp: usize,
    group: usize,
    first: u32,
    count: u32,
}

/// A lamp's static casters: its draw (which picks its masked ranges), place, reach and solid index range.
pub(super) struct LampCasters {
    pub(super) draw: usize,
    pub(super) position: [f32; 3],
    pub(super) radius: f32,
    pub(super) solid: Range<u32>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct LampBake {
    #[serde(skip)]
    pub(super) vertices: Vec<[f32; 3]>,
    #[serde(with = "whole_triangles")]
    indices: Vec<u32>,
    draws: Vec<LampDraw>,
    draw_index: Vec<Option<usize>>,
    tiles: Vec<Option<Tile>>,
    #[serde(skip)]
    masked_vertices: Vec<[f32; 6]>,
    #[serde(skip)]
    masked_indices: Vec<u32>,
    masked_ranges: Vec<MaskedRange>,
    #[serde(with = "differences")]
    masked_triangles: Vec<u32>,
    #[serde(skip)]
    masked_images: Vec<Handle<Image>>,
    #[serde(skip)]
    header: Option<BookHeader>,
    #[serde(skip)]
    places: Vec<(Vec3, f32)>,
    #[serde(skip)]
    cells: Vec<u32>,
    /// For each lamp, the lamp whose pages hold its shadow.
    #[serde(skip)]
    owners: Vec<u32>,
    /// The lamps whose shadow another lamp's pages hold, with that lamp: (owner, lamp).
    #[serde(skip)]
    joined: Vec<(u32, u32)>,
}

impl LampBake {
    pub(super) fn restore(&mut self, triangles: &[[[f32; 3]; 3]], masked: &[MaskedCaster]) {
        self.vertices = triangles.as_flattened().to_vec();
        self.masked_images = masked.iter().map(|caster| caster.image.clone()).collect();
        let mut taken = self.masked_triangles.iter();
        self.masked_vertices.clear();
        for range in &self.masked_ranges {
            let Some(caster) = masked.get(range.group) else { continue };
            for &triangle in taken.by_ref().take(range.count as usize / 3) {
                let corners = caster.triangles.get(triangle as usize).into_iter().flatten();
                self.masked_vertices.extend(corners.map(|&[x, y, z, u, v]| [x, y, z, u, v, caster.cutoff]));
            }
        }
        self.masked_indices = (0..self.masked_vertices.len() as u32).collect();
    }

    pub(super) fn keep_book(&mut self, header: BookHeader, records: &[LampRecord], cells: &[u32]) {
        self.header = Some(header);
        self.places = records.iter().map(|record| (record.position, record.radius)).collect();
        self.cells = cells.to_vec();
        self.owners = records.iter().map(|record| record.shadow_owner).collect();
        self.joined = (0u32..).zip(&self.owners).filter(|&(lamp, &owner)| owner != lamp).map(|(lamp, &owner)| (owner, lamp)).collect();
    }

    pub(super) fn shadow_owner(&self, lamp: u32) -> u32 {
        self.owners.get(lamp as usize).copied().unwrap_or(lamp)
    }

    /// Whether any lamp whose shadow `owner`'s pages hold lights a point of the box.
    pub(super) fn casts_from(&self, owner: u32, low: Vec3, high: Vec3) -> bool {
        self.lights(owner, low, high) || self.joined.iter().any(|&(held_by, lamp)| held_by == owner && self.lights(lamp, low, high))
    }

    /// Whether a lamp cell the box reaches lists the lamp. A lamp none of them lists gives no light to any point of
    /// the box, so nothing in the box casts a shadow from it.
    pub(super) fn lights(&self, lamp: u32, low: Vec3, high: Vec3) -> bool {
        let Some(header) = self.header.as_ref().filter(|_| !self.cells.is_empty()) else { return true };
        let sides = header.grid_sides;
        let cell = |at: Vec3| ((at - header.grid_origin) / header.cell).floor();
        let (first, last) = (cell(low).max(Vec3::ZERO), cell(high).min(sides.as_vec3() - 1.0));
        if first.cmpgt(last).any() {
            return false;
        }
        let (first, last) = (first.as_uvec3(), last.as_uvec3());
        let lists = |x: u32, y: u32, z: u32| {
            let at = 2 * ((z * sides.y + y) * sides.x + x) as usize;
            let (Some(&start), Some(&count)) = (self.cells.get(at), self.cells.get(at + 1)) else { return false };
            let Some(start) = start.checked_sub(header.cells_start) else { return false };
            self.cells.get(start as usize..(start + count) as usize).is_some_and(|lamps| lamps.contains(&lamp))
        };
        (first.z..=last.z).any(|z| (first.y..=last.y).any(|y| (first.x..=last.x).any(|x| lists(x, y, z))))
    }

    pub(super) fn ready_header(&self) -> Option<BookHeader> {
        self.header.as_ref().map(|header| BookHeader { cached_ready: 1, ..*header })
    }

    pub(super) fn tile_bits(&self, lamp: usize) -> u32 {
        self.tiles.get(lamp).copied().flatten().map_or(UNMAPPED, Tile::packed)
    }

    pub(super) fn atlas_height(&self, side: u32) -> u32 {
        atlas_height(side, self.tile_texels(side))
    }

    /// The plain faces' rows alone, whole pool slots, for an atlas whose pool replaces the detail squares.
    pub(super) fn plain_height(&self, side: u32) -> u32 {
        self.tile_texels(side).next_multiple_of(PAGE_TEXELS)
    }

    fn tile_texels(&self, side: u32) -> u32 {
        self.tiles.iter().flatten().map(|tile| tile.y + (2 << tile.level)).max().unwrap_or(0) * (side / ATLAS_UNITS)
    }

    pub(super) fn plain_face(&self, lamp: usize, unit: u32) -> Option<u32> {
        Some(self.tiles.get(lamp)?.as_ref()?.size(unit))
    }

    pub(super) fn casters(&self, lamp: u32) -> Option<LampCasters> {
        let draw = self.draw_index.get(lamp as usize).copied().flatten()?;
        let LampDraw { position, radius, first, count, .. } = self.draws[draw];
        Some(LampCasters { draw, position, radius, solid: first..first + count })
    }

    fn lamps_using(&self, groups: impl Fn(usize) -> bool) -> Vec<u32> {
        let uses = |draw: usize| self.masked_ranges.iter().any(|range| range.lamp == draw && groups(range.group));
        (0u32..).zip(&self.draw_index).filter(|&(_, draw)| draw.is_some_and(uses)).map(|(lamp, _)| lamp).collect()
    }

    pub(super) fn drawn(&self, unit: u32) -> impl Iterator<Item = Option<(u32, &[u32])>> {
        self.plain().map(move |plain| plain.map(|(_, draw, tile)| (tile.size(unit), &self.indices[draw.first as usize..(draw.first + draw.count) as usize])))
    }

    /// For each lamp, its draw's index, the draw and the tile when it has a plain tile.
    fn plain(&self) -> impl Iterator<Item = Option<(usize, &LampDraw, Tile)>> {
        self.tiles.iter().zip(&self.draw_index).map(|(&tile, &draw)| Some((draw?, &self.draws[draw?], tile?)))
    }
}

mod differences {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(values: &[u32], serializer: S) -> Result<S::Ok, S::Error> {
        let mut last = 0;
        serializer.collect_seq(values.iter().map(|&value| {
            let step = i64::from(value) - last;
            last = i64::from(value);
            step
        }))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u32>, D::Error> {
        let mut last = 0i64;
        Vec::<i64>::deserialize(deserializer)?
            .into_iter()
            .map(|step| {
                last += step;
                u32::try_from(last).map_err(D::Error::custom)
            })
            .collect()
    }
}

mod whole_triangles {
    use serde::ser::Error as _;
    use serde::{Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(indices: &[u32], serializer: S) -> Result<S::Ok, S::Error> {
        let triangles = indices
            .chunks(3)
            .map(|corners| match *corners {
                [a, b, c] if a % 3 == 0 && b == a + 1 && c == a + 2 => Ok(a / 3),
                _ => Err(S::Error::custom("lamp indices that are not whole triangles")),
            })
            .collect::<Result<Vec<u32>, _>>()?;
        super::differences::serialize(&triangles, serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u32>, D::Error> {
        Ok(super::differences::deserialize(deserializer)?.into_iter().flat_map(|triangle| [3 * triangle, 3 * triangle + 1, 3 * triangle + 2]).collect())
    }
}

/// `owners`: each lamp's shadow owner, all lamps their own when empty. Every owner gets its casters for the page pool,
/// tile or not; another lamp only for its plain tile.
pub(super) fn lamp_bake(triangles: &[[[f32; 3]; 3]], masked: &[MaskedCaster], lamps: &[([f32; 3], f32)], owners: &[u32]) -> LampBake {
    let radii: Vec<f32> = lamps.iter().map(|&(_, radius)| radius).collect();
    let tiles = pack(&radii);
    let tree = p2_collision::TriangleTree::new(triangles);
    let caster_bounds: Vec<_> = masked.iter().map(|caster| point_bounds(caster.triangles.iter().flatten().copied())).collect();
    let near = super::on_threads(lamps.len(), |lamp| {
        let (position, radius) = lamps[lamp];
        if tiles[lamp].is_none() && owners.get(lamp).is_some_and(|&owner| owner as usize != lamp) {
            return None;
        }
        let mut found = Vec::new();
        tree.any(position.map(|c| c - radius).into(), position.map(|c| c + radius).into(), |index| {
            if box_near_sphere(point_bounds(triangles[index]), position, radius) {
                found.push(index as u32);
            }
            false
        });
        found.sort_unstable();
        let own: Vec<u32> = found.into_iter().flat_map(|index| [0, 1, 2].map(|corner| index * 3 + corner)).collect();
        let groups: Vec<(usize, Vec<u32>)> = masked
            .iter()
            .zip(&caster_bounds)
            .enumerate()
            .filter(|(_, (_, reach))| box_near_sphere(**reach, position, radius))
            .map(|(group, (caster, _))| {
                let near = caster.triangles.iter().enumerate().filter(|(_, triangle)| box_near_sphere(point_bounds(triangle.iter().copied()), position, radius));
                (group, near.map(|(index, _)| index as u32).collect::<Vec<_>>())
            })
            .filter(|(_, near)| !near.is_empty())
            .collect();
        Some((own, groups))
    });
    let mut indices = Vec::new();
    let mut draws = Vec::new();
    let (mut masked_triangles, mut masked_ranges) = (Vec::new(), Vec::new());
    let mut draw_index = Vec::with_capacity(lamps.len());
    for (&(position, radius), near) in lamps.iter().zip(near) {
        draw_index.push(near.is_some().then_some(draws.len()));
        let Some((own, groups)) = near else { continue };
        let lamp = draws.len();
        draws.push(LampDraw { position, radius, first: indices.len() as u32, count: own.len() as u32 });
        indices.extend(own);
        for (group, near) in groups {
            let (first, count) = (masked_triangles.len() as u32 * 3, near.len() as u32 * 3);
            masked_triangles.extend(near);
            masked_ranges.push(MaskedRange { lamp, group, first, count });
        }
    }
    let mut bake = LampBake {
        vertices: Vec::new(),
        indices,
        draws,
        draw_index,
        tiles,
        masked_vertices: Vec::new(),
        masked_indices: Vec::new(),
        masked_ranges,
        masked_triangles,
        masked_images: Vec::new(),
        header: None,
        places: Vec::new(),
        cells: Vec::new(),
        owners: Vec::new(),
        joined: Vec::new(),
    };
    bake.restore(triangles, masked);
    bake
}

pub(crate) fn world_triangles(collision: &StaticCollision, origin: Vec3) -> Vec<[[f32; 3]; 3]> {
    let moved = |point: [f32; 3]| -> [f32; 3] { (Vec3::from(p2_bevy_assets::to_bevy(Vector::from(point))) + origin).into() };
    let bsp = collision.model.polygons().into_iter().filter(|polygon| polygon.poly_flags & poly_flags::OPEN == 0).flat_map(|polygon| {
        fan_triangles(polygon.positions.len()).map(|[a, b, c]| [polygon.positions[a], polygon.positions[b], polygon.positions[c]]).collect::<Vec<_>>()
    });
    bsp.chain(collision.lamp_casters.iter().copied()).chain(collision.terrains.iter().flat_map(terrain_triangles)).map(|triangle| triangle.map(moved)).collect()
}

pub(super) fn world_masked(collision: &StaticCollision, origin: Vec3) -> Vec<MaskedCaster> {
    let [ox, oy, oz] = origin.to_array();
    let moved = |corner: [f32; 5]| [corner[0] + ox, corner[1] + oy, corner[2] + oz, corner[3], corner[4]];
    collision
        .lamp_masked
        .iter()
        .map(|caster| MaskedCaster {
            image: caster.image.clone(),
            cutoff: caster.cutoff,
            triangles: caster.triangles.iter().map(|triangle| triangle.map(moved)).collect(),
        })
        .collect()
}

pub(crate) fn new_atlas(images: &mut Assets<Image>, [width, height]: [u32; 2], format: TextureFormat) -> Handle<Image> {
    let mut image = Image::new_uninit(Extent3d { width, height, depth_or_array_layers: 1 }, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_DST;
    images.add(image)
}

pub(super) const FACE_STRIDE: u64 = 256;

pub(super) const FACE_AXES: [[[f32; 3]; 3]; 6] = [
    [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
    [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
    [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
    [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]],
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
];

pub(super) fn push_face(bytes: &mut Vec<u8>, rows: [[f32; 4]; 5], crop: [f32; 4]) {
    let start = bytes.len();
    bytes.extend(rows.iter().chain(std::iter::once(&crop)).flatten().flat_map(|value| value.to_le_bytes()));
    bytes.resize(start + FACE_STRIDE as usize, 0);
}

fn face_uniform(bytes: &mut Vec<u8>, draw: &LampDraw, axes: [[f32; 3]; 3], size: u32) {
    push_face(bytes, view_rows(axes, draw.position, draw.radius, size, 1.0, 0.0), IDENTITY_CROP);
}

fn plain_uniforms(bake: &LampBake, unit: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (_, draw, tile) in bake.plain().flatten() {
        for axes in FACE_AXES {
            face_uniform(&mut bytes, draw, axes, tile.size(unit));
        }
    }
    bytes
}

fn face_corner(tile: Tile, face: u32, unit: u32) -> (u32, u32) {
    let size = tile.size(unit);
    (tile.x * unit + (face % 3) * size, tile.y * unit + (face / 3) * size)
}

pub(super) struct AtlasPipelines {
    faces: BindGroupLayoutDescriptor,
    solid: CachedRenderPipelineId,
    image: BindGroupLayoutDescriptor,
    masked: CachedRenderPipelineId,
    clear: CachedRenderPipelineId,
}

struct AtlasBuffers {
    bake: usize,
    faces: BindGroup,
    vertices: Buffer,
    indices: Buffer,
    masked: Option<(Buffer, Buffer)>,
    image_groups: Vec<Option<BindGroup>>,
}

/// The bake whose plain faces are drawn, a count of plain draws, and the lamps whose masked casters a redraw added,
/// for the page pool to draw again.
#[derive(Resource, Default)]
pub(super) struct PlainTilesDrawn(pub(super) Option<usize>, pub(super) u32, pub(super) Vec<u32>);

#[derive(Default)]
pub(super) struct AtlasDraw {
    drawn: Option<(usize, AssetId<Image>)>,
    waited: u32,
    detail: Vec<FaceSlot>,
}

/// The atlas's pipelines and the bake's caster buffers, shared with the page draws.
#[derive(Resource, Default)]
pub(super) struct AtlasGpu {
    pipelines: Option<AtlasPipelines>,
    buffers: Option<AtlasBuffers>,
}

impl AtlasGpu {
    pub(super) fn ready<'a>(&'a self, cache: &'a PipelineCache, target: &'a GpuImage, bake: &Arc<LampBake>) -> Option<Ready<'a>> {
        let pipelines = self.pipelines.as_ref()?;
        let buffers = self.buffers.as_ref().filter(|buffers| buffers.bake == Arc::as_ptr(bake).addr())?;
        Some(Ready {
            solid: cache.get_render_pipeline(pipelines.solid)?,
            masked: cache.get_render_pipeline(pipelines.masked)?,
            clear: cache.get_render_pipeline(pipelines.clear)?,
            target,
            buffers,
        })
    }

    pub(super) fn faces_group(&self, device: &RenderDevice, cache: &PipelineCache, label: &'static str, bytes: Vec<u8>) -> Option<BindGroup> {
        Some(faces_bind_group(device, cache, &self.pipelines.as_ref()?.faces, label, bytes))
    }
}

fn faces_bind_group(device: &RenderDevice, cache: &PipelineCache, layout: &BindGroupLayoutDescriptor, label: &'static str, bytes: Vec<u8>) -> BindGroup {
    let buffer = device.create_buffer_with_data(&BufferInitDescriptor { label: Some(label), contents: if bytes.is_empty() { &[0; FACE_STRIDE as usize] } else { &bytes }, usage: BufferUsages::UNIFORM });
    device.create_bind_group(None, &cache.get_bind_group_layout(layout), &BindGroupEntries::single(BufferBinding { buffer: &buffer, offset: 0, size: FACE_UNIFORM }))
}

fn atlas_pipelines(cache: &PipelineCache) -> AtlasPipelines {
    let faces = BindGroupLayoutDescriptor::new(
        "lamp_atlas",
        &BindGroupLayoutEntries::single(ShaderStages::VERTEX_FRAGMENT, uniform_buffer_sized(true, FACE_UNIFORM)),
    );
    let image = BindGroupLayoutDescriptor::new(
        "lamp_atlas_image",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering))),
    );
    let attribute = |format: VertexFormat, offset: u64, shader_location: u32| VertexAttribute { format, offset, shader_location };
    let solid = pipeline(
        cache,
        (ATLAS_SHADER, Vec::new()),
        LABEL,
        vec![faces.clone()],
        ["vertex", "fragment"],
        vec![VertexBufferLayout { array_stride: 12, step_mode: VertexStepMode::Vertex, attributes: vec![attribute(VertexFormat::Float32x3, 0, 0)] }],
        Some(NEAREST),
    );
    let masked = pipeline(
        cache,
        (ATLAS_SHADER, Vec::new()),
        "lamp atlas masked",
        vec![faces.clone(), image.clone()],
        ["masked_vertex", "masked_fragment"],
        vec![VertexBufferLayout {
            array_stride: 24,
            step_mode: VertexStepMode::Vertex,
            attributes: vec![attribute(VertexFormat::Float32x3, 0, 0), attribute(VertexFormat::Float32x2, 12, 1), attribute(VertexFormat::Float32, 20, 2)],
        }],
        Some(NEAREST),
    );
    let clear = pipeline(cache, (ATLAS_SHADER, Vec::new()), "lamp atlas clear", Vec::new(), ["clear_vertex", "clear_fragment"], Vec::new(), None);
    AtlasPipelines { faces, solid, image, masked, clear }
}

const ATLAS_WAIT_FRAMES: u32 = 240;

pub(super) fn bytes_of<const N: usize>(values: &[[f32; N]]) -> Vec<u8> {
    values.as_flattened().iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn index_bytes(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

pub(super) struct FaceView {
    pub(super) uniform: u32,
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) size: u32,
}

/// Each view is whitened before its casters are drawn.
pub(super) struct TileJob<'a> {
    pub(super) lamp: usize,
    pub(super) faces: &'a BindGroup,
    pub(super) views: Vec<FaceView>,
    pub(super) range: Range<u32>,
}

pub(super) struct Ready<'a> {
    solid: &'a RenderPipeline,
    masked: &'a RenderPipeline,
    clear: &'a RenderPipeline,
    target: &'a GpuImage,
    buffers: &'a AtlasBuffers,
}

pub(super) fn record_timed(device: &RenderDevice, stage: &mut StageEncoder<Prepared>, recorder: Option<&DiagnosticsRecorder>, encode: impl FnOnce(&mut CommandEncoder)) {
    let encoder = stage.encoder(device);
    let span = recorder.time_span(encoder, LAMP_SHADOW_SPAN);
    encode(encoder);
    span.end(encoder);
}

pub(super) fn draw_tiles(encoder: &mut CommandEncoder, ready: &Ready, bake: &LampBake, load: LoadOp<wgpu_types::Color>, jobs: &[TileJob]) {
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some(LABEL),
        color_attachments: &[Some(RenderPassColorAttachment { view: &ready.target.texture_view, depth_slice: None, resolve_target: None, ops: Operations { load, store: StoreOp::Store } })],
        ..Default::default()
    });
    for job in jobs {
        pass.set_pipeline(ready.clear);
        for view in &job.views {
            pass.set_viewport(view.x as f32, view.y as f32, view.size as f32, view.size as f32, 0.0, 1.0);
            pass.set_scissor_rect(view.x, view.y, view.size, view.size);
            pass.draw(0..3, 0..1);
        }
        let solid = (!job.range.is_empty()).then(|| (None, job.range.clone()));
        let masked = ready.buffers.masked.iter().flat_map(|_| &bake.masked_ranges).filter(|range| range.lamp == job.lamp).map(|range| (Some(range.group), range.first..range.first + range.count));
        for (group, range) in solid.into_iter().chain(masked) {
            match (group, &ready.buffers.masked) {
                (Some(group), Some((vertices, indices))) => {
                    let Some(image_group) = &ready.buffers.image_groups[group] else { continue };
                    pass.set_pipeline(ready.masked);
                    pass.set_vertex_buffer(0, *vertices.slice(..));
                    pass.set_index_buffer(*indices.slice(..), IndexFormat::Uint32);
                    pass.set_bind_group(1, image_group, &[]);
                }
                _ => {
                    pass.set_pipeline(ready.solid);
                    pass.set_vertex_buffer(0, *ready.buffers.vertices.slice(..));
                    pass.set_index_buffer(*ready.buffers.indices.slice(..), IndexFormat::Uint32);
                }
            }
            for view in &job.views {
                pass.set_viewport(view.x as f32, view.y as f32, view.size as f32, view.size as f32, 0.0, 1.0);
                pass.set_scissor_rect(view.x, view.y, view.size, view.size);
                pass.set_bind_group(0, job.faces, &[view.uniform]);
                pass.draw_indexed(range.clone(), 0, 0..1);
            }
        }
    }
}

pub(super) fn write_rows(queue: &RenderQueue, image: &GpuImage, row: u32, texels: &[[f32; 4]]) {
    let whole = texels.len() / BOOK_WIDTH;
    let (full, rest) = texels.split_at(whole * BOOK_WIDTH);
    for (row, texels, rows) in [(row, full, whole), (row + whole as u32, rest, 1)] {
        if texels.is_empty() {
            continue;
        }
        queue.write_texture(
            TexelCopyTextureInfo { texture: &image.texture, mip_level: 0, origin: Origin3d { x: 0, y: row, z: 0 }, aspect: TextureAspect::All },
            &bytes_of(texels),
            TexelCopyBufferLayout { offset: 0, bytes_per_row: Some((texels.len() / rows * 16) as u32), rows_per_image: None },
            Extent3d { width: (texels.len() / rows) as u32, height: rows as u32, depth_or_array_layers: 1 },
        );
    }
}

const FADE_START: f32 = 21.0;
const FADE_END: f32 = 30.0;

#[derive(Default)]
struct StatesData {
    eye: Vec4,
    pool: Vec4,
    plain: Vec4,
    lamps: Vec<LampState>,
    overlay_of: Vec<u32>,
}

#[derive(Resource, Default)]
pub(super) struct LampStates {
    key: Option<(usize, AssetId<ShaderBuffer>)>,
    data: StatesData,
    dirty: bool,
    written: Option<(BufferId, Vec4, Vec4)>,
}

impl LampStates {
    fn follow(&mut self, bake: &Arc<LampBake>, states: AssetId<ShaderBuffer>) {
        let key = (Arc::as_ptr(bake).addr(), states);
        if self.key != Some(key) {
            self.key = Some(key);
            self.data.lamps = vec![LampState { brightness: 1.0, ..LampState::default() }; bake.places.len()];
            self.data.overlay_of.clear();
            self.dirty = true;
        }
    }

    pub(super) fn record_overlays(&mut self, bake: &Arc<LampBake>, states: AssetId<ShaderBuffer>, overlay_of: Vec<u32>) {
        self.follow(bake, states);
        self.dirty |= self.data.overlay_of != overlay_of;
        self.data.overlay_of = overlay_of;
    }

    pub(super) fn lamp(&mut self, bake: &Arc<LampBake>, states: AssetId<ShaderBuffer>, lamp: u32) -> Option<&mut LampState> {
        self.follow(bake, states);
        self.dirty = true;
        self.data.lamps.get_mut(lamp as usize)
    }
}

fn eye_fade(position: Vec3, radius: f32, eye: Vec3) -> f32 {
    let reach = (position - eye).length() * (1.0 / (radius * radius)).sqrt();
    let t = ((reach - FADE_START) / (FADE_END - FADE_START)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

pub(super) fn write_lamp_states(
    atlas: Res<LampAtlas>,
    brightness: Res<LampBrightness>,
    storage: Res<RenderAssets<GpuShaderBuffer>>,
    views: Query<&ExtractedView, (With<WorldCamera>, Without<ChildCamera>)>,
    queue: Res<RenderQueue>,
    mut states: ResMut<LampStates>,
) {
    let view = views.iter().next();
    let (Some(bake), Some(book)) = (&atlas.bake, &atlas.book) else { return };
    let Some(gpu) = storage.get(&book.states) else { return };
    states.follow(bake, book.states.id());
    let eye = view.map_or(atlas.eye.extend(1.0), |view| view.world_from_view.translation().extend(1.0));
    let pool = atlas.pool.with_x(atlas.spread);
    let states = &mut *states;
    if brightness.values.len() == states.data.lamps.len() {
        for (state, &value) in states.data.lamps.iter_mut().zip(&brightness.values) {
            states.dirty |= state.brightness != value;
            state.brightness = value;
        }
    }
    if !states.dirty && states.written == Some((gpu.buffer.id(), eye, pool)) {
        return;
    }
    for (state, &(position, radius)) in states.data.lamps.iter_mut().zip(&bake.places) {
        state.fade = eye_fade(position, radius, eye.truncate());
    }
    (states.data.eye, states.data.pool, states.data.plain) = (eye, pool, Vec4::new((atlas.side / ATLAS_UNITS) as f32, f32::from(u8::from(pixel_band(atlas.pool.x))), 0.0, 0.0));
    queue.write_buffer(&gpu.buffer, 0, &states_bytes(&[states.data.eye, states.data.pool, states.data.plain], &states.data.lamps, &states.data.overlay_of));
    (states.dirty, states.written) = (false, Some((gpu.buffer.id(), eye, pool)));
}

fn set_faces(states: &mut LampStates, bake: &Arc<LampBake>, id: AssetId<ShaderBuffer>, lamp: u32, faces: &[FaceSlot]) {
    let mut packed = [0; 6];
    for slot in faces.iter().filter(|slot| slot.lamp == lamp) {
        packed[usize::from(slot.face)] = slot.packed() as u32;
    }
    if let Some(state) = states.lamp(bake, id, lamp) {
        state.detail_low = UVec4::from_slice(&packed[..4]);
        state.detail_high = UVec2::from_slice(&packed[4..]);
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn draw_lamp_atlas(
    atlas: Res<LampAtlas>,
    images: Res<RenderAssets<GpuImage>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut stage: ResMut<StageEncoder<Prepared>>,
    recorder: Option<Res<DiagnosticsRecorder>>,
    mut plain: ResMut<PlainTilesDrawn>,
    mut states: ResMut<LampStates>,
    mut gpu: ResMut<AtlasGpu>,
    mut state: Local<AtlasDraw>,
) {
    let state = &mut *state;
    let (Some(bake), Some(image)) = (&atlas.bake, &atlas.image) else {
        state.drawn = None;
        plain.0 = None;
        return;
    };
    let key = (Arc::as_ptr(bake).addr(), image.id());
    if state.drawn == Some(key) && state.detail == atlas.faces {
        return;
    }
    let unit = atlas.side / ATLAS_UNITS;
    let gpu = &mut *gpu;
    let pipelines = gpu.pipelines.get_or_insert_with(|| atlas_pipelines(&cache));
    let (Some(solid), Some(masked), Some(clear), Some(target)) =
        (cache.get_render_pipeline(pipelines.solid), cache.get_render_pipeline(pipelines.masked), cache.get_render_pipeline(pipelines.clear), images.get(image))
    else {
        return;
    };
    let image_group = |image: &Handle<Image>| -> Option<BindGroup> {
        let image = images.get(image)?;
        Some(device.create_bind_group(None, &cache.get_bind_group_layout(&pipelines.image), &BindGroupEntries::sequential((&image.texture_view, &image.sampler))))
    };
    let index_buffer = |indices: &[u32]| device.create_buffer_with_data(&BufferInitDescriptor { label: Some("lamp atlas indices"), contents: &index_bytes(indices), usage: BufferUsages::INDEX });
    let faces = |label: &'static str, bytes: Vec<u8>| faces_bind_group(&device, &cache, &pipelines.faces, label, bytes);
    if state.drawn != Some(key) {
        state.waited += 1;
        if state.waited < ATLAS_WAIT_FRAMES && bake.masked_images.iter().any(|image| images.get(image).is_none()) {
            return;
        }
        state.waited = 0;
        let had: Vec<bool> = gpu.buffers.as_ref().filter(|buffers| buffers.bake == key.0).map(|buffers| buffers.image_groups.iter().map(Option::is_some).collect()).unwrap_or_default();
        let vertex_buffer = |label: &'static str, bytes: Vec<u8>| device.create_buffer_with_data(&BufferInitDescriptor { label: Some(label), contents: &bytes, usage: BufferUsages::VERTEX });
        let buffers = gpu.buffers.insert(AtlasBuffers {
            bake: key.0,
            faces: faces("lamp atlas faces", plain_uniforms(bake, unit)),
            vertices: vertex_buffer("lamp atlas vertices", bytes_of(&bake.vertices)),
            indices: index_buffer(&bake.indices),
            masked: (!bake.masked_indices.is_empty()).then(|| (vertex_buffer("lamp atlas masked vertices", bytes_of(&bake.masked_vertices)), index_buffer(&bake.masked_indices))),
            image_groups: bake.masked_images.iter().map(&image_group).collect(),
        });
        plain.2.extend(bake.lamps_using(|group| had.get(group) == Some(&false) && buffers.image_groups[group].is_some()));
        let jobs: Vec<TileJob> = bake
            .plain()
            .flatten()
            .zip(0u64..)
            .map(|((lamp, draw, tile), at)| TileJob {
                lamp,
                faces: &buffers.faces,
                views: (0..6)
                    .map(|face| {
                        let (x, y) = face_corner(tile, face, unit);
                        FaceView { uniform: ((at * 6 + u64::from(face)) * FACE_STRIDE) as u32, x, y, size: tile.size(unit) }
                    })
                    .collect(),
                range: draw.first..draw.first + draw.count,
            })
            .collect();
        let ready = Ready { solid, masked, clear, target, buffers };
        record_timed(&device, &mut stage, recorder.as_deref(), |encoder| draw_tiles(encoder, &ready, bake, LoadOp::Load, &jobs));
        state.drawn = Some(key);
        (plain.0, plain.1) = (Some(key.0), plain.1.wrapping_add(1));
        state.detail.clear();
        return;
    }
    let late_image = gpu.buffers.as_ref().is_some_and(|buffers| buffers.image_groups.iter().zip(&bake.masked_images).any(|(made, image)| made.is_none() && images.get(image).is_some()));
    if late_image {
        (state.drawn, state.waited) = (None, ATLAS_WAIT_FRAMES);
        return;
    }
    let (Some(buffers), Some(book)) = (gpu.buffers.as_mut(), &atlas.book) else { return };
    let (drawn, wanted): (FxHashSet<FaceSlot>, FxHashSet<FaceSlot>) = (state.detail.iter().copied().collect(), atlas.faces.iter().copied().collect());
    let mut fresh: Vec<(usize, FaceSlot)> = atlas.faces.iter().filter(|&slot| !drawn.contains(slot)).filter_map(|&slot| Some((bake.draw_index.get(slot.lamp as usize).copied().flatten()?, slot))).collect();
    let mut changed: Vec<u32> = state.detail.iter().filter(|&slot| !wanted.contains(slot)).chain(fresh.iter().map(|(_, slot)| slot)).map(|slot| slot.lamp).collect();
    changed.sort_unstable();
    changed.dedup();
    fresh.sort_by_key(|&(draw, _)| draw);
    let mut uniforms = Vec::with_capacity(fresh.len() * FACE_STRIDE as usize);
    for &(draw, slot) in &fresh {
        face_uniform(&mut uniforms, &bake.draws[draw], FACE_AXES[usize::from(slot.face)], slot.side());
    }
    let group = faces("lamp atlas detail faces", uniforms);
    let mut first = 0;
    let jobs: Vec<TileJob> = fresh
        .chunk_by(|a, b| a.0 == b.0)
        .map(|run| {
            let (lamp, at) = (run[0].0, first);
            first += run.len();
            TileJob {
                lamp,
                faces: &group,
                views: run
                    .iter()
                    .zip(at..)
                    .map(|((_, slot), at)| FaceView { uniform: (at as u64 * FACE_STRIDE) as u32, x: u32::from(slot.x) * DETAIL_UNIT, y: u32::from(slot.y) * DETAIL_UNIT, size: slot.side() })
                    .collect(),
                range: bake.draws[lamp].first..bake.draws[lamp].first + bake.draws[lamp].count,
            }
        })
        .collect();
    if !jobs.is_empty() {
        let ready = Ready { solid, masked, clear, target, buffers };
        record_timed(&device, &mut stage, recorder.as_deref(), |encoder| draw_tiles(encoder, &ready, bake, LoadOp::Load, &jobs));
    }
    for lamp in changed {
        set_faces(&mut states, bake, book.states.id(), lamp, &atlas.faces);
    }
    state.detail.clone_from(&atlas.faces);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_shader_reads_the_atlas_as_it_is_drawn() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_visibility.wesl"));
        assert_eq!(shader_const(shader, "ATLAS_GUARD") as f32, GUARD_TEXELS);
        assert_eq!(shader_const(shader, "ATLAS_UNMAPPED"), f64::from(UNMAPPED_LEVEL));
        assert!(shader_const(shader, "LAMP_EDGE_MOST_TEXELS") + 1.0 <= shader_const(shader, "ATLAS_GUARD"));
    }

    #[test]
    fn the_shader_face_is_the_uniform_the_draws_write() {
        let size = FACE_UNIFORM.map_or(0, NonZero::get);
        crate::gpu::shader_layouts::assert_layout(FILE, "Face", size, &["x", "y", "z", "lamp", "terms", "crop"]);
        let near = [[10.0, 0.0, 0.0], [10.0, 5.0, 0.0], [10.0, 0.0, 5.0]];
        let bytes = plain_uniforms(&lamp_bake(&[near], &[], &[([0.0; 3], 100.0)], &[]), 32);
        let crop: Vec<f32> = bytes[80..size as usize].chunks(4).map(|value| f32::from_le_bytes(value.try_into().unwrap())).collect();
        assert_eq!(crop, IDENTITY_CROP);
    }

    #[test]
    fn a_lamp_lights_a_box_when_a_cell_the_box_reaches_lists_it() {
        let mut bake = lamp_bake(&[], &[], &[], &[]);
        let inside = |x: f32| (Vec3::new(x, 10.0, 10.0), Vec3::new(x + 10.0, 20.0, 20.0));
        let lights = |bake: &LampBake, lamp: u32, (low, high): (Vec3, Vec3)| bake.lights(lamp, low, high);
        assert!(lights(&bake, 4, inside(10.0)), "no cell lists kept: nothing is ruled out");
        let header = BookHeader { cell: 100.0, grid_sides: bevy::math::UVec3::new(2, 1, 1), cells_start: 10, ..BookHeader::default() };
        let records = [0, 1, 2, 3, 4, 4].map(|shadow_owner| LampRecord { shadow_owner, ..LampRecord::default() });
        bake.keep_book(header, &records, &[14, 2, 0, 0, 3, 5]);
        assert!(lights(&bake, 3, inside(10.0)) && lights(&bake, 5, inside(10.0)) && !lights(&bake, 4, inside(10.0)));
        assert_eq!((bake.shadow_owner(5), bake.shadow_owner(3), bake.shadow_owner(9)), (4, 3, 9));
        let (low, high) = inside(10.0);
        assert!(bake.casts_from(4, low, high) && !bake.casts_from(2, low, high), "a lamp's pages take what the lamps sharing them light");
        assert!(!lights(&bake, 3, inside(110.0)), "the second cell lists no lamp");
        assert!(lights(&bake, 3, inside(95.0)), "a box over both cells takes the first cell's lamps");
        assert!(lights(&bake, 3, inside(-5.0)) && !lights(&bake, 3, inside(-50.0)) && !lights(&bake, 3, inside(250.0)), "outside the grid no lamp is listed");
    }

    #[test]
    fn a_lamp_fades_out_between_21_and_30_radii_from_the_eye() {
        let fade = |distance: f32| eye_fade(Vec3::new(distance, 0.0, 0.0), 10.0, Vec3::ZERO);
        assert_eq!((fade(0.0), fade(210.0), fade(300.0), fade(400.0)), (1.0, 1.0, 0.0, 0.0));
        assert!((fade(255.0) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_box_is_near_a_sphere_only_within_its_radius() {
        let held = point_bounds([[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 5.0]]);
        assert_eq!(held, Bounds { min: Vector::new(0.0, 0.0, 0.0), max: Vector::new(10.0, 10.0, 5.0) });
        assert!(box_near_sphere(held, [13.0, 5.0, 2.0], 3.0));
        assert!(!box_near_sphere(held, [13.0, 14.0, 2.0], 3.0));
        assert_eq!(point_bounds([[1.0, 2.0, 3.0, 9.0, 9.0]]), Bounds { min: Vector::new(1.0, 2.0, 3.0), max: Vector::new(1.0, 2.0, 3.0) });
    }

    #[test]
    fn tiles_never_overlap_and_stay_in_the_atlas() {
        let radii: Vec<f32> = (0..300).map(|index| 100.0 + index as f32 * 10.0).collect();
        let tiles: Vec<Tile> = pack(&radii).into_iter().flatten().collect();
        assert_eq!(tiles.len(), radii.len());
        let span = |tile: &Tile| (tile.x, tile.y, tile.x + (3 << tile.level), tile.y + (2 << tile.level));
        for (index, a) in tiles.iter().enumerate() {
            let (ax, ay, ax2, ay2) = span(a);
            assert!(ax2 <= ATLAS_UNITS && ay2 <= ATLAS_ROWS);
            for b in &tiles[index + 1..] {
                let (bx, by, bx2, by2) = span(b);
                assert!(ax2 <= bx || bx2 <= ax || ay2 <= by || by2 <= ay, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn too_many_lamps_shrink_before_any_goes_without() {
        assert!(shelves(&vec![TOP_LEVEL; 200]).iter().any(Option::is_none));
        assert!(pack(&vec![5000.0; 200]).iter().all(Option::is_some));
        assert!(pack(&vec![5000.0; 5000]).iter().any(Option::is_none));
    }

    #[test]
    fn every_owner_with_casters_gets_a_range() {
        let near = [[10.0, 0.0, 0.0], [10.0, 5.0, 0.0], [10.0, 0.0, 5.0]];
        let lamps = vec![([0.0; 3], 100.0); 2100];
        let owners: Vec<u32> = (0..2100).map(|lamp| lamp - lamp % 2).collect();
        let bake = lamp_bake(&[near], &[], &lamps, &owners);
        let tiled = bake.tiles.iter().flatten().count();
        assert!(tiled < lamps.len() && bake.tiles[..tiled].iter().all(Option::is_some), "the packer ran out after {tiled}");
        for lamp in 0..lamps.len() as u32 {
            let owner = lamp % 2 == 0;
            let has_tile = bake.tiles[lamp as usize].is_some();
            assert_eq!(bake.casters(lamp).map(|casters| casters.solid.len()), (owner || has_tile).then_some(3), "lamp {lamp}");
        }
        let plain: Vec<bool> = bake.drawn(32).map(|drawn| drawn.is_some()).collect();
        assert_eq!(plain, bake.tiles.iter().map(Option::is_some).collect::<Vec<_>>(), "plain draws keep their own lamps");
        assert_eq!(bake.plain().flatten().count(), tiled);
    }

    #[test]
    fn tile_sizes_follow_the_atlas_side() {
        let sizes = |side: u32| [100.0, 500.0, 5000.0].map(|radius| Tile { x: 0, y: 0, level: wanted_level(radius) }.size(side / ATLAS_UNITS));
        assert_eq!(sizes(4096), [64, 128, 256]);
        assert_eq!(sizes(8192), [128, 256, 512]);
    }

    #[test]
    fn the_atlas_ends_under_the_tiles_it_holds() {
        let near = [[10.0, 0.0, 0.0], [10.0, 5.0, 0.0], [10.0, 0.0, 5.0]];
        assert_eq!(lamp_bake(&[near], &[], &[([0.0; 3], 5000.0)], &[]).atlas_height(16384), 2048 + 4096);
        assert_eq!(lamp_bake(&[near], &[], &[([0.0; 3], 100.0); 2], &[]).atlas_height(16384), 1024 + 4096);
        assert_eq!(lamp_bake(&[near], &[], &[], &[]).atlas_height(4096), 1024);
        assert_eq!(lamp_bake(&[near], &[], &vec![([0.0; 3], 5000.0); 504], &[]).atlas_height(8192), 8192);
    }

    #[test]
    fn a_packed_tile_stays_exact_as_a_float() {
        let tile = Tile { x: 127, y: 126, level: 3 };
        let through_float = tile.packed() as f32 as u32;
        assert_eq!(through_float, tile.packed());
        assert_eq!((through_float & 255, (through_float >> 8) & 255, (through_float >> 16) & 15), (127, 126, 3));
    }

    #[test]
    fn a_stored_bake_restores_its_indices_and_masked_vertices() {
        let triangle = |x: f32| [[x, 0.0, 0.0], [x, 5.0, 0.0], [x, 0.0, 5.0]];
        let world: Vec<_> = [900.0, 10.0, 20.0, -30.0, 2000.0].map(triangle).to_vec();
        let leaf = |x: f32| [[x, 0.0, 0.0, 0.0, 0.0], [x, 5.0, 0.0, 1.0, 0.0], [x, 0.0, 5.0, 0.0, 1.0]];
        let masked = [
            MaskedCaster { image: Handle::default(), cutoff: 0.5, triangles: vec![leaf(5.0), leaf(950.0), leaf(-40.0)] },
            MaskedCaster { image: Handle::default(), cutoff: 0.25, triangles: vec![leaf(1990.0), leaf(15.0)] },
        ];
        let fresh = lamp_bake(&world, &masked, &[([0.0; 3], 100.0), ([2000.0, 0.0, 0.0], 50.0), ([0.0; 3], 0.0)], &[]);
        assert_eq!(fresh.masked_vertices.len(), 12);
        let stored = postcard::to_stdvec(&fresh).unwrap();
        let mut loaded: LampBake = postcard::from_bytes(&stored).unwrap();
        loaded.restore(&world, &masked);
        assert_eq!(loaded.indices, fresh.indices);
        assert_eq!(loaded.masked_vertices, fresh.masked_vertices);
        assert_eq!(loaded.masked_indices, fresh.masked_indices);
        assert_eq!(loaded.vertices, fresh.vertices);
        assert!(stored.len() < 4 * fresh.indices.len() + 24 * fresh.masked_vertices.len(), "{} bytes", stored.len());
    }

    #[test]
    fn a_lamp_gets_only_triangles_in_its_reach() {
        let near = [[10.0, 0.0, 0.0], [10.0, 5.0, 0.0], [10.0, 0.0, 5.0]];
        let far = [[900.0, 0.0, 0.0], [900.0, 5.0, 0.0], [900.0, 0.0, 5.0]];
        let bake = lamp_bake(&[far, near], &[], &[([0.0; 3], 100.0)], &[]);
        assert_eq!(bake.draws[0].count, 3);
        assert_eq!(bake.indices, [3, 4, 5]);
        assert_eq!(bake.vertices.len(), 6);
    }

    #[test]
    fn each_face_looks_along_its_own_axis_and_covers_a_different_direction() {
        for (face, [x, y, z]) in FACE_AXES.iter().enumerate() {
            let cross = [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
            let dot: f32 = (0..3).map(|axis| cross[axis] * z[axis]).sum();
            assert!(dot.abs() > 0.99, "face {face}");
        }
        for (index, a) in FACE_AXES.iter().enumerate() {
            assert!(FACE_AXES[index + 1..].iter().all(|b| a[2] != b[2]));
        }
    }
}
