use super::*;
use p2_host::settings::{MODERN_GRAPHICS, MODERN_PHOTO_ACTIVE, MODERN_PHOTO_BLUR, MODERN_PHOTO_FOCUS};

#[test]
fn focus_doubles_every_four_levels() {
    assert!((focus_distance(0) - NEAREST_FOCUS).abs() < 1e-3);
    assert!((focus_distance(4) - 64.0).abs() < 1e-3);
    assert!((focus_distance(36) - 16384.0).abs() < 0.1);
}

#[test]
fn the_photo_lens_needs_photo_mode_a_focus_and_a_blur() {
    let settings = |active: &str, focus: &str, blur: &str| {
        Settings::read(|query| match query {
            MODERN_GRAPHICS => "True".to_owned(),
            MODERN_PHOTO_ACTIVE => active.to_owned(),
            MODERN_PHOTO_FOCUS => focus.to_owned(),
            MODERN_PHOTO_BLUR => blur.to_owned(),
            _ => String::new(),
        })
    };
    assert!(photo_lens(&settings("0", "8", "5")).is_none());
    assert!(photo_lens(&settings("1", "0", "5")).is_none());
    assert!(photo_lens(&settings("1", "8", "0")).is_none());
    let (soft, strong) = (photo_lens(&settings("1", "8", "2")).expect("open"), photo_lens(&settings("1", "8", "10")).expect("open"));
    assert!((soft.focal_distance - focus_distance(8)).abs() < 1e-3);
    assert!(strong.aperture_f_stops < soft.aperture_f_stops);
}
