//! The cube shadow atlas's tiers and tiles: each shadowed lamp holds six face tiles of one side, picked on the CPU
//! from its size on screen, with no readback.

use bevy::math::{Mat4, UVec2, Vec3, Vec4};

/// The smallest face side; the largest is set by Shadow quality.
pub(super) const SMALLEST_SIDE: u32 = 128;
const SMALLEST_ROWS: u32 = 4;
/// A lamp drops to a smaller side only once its screen size falls under this share of what that side asks.
const DROP_SHARE: f32 = 0.7;
/// Frames a lamp holds its side before it may drop: a lamp seen at the edge of two sides does not flip between them.
const HOLD_FRAMES: u32 = 30;

pub(super) fn wanted_side(screen_radius: f32, top: u32) -> u32 {
    let diameter = (2.0 * screen_radius).max(1.0).ceil() as u32;
    diameter.next_power_of_two().clamp(SMALLEST_SIDE, top.max(SMALLEST_SIDE))
}

pub(super) fn held_side(current: u32, screen_radius: f32, top: u32, frames_held: u32) -> u32 {
    let wanted = wanted_side(screen_radius, top);
    if current == 0 || wanted >= current {
        return wanted.max(current.min(top));
    }
    let under = 2.0 * screen_radius < DROP_SHARE * (current / 2) as f32;
    if under && frames_held >= HOLD_FRAMES { wanted } else { current.min(top) }
}

/// It keeps growing inside the sphere, so the nearer and wider lamps around the eye rank first.
pub(super) fn screen_radius(eye: Vec3, center: Vec3, reach: f32, proj_y: f32, height: f32, near: f32) -> f32 {
    reach * proj_y * 0.5 * height / eye.distance(center).max(near)
}

/// Half the face side at which a texel of a lamp at `lamp` spans no more than a pixel at `mover`, a caster its faces hold.
pub(super) fn mover_radius(eye: Vec3, lamp: Vec3, mover: Vec3, proj_y: f32, height: f32, near: f32) -> f32 {
    lamp.distance(mover) * proj_y * 0.5 * height / eye.distance(mover).max(near)
}

