use bevy::math::{Mat4, UVec2, Vec3, Vec4};

pub(super) const SMALLEST_SIDE: u32 = 128;
const LARGEST_SIDE: u32 = 2048;
const SMALLEST_ROWS: u32 = 4;
const DROP_SHARE: f32 = 0.7;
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

pub(super) fn screen_radius(eye: Vec3, center: Vec3, reach: f32, proj_y: f32, height: f32, near: f32) -> f32 {
    reach * proj_y * 0.5 * height / eye.distance(center).max(near)
}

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
    pub(crate) corner: UVec2,
    pub(crate) side: u32,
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

    pub(super) fn slots(&self) -> usize {
        self.shelves.iter().map(|shelf| shelf.held.len()).sum()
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

pub(super) fn place_all(shelves: &mut Shelves, held: &mut Vec<(u32, Tile)>, wanted: &[(u32, u32)]) -> Vec<(u32, Tile)> {
    held.retain(|&(lamp, tile)| {
        let keep = wanted.iter().any(|&(want, _)| want == lamp);
        if !keep {
            shelves.free(tile);
        }
        keep
    });
    let mut placed = Vec::new();
    for &(lamp, side) in wanted {
        match held.iter().position(|&(kept, _)| kept == lamp) {
            Some(at) if held[at].1.side != side => {
                if let Some(tile) = shelves.place(lamp, side) {
                    shelves.free(held[at].1);
                    held[at].1 = tile;
                    placed.push((lamp, tile));
                }
            }
            Some(_) => {}
            None => {
                let smaller = std::iter::successors(Some(side), |&side| (side > SMALLEST_SIDE).then_some(side / 2));
                let larger = std::iter::successors(Some(2 * side), |&side| (side < LARGEST_SIDE).then_some(2 * side));
                if let Some(tile) = smaller.chain(larger).find_map(|side| shelves.place(lamp, side)) {
                    held.push((lamp, tile));
                    placed.push((lamp, tile));
                }
            }
        }
    }
    placed
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/lighting/lamps/cube_atlas.rs"]
mod tests;
