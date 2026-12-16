use bevy::math::{UVec3, Vec3};
use p2_math::{Bounds, Vector};
use rustc_hash::FxHashMap;

use super::atlas::{FACE_AXES, GUARD_TEXELS, NEAR};
use super::book::{BookData, BookHeader, LampRecord};
use super::grid::Sides;
use super::{lamp_radial, nearest_cosine, spot_cone};

const MOST_CELLS: u64 = 1 << 22;
/// Lamp and cell pairs the grid may reach, which bounds the load's work and the lists' size.
const MOST_PAIRS: u64 = 1 << 23;
/// The shader takes a cell's place apart from 10 bits an axis.
const MOST_CELLS_AN_AXIS: u32 = 1023;
/// Constants here mirror `lamp_book.wesl`.
const LOOKUP_OFFSET_TEXELS: f32 = 1.5;
const LOOKUP_MARGIN_TEXELS: f32 = 4.5;
const LOOKUP_REACH_TEXELS: f32 = 1.0;
const DEPTH_STEP: f32 = 0.001;
const LAMP_SMALLEST: f32 = 0.01;
const LUMINANCE: [f32; 3] = [0.2126, 0.7152, 0.0722];
const DIM_SLACK: f32 = 0.9;
const CELL_SLACK: f32 = 0.5;

pub(super) struct CellLamp<'a> {
    pub position: [f32; 3],
    pub radius: f32,
    pub face: Option<u32>,
    pub casters: &'a [u32],
    pub strength: f32,
    pub spot: Option<([f32; 3], f32, f32)>,
    pub shadow_owner: u32,
}

impl<'a> CellLamp<'a> {
    pub(super) fn of(record: &LampRecord, face: Option<u32>, casters: &'a [u32]) -> Self {
        let strength = record.color.to_array().iter().zip(LUMINANCE).map(|(channel, weight)| channel.max(0.0).sqrt() * weight).sum();
        let spot = (record.spot_scale > 0.0).then_some((record.spot_axis.to_array(), record.spot_scale, record.spot_offset));
        Self { position: record.position.to_array(), radius: record.radius, face, casters, strength, spot, shadow_owner: record.shadow_owner }
    }

    fn most_light(&self, low: [f32; 3], high: [f32; 3], nearest: f32) -> f32 {
        let falloff = lamp_radial((nearest / self.radius).min(1.0));
        let cone = self.spot.map_or(1.0, |(along, scale, offset)| spot_cone(nearest_cosine(Vec3::from(along), Vec3::from(low), Vec3::from(high)) * scale + offset));
        self.strength * falloff * cone
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PatchBox {
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub normal: [f32; 3],
    pub sides: Sides,
}

/// A long-reach lamp's coarse shadow tile cannot keep its light out of rooms no portal path reaches.
pub(super) struct ZoneReach<'a> {
    pub lamps: &'a [Vec<u8>],
    pub patches: &'a [[u8; 2]],
}

impl ZoneReach<'_> {
    fn reaches(&self, lamp: usize, patch: usize) -> bool {
        let reached = &self.lamps[lamp];
        reached.is_empty() || self.patches[patch].iter().any(|zone| *zone == 0 || reached.contains(zone))
    }
}

impl PatchBox {
    fn faces_away(&self, low: [f32; 3], high: [f32; 3]) -> bool {
        self.sides == Sides::One && (0..3).map(|axis| (self.normal[axis] * low[axis]).min(self.normal[axis] * high[axis])).sum::<f32>() >= 0.0
    }
}

/// A counting sort: the items of each bucket lie together, in the order the pairs came.
#[derive(Default, Debug, PartialEq)]
pub(super) struct Buckets<T> {
    pub(super) starts: Vec<u32>,
    pub(super) items: Vec<T>,
    filled: Vec<u32>,
}

impl<T: Copy + Default> Buckets<T> {
    pub(super) fn of_pairs(buckets: usize, pairs: impl Iterator<Item = (u32, T)> + Clone) -> Self {
        let mut sorted = Self { starts: Vec::new(), items: Vec::new(), filled: Vec::new() };
        sorted.fill(buckets, pairs);
        sorted
    }

    pub(super) fn fill(&mut self, buckets: usize, pairs: impl Iterator<Item = (u32, T)> + Clone) {
        self.starts.clear();
        self.starts.resize(buckets + 1, 0);
        for (bucket, _) in pairs.clone() {
            self.starts[bucket as usize + 1] += 1;
        }
        for bucket in 0..buckets {
            self.starts[bucket + 1] += self.starts[bucket];
        }
        self.filled.clone_from(&self.starts);
        self.items.clear();
        self.items.resize(self.starts[buckets] as usize, T::default());
        for (bucket, item) in pairs {
            let slot = &mut self.filled[bucket as usize];
            self.items[*slot as usize] = item;
            *slot += 1;
        }
    }

