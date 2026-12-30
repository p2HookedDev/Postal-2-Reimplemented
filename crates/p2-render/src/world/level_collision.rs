use std::ops::RangeInclusive;
use std::sync::Arc;

use bevy::asset::Handle;
use bevy::ecs::prelude::Resource;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::math::Vec3;
use bevy::mesh::{Mesh, VertexAttributeValues};
use bevy::transform::components::Transform;
use p2_assets::{Model, Terrain, UvModifier, fan_triangles, poly_flags};
use p2_collision::{Hit, MeshCollision, MeshSet, Sides, line_check, terrain_line_check};
use p2_math::Vector;
use rustc_hash::FxHashMap;
use super::shader_layers::SkinColor;

pub struct StaticCollision {
    pub model: Model,
    pub bsp_opaque: FxHashMap<(i32, bool), bool>,
    pub terrains: Vec<Terrain>,
    pub meshes: Vec<Arc<MeshCollision>>,
    pub mesh_set: MeshSet,
    pub solid_meshes: Vec<MeshCollision>,
    pub solid_set: MeshSet,
    pub lamp_casters: Vec<[[f32; 3]; 3]>,
    pub lamp_masked: Vec<MaskedCaster>,
    pub fixtures: Vec<[[f32; 3]; 2]>,
}

impl StaticCollision {
    pub fn first_hit(&self, start: Vector, end: Vector) -> Option<Hit> {
        let bsp = line_check(&self.model, start, end);
        let terrain = self.terrains.iter().filter_map(|t| terrain_line_check(t, start, end, Sides::Both));
        let mesh = self.mesh_set.line_check_at(&self.meshes, start, end).map(|(hit, ..)| hit);
        bsp.into_iter().chain(terrain).chain(mesh).min_by(|a, b| a.time.total_cmp(&b.time))
    }

    pub(crate) fn surface_hit(&self, start: Vector, end: Vector) -> Option<Hit> {
        let solid = self.solid_set.line_check_at(&self.solid_meshes, start, end).map(|(hit, ..)| hit);
        self.first_hit(start, end).into_iter().chain(solid).min_by(|a, b| a.time.total_cmp(&b.time))
    }

}

