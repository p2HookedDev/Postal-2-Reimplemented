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
pub(super) fn low_sun() -> Quat {
    Quat::from_rotation_y(0.6) * Quat::from_rotation_x(-0.5)
}

#[cfg(test)]
pub(super) fn sun_of(light: Quat, half_widths: &[f32]) -> SunLight {
    SunLight { light: Some(light), half_widths: half_widths.to_vec() }
}

#[cfg(test)]
pub(super) fn eye_over(light: Quat, across: Vec2, height: f32) -> Vec3 {
    let [right, up, toward] = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| light * axis);
    let base = across.x * right + across.y * up;
    base + toward * ((height - base.y) / toward.y)
}

#[cfg(test)]
mod tests {
    use p2_host::settings::{MODERN_GRAPHICS, MODERN_SHADOW_DISTANCE, MODERN_SHADOW_QUALITY, Settings};

    #[test]
    fn sun_shadow_quality_follows_its_levels() {
        assert_eq!([0, 1, 2, 3, 4].map(finest_half_width), [1024.0, 1024.0, 512.0, 512.0, 256.0]);
        assert_eq!([1, 2, 3, 4, 5].map(shadow_reach), [2048.0, 4096.0, 8192.0, 16384.0, 32768.0]);
    }

    use super::*;
    use crate::gpu::shaders::shader_const;

    const TILES: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_tiles.wesl"));
    const COMMON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/shadow_common.wesl"));

    fn settings(quality: u8, distance: u8) -> Settings {
        Settings::read(move |query| match query {
            MODERN_GRAPHICS => "True".to_owned(),
            MODERN_SHADOW_QUALITY => quality.to_string(),
            MODERN_SHADOW_DISTANCE => distance.to_string(),
            _ => String::new(),
        })
    }

    #[test]
    fn a_squares_middle_sits_on_whole_steps_and_follows_the_eye_a_step_at_a_time() {
        let light = low_sun();
        let square = Square::of(light, 512.0, eye_over(light, Vec2::new(1000.3, -77.7), 41.0), None);
        assert_eq!(middle_step(square.half_width), 128.0);
        for value in [square.middle.x, square.middle.y] {
            assert!((value / middle_step(square.half_width)).fract() == 0.0, "{value}");
        }
        assert!(square.middle.distance(Vec2::new(1024.0, -128.0)) < 1e-3 && square.height == 0.0);
        let at = |x: f32, y: f32, height: f32| Square::of(light, 512.0, eye_over(light, Vec2::new(x, y), height), Some(&square));
        assert_eq!(at(1000.3, -77.7, 768.0).height, 0.0, "within three quarters of an anchor step");
        assert_eq!(at(1000.3, -77.7, 769.0).height, 1024.0);
        assert_eq!(at(1024.0 + 95.0, -128.0 - 95.0, 41.0).middle, square.middle, "within three quarters of a step");
        assert!(at(1000.3 + 256.0, -77.7 - 128.0, 41.0).middle.distance(Vec2::new(1280.0, -256.0)) < 1e-3, "two steps across, one down");
    }

    #[test]
    fn the_squares_reach_the_shadow_distance_and_shadow_reach_32768_at_distance_5() {
        assert_eq!(level_half_widths(&settings(1, 1)).collect::<Vec<_>>(), [2048.0, 1024.0]);
        assert_eq!(level_half_widths(&settings(4, 3)).collect::<Vec<_>>(), [8192.0, 4096.0, 2048.0, 1024.0, 512.0, 256.0]);
        assert_eq!(level_half_widths(&settings(3, 5)).collect::<Vec<_>>(), [32768.0, 16384.0, 8192.0, 4096.0, 2048.0, 1024.0, 512.0]);
        assert_eq!(level_half_widths(&settings(4, 5)).collect::<Vec<_>>(), [32768.0, 16384.0, 8192.0, 4096.0, 2048.0, 1024.0, 512.0, 256.0]);
        let sun = |quality: u8, distance: u8| {
            let mut half_widths: Vec<f32> = level_half_widths(&settings(quality, distance)).collect();
            half_widths.reverse();
            SunLight { light: Some(low_sun()), half_widths }
        };
        for quality in 1..=4 {
            for distance in 1..=5 {
                let squares = place_squares(&sun(quality, distance), Vec3::ZERO, &[None; SUN_SQUARES]);
                let levels: Vec<f32> = squares[..SKY_SQUARE].iter().flatten().map(|square| square.half_width).collect();
                assert!(levels.windows(2).all(|pair| pair[0] < pair[1]), "finest first: {levels:?}");
                assert!(!levels.contains(&SKY_HALF_WIDTH));
                assert_eq!(levels.last().copied(), Some(shadow_reach(distance)), "quality {quality} distance {distance}");
                assert!(squares[SKY_SQUARE].is_some_and(|sky| sky.half_width == SKY_HALF_WIDTH && sky.toward.distance(Vec3::Y) < 1e-6));
                assert!(levels.windows(2).all(|pair| shader_const(COMMON, "LEVEL_USABLE") as f32 * pair[1] >= pair[0]), "each square's reach meets the next finer one's");
            }
        }
        let far = place_squares(&sun(4, 5), Vec3::ZERO, &[None; SUN_SQUARES]);
        assert_eq!(far[7].map(|square| square.half_width), Some(32768.0));
        assert_eq!(place_squares(&SunLight::default(), Vec3::ZERO, &[None; SUN_SQUARES]), [None; SUN_SQUARES], "no squares while the sun casts no shadow");
    }

