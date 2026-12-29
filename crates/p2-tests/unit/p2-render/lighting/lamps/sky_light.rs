use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn the_pass_dispatches_and_publishes_the_sizes_the_shader_declares() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/sky_light.wesl"));
    let mip_texels: u32 = (0..MIPS).map(|mip| (MIP_SIDE >> mip).pow(2)).sum();
    assert_eq!(MIP_SIDE >> (MIPS - 1), 1);
    assert_eq!(shader_const(shader, "MIP_TEXELS"), f64::from(mip_texels));
    assert_eq!(shader_const(shader, "MIPS_FROM") + f64::from(mip_texels), f64::from(PUBLISHED_WIDTH));
    assert_eq!(shader_const(shader, "GROUP_SIDE"), f64::from(GROUP_SIDE));
    assert_eq!(shader_const(shader, "MAP_SIDE"), f64::from(MAP_SIDE));
    assert_eq!(shader_const(shader, "MIP_SIDE"), f64::from(MIP_SIDE));
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(SkyParams as "SkyParams" in FILE, { frame_size, reset, rate });
}
