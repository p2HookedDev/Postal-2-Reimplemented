use std::ops::Range;
use std::sync::Arc;

use bevy::asset::{AssetId, Assets, Handle, RenderAssetUsages};
use bevy::ecs::prelude::{Query, Res, ResMut, Resource, With, Without};
use bevy::image::Image;
use bevy::math::{UVec3, Vec3};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BufferId, Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect, TextureDimension, TextureFormat, TextureUsages,
};
use bevy::render::renderer::RenderQueue;
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::GpuImage;
use bevy::render::view::ExtractedView;
use p2_assets::{ModelPolygon, Terrain, fan_triangles, poly_flags};
use p2_math::{Bounds, Vector};
use serde::{Deserialize, Serialize};

use super::sun_squares::SUN_SQUARES;
use super::{LampAtlas, LampBrightness, LampFalloff};
use super::book::{BookHeader, LAMPS_AT, LampRecord, STATES_HEAD_BYTES, StatesData, StatesHead, squares_bytes};
use super::cells::{BOOK_WIDTH, cell_word};
use super::mover_pass::CubeAtlasState;
use crate::gpu::screen_pass::shader_bytes;
use crate::world::level_collision::{MaskedCaster, StaticCollision};
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

pub(super) const ATLAS_UNITS: u32 = 128;

pub(super) const NEAR: f32 = 8.0;
pub(super) const GUARD_TEXELS: f32 = 3.0;

pub(super) fn face_texels(unit: u32, reach: f32) -> u32 {
    let level = if reach <= 256.0 {
        1
    } else if reach <= 1024.0 {
        2
    } else {
        3
    };
    unit << level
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

const FACE_COUNT: usize = FACE_AXES.len();

/// The slope off its axis that a face's tile reaches: 1 at the face's edge, and a little past it for the taps there.
const FACE_REACH: f32 = 1.02;

fn meets_face(triangle: [[f32; 3]; 3], lamp: [f32; 3], face: usize) -> bool {
    let [right, up, axis] = FACE_AXES[face].map(Vec3::from);
    let corners = triangle.map(|corner| Vec3::from(corner) - Vec3::from(lamp));
    [right, -right, up, -up].into_iter().all(|side| corners.iter().any(|corner| corner.dot(side) <= FACE_REACH * corner.dot(axis)))
}

/// The sun's casters lie in columns this wide on the ground, so a sun square draws only the columns under it; inside a
/// column they lie by cells this wide in Morton order.
const SUN_COLUMN: f32 = 1024.0;
const SUN_CELL: f32 = 128.0;
const COLUMN_CELLS: i32 = (SUN_COLUMN / SUN_CELL) as i32;

fn triangle_cell(corners: &[Vec3; 3]) -> ([i32; 2], u32) {
    let middle = (corners[0] + corners[1] + corners[2]) / 3.0;
    let cell = [(middle.z / SUN_CELL).floor() as i32, (middle.x / SUN_CELL).floor() as i32];
    let [z, x] = cell.map(|at| at.rem_euclid(COLUMN_CELLS) as u32);
    let morton = (0..COLUMN_CELLS.ilog2()).fold(0, |code, bit| code | (((x >> bit) & 1) << (2 * bit)) | (((z >> bit) & 1) << (2 * bit + 1)));
    (cell.map(|at| at.div_euclid(COLUMN_CELLS)), morton)
}

fn same_column(a: &[Vec3; 3], b: &[Vec3; 3]) -> bool {
    triangle_cell(a).0 == triangle_cell(b).0
}

#[derive(Clone)]
struct SunRun {
    vertices: Range<u32>,
    center: Vec3,
    half: Vec3,
}

fn sun_columns(triangles: &[[Vec3; 3]], mut first: u32) -> impl Iterator<Item = SunRun> + '_ {
    triangles.chunk_by(same_column).map(move |run| {
        let (low, high) = run.iter().flatten().fold((Vec3::MAX, Vec3::MIN), |(low, high), &corner| (low.min(corner), high.max(corner)));
        let vertices = first..first + 3 * run.len() as u32;
        first = vertices.end;
        SunRun { vertices, center: 0.5 * (low + high), half: 0.5 * (high - low) }
    })
}