    /// `sun_pick` of `lamp_tiles.wesl` on flat ground.
    fn sun_pick(halves: &[f32], distance: f32) -> Option<(usize, Option<usize>, f32, f32)> {
        let [from, usable, last_from, last_to] = ["LEVEL_FADE_FROM", "LEVEL_USABLE", "LAST_LEVEL_FADE_FROM", "LAST_LEVEL_FADE_TO"].map(|name| shader_const(COMMON, name) as f32);
        let mut usable_squares = halves.iter().enumerate().filter(|&(_, &half)| distance / half < usable);
        let (best, &half) = usable_squares.next()?;
        let next = usable_squares.next().map(|(at, _)| at);
        let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
        let fade = if next.is_none() { smooth(((distance / half - last_from) / (last_to - last_from)).clamp(0.0, 1.0)) } else { 0.0 };
        let blend = if next.is_some() && distance / half > from { (distance / half - from) / (usable - from) } else { 0.0 };
        Some((best, next, blend, fade))
    }

    #[test]
    fn a_point_reads_the_finest_square_near_the_eye_blends_into_the_next_and_fades_out_past_the_last() {
        let halves = [512.0, 2048.0, 8192.0, 32768.0];
        assert_eq!(sun_pick(&halves, 100.0), Some((0, Some(1), 0.0, 0.0)));
        let (best, next, blend, _) = sun_pick(&halves, 300.0).unwrap();
        assert!(best == 0 && next == Some(1) && blend > 0.0 && blend < 1.0, "the fade band reads both squares: {blend}");
        assert_eq!(sun_pick(&halves, 1000.0).map(|pick| pick.0), Some(1));
        assert_eq!(sun_pick(&halves, 20000.0).map(|pick| (pick.0, pick.1)), Some((3, None)));
        assert!(sun_pick(&halves, 23000.0).unwrap().3 > 0.0, "the last square fades toward lit");
        assert_eq!(sun_pick(&halves, 30000.0), None);
    }

    #[test]
    fn a_box_shades_the_squares_part_under_it_along_the_light() {
        let square = Square::of(low_sun(), 512.0, Vec3::ZERO, None);
        let middle = square.middle.x * square.right + square.middle.y * square.up;
        let [u0, v0, u1, v1] = square.rect(middle + square.toward * 300.0, Vec3::splat(10.0)).unwrap();
        assert!((u0 + u1 - 1.0).abs() < 1e-5 && (v0 + v1 - 1.0).abs() < 1e-5 && u1 - u0 < 0.05, "a box over the middle, wherever along the light");
        assert_eq!(square.rect(middle + square.right * 2000.0, Vec3::splat(10.0)), None);
        assert_eq!(square.rect(middle, Vec3::splat(5000.0)), Some([0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn a_square_record_holds_its_view() {
        let square = Square::of(low_sun(), 2048.0, eye_over(low_sun(), Vec2::new(512.0, 1024.0), 64.0), None);
        let record = square.record();
        assert!((record.middle_x - 512.0).abs() < 1e-3 && (record.middle_y - 1024.0).abs() < 1e-3 && (record.half_width, record.height) == (2048.0, 0.0));
        assert_eq!(record.levels, 1);
    }

    #[test]
    fn the_shader_reads_squares_as_they_are_placed() {
        assert_eq!(shader_const(TILES, "SQUARE_DEPTH_UNITS") as f32, SQUARE_DEPTH_UNITS);
    }
}
