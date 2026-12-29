use std::cell::Cell;
use std::cmp::Ordering;
use std::ops::RangeInclusive;
use std::sync::Arc;

use p2_assets::{Model, Terrain};
use p2_math::Vector;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    BspHulls, CYLINDER_PULL_BACK, Hit, MeshCollision, Primitive, Sides, box_check, fast_line_check, line_check_node, line_pull_back_units, mesh_box_check_at, mesh_box_overlaps, mesh_line_check,
    mesh_line_check_at, point_check, point_zone, pull_back, pull_back_units, segment_cylinder, sweep::terrain_box_contact, terrain_box_check, terrain_line_contact, zone_hops,
};

const GRID_CELL: f32 = 512.0;
const GRID_MAX_CELLS: i64 = 256;
const LEVEL_PULL_BACK: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Struck {
    Bsp,
    Actor(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitSurface {
    Bsp(usize),
    Terrain(usize, usize),
    Mesh(u32),
}

#[derive(Clone)]
pub struct StaticShape {
    pub shape: Arc<MeshCollision>,
    pub primitive: Primitive,
    pub owner: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StaticCylinder {
    pub owner: u32,
    pub location: Vector,
    pub radius: f32,
    pub height: f32,
}

impl StaticCylinder {
    fn bounds(&self) -> (Vector, Vector) {
        let reach = Vector::new(self.radius, self.radius, self.height);
        (self.location - reach, self.location + reach)
    }

    fn line_check(&self, start: Vector, end: Vector) -> Option<Hit> {
        let hit = segment_cylinder(start, end, self.location, self.radius, self.height)?;
        Some(pull_back(start, end, hit, CYLINDER_PULL_BACK * (end - start).size()))
    }
}

#[derive(Clone)]
pub enum LineShape {
    Mesh(StaticShape),
    Cylinder(StaticCylinder),
}

impl LineShape {
    pub fn owner(&self) -> u32 {
        match self {
            Self::Mesh(shape) => shape.owner,
            Self::Cylinder(cylinder) => cylinder.owner,
        }
    }

    fn line_check(&self, start: Vector, end: Vector) -> Option<Hit> {
        match self {
            Self::Mesh(shape) => mesh_line_check([&*shape.shape], start, end).map(|hit| pull_back(start, end, hit, line_pull_back_units(shape.primitive, (end - start).size()))),
            Self::Cylinder(cylinder) => cylinder.line_check(start, end),
        }
    }
}

impl PartialEq for LineShape {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Mesh(a), Self::Mesh(b)) => Arc::ptr_eq(&a.shape, &b.shape) && a.primitive == b.primitive && a.owner == b.owner,
            (Self::Cylinder(a), Self::Cylinder(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Default, Clone, PartialEq)]
pub struct LineSource {
    pub owners: Vec<u32>,
    pub shapes: Vec<LineShape>,
    pub level_only: bool,
}

#[derive(Default)]
pub struct LineOverlay {
    off: FxHashSet<u32>,
    shapes: Vec<LineShape>,
    sources: FxHashMap<u32, LineSource>,
}

impl LineOverlay {
    pub fn new(off: FxHashSet<u32>, shapes: Vec<LineShape>, sources: FxHashMap<u32, LineSource>) -> Self {
        Self { off, shapes, sources }
    }

    pub fn source(&self, source: u32) -> Option<&LineSource> {
        self.sources.get(&source)
    }
}

struct StaticTerrain {
    terrain: Terrain,
    owner: u32,
    zone: u32,
}

#[derive(Default)]
pub struct StaticWorld {
    pub model: Option<Model>,
    hulls: BspHulls,
    zone_hops: Vec<u8>,
    zone_owners: Vec<Option<u32>>,
    level_owner: Option<u32>,
    terrains: Vec<StaticTerrain>,
    lines: Vec<StaticShape>,
    boxes: Vec<StaticShape>,
    cylinders: Vec<StaticCylinder>,
    line_grid: ShapeGrid,
    box_grid: ShapeGrid,
    cylinder_grid: ShapeGrid,
}

fn earliest<T>(a: &(T, Hit), b: &(T, Hit)) -> Ordering {
    a.1.time.total_cmp(&b.1.time)
}

impl StaticWorld {
    pub fn new(model: Option<Model>, zone_owners: Vec<Option<u32>>, level_owner: Option<u32>) -> Self {
        let hulls = model.as_ref().map(BspHulls::new).unwrap_or_default();
        let zone_hops = model.as_ref().map(zone_hops).unwrap_or_default();
        Self { model, hulls, zone_hops, zone_owners, level_owner, ..Self::default() }
    }

    pub fn with_terrains(mut self, terrains: impl IntoIterator<Item = (Terrain, u32)>, holds_terrain: impl Fn(u32) -> bool) -> Self {
        for (terrain, owner) in terrains {
            let zone = self.owner_at(terrain.location).filter(|&zone| Some(zone) != self.level_owner && holds_terrain(zone));
            if let Some(zone) = zone {
                self.terrains.push(StaticTerrain { terrain, owner, zone });
            }
        }
        self
    }

    pub fn with_shapes(mut self, lines: Vec<StaticShape>, boxes: Vec<StaticShape>) -> Self {
        let bounds = |shapes: &[StaticShape]| ShapeGrid::new(shapes.iter().map(|shape| shape.shape.bounds()));
        (self.line_grid, self.box_grid) = (bounds(&lines), bounds(&boxes));
        (self.lines, self.boxes) = (lines, boxes);
        self
    }

    pub fn with_cylinders(mut self, cylinders: Vec<StaticCylinder>) -> Self {
        self.cylinder_grid = ShapeGrid::new(cylinders.iter().map(StaticCylinder::bounds));
        self.cylinders = cylinders;
        self
    }

    pub fn terrains(&self) -> impl Iterator<Item = &Terrain> {
        self.terrains.iter().map(|t| &t.terrain)
    }

    pub fn terrain_owned_by(&self, owner: u32) -> Option<&Terrain> {
        self.terrains.iter().find(|t| t.owner == owner).map(|t| &t.terrain)
    }

    pub fn box_owners(&self) -> impl Iterator<Item = u32> {
        self.boxes.iter().map(|shape| shape.owner)
    }

    pub fn line_owners(&self) -> impl Iterator<Item = u32> {
        self.lines.iter().map(|shape| shape.owner)
    }

    pub fn zone(&self, point: Vector) -> u8 {
        self.model.as_ref().map_or(0, |model| point_zone(model, point))
    }

    pub fn zone_owner(&self, zone: u8) -> Option<u32> {
        self.zone_owners.get(usize::from(zone)).copied().flatten()
    }

    fn owner_at(&self, point: Vector) -> Option<u32> {
        self.zone_owner(self.zone(point)).or(self.level_owner)
    }

    pub fn zone_hops_between(&self, zone_a: u8, zone_b: u8) -> u8 {
        let Some(model) = self.model.as_ref() else { return 0 };
        let count = model.zones.len().max(1);
        let [a, b] = [zone_a, zone_b].map(usize::from);
        if a < count && b < count { self.zone_hops.get(a * count + b).copied().unwrap_or(u8::MAX) } else { u8::MAX }
    }

    pub fn box_zones(&self, min: Vector, max: Vector) -> Vec<u8> {
        self.model.as_ref().map_or_else(Vec::new, |model| crate::box_zones(model, min, max))
    }

    pub fn fast_line_clear(&self, start: Vector, end: Vector) -> bool {
        self.model.as_ref().is_none_or(|model| fast_line_check(model, start, end))
    }

    pub fn bsp_box(&self, start: Vector, end: Vector, extent: Vector) -> Option<Hit> {
        self.model.as_ref().and_then(|model| box_check(model, &self.hulls, start, end, extent))
    }

    pub fn bsp_encroached(&self, location: Vector, extent: Vector) -> bool {
        self.model.as_ref().is_some_and(|model| point_check(model, &self.hulls, location, extent).is_some())
    }

    pub fn trace(&self, start: Vector, end: Vector, extent: Vector, keep: impl Fn(u32) -> bool) -> Option<(Struck, Hit, Option<usize>)> {
        let meshes = self.meshes(start, end, extent, keep).map(|(owner, hit)| (Struck::Actor(owner), hit, None));
        self.level(start, end, extent).into_iter().chain(meshes).min_by(|a, b| a.1.time.total_cmp(&b.1.time))
    }

    pub fn line_now(&self, start: Vector, end: Vector, overlay: &LineOverlay, source: Option<&LineSource>) -> Option<Hit> {
        let (owners, own_shapes, level_only): (&[u32], &[LineShape], bool) = match source {
            Some(source) => (&source.owners, &source.shapes, source.level_only),
            None => (&[], &[], false),
        };
        let level = self.level(start, end, Vector::ZERO);
        let reach = level.as_ref().map_or(1.0, |(_, hit, _)| hit.time);
        let level = level.filter(|(struck, ..)| self.struck_owner(*struck).is_none_or(|owner| !owners.contains(&owner))).map(|(_, hit, _)| hit);
        if level_only {
            return level;
        }
        let keep = |owner: u32| !overlay.off.contains(&owner) && !owners.contains(&owner);
        let meshes = self.meshes(start, end, Vector::ZERO, keep).map(|(_, hit)| hit);
        let cylinders = self.cylinder_grid.with_near(start, end, 0.0, |near| {
            near.iter().map(|&i| &self.cylinders[i]).filter(|cylinder| keep(cylinder.owner)).filter_map(|cylinder| cylinder.line_check(start, end)).min_by(|a, b| a.time.total_cmp(&b.time))
        });
        let added = overlay.shapes.iter().chain(own_shapes).filter(|shape| !owners.contains(&shape.owner())).filter_map(|shape| shape.line_check(start, end));
        let actors = meshes.into_iter().chain(cylinders).chain(added).filter(|hit| hit.time <= reach);
        level.into_iter().chain(actors).min_by(|a, b| a.time.total_cmp(&b.time))
    }

    fn struck_owner(&self, struck: Struck) -> Option<u32> {
        match struck {
            Struck::Bsp => self.level_owner,
            Struck::Actor(owner) => Some(owner),
        }
    }

    pub fn level(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Struck, Hit, Option<usize>)> {
        self.level_contact(start, end, extent).map(|(struck, hit, surface)| {
            let node = match surface {
                Some(HitSurface::Bsp(node)) => Some(node),
                _ => None,
            };
            (struck, hit, node)
        })
    }

    pub fn level_contact(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Struck, Hit, Option<HitSurface>)> {
        let line = extent == Vector::ZERO;
        let bsp = if line {
            self.model.as_ref().and_then(|model| line_check_node(model, start, end))
                .map(|(hit, node)| (Struck::Bsp, pull_back(start, end, hit, LEVEL_PULL_BACK), node.map(HitSurface::Bsp)))
        } else {
            self.bsp_box(start, end, extent).map(|hit| (Struck::Bsp, hit, None))
        };
        let terrain = self.terrain_hits(start, end, LEVEL_PULL_BACK, |t| {
            if line { terrain_line_contact(t, start, end, Sides::FrontOnly) } else { terrain_box_contact(t, start, end, extent) }
        }).map(|(owner, hit, (x, y))| (Struck::Actor(owner), hit, Some(HitSurface::Terrain(x, y))));
        bsp.into_iter().chain(terrain).min_by(|a, b| a.1.time.total_cmp(&b.1.time))
    }

    pub fn meshes(&self, start: Vector, end: Vector, extent: Vector, keep: impl Fn(u32) -> bool) -> Option<(u32, Hit)> {
        self.mesh_contact(start, end, extent, keep).map(|(owner, hit, _)| (owner, hit))
    }

    pub fn mesh_contact(&self, start: Vector, end: Vector, extent: Vector, keep: impl Fn(u32) -> bool) -> Option<(u32, Hit, Option<HitSurface>)> {
        if extent != Vector::ZERO {
            return self.mesh_boxes(start, end, extent, keep);
        }
        let length = (end - start).size();
        let keep = &keep;
        self.line_grid.with_near(start, end, 0.0, |near| {
            let kept = || near.iter().map(move |&i| &self.lines[i]).filter(move |shape| keep(shape.owner));
            let (hit, index, triangle) = mesh_line_check_at(kept().map(|shape| &*shape.shape), start, end)?;
            let shape = kept().nth(index)?;
            Some((shape.owner, pull_back(start, end, hit, line_pull_back_units(shape.primitive, length)), shape.shape.slot(triangle).map(HitSurface::Mesh)))
        })
    }

    pub fn terrain_and_boxes(&self, start: Vector, end: Vector, extent: Vector, keep: impl Fn(u32) -> bool) -> Option<(u32, Hit)> {
        let terrain = self.terrain_hits(start, end, LEVEL_PULL_BACK, |t| terrain_box_contact(t, start, end, extent)).map(|(owner, hit, _)| (owner, hit));
        terrain.chain(self.mesh_boxes(start, end, extent, keep).map(|(owner, hit, _)| (owner, hit))).min_by(earliest)
    }

    pub fn lines(&self, start: Vector, end: Vector, keep: impl Fn(u32) -> bool) -> Option<Hit> {
        let terrain = self.terrain_hits(start, end, 0.0, |t| terrain_line_contact(t, start, end, Sides::FrontOnly)).map(|(_, hit, _)| hit);
        let mesh = self.line_grid.with_near(start, end, 0.0, |near| mesh_line_check(near.iter().map(|&i| &self.lines[i]).filter(|shape| keep(shape.owner)).map(|shape| &*shape.shape), start, end));
        terrain.chain(mesh).min_by(|a, b| a.time.total_cmp(&b.time))
    }

    pub fn terrain_encroached(&self, location: Vector, extent: Vector) -> bool {
        let up = Vector::new(0.0, 0.0, extent.z);
        let (top, bottom, flat) = (location + up, location - up, Vector::new(extent.x, extent.y, 0.0));
        self.terrains.iter().any(|t| terrain_box_check(&t.terrain, top, bottom, flat).is_some_and(|hit| self.owner_at(pull_back(top, bottom, hit, LEVEL_PULL_BACK).location + up) == Some(t.zone)))
    }

    pub fn boxes_overlap(&self, location: Vector, extent: Vector, traced: impl Fn(u32) -> bool) -> bool {
        self.box_grid.with_near(location, location, extent.x.max(extent.y), |near| {
            mesh_box_overlaps(near.iter().map(|&i| &self.boxes[i]).filter(|shape| traced(shape.owner)).map(|shape| &*shape.shape), location, extent)
        })
    }

    fn mesh_boxes(&self, start: Vector, end: Vector, extent: Vector, keep: impl Fn(u32) -> bool) -> Option<(u32, Hit, Option<HitSurface>)> {
        let length = (end - start).size();
        self.box_grid.with_near(start, end, extent.x.max(extent.y), |near| {
            near.iter()
                .map(|&i| &self.boxes[i])
                .filter(|shape| keep(shape.owner))
                .filter_map(|shape| {
                    let (hit, triangle) = mesh_box_check_at(&shape.shape, start, end, extent)?;
                    Some(((shape, triangle), pull_back(start, end, hit, pull_back_units(shape.primitive, length))))
                })
                .min_by(earliest)
                .map(|((shape, triangle), hit)| (shape.owner, hit, shape.shape.slot(triangle).map(HitSurface::Mesh)))
        })
    }

    fn terrain_hits(&self, start: Vector, end: Vector, pull: f32, check: impl Fn(&Terrain) -> Option<(Hit, (usize, usize))>) -> impl Iterator<Item = (u32, Hit, (usize, usize))> {
        self.terrains.iter().filter_map(move |t| {
            let (hit, quad) = check(&t.terrain)?;
            let hit = pull_back(start, end, hit, pull);
            (self.owner_at(hit.location) == Some(t.zone)).then_some((t.owner, hit, quad))
        })
    }
}

pub fn segment_cells(a: [f32; 2], b: [f32; 2], pad: f32, size: f32) -> impl Iterator<Item = (i32, i32)> {
    let index = move |v: f32| (v / size).floor() as i32;
    let (x0, x1) = (index(a[0].min(b[0]) - pad), index(a[0].max(b[0]) + pad));
    let dx = b[0] - a[0];
    (x0..=x1).flat_map(move |x| {
        let (low, high) = (x as f32 * size - pad, (x + 1) as f32 * size + pad);
        let (t0, t1) = if dx.abs() < 1e-6 {
            (0.0, 1.0)
        } else {
            let (u, v) = ((low - a[0]) / dx, (high - a[0]) / dx);
            (u.min(v).max(0.0), u.max(v).min(1.0))
        };
        let (ya, yb) = (a[1] + (b[1] - a[1]) * t0, a[1] + (b[1] - a[1]) * t1);
        let (y0, y1) = if t0 <= t1 { (index(ya.min(yb) - pad), index(ya.max(yb) + pad)) } else { (0, -1) };
        (y0..=y1).map(move |y| (x, y))
    })
}

fn grid_cells(min: Vector, max: Vector) -> Option<(RangeInclusive<i32>, RangeInclusive<i32>)> {
    if ![min.x, min.y, min.z, max.x, max.y, max.z].iter().all(|v| v.is_finite()) || min.x > max.x || min.y > max.y {
        return None;
    }
    let cell = |v: f32| (v / GRID_CELL).floor() as i32;
    let (x0, x1, y0, y1) = (cell(min[0]), cell(max[0]), cell(min[1]), cell(max[1]));
    let span = |low: i32, high: i32| i64::from(high) - i64::from(low) + 1;
    (span(x0, x1).saturating_mul(span(y0, y1)) <= GRID_MAX_CELLS).then_some((x0..=x1, y0..=y1))
}

#[derive(Default)]
struct ShapeGrid {
    cells: FxHashMap<(i32, i32), Vec<usize>>,
    wide: Vec<usize>,
    count: usize,
}

impl ShapeGrid {
    fn new(bounds: impl Iterator<Item = (Vector, Vector)>) -> Self {
        let mut grid = Self::default();
        for (index, (min, max)) in bounds.enumerate() {
            grid.count = index + 1;
            match grid_cells(min, max) {
                Some((xs, ys)) => {
                    for x in xs {
                        for y in ys.clone() {
                            grid.cells.entry((x, y)).or_default().push(index);
                        }
                    }
                }
                None => grid.wide.push(index),
            }
        }
        grid
    }

    fn near_segment(&self, start: Vector, end: Vector, pad: f32, scratch: &mut NearScratch) {
        let NearScratch { found, stamps, query } = scratch;
        found.clear();
        if ![start.x, start.y, start.z, end.x, end.y, end.z, pad].iter().all(|v| v.is_finite()) {
            found.extend(0..self.count);
            return;
        }
        if stamps.len() < self.count {
            stamps.resize(self.count, 0);
        }
        *query = query.wrapping_add(1);
        if *query == 0 {
            stamps.fill(0);
            *query = 1;
        }
        let cells = segment_cells([start.x, start.y], [end.x, end.y], pad, GRID_CELL).filter_map(|c| self.cells.get(&c));
        for &index in self.wide.iter().chain(cells.flatten()) {
            if stamps[index] != *query {
                stamps[index] = *query;
                found.push(index);
            }
        }
        found.sort_unstable();
    }

    fn with_near<R>(&self, start: Vector, end: Vector, pad: f32, f: impl FnOnce(&[usize]) -> R) -> R {
        let mut scratch = NEAR_SCRATCH.take();
        self.near_segment(start, end, pad, &mut scratch);
        let result = f(&scratch.found);
        NEAR_SCRATCH.set(scratch);
        result
    }
}

#[derive(Default)]
struct NearScratch {
    found: Vec<usize>,
    stamps: Vec<u32>,
    query: u32,
}

thread_local! {
    static NEAR_SCRATCH: Cell<NearScratch> = Cell::default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{at, test_terrain};
    use p2_math::Rotator;

    #[test]
    fn near_segment_once_each_ascending() {
        let mut grid = ShapeGrid { wide: vec![4], count: 6, ..ShapeGrid::default() };
        for (cell, shapes) in [((0, 0), vec![1, 2]), ((1, 0), vec![2, 3, 4]), ((40, 40), vec![5])] {
            grid.cells.insert(cell, shapes);
        }
        let other = ShapeGrid { wide: vec![2, 0, 1], count: 3, ..ShapeGrid::default() };
        let mut scratch = NearScratch::default();
        let (start, end) = (Vector::new(10.0, 10.0, 0.0), Vector::new(600.0, 10.0, 0.0));
        for _ in 0..3 {
            grid.near_segment(start, end, 0.0, &mut scratch);
            assert_eq!(scratch.found, [1, 2, 3, 4]);
            other.near_segment(start, end, 0.0, &mut scratch);
            assert_eq!(scratch.found, [0, 1, 2]);
        }
        scratch.query = u32::MAX;
        grid.near_segment(start, end, 0.0, &mut scratch);
        assert_eq!(scratch.found, [1, 2, 3, 4]);
    }

    #[test]
    fn a_terrain_collides_only_in_its_own_zone_and_when_that_zone_holds_terrain() {
        let (above, below) = (at(2.5, 1.5, 400.0), at(2.5, 1.5, -400.0));
        let struck = |zone_owners: Vec<Option<u32>>, holds: bool| {
            let world = StaticWorld::new(None, zone_owners, Some(1)).with_terrains([(test_terrain(), 9)], |zone| holds && zone == 7);
            world.trace(above, below, Vector::ZERO, |_| true).map(|(struck, ..)| struck)
        };
        assert_eq!(struck(vec![Some(7)], true), Some(Struck::Actor(9)));
        assert_eq!(struck(vec![Some(7)], false), None);
        assert_eq!(struck(Vec::new(), true), None);
    }

    fn slab(x: f32, y: f32, z: f32) -> Arc<MeshCollision> {
        Arc::new(MeshCollision::placed([[[x - 50.0, y - 50.0, z], [x + 50.0, y - 50.0, z], [x, y + 50.0, z]]], Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO))
    }

    #[test]
    fn lines_see_only_the_line_shapes_and_boxes_only_the_box_shapes() {
        let line = StaticShape { shape: slab(0.0, 0.0, -5.0), primitive: Primitive::StaticMesh, owner: 3 };
        let boxed = StaticShape { shape: slab(0.0, 0.0, 5.0), primitive: Primitive::StaticMesh, owner: 4 };
        let world = StaticWorld::new(None, Vec::new(), None).with_shapes(vec![line], vec![boxed]);
        let (from, to) = (Vector::new(0.0, 0.0, 20.0), Vector::new(0.0, 0.0, -20.0));
        let (struck, hit, _) = world.trace(from, to, Vector::ZERO, |_| true).expect("the line shape");
        assert!(struck == Struck::Actor(3) && hit.location.z < 0.0, "{struck:?} {hit:?}");
        let (struck, hit, _) = world.trace(from, to, Vector::new(1.0, 1.0, 1.0), |_| true).expect("the box shape");
        assert!(struck == Struck::Actor(4) && hit.location.z > 0.0, "{struck:?} {hit:?}");
        assert_eq!(world.box_owners().collect::<Vec<_>>(), [4]);
        assert_eq!(world.line_owners().collect::<Vec<_>>(), [3]);
        assert!(world.trace(from, to, Vector::ZERO, |owner| owner != 3).is_none());
    }

    #[test]
    fn the_particle_line_follows_the_overlay_and_pulls_back_from_a_brush_half_a_unit() {
        let brush = StaticShape { shape: slab(0.0, 0.0, -5.0), primitive: Primitive::Brush, owner: 3 };
        let post = StaticCylinder { owner: 6, location: Vector::new(0.0, 0.0, -30.0), radius: 10.0, height: 5.0 };
        let world = StaticWorld::new(None, Vec::new(), None).with_shapes(vec![brush], Vec::new()).with_cylinders(vec![post]);
        let (from, to) = (Vector::new(0.0, 0.0, 20.0), Vector::new(0.0, 0.0, -60.0));
        let z = |overlay: &LineOverlay, source: Option<&LineSource>| world.line_now(from, to, overlay, source).map(|hit| hit.location.z);
        assert!(z(&LineOverlay::default(), None).is_some_and(|z| (z + 4.5).abs() < 1e-3));
        let off = |owners: &[u32]| owners.iter().copied().collect::<FxHashSet<u32>>();
        assert!(z(&LineOverlay::new(off(&[3]), Vec::new(), FxHashMap::default()), None).is_some_and(|z| (-25.5..-24.5).contains(&z)));
        let urn = LineShape::Mesh(StaticShape { shape: slab(0.0, 0.0, -40.0), primitive: Primitive::StaticMesh, owner: 8 });
        let overlay = LineOverlay::new(off(&[3, 6]), vec![urn], FxHashMap::default());
        assert!(z(&overlay, None).is_some_and(|z| (z + 39.0).abs() < 1e-3));
        assert_eq!(z(&overlay, Some(&LineSource { owners: vec![8], ..LineSource::default() })), None);
    }

    #[test]
    fn the_particle_line_skips_its_owners_but_never_reaches_past_the_level() {
        let (above, below) = (at(2.5, 1.5, 400.0), at(2.5, 1.5, -400.0));
        let world = StaticWorld::new(None, vec![Some(7)], Some(1)).with_terrains([(test_terrain(), 9)], |zone| zone == 7);
        let shape = |z: f32| LineShape::Mesh(StaticShape { shape: slab(above.x, above.y, z), primitive: Primitive::StaticMesh, owner: 5 });
        let underground = LineOverlay::new(FxHashSet::default(), vec![shape(below.z + 10.0)], FxHashMap::default());
        let ground = world.line_now(above, below, &underground, None).expect("the terrain");
        assert_eq!(world.line_now(above, below, &underground, Some(&LineSource { owners: vec![9], ..LineSource::default() })), None);
        let overhead = LineOverlay::new(FxHashSet::default(), vec![shape(above.z - 10.0)], FxHashMap::default());
        assert!(world.line_now(above, below, &overhead, None).is_some_and(|hit| hit.time < ground.time));
        assert_eq!(world.line_now(above, below, &overhead, Some(&LineSource { level_only: true, ..LineSource::default() })), Some(ground));
    }
}
