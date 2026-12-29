use super::*;

#[test]
fn mip_bytes_rounds_blocks_up() {
    assert_eq!(TextureFormat::Dxt1.mip_bytes(5, 4), 16);
    assert_eq!(TextureFormat::Dxt5.mip_bytes(1, 1), 16);
    assert_eq!(TextureFormat::G16.mip_bytes(3, 2), 12);
    assert_eq!(TextureFormat::NoData.mip_bytes(4, 4), 0);
}

fn texture(format: TextureFormat, data: Vec<u8>) -> Texture {
    Texture { format, palette: None, mips: vec![Mip { width: 4, height: 4, data }], masked: false, clamp: [false; 2], lod_set: 0, min_lod: 0, animation: None }
}

const COLOR: [u8; 8] = [0x00, 0xf8, 0x1f, 0x00, 0b1100_0100, 0, 0, 0];

#[test]
fn dxt1_end_points_and_transparent_index() {
    let (_, _, texels) = mip_rgba(&texture(TextureFormat::Dxt1, COLOR.to_vec()), 0, None).unwrap();
    assert_eq!(texels[0], [255, 0, 0, 255]);
    assert_eq!(texels[1], [0, 0, 255, 255]);
    assert_eq!(texels[3], [85, 0, 170, 255]);
    let swapped = [0x1f, 0x00, 0x00, 0xf8, 0b1100_0000, 0, 0, 0];
    let (_, _, texels) = mip_rgba(&texture(TextureFormat::Dxt1, swapped.to_vec()), 0, None).unwrap();
    assert_eq!(texels[3], [0; 4]);
}

#[test]
fn dxt3_and_dxt5_alpha() {
    let mut dxt3 = vec![0x0f, 0xf0, 0, 0, 0, 0, 0, 0];
    dxt3.extend(COLOR);
    let (_, _, texels) = mip_rgba(&texture(TextureFormat::Dxt3, dxt3), 0, None).unwrap();
    assert_eq!([texels[0][3], texels[1][3], texels[3][3]], [255, 0, 255]);
    let mut dxt5 = vec![255, 0, 0b0000_1000, 0, 0, 0, 0, 0];
    dxt5.extend(COLOR);
    let (_, _, texels) = mip_rgba(&texture(TextureFormat::Dxt5, dxt5), 0, None).unwrap();
    assert_eq!([texels[0][3], texels[1][3]], [255, 0]);
}

#[test]
fn dxt_dimensions_larger_than_data_are_rejected() {
    let mut t = texture(TextureFormat::Dxt1, COLOR.to_vec());
    for size in [65536, u32::MAX] {
        (t.mips[0].width, t.mips[0].height) = (size, size);
        assert!(mip_rgba(&t, 0, None).is_none());
    }
}

#[test]
fn masked_palette_index_zero_is_clear() {
    let mut t = texture(TextureFormat::P8, vec![0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1]);
    t.masked = true;
    let palette = [[10, 20, 30, 255], [40, 50, 60, 255]];
    let (_, _, texels) = mip_rgba(&t, 0, Some(&palette)).unwrap();
    assert_eq!((texels[0], texels[1]), ([0; 4], [40, 50, 60, 255]));
}