/// Side planes only: an infinite reversed projection's near and far planes cannot be taken the same way.
pub(super) fn sphere_in_view(clip_from_world: Mat4, center: Vec3, radius: f32) -> bool {
    let rows = [0, 1, 2, 3].map(|row| clip_from_world.row(row));
    let planes = [rows[3] + rows[0], rows[3] - rows[0], rows[3] + rows[1], rows[3] - rows[1]];
    planes.iter().all(|plane: &Vec4| plane.truncate().dot(center) + plane.w >= -radius * plane.truncate().length())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Tile {
    pub corner: UVec2,
    pub side: u32,
}

impl Tile {
    pub(super) fn face(self, face: u32) -> UVec2 {
        self.corner + UVec2::new(face % 3, face / 3) * self.side
    }
}

#[derive(Debug)]
struct Shelf {
    side: u32,
    top: u32,
    held: Vec<Option<u32>>,
}

#[derive(Debug)]
pub(super) struct Shelves {
    shelves: Vec<Shelf>,
}

impl Shelves {
    /// Rows planned up front so no side crowds out another; spare room gives larger sides more rows, largest first.
    pub(super) fn new(width: u32, top: u32, height: u32, largest: u32) -> Self {
        let sides: Vec<u32> = std::iter::successors(Some(largest.max(SMALLEST_SIDE)), |&side| (side > SMALLEST_SIDE).then_some(side / 2)).collect();
        let mut rows: Vec<u32> = (1..sides.len() as u32).chain([0]).collect();
        while rows.iter().zip(&sides).map(|(rows, side)| rows * 2 * side).sum::<u32>() > height {
            let Some(at) = rows.iter().position(|&rows| rows > 0) else { break };
            rows[at] -= 1;
        }
        let mut used: u32 = rows.iter().zip(&sides).map(|(rows, side)| rows * 2 * side).sum();
        let room = height.saturating_sub(SMALLEST_ROWS * 2 * SMALLEST_SIDE);
        let mut grew = true;
        while grew {
            grew = false;
            for at in 0..sides.len().saturating_sub(1) {
                if used + 2 * sides[at] <= room {
                    (rows[at], used, grew) = (rows[at] + 1, used + 2 * sides[at], true);
                }
            }
        }
        if let Some(last) = rows.last_mut() {
            *last = (height - used.min(height)) / (2 * SMALLEST_SIDE);
        }
        let mut shelves = Vec::new();
        let mut next_top = top;
        for (&side, &count) in sides.iter().zip(&rows) {
            for _ in 0..count {
                let across = (width / (3 * side)) as usize;
                if across > 0 {
                    shelves.push(Shelf { side, top: next_top, held: vec![None; across] });
                }
                next_top += 2 * side;
            }
        }
        Self { shelves }
    }

    pub(super) fn place(&mut self, lamp: u32, side: u32) -> Option<Tile> {
        let block = UVec2::new(3 * side, 2 * side);
        for shelf in self.shelves.iter_mut().filter(|shelf| shelf.side == side) {
            if let Some(at) = shelf.held.iter().position(Option::is_none) {
                shelf.held[at] = Some(lamp);
                return Some(Tile { corner: UVec2::new(at as u32 * block.x, shelf.top), side });
            }
        }
        None
    }

    pub(super) fn free(&mut self, tile: Tile) {
        let across = 3 * tile.side;
        if let Some(shelf) = self.shelves.iter_mut().find(|shelf| shelf.side == tile.side && shelf.top == tile.corner.y)
            && let Some(held) = shelf.held.get_mut((tile.corner.x / across) as usize)
        {
            *held = None;
        }
    }
}

/// Blocks for `wanted` lamps (lamp, side), nearest first, and the ones placed anew, to be drawn. A lamp keeps its
/// block at its side; it shrinks at once; it grows only where a block of the new side has room, keeping its old one
/// otherwise, so a full atlas never moves a lamp to and fro. A new lamp takes the largest side with room, from its own.
pub(super) fn place_all(shelves: &mut Shelves, held: &mut Vec<(u32, Tile)>, wanted: &[(u32, u32)]) -> Vec<(u32, Tile)> {
    held.retain(|&(lamp, tile)| {
        let keep = wanted.iter().any(|&(want, side)| want == lamp && side >= tile.side);
        if !keep {
            shelves.free(tile);
        }
        keep
    });
    let mut placed = Vec::new();
    for &(lamp, side) in wanted {
        match held.iter().position(|&(kept, _)| kept == lamp) {
            Some(at) if held[at].1.side < side => {
                if let Some(tile) = shelves.place(lamp, side) {
                    shelves.free(held[at].1);
                    held[at].1 = tile;
                    placed.push((lamp, tile));
                }
            }
            Some(_) => {}
            None => {
                let mut side = side;
                while side >= SMALLEST_SIDE {
                    if let Some(tile) = shelves.place(lamp, side) {
                        held.push((lamp, tile));
                        placed.push((lamp, tile));
                        break;
                    }
                    side /= 2;
                }
            }
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_band_plans_rows_largest_first_and_fills_the_rest_with_the_smallest() {
        let shelves = Shelves::new(16384, 2048, 14336, 2048);
        let count = |side: u32| shelves.shelves.iter().filter(|shelf| shelf.side == side).map(|shelf| shelf.held.len()).sum::<usize>();
        assert_eq!([2048, 1024, 512, 256, 128].map(count), [2, 10, 30, 84, 168]);
        assert!(shelves.shelves.iter().all(|shelf| shelf.top >= 2048 && shelf.top + 2 * shelf.side <= 2048 + 14336));
        let low = Shelves::new(16384, 0, 2048, 2048);
        assert_eq!(low.shelves.iter().map(|shelf| shelf.side).max(), Some(256), "too low a band drops the largest rows first");
    }

    #[test]
    fn a_lamp_wants_its_screen_diameter_rounded_up_to_a_power_of_two() {
        assert_eq!(wanted_side(10.0, 2048), SMALLEST_SIDE);
        assert_eq!(wanted_side(200.0, 2048), 512);
        assert_eq!(wanted_side(5000.0, 1024), 1024, "no more than Shadow quality's top");
    }

    #[test]
    fn a_lamp_moves_up_at_once_and_down_only_when_held_and_well_under() {
        assert_eq!(held_side(256, 300.0, 2048, 0), 1024);
        assert_eq!(held_side(1024, 240.0, 2048, 100), 1024, "under the side, not under 0.7 of half of it");
        assert_eq!(held_side(1024, 150.0, 2048, 5), 1024, "not held long enough");
        assert_eq!(held_side(1024, 150.0, 2048, HOLD_FRAMES), 512);
        assert_eq!(held_side(0, 10.0, 2048, 0), SMALLEST_SIDE);
        assert_eq!(held_side(2048, 5000.0, 1024, 0), 1024, "a lower quality top takes effect");
    }

    #[test]
    fn of_the_spheres_around_the_eye_the_nearer_ranks_first_and_a_far_one_shrinks_with_distance() {
        let size = |at: f32| screen_radius(Vec3::ZERO, Vec3::X * at, 50.0, 1.0, 1000.0, 1.0);
        assert!(size(10.0) > size(40.0) && size(40.0) >= 500.0, "{} {}", size(10.0), size(40.0));
        assert!((size(1000.0) - 25.0).abs() < 0.1, "{}", size(1000.0));
    }

    #[test]
    fn a_sphere_behind_the_eye_or_off_to_the_side_is_out_of_view_and_one_around_it_is_in() {
        // A camera at the origin looking down -z, as Bevy's are.
        let clip_from_world = bevy::camera::CameraProjection::get_clip_from_view(&bevy::camera::PerspectiveProjection { fov: 1.0, aspect_ratio: 1.0, near: 1.0, ..Default::default() });
        assert!(sphere_in_view(clip_from_world, Vec3::new(0.0, 0.0, -100.0), 10.0));
        assert!(!sphere_in_view(clip_from_world, Vec3::new(0.0, 0.0, 100.0), 10.0));
        assert!(!sphere_in_view(clip_from_world, Vec3::new(500.0, 0.0, -100.0), 10.0));
        assert!(sphere_in_view(clip_from_world, Vec3::new(0.0, 0.0, 30.0), 50.0));
    }

    #[test]
    fn a_mover_near_the_eye_asks_its_lamp_for_a_texel_a_pixel_wide() {
        let (lamp, mover) = (Vec3::new(0.0, 300.0, 0.0), Vec3::new(0.0, 0.0, 200.0));
        let side = 2.0 * mover_radius(Vec3::ZERO, lamp, mover, 1.0, 1000.0, 1.0);
        let (texel, pixel) = (2.0 * lamp.distance(mover) / side, 2.0 * 200.0 / 1000.0);
        assert!((texel - pixel).abs() < 1e-3, "{texel} against {pixel}");
    }

    #[test]
    fn blocks_share_a_row_by_side_and_a_freed_block_is_reused() {
        let mut shelves = Shelves::new(1536, 0, 1536, 256);
        let a = shelves.place(1, 256).unwrap();
        let b = shelves.place(2, 256).unwrap();
        assert_eq!((a.corner, b.corner), (UVec2::ZERO, UVec2::new(768, 0)));
        let c = shelves.place(3, 128).unwrap();
        assert_eq!(c.corner, UVec2::new(0, 512), "the 128 rows below the 256 row");
        shelves.free(a);
        assert_eq!(shelves.place(4, 256).unwrap().corner, UVec2::ZERO);
        assert_eq!(a.face(4), UVec2::new(256, 256));
    }

    #[test]
    fn a_lamp_without_room_takes_a_smaller_side_and_kept_lamps_stay_put() {
        let mut shelves = Shelves::new(1536, 100, 2560, 512);
        let mut held = Vec::new();
        let placed = place_all(&mut shelves, &mut held, &[(1, 512), (2, 512)]);
        assert_eq!(placed.iter().map(|(lamp, tile)| (*lamp, tile.side)).collect::<Vec<_>>(), [(1, 512), (2, 256)]);
        let again = place_all(&mut shelves, &mut held, &[(1, 512), (2, 512)]);
        assert!(again.is_empty(), "no room to grow: lamp 2 keeps its 256 block, nothing to draw");
        assert_eq!(held.iter().map(|(lamp, tile)| (*lamp, tile.side)).collect::<Vec<_>>(), [(1, 512), (2, 256)]);
        let shrunk = place_all(&mut shelves, &mut held, &[(1, 256), (2, 256)]);
        assert_eq!(shrunk.iter().map(|(lamp, _)| *lamp).collect::<Vec<_>>(), [1], "only the lamp whose side changed");
    }
}
