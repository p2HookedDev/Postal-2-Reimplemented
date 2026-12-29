use super::*;

#[test]
fn only_whole_pixels_per_texel_sample_the_nearest() {
    assert!(whole_per_texel(64.0, 32.0));
    assert!(whole_per_texel(32.0, 32.0));
    assert!(!whole_per_texel(480.0, 256.0));
    assert!(!whole_per_texel(16.0, 32.0));
    assert!(!whole_per_texel(10.0, 0.0));
    assert!(!whole_per_texel(-64.0, 32.0));
}

#[test]
fn places_land_on_whole_pixels() {
    assert_eq!(on_pixel(egui::pos2(10.3, 4.6), 2.0), egui::pos2(10.5, 4.5));
}
