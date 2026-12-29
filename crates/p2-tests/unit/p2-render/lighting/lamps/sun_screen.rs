use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn the_pass_dispatches_the_groups_the_shader_declares_and_writes_whole_texels_of_the_screen_suns_four_rows() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/sun_screen.wesl"));
    assert_eq!(shader_const(shader, "TILE_SIDE"), f64::from(GROUP_SIDE));
    assert!(shader.contains("@workgroup_size(TILE_SIDE, TILE_SIDE, 1)"));
    let reads = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
    assert_eq!(shader_const(reads, "SCREEN_SUN_PIXELS"), 4.0);
    assert_eq!(GROUP_SIDE % 4, 0);
}
