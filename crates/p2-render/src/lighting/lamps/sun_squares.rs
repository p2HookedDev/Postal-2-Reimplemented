use bevy::ecs::prelude::{Query, Res, ResMut, Resource, With};
use bevy::math::{IVec2, Quat, Vec2, Vec3, Vec4};
use bevy::render::Extract;
use bevy::transform::components::{GlobalTransform, Transform};
use p2_host::settings::{ModernLevel, Settings};

use super::book::SquareRecord;
use super::pages::{LampPages, SQUARE_FLOOR, SQUARE_LEVELS, SUN_SQUARES, pages_across};
use crate::modern::{shadow_reach, sun_quality};
use crate::world::components::{SunCasts, SunShadow};

/// Mirrors `lamp_tiles.wesl`: a square's page stores a caster's height under the square's anchor over this, so R16F
/// holds a height near the anchor to a small part of a unit.
pub(super) const SQUARE_DEPTH_UNITS: f32 = 65536.0;
pub(super) const SKY_SQUARE: usize = SUN_SQUARES - 1;
/// Not a power of two, so it never shares a width with a level square.
pub(super) const SKY_HALF_WIDTH: f32 = 24576.0;
/// The anchor height moves in whole steps of this once the eye is `ANCHOR_MOVE_AT` of a step from it, the same for every
/// square, so only a large climb drops their pages.
const ANCHOR_STEP: f32 = 1024.0;
const ANCHOR_MOVE_AT: f32 = 0.75;
/// A square's middle moves by a whole floor page once the eye is this share of one from it.
const MIDDLE_MOVE_AT: f32 = 0.75;
/// Mirror `shadow_common.wesl`: a pixel reads the first square whose middle it is less than `LEVEL_USABLE` half widths
/// from, past `LEVEL_FADE_FROM` blended with the next one.
const LEVEL_FADE_FROM: f32 = 0.45;
const LEVEL_USABLE: f32 = 0.75;
/// A shadow map this many texels across reads a square's finest mip, 32 pages of 126 texels.
const FINEST_MAP_TEXELS: u32 = 4096;

/// The level squares' half widths, widest first: the Shadow distance's reach, then a quarter of each, as many as the
/// Shadow quality keeps.
pub(super) fn level_half_widths(settings: &Settings) -> impl Iterator<Item = f32> {
    let outermost = shadow_reach(settings.modern_level(ModernLevel::ShadowDistance));
    std::iter::successors(Some(outermost), |width| Some(width / 4.0)).take(sun_quality(settings.modern_level(ModernLevel::ShadowQuality)).1)
}

/// The sun's light axes while it casts shadows, the level squares' half widths finest first, and the finest mip the
/// Shadow quality reads.
#[derive(Resource, Default)]
pub(super) struct SunLight {
    pub(super) light: Option<Quat>,
    pub(super) half_widths: Vec<f32>,
    pub(super) finest: u8,
}

pub(super) fn extract_sun(mut sun: ResMut<SunLight>, settings: Extract<Option<Res<Settings>>>, suns: Extract<Query<(&GlobalTransform, &SunCasts), With<SunShadow>>>) {
    sun.light = suns.iter().find(|(_, casts)| casts.0).map(|(place, _)| place.rotation());
    let Some(settings) = settings.as_deref() else { return };
    sun.half_widths.clear();
    sun.half_widths.extend(level_half_widths(settings));
    sun.half_widths.reverse();
    sun.finest = finest_mip(sun_quality(settings.modern_level(ModernLevel::ShadowQuality)).0 as u32);
}

/// A sun square or the sky square, an orthographic owner of pool pages: the light's axes across it and toward the light,
/// its middle and half width across them, the height its pages' depths fall from, and the finest mip the Shadow
/// quality reads. It moves by whole pages of its floor mip, so a page it keeps holds the same ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Square {
    right: Vec3,
    up: Vec3,
    toward: Vec3,
    middle: Vec2,
    half_width: f32,
    height: f32,
    finest: u8,
}

/// How a square moved since its pages were drawn: by whole floor pages in columns and rows, or so that its pages no
/// longer hold (a new light, width or anchor height, or a move past its width).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SquareMove {
    Kept,
    Shifted(IVec2),
    Lost,
}

