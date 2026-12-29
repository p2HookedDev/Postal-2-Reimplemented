use super::*;
use crate::lighting::lamps::grid::{Sides, cut};
use crate::gpu::shaders::shader_const;

fn floor(size: [u32; 2]) -> ShadowSurface {
    ShadowSurface { origin: [0.0; 3], u: [1.0, 0.0, 0.0], v: [0.0, 0.0, 1.0], normal: [0.0, 1.0, 0.0], size, sides: Sides::One }
}

fn baked(size: [u32; 2], open: impl Fn(Vec3, Vec3) -> bool + Sync) -> SkyBake {
    let surfaces = [floor(size)];
    bake_sky(&surfaces, &cut(&surfaces).1, open, |_| false)
}

fn block_row(bake: &SkyBake, patch: u32, row: u32) -> &[u8] {
    let [x, y] = sky_block(patch);
    let start = ((y + row) * bake.size[0] + x) as usize;
    &bake.texels[start..start + BLOCK_TEXELS as usize]
}

#[test]
fn an_open_floor_sees_all_sky() {
    let bake = baked([16, 16], |_, way| way.y > 0.0);
    assert!(bake.texels[..BLOCK_TEXELS as usize].iter().all(|&texel| texel == 255));
    assert!(block_row(&bake, 0, BLOCK_TEXELS - 1).iter().all(|&texel| texel == 255));
}

#[test]
fn a_small_chart_traces_only_its_own_texels_and_fills_its_whole_block() {
    let mut traced = std::sync::atomic::AtomicUsize::new(0);
    let bake = baked([3, 3], |_, _| {
        traced.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        true
    });
    assert_eq!(*traced.get_mut(), 3 * 3 * SKY_RAYS);
    assert!(bake.texels[..BLOCK_TEXELS as usize].iter().all(|&texel| texel == 255));
    assert!(block_row(&bake, 0, BLOCK_TEXELS - 1).iter().all(|&texel| texel == 255));
}

#[test]
fn a_floor_in_a_closed_box_sees_none() {
    let bake = baked([32, 32], |from, _| from.abs().max_element() > 1000.0);
    assert!(bake.texels.iter().all(|&texel| texel == 0));
}

#[test]
fn a_texel_by_solid_takes_the_open_side_alone() {
    let surfaces = [floor([16, 16])];
    let bake = bake_sky(&surfaces, &cut(&surfaces).1, |_, _| true, |from| from.x > 30.0);
    assert_eq!(&block_row(&bake, 0, 5)[..5], &[255, 255, 255, 255, 0]);
}

#[test]
fn block_texels_blend_the_lattice_between_its_points() {
    let bake = baked([16, 16], |from, _| from.x < 30.0);
    assert_eq!(&block_row(&bake, 0, 5)[..6], &[255, 255, 255, 128, 0, 0]);
}

#[test]
fn blocks_fill_rows_of_the_texture_in_patch_order() {
    assert_eq!(sky_block(0), [0, 0]);
    assert_eq!(sky_block(SKY_BLOCKS_A_ROW - 1), [(SKY_BLOCKS_A_ROW - 1) * BLOCK_TEXELS, 0]);
    assert_eq!(sky_block(SKY_BLOCKS_A_ROW), [0, BLOCK_TEXELS]);
    const { assert!(SKY_BLOCKS_A_ROW * BLOCK_TEXELS <= SKY_WIDTH) };
    let bake = baked([PATCH_TEXELS * 2, PATCH_TEXELS], |from, _| from.x < PATCH_TEXELS as f32 * 16.0);
    assert_eq!(bake.size, [SKY_WIDTH, BLOCK_TEXELS]);
    assert_eq!(block_row(&bake, 0, 0)[0], 255);
    assert_eq!(block_row(&bake, 1, 0)[BLOCK_TEXELS as usize - 1], 0);
}

#[test]
fn the_lit_shader_finds_the_blocks_where_they_are_baked() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_cache.wesl"));
    assert_eq!(shader_const(shader, "SKY_BLOCKS_A_ROW"), f64::from(SKY_BLOCKS_A_ROW));
    assert_eq!(shader_const(shader, "CACHED_PATCH"), f64::from(PATCH_TEXELS));
    assert_eq!(shader_const(shader, "CACHED_BLOCK"), f64::from(BLOCK_TEXELS));
}
