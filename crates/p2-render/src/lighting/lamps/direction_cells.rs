use std::sync::LazyLock;

use bevy::math::{Mat3, UVec4, Vec3};

use super::cells::{BOOK_WIDTH, DIRECTION_CELLS_FROM_END, TILES_FROM_END};
use super::movers::{MOST_MOVER_TILES, MoverTile};

const MOST_SLOTS: usize = (DIRECTION_CELLS_FROM_END - TILES_FROM_END) as usize * BOOK_WIDTH * 4;
const _: () = assert!(2 * MOST_MOVER_TILES <= BOOK_WIDTH);
const REACH_WIDENING: f32 = 1.4143;
const FACES: usize = 6;
const SIDES: [usize; 3] = [2, 4, 8];
const MOST_TILES_FOR_SIDE: [usize; 2] = [4, 32];
const ROUNDING: f32 = 1e-3;
const FACE_SLACK: f32 = 1e-3;

static CAPS: LazyLock<[Vec<Cap>; 3]> = LazyLock::new(|| SIDES.map(cell_caps));
static FACE_CAPS: LazyLock<[[Cap; FACES]; 3]> = LazyLock::new(|| std::array::from_fn(|level| face_caps(&CAPS[level], SIDES[level])));

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LampRange {
    pub(super) lamp: u32,
    first: u32,
    count: u32,
    cells: u32,
    side: u32,
}

impl LampRange {
    pub(super) fn held(&self) -> UVec4 {
        UVec4::new(self.first, self.count, self.cells, self.side)
    }
}

pub(super) fn lamp_ranges(tiles: &[MoverTile]) -> impl Iterator<Item = LampRange> + '_ {
    let mut first = 0;
    tiles.chunk_by(|a, b| a.lamp == b.lamp).map(move |run| {
        let range = LampRange { lamp: run[0].lamp, first, count: run.len() as u32, cells: 0, side: 0 };
        first += range.count;
        range
    })
}

/// Per lamp: a start slot per cube-face cell and one end slot, then the cells' tile numbers, four per texel.
#[derive(Clone, Default)]
pub(super) struct DirectionCells {
    pub(super) rows: Vec<[f32; 4]>,
    pub(super) ranges: Vec<LampRange>,
}

#[derive(Default)]
pub(super) struct CellScratch {
    made_from: Vec<u32>,
    listed: Vec<(u32, u32)>,
    starts: Vec<u32>,
    pub(super) names: usize,
}

struct Cap {
    centre: Vec3,
    cos: f32,
    sin: f32,
}

impl Cap {
    fn meets(&self, axis: Vec3, (sin, cos): (f32, f32)) -> bool {
        axis.dot(self.centre) >= cos * self.cos - sin * self.sin
    }
}

fn face_view(v: Vec3, face: usize) -> Vec3 {
    match face {
        0 => Vec3::new(-v.z, v.y, v.x),
        1 => Vec3::new(v.z, v.y, -v.x),
        2 => Vec3::new(v.x, -v.z, v.y),
        3 => Vec3::new(v.x, v.z, -v.y),
        4 => v,
        _ => Vec3::new(-v.x, v.y, -v.z),
    }
}

fn from_face(face: usize) -> Mat3 {
    Mat3::from_cols(face_view(Vec3::X, face), face_view(Vec3::Y, face), face_view(Vec3::Z, face)).transpose()
}

fn cell_caps(side: usize) -> Vec<Cap> {
    let edge = |at: usize| 2.0 * at as f32 / side as f32 - 1.0;
    (0..FACES * side * side)
        .map(|cell| {
            let (back, row, column) = (from_face(cell / (side * side)), cell / side % side, cell % side);
            let corners = [(column, row), (column + 1, row), (column, row + 1), (column + 1, row + 1)].map(|(u, v)| (back * Vec3::new(edge(u), edge(v), 1.0)).normalize());
            let centre = corners.iter().sum::<Vec3>().normalize();
            let cos = corners.iter().map(|corner| corner.dot(centre)).fold(1.0, f32::min);
            Cap { centre, cos, sin: (1.0 - cos * cos).max(0.0).sqrt() }
        })
        .collect()
}