#[derive(Default)]
pub(super) struct SunNear {
    columns: Vec<u32>,
    masked: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) struct MaskedRange {
    pub(super) group: usize,
    pub(super) first: u32,
    pub(super) count: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct LampCasters {
    pub(super) position: [f32; 3],
    pub(super) radius: f32,
    pub(super) faces: [u32; FACE_COUNT + 1],
    masked: Range<u32>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct LampBake {
    #[serde(skip)]
    pub(super) vertices: Vec<[f32; 3]>,
    #[serde(with = "whole_triangles")]
    pub(super) indices: Vec<u32>,
    casters: Vec<Option<LampCasters>>,
    #[serde(skip)]
    pub(super) masked_vertices: Vec<[f32; 6]>,
    masked_ranges: Vec<MaskedRange>,
    sun_masked: Range<u32>,
    #[serde(skip)]
    sun_solid: Vec<SunRun>,
    #[serde(skip)]
    sun_masked_columns: Vec<SunRun>,
    #[serde(skip)]
    sun_masked_groups: Vec<usize>,
    #[serde(with = "differences")]
    masked_triangles: Vec<u32>,
    #[serde(skip)]
    pub(super) masked_images: Vec<Handle<Image>>,
    #[serde(skip)]
    header: BookHeader,
    #[serde(skip)]
    places: Vec<(Vec3, f32)>,
    #[serde(skip)]
    cells: Vec<u32>,
    #[serde(skip)]
    owners: Vec<u32>,
    /// For each lamp, its colour's sum: the rank among the lamps lighting a point.
    #[serde(skip)]
    strengths: Vec<f32>,
}

impl LampBake {
    pub(super) fn restore(&mut self, triangles: &[[[f32; 3]; 3]], sunlit: usize, masked: &[MaskedCaster]) {
        self.vertices = triangles.as_flattened().to_vec();
        let sun: Vec<[Vec3; 3]> = triangles[..sunlit].iter().map(|triangle| triangle.map(Vec3::from)).collect();
        self.sun_solid = sun_columns(&sun, 0).collect();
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
        let corners: Vec<[Vec3; 3]> = self.masked_vertices.as_chunks::<3>().0.iter().map(|triangle| triangle.map(|[x, y, z, ..]| Vec3::new(x, y, z))).collect();
        let (mut groups, mut columns) = (Vec::new(), Vec::new());
        for range in self.sun_masked() {
            let first = range.first as usize / 3;
            let Some(triangles) = corners.get(first..first + range.count as usize / 3) else { continue };
            let held = columns.len();
            columns.extend(sun_columns(triangles, range.first));
            groups.extend(std::iter::repeat_n(range.group, columns.len() - held));
        }
        (self.sun_masked_groups, self.sun_masked_columns) = (groups, columns);
    }

    pub(super) fn keep_book(&mut self, header: BookHeader, records: &[LampRecord], cells: &[u32]) {
        self.header = header;
        self.places = records.iter().map(|record| (record.position, record.radius)).collect();
        self.cells = cells.to_vec();
        self.owners = records.iter().map(|record| record.shadow_owner).collect();
        self.strengths = records.iter().map(|record| record.color.element_sum()).collect();
    }

    pub(super) fn brightest_owner(&self, center: Vec3, half: Vec3) -> Option<u32> {
        let light = |lamp: u32| {
            let &(at, radius) = self.places.get(lamp as usize)?;
            let share = LampFalloff { range: radius, spot: None }.at_point(center - at) * self.strengths.get(lamp as usize).copied().unwrap_or(0.0);
            (share > 0.0).then_some((lamp, share))
        };
        self.listed(center - half, center + half).filter_map(light).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(lamp, _)| self.shadow_owner(lamp))
    }

    pub(super) fn shadow_owner(&self, lamp: u32) -> u32 {
        self.owners.get(lamp as usize).copied().unwrap_or(lamp)
    }

    /// The lamps of each lamp cell the box reaches, in cell order: a lamp once for every cell that lists it.
    pub(super) fn listed(&self, low: Vec3, high: Vec3) -> impl Iterator<Item = u32> + '_ {
        let BookHeader { grid_origin, cell, grid_sides: sides, cells_start, .. } = self.header;
        let at = |point: Vec3| ((point - grid_origin) / cell).floor();
        let (first, last) = (at(low).max(Vec3::ZERO), at(high).min(sides.as_vec3() - 1.0));
        let (first, end) = if first.cmple(last).all() { (first.as_uvec3(), last.as_uvec3() + 1) } else { (UVec3::ZERO, UVec3::ZERO) };
        let cells = (first.z..end.z).flat_map(move |z| (first.y..end.y).flat_map(move |y| (first.x..end.x).map(move |x| UVec3::new(x, y, z))));
        let word = move |at: u32| self.cells.get(at.checked_sub(cells_start)? as usize).copied();
        let list = move |at: UVec3| {
            let pair = cell_word(&self.header, at, word)?;
            self.cells.get(word(pair)?.checked_sub(cells_start)? as usize..)?.get(..word(pair + 1)? as usize)
        };
        cells.flat_map(move |at| list(at).unwrap_or_default()).copied()
    }

    pub(super) fn places(&self) -> &[(Vec3, f32)] {
        &self.places
    }

    pub(super) fn casters(&self, lamp: u32) -> Option<&LampCasters> {
        self.casters.get(lamp as usize)?.as_ref()
    }

    pub(super) fn masked_of(&self, casters: &LampCasters) -> &[MaskedRange] {
        &self.masked_ranges[casters.masked.start as usize..casters.masked.end as usize]
    }

    pub(super) fn sun_masked(&self) -> &[MaskedRange] {
        &self.masked_ranges[self.sun_masked.start as usize..self.sun_masked.end as usize]
    }

    pub(super) fn sun_near(&self, touches: impl Fn(Vec3, Vec3) -> bool, near: &mut SunNear) {
        let kept = |runs: &[SunRun], into: &mut Vec<u32>| {
            into.clear();
            into.extend((0u32..).zip(runs).filter(|(_, run)| touches(run.center, run.half)).map(|(at, _)| at));
        };
        kept(&self.sun_solid, &mut near.columns);
        kept(&self.sun_masked_columns, &mut near.masked);
    }

    pub(super) fn sun_ranges(&self, near: &SunNear, touches: impl Fn(Vec3, Vec3) -> bool, ranges: &mut Vec<(Option<usize>, Range<u32>)>) {
        ranges.clear();
        let touches = |(_, run): &(Option<usize>, &SunRun)| touches(run.center, run.half);
        let solid = near.columns.iter().map(|&at| (None, &self.sun_solid[at as usize])).filter(touches);
        let masked = near.masked.iter().map(|&at| (Some(self.sun_masked_groups[at as usize]), &self.sun_masked_columns[at as usize])).filter(touches);
        for (group, run) in solid.chain(masked) {
            match ranges.last_mut() {
                Some((last_group, last)) if *last_group == group && last.end == run.vertices.start => last.end = run.vertices.end,
                _ => ranges.push((group, run.vertices.clone())),
            }
        }
    }

    pub(super) fn solid_casters(&self) -> impl Iterator<Item = Option<Vec<u32>>> {
        self.casters.iter().map(|casters| {
            let casters = casters.as_ref()?;
            let mut firsts: Vec<u32> = self.indices[casters.faces[0] as usize..casters.faces[FACE_COUNT] as usize].iter().step_by(3).copied().collect();
            firsts.sort_unstable();
            firsts.dedup();
            Some(firsts.into_iter().flat_map(|first| [first, first + 1, first + 2]).collect())
        })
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

pub(super) fn lamp_bake(triangles: &[[[f32; 3]; 3]], sunlit: usize, masked: &[MaskedCaster], lamps: &[Option<([f32; 3], f32)>]) -> LampBake {
    let tree = p2_collision::TriangleTree::new(triangles);
    let caster_bounds: Vec<_> = masked.iter().map(|caster| point_bounds(caster.triangles.iter().flatten().copied())).collect();
    let near = super::on_threads(lamps.len(), |lamp| {
        let (position, radius) = lamps[lamp]?;
        let mut found = Vec::new();
        tree.any(position.map(|c| c - radius).into(), position.map(|c| c + radius).into(), |index| {
            if box_near_sphere(point_bounds(triangles[index]), position, radius) {
                found.push(index as u32);
            }
            false
        });
        found.sort_unstable();
        let faces: [Vec<u32>; FACE_COUNT] = std::array::from_fn(|face| found.iter().copied().filter(|&index| meets_face(triangles[index as usize], position, face)).collect());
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
        Some((position, radius, faces, groups))
    });
    let mut indices = Vec::new();
    let mut casters = Vec::with_capacity(lamps.len());
    let (mut masked_triangles, mut masked_ranges) = (Vec::new(), Vec::new());
    for near in near {
        let Some((position, radius, faces, groups)) = near else {
            casters.push(None);
            continue;
        };
        let mut ends = [indices.len() as u32; FACE_COUNT + 1];
        for (end, face) in ends[1..].iter_mut().zip(faces) {
            indices.extend(face.into_iter().flat_map(|index| [0, 1, 2].map(|corner| index * 3 + corner)));
            *end = indices.len() as u32;
        }
        let first_range = masked_ranges.len() as u32;
        for (group, near) in groups {
            let (first, count) = (masked_triangles.len() as u32 * 3, near.len() as u32 * 3);
            masked_triangles.extend(near);
            masked_ranges.push(MaskedRange { group, first, count });
        }
        casters.push(Some(LampCasters { position, radius, faces: ends, masked: first_range..masked_ranges.len() as u32 }));
    }
    let first_sun = masked_ranges.len() as u32;
    for (group, caster) in masked.iter().enumerate().filter(|(_, caster)| !caster.triangles.is_empty()) {
        masked_ranges.push(MaskedRange { group, first: masked_triangles.len() as u32 * 3, count: caster.triangles.len() as u32 * 3 });
        let first = masked_triangles.len();
        masked_triangles.extend(0..caster.triangles.len() as u32);
        masked_triangles[first..].sort_by_key(|&triangle| triangle_cell(&caster.triangles[triangle as usize].map(|[x, y, z, ..]| Vec3::new(x, y, z))));
    }
    let mut bake = LampBake {
        vertices: Vec::new(),
        indices,
        casters,
        masked_vertices: Vec::new(),
        sun_masked: first_sun..masked_ranges.len() as u32,
        sun_solid: Vec::new(),
        sun_masked_columns: Vec::new(),
        sun_masked_groups: Vec::new(),
        masked_ranges,
        masked_triangles,
        masked_images: Vec::new(),
        header: BookHeader::default(),
        places: Vec::new(),
        cells: Vec::new(),
        owners: Vec::new(),
        strengths: Vec::new(),
    };
    bake.restore(triangles, sunlit, masked);
    bake
}

/// The sky zone's BSP and terrain go last; the sun casts only from the triangles before them.
pub(crate) fn world_triangles(collision: &StaticCollision, origin: Vec3, sky_zone: Option<u8>) -> (Vec<[[f32; 3]; 3]>, usize) {
    let moved = |point: [f32; 3]| -> [f32; 3] { (Vec3::from(p2_bevy_assets::to_bevy(Vector::from(point))) + origin).into() };
    let model = &collision.model;
    let in_sky = |zone: u8| sky_zone == Some(zone);
    let polygons = model.polygons().into_iter().filter(|polygon| polygon.poly_flags & poly_flags::OPEN == 0);
    let (sky, open): (Vec<_>, Vec<_>) = polygons.partition(|polygon| model.nodes.get(polygon.node).is_some_and(|node| in_sky(node.zones[1])));
    let (sky_terrains, terrains): (Vec<_>, Vec<_>) = collision.terrains.iter().partition(|terrain| in_sky(p2_collision::point_zone(model, terrain.location)));
    let fans = |polygons: Vec<ModelPolygon>| {
        polygons.into_iter().flat_map(|polygon| fan_triangles(polygon.positions.len()).map(|[a, b, c]| [polygon.positions[a], polygon.positions[b], polygon.positions[c]]).collect::<Vec<_>>())
    };
    let mut triangles: Vec<_> = fans(open).chain(collision.lamp_casters.iter().copied()).chain(terrains.into_iter().flat_map(terrain_triangles)).collect();
    let sunlit = triangles.len();
    triangles.extend(fans(sky).chain(sky_terrains.into_iter().flat_map(terrain_triangles)));
    triangles.iter_mut().for_each(|triangle| *triangle = triangle.map(moved));
    triangles[..sunlit].sort_by_key(|triangle| triangle_cell(&triangle.map(Vec3::from)));
    (triangles, sunlit)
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

pub(super) const FACE_AXES: [[[f32; 3]; 3]; 6] = [
    [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
    [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
    [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
    [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]],
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
];

pub(super) fn write_rows(queue: &RenderQueue, image: &GpuImage, row: u32, texels: &[[f32; 4]]) {
    let whole = texels.len() / BOOK_WIDTH;
    let (full, rest) = texels.split_at(whole * BOOK_WIDTH);
    for (row, texels, rows) in [(row, full, whole), (row + whole as u32, rest, 1)] {
        if texels.is_empty() {
            continue;
        }
        queue.write_texture(
            TexelCopyTextureInfo { texture: &image.texture, mip_level: 0, origin: Origin3d { x: 0, y: row, z: 0 }, aspect: TextureAspect::All },
            bytemuck::cast_slice(texels),
            TexelCopyBufferLayout { offset: 0, bytes_per_row: Some((texels.len() / rows * 16) as u32), rows_per_image: None },
            Extent3d { width: (texels.len() / rows) as u32, height: rows as u32, depth_or_array_layers: 1 },
        );
    }
}

const FADE_START: f32 = 21.0;
const FADE_END: f32 = 30.0;

#[derive(Resource, Default)]
pub(super) struct LampStates {
    key: Option<(usize, AssetId<ShaderBuffer>)>,
    data: StatesData,
    written: Option<(BufferId, StatesHead)>,
}

impl LampStates {
    fn follow(&mut self, bake: &Arc<LampBake>, states: AssetId<ShaderBuffer>) {
        let key = (Arc::as_ptr(bake).addr(), states);
        if self.key != Some(key) {
            self.key = Some(key);
            self.data = StatesData::new(bake.places.len());
            self.written = None;
        }
    }
}

pub(super) fn eye_fade(position: Vec3, radius: f32, eye: Vec3) -> f32 {
    let reach = (position - eye).length() * (1.0 / (radius * radius)).sqrt();
    let t = ((reach - FADE_START) / (FADE_END - FADE_START)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// The head's eye comes from the main world view, so nothing is written while there is none.
pub(super) fn write_lamp_states(
    (atlas, brightness, cube): (Res<LampAtlas>, Res<LampBrightness>, Res<CubeAtlasState>),
    storage: Res<RenderAssets<GpuShaderBuffer>>,
    views: Query<&ExtractedView, (With<WorldCamera>, Without<ChildCamera>)>,
    queue: Res<RenderQueue>,
    mut states: ResMut<LampStates>,
) {
    let Some(view) = views.iter().next().filter(|view| view.viewport.w > 0) else { return };
    let (Some(bake), Some(book)) = (&atlas.bake, &atlas.book) else { return };
    let Some(gpu) = storage.get(&book.states) else { return };
    states.follow(bake, book.states.id());
    let eye = view.world_from_view.translation().extend(1.0);
    let head = StatesHead { eye, light_scale: atlas.light_scale };
    let states = &mut *states;
    let squares_moved = states.data.take_sun(cube.square_records(), cube.sun_drawn & ((1 << SUN_SQUARES) - 1) != 0, cube.sun_tiles());
    let mut lamps_changed = false;
    if brightness.values.len() == states.data.lamps.len() {
        for (state, &value) in states.data.lamps.iter_mut().zip(&brightness.values) {
            lamps_changed |= state.brightness != value;
            state.brightness = value;
        }
    }
    for (lamp, state) in (0u32..).zip(states.data.lamps.iter_mut()) {
        let (tile, side) = cube.published.get(&lamp).map_or((0, 0), |tile| (tile.corner.x | tile.corner.y << 16, tile.side));
        lamps_changed |= (state.tile, state.side) != (tile, side);
        (state.tile, state.side) = (tile, side);
    }
    let id = gpu.buffer.id();
    let new_buffer = states.written.is_none_or(|(written, _)| written != id);
    if new_buffer || states.written.is_some_and(|(_, was)| was != head) {
        for (state, &(position, radius)) in states.data.lamps.iter_mut().zip(&bake.places) {
            let fade = eye_fade(position, radius, eye.truncate());
            lamps_changed |= state.fade != fade;
            state.fade = fade;
        }
        queue.write_buffer(&gpu.buffer, 0, &shader_bytes(&head));
    }
    if new_buffer || squares_moved {
        queue.write_buffer(&gpu.buffer, STATES_HEAD_BYTES, &squares_bytes(&states.data));
    }
    if new_buffer || lamps_changed {
        queue.write_buffer(&gpu.buffer, LAMPS_AT, &shader_bytes(&states.data.lamps));
    }
    states.written = Some((id, head));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lamp_lights_a_box_when_a_cell_the_box_reaches_lists_it() {
        let mut bake = lamp_bake(&[], 0, &[], &[None, None, None, None, Some(([30.0, 15.0, 15.0], 20.0))]);
        let inside = |x: f32| (Vec3::new(x, 10.0, 10.0), Vec3::new(x + 10.0, 20.0, 20.0));
        let lights = |bake: &LampBake, lamp: u32, (low, high): (Vec3, Vec3)| bake.listed(low, high).any(|listed| listed == lamp);
        let header = BookHeader { cell: 100.0, grid_sides: UVec3::new(2, 1, 1), cells_start: 10, ..BookHeader::default() };
        let records = [0, 1, 2, 3, 4, 4].map(|shadow_owner| LampRecord { shadow_owner, ..LampRecord::default() });
        let mut cells = vec![0; 129];
        cells[..3].copy_from_slice(&[11, 139, 2]);
        cells.extend([3, 5]);
        bake.keep_book(header, &records, &cells);
        assert!(lights(&bake, 3, inside(10.0)) && lights(&bake, 5, inside(10.0)) && !lights(&bake, 4, inside(10.0)));
        assert_eq!((bake.shadow_owner(5), bake.shadow_owner(3), bake.shadow_owner(9)), (4, 3, 9));
        assert!(!lights(&bake, 3, inside(110.0)), "the second cell lists no lamp");
        assert!(lights(&bake, 3, inside(95.0)), "a box over both cells takes the first cell's lamps");
        assert!(lights(&bake, 3, inside(-5.0)) && !lights(&bake, 3, inside(-50.0)) && !lights(&bake, 3, inside(250.0)), "outside the grid no lamp is listed");
        assert_eq!(bake.listed(Vec3::new(95.0, 10.0, 10.0), Vec3::new(150.0, 20.0, 20.0)).collect::<Vec<_>>(), [3, 5]);
        assert_eq!(bake.listed(Vec3::new(110.0, 10.0, 10.0), Vec3::new(250.0, 20.0, 20.0)).count(), 0);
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
    fn every_owner_gets_its_casters_and_a_joined_lamp_none() {
        let near = [[10.0, 0.0, 0.0], [10.0, 5.0, 0.0], [10.0, 0.0, 5.0]];
        let leaf = [[900.0, 0.0, 0.0, 0.0, 0.0], [900.0, 5.0, 0.0, 1.0, 0.0], [900.0, 0.0, 5.0, 0.0, 1.0]];
        let masked = [MaskedCaster { image: Handle::default(), cutoff: 0.5, triangles: vec![leaf] }];
        let bake = lamp_bake(&[near], 1, &masked, &[Some(([0.0; 3], 100.0)), Some(([0.0; 3], 100.0)), None, Some(([900.0, 0.0, 0.0], 100.0))]);
        assert_eq!(bake.solid_casters().collect::<Vec<_>>(), [Some(vec![0, 1, 2]), Some(vec![0, 1, 2]), None, Some(vec![])]);
        assert_eq!((0..4).map(|lamp| bake.casters(lamp).map(|casters| casters.faces)).collect::<Vec<_>>(), [Some([0, 3, 3, 3, 3, 3, 3]), Some([3, 6, 6, 6, 6, 6, 6]), None, Some([6; 7])]);
        assert_eq!(bake.casters(3).map(|casters| bake.masked_of(casters).len()), Some(1), "the far lamp holds the leaf");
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
        let fresh = lamp_bake(&world, world.len(), &masked, &[Some(([0.0; 3], 100.0)), Some(([2000.0, 0.0, 0.0], 50.0)), Some(([0.0; 3], 0.0))]);
        assert_eq!(fresh.masked_vertices.len(), 12 + 15, "the lamps' four triangles, then every one for the sun");
        assert_eq!(fresh.sun_masked().iter().map(|range| (range.group, range.first, range.count)).collect::<Vec<_>>(), [(0, 12, 9), (1, 21, 6)]);
        let stored = postcard::to_stdvec(&fresh).unwrap();
        let mut loaded: LampBake = postcard::from_bytes(&stored).unwrap();
        loaded.restore(&world, world.len(), &masked);
        assert_eq!(loaded.indices, fresh.indices);
        assert_eq!(loaded.masked_vertices, fresh.masked_vertices);
        assert_eq!(loaded.vertices, fresh.vertices);
        assert!(stored.len() < 4 * fresh.indices.len() + 24 * fresh.masked_vertices.len(), "{} bytes", stored.len());
    }

    #[test]
    fn a_lamp_gets_only_triangles_in_its_reach() {
        let near = [[10.0, 0.0, 0.0], [10.0, 5.0, 0.0], [10.0, 0.0, 5.0]];
        let far = [[900.0, 0.0, 0.0], [900.0, 5.0, 0.0], [900.0, 0.0, 5.0]];
        let bake = lamp_bake(&[far, near], 2, &[], &[Some(([0.0; 3], 100.0))]);
        assert_eq!(bake.casters(0).map(|casters| casters.faces), Some([0, 3, 3, 3, 3, 3, 3]));
        assert_eq!(bake.indices, [3, 4, 5]);
        assert_eq!(bake.vertices.len(), 6);
    }

    #[test]
    fn each_faces_casters_hold_every_triangle_its_tile_sees() {
        let mut seed = 0x2545_f491_u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        let (lamp, radius) = ([5.0, -3.0, 7.0], 300.0);
        let triangles: Vec<[[f32; 3]; 3]> = (0..400)
            .map(|_| {
                let first: [f32; 3] = std::array::from_fn(|axis| lamp[axis] + 250.0 * random());
                let size = 80.0 * random().abs();
                [first, std::array::from_fn(|axis| first[axis] + size * random()), std::array::from_fn(|axis| first[axis] + size * random())]
            })
            .collect();
        let bake = lamp_bake(&triangles, triangles.len(), &[], &[Some((lamp, radius))]);
        let reach = FACE_REACH;
        let casters = bake.casters(0).unwrap();
        let mut listed = 0;
        for (face, [right, up, axis]) in FACE_AXES.iter().map(|axes| axes.map(Vec3::from)).enumerate() {
            let held: Vec<u32> = bake.indices[casters.faces[face] as usize..casters.faces[face + 1] as usize].iter().step_by(3).map(|first| first / 3).collect();
            listed += held.len();
            for (index, triangle) in (0u32..).zip(&triangles) {
                let [a, b, c] = triangle.map(|corner| Vec3::from(corner) - Vec3::from(lamp));
                let seen = (0..=12).flat_map(|i| (0..=12 - i).map(move |j| (i as f32 / 12.0, j as f32 / 12.0))).any(|(i, j)| {
                    let point = a + (b - a) * i + (c - a) * j;
                    let along = point.dot(axis);
                    point.length() <= radius && along > 0.0 && point.dot(right).abs() <= reach * along && point.dot(up).abs() <= reach * along
                });
                assert!(!seen || held.contains(&index), "face {face}: triangle {index}");
            }
        }
        let all = bake.solid_casters().next().flatten().unwrap().len() / 3;
        assert!(all > 100 && listed < 2 * all, "{listed} face entries for {all} triangles");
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

    #[test]
    fn a_sun_square_draws_every_triangle_its_footprint_along_the_light_touches_and_skips_the_columns_it_misses() {
        use super::super::sun_squares::{low_sun, place_squares, sun_of};
        let mut triangles: Vec<[[f32; 3]; 3]> = (0..40)
            .flat_map(|x| (0..40).map(move |z| (x, z)))
            .map(|(x, z)| {
                let (x, y, z) = (x as f32 * 200.0 - 4000.0, ((x * 7 + z * 13) % 11) as f32 * 150.0, z as f32 * 200.0 - 4000.0);
                [[x, y, z], [x + 120.0, y + 40.0, z], [x, y + 80.0, z + 120.0]]
            })
            .collect();
        triangles.sort_by_key(|triangle| triangle_cell(&triangle.map(Vec3::from)));
        let leaves = triangles.iter().rev().map(|triangle| triangle.map(|[x, y, z]| [x, y, z, 0.0, 0.0])).collect();
        let bake = lamp_bake(&triangles, triangles.len(), &[MaskedCaster { image: Handle::default(), cutoff: 0.5, triangles: leaves }], &[]);
        let leaves: Vec<[[f32; 3]; 3]> = bake.masked_vertices.as_chunks::<3>().0.iter().map(|corners| corners.map(|[x, y, z, ..]| [x, y, z])).collect();
        let square = place_squares(&sun_of(low_sun(), &[1024.0]), Vec3::ZERO, &[None; SUN_SQUARES])[0].unwrap();
        let mut near = SunNear::default();
        bake.sun_near(|center, half| square.rect(center, half).is_some(), &mut near);
        let mut drawn = Vec::new();
        bake.sun_ranges(&near, |center, half| square.rect(center, half).is_some(), &mut drawn);
        let touches = |triangle: &[[f32; 3]; 3]| {
            let uvs = triangle.map(|corner| square.uv(Vec3::from(corner)));
            let (low, high) = (uvs[0].min(uvs[1]).min(uvs[2]), uvs[0].max(uvs[1]).max(uvs[2]));
            low.cmplt(bevy::math::Vec2::ONE).all() && high.cmpgt(bevy::math::Vec2::ZERO).all()
        };
        for (group, casters) in [(None, &triangles), (Some(0), &leaves)] {
            let (mut touched, mut kept) = (0, 0);
            for (first, triangle) in (0u32..).step_by(3).zip(casters) {
                let held = drawn.iter().any(|(drawn_group, range)| *drawn_group == group && range.contains(&first));
                assert!(held || !touches(triangle), "group {group:?} triangle at vertex {first}");
                (touched, kept) = (touched + usize::from(touches(triangle)), kept + usize::from(held));
            }
            assert!(touched > 0 && kept < casters.len() / 2, "the square draws {kept} of {} of group {group:?}, {touched} touching", casters.len());
        }
    }}