pub(crate) const NO_BSP_SHADOW: u32 = poly_flags::INVISIBLE | poly_flags::PORTAL | poly_flags::FAKE_BACKDROP;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FixedSwitch {
    pub(crate) base: Handle<Image>,
    pub(crate) mode: AlphaMode,
    pub(crate) skin: Option<SkinColor>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FixedCut {
    pub(crate) switch: Option<FixedSwitch>,
    pub(crate) image: Handle<Image>,
    pub(crate) cutoff: f32,
    pub(crate) uv: Vec<UvModifier>,
    pub(crate) stage_size: Option<[f32; 2]>,
}

pub struct MaskedCaster {
    pub(crate) cut: FixedCut,
    pub(crate) triangles: Vec<[[f32; 5]; 3]>,
}

pub(crate) fn masked_triangles(mesh: &Mesh, transform: &Transform) -> Vec<[[f32; 5]; 3]> {
    let (Some(VertexAttributeValues::Float32x3(positions)), Some(VertexAttributeValues::Float32x2(uvs)), Some(indices)) =
        (mesh.attribute(Mesh::ATTRIBUTE_POSITION), mesh.attribute(Mesh::ATTRIBUTE_UV_0), mesh.indices())
    else {
        return Vec::new();
    };
    let corners: Vec<usize> = indices.iter().collect();
    corners
        .as_chunks::<3>()
        .0
        .iter()
        .map(|triangle| {
            triangle.map(|corner| {
                let [x, y, z] = transform.transform_point(Vec3::from(positions[corner])).to_array();
                let [u, v] = uvs[corner];
                [x, y, z, u, v]
            })
        })
        .collect()
}

#[derive(Resource, Default)]
pub struct LevelCollision(pub Option<Arc<StaticCollision>>);

impl LevelCollision {
    pub fn model(&self) -> Option<&Model> {
        self.0.as_ref().map(|collision| &collision.model)
    }
}

const NOT_CSG: u8 = 0x01;
const CELL: f32 = 500.0;
const CELLS_MOST: i64 = 4096;

pub(crate) struct LevelTriangles {
    collision: Arc<StaticCollision>,
    bsp: TriangleGrid,
}

impl LevelTriangles {
    pub(crate) fn new(collision: Arc<StaticCollision>) -> Self {
        Self { bsp: TriangleGrid::new(bsp_triangles(&collision.model)), collision }
    }

    pub(crate) fn holds(&self, collision: &Arc<StaticCollision>) -> bool {
        Arc::ptr_eq(&self.collision, collision)
    }

    pub(crate) fn near(&self, centre: Vector, reach: f32) -> Vec<[[f32; 3]; 3]> {
        let centre: [f32; 3] = centre.into();
        let (min, max) = (centre.map(|c| c - reach), centre.map(|c| c + reach));
        let mut near: Vec<[[f32; 3]; 3]> = self.bsp.reaching(min, max).collect();
        for mesh in &self.collision.meshes {
            let (low, high) = mesh.bounds();
            if (0..3).all(|k| low[k] <= max[k] && high[k] >= min[k]) {
                near.extend(reaching(mesh.triangles(), min, max));
            }
        }
        for terrain in &self.collision.terrains {
            near.extend(terrain_near(terrain, min, max));
        }
        near
    }
}

fn bsp_triangles(model: &Model) -> Vec<[[f32; 3]; 3]> {
    let skip = poly_flags::PORTAL | poly_flags::FAKE_BACKDROP;
    model
        .polygons()
        .into_iter()
        .filter(|polygon| polygon.poly_flags & skip == 0 && model.nodes.get(polygon.node).is_some_and(|node| node.node_flags & NOT_CSG == 0))
        .flat_map(|polygon| fan_triangles(polygon.positions.len()).map(move |triangle| triangle.map(|i| polygon.positions[i])))
        .collect()
}

fn reaching(triangles: &[[[f32; 3]; 3]], min: [f32; 3], max: [f32; 3]) -> impl Iterator<Item = [[f32; 3]; 3]> {
    triangles.iter().copied().filter(move |triangle| p2_collision::triangle_reaches(min.into(), max.into(), triangle))
}

fn cells_of(min: [f32; 3], max: [f32; 3]) -> [RangeInclusive<i32>; 3] {
    let cell = |value: f32| (value / CELL).floor() as i32;
    std::array::from_fn(|k| cell(min[k])..=cell(max[k]))
}

fn each_cell([xs, ys, zs]: [RangeInclusive<i32>; 3]) -> impl Iterator<Item = [i32; 3]> {
    xs.flat_map(move |x| {
        let zs = zs.clone();
        ys.clone().flat_map(move |y| zs.clone().map(move |z| [x, y, z]))
    })
}

#[derive(Default)]
struct TriangleGrid {
    triangles: Vec<[[f32; 3]; 3]>,
    cells: FxHashMap<[i32; 3], Vec<u32>>,
    wide: Vec<u32>,
}

impl TriangleGrid {
    fn new(triangles: Vec<[[f32; 3]; 3]>) -> Self {
        let mut grid = Self::default();
        for (at, triangle) in triangles.iter().enumerate() {
            let min = std::array::from_fn(|k| triangle.iter().map(|point| point[k]).fold(f32::INFINITY, f32::min));
            let max = std::array::from_fn(|k| triangle.iter().map(|point| point[k]).fold(f32::NEG_INFINITY, f32::max));
            let span = cells_of(min, max);
            let count: i64 = span.iter().map(|range| (i64::from(*range.end()) - i64::from(*range.start()) + 1).max(0)).product();
            if count > CELLS_MOST {
                grid.wide.push(at as u32);
                continue;
            }
            for cell in each_cell(span) {
                grid.cells.entry(cell).or_default().push(at as u32);
            }
        }
        grid.triangles = triangles;
        grid
    }

    fn reaching(&self, min: [f32; 3], max: [f32; 3]) -> impl Iterator<Item = [[f32; 3]; 3]> {
        let mut listed = self.wide.clone();
        for cell in each_cell(cells_of(min, max)) {
            listed.extend(self.cells.get(&cell).into_iter().flatten());
        }
        listed.sort_unstable();
        listed.dedup();
        listed
            .into_iter()
            .filter_map(move |at| self.triangles.get(at as usize).copied())
            .filter(move |triangle| p2_collision::triangle_reaches(min.into(), max.into(), triangle))
    }
}

fn terrain_near(terrain: &Terrain, min: [f32; 3], max: [f32; 3]) -> Vec<[[f32; 3]; 3]> {
    if terrain.vertices.len() != terrain.width * terrain.height {
        return Vec::new();
    }
    let span = |k: usize, size: usize| {
        let cell = |value: f32| (value - terrain.location[k]) / terrain.scale[k] + (size / 2) as f32;
        let (a, b, last) = (cell(min[k]), cell(max[k]), size.saturating_sub(2) as f32);
        (a.min(b).floor().clamp(0.0, last) as usize)..=(a.max(b).floor().clamp(0.0, last) as usize)
    };
    let (xs, ys) = (span(0, terrain.width), span(1, terrain.height));
    let triangles: Vec<[[f32; 3]; 3]> =
        ys.flat_map(|y| xs.clone().map(move |x| (x, y))).flat_map(|(x, y)| terrain.quad_triangles(x, y)).map(|triangle| triangle.map(|i| terrain.vertices[i])).collect();
    reaching(&triangles, min, max).collect()
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/world/level_collision.rs"]
mod tests;

#[cfg(test)]
include!("../../../p2-tests/unit/p2-render/world/level_collision/support.rs");