fn face_caps(cells: &[Cap], side: usize) -> [Cap; FACES] {
    std::array::from_fn(|face| {
        let centre = from_face(face) * Vec3::Z;
        let reach = cells[face * side * side..][..side * side].iter().map(|cell| centre.dot(cell.centre).acos() + cell.cos.acos()).fold(0.0, f32::max) + FACE_SLACK;
        let (sin, cos) = reach.sin_cos();
        Cap { centre, cos, sin }
    })
}

pub(super) fn direction_cells(tiles: &[MoverTile], out: &mut DirectionCells, scratch: &mut CellScratch) -> bool {
    let tiles = &tiles[..tiles.len().min(MOST_MOVER_TILES)];
    let inputs = || tiles.iter().flat_map(|tile| [tile.lamp, tile.axis.x.to_bits(), tile.axis.y.to_bits(), tile.axis.z.to_bits(), tile.tan_half.to_bits()]);
    let CellScratch { made_from, listed, starts, names } = scratch;
    if made_from.iter().copied().eq(inputs()) {
        return false;
    }
    made_from.clear();
    made_from.extend(inputs());
    let DirectionCells { rows, ranges } = out;
    rows.clear();
    ranges.clear();
    *names = 0;
    let mut used = 0;
    for mut range in lamp_ranges(tiles) {
        let level = MOST_TILES_FOR_SIDE.iter().filter(|&&most| range.count as usize > most).count();
        let (caps, per_face) = (&CAPS[level], SIDES[level] * SIDES[level]);
        listed.clear();
        for (at, tile) in (range.first..).zip(&tiles[range.first as usize..][..range.count as usize]) {
            let cone = ((REACH_WIDENING * tile.tan_half).atan() + ROUNDING).sin_cos();
            for (face, _) in FACE_CAPS[level].iter().enumerate().filter(|(_, outer)| outer.meets(tile.axis, cone)) {
                let first = face * per_face;
                listed.extend(caps[first..][..per_face].iter().zip(first as u32..).filter(|(cap, _)| cap.meets(tile.axis, cone)).map(|(_, cell)| (cell, at)));
            }
        }
        *names += listed.len();
        let names_from = used + caps.len() + 1;
        if names_from + listed.len() <= MOST_SLOTS {
            rows.resize((names_from + listed.len()).div_ceil(4), [0.0; 4]);
            let mut put = |slot: usize, value: u32| rows[slot / 4][slot % 4] = value as f32;
            starts.clear();
            starts.resize(caps.len() + 1, 0);
            for &(cell, _) in listed.iter() {
                starts[cell as usize + 1] += 1;
            }
            let mut running = names_from as u32;
            for (slot, start) in (used..).zip(starts.iter_mut()) {
                running += *start;
                *start = running;
                put(slot, running);
            }
            for &(cell, tile) in listed.iter() {
                put(starts[cell as usize] as usize, tile);
                starts[cell as usize] += 1;
            }
            (range.cells, range.side) = (used as u32, SIDES[level] as u32);
            used = names_from + listed.len();
        }
        ranges.push(range);
    }
    true
}

#[cfg(test)]
mod tests {
    use bevy::math::{UVec2, Vec2};

    use super::super::movers::{Drawn, WIDEST_TILE};
    use super::*;
    use crate::gpu::shaders::shader_const;

