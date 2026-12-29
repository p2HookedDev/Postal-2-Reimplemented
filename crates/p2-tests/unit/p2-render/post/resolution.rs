use super::*;

#[test]
fn only_the_world_scales_and_the_display_rect_survives_resize() {
    let area = Viewport { physical_position: UVec2::new(320, 0), physical_size: UVec2::new(1920, 1080), ..Default::default() };
    for (percent, expected) in [(50, (960, 540)), (67, (1286, 724)), (125, (2400, 1350)), (200, (3840, 2160))] {
        let scene = ScaledScene::new(&area, percent, 8192).unwrap();
        assert_eq!(scene.size, UVec2::from(expected));
        let full = scene.destination(UVec2::new(2560, 1080)).unwrap();
        assert_eq!(full.physical_position, area.physical_position);
        assert_eq!(full.physical_size, area.physical_size);
        assert_eq!(scene.destination(UVec2::new(1000, 600)).unwrap().physical_size, UVec2::new(680, 600));
        assert!(scene.destination(UVec2::new(320, 720)).is_none());
        assert!(scene.destination(UVec2::ZERO).is_none());
    }
}

#[test]
fn a_pending_pipeline_or_oversized_request_keeps_the_native_path() {
    let plan = |size, percent, limit| ScaledScene::new(&Viewport { physical_size: size, ..Default::default() }, percent, limit);
    assert!(plan(UVec2::ZERO, 150, 4096).is_none());
    assert!(plan(UVec2::splat(1), 50, 4096).is_none());
    assert!(plan(UVec2::splat(1125), 100, 4096).is_none());
    assert!(plan(UVec2::splat(1125), 125, 0).is_none());
    assert!(plan(UVec2::splat(1125), 200, 2048).is_none());
    assert!(plan(UVec2::splat(u32::MAX), 200, u32::MAX).is_none());
    assert!(plan(UVec2::new(3840, 2160), 200, 16384).is_none());
    assert!(plan(UVec2::new(3840, 2160), 125, 16384).is_some());
    assert!(plan(UVec2::new(7680, 4320), 85, 16384).is_some());
}
