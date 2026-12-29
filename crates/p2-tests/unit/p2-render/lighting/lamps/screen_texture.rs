use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn the_screen_texture_holds_a_header_row_and_the_suns_rows_and_takes_the_pass_writes() {
    let image = screen_texture_image(UVec2::new(2560, 1440));
    assert_eq!((image.texture_descriptor.size.width, image.texture_descriptor.size.height), (2560, 1 + 360 + 180));
    assert!(image.texture_descriptor.usage.contains(TextureUsages::STORAGE_BINDING));
    assert_eq!(screen_texture_rows(5), 1 + 2 + 1);
    assert_eq!(ao_rows_from(5), 1 + 2);
}

#[test]
fn the_ao_rows_hold_as_many_half_rows_a_texel_as_the_shaders_read() {
    let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
    assert_eq!(shader_const(lit, "SCREEN_AO_PIXELS"), f64::from(AO_PIXELS));
}

#[test]
fn the_suns_rows_sit_where_the_shaders_read_them() {
    let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
    assert_eq!(shader_const(lit, "SCREEN_SUN_FROM"), f64::from(SUN_ROWS_FROM));
    assert_eq!(shader_const(lit, "SCREEN_SUN_PIXELS"), f64::from(SUN_PIXELS));
    assert_eq!(SUN_PIXELS, 4, "a channel for each pixel row of a texel");
}

#[test]
fn the_header_texel_sits_where_the_shaders_read_it_between_the_sky_flag_and_the_sky_light() {
    let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
    let texel = f64::from(HEADER_TEXEL);
    assert_eq!(shader_const(lit, "SCREEN_HEADER"), texel);
    assert!(shader_const(lit, "SCREEN_SKY_WRITTEN") < texel && texel < shader_const(lit, "SCREEN_SKY_SH"));
}
