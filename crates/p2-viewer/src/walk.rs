use std::sync::Arc;

use p2_collision::{BspHulls, Hit, Sides, box_check, mesh_line_check, terrain_line_check};
use p2_render::world::level_collision::StaticCollision;
use p2_math::Vector;

const HALF_HEIGHT: f32 = 72.0;
const RADIUS: f32 = 28.0;
pub(crate) const EYE_HEIGHT: f32 = 60.0;
const SPEED: f32 = 440.0;
const GRAVITY: f32 = 950.0;
const JUMP_SPEED: f32 = 400.0;
const STEP: f32 = 35.0;
const MAX_FALL_SPEED: f32 = 4000.0;
const MIN_FLOOR_NORMAL: f32 = 0.7;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Body {
    pub center: Vector,
    pub fall_speed: f32,
    pub grounded: bool,
}

pub(crate) struct WalkLevel {
    collision: Arc<StaticCollision>,
    hulls: BspHulls,
}

impl WalkLevel {
    pub(crate) fn new(collision: Arc<StaticCollision>) -> Self {
        Self { hulls: BspHulls::new(&collision.model), collision }
    }
}

fn sweep(world: &WalkLevel, start: Vector, end: Vector) -> Option<Hit> {
    let raise = Vector::new(0.0, 0.0, STEP / 2.0);
    let extent = Vector::new(RADIUS, RADIUS, HALF_HEIGHT - STEP / 2.0);
    let level = &world.collision;
    let bsp = box_check(&level.model, &world.hulls, start + raise, end + raise, extent);
    let knee = Vector::new(0.0, 0.0, STEP - HALF_HEIGHT);
    let (from, to) = (start + knee, end + knee);
    let terrain = level.terrains.iter().filter_map(|t| terrain_line_check(t, from, to, Sides::Both));
    let mesh = mesh_line_check(level.meshes.iter().map(|mesh| &**mesh), from, to);
    bsp.into_iter().chain(terrain).chain(mesh).min_by(|a, b| a.time.total_cmp(&b.time))
}

pub(crate) fn step(world: &WalkLevel, body: &mut Body, wish: [f32; 2], speed: f32, jump: bool, delta: f32) {
    let mut motion = Vector::new(wish[0] * SPEED * speed * delta, wish[1] * SPEED * speed * delta, 0.0);
    for _ in 0..2 {
        if motion.x == 0.0 && motion.y == 0.0 {
            break;
        }
        match sweep(world, body.center, body.center + motion) {
            None => {
                body.center += motion;
                break;
            }
            Some(hit) => {
                let used = (hit.time - 0.01).max(0.0);
                body.center += motion * used;
                let rest = motion * (1.0 - used);
                let into = rest.x * hit.normal.x + rest.y * hit.normal.y;
                motion = Vector::new(rest.x - hit.normal.x * into, rest.y - hit.normal.y * into, 0.0);
            }
        }
    }
    if jump && body.grounded {
        body.fall_speed = -JUMP_SPEED;
        body.grounded = false;
    }
    body.fall_speed = (body.fall_speed + GRAVITY * delta).min(MAX_FALL_SPEED);
    let reach = if body.grounded { STEP } else { 0.0 };
    let fall = body.fall_speed * delta;
    let Vector { x, y, z } = body.center;
    let from = Vector::new(x, y, z + reach);
    let to = Vector::new(x, y, z - HALF_HEIGHT - fall.max(0.0) - reach);
    match (body.fall_speed >= 0.0).then(|| world.collision.first_hit(from, to)).flatten().filter(|hit| hit.normal.z > MIN_FLOOR_NORMAL) {
        Some(floor) => {
            body.center.z = floor.location.z + HALF_HEIGHT;
            body.fall_speed = 0.0;
            body.grounded = true;
        }
        None => {
            if fall < 0.0 {
                let head = Vector::new(x, y, z + HALF_HEIGHT);
                if world.collision.first_hit(head, Vector::new(x, y, head.z - fall)).is_some() {
                    body.fall_speed = 0.0;
                    return;
                }
            }
            body.center.z -= fall;
            body.grounded = false;
        }
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-viewer/walk.rs"]
mod tests;
