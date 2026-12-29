use super::*;

#[test]
fn the_horizontal_view_is_kept_at_any_aspect() {
    assert!((vertical_fov(90.0, 1.0) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert!(vertical_fov(90.0, 32.0 / 9.0) < vertical_fov(90.0, WIDEST));
}

#[test]
fn side_bars_leave_a_centred_sixteen_nine() {
    assert_eq!(centred_wide(UVec2::ZERO, UVec2::new(3440, 1440)), (UVec2::new(440, 0), UVec2::new(2560, 1440)));
    assert_eq!(centred_wide(UVec2::ZERO, UVec2::new(1920, 1080)), (UVec2::ZERO, UVec2::new(1920, 1080)));
    assert_eq!(centred_wide(UVec2::ZERO, UVec2::new(1024, 768)), (UVec2::ZERO, UVec2::new(1024, 768)));
}

#[test]
fn the_hud_area_is_sixteen_nine_in_the_middle() {
    let wide = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(3840.0, 1080.0));
    assert_eq!(hud_area(wide), egui::Rect::from_min_size(egui::pos2(960.0, 0.0), egui::vec2(1920.0, 1080.0)));
    let narrow = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 1024.0));
    assert_eq!(hud_area(narrow), narrow);
}

#[test]
fn panini_is_off_at_zero_and_zooms_in_to_fill_the_frame() {
    assert_eq!(panini(0, 1.5, 2.4), Vec3::ZERO);
    let warp = panini(10, vertical_fov(110.0, 21.0 / 9.0), 21.0 / 9.0);
    assert_eq!(warp.x, 1.0);
    assert!(warp.z > 0.0 && warp.z < 1.0, "{warp}");
}
