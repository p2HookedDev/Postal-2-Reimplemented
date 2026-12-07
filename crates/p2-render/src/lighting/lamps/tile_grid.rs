use std::f32::consts::FRAC_1_SQRT_2;

use bevy::math::{Vec2, Vec3};

use super::cells::{BOOK_WIDTH, TILE_GRID_FROM_END, TILES_FROM_END};
use super::movers::{MOST_MOVER_TILES, MoverTile};

/// Constants here mirror `lamp_shadow.wesl`.
const GRID_SIDE: usize = 128;
const COLUMN_UNITS: f32 = 128.0;
const GRID_TEXELS: usize = (TILE_GRID_FROM_END - TILES_FROM_END) as usize * BOOK_WIDTH;
const NAMES_FROM: usize = 1 + GRID_SIDE * GRID_SIDE / 2;
const MOST_NAMES: usize = (GRID_TEXELS - NAMES_FROM) * 4;
const _: () = assert!(NAMES_FROM < GRID_TEXELS && 2 * MOST_MOVER_TILES <= BOOK_WIDTH);
const TEST_ALL: f32 = -1.0;
const REACH_WIDENING: f32 = 1.4143;
const COLUMNS: usize = GRID_SIDE * GRID_SIDE;
const SLACK: f32 = COLUMN_UNITS * FRAC_1_SQRT_2;
const ROUNDING: f32 = 1e-3 * COLUMN_UNITS;

struct Span {
    tile: u32,
    first: usize,
    end: usize,
}

#[derive(Default)]
pub(super) struct TileGridScratch {
    made_from: Vec<u32>,
    spans: Vec<Span>,
    counts: Vec<i32>,
    pub(super) names: usize,
}

pub(super) fn tile_grid_rows(eye: Vec3, tiles: &[MoverTile], rows: &mut Vec<[f32; 4]>, scratch: &mut TileGridScratch) -> bool {
    let low = Vec2::from([eye.x, eye.z].map(|at| ((at / COLUMN_UNITS).floor() - (GRID_SIDE / 2) as f32) * COLUMN_UNITS));
    let tiles = &tiles[..tiles.len().min(MOST_MOVER_TILES)];
    let inputs = || {
        let read = tiles.iter().flat_map(|tile| [tile.lamp_at.x, tile.lamp_at.z, tile.axis.x, tile.axis.z, tile.tan_half, tile.near, tile.lamp_radius]);
        low.to_array().into_iter().chain(read).map(f32::to_bits)
    };
    let TileGridScratch { made_from, spans, counts, names } = scratch;
    if rows.len() == GRID_TEXELS && made_from.iter().copied().eq(inputs()) {
        return false;
    }
    made_from.clear();
    made_from.extend(inputs());
    rows.clear();
    rows.resize(GRID_TEXELS, [0.0; 4]);
    rows[0] = [low.x, low.y, COLUMN_UNITS, 1.0];
    spans.clear();
    for (index, tile) in tiles.iter().enumerate() {
        push_spans(low, index as u32, tile, spans);
    }
    counts.clear();
    counts.resize(COLUMNS + 1, 0);
    for span in spans.iter() {
        counts[span.first] += 1;
        counts[span.end] -= 1;
    }
    let (mut running, mut total) = (0, 0);
    for count in &mut counts[..COLUMNS] {
        running += *count;
        *count = running;
        total += running as usize;
    }
    *names = total;
    let fits = total <= MOST_NAMES;
    let mut start = 0;
    for (column, next) in counts[..COLUMNS].iter_mut().enumerate() {
        let count = std::mem::replace(next, start);
        if count > 0 {
            let pair = &mut rows[1 + column / 2][2 * (column % 2)..][..2];
            pair.copy_from_slice(&if fits { [start as f32, count as f32] } else { [0.0, TEST_ALL] });
        }
        start += count;
    }
    for span in spans.iter().filter(|_| fits) {
        for next in &mut counts[span.first..span.end] {
            let slot = *next as usize;
            rows[NAMES_FROM + slot / 4][slot % 4] = span.tile as f32;
            *next += 1;
        }
    }
    true
}

