use std::sync::atomic::{AtomicU64, Ordering};

use bevy::math::{UVec3, Vec3};
use p2_math::{Bounds, Vector};
use rustc_hash::FxHashMap;

use super::atlas::{FACE_AXES, GUARD_TEXELS, NEAR, face_texels};
use super::book::{BookData, BookHeader, LampRecord};
use super::grid::PatchBox;
use super::{LampFalloff, SOFTER_LIGHT_SIZE};
use crate::lighting::display_luminance;

const MOST_CELLS: u64 = 1 << 22;
const MOST_PAIRS: u64 = 1 << 23;
/// The shader takes a cell's place apart from 10 bits an axis.
const MOST_CELLS_AN_AXIS: u32 = 1023;
const LOOKUP_OFFSET_TEXELS: f32 = 1.5;
const LOOKUP_MARGIN_TEXELS: f32 = 4.5;
const LOOKUP_REACH_TEXELS: f32 = 1.0;
const DEPTH_STEP: f32 = 0.001;
const LAMP_SMALLEST: f32 = 0.01;
const DIM_SLACK: f32 = 0.9;
const CELL_SLACK: f32 = 0.5;
const TILE_TEXELS: usize = 16;
const BOUND_SLACK: f32 = 1e-4;

pub(super) struct CellLamp<'a> {
    pub(crate) position: [f32; 3],
    pub(crate) falloff: LampFalloff,
    pub(crate) strength: f32,
    pub(crate) shadow_owner: u32,
    pub(crate) shadow: Option<CellShadow<'a>>,
}

pub(super) struct CellShadow<'a> {
    pub(crate) side: u32,
    pub(crate) reach: f32,
    pub(crate) margin: f32,
    pub(crate) casters: &'a [u32],
}

impl<'a> CellLamp<'a> {
    pub(super) fn of(record: &LampRecord, unit: u32, casters: Option<&'a [u32]>) -> Self {
        let strength = display_luminance(record.color);
        let spot = (record.spot_scale > 0.0).then(|| (record.spot_axis, -record.spot_offset / record.spot_scale));
        let shadow = casters.map(|casters| CellShadow { side: face_texels(unit, record.shadow_reach), reach: record.shadow_reach, margin: SOFTER_LIGHT_SIZE * record.shadow_size, casters });
        Self { position: record.position.to_array(), falloff: LampFalloff { range: record.radius, spot }, strength, shadow_owner: record.shadow_owner, shadow }
    }
}

fn zone_mask(zones: &[u8]) -> [u32; 8] {
    if zones.is_empty() {
        return [u32::MAX; 8];
    }
    zones.iter().fold([1, 0, 0, 0, 0, 0, 0, 0], |mut mask, &zone| {
        mask[usize::from(zone / 32)] |= 1 << (zone % 32);
        mask
    })
}

#[derive(Default, Debug, PartialEq)]
pub(super) struct Buckets<T> {
    pub(super) starts: Vec<u32>,
    pub(super) items: Vec<T>,
}

