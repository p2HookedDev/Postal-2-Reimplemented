use super::*;

#[test]
fn a_point_falls_in_the_lumel_whose_centre_the_map_puts_nearest() {
    let map = LightMap { texture: 0, surface: 0, zone: 0, offset: [0, 0], size: [4, 4], world_to_light_map: [0.0; 16], base: [0.0; 3], axis_x: [0.0, 32.0, 0.0], axis_y: [0.0, 0.0, -32.0], bitmaps: Vec::new() };
    let surface = Surface { map: &map, index: 0, polygons: Vec::new(), normal: Vector::new(-1.0, 0.0, 0.0) };
    assert_eq!(surface.lumel(surface.centre([2, 1])), [2, 1]);
    assert_eq!(surface.lumel(Vector::new(0.0, 95.0, -33.0)), [2, 1]);
}

#[test]
fn a_bit_is_read_low_first_inside_the_lights_region_and_none_outside() {
    let bitmap = LightBitmap { light: 1, bits: vec![0b10, 0b01], rows: 2, stride: 1, min: [1, 1], max: [3, 2] };
    assert_eq!(lumel_bit(&bitmap, [2, 1]), Some(true));
    assert_eq!(lumel_bit(&bitmap, [1, 1]), Some(false));
    assert_eq!(lumel_bit(&bitmap, [1, 2]), Some(true));
    assert_eq!(lumel_bit(&bitmap, [0, 1]), None);
}
