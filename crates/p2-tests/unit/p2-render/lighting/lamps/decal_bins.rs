use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn the_shaders_read_the_bins_as_they_are_written() {
    let bins = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/decal_bins.wesl"));
    let projector = crate::gpu::shaders::DECAL_SHADERS;
    assert_eq!(shader_const(bins, "HEAD_TEXELS"), f64::from(HEAD_TEXELS));
    assert_eq!(shader_const(projector, "BIN_HEAD_TEXELS"), f64::from(HEAD_TEXELS));
    assert_eq!(shader_const(bins, "LIST_TEXELS"), f64::from(LIST_TEXELS));
    assert_eq!(shader_const(projector, "BIN_LIST_TEXELS"), f64::from(LIST_TEXELS));
    assert_eq!(shader_const(bins, "LISTED_SPAN"), shader_const(projector, "BIN_LISTED_SPAN"));
    assert!(shader_const(bins, "LISTED_SPAN") > shader_const(bins, "MOST_LISTED"));
    assert_eq!(shader_const(bins, "PROJECTOR"), shader_const(projector, "PROJECTOR"));
    assert_eq!(shader_const(bins, "FB_LIQUID"), shader_const(projector, "FB_LIQUID"));
    assert_eq!(shader_const(bins, "MASK_WORDS"), (MOST_DECALS / 32) as f64);
}

#[test]
fn the_tile_grid_stays_in_the_books_rows_at_any_size() {
    assert_eq!(tile_grid(2560, 1440), (16, 160, 90));
    assert_eq!(tile_grid(3840, 2160), (16, 240, 135));
    let (side, across, down) = tile_grid(7680, 4320);
    assert!(across * down <= MOST_TILES && side == 32, "{side} {across} {down}");
}
