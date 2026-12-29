use bevy::ecs::prelude::{Query, Res, ResMut, Resource, With};
use bevy::math::{Quat, Vec2, Vec3, Vec4};
use bevy::render::Extract;
use bevy::transform::components::{GlobalTransform, Transform};
use p2_host::settings::{ModernLevel, Settings};

use super::book::SquareRecord;
use crate::world::components::{SunCasts, SunShadow};

pub(super) const SUN_SQUARES: usize = 9;
/// Mirrors `lamp_tiles.wesl`: a tile stores a caster's height under the square's anchor times this, so R16F holds
/// it to a small part of a unit.
pub(super) const SQUARE_DEPTH_UNITS: f32 = 65536.0;
pub(super) const SKY_SQUARE: usize = SUN_SQUARES - 1;
pub(super) const GIANTS: usize = 1;
pub(super) const GIANT_WIDTHS: [f32; 3] = [512.0, 2048.0, 8192.0];
pub(super) const ALL_SQUARES: usize = SUN_SQUARES + GIANTS * GIANT_WIDTHS.len();
pub(super) const GIANT_REACH: f32 = 32768.0;
/// Not a power of two, so it never shares a width with a level square.
pub(super) const SKY_HALF_WIDTH: f32 = 24576.0;
const ANCHOR_STEP: f32 = 1024.0;
const ANCHOR_MOVE_AT: f32 = 0.75;
const SQUARE_STEPS: f32 = 8.0;
const MIDDLE_MOVE_AT: f32 = 0.75;

pub(super) fn level_half_widths(settings: &Settings) -> impl Iterator<Item = f32> {
    let outermost = shadow_reach(settings.modern_level(ModernLevel::ShadowDistance));
    let finest = finest_half_width(settings.modern_level(ModernLevel::ShadowQuality)).min(outermost);
    std::iter::successors(Some(outermost), |width| Some(width / 2.0)).take_while(move |&width| width >= finest).take(SKY_SQUARE)
}

#[derive(Resource, Default)]
pub(super) struct SunLight {
    pub(super) light: Option<Quat>,
    pub(super) half_widths: Vec<f32>,
}

pub(super) fn extract_sun(mut sun: ResMut<SunLight>, settings: Extract<Option<Res<Settings>>>, suns: Extract<Query<(&GlobalTransform, &SunCasts), With<SunShadow>>>) {
    sun.light = suns.iter().find(|(_, casts)| casts.0).map(|(place, _)| place.rotation());
    let Some(settings) = settings.as_deref() else { return };
    sun.half_widths.clear();
    sun.half_widths.extend(level_half_widths(settings));
    sun.half_widths.reverse();
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Square {
    right: Vec3,
    up: Vec3,
    toward: Vec3,
    middle: Vec2,
    half_width: f32,
    height: f32,
}

impl Square {
    fn of(light: Quat, half_width: f32, eye: Vec3, was: Option<&Self>) -> Self {
        let [right, up, toward] = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| (light * axis).normalize());
        let (across, step) = (Vec2::new(eye.dot(right), eye.dot(up)), middle_step(half_width));
        let mut square = Self { right, up, toward, middle: (across / step).round() * step, half_width, height: (eye.y / ANCHOR_STEP).round() * ANCHOR_STEP };
        if let Some(was) = was.filter(|was| was.same_view(&square)) {
            if (across - was.middle).abs().max_element() <= MIDDLE_MOVE_AT * step {
                square.middle = was.middle;
            }
            if (eye.y - was.height).abs() <= ANCHOR_MOVE_AT * ANCHOR_STEP {
                square.height = was.height;
            }
        }
        square
    }

    fn same_view(&self, other: &Self) -> bool {
        (self.right, self.up, self.toward, self.half_width) == (other.right, other.up, other.toward, other.half_width)
    }

    pub(super) fn uv(&self, point: Vec3) -> Vec2 {
        Vec2::new(point.dot(self.right) - self.middle.x, self.middle.y - point.dot(self.up)) / (2.0 * self.half_width) + 0.5
    }

    pub(super) fn rect(&self, center: Vec3, half: Vec3) -> Option<[f32; 4]> {
        let reach = Vec2::new(half.dot(self.right.abs()), half.dot(self.up.abs())) / (2.0 * self.half_width);
        let (low, high) = (self.uv(center) - reach, self.uv(center) + reach);
        (low.cmplt(Vec2::ONE).all() && high.cmpgt(Vec2::ZERO).all()).then(|| [low.x, low.y, high.x, high.y].map(|edge| edge.clamp(0.0, 1.0)))
    }

    pub(super) fn tile_rows(&self) -> [[f32; 4]; 5] {
        let along = (self.height - self.middle.x * self.right.y - self.middle.y * self.up.y) / self.toward.y.max(f32::EPSILON);
        let origin = self.middle.x * self.right + self.middle.y * self.up + along * self.toward;
        let across = 1.0 / self.half_width;
        [(self.right * across).extend(0.0), (self.up * across).extend(0.0), Vec4::W, origin.extend(-1.0 / SQUARE_DEPTH_UNITS), Vec4::new(0.0, 0.0, 0.5, 0.0)].map(|row| row.to_array())
    }

    pub(super) fn record(&self) -> SquareRecord {
        SquareRecord { right: self.right, middle_x: self.middle.x, up: self.up, middle_y: self.middle.y, toward: self.toward, half_width: self.half_width, height: self.height, levels: 1 }
    }
}

fn middle_step(half_width: f32) -> f32 {
    2.0 * half_width / SQUARE_STEPS
}

pub(super) fn place_squares(sun: &SunLight, eye: Vec3, held: &[Option<Square>; SUN_SQUARES]) -> [Option<Square>; SUN_SQUARES] {
    let mut squares = [None; SUN_SQUARES];
    let Some(light) = sun.light else { return squares };
    for (at, &half_width) in sun.half_widths.iter().enumerate().take(SKY_SQUARE) {
        squares[at] = Some(Square::of(light, half_width, eye, held[at].as_ref()));
    }
    let sky = Transform::IDENTITY.looking_to(Vec3::NEG_Y, Vec3::Z).rotation;
    squares[SKY_SQUARE] = Some(Square::of(sky, SKY_HALF_WIDTH, eye, held[SKY_SQUARE].as_ref()));
    squares
}

pub(crate) fn finest_half_width(level: u8) -> f32 {
    match level {
        4.. => 256.0,
        2 | 3 => 512.0,
        _ => 1024.0,
    }
}

const MOVER_SHADOW_REACH: f32 = 8192.0;

const SHADOW_REACH: [f32; 5] = [2048.0, 4096.0, 8192.0, 16384.0, 32768.0];

pub(crate) fn shadow_reach(level: u8) -> f32 {
    SHADOW_REACH[usize::from(level.clamp(1, 5) - 1)]
}

pub(crate) fn sun_caster_reach(settings: &Settings) -> f32 {
    shadow_reach(settings.modern_level(ModernLevel::ShadowDistance)).min(MOVER_SHADOW_REACH)
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/lighting/lamps/sun_squares.rs"]
mod tests;

#[cfg(test)]
include!("../../../../p2-tests/unit/p2-render/lighting/lamps/sun_squares/support.rs");
