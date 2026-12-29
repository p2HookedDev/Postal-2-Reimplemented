use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(SunShafts as "Shafts" in FILE, { sun });
}

#[test]
fn the_shader_holds_the_same_source_reach() {
    let source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/sun_shafts.wesl"));
    assert_eq!(shader_const(source, "SOURCE_REACH") as f32, SOURCE_REACH);
}

#[test]
fn the_passes_run_only_while_the_source_reaches_the_screen() {
    let aspect = 16.0 / 9.0;
    assert!(SunShafts::new(Vec2::splat(0.5), aspect).is_some());
    assert!(SunShafts::new(Vec2::new(1.0 + (SOURCE_REACH - 0.01) / aspect, 0.5), aspect).is_some());
    assert!(SunShafts::new(Vec2::new(1.0 + (SOURCE_REACH + 0.01) / aspect, 0.5), aspect).is_none());
    assert!(SunShafts::new(Vec2::new(0.5, -(SOURCE_REACH + 0.01)), aspect).is_none());
}