impl Square {
    fn of(light: Quat, half_width: f32, eye: Vec3, finest: u8, was: Option<&Self>) -> Self {
        let [right, up, toward] = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| (light * axis).normalize());
        let (across, step) = (Vec2::new(eye.dot(right), eye.dot(up)), floor_step(half_width));
        let mut square = Self { right, up, toward, middle: (across / step).round() * step, half_width, height: (eye.y / ANCHOR_STEP).round() * ANCHOR_STEP, finest };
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

    /// A point's place across the square, 0 to 1 with rows from the top, as the pages are drawn.
    pub(super) fn uv(&self, point: Vec3) -> Vec2 {
        Vec2::new(point.dot(self.right) - self.middle.x, self.middle.y - point.dot(self.up)) / (2.0 * self.half_width) + 0.5
    }

    /// Whether a pixel that reads this square, not `finer`, the next finer square, can show a shadow of the box around
    /// `center` with `half` its sides, for the eye at `eye`.
    pub(super) fn reads_box(&self, finer: Option<&Self>, eye: Vec3, center: Vec3, half: Vec3) -> bool {
        let Some([low_x, low_y, high_x, high_y]) = self.rect(center, half) else { return false };
        let eye = self.uv(eye);
        let near = Vec2::new((low_x - eye.x).max(eye.x - high_x), (low_y - eye.y).max(eye.y - high_y)).max(Vec2::ZERO).max_element();
        let far = Vec2::new((low_x - eye.x).abs().max((high_x - eye.x).abs()), (low_y - eye.y).abs().max((high_y - eye.y).abs())).max_element();
        let inner = finer.map_or(0.0, |finer| LEVEL_FADE_FROM * finer.half_width / self.half_width);
        2.0 * near < LEVEL_USABLE && 2.0 * far >= inner
    }

    pub(super) fn rect(&self, center: Vec3, half: Vec3) -> Option<[f32; 4]> {
        let reach = Vec2::new(half.dot(self.right.abs()), half.dot(self.up.abs())) / (2.0 * self.half_width);
        let (low, high) = (self.uv(center) - reach, self.uv(center) + reach);
        (low.cmplt(Vec2::ONE).all() && high.cmpgt(Vec2::ZERO).all()).then(|| [low.x, low.y, high.x, high.y].map(|edge| edge.clamp(0.0, 1.0)))
    }

    pub(super) fn page_rows(&self) -> [[f32; 4]; 5] {
        let along = (self.height - self.middle.x * self.right.y - self.middle.y * self.up.y) / self.toward.y.max(f32::EPSILON);
        let origin = self.middle.x * self.right + self.middle.y * self.up + along * self.toward;
        let across = 1.0 / self.half_width;
        [(self.right * across).extend(0.0), (self.up * across).extend(0.0), Vec4::W, origin.extend(-1.0 / SQUARE_DEPTH_UNITS), Vec4::new(0.0, 0.0, 0.5, 0.0)].map(|row| row.to_array())
    }

    pub(super) fn record(&self, pages: LampPages) -> SquareRecord {
        SquareRecord {
            right: self.right,
            middle_x: self.middle.x,
            up: self.up,
            middle_y: self.middle.y,
            toward: self.toward,
            half_width: self.half_width,
            height: self.height,
            first: pages.first,
            levels: u32::from(pages.levels),
            finest: u32::from(self.finest),
        }
    }
}

/// A floor page's width, the step a square of `half_width` moves by.
fn floor_step(half_width: f32) -> f32 {
    2.0 * half_width / pages_across(SQUARE_LEVELS, SQUARE_FLOOR) as f32
}

/// The finest square mip a shadow map of `map_size` texels across matches.
fn finest_mip(map_size: u32) -> u8 {
    ((FINEST_MAP_TEXELS / map_size.max(1)).max(1).ilog2() as u8).min(SQUARE_FLOOR)
}

/// This frame's squares around the eye: the sun's levels finest first, then the sky's looking straight down, none while
/// the sun casts no shadow. `held`: the squares the pages were last drawn for, whose middles and anchor heights stay
/// until the eye moves off them.
pub(super) fn place_squares(sun: &SunLight, eye: Vec3, held: &[Option<Square>; SUN_SQUARES]) -> [Option<Square>; SUN_SQUARES] {
    let mut squares = [None; SUN_SQUARES];
    let Some(light) = sun.light else { return squares };
    for (at, &half_width) in sun.half_widths.iter().enumerate().take(SKY_SQUARE) {
        squares[at] = Some(Square::of(light, half_width, eye, sun.finest, held[at].as_ref()));
    }
    let sky = Transform::IDENTITY.looking_to(Vec3::NEG_Y, Vec3::Z).rotation;
    squares[SKY_SQUARE] = Some(Square::of(sky, SKY_HALF_WIDTH, eye, sun.finest, held[SKY_SQUARE].as_ref()));
    squares
}