    pub(super) fn of(&self, bucket: usize) -> &[T] {
        match (self.starts.get(bucket), self.starts.get(bucket + 1)) {
            (Some(&start), Some(&end)) => &self.items[start as usize..end as usize],
            _ => &[],
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct LampCells {
    pub origin: [f32; 3],
    pub cell: f32,
    pub dims: [u32; 3],
    pub lamps: Buckets<u32>,
    pub in_reach: u64,
    pub reach: Vec<[f32; 6]>,
    pub patch_lamps: Buckets<u32>,
}

impl LampCells {
    fn index(&self, [x, y, z]: [u32; 3]) -> usize {
        ((z * self.dims[1] + y) * self.dims[0] + x) as usize
    }
}

/// The grid covers the lamps' reach within `level`, the level's geometry, grown by a cell: nothing is drawn outside
/// it, and one far-reaching lamp would otherwise widen every cell and lengthen every list.
fn grid(lamps: &[CellLamp], level: Option<Bounds>, smallest_cell: f32) -> LampCells {
    let reach = lamps.iter().fold(Bounds::EMPTY, |bounds, lamp| {
        let at = Vector::from(lamp.position);
        bounds.union(Bounds { min: at.map(|c| c - lamp.radius), max: at.map(|c| c + lamp.radius) })
    });
    let Bounds { min: low, max: high } = if let Some(level) = level.filter(|level| level.overlaps(reach)) {
        Bounds { min: Vector::from(std::array::from_fn(|axis| reach.min[axis].max(level.min[axis] - smallest_cell))), max: Vector::from(std::array::from_fn(|axis| reach.max[axis].min(level.max[axis] + smallest_cell))) }
    } else {
        reach
    };
    let mut cell = smallest_cell;
    loop {
        let dims: [u32; 3] = std::array::from_fn(|axis| ((high[axis] - low[axis]) / cell).ceil().max(1.0) as u32);
        let pairs: u64 = lamps.iter().map(|lamp| (0..3).map(|axis| u64::from(dims[axis].min((2.0 * lamp.radius / cell).ceil() as u32 + 1))).product::<u64>()).sum();
        if dims.iter().all(|&side| side <= MOST_CELLS_AN_AXIS) && dims.iter().map(|&side| u64::from(side)).product::<u64>() <= MOST_CELLS && pairs <= MOST_PAIRS {
            return LampCells { origin: low.into(), cell, dims, ..LampCells::default() };
        }
        cell *= 2.0;
    }
}

struct Cube {
    side: usize,
    levels: Vec<Vec<f32>>,
}

impl Cube {
    fn drawn(side: usize, lamp: &CellLamp, vertices: &[[f32; 3]]) -> Self {
        let mut depths = vec![1.0; 6 * side * side];
        for corners in lamp.casters.as_chunks::<3>().0 {
            let triangle: [[f32; 3]; 3] = std::array::from_fn(|corner| std::array::from_fn(|axis| vertices[corners[corner] as usize][axis] - lamp.position[axis]));
            for (face, axes) in FACE_AXES.iter().enumerate() {
                draw_triangle(&mut depths[face * side * side..(face + 1) * side * side], side, triangle.map(|point| axes.map(|axis| Vec3::from(point).dot(Vec3::from(axis)))), lamp.radius);
            }
        }
        let mut levels = vec![depths];
        let mut size = side;
        while size > 1 {
            let (half, finer) = (size / 2, &levels[levels.len() - 1]);
            let mut coarser = vec![0.0f32; 6 * half * half];
            for face in 0..6 {
                for y in 0..size {
                    for x in 0..size {
                        let into = &mut coarser[face * half * half + (y / 2).min(half - 1) * half + (x / 2).min(half - 1)];
                        *into = into.max(finer[face * size * size + y * size + x]);
                    }
                }
            }
            levels.push(coarser);
            size = half;
        }
        Self { side, levels }
    }

    fn reach(&self) -> [f32; 6] {
        let texels = self.side * self.side;
        let mut held = Vec::new();
        std::array::from_fn(|face| {
            held.clear();
            held.extend(self.levels[0][face * texels..(face + 1) * texels].iter().copied().filter(|&depth| depth < 1.0));
            let at = held.len() * 9 / 10;
            if held.is_empty() { 0.0 } else { *held.select_nth_unstable_by(at, f32::total_cmp).1 }
        })
    }

    fn open_to(&self, low: [f32; 3], high: [f32; 3], depth: f32) -> bool {
        let half = 0.5 * self.side as f32;
        let span = half - GUARD_TEXELS;
        FACE_AXES.iter().enumerate().any(|(face, axes)| {
            let along = |axis: [f32; 3]| {
                let ends = [0, 1, 2].map(|at| [axis[at] * low[at], axis[at] * high[at]]);
                (ends.iter().map(|[a, b]| a.min(*b)).sum::<f32>(), ends.iter().map(|[a, b]| a.max(*b)).sum::<f32>())
            };
            let (near, far) = along(axes[2]);
            if far <= 1e-3 {
                return false;
            }
            let near = near.max(1e-3);
            let slopes = |(from, to): (f32, f32)| (from / if from < 0.0 { near } else { far }, to / if to > 0.0 { near } else { far });
            let (left, right) = slopes(along(axes[0]));
            let (bottom, top) = slopes(along(axes[1]));
            if left > 1.0 || right < -1.0 || bottom > 1.0 || top < -1.0 {
                return false;
            }
            let last = self.side as i32 - 1;
            let taps = |from: f32, to: f32| {
                let texel = |slope: f32, by: f32| (half + slope.clamp(-1.0, 1.0) * span + by - 0.5).floor() as i32;
                (texel(from, -LOOKUP_REACH_TEXELS).clamp(0, last), (texel(to, LOOKUP_REACH_TEXELS) + 1).clamp(0, last))
            };
            let (x0, x1) = taps(left, right);
            let (y0, y1) = taps(-top, -bottom);
            let mut level = 0;
            while ((x1 - x0).max(y1 - y0) >> level) >= 16 && level + 1 < self.levels.len() {
                level += 1;
            }
            let size = (self.side >> level).max(1);
            let texels = &self.levels[level][face * size * size..(face + 1) * size * size];
            let most = size - 1;
            let at = |texel: i32| (texel as usize >> level).min(most);
            (at(y0)..=at(y1)).any(|y| texels[y * size + at(x0)..=y * size + at(x1)].iter().any(|&texel| texel >= depth))
        })
    }
}

fn draw_triangle(depths: &mut [f32], side: usize, corners: [[f32; 3]; 3], radius: f32) {
    let half = 0.5 * side as f32;
    let span = half - GUARD_TEXELS;
    let wide = half / span;
    if corners.iter().all(|c| c[2] < NEAR)
        || corners.iter().all(|c| c[0] > c[2] * wide)
        || corners.iter().all(|c| -c[0] > c[2] * wide)
        || corners.iter().all(|c| c[1] > c[2] * wide)
        || corners.iter().all(|c| -c[1] > c[2] * wide)
    {
        return;
    }
    let mut seen = [[0.0f32; 2]; 4];
    let mut count = 0;
    for index in 0..3 {
        let (from, to) = (corners[index], corners[(index + 1) % 3]);
        let mut push = |point: [f32; 3]| {
            seen[count] = [half + point[0] / point[2] * span, half - point[1] / point[2] * span];
            count += 1;
        };
        if from[2] >= NEAR {
            push(from);
        }
        if (from[2] >= NEAR) != (to[2] >= NEAR) {
            let share = (NEAR - from[2]) / (to[2] - from[2]);
            push([from[0] + (to[0] - from[0]) * share, from[1] + (to[1] - from[1]) * share, NEAR]);
        }
    }
    let seen = &seen[..count];
    if count < 3 {
        return;
    }
    let bounds = |axis: usize| {
        let (low, high) = seen.iter().fold((f32::MAX, f32::MIN), |(low, high), point| (low.min(point[axis]), high.max(point[axis])));
        (((low - 0.5).ceil() as i32).max(0), ((high - 0.5).floor() as i32).min(side as i32 - 1))
    };
    let ((x0, x1), (y0, y1)) = (bounds(0), bounds(1));
    if x0 > x1 || y0 > y1 {
        return;
    }
    let [a, b, c] = corners.map(Vec3::from);
    let normal = (b - a).cross(c - a);
    let plane = normal.dot(a);
    let along = |index: usize| [seen[(index + 1) % count][0] - seen[index][0], seen[(index + 1) % count][1] - seen[index][1]];
    let winding = (0..count).map(|index| (seen[index], along(index))).map(|(from, along)| from[0] * along[1] - from[1] * along[0]).sum::<f32>().signum();
    let edges: [([f32; 2], [f32; 2], bool); 4] = std::array::from_fn(|index| {
        let (from, along) = (seen[index % count], along(index % count));
        let (across, down) = (winding * along[0], winding * along[1]);
        (from, along, down > 0.0 || down == 0.0 && across > 0.0)
    });
    let edges = &edges[..count];
    for y in y0..=y1 {
        let py = y as f32 + 0.5;
        let rise = (half - py) / span;
        for x in x0..=x1 {
            let px = x as f32 + 0.5;
            let covered = edges.iter().all(|&(from, along, owns_edge)| {
                let turn = winding * (along[0] * (py - from[1]) - along[1] * (px - from[0]));
                turn > 0.0 || turn == 0.0 && owns_edge
            });
            if !covered {
                continue;
            }
            let ray = Vec3::new((px - half) / span, rise, 1.0);
            let slope = normal.dot(ray);
            if slope.abs() < 1e-12 {
                continue;
            }
            let depth = plane / slope * ray.length() / radius;
            let texel = &mut depths[y as usize * side + x as usize];
            *texel = texel.min(depth);
        }
    }
}

enum Reach {
    Out,
    Dark,
    Lit(f32),
}

fn cell_box(corner: [f32; 3], side: f32) -> ([f32; 3], [f32; 3]) {
    let low = corner.map(|at| at - CELL_SLACK);
    (low, low.map(|at| at + side + 2.0 * CELL_SLACK))
}

fn box_reach(lamp: &CellLamp, cube: Option<&Cube>, low: [f32; 3], high: [f32; 3]) -> Reach {
    let nearest = |grown: f32| (0..3).map(|axis| (low[axis] - grown).max(-high[axis] - grown).max(0.0)).map(|gap| gap * gap).sum::<f32>().sqrt();
    let gap = nearest(0.0);
    if gap >= lamp.radius {
        return Reach::Out;
    }
    let light = lamp.most_light(low, high, gap);
    if light < DIM_SLACK * LAMP_SMALLEST {
        return Reach::Dark;
    }
    let lights = cube.zip(lamp.face).is_none_or(|(cube, face)| {
        let farthest = (0..3).map(|axis| low[axis].abs().max(high[axis].abs())).map(|reach| reach * reach).sum::<f32>().sqrt().min(lamp.radius);
        let texel = 2.0 * farthest / face as f32;
        let grown = texel * LOOKUP_OFFSET_TEXELS;
        let depth = (nearest(grown) - texel * LOOKUP_MARGIN_TEXELS - farthest * DEPTH_STEP) / lamp.radius;
        depth <= 0.0 || cube.open_to(low.map(|at| at - grown), high.map(|at| at + grown), depth)
    });
    if lights { Reach::Lit(light) } else { Reach::Dark }
}

fn lit_cells(grid: &LampCells, buckets: &Buckets<u32>, patches: &[PatchBox], (index, lamp): (usize, &CellLamp), vertices: &[[f32; 3]], zones: Option<&ZoneReach>) -> (Vec<(u32, f32)>, u64, [f32; 6], Vec<u32>) {
    let cube = lamp.face.map(|face| Cube::drawn(face as usize, lamp, vertices));
    let blocks = |axis: usize| {
        let cell = |at: f32| (((at - grid.origin[axis]) / grid.cell).floor().max(0.0) as u32).min(grid.dims[axis] - 1);
        cell(lamp.position[axis] - lamp.radius) / 2..=cell(lamp.position[axis] + lamp.radius) / 2
    };
    let corner = |cell: [u32; 3]| -> [f32; 3] { std::array::from_fn(|axis| grid.origin[axis] + cell[axis] as f32 * grid.cell - lamp.position[axis]) };
    let (mut lit, mut in_reach) = (Vec::new(), 0);
    for z in blocks(2) {
        for y in blocks(1) {
            for x in blocks(0) {
                let block = [2 * x, 2 * y, 2 * z];
                let (low, high) = cell_box(corner(block), 2.0 * grid.cell);
                let whole = box_reach(lamp, cube.as_ref(), low, high);
                if matches!(whole, Reach::Out) {
                    continue;
                }
                for child in 0..8u32 {
                    let cell: [u32; 3] = std::array::from_fn(|axis| block[axis] + (child >> axis & 1));
                    if (0..3).any(|axis| cell[axis] >= grid.dims[axis]) {
                        continue;
                    }
                    let (low, high) = cell_box(corner(cell), grid.cell);
                    let reach = box_reach(lamp, cube.as_ref().filter(|_| matches!(whole, Reach::Lit(_))), low, high);
                    if matches!(reach, Reach::Out) {
                        continue;
                    }
                    in_reach += 1;
                    if let (Reach::Lit(_), Reach::Lit(light)) = (&whole, reach) {
                        lit.push((grid.index(cell) as u32, light));
                    }
                }
            }
        }
    }
    let mut near: Vec<u32> = lit.iter().flat_map(|&(cell, _)| buckets.of(cell as usize)).copied().collect();
    near.sort_unstable();
    near.dedup();
    near.retain(|&patch| {
        if zones.is_some_and(|zones| !zones.reaches(index, patch as usize)) {
            return false;
        }
        let patch = &patches[patch as usize];
        let (low, high) = (std::array::from_fn(|axis| patch.low[axis] - lamp.position[axis]), std::array::from_fn(|axis| patch.high[axis] - lamp.position[axis]));
        !patch.faces_away(low, high) && matches!(box_reach(lamp, cube.as_ref(), low, high), Reach::Lit(_))
    });
    (lit, in_reach, cube.as_ref().map_or([1.0; 6], Cube::reach).map(|share| share * lamp.radius), near)
}

fn patch_buckets(grid: &LampCells, patches: &[PatchBox]) -> Buckets<u32> {
    let mut pairs = Vec::new();
    'patches: for (index, patch) in patches.iter().enumerate() {
        let mut span = [(0, 0); 3];
        for (axis, span) in span.iter_mut().enumerate() {
            let cell = |at: f32| ((at - grid.origin[axis]) / grid.cell).floor();
            let (low, high) = (cell(patch.low[axis]), cell(patch.high[axis]));
            if high < 0.0 || low >= grid.dims[axis] as f32 {
                continue 'patches;
            }
            *span = (low.max(0.0) as u32, (high as u32).min(grid.dims[axis] - 1));
        }
        for z in span[2].0..=span[2].1 {
            for y in span[1].0..=span[1].1 {
                for x in span[0].0..=span[0].1 {
                    pairs.push((grid.index([x, y, z]) as u32, index as u32));
                }
            }
        }
    }
    Buckets::of_pairs(grid.dims.iter().product::<u32>() as usize, pairs.iter().copied())
}

pub(super) fn level_bounds(vertices: &[[f32; 3]], patches: &[PatchBox]) -> Bounds {
    let corners = patches.iter().flat_map(|patch| [patch.low, patch.high]);
    Bounds::from_points(vertices.iter().copied().chain(corners).map(Vector::from))
}

pub(super) fn lamp_cells(vertices: &[[f32; 3]], lamps: &[CellLamp], patches: &[PatchBox], smallest_cell: f32, zones: Option<&ZoneReach>, level: Option<Bounds>) -> LampCells {
    if lamps.is_empty() {
        return LampCells { patch_lamps: Buckets { starts: vec![0; patches.len() + 1], ..Buckets::default() }, ..LampCells::default() };
    }
    let mut grid = grid(lamps, level, smallest_cell);
    let buckets = patch_buckets(&grid, patches);
    let lit = super::on_threads(lamps.len(), |lamp| lit_cells(&grid, &buckets, patches, (lamp, &lamps[lamp]), vertices, zones));
    let listed = lit.iter().enumerate().flat_map(|(lamp, (cells, ..))| cells.iter().map(move |&(cell, light)| (cell, (lamp as u32, light))));
    let Buckets { starts, mut items, .. } = Buckets::of_pairs(grid.dims.iter().product::<u32>() as usize, listed);
    let owner = |lamp: u32| lamps[lamp as usize].shadow_owner;
    let mut brightest: FxHashMap<u32, f32> = FxHashMap::default();
    for cell in starts.windows(2) {
        let listed = &mut items[cell[0] as usize..cell[1] as usize];
        brightest.clear();
        for &(lamp, light) in listed.iter() {
            let most = brightest.entry(owner(lamp)).or_insert(light);
            *most = most.max(light);
        }
        // Brightest first, the lamps sharing a shadow together at their brightest one's place: the shader reads it once.
        listed.sort_by(|a, b| brightest[&owner(b.0)].total_cmp(&brightest[&owner(a.0)]).then(owner(a.0).cmp(&owner(b.0))).then(b.1.total_cmp(&a.1)));
    }
    grid.in_reach = lit.iter().map(|(_, in_reach, ..)| in_reach).sum();
    grid.reach = lit.iter().map(|&(_, _, reach, _)| reach).collect();
    grid.lamps = Buckets { starts, items: items.into_iter().map(|(lamp, _)| lamp).collect(), ..Buckets::default() };
    let pairs = lit.iter().enumerate().flat_map(|(lamp, (.., lit_patches))| lit_patches.iter().map(move |&patch| (patch, lamp as u32)));
    grid.patch_lamps = Buckets::of_pairs(patches.len(), pairs);
    for patch in grid.patch_lamps.starts.windows(2) {
        grid.patch_lamps.items[patch[0] as usize..patch[1] as usize].sort_by_key(|&lamp| owner(lamp));
    }
    grid
}

pub(super) const BOOK_WIDTH: usize = 2048;
pub(super) const DECAL_BIN_ROWS: u32 = 257;
/// wgpu's default largest storage binding, 128 MiB.
pub(super) const MOST_BOOK_WORDS: usize = (1 << 27) / 4;

fn list_patch_lamps(lists: &mut Vec<u32>, patch_lamps: &Buckets<u32>, blocks: &[[u32; 2]], most: usize) {
    let patches_start = lists.len();
    let patch_count = patch_lamps.starts.len().saturating_sub(1);
    lists.resize(patches_start + 4 * patch_count, 0);
    for patch in 0..patch_count {
        let mut lamps = patch_lamps.of(patch);
        if lists.len() + lamps.len().next_multiple_of(4) > most {
            lamps = &[];
        }
        let [x, y] = blocks.get(patch).copied().unwrap_or_default();
        let start = lists.len();
        lists[patches_start + 4 * patch..][..4].copy_from_slice(&[x, y, start as u32, lamps.len() as u32]);
        lists.extend_from_slice(lamps);
        lists.resize(start + lamps.len().next_multiple_of(4), u32::MAX);
    }
}

pub(super) fn book_data(cells: &LampCells, records: &[LampRecord], surfaces: &[[u32; 3]], blocks: &[[u32; 2]]) -> BookData {
    let cell_count = cells.lamps.starts.len().saturating_sub(1);
    let mut lists = surfaces.as_flattened().to_vec();
    let patches_start = lists.len();
    list_patch_lamps(&mut lists, &cells.patch_lamps, blocks, MOST_BOOK_WORDS.saturating_sub(2 * cell_count));
    let cells_start = lists.len();
    lists.resize(cells_start + 2 * cell_count, 0);
    for cell in 0..cell_count {
        let lamps = cells.lamps.of(cell);
        if lamps.is_empty() || lists.len() + lamps.len() > MOST_BOOK_WORDS {
            continue;
        }
        let start = lists.len() as u32;
        lists[cells_start + 2 * cell..][..2].copy_from_slice(&[start, lamps.len() as u32]);
        lists.extend_from_slice(lamps);
    }
    let header = BookHeader {
        grid_origin: Vec3::from(cells.origin),
        cell: cells.cell,
        grid_sides: UVec3::from(cells.dims),
        lamp_count: records.len() as u32,
        surfaces_start: 0,
        patches_start: patches_start as u32,
        cells_start: cells_start as u32,
        cached_ready: 0,
    };
    BookData { header, records: records.to_vec(), lists }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lamp_lights_only_patches_in_zones_its_portals_reach() {
        let lamps = [vec![1, 3], Vec::new()];
        let patches = [[14, 14], [3, 3], [0, 0], [14, 3]];
        let reach = ZoneReach { lamps: &lamps, patches: &patches };
        assert_eq!([0, 1, 2, 3].map(|patch| reach.reaches(0, patch)), [false, true, true, true]);
        assert!((0..4).all(|patch| reach.reaches(1, patch)), "a lamp with no zone list keeps every patch");
    }

    fn wall(at: f32) -> Vec<[f32; 3]> {
        vec![[at, -4000.0, -4000.0], [at, 4000.0, -4000.0], [at, 4000.0, 4000.0], [at, -4000.0, -4000.0], [at, 4000.0, 4000.0], [at, -4000.0, 4000.0]]
    }

    fn cells_of(vertices: &[[f32; 3]], face: Option<u32>) -> LampCells {
        let casters: Vec<u32> = (0..vertices.len() as u32).collect();
        lamp_cells(vertices, &[CellLamp { position: [0.0; 3], radius: 1000.0, face, casters: &casters, strength: 1.0, spot: None, shadow_owner: 0 }], &[], 128.0, None, None)
    }

    fn cell_at(cells: &LampCells, point: [f32; 3]) -> usize {
        cells.index(std::array::from_fn(|axis| ((point[axis] - cells.origin[axis]) / cells.cell) as u32))
    }

    #[test]
    fn a_lamp_in_the_open_is_listed_in_every_cell_it_reaches_and_no_other() {
        let cells = cells_of(&[], Some(64));
        assert_eq!(cells.dims, [16, 16, 16]);
        assert_eq!(cells.lamps.of(cell_at(&cells, [10.0, 10.0, 10.0])), [0]);
        assert_eq!(cells.lamps.of(cell_at(&cells, [900.0, 10.0, 10.0])), [0]);
        assert!(cells.lamps.of(cell_at(&cells, [900.0, 900.0, 900.0])).is_empty());
    }

    #[test]
    fn a_cell_lists_its_strongest_lamp_first() {
        let lamp = |x: f32, strength: f32, shadow_owner: u32| CellLamp { position: [x, 0.0, 0.0], radius: 1000.0, face: None, casters: &[], strength, spot: None, shadow_owner };
        let cells = lamp_cells(&[], &[lamp(0.0, 0.5, 0), lamp(0.0, 2.0, 1), lamp(800.0, 1.0, 2)], &[], 128.0, None, None);
        assert_eq!(cells.lamps.of(cell_at(&cells, [10.0, 10.0, 10.0])), [1, 0, 2]);
        assert_eq!(cells.lamps.of(cell_at(&cells, [790.0, 10.0, 10.0])), [2, 1, 0]);
    }

    #[test]
    fn a_cell_lists_a_spot_and_its_fill_together_at_the_spots_place() {
        let spot = spot_record(Vec3::NEG_Z, 0.5, 4.0);
        let fill = LampRecord { position: LAMP_AT + Vec3::X * 20.0, radius: 1000.0, color: Vec3::splat(0.1), ..LampRecord::default() };
        let other = LampRecord { position: LAMP_AT - Vec3::Z * 300.0, radius: 1000.0, color: Vec3::ONE, shadow_owner: 2, ..LampRecord::default() };
        let lamps = [spot, fill, other].map(|record| CellLamp::of(&record, None, &[]));
        let cells = lamp_cells(&[], &lamps, &[], 128.0, None, None);
        assert_eq!(cells.lamps.of(cell_at(&cells, (LAMP_AT - Vec3::Z * 200.0).to_array())), [0, 1, 2]);
    }

    #[test]
    fn a_wall_takes_the_lamp_off_the_cells_behind_it_and_keeps_those_before_and_across_it() {
        let cells = cells_of(&wall(300.0), Some(64));
        assert_eq!(cells.lamps.of(cell_at(&cells, [200.0, 10.0, 10.0])), [0]);
        assert_eq!(cells.lamps.of(cell_at(&cells, [300.0, 10.0, 10.0])), [0]);
        assert_eq!(cells.lamps.of(cell_at(&cells, [-900.0, 10.0, 10.0])), [0]);
        for behind in [[600.0, 10.0, 10.0], [900.0, 10.0, 10.0], [800.0, 300.0, -300.0]] {
            assert!(cells.lamps.of(cell_at(&cells, behind)).is_empty(), "{behind:?}");
        }
    }

    #[test]
    fn a_doorway_lets_the_lamp_into_the_cells_it_shines_on_through_it() {
        let mut vertices = Vec::new();
        for (y0, y1, z0, z1) in [(-4000.0, -100.0, -4000.0, 4000.0), (100.0, 4000.0, -4000.0, 4000.0), (-100.0, 100.0, 100.0, 4000.0), (-100.0, 100.0, -4000.0, -100.0)] {
            vertices.extend([[300.0, y0, z0], [300.0, y1, z0], [300.0, y1, z1], [300.0, y0, z0], [300.0, y1, z1], [300.0, y0, z1]]);
        }
        let cells = cells_of(&vertices, Some(64));
        assert_eq!(cells.lamps.of(cell_at(&cells, [800.0, 10.0, 10.0])), [0]);
        assert!(cells.lamps.of(cell_at(&cells, [800.0, 600.0, 10.0])).is_empty());
    }

    #[test]
    fn cells_tried_eight_at_a_time_come_out_as_each_tried_alone() {
        let vertices = wall(300.0);
        let casters: Vec<u32> = (0..vertices.len() as u32).collect();
        let lamp = CellLamp { position: [37.0, -11.0, 5.0], radius: 1000.0, face: Some(64), casters: &casters, strength: 1.0, spot: None, shadow_owner: 0 };
        let cells = lamp_cells(&vertices, std::slice::from_ref(&lamp), &[], 128.0, None, None);
        let cube = Cube::drawn(64, &lamp, &vertices);
        let mut alone = Vec::new();
        for z in 0..cells.dims[2] {
            for y in 0..cells.dims[1] {
                for x in 0..cells.dims[0] {
                    let corner = std::array::from_fn(|axis| cells.origin[axis] + [x, y, z][axis] as f32 * cells.cell - lamp.position[axis]);
                    let (low, high) = cell_box(corner, cells.cell);
                    if matches!(box_reach(&lamp, Some(&cube), low, high), Reach::Lit(_)) {
                        alone.push(cells.index([x, y, z]));
                    }
                }
            }
        }
        let listed: Vec<usize> = (0..cells.lamps.starts.len() - 1).filter(|&cell| !cells.lamps.of(cell).is_empty()).collect();
        assert!(alone.len() > 100 && alone.len() < cells.lamps.starts.len() - 100, "{}", alone.len());
        assert_eq!(listed, alone);
    }

    fn shader_share(record: &LampRecord, point: Vec3) -> f32 {
        let to_light = record.position - point;
        let x2 = to_light.length_squared() / (record.radius * record.radius);
        if x2 >= 1.0 {
            return 0.0;
        }
        let mut cone = 1.0;
        if record.spot_scale > 0.0 {
            let share = ((-record.spot_axis).dot(to_light / to_light.length().max(0.01)) * record.spot_scale + record.spot_offset).clamp(0.0, 1.0);
            cone = share * share;
        }
        let shown = record.color.map(f32::sqrt) * ((1.0 - x2 * (3.0 - 2.0 * x2.sqrt())) * cone);
        shown.dot(Vec3::from(LUMINANCE))
    }

    const LAMP_AT: Vec3 = Vec3::new(30.0, -20.0, 10.0);

    fn spot_record(along: Vec3, sine: f32, color: f32) -> LampRecord {
        let scale = 1.0 / (1.0 - sine);
        LampRecord { position: LAMP_AT, radius: 1000.0, color: Vec3::splat(color), spot_axis: along, spot_scale: scale, spot_offset: -sine * scale, ..LampRecord::default() }
    }

    #[test]
    fn a_cell_loses_only_a_lamp_the_shader_would_skip_at_every_point_of_it() {
        let point_lamp = LampRecord { position: LAMP_AT, radius: 1000.0, color: Vec3::splat(0.05), ..LampRecord::default() };
        let down = spot_record(Vec3::new(0.2, -0.9, -0.38).normalize(), 0.5, 0.6);
        let narrow = spot_record(Vec3::new(-0.7, 0.1, 0.7).normalize(), 0.875, 1.0);
        for (record, most_listed) in [(point_lamp, 1.0), (down, 0.45), (narrow, 0.2)] {
            let lamp = CellLamp::of(&record, None, &[]);
            let cells = lamp_cells(&[], std::slice::from_ref(&lamp), &[], 128.0, None, None);
            let (mut listed, mut dropped) = (0, 0);
            for index in 0..cells.lamps.starts.len() - 1 {
                let at = [index as u32 % cells.dims[0], index as u32 / cells.dims[0] % cells.dims[1], index as u32 / (cells.dims[0] * cells.dims[1])];
                let corner = Vec3::from(std::array::from_fn(|axis| cells.origin[axis] + at[axis] as f32 * cells.cell));
                if !cells.lamps.of(index).is_empty() {
                    listed += 1;
                    continue;
                }
                dropped += 1;
                for step in 0..125u32 {
                    let inside = Vec3::new((step % 5) as f32, (step / 5 % 5) as f32, (step / 25) as f32) * (cells.cell / 4.0);
                    let share = shader_share(&record, corner + inside);
                    assert!(share < LAMP_SMALLEST, "cell {at:?} lost a lamp that gives {share} at {inside}");
                }
            }
            let share = listed as f32 / (listed + dropped) as f32;
            assert!(listed > 20 && share <= most_listed, "{listed} of {} cells listed", listed + dropped);
        }
    }

    #[test]
    fn a_lamp_without_a_tile_lights_through_walls() {
        let cells = cells_of(&wall(300.0), None);
        assert_eq!(cells.lamps.of(cell_at(&cells, [900.0, 10.0, 10.0])), [0]);
    }

    #[test]
    fn the_cube_holds_the_distance_to_a_wall_over_the_radius() {
        let vertices = wall(300.0);
        let casters: Vec<u32> = (0..6).collect();
        let cube = Cube::drawn(64, &CellLamp { position: [0.0; 3], radius: 1000.0, face: Some(64), casters: &casters, strength: 1.0, spot: None, shadow_owner: 0 }, &vertices);
        let middle = cube.levels[0][32 * 64 + 32];
        assert!((middle - 0.3).abs() < 0.01, "{middle}");
        assert!(cube.levels[0][64 * 64..2 * 64 * 64].iter().all(|&texel| texel == 1.0));
        assert_eq!(cube.levels.len(), 7);
    }

    #[test]
    fn a_face_reaches_as_far_as_the_casters_it_sees_and_a_lamp_without_a_tile_its_radius() {
        let reach = cells_of(&wall(300.0), Some(64)).reach[0];
        assert!(reach[0] > 300.0 && reach[0] < 520.0, "{reach:?}");
        assert_eq!(reach[1], 0.0);
        assert_eq!(cells_of(&wall(300.0), None).reach, [[1000.0; 6]]);
    }

    #[test]
    fn a_grid_too_large_takes_larger_cells() {
        let far = |x: f32| CellLamp { position: [x, 0.0, 0.0], radius: 1000.0, face: None, casters: &[], strength: 1.0, spot: None, shadow_owner: 0 };
        let cells = grid(&[far(0.0), far(200_000.0)], None, 128.0);
        assert_eq!(cells.cell, 256.0);
        assert!(cells.dims[0] <= MOST_CELLS_AN_AXIS);
    }

    #[test]
    fn a_far_reaching_lamp_keeps_the_grid_within_the_level() {
        let far = CellLamp { position: [0.0; 3], radius: 200_000.0, face: None, casters: &[], strength: 1.0, spot: None, shadow_owner: 0 };
        let cells = grid(&[far], Some(level_bounds(&[[-1000.0, -500.0, 0.0], [1000.0, 500.0, 300.0]], &[])), 128.0);
        assert_eq!(cells.cell, 128.0);
        assert_eq!(cells.origin, [-1128.0, -628.0, -128.0]);
        assert_eq!(cells.dims, [18, 10, 5]);
    }

    #[test]
    fn many_wide_lamps_take_larger_cells() {
        let lamps: Vec<_> = std::iter::repeat_with(|| CellLamp { position: [0.0; 3], radius: 4000.0, face: None, casters: &[], strength: 1.0, spot: None, shadow_owner: 0 }).take(40).collect();
        let cells = grid(&lamps, None, 128.0);
        assert_eq!(cells.cell, 256.0);
    }

    #[test]
    fn the_grid_starts_at_the_lowest_reach_of_its_lamps() {
        let lamp = |position: [f32; 3], radius: f32| CellLamp { position, radius, face: None, casters: &[], strength: 1.0, spot: None, shadow_owner: 0 };
        let cells = grid(&[lamp([0.0, 50.0, -10.0], 100.0), lamp([300.0, 0.0, 0.0], 20.0)], None, 128.0);
        assert_eq!(cells.origin, [-100.0, -50.0, -110.0]);
        assert_eq!(cells.dims, [4, 2, 2]);
    }

    #[test]
    fn the_book_points_each_lit_cell_at_its_lamps() {
        let cells = LampCells { origin: [1.0, 2.0, 3.0], cell: 128.0, dims: [2, 1, 1], lamps: Buckets { starts: vec![0, 0, 5], items: vec![0, 1, 1, 0, 1], ..Buckets::default() }, in_reach: 5, reach: Vec::new(), ..LampCells::default() };
        let records = [LampRecord { radius: 7.0, ..LampRecord::default() }, LampRecord { radius: 9.0, ..LampRecord::default() }];
        let book = book_data(&cells, &records, &[], &[]);
        let header = BookHeader { grid_origin: Vec3::new(1.0, 2.0, 3.0), cell: 128.0, grid_sides: UVec3::new(2, 1, 1), lamp_count: 2, ..BookHeader::default() };
        assert_eq!(book.header, header);
        assert_eq!(book.records, records);
        assert_eq!(book.lists, [0, 0, 4, 5, 0, 1, 1, 0, 1]);
    }

    #[test]
    fn the_book_lists_each_patch_lamps_padded_to_four_before_the_cells() {
        let cells = LampCells { dims: [1, 1, 1], lamps: Buckets { starts: vec![0, 0], ..Buckets::default() }, patch_lamps: Buckets { starts: vec![0, 0, 5], items: vec![0, 1, 2, 3, 4], ..Buckets::default() }, ..LampCells::default() };
        let book = book_data(&cells, &[LampRecord::default()], &[[0, 2, 0]], &[[0, 0], [36, 18]]);
        assert_eq!((book.header.surfaces_start, book.header.patches_start, book.header.cells_start), (0, 3, 19));
        assert_eq!(book.lists[..11], [0, 2, 0, 0, 0, 11, 0, 36, 18, 11, 5]);
        assert_eq!(book.lists[11..], [0, 1, 2, 3, 4, u32::MAX, u32::MAX, u32::MAX, 0, 0]);
    }

    #[test]
    fn a_patch_list_that_would_pass_the_cap_is_left_empty() {
        let patch_lamps = Buckets { starts: vec![0, 5, 8], items: (0..8).collect(), ..Buckets::default() };
        let mut lists = vec![9];
        list_patch_lamps(&mut lists, &patch_lamps, &[[1, 2], [3, 4]], 17);
        assert_eq!(lists, [9, 1, 2, 9, 5, 3, 4, 17, 0, 0, 1, 2, 3, 4, u32::MAX, u32::MAX, u32::MAX]);
    }

    fn patch(center: [f32; 3], normal: [f32; 3], sides: Sides) -> PatchBox {
        let half = [16.0, 144.0, 144.0];
        PatchBox { low: std::array::from_fn(|axis| center[axis] - half[axis]), high: std::array::from_fn(|axis| center[axis] + half[axis]), normal, sides }
    }

    #[test]
    fn a_patch_lists_the_lamps_sharing_a_shadow_together() {
        let at = |x: f32, owner: u32| CellLamp { position: [x, 0.0, 0.0], radius: 2000.0, face: None, casters: &[], strength: 1.0, spot: None, shadow_owner: owner };
        let lamps = [at(0.0, 0), at(10.0, 1), at(20.0, 0)];
        let cells = lamp_cells(&[], &lamps, &[patch([300.0, 0.0, 0.0], TOWARD, Sides::One)], 128.0, None, None);
        assert_eq!(cells.patch_lamps.of(0), [0, 2, 1]);
    }

    fn lit_patches(vertices: &[[f32; 3]], patches: &[PatchBox]) -> Vec<usize> {
        let casters: Vec<u32> = (0..vertices.len() as u32).collect();
        let cells = lamp_cells(vertices, &[CellLamp { position: [0.0; 3], radius: 2000.0, face: Some(64), casters: &casters, strength: 1.0, spot: None, shadow_owner: 0 }], patches, 128.0, None, None);
        assert_eq!(cells.patch_lamps.starts.len(), patches.len() + 1);
        (0..patches.len()).filter(|&patch| cells.patch_lamps.of(patch) == [0]).collect()
    }

    const TOWARD: [f32; 3] = [-1.0, 0.0, 0.0];
    const AWAY: [f32; 3] = [1.0, 0.0, 0.0];

    #[test]
    fn a_patch_in_the_open_is_lit_unless_its_one_side_faces_away() {
        let at = [300.0, 0.0, 0.0];
        let patches = [patch(at, TOWARD, Sides::One), patch(at, AWAY, Sides::One), patch(at, AWAY, Sides::Two), patch([2500.0, 0.0, 0.0], TOWARD, Sides::One)];
        assert_eq!(lit_patches(&[], &patches), [0, 2]);
    }

    #[test]
    fn a_wall_keeps_the_lamp_off_the_patches_behind_it() {
        let patches = [patch([200.0, 0.0, 0.0], TOWARD, Sides::One), patch([300.0, 0.0, 0.0], TOWARD, Sides::One), patch([600.0, 0.0, 0.0], TOWARD, Sides::One)];
        assert_eq!(lit_patches(&wall(300.0), &patches), [0, 1]);
    }

    #[test]
    fn a_doorway_lets_the_lamp_onto_the_patches_it_shines_on_through_it() {
        let mut vertices = Vec::new();
        for (y0, y1, z0, z1) in [(-4000.0, -100.0, -4000.0, 4000.0), (100.0, 4000.0, -4000.0, 4000.0), (-100.0, 100.0, 100.0, 4000.0), (-100.0, 100.0, -4000.0, -100.0)] {
            vertices.extend([[300.0, y0, z0], [300.0, y1, z0], [300.0, y1, z1], [300.0, y0, z0], [300.0, y1, z1], [300.0, y0, z1]]);
        }
        let patches = [patch([800.0, 0.0, 0.0], TOWARD, Sides::One), patch([800.0, 700.0, 0.0], TOWARD, Sides::One)];
        assert_eq!(lit_patches(&vertices, &patches), [0]);
    }
}
