use std::ops::Range;

use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::image::Image;
use bevy::math::{UVec3, Vec3};
use bevy::render::render_resource::{
    Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect, TextureDimension, TextureFormat, TextureUsages,
};
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use p2_assets::{ModelPolygon, Terrain, fan_triangles, poly_flags};
use p2_math::{Bounds, Vector};
use serde::{Deserialize, Serialize};

use super::book::{BookHeader, LampRecord};
use super::cells::{BOOK_WIDTH, cell_word};
use crate::world::level_collision::{FixedCut, MaskedCaster, NO_BSP_SHADOW, StaticCollision};
use crate::world::placements::{CasterGroup, RemovedCasters};
pub(crate) use crate::lighting::lamps::states::eye_fade;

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

const FACE_REACH: f32 = 1.02;

fn meets_face(triangle: [[f32; 3]; 3], lamp: [f32; 3], face: usize) -> bool {
    let [right, up, axis] = FACE_AXES[face].map(Vec3::from);
    let corners = triangle.map(|corner| Vec3::from(corner) - Vec3::from(lamp));
    [right, -right, up, -up].into_iter().all(|side| corners.iter().any(|corner| corner.dot(side) <= FACE_REACH * corner.dot(axis)))
}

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
    pub(super) masks: Vec<FixedCut>,
    #[serde(skip)]
    header: BookHeader,
    #[serde(skip)]
    places: Vec<(Vec3, f32)>,
    #[serde(skip)]
    cells: Vec<u32>,
    #[serde(skip)]
    owners: Vec<u32>,
}

impl LampBake {
    pub(super) fn restore(&mut self, triangles: &[[[f32; 3]; 3]], sunlit: usize, masked: &[MaskedCaster]) {
        self.vertices = triangles.as_flattened().to_vec();
        let sun: Vec<[Vec3; 3]> = triangles[..sunlit].iter().map(|triangle| triangle.map(Vec3::from)).collect();
        self.sun_solid = sun_columns(&sun, 0).collect();
        self.masks = masked.iter().map(|caster| caster.cut.clone()).collect();
        let mut taken = self.masked_triangles.iter();
        self.masked_vertices.clear();
        for range in &self.masked_ranges {
            let Some(caster) = masked.get(range.group) else { continue };
            for &triangle in taken.by_ref().take(range.count as usize / 3) {
                let corners = caster.triangles.get(triangle as usize).into_iter().flatten();
                self.masked_vertices.extend(corners.map(|&[x, y, z, u, v]| [x, y, z, u, v, range.group as f32]));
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
    }

    pub(super) fn shadow_owner(&self, lamp: u32) -> u32 {
        self.owners.get(lamp as usize).copied().unwrap_or(lamp)
    }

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
        masks: Vec::new(),
        header: BookHeader::default(),
        places: Vec::new(),
        cells: Vec::new(),
        owners: Vec::new(),
    };
    bake.restore(triangles, sunlit, masked);
    bake
}

pub(crate) fn world_triangles(collision: &StaticCollision, origin: Vec3, sky_zone: Option<u8>, removed: &RemovedCasters) -> (Vec<[[f32; 3]; 3]>, usize) {
    let moved = |point: [f32; 3]| -> [f32; 3] { (Vec3::from(p2_bevy_assets::to_bevy(Vector::from(point))) + origin).into() };
    let model = &collision.model;
    let in_sky = |zone: u8| sky_zone == Some(zone);
    let sky_face = |polygon: &ModelPolygon| model.nodes.get(polygon.node).is_some_and(|node| in_sky(node.zones[1]));
    let polygons = model.polygons().into_iter().filter(|polygon| {
        let opaque = collision.bsp_opaque.get(&(polygon.material, sky_face(polygon))).copied().unwrap_or(polygon.poly_flags & poly_flags::OPEN == 0);
        polygon.poly_flags & NO_BSP_SHADOW == 0 && opaque
    });
    let (sky, open): (Vec<_>, Vec<_>) = polygons.partition(sky_face);
    let (sky_terrains, terrains): (Vec<_>, Vec<_>) = collision.terrains.iter().partition(|terrain| in_sky(p2_collision::point_zone(model, terrain.location)));
    let fans = |polygons: Vec<ModelPolygon>| {
        polygons.into_iter().flat_map(|polygon| fan_triangles(polygon.positions.len()).map(|[a, b, c]| [polygon.positions[a], polygon.positions[b], polygon.positions[c]]).collect::<Vec<_>>())
    };
    let meshes = removed.remaining(CasterGroup::Solid, &collision.lamp_casters);
    let mut triangles: Vec<_> = fans(open).chain(meshes.copied()).chain(terrains.into_iter().flat_map(terrain_triangles)).collect();
    let sunlit = triangles.len();
    triangles.extend(fans(sky).chain(sky_terrains.into_iter().flat_map(terrain_triangles)));
    triangles.iter_mut().for_each(|triangle| *triangle = triangle.map(moved));
    triangles[..sunlit].sort_by_key(|triangle| triangle_cell(&triangle.map(Vec3::from)));
    (triangles, sunlit)
}

pub(super) fn world_masked(collision: &StaticCollision, origin: Vec3, removed: &RemovedCasters) -> Vec<MaskedCaster> {
    let [ox, oy, oz] = origin.to_array();
    let moved = |corner: [f32; 5]| [corner[0] + ox, corner[1] + oy, corner[2] + oz, corner[3], corner[4]];
    collision
        .lamp_masked
        .iter()
        .enumerate()
        .map(|(index, caster)| MaskedCaster {
            cut: caster.cut.clone(),
            triangles: removed.remaining(CasterGroup::Masked(index), &caster.triangles).map(|triangle| triangle.map(moved)).collect(),
        })
        .filter(|caster| !caster.triangles.is_empty())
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

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/lighting/lamps/atlas.rs"]
mod tests;