pub(super) fn square_move(was: Option<&Square>, now: Option<&Square>) -> SquareMove {
    match (was, now) {
        (None, None) => SquareMove::Kept,
        (Some(was), Some(now)) if was.same_view(now) && was.height == now.height => {
            let by = ((now.middle - was.middle) / floor_step(now.half_width)).round().as_ivec2();
            match by.abs().max_element() {
                0 => SquareMove::Kept,
                steps if steps < pages_across(SQUARE_LEVELS, SQUARE_FLOOR) as i32 => SquareMove::Shifted(IVec2::new(-by.x, by.y)),
                _ => SquareMove::Lost,
            }
        }
        _ => SquareMove::Lost,
    }
}

#[cfg(test)]
pub(super) fn low_sun() -> Quat {
    Quat::from_rotation_y(0.6) * Quat::from_rotation_x(-0.5)
}

/// A sun of `light` with level squares of `half_widths`, finest first, read to their finest mip.
#[cfg(test)]
pub(super) fn sun_of(light: Quat, half_widths: &[f32]) -> SunLight {
    SunLight { light: Some(light), half_widths: half_widths.to_vec(), finest: 0 }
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

    use super::*;
    use crate::gpu::shaders::shader_const;
    use crate::lighting::lamps::pages::{PAGE_CONTENT, PageMap, page_pick};
    use crate::modern::shadow_reach;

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

    fn pages() -> LampPages {
        LampPages { first: 1000, levels: SQUARE_LEVELS, floor: SQUARE_FLOOR, map: PageMap::Square }
    }

    #[test]
    fn a_squares_middle_sits_on_whole_texels_of_every_mip_and_follows_the_eye_a_floor_page_at_a_time() {
        let light = low_sun();
        let square = Square::of(light, 512.0, eye_over(light, Vec2::new(1000.3, -77.7), 41.0), 0, None);
        assert_eq!(floor_step(square.half_width), 128.0, "a floor page");
        for mip in 0..=SQUARE_FLOOR {
            let texel = texel(square.half_width, mip);
            for value in [square.middle.x, square.middle.y] {
                assert!((value / floor_step(square.half_width)).fract() == 0.0 && ((value / texel).round() * texel - value).abs() < 1e-3, "{value} at mip {mip}");
            }
        }
        assert!(square.middle.distance(Vec2::new(1024.0, -128.0)) < 1e-3 && square.height == 0.0);
        let at = |x: f32, y: f32, height: f32| Square::of(light, 512.0, eye_over(light, Vec2::new(x, y), height), 0, Some(&square));
        assert_eq!(at(1000.3, -77.7, 768.0).height, 0.0, "within three quarters of an anchor step");
        assert_eq!(at(1000.3, -77.7, 769.0).height, 1024.0);
        assert_eq!(at(1024.0 + 95.0, -128.0 - 95.0, 41.0).middle, square.middle, "within three quarters of a floor page");
        let now = at(1000.3 + 256.0, -77.7 - 128.0, 41.0);
        assert_eq!(square_move(Some(&square), Some(&now)), SquareMove::Shifted(IVec2::new(-2, -1)), "a floor page is a step: columns left, rows up");
        assert_eq!(square_move(Some(&square), Some(&Square { height: 1024.0, ..square })), SquareMove::Lost);
        assert_eq!(square_move(Some(&square), Some(&Square { middle: square.middle + 2.0 * square.half_width, ..square })), SquareMove::Lost, "past the square");
        assert_eq!(square_move(Some(&square), None), SquareMove::Lost);
        assert_eq!(square_move(Some(&square), Some(&Square { finest: 2, ..square })), SquareMove::Kept, "a coarser quality reads the same pages");
    }

    #[test]
    fn the_squares_reach_the_shadow_distance_and_shadow_reach_32768_at_distance_5() {
        assert_eq!(level_half_widths(&settings(1, 1)).collect::<Vec<_>>(), [2048.0, 512.0, 128.0]);
        assert_eq!(level_half_widths(&settings(4, 5)).collect::<Vec<_>>(), [32768.0, 8192.0, 2048.0, 512.0]);
        let sun = |quality: u8, distance: u8| {
            let mut half_widths: Vec<f32> = level_half_widths(&settings(quality, distance)).collect();
            half_widths.reverse();
            SunLight { light: Some(low_sun()), half_widths, finest: finest_mip(sun_quality(quality).0 as u32) }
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
        assert_eq!(far[3].map(|square| (square.half_width, square.finest)), Some((32768.0, 0)));
        assert_eq!([4096, 2048, 1024].map(finest_mip), [0, 1, 2]);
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

    fn texel(half_width: f32, mip: u8) -> f32 {
        2.0 * half_width / (PAGE_CONTENT as f32 * pages_across(SQUARE_LEVELS, mip) as f32)
    }

    #[test]
    fn a_point_reads_the_finest_square_near_the_eye_blends_into_the_next_and_fades_out_past_the_last() {
        assert_eq!(["LEVEL_FADE_FROM", "LEVEL_USABLE"].map(|name| shader_const(COMMON, name) as f32), [LEVEL_FADE_FROM, LEVEL_USABLE]);
        let halves = [512.0, 2048.0, 8192.0, 32768.0];
        assert_eq!(sun_pick(&halves, 100.0), Some((0, Some(1), 0.0, 0.0)));
        let (best, next, blend, _) = sun_pick(&halves, 300.0).unwrap();
        assert!(best == 0 && next == Some(1) && blend > 0.0 && blend < 1.0, "the fade band reads both squares: {blend}");
        assert_eq!(sun_pick(&halves, 1000.0).map(|pick| pick.0), Some(1));
        assert_eq!(sun_pick(&halves, 20000.0).map(|pick| (pick.0, pick.1)), Some((3, None)));
        assert!(sun_pick(&halves, 23000.0).unwrap().3 > 0.0, "the last square fades toward lit");
        assert_eq!(sun_pick(&halves, 30000.0), None);
        let ultra = 2.0 * (58.7f32.to_radians() * 0.5).tan() / 1440.0 * 0.75;
        let square_mip = |half: f32, finest: u8, footprint: f32, width: f32| page_pick(half, SQUARE_LEVELS, footprint.max(texel(half, finest)), width, false).0.min(SQUARE_FLOOR);
        for half_width in halves {
            for share in [0.1, 0.4, 0.74] {
                assert_eq!(square_mip(half_width, 0, share * half_width * ultra, 0.0), 0, "a texel no wider than a pixel across the square's reach: {half_width} {share}");
            }
        }
        assert_eq!([1, 2].map(|finest| square_mip(512.0, finest, 100.0 * ultra, 0.0)), [1, 2], "the old maps' texels at High and Low");
        assert_eq!(square_mip(512.0, 0, 100.0 * ultra, 4.0 * texel(512.0, 0)), 1, "a wide edge reads a coarser mip");
    }

    #[test]
    fn a_box_shades_the_squares_part_under_it_along_the_light() {
        let square = Square::of(low_sun(), 512.0, Vec3::ZERO, 0, None);
        let middle = square.middle.x * square.right + square.middle.y * square.up;
        let [u0, v0, u1, v1] = square.rect(middle + square.toward * 300.0, Vec3::splat(10.0)).unwrap();
        assert!((u0 + u1 - 1.0).abs() < 1e-5 && (v0 + v1 - 1.0).abs() < 1e-5 && u1 - u0 < 0.05, "a box over the middle, wherever along the light");
        assert_eq!(square.rect(middle + square.right * 2000.0, Vec3::splat(10.0)), None);
        assert_eq!(square.rect(middle, Vec3::splat(5000.0)), Some([0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn a_square_record_holds_its_view_and_pages() {
        let square = Square::of(low_sun(), 2048.0, eye_over(low_sun(), Vec2::new(512.0, 1024.0), 64.0), 1, None);
        let record = square.record(pages());
        assert!((record.middle_x - 512.0).abs() < 1e-3 && (record.middle_y - 1024.0).abs() < 1e-3 && (record.half_width, record.height) == (2048.0, 0.0));
        assert_eq!((record.first, record.levels, record.finest), (1000, u32::from(SQUARE_LEVELS), 1));
    }

    #[test]
    fn the_shader_reads_squares_as_they_are_placed() {
        assert_eq!(shader_const(TILES, "SQUARE_DEPTH_UNITS") as f32, SQUARE_DEPTH_UNITS);
        assert_eq!(shader_const(TILES, "SQUARE_FLOOR") as u8, SQUARE_FLOOR);
    }
}
