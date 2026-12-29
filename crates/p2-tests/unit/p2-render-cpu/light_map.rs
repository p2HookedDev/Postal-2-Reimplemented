use super::*;

fn bitmap(bits: Vec<u8>, rows: i32, max: [i32; 2]) -> LightBitmap {
    LightBitmap { light: 1, bits, rows, stride: 1, min: [0, 0], max }
}

#[test]
fn smoothing_weights_a_lone_bit_and_a_full_field() {
    let lone = bitmap(vec![0, 0b10, 0], 3, [7, 2]);
    let region = Region::of(&lone, [8, 3]).expect("region fits");
    let shadow = smooth(&lone.bits, &region);
    assert_eq!([shadow[8 + 1], shadow[8 + 2], shadow[2], shadow[8 + 4]], [51, 31, 19, 0]);
    let full = bitmap(vec![0xff; 3], 3, [7, 2]);
    assert!(smooth(&full.bits, &region).iter().all(|&v| v == 254));
}

#[test]
fn a_smoothed_shadow_holds_its_region_alone_row_by_row() {
    let map = LightMap { texture: 0, surface: 0, zone: 0, offset: [0; 2], size: [8, 4], world_to_light_map: [0.0; 16], base: [0.0; 3], axis_x: [1.0, 0.0, 0.0], axis_y: [0.0, 1.0, 0.0], bitmaps: Vec::new() };
    let lone = LightBitmap { min: [2, 1], max: [4, 3], ..bitmap(vec![0, 0b10, 0], 3, [0, 0]) };
    let (min, size, texels) = smoothed_shadow(&lone, &map).expect("region fits");
    assert_eq!((min, size), ([2, 1], [3, 3]));
    assert_eq!(texels.len(), 9);
    assert_eq!([texels[3], texels[4], texels[1], texels[5]], [31, 51, 31, 31]);
    assert_eq!(smoothed_shadow(&LightBitmap { max: [9, 3], ..lone }, &map), None, "a region past the light map");
}

#[test]
fn palette_scales_by_the_light_colour() {
    assert_eq!(channel_palette(1.0)[200], 200);
    assert_eq!(channel_palette(0.5)[255], 127);
    assert!(channel_palette(0.0).iter().all(|&v| v == 0));
}

#[test]
fn lit_bits_add_the_light_and_dark_bits_keep_the_ambient() {
    let map = LightMap {
        texture: 0,
        surface: 0,
        zone: 0,
        offset: [0; 2],
        size: [8, 4],
        world_to_light_map: [0.0; 16],
        base: [0.0; 3],
        axis_x: [1.0, 0.0, 0.0],
        axis_y: [0.0, 1.0, 0.0],
        bitmaps: vec![bitmap(vec![0x0f; 4], 4, [7, 3])],
    };
    let light = MeshLight { location: [2.0, 2.0, 16.0].into(), radius: 1.0, brightness: 255.0, ..MeshLight::default() };
    let plane = [0.0, 0.0, 1.0, 0.0];
    let ambient = [0, 32, 64, 255];
    let texels = light_map_texels(&map, plane, false, [0.5, 0.25, 0.0], &[Some(light)], 1.0);
    assert_eq!(texels[8 + 6], ambient);
    assert!(texels[8 + 1][..3].iter().zip(&ambient).all(|(lit, dark)| lit > dark), "{:?}", texels[8 + 1]);
    assert_eq!(light_map_texels(&map, plane, false, [0.5, 0.25, 0.0], &[None], 1.0), vec![ambient; 32]);
}
