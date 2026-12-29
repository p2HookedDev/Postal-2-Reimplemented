use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn workgroup_matches_the_shader() {
    assert_eq!(shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/modern_bloom.wesl")), "WORKGROUP"), f64::from(WORKGROUP));
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(BloomStep as "BloomStep" in FILE, { threshold, viewport, blend });
}
