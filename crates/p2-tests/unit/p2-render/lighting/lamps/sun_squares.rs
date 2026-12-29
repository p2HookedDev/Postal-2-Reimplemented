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
