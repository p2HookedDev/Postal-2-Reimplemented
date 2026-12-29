use super::*;

#[test]
fn a_fire_beside_a_lit_one_gives_only_what_the_lit_one_lacks() {
    let lit = |x: f32, brightness: f32| MeshLight { location: Vector::new(x, 0.0, 0.0), brightness, ..MeshLight::default() };
    assert_eq!(fire_share(Vector::ZERO, 1.0, &[]), 1.0);
    assert_eq!(fire_share(Vector::ZERO, 1.0, &[lit(100.0, FIRE_BRIGHTNESS)]), 0.0);
    assert_eq!(fire_share(Vector::ZERO, 1.0, &[lit(100.0, FIRE_BRIGHTNESS * 0.25)]), 0.75);
    assert_eq!(fire_share(Vector::ZERO, 0.5, &[lit(FIRE_SPACING + 1.0, FIRE_BRIGHTNESS)]), 0.5);
}

#[test]
fn a_flash_is_full_when_new_and_gone_after_its_fade() {
    assert_eq!(flash_share(0.0), 1.0);
    assert_eq!(flash_share(FLASH_FULL_SECONDS), 1.0);
    assert!((flash_share(FLASH_FULL_SECONDS + FLASH_FADE_SECONDS / 2.0) - 0.5).abs() < 1e-6);
    assert_eq!(flash_share(1.0), 0.0);
}