/// The discs along a tile's cone grow linearly, so together they fill exactly the convex hull of its near and far discs.
fn push_spans(low: Vec2, index: u32, tile: &MoverTile, spans: &mut Vec<Span>) {
    let (from, axis) = (Vec2::new(tile.lamp_at.x, tile.lamp_at.z), Vec2::new(tile.axis.x, tile.axis.z));
    let widening = tile.tan_half * REACH_WIDENING;
    let discs = [tile.near.min(tile.lamp_radius), tile.lamp_radius].map(|along| (from + axis * along, along * widening + SLACK + ROUNDING));
    let [(a, ra), (b, rb)] = discs;
    let (apart, rise) = (b - a, rb - ra);
    let length = apart.length();
    let tangents = (length > rise.abs()).then(|| {
        let (along, cos, sin) = (apart / length, -rise / length, ((length - rise) * (length + rise)).sqrt() / length);
        [sin, -sin].map(|side| {
            let normal = along * cos + along.perp() * side;
            (a + normal * ra, b + normal * rb)
        })
    });
    let row = |at: f32| ((at - low.y) / COLUMN_UNITS).floor();
    let first_row = row((a.y - ra).min(b.y - rb)).max(0.0) as usize;
    let last_row = row((a.y + ra).max(b.y + rb)).min((GRID_SIDE - 1) as f32);
    for z in first_row..(last_row + 1.0).max(0.0) as usize {
        let y = low.y + (z as f32 + 0.5) * COLUMN_UNITS;
        let chord = |(centre, reach): (Vec2, f32)| {
            let off = (y - centre.y).abs();
            let half = ((reach - off) * (reach + off)).sqrt();
            (off <= reach).then_some((centre.x - half, centre.x + half))
        };
        let crossing = |(p, q): (Vec2, Vec2)| {
            let t = (y - p.y) / (q.y - p.y);
            let x = p.x + t * (q.x - p.x);
            (0.0..=1.0).contains(&t).then_some((x, x))
        };
        let pieces = discs.map(chord).into_iter().chain(tangents.into_iter().flatten().map(crossing)).flatten();
        let Some((start, end)) = pieces.reduce(|(start, end), (more_start, more_end)| (start.min(more_start), end.max(more_end))) else { continue };
        let first = ((start - low.x) / COLUMN_UNITS - 0.5).ceil().max(0.0);
        let last = ((end - low.x) / COLUMN_UNITS - 0.5).floor().min((GRID_SIDE - 1) as f32);
        if first <= last {
            spans.push(Span { tile: index, first: z * GRID_SIDE + first as usize, end: z * GRID_SIDE + last as usize + 1 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::movers::{Drawn, WIDEST_TILE};
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_shader_reads_the_grid_as_it_is_written() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_shadow.wesl"));
        assert_eq!(shader_const(shader, "TILE_GRID_SIDE"), GRID_SIDE as f64);
        assert_eq!(shader_const(shader, "TILE_NAMES_FROM"), NAMES_FROM as f64);
        assert_eq!(shader_const(shader, "TEST_ALL") as f32, TEST_ALL);
        assert_eq!(shader_const(shader, "REACH_WIDENING") as f32, REACH_WIDENING);
    }

    fn crossing_tile(lamp_at: Vec3, middle: Vec3) -> MoverTile {
        let (radius, distance) = (50.0, lamp_at.distance(middle));
        let tan_half = 1.1 * radius / (distance * distance - radius * radius).sqrt();
        MoverTile { mover: 0, lamp: 0, lamp_at, lamp_radius: 2000.0, axis: (middle - lamp_at) / distance, tan_half, near: distance - radius, x: 0, y: 0, size: 64, fade: 1.0, drawn: Drawn::Again }
    }

    fn named_by(rows: &[[f32; 4]], at: Vec3) -> Vec<f32> {
        let [x, z] = [(at.x - rows[0][0]) / rows[0][2], (at.z - rows[0][1]) / rows[0][2]].map(|column| column.floor() as usize);
        let column = z * GRID_SIDE + x;
        let [first, count] = [rows[1 + column / 2][2 * (column % 2)], rows[1 + column / 2][2 * (column % 2) + 1]];
        if count == TEST_ALL {
            return vec![TEST_ALL];
        }
        (first as usize..(first + count) as usize).map(|slot| rows[NAMES_FROM + slot / 4][slot % 4]).collect()
    }

    fn centre(low: Vec2, column: usize) -> Vec3 {
        let at = low + (Vec2::new((column % GRID_SIDE) as f32, (column / GRID_SIDE) as f32) + 0.5) * COLUMN_UNITS;
        Vec3::new(at.x, 0.0, at.y)
    }

    fn crosses(low: Vec2, tile: &MoverTile, column: usize, slack: f32) -> bool {
        let (from, axis) = (Vec2::new(tile.lamp_at.x, tile.lamp_at.z), Vec2::new(tile.axis.x, tile.axis.z));
        let widening = tile.tan_half * REACH_WIDENING;
        let (near, far) = (tile.near.min(tile.lamp_radius), tile.lamp_radius);
        let at = centre(low, column);
        let to = Vec2::new(at.x, at.z) - from;
        let flat = axis.length_squared();
        let along = if flat <= widening * widening {
            far
        } else {
            let beside = (to.length_squared() - to.dot(axis).powi(2) / flat).max(0.0).sqrt();
            (to.dot(axis) / flat + widening * beside / (flat * (flat - widening * widening)).sqrt()).clamp(near, far)
        };
        (to - axis * along).length() <= along * widening + slack
    }

    #[test]
    fn a_column_names_the_tiles_whose_shadow_crosses_it_and_no_others() {
        let (lamp, middle) = (Vec3::new(-200.0, 300.0, 0.0), Vec3::new(400.0, 50.0, 0.0));
        let mut rows = Vec::new();
        tile_grid_rows(Vec3::ZERO, &[crossing_tile(lamp, middle)], &mut rows, &mut TileGridScratch::default());
        assert_eq!(rows.len(), GRID_TEXELS);
        assert_eq!(rows[0], [-8192.0, -8192.0, COLUMN_UNITS, 1.0]);
        assert_eq!(named_by(&rows, middle), [0.0]);
        assert_eq!(named_by(&rows, Vec3::new(1400.0, 0.0, 0.0)), [0.0]);
        assert!(named_by(&rows, Vec3::new(400.0, 0.0, 1500.0)).is_empty());
        assert!(named_by(&rows, Vec3::new(-100.0, 0.0, 0.0)).is_empty());
    }

    #[test]
    fn a_column_names_every_tile_crossing_it_in_rising_order() {
        let tile = crossing_tile(Vec3::new(-200.0, 300.0, 0.0), Vec3::new(400.0, 50.0, 0.0));
        let elsewhere = crossing_tile(Vec3::new(-200.0, 300.0, 3000.0), Vec3::new(400.0, 50.0, 3000.0));
        let tiles: Vec<MoverTile> = (0..96).map(|index| if index % 3 == 1 { elsewhere } else { tile }).collect();
        let mut rows = Vec::new();
        tile_grid_rows(Vec3::ZERO, &tiles, &mut rows, &mut TileGridScratch::default());
        let named: Vec<f32> = (0..96).filter(|index| index % 3 != 1).map(|index| index as f32).collect();
        assert_eq!(named_by(&rows, Vec3::new(400.0, 0.0, 0.0)), named);
        assert_eq!(named_by(&rows, Vec3::new(400.0, 0.0, 3000.0)).len(), 32);
    }

    #[test]
    fn more_names_than_the_rows_hold_test_every_tile() {
        let tiles = vec![MoverTile { tan_half: 2.0, ..crossing_tile(Vec3::new(-200.0, 300.0, 0.0), Vec3::new(400.0, 50.0, 0.0)) }; MOST_MOVER_TILES];
        let mut rows = Vec::new();
        tile_grid_rows(Vec3::ZERO, &tiles, &mut rows, &mut TileGridScratch::default());
        let low = Vec2::new(rows[0][0], rows[0][1]);
        assert!((0..COLUMNS).filter(|&column| crosses(low, &tiles[0], column, SLACK)).count() * tiles.len() > MOST_NAMES);
        assert_eq!(named_by(&rows, Vec3::new(400.0, 0.0, 0.0)), [TEST_ALL]);
        assert!(named_by(&rows, Vec3::new(400.0, 0.0, 7000.0)).is_empty());
    }

    #[test]
    fn the_same_inputs_leave_the_grid_and_a_changed_tile_builds_it_again() {
        let tile = crossing_tile(Vec3::new(-200.0, 300.0, 0.0), Vec3::new(400.0, 50.0, 0.0));
        let (mut rows, mut scratch) = (Vec::new(), TileGridScratch::default());
        assert!(tile_grid_rows(Vec3::ZERO, &[tile], &mut rows, &mut scratch));
        rows[1] = [9.0; 4];
        assert!(!tile_grid_rows(Vec3::new(10.0, 50.0, 10.0), &[tile], &mut rows, &mut scratch));
        assert_eq!(rows[1], [9.0; 4]);
        let moved = MoverTile { near: tile.near + 1.0, ..tile };
        assert!(tile_grid_rows(Vec3::ZERO, &[moved], &mut rows, &mut scratch));
        let mut fresh = Vec::new();
        tile_grid_rows(Vec3::ZERO, &[moved], &mut fresh, &mut TileGridScratch::default());
        assert_eq!(rows, fresh);
        assert!(tile_grid_rows(Vec3::new(200.0, 0.0, 0.0), &[moved], &mut rows, &mut scratch));
    }

    #[test]
    fn no_column_a_tiles_cone_reaches_goes_unnamed() {
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 16_777_216.0
        };
        for _ in 0..300 {
            let lamp_at = Vec3::new((next() - 0.5) * 6000.0, next() * 300.0, (next() - 0.5) * 6000.0);
            let axis = Vec3::new(next() - 0.5, next() - 0.5, next() - 0.5).try_normalize().unwrap_or(Vec3::NEG_Y);
            let tile = MoverTile { axis, tan_half: 0.05 + next() * 1.95, near: next() * 600.0, lamp_radius: 100.0 + next() * 2500.0, ..crossing_tile(lamp_at, lamp_at + axis * 100.0) };
            let mut rows = Vec::new();
            tile_grid_rows(Vec3::ZERO, &[tile], &mut rows, &mut TileGridScratch::default());
            let (low, side) = (Vec2::new(rows[0][0], rows[0][1]), GRID_SIDE as f32 * COLUMN_UNITS);
            let near = tile.near.min(tile.lamp_radius);
            for step in 0..=200 {
                let along = near + (tile.lamp_radius - near) * step as f32 / 200.0;
                let centre = Vec2::new(lamp_at.x + axis.x * along, lamp_at.z + axis.z * along);
                for turn in 0..16 {
                    let rim = centre + Vec2::from_angle(turn as f32 * std::f32::consts::FRAC_PI_8) * (along * tile.tan_half * REACH_WIDENING * (turn % 3) as f32 * 0.5);
                    if rim.cmpge(low).all() && rim.cmplt(low + side).all() {
                        assert!(named_by(&rows, Vec3::new(rim.x, 0.0, rim.y)).contains(&0.0), "{tile:?} at {along} misses {rim}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_column_names_every_tile_whose_cone_reaches_it_and_none_that_stays_clear() {
        let mut seed = 11u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 16_777_216.0
        };
        for _ in 0..40 {
            let batch: Vec<MoverTile> = (0..4)
                .map(|index| {
                    let lamp_at = Vec3::new((next() - 0.5) * 24_000.0, next() * 300.0, (next() - 0.5) * 24_000.0);
                    let tan_half = WIDEST_TILE * next().powi(3);
                    let tilt = Vec2::from_angle(next() * std::f32::consts::TAU) * tan_half * REACH_WIDENING * next() * 0.9;
                    let axis = if index % 2 == 0 {
                        Vec3::new(tilt.x, -1.0, tilt.y).normalize()
                    } else {
                        Vec3::new(next() - 0.5, next() - 0.5, next() - 0.5).try_normalize().unwrap_or(Vec3::NEG_Y)
                    };
                    let lamp_radius = 200.0 + next() * 5800.0;
                    MoverTile { axis, tan_half, near: next() * 1.5 * lamp_radius, lamp_radius, ..crossing_tile(lamp_at, lamp_at + axis * 100.0) }
                })
                .collect();
            let mut rows = Vec::new();
            tile_grid_rows(Vec3::ZERO, &batch, &mut rows, &mut TileGridScratch::default());
            let low = Vec2::new(rows[0][0], rows[0][1]);
            for column in 0..COLUMNS {
                let names = named_by(&rows, centre(low, column));
                assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
                for (index, tile) in batch.iter().enumerate() {
                    assert!(!crosses(low, tile, column, SLACK) || names.contains(&(index as f32)), "{tile:?} misses column {column}");
                }
                for &name in &names {
                    assert!(crosses(low, &batch[name as usize], column, SLACK + 1.0), "{:?} names the far column {column}", batch[name as usize]);
                }
            }
        }
        let huge: Vec<MoverTile> = (0..14)
            .map(|index| {
                let lamp_at = Vec3::new(index as f32 * 600.0 - 4000.0, 300.0, -3000.0);
                MoverTile { tan_half: WIDEST_TILE, near: 0.0, lamp_radius: 3000.0, ..crossing_tile(lamp_at, lamp_at - Vec3::Y * 250.0) }
            })
            .collect();
        let mut rows = Vec::new();
        tile_grid_rows(Vec3::ZERO, &huge, &mut rows, &mut TileGridScratch::default());
        let low = Vec2::new(rows[0][0], rows[0][1]);
        let reached = |column: usize| huge.iter().filter(|tile| crosses(low, tile, column, SLACK)).count();
        assert!((0..COLUMNS).map(reached).sum::<usize>() > MOST_NAMES);
        for column in 0..COLUMNS {
            let names = named_by(&rows, centre(low, column));
            assert!(names.is_empty() || names == [TEST_ALL], "{names:?}");
            assert!(reached(column) == 0 || names == [TEST_ALL], "column {column}");
        }
        assert!(named_by(&rows, Vec3::new(0.0, 0.0, 8000.0)).is_empty());
    }
}
