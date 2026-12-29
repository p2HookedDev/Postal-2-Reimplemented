use super::*;

#[test]
fn the_cover_holds_until_the_scene_starts_then_fades() {
    let mut cover = BootCover::default();
    assert_eq!(cover.opacity(0.1, false), 1.0);
    assert_eq!(cover.opacity(0.1, true), 1.0);
    assert!((cover.opacity(COVER_FADE / 2.0, true) - 0.5).abs() < 1e-5);
    assert_eq!(cover.opacity(COVER_FADE, false), 0.0);
}

#[test]
fn a_scene_that_never_starts_still_fades_after_the_hold() {
    let mut cover = BootCover::default();
    assert_eq!(cover.opacity(COVER_HOLD / 2.0, false), 1.0);
    assert_eq!(cover.opacity(COVER_HOLD / 2.0, false), 1.0);
    assert_eq!(cover.opacity(COVER_FADE, false), 0.0);
}
