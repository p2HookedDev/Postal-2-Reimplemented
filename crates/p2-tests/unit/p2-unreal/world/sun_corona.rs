use super::*;

#[test]
fn the_sun_lies_behind_the_facing() {
    let toward = toward_sun(Rotator { pitch: 0, yaw: 0, roll: 0 });
    assert!((toward.x + 1.0).abs() < 1e-5 && toward.y.abs() < 1e-5 && toward.z.abs() < 1e-5);
    let toward = toward_sun(Rotator { pitch: -8192, yaw: 16384, roll: 0 });
    assert!(toward.x.abs() < 1e-5 && (toward.y + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4 && (toward.z - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
}
