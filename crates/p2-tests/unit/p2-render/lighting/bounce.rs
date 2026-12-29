use super::*;
use bevy::math::{Vec2, Vec3};

#[test]
fn only_the_ultra_indirect_level_draws_the_screen_bounce() {
    assert!((0..SCREEN_BOUNCE_LEVEL).all(|level| strength(level).is_none()));
    assert_eq!(strength(SCREEN_BOUNCE_LEVEL), Some(STRENGTH));
}

fn snorm16(value: f32) -> u32 {
    u32::from((0.5 + 32767.0 * value.clamp(-1.0, 1.0)).floor() as i16 as u16)
}

fn unsnorm16(bits: u32) -> f32 {
    (f32::from(bits as u16 as i16) / 32767.0).max(-1.0)
}

fn sign_not_zero(value: f32) -> f32 {
    if value >= 0.0 { 1.0 } else { -1.0 }
}

fn pack_normal(n: Vec3) -> u32 {
    let p = Vec2::new(n.x, n.y) / (n.x.abs() + n.y.abs() + n.z.abs());
    let p = if n.z < 0.0 { (Vec2::ONE - Vec2::new(p.y.abs(), p.x.abs())) * Vec2::new(sign_not_zero(p.x), sign_not_zero(p.y)) } else { p };
    snorm16(p.x) | (snorm16(p.y) << 16)
}

fn unpack_normal(packed: u32) -> Vec3 {
    let e = Vec2::new(unsnorm16(packed), unsnorm16(packed >> 16));
    let z = 1.0 - e.x.abs() - e.y.abs();
    let xy = e - Vec2::new(sign_not_zero(e.x), sign_not_zero(e.y)) * (-z).max(0.0);
    xy.extend(z).normalize()
}

#[test]
fn the_packed_normal_round_trips_ten_times_finer_than_the_prepass_normal() {
    use bevy::core_pipeline::prepass::NORMAL_PREPASS_FORMAT;
    assert_eq!(NORMAL_PREPASS_FORMAT, TextureFormat::Rgb10a2Unorm);
    let prepass_step = 2.0 / 1023.0;
    let (rings, around) = (181, 360);
    let sphere = (0..rings).flat_map(|ring| {
        let polar = std::f32::consts::PI * ring as f32 / (rings - 1) as f32;
        (0..around).map(move |step| {
            let azimuth = std::f32::consts::TAU * step as f32 / around as f32;
            Vec3::new(polar.sin() * azimuth.cos(), polar.sin() * azimuth.sin(), polar.cos())
        })
    });
    let worst = sphere.map(|n| (unpack_normal(pack_normal(n)) - n).length()).fold(0.0, f32::max);
    assert!(worst < prepass_step / 10.0, "worst round trip {worst}");
    for axis in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
        assert!(unpack_normal(pack_normal(axis * 0.6)).distance(axis) < 1e-4, "{axis}");
    }
}

#[test]
fn light_mips_stop_at_one_texel_and_at_the_cap() {
    assert_eq!(light_mips(UVec2::ONE), 1);
    assert_eq!(light_mips(UVec2::new(4, 2)), 3);
    assert_eq!(light_mips(UVec2::new(960, 540)), LIGHT_MIPS);
}
