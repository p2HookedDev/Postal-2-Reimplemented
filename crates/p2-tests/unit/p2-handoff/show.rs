#[test]
fn rend_map_values_pick_retails_render_modes() {
    use super::RenderMode;
    assert_eq!([1, 13, 15].map(RenderMode::of), [RenderMode::Wire; 3]);
    assert_eq!([5, 30].map(RenderMode::of), [RenderMode::Lit; 2]);
    assert_eq!(RenderMode::of(7), RenderMode::LightingOnly);
    assert_eq!(RenderMode::of(8), RenderMode::DepthComplexity);
    assert_eq!([0, 2, 3, 4, 6].map(RenderMode::of), [RenderMode::Unlit; 5]);
}