    const SHADER: &str = concat!(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_tiles.wesl")), include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_movers.wesl")));

    fn shader_lines(name: &str) -> Vec<&'static str> {
        let head = format!("fn {name}(");
        let lines: Vec<&str> = SHADER.lines().skip_while(|line| !line.starts_with(&head)).skip(1).take_while(|&line| line != "}").map(str::trim).collect();
        assert!(!lines.is_empty(), "no fn {name} in the shader");
        lines
    }

    fn cube_face(direction: Vec3) -> usize {
        let m = direction.abs();
        if m.x >= m.y && m.x >= m.z {
            return if direction.x > 0.0 { 0 } else { 1 };
        }
        if m.y >= m.z {
            return if direction.y > 0.0 { 2 } else { 3 };
        }
        if direction.z > 0.0 { 4 } else { 5 }
    }

    fn cell_of(direction: Vec3, side: usize) -> usize {
        let face = cube_face(direction);
        let seen = face_view(direction, face);
        let at = ((seen.truncate() / seen.z * 0.5 + 0.5) * side as f32).as_uvec2().min(UVec2::splat(side as u32 - 1));
        (face * side + at.y as usize) * side + at.x as usize
    }

    fn tested(cells: &DirectionCells, lamp: u32, direction: Vec3) -> Vec<u32> {
        let Some(range) = cells.ranges.iter().find(|range| range.lamp == lamp) else { return Vec::new() };
        if range.side == 0 {
            return (range.first..range.first + range.count).collect();
        }
        let slot = |at: u32| cells.rows[at as usize / 4][at as usize % 4] as u32;
        let cell = range.cells + cell_of(direction, range.side as usize) as u32;
        (slot(cell)..slot(cell + 1)).map(slot).collect()
    }

    fn in_cone(tile: &MoverTile, direction: Vec3) -> bool {
        let along = direction.dot(tile.axis);
        let reach = along * tile.tan_half * REACH_WIDENING;
        along > 0.0 && direction.length_squared() - along * along <= reach * reach
    }

    fn tile(lamp: u32, axis: Vec3, tan_half: f32) -> MoverTile {
        MoverTile { mover: 0, lamp, lamp_at: Vec3::ZERO, lamp_radius: 1000.0, axis, tan_half, near: 0.0, x: 0, y: 0, size: 64, fade: 1.0, drawn: Drawn::Again }
    }

    fn random() -> impl FnMut() -> f32 {
        let mut seed = 7u32;
        move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 16_777_216.0
        }
    }

    fn random_axis(next: &mut impl FnMut() -> f32) -> Vec3 {
        Vec3::new(next() - 0.5, next() - 0.5, next() - 0.5).try_normalize().unwrap_or(Vec3::NEG_Y)
    }

    fn built(tiles: &[MoverTile]) -> DirectionCells {
        let mut cells = DirectionCells::default();
        direction_cells(tiles, &mut cells, &mut CellScratch::default());
        cells
    }

    #[test]
    fn the_shader_reads_the_cells_as_they_are_written() {
        assert_eq!(shader_const(SHADER, "REACH_WIDENING") as f32, REACH_WIDENING);
        let v = Vec3::new(1.0, 2.0, 3.0);
        let read = |term: &str| {
            let (sign, name) = term.strip_prefix('-').map_or((1.0, term), |name| (-1.0, name));
            sign * match name {
                "v.x" => v.x,
                "v.y" => v.y,
                "v.z" => v.z,
                _ => panic!("{term} in face_view"),
            }
        };
        let mut faces = Vec::new();
        for line in shader_lines("face_view") {
            let Some((label, value)) = line.split_once(" { return ") else { continue };
            let face = label.strip_prefix("case ").map_or(FACES - 1, |face| face.trim_end_matches('u').parse().unwrap_or(FACES));
            let value = value.split(';').next().unwrap_or_default();
            let turned = match value.strip_prefix("vec3(").and_then(|terms| terms.strip_suffix(')')) {
                Some(terms) => Vec3::from_slice(&terms.split(',').map(|part| read(part.trim())).collect::<Vec<f32>>()),
                None => {
                    assert_eq!(value, "v");
                    v
                }
            };
            assert_eq!(turned, face_view(v, face), "face {face}");
            faces.push(face);
        }
        faces.sort_unstable();
        assert_eq!(faces, (0..FACES).collect::<Vec<_>>());
        let selects: Vec<&str> = shader_lines("cube_face").into_iter().filter_map(|line| line.strip_prefix("return select(")).collect();
        assert_eq!(selects.len(), 3);
        for select in selects {
            let parts: Vec<&str> = select.trim_end_matches(");").split(',').map(str::trim).collect();
            let [below, above] = [parts[0], parts[1]].map(|face| face.trim_end_matches('u').parse::<usize>().unwrap_or(FACES));
            let axis = match parts[2].strip_prefix("from_lamp.").and_then(|rest| rest.chars().next()) {
                Some('x') => Vec3::X,
                Some('y') => Vec3::Y,
                _ => Vec3::Z,
            };
            assert_eq!((cube_face(axis), cube_face(-axis)), (above, below));
            assert_eq!((face_view(axis, above), face_view(-axis, below)), (Vec3::Z, Vec3::Z));
        }
        let cell = shader_lines("direction_cell");
        assert!(cell.contains(&"let at = min(vec2<u32>((seen.xy / seen.z * 0.5 + 0.5) * f32(side)), vec2(side - 1u));"), "{cell:?}");
        assert!(cell.contains(&"return (face * side + at.y) * side + at.x;"), "{cell:?}");
    }

    #[test]
    fn a_direction_inside_each_cell_maps_to_that_cell() {
        for (caps, side) in CAPS.iter().zip(SIDES) {
            assert_eq!(caps.len(), FACES * side * side);
            for (cell, cap) in caps.iter().enumerate() {
                assert_eq!(cell_of(cap.centre, side), cell, "side {side}");
                let (back, row, column) = (from_face(cell / (side * side)), cell / side % side, cell % side);
                for within in [Vec2::new(0.01, 0.01), Vec2::new(0.99, 0.01), Vec2::new(0.01, 0.99), Vec2::new(0.99, 0.99)] {
                    let at = (Vec2::new(column as f32, row as f32) + within) / side as f32 * 2.0 - 1.0;
                    let inside = back * at.extend(1.0);
                    assert_eq!(cell_of(inside, side), cell, "side {side} at {within}");
                    assert!(inside.normalize().dot(cap.centre) >= cap.cos - 1e-6, "side {side} cell {cell}");
                }
            }
        }
    }

    #[test]
    fn a_cone_that_meets_a_cell_meets_the_cap_of_its_face() {
        let mut next = random();
        for ((cells, faces), side) in CAPS.iter().zip(FACE_CAPS.iter()).zip(SIDES) {
            for (cell, cap) in cells.iter().enumerate() {
                let (a, b) = cap.centre.any_orthonormal_pair();
                for _ in 0..16 {
                    let cone = (REACH_WIDENING * WIDEST_TILE * next()).atan() + ROUNDING;
                    let way = Vec2::from_angle(next() * std::f32::consts::TAU);
                    let off = cap.cos.acos() + cone + (next() - 0.5) * 1e-5;
                    let axis = (cap.centre * off.cos() + (a * way.x + b * way.y) * off.sin()).normalize();
                    let cone = cone.sin_cos();
                    assert!(!cap.meets(axis, cone) || faces[cell / (side * side)].meets(axis, cone), "side {side} cell {cell}");
                }
            }
        }
    }

    #[test]
    fn each_lamp_gets_the_run_of_tiles_it_owns_in_the_row() {
        let tiles = [2, 2, 5, 7, 7, 7].map(|lamp| tile(lamp, Vec3::NEG_Y, 0.5));
        let runs: Vec<(u32, u32, u32)> = lamp_ranges(&tiles).map(|range| (range.lamp, range.first, range.count)).collect();
        assert_eq!(runs, [(2, 0, 2), (5, 2, 1), (7, 3, 3)]);
    }

    #[test]
    fn a_lamp_with_more_tiles_gets_finer_cells_after_the_lamp_before_it() {
        let counts = [4, 5, 32, 33];
        let tiles: Vec<MoverTile> = counts.iter().zip(0..).flat_map(|(&count, lamp)| std::iter::repeat_n(tile(lamp, Vec3::new(0.3, -0.9, 0.2).normalize(), 0.05), count)).collect();
        let cells = built(&tiles);
        assert_eq!(cells.ranges.iter().map(|range| range.side).collect::<Vec<_>>(), [2, 4, 4, 8]);
        assert_eq!(cells.ranges[1].held(), UVec4::new(4, 5, cells.ranges[1].cells, 4));
        assert_eq!(cells.ranges[0].cells, 0);
        let slot = |at: u32| cells.rows[at as usize / 4][at as usize % 4] as u32;
        for pair in cells.ranges.windows(2) {
            let end = pair[0].cells + FACES as u32 * pair[0].side * pair[0].side;
            assert_eq!(pair[1].cells, slot(end));
        }
    }

    #[test]
    fn every_direction_a_tiles_cone_reaches_finds_the_tile_in_its_cell() {
        let mut next = random();
        for _ in 0..12 {
            let tiles: Vec<MoverTile> = [3, 20, 40].iter().zip(0..).flat_map(|(&count, lamp)| std::iter::repeat_n(lamp, count)).map(|lamp| tile(lamp, random_axis(&mut next), WIDEST_TILE * next().powi(3))).collect();
            let cells = built(&tiles);
            assert_eq!(cells.ranges.iter().map(|range| range.side).collect::<Vec<_>>(), [2, 4, 8]);
            for (index, tile) in tiles.iter().enumerate() {
                let (right, up) = tile.sides();
                let widest = tile.tan_half * REACH_WIDENING;
                for turn in 0..24 {
                    let way = Vec2::from_angle(turn as f32 * std::f32::consts::TAU / 24.0 + next());
                    for out in [0.0, 0.3, 0.7, 0.95, 0.999, 1.0, 1.0005] {
                        let direction = (tile.axis + (right * way.x + up * way.y) * widest * out) * (0.5 + next() * 900.0);
                        if !in_cone(tile, direction) {
                            continue;
                        }
                        let names = tested(&cells, tile.lamp, direction);
                        assert!(names.contains(&(index as u32)), "{tile:?} misses {direction}");
                        assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_narrow_cone_is_named_by_few_cells_and_only_by_its_own_lamp() {
        let mut next = random();
        let tiles: Vec<MoverTile> = (0..80).map(|index| tile(index / 40, random_axis(&mut next), 0.02)).collect();
        let cells = built(&tiles);
        assert!(cells.ranges.iter().all(|range| range.side == 8));
        let slot = |at: u32| cells.rows[at as usize / 4][at as usize % 4] as u32;
        for range in &cells.ranges {
            let names: Vec<u32> = (slot(range.cells)..slot(range.cells + FACES as u32 * 64)).map(slot).collect();
            assert!(names.iter().all(|&name| (range.first..range.first + range.count).contains(&name)), "{names:?}");
            for name in range.first..range.first + range.count {
                let cells_naming = names.iter().filter(|&&named| named == name).count();
                assert!((1..=5).contains(&cells_naming), "tile {name} in {cells_naming} cells");
            }
        }
    }

    #[test]
    fn a_lamp_whose_names_do_not_fit_tests_all_of_its_tiles_and_the_lamps_after_it_still_fit() {
        let mut next = random();
        let mut tiles: Vec<MoverTile> = (0..15 * 64).map(|index| tile(index / 64, random_axis(&mut next), WIDEST_TILE)).collect();
        tiles.push(tile(15, Vec3::NEG_Y, 0.05));
        let cells = built(&tiles);
        let sides: Vec<u32> = cells.ranges.iter().map(|range| range.side).collect();
        assert_eq!(sides[..13], [8; 13]);
        assert_eq!(sides[13..], [0, 0, 2]);
        assert!(cells.rows.len() * 4 <= MOST_SLOTS);
        assert_eq!(tested(&cells, 14, Vec3::Y), (14 * 64..15 * 64).collect::<Vec<u32>>());
        assert_eq!(tested(&cells, 15, Vec3::NEG_Y), [15 * 64]);
        assert!(tested(&cells, 0, tiles[0].axis).contains(&0));
    }

    #[test]
    fn the_same_tiles_leave_the_cells_and_a_changed_tile_builds_them_again() {
        let tiles = [tile(3, Vec3::NEG_Y, 0.3)];
        let (mut cells, mut scratch) = (DirectionCells::default(), CellScratch::default());
        assert!(direction_cells(&tiles, &mut cells, &mut scratch));
        cells.rows[0] = [9.0; 4];
        let moved = [MoverTile { lamp_at: Vec3::X, near: 5.0, x: 64, ..tiles[0] }];
        assert!(!direction_cells(&moved, &mut cells, &mut scratch));
        assert_eq!(cells.rows[0], [9.0; 4]);
        let turned = [MoverTile { tan_half: 0.31, ..tiles[0] }];
        assert!(direction_cells(&turned, &mut cells, &mut scratch));
        let fresh = built(&turned);
        assert_eq!((&cells.rows, &cells.ranges), (&fresh.rows, &fresh.ranges));
        assert!(direction_cells(&[], &mut cells, &mut scratch));
        assert!(cells.rows.is_empty() && cells.ranges.is_empty());
    }
}