impl<T: Copy + Default> Buckets<T> {
    pub(super) fn of_pairs(buckets: usize, pairs: impl Iterator<Item = (u32, T)> + Clone) -> Self {
        let mut starts = vec![0; buckets + 1];
        for (bucket, _) in pairs.clone() {
            starts[bucket as usize + 1] += 1;
        }
        for bucket in 0..buckets {
            starts[bucket + 1] += starts[bucket];
        }
        let mut filled = starts.clone();
        let mut items = vec![T::default(); starts[buckets] as usize];
        for (bucket, item) in pairs {
            let slot = &mut filled[bucket as usize];
            items[*slot as usize] = item;
            *slot += 1;
        }
        Self { starts, items }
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
    pub(crate) origin: [f32; 3],
    pub(crate) cell: f32,
    pub(crate) dims: [u32; 3],
    pub(crate) lamps: Buckets<u32>,
    pub(crate) in_reach: u64,
}

impl LampCells {
    fn index(&self, [x, y, z]: [u32; 3]) -> usize {
        ((z * self.dims[1] + y) * self.dims[0] + x) as usize
    }
}

fn grid(lamps: &[CellLamp], level: Option<Bounds>, smallest_cell: f32) -> LampCells {
    let reach = lamps.iter().fold(Bounds::EMPTY, |bounds, lamp| {
        let at = Vector::from(lamp.position);
        bounds.union(Bounds { min: at.map(|c| c - lamp.falloff.range), max: at.map(|c| c + lamp.falloff.range) })
    });
    let Bounds { min: low, max: high } = if let Some(level) = level.filter(|level| level.overlaps(reach)) {
        Bounds { min: Vector::from(std::array::from_fn(|axis| reach.min[axis].max(level.min[axis] - smallest_cell))), max: Vector::from(std::array::from_fn(|axis| reach.max[axis].min(level.max[axis] + smallest_cell))) }
    } else {
        reach
    };
    let mut cell = smallest_cell;
    loop {
        let dims: [u32; 3] = std::array::from_fn(|axis| ((high[axis] - low[axis]) / cell).ceil().max(1.0) as u32);
        if dims.iter().all(|&side| side <= MOST_CELLS_AN_AXIS) && dims.iter().map(|&side| u64::from(side)).product::<u64>() <= MOST_CELLS {
            return LampCells { origin: low.into(), cell, dims, ..LampCells::default() };
        }
        cell *= 2.0;
    }
}

struct Cube {
    side: usize,
    levels: Vec<Vec<f32>>,
    position: Vec3,
    reach: f32,
    margin: f32,
}

impl Cube {
    fn drawn(owner: &CellLamp, vertices: &[[f32; 3]]) -> Option<Self> {
        let shadow = owner.shadow.as_ref()?;
        let side = shadow.side as usize;
        let mut depths = vec![1.0; 6 * side * side];
        let tiles = side.div_ceil(TILE_TEXELS);
        let mut bounds = vec![1.0; 6 * tiles * tiles];
        let mut triangles: Vec<[[f32; 3]; 3]> = shadow
            .casters
            .as_chunks::<3>()
            .0
            .iter()
            .map(|corners| std::array::from_fn(|corner| std::array::from_fn(|axis| vertices[corners[corner] as usize][axis] - owner.position[axis])))
            .collect();
        triangles.sort_by(|a, b| nearest_corner(a).total_cmp(&nearest_corner(b)));
        for triangle in &triangles {
            for (face, axes) in FACE_AXES.iter().enumerate() {
                let (face_depths, face_bounds) = (&mut depths[face * side * side..(face + 1) * side * side], &mut bounds[face * tiles * tiles..(face + 1) * tiles * tiles]);
                draw_triangle(face_depths, face_bounds, side, triangle.map(|point| axes.map(|axis| Vec3::from(point).dot(Vec3::from(axis)))), shadow.reach);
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
        Some(Self { side, levels, position: Vec3::from(owner.position), reach: shadow.reach, margin: shadow.margin })
    }

    fn open_to(&self, low: Vec3, high: Vec3, depth: f32) -> bool {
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

fn nearest_corner(triangle: &[[f32; 3]; 3]) -> f32 {
    triangle.iter().map(|&corner| Vec3::from(corner).length_squared()).fold(f32::MAX, f32::min)
}

fn draw_triangle(depths: &mut [f32], squares: &mut [f32], side: usize, corners: [[f32; 3]; 3], radius: f32) {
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
    let inside = |x: i32, y: i32| {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        edges.iter().all(|&(from, along, owns_edge)| {
            let turn = winding * (along[0] * (py - from[1]) - along[1] * (px - from[0]));
            turn > 0.0 || turn == 0.0 && owns_edge
        })
    };
    let boxed = Vec3::from(std::array::from_fn(|axis| corners.iter().map(|corner| corner[axis].max(0.0)).fold(f32::MAX, f32::min) + corners.iter().map(|corner| corner[axis].min(0.0)).fold(f32::MIN, f32::max)));
    let nearest = (plane.abs() / normal.length()).max(boxed.length()) / radius * (1.0 - BOUND_SLACK);
    let farthest = corners.iter().map(|&corner| Vec3::from(corner).length()).fold(0.0, f32::max) / radius * (1.0 + BOUND_SLACK);
    let (tile, tiles, last_texel) = (TILE_TEXELS as i32, side.div_ceil(TILE_TEXELS), side as i32 - 1);
    let at = |tile_x: i32, tile_y: i32| tile_y as usize * tiles + tile_x as usize;
    let mut every_texel_written = true;
    for tile_y in y0 / tile..=y1 / tile {
        let open = |squares: &[f32], tile_x: i32| nearest < squares[at(tile_x, tile_y)];
        if !(x0 / tile..=x1 / tile).any(|tile_x| open(squares, tile_x)) {
            continue;
        }
        for y in (tile_y * tile).max(y0)..=(tile_y * tile + tile - 1).min(y1) {
            let py = y as f32 + 0.5;
            let rise = (half - py) / span;
            let Some((first, last)) = row_span(x0, x1, row_guess(edges, winding, py), |x| inside(x, y)) else { continue };
            let row = &mut depths[y as usize * side..][..side];
            let mut x = first;
            while x <= last {
                let end = ((x / tile + 1) * tile - 1).min(last);
                if open(squares, x / tile) {
                    // Branch-free, so the compiler can work several texels at once.
                    for (texel, x) in row[x as usize..=end as usize].iter_mut().zip(x..) {
                        let ray = Vec3::new((x as f32 + 0.5 - half) / span, rise, 1.0);
                        let slope = normal.dot(ray);
                        let flat = slope.abs() < 1e-12;
                        every_texel_written &= !flat;
                        let depth = plane / slope * ray.length() / radius;
                        *texel = if flat { *texel } else { texel.min(depth) };
                    }
                }
                x = end + 1;
            }
        }
        if !every_texel_written {
            continue;
        }
        for tile_x in x0 / tile..=x1 / tile {
            let (left, right) = (tile_x * tile, (tile_x * tile + tile - 1).min(last_texel));
            let (top, bottom) = (tile_y * tile, (tile_y * tile + tile - 1).min(last_texel));
            if [(left, top), (right, top), (left, bottom), (right, bottom)].iter().all(|&(x, y)| inside(x, y)) {
                let bound = &mut squares[at(tile_x, tile_y)];
                *bound = bound.min(farthest);
            }
        }
    }
}

fn row_guess(edges: &[([f32; 2], [f32; 2], bool)], winding: f32, py: f32) -> (i32, i32) {
    let (low, high) = edges.iter().fold((f32::MIN, f32::MAX), |(low, high), &(from, along, _)| {
        let rate = winding * along[1];
        let at = from[0] + along[0] * (py - from[1]) / along[1];
        if rate > 0.0 {
            (low, high.min(at))
        } else if rate < 0.0 {
            (low.max(at), high)
        } else {
            (low, high)
        }
    });
    ((low - 0.5).ceil() as i32, (high - 0.5).floor() as i32)
}

fn row_span(x0: i32, x1: i32, (first, last): (i32, i32), covered: impl Fn(i32) -> bool) -> Option<(i32, i32)> {
    let (first, last) = (first.clamp(x0, x1), last.clamp(x0, x1));
    let (mut first, mut last) = match (covered(first), covered(last)) {
        (true, true) => (first.min(last), first.max(last)),
        (true, false) => (first, first),
        (false, true) => (last, last),
        (false, false) => {
            let seed = (x0..=x1).find(|&x| covered(x))?;
            (seed, seed)
        }
    };
    while first > x0 && covered(first - 1) {
        first -= 1;
    }
    while last < x1 && covered(last + 1) {
        last += 1;
    }
    Some((first, last))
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

fn box_gap(low: Vec3, high: Vec3, grown: f32) -> f32 {
    (low - grown).max(-high - grown).max(Vec3::ZERO).length()
}

fn box_reach(lamp: &CellLamp, cube: Option<&Cube>, low: [f32; 3], high: [f32; 3]) -> Reach {
    if box_gap(low.into(), high.into(), 0.0) >= lamp.falloff.range {
        return Reach::Out;
    }
    let light = lamp.strength * lamp.falloff.at_box(low.into(), high.into());
    if light < DIM_SLACK * LAMP_SMALLEST {
        return Reach::Dark;
    }
    let lights = cube.is_none_or(|cube| {
        let apart = Vec3::from(lamp.position) - cube.position;
        let (low, high) = (Vec3::from(low) + apart, Vec3::from(high) + apart);
        let farthest = low.abs().max(high.abs()).length();
        if farthest >= cube.reach && apart.length() + lamp.falloff.range > cube.reach {
            return true;
        }
        let farthest = farthest.min(cube.reach);
        let texel = 2.0 * farthest / cube.side as f32;
        let grown = texel * LOOKUP_OFFSET_TEXELS + cube.margin;
        let depth = (box_gap(low, high, grown) - texel * LOOKUP_MARGIN_TEXELS - farthest * DEPTH_STEP) / cube.reach;
        depth <= 0.0 || cube.open_to(low - grown, high + grown, depth)
    });
    if lights { Reach::Lit(light) } else { Reach::Dark }
}

fn lit_cells(grid: &LampCells, lamp: &CellLamp, cube: Option<&Cube>) -> (Vec<(u32, f32)>, u64) {
    let blocks = |axis: usize| {
        let cell = |at: f32| (((at - grid.origin[axis]) / grid.cell).floor().max(0.0) as u32).min(grid.dims[axis] - 1);
        cell(lamp.position[axis] - lamp.falloff.range) / 2..=cell(lamp.position[axis] + lamp.falloff.range) / 2
    };
    let corner = |cell: [u32; 3]| -> [f32; 3] { std::array::from_fn(|axis| grid.origin[axis] + cell[axis] as f32 * grid.cell - lamp.position[axis]) };
    let (mut lit, mut in_reach) = (Vec::new(), 0);
    for z in blocks(2) {
        for y in blocks(1) {
            for x in blocks(0) {
                let block = [2 * x, 2 * y, 2 * z];
                let (low, high) = cell_box(corner(block), 2.0 * grid.cell);
                let whole = box_reach(lamp, cube, low, high);
                if matches!(whole, Reach::Out) {
                    continue;
                }
                for child in 0..8u32 {
                    let cell: [u32; 3] = std::array::from_fn(|axis| block[axis] + (child >> axis & 1));
                    if (0..3).any(|axis| cell[axis] >= grid.dims[axis]) {
                        continue;
                    }
                    let (low, high) = cell_box(corner(cell), grid.cell);
                    let reach = box_reach(lamp, cube.filter(|_| matches!(whole, Reach::Lit(_))), low, high);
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
    (lit, in_reach)
}

pub(super) fn level_bounds(vertices: &[[f32; 3]], patches: &[PatchBox]) -> Bounds {
    let corners = patches.iter().flat_map(|patch| [patch.low, patch.high]);
    Bounds::from_points(vertices.iter().copied().chain(corners).map(Vector::from))
}

pub(super) fn lamp_cells(vertices: &[[f32; 3]], lamps: &[CellLamp], smallest_cell: f32, level: Option<Bounds>) -> LampCells {
    if lamps.is_empty() {
        return LampCells::default();
    }
    let sharing = Buckets::of_pairs(lamps.len(), (0u32..).zip(lamps).map(|(lamp, cell_lamp)| (cell_lamp.shadow_owner, lamp)));
    let mut cell = smallest_cell;
    let (mut grid, lit) = loop {
        let grid = grid(lamps, level, cell);
        let kept = AtomicU64::new(0);
        let lit = super::on_threads(lamps.len(), |owner| {
            if kept.load(Ordering::Relaxed) > MOST_PAIRS {
                return Vec::new();
            }
            let cube = Cube::drawn(&lamps[owner], vertices);
            sharing
                .of(owner)
                .iter()
                .map(|&lamp| {
                    let (cells, in_reach) = lit_cells(&grid, &lamps[lamp as usize], cube.as_ref());
                    kept.fetch_add(cells.len() as u64, Ordering::Relaxed);
                    (lamp, cells, in_reach)
                })
                .collect()
        });
        if kept.into_inner() <= MOST_PAIRS {
            break (grid, lit);
        }
        cell = 2.0 * grid.cell;
    };
    let listed = lit.iter().flatten().flat_map(|(lamp, cells, _)| cells.iter().map(move |&(cell, light)| (cell, (*lamp, light))));
    let Buckets { starts, mut items } = Buckets::of_pairs(grid.dims.iter().product::<u32>() as usize, listed);
    let owner = |lamp: u32| lamps[lamp as usize].shadow_owner;
    let mut brightest: FxHashMap<u32, f32> = FxHashMap::default();
    for cell in starts.windows(2) {
        let listed = &mut items[cell[0] as usize..cell[1] as usize];
        brightest.clear();
        for &(lamp, light) in listed.iter() {
            let most = brightest.entry(owner(lamp)).or_insert(light);
            *most = most.max(light);
        }
        listed.sort_by(|a, b| brightest[&owner(b.0)].total_cmp(&brightest[&owner(a.0)]).then(owner(a.0).cmp(&owner(b.0))).then(b.1.total_cmp(&a.1)));
    }
    grid.in_reach = lit.iter().flatten().map(|(.., in_reach)| in_reach).sum();
    grid.lamps = Buckets { starts, items: items.into_iter().map(|(lamp, _)| lamp).collect() };
    grid
}

pub(super) const BOOK_WIDTH: usize = 2048;
pub(super) const DECAL_BIN_ROWS: u32 = 257;
/// wgpu's default largest storage binding, 128 MiB.
pub(super) const MOST_BOOK_WORDS: usize = (1 << 27) / 4;
const PATCH_BACK_ZONE_SHIFT: u32 = 8;
pub(super) const CELL_BLOCK: u32 = 4;
const BLOCK_CELLS: u32 = CELL_BLOCK * CELL_BLOCK * CELL_BLOCK;

pub(super) fn cell_word(header: &BookHeader, at: UVec3, word: impl Fn(u32) -> Option<u32>) -> Option<u32> {
    let blocks = (header.grid_sides + CELL_BLOCK - 1) / CELL_BLOCK;
    let (block, inner) = (at / CELL_BLOCK, at % CELL_BLOCK);
    let first = word(header.cells_start + (block.z * blocks.y + block.y) * blocks.x + block.x)?;
    (first != 0).then(|| first + 2 * ((inner.z * CELL_BLOCK + inner.y) * CELL_BLOCK + inner.x))
}

pub(super) fn book_data(cells: &LampCells, records: &[LampRecord], surfaces: &[[u32; 3]], lamp_zones: &[Vec<u8>], patch_zones: &[[u8; 2]]) -> BookData {
    let mut lists = surfaces.as_flattened().to_vec();
    let patches_start = lists.len();
    lists.extend(patch_zones.iter().map(|&[front, back]| u32::from(front) | u32::from(back) << PATCH_BACK_ZONE_SHIFT));
    let cells_start = lists.len();
    let dims = UVec3::from(cells.dims);
    let blocks = (dims + CELL_BLOCK - 1) / CELL_BLOCK;
    let block_count = blocks.element_product();
    lists.resize(cells_start + block_count as usize, 0);
    for block in 0..block_count {
        let corner = UVec3::new(block % blocks.x, block / blocks.x % blocks.y, block / (blocks.x * blocks.y)) * CELL_BLOCK;
        let listed: Vec<(u32, &[u32])> = (0..BLOCK_CELLS)
            .filter_map(|inner| {
                let at = corner + UVec3::new(inner % CELL_BLOCK, inner / CELL_BLOCK % CELL_BLOCK, inner / (CELL_BLOCK * CELL_BLOCK));
                let lamps = at.cmplt(dims).all().then(|| cells.lamps.of(((at.z * dims.y + at.y) * dims.x + at.x) as usize))?;
                (!lamps.is_empty()).then_some((inner, lamps))
            })
            .collect();
        if listed.is_empty() || lists.len() + 2 * BLOCK_CELLS as usize > MOST_BOOK_WORDS {
            continue;
        }
        let first = lists.len();
        lists[cells_start + block as usize] = first as u32;
        lists.resize(first + 2 * BLOCK_CELLS as usize, 0);
        for (inner, lamps) in listed {
            if lists.len() + lamps.len() > MOST_BOOK_WORDS {
                continue;
            }
            let start = lists.len() as u32;
            lists[first + 2 * inner as usize..][..2].copy_from_slice(&[start, lamps.len() as u32]);
            lists.extend_from_slice(lamps);
        }
    }
    let header = BookHeader {
        grid_origin: Vec3::from(cells.origin),
        cell: cells.cell,
        grid_sides: UVec3::from(cells.dims),
        lamp_count: records.len() as u32,
        surfaces_start: 0,
        patches_start: patches_start as u32,
        cells_start: cells_start as u32,
    };
    BookData { header, records: records.to_vec(), zone_masks: lamp_zones.iter().map(|zones| zone_mask(zones)).collect(), lists }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/lighting/lamps/cells.rs"]
mod tests;
