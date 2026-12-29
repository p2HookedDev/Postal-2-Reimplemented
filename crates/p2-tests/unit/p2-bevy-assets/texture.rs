use p2_assets::Mip;

use super::*;

fn mip(width: u32, height: u32, data: Vec<u8>) -> Mip {
    Mip { width, height, data }
}

#[test]
fn material_images_keep_each_address_mode_when_filters_change() {
    use crate::TextureQuality;
    use ImageAddressMode::{ClampToEdge, Repeat};
    let mut texture = Texture {
        format: TextureFormat::Rgba8,
        palette: None,
        mips: vec![mip(2, 1, vec![7; 8]), mip(1, 1, vec![7; 4])],
        masked: false,
        clamp: [false, false],
        lod_set: 1,
        min_lod: 0,
        animation: None,
    };
    let opacity = texture.clone();
    for (clamp, expected) in [
        ([false, false], [Repeat, Repeat]),
        ([true, false], [ClampToEdge, Repeat]),
        ([false, true], [Repeat, ClampToEdge]),
        ([true, true], [ClampToEdge, ClampToEdge]),
    ] {
        texture.clamp = clamp;
        for image in [
            texture_image(&texture, None, TextureDecode::Keep),
            texture_image(&texture, None, TextureDecode::Rgba),
            texture_with_opacity(&texture, None, &opacity, None),
            texture_with_constant_alpha(&texture, None, 37),
            alpha_on_color_image(&texture, None, [17, 18, 19]),
        ] {
            let image = image.unwrap();
            let ImageSampler::Descriptor(current) = &image.sampler else { panic!("missing sampler") };
            assert_eq!([current.address_mode_u, current.address_mode_v], expected);
            let anisotropy = if current.anisotropy_clamp == 1 { 4 } else { 1 };
            let quality = TextureQuality { anisotropy, ..Default::default() };
            let updated = quality.refreshed_sampler(&image).unwrap();
            assert_eq!([updated.address_mode_u, updated.address_mode_v], expected);
        }
    }
}

#[test]
fn opacity_replaces_alpha() {
    let rgba8 = |width, height, data| Texture { format: TextureFormat::Rgba8, palette: None, mips: vec![mip(width, height, data)], masked: false, clamp: [false; 2], lod_set: 0, min_lod: 0, animation: None };
    let texture = rgba8(2, 2, [[0, 0, 200, 255], [0, 0, 100, 255], [0, 0, 200, 255], [0, 0, 100, 255]].concat());
    let opacity = rgba8(1, 1, vec![9, 9, 9, 40]);
    let image = texture_with_opacity(&texture, None, &opacity, None).unwrap();
    assert_eq!(image.texture_descriptor.mip_level_count, 2);
    let data = image.data.unwrap();
    assert_eq!(&data[..8], [200, 0, 0, 40, 100, 0, 0, 40]);
    assert_eq!(&data[16..], [150, 0, 0, 40]);
}

#[test]
fn constant_alpha_replaces_alpha() {
    let texture = Texture { format: TextureFormat::Rgba8, palette: None, mips: vec![mip(1, 1, vec![10, 20, 30, 77])], masked: false, clamp: [false; 2], lod_set: 0, min_lod: 0, animation: None };
    assert_eq!(texture_with_constant_alpha(&texture, None, 128).unwrap().data.unwrap(), [30, 20, 10, 128]);
}

#[test]
fn alpha_on_black() {
    let texture = Texture { format: TextureFormat::Rgba8, palette: None, mips: vec![mip(1, 1, vec![10, 20, 30, 77])], masked: false, clamp: [false; 2], lod_set: 0, min_lod: 0, animation: None };
    assert_eq!(alpha_on_color_image(&texture, None, [0; 3]).unwrap().data.unwrap(), [0, 0, 0, 77]);
}

#[test]
fn alpha_changes_keep_the_colour_and_alpha_of_a_saved_lower_mip() {
    let saved = |texels: [[u8; 4]; 5]| {
        let bgra = texels.map(|[r, g, b, a]| [b, g, r, a]);
        Texture {
            format: TextureFormat::Rgba8,
            palette: None,
            mips: vec![mip(2, 2, bgra[..4].concat()), mip(1, 1, bgra[4].to_vec())],
            masked: false,
            clamp: [false; 2],
            lod_set: 0,
            min_lod: 0,
            animation: None,
        }
    };
    let texels = [[200, 10, 20, 250], [100, 30, 60, 240], [50, 70, 90, 230], [0, 110, 120, 220], [7, 180, 220, 33]];
    let alphas = [0, 40, 90, 250, 201];
    let texture = saved(texels);
    let opacity = saved(alphas.map(|alpha| [9, 8, 6, alpha]));
    let replaced = std::array::from_fn(|i| [texels[i][0], texels[i][1], texels[i][2], alphas[i]]);
    for (case, image, expected) in [
        ("opacity", texture_with_opacity(&texture, None, &opacity, None), replaced),
        ("constant alpha", texture_with_constant_alpha(&texture, None, 128), texels.map(|[r, g, b, _]| [r, g, b, 128])),
        ("alpha on a colour", alpha_on_color_image(&texture, None, [17, 18, 19]), texels.map(|[_, _, _, a]| [17, 18, 19, a])),
    ] {
        let image = image.unwrap();
        assert_eq!((image.texture_descriptor.format, image.texture_descriptor.mip_level_count), (GpuFormat::Rgba8UnormSrgb, 2), "{case}");
        assert_eq!(image.data.unwrap(), expected.concat(), "{case}");
    }
}

#[test]
fn the_reflection_mask_replaces_only_the_base_alpha_before_mip_generation() {
    let base = (2, 2, &[[31, 72, 131, 98]; 4][..]);
    let glow = (2, 2, &[[20, 1, 200, 80]; 4][..]);
    let mask = (2, 2, &[[0, 0, 0, 0], [0, 0, 0, 255], [0, 0, 0, 150], [0, 0, 0, 190]][..]);
    let (plain, plain_glow) = texture_glow(base, glow, mask);
    let reflection = (1, 1, &[[53, 12, 72, 94]][..]);
    let (reflected, lit) = glow_with_reflection(base, glow, mask, Some(reflection));
    assert_eq!(lit.data, plain_glow.data);
    assert_eq!(lit.data.unwrap()[..8], [0, 0, 0, 0, 20, 1, 200, 255]);
    let mut expected = plain.data.unwrap();
    for pixel in expected.as_chunks_mut::<4>().0 {
        pixel[3] = 94;
    }
    assert_eq!(reflected.texture_descriptor.mip_level_count, 2);
    assert_eq!(reflected.data.unwrap(), expected);

    let stripes = [0, 130, 131, 255, 7, 80, 21, 220].map(|a| [0, 0, 0, a]);
    let (larger, _) = glow_with_reflection(base, glow, mask, Some((4, 2, &stripes)));
    assert_eq!((larger.width(), larger.height()), (4, 2));
    let bytes = larger.data.unwrap();
    let top = &bytes.as_chunks::<4>().0[..8];
    assert!(top.iter().zip(stripes).all(|(pixel, stripe)| pixel[3] == stripe[3]));
    assert_eq!([bytes[35], bytes[39]], [54, 157]);
}

#[test]
fn glow_splits_by_mask() {
    assert_eq!(glow_texel([200, 100, 50, 255], [10, 20, 30, 0], 0), ([200, 100, 50, 0], [0, 0, 0, 0]));
    assert_eq!(glow_texel([200, 100, 50, 255], [10, 20, 30, 0], 255), ([0, 0, 0, 255], [10, 20, 30, 255]));
    assert_eq!(glow_texel([200, 0, 0, 255], [100, 0, 0, 0], 128), ([100, 0, 0, 128], [50, 0, 0, 128]));
    let (base, glow) = texture_glow((1, 1, &[[200, 0, 0, 255]]), (2, 1, &[[0, 0, 0, 0], [255, 0, 0, 0]]), (1, 1, &[[0, 0, 0, 255]]));
    assert_eq!(base.data.unwrap()[..8], [0, 0, 0, 255, 0, 0, 0, 255]);
    assert_eq!(glow.data.unwrap()[..8], [0, 0, 0, 255, 255, 0, 0, 255]);
}

#[test]
fn a_glow_under_opacity_covers_by_both_alphas_and_keeps_the_opacity() {
    for (diffuse, mask, expected) in [
        ([200, 100, 40, 255], 0, ([200, 100, 40, 255], [0; 4])),
        ([200, 100, 40, 0], 255, ([200, 100, 40, 0], [0; 4])),
        ([200, 100, 40, 255], 255, ([0, 0, 0, 255], [90, 60, 30, 0])),
        ([200, 100, 40, 128], 255, ([100, 50, 20, 128], [45, 30, 15, 0])),
        ([200, 100, 40, 128], 128, ([150, 75, 30, 128], [23, 15, 8, 0])),
    ] {
        assert_eq!(opacity_glow_texel(diffuse, [90, 60, 30, 9], mask), expected);
    }
    let cover = [[0, 0, 0, 255], [0, 0, 0, 0]];
    let (base, glow) = glow_under_opacity((1, 1, &[[200, 100, 40, 255]]), (1, 1, &[[90, 60, 30, 9]]), (2, 1, &cover));
    assert_eq!([base.width(), glow.width()], [2; 2]);
    assert_eq!(base.data.unwrap()[..8], [0, 0, 0, 255, 200, 100, 40, 255]);
    assert_eq!(glow.data.unwrap()[..8], [90, 60, 30, 0, 0, 0, 0, 0]);
}

#[test]
fn p8_uses_palette() {
    let mut palette = vec![[0; 4]; 256];
    palette[1] = [10, 20, 30, 255];
    let texture = Texture {
        format: TextureFormat::P8,
        palette: Some(1),
        mips: vec![mip(2, 1, vec![1, 0]), mip(1, 1, vec![1])],
        masked: false,
        clamp: [false; 2],
        lod_set: 0,
        min_lod: 0,
        animation: None,
    };
    let image = texture_image(&texture, Some(&palette), TextureDecode::Keep).unwrap();
    assert_eq!(image.texture_descriptor.mip_level_count, 2);
    assert_eq!(image.data.unwrap(), [10, 20, 30, 255, 0, 0, 0, 0, 10, 20, 30, 255]);
    assert!(texture_image(&texture, None, TextureDecode::Keep).is_none());
}

#[test]
fn l8_decodes_to_grey() {
    let texture = Texture { format: TextureFormat::L8, palette: None, mips: vec![mip(2, 1, vec![10, 200]), mip(1, 1, vec![50])], masked: false, clamp: [false; 2], lod_set: 0, min_lod: 0, animation: None };
    let image = texture_image(&texture, None, TextureDecode::Keep).unwrap();
    assert_eq!(image.texture_descriptor.format, GpuFormat::Rgba8UnormSrgb);
    assert_eq!(image.texture_descriptor.mip_level_count, 2);
    assert_eq!(image.data.unwrap(), [10, 10, 10, 255, 200, 200, 200, 255, 50, 50, 50, 255]);
}

#[test]
fn passthrough_copies_only_the_mip_size() {
    let texture = Texture { format: TextureFormat::Rgba8, palette: None, mips: vec![mip(2, 1, vec![1; 12]), mip(1, 1, vec![2; 4])], masked: false, clamp: [false; 2], lod_set: 0, min_lod: 0, animation: None };
    assert_eq!(texture_image(&texture, None, TextureDecode::Rgba).unwrap().data.unwrap(), [vec![1; 8], vec![2; 4]].concat());
}

#[test]
fn section_mips_stop_at_the_first_invalid_level_or_the_single_texel() {
    let mut texture = Texture {
        format: TextureFormat::Rgba8,
        palette: None,
        mips: vec![mip(4, 2, vec![1; 32]), mip(2, 1, vec![2; 8]), mip(1, 1, vec![3; 4]), mip(1, 1, vec![4; 4])],
        masked: true,
        clamp: [false; 2],
        lod_set: 1,
        min_lod: 9,
        animation: None,
    };
    for decode in [TextureDecode::Rgba, TextureDecode::Keep] {
        let image = texture_image(&texture, None, decode).unwrap();
        assert_eq!(image.texture_descriptor.mip_level_count, 3);
        let ImageSampler::Descriptor(sampler) = image.sampler else { panic!() };
        assert_eq!(sampler.lod_min_clamp, 2.0);
        assert_eq!(image.data.unwrap(), [vec![1; 32], vec![2; 8], vec![3; 4]].concat());
    }
    for broken in [mip(2, 1, vec![]), mip(2, 1, vec![2; 7]), mip(1, 2, vec![2; 8])] {
        texture.mips[1] = broken;
        let image = texture_image(&texture, None, TextureDecode::Keep).unwrap();
        assert_eq!(image.texture_descriptor.mip_level_count, 1);
        let ImageSampler::Descriptor(sampler) = image.sampler else { panic!() };
        assert_eq!(sampler.lod_min_clamp, 0.0);
        assert_eq!(image.data.unwrap(), vec![1; 32]);
    }
    for broken in [mip(0, 1, vec![0; 4]), mip(4, 2, vec![]), mip(4, 2, vec![0; 31])] {
        texture.mips[0] = broken;
        assert!(texture_image(&texture, None, TextureDecode::Keep).is_none());
    }
    texture.mips.clear();
    assert!(texture_image(&texture, None, TextureDecode::Keep).is_none());
}

#[test]
fn dxt_mips_stop_at_empty() {
    let texture = Texture {
        format: TextureFormat::Dxt1,
        palette: None,
        mips: vec![mip(8, 8, vec![0; 32]), mip(4, 4, vec![0; 8]), mip(2, 2, vec![])],
        masked: false,
        clamp: [false; 2],
        lod_set: 0,
        min_lod: 0,
        animation: None,
    };
    let image = texture_image(&texture, None, TextureDecode::Keep).unwrap();
    assert_eq!(image.texture_descriptor.mip_level_count, 2);
    assert_eq!(image.data.unwrap().len(), 40);
}

#[test]
fn dxt_decoded_with_mips() {
    let block = vec![0x1f, 0x00, 0x00, 0xf8, 0xff, 0xff, 0xff, 0xff];
    let texture = Texture {
        format: TextureFormat::Dxt1,
        palette: None,
        mips: vec![mip(8, 8, block.repeat(4)), mip(4, 4, block.clone()), mip(2, 2, block.clone()), mip(1, 1, block)],
        masked: false,
        clamp: [false; 2],
        lod_set: 0,
        min_lod: 0,
        animation: None,
    };
    let image = texture_image(&texture, None, TextureDecode::Rgba).unwrap();
    assert_eq!(image.texture_descriptor.format, GpuFormat::Rgba8UnormSrgb);
    assert_eq!(image.texture_descriptor.mip_level_count, 4);
    let data = image.data.unwrap();
    assert_eq!(data.len(), (64 + 16 + 4 + 1) * 4);
    assert!(data.iter().all(|&b| b == 0));
}

#[test]
fn combiners_bake_at_the_larger_size() {
    let ops = p2_assets::CombineOps { color: p2_assets::ColorOperation::Add, alpha: p2_assets::AlphaOperation::Material1, invert_mask: false, modulate: 1 };
    let small = [[10, 0, 0, 255]];
    let large = [[0, 20, 0, 0]; 4];
    let image = texture_combined(&ops, (1, 1, &small), (2, 2, &large), None);
    assert_eq!((image.width(), image.height()), (2, 2));
    assert_eq!(image.data.as_deref().map(|d| &d[..4]), Some(&[10, 20, 0, 255][..]));
}

#[test]
fn a_baked_combiner_uses_the_same_colour_and_mask_stages_as_the_world() {
    let a = [[100, 50, 25, 100]];
    let b = [[10, 20, 40, 51]];
    let mask = [[0, 0, 0, 22]];
    let bake = |color| {
        let ops = p2_assets::CombineOps::of_script(color, 0, false, [false; 2]);
        texture_combined(&ops, (1, 1, &a), (1, 1, &b), Some((1, 1, &mask))).data.unwrap()
    };
    assert_eq!(bake(6), [30, 30, 45, 22]);
    assert_eq!(bake(7), [100, 50, 25, 22]);

    let ops = p2_assets::CombineOps::of_script(5, 3, true, [false; 2]);
    let named = combined_image(ops, (1, 1, &a), (1, 1, &b), Mask::Material2, None).unwrap();
    assert_eq!(named.data.unwrap(), [28, 26, 37, 100]);
    let independent = Mask::Other(Input::Bitmap((1, 1, &mask[..])));
    assert!(combined_image(ops, (1, 1, &a), (1, 1, &b), independent, None).is_none());
}

#[test]
fn a_combined_picture_takes_its_opacity_before_its_mips() {
    let ops = p2_assets::CombineOps { color: p2_assets::ColorOperation::Add, alpha: p2_assets::AlphaOperation::Material1, invert_mask: false, modulate: 1 };
    let small = [[10, 0, 0, 255]];
    let large = [[0, 20, 0, 0]; 4];
    let wide = [10, 99, 200, 99].map(|alpha| [7, 7, 7, alpha]);
    let image = combined_image(ops, (1, 1, &small), (2, 2, &large), Mask::None, Some((4, 1, &wide))).unwrap();
    assert_eq!((image.width(), image.height(), image.texture_descriptor.mip_level_count), (2, 2, 2));
    assert_eq!(image.data.unwrap(), [10u8, 200, 10, 200, 105].map(|alpha| [10, 20, 0, alpha]).concat());
}

#[test]
fn dxt_needs_whole_blocks() {
    let texture = Texture { format: TextureFormat::Dxt1, palette: None, mips: vec![mip(2, 2, vec![0; 8])], masked: false, clamp: [false; 2], lod_set: 0, min_lod: 0, animation: None };
    assert!(texture_image(&texture, None, TextureDecode::Keep).is_none());
}

#[test]
fn ui_image_follows_clamp_modes() {
    let texture = Texture {
        format: TextureFormat::Rgba8,
        palette: None,
        mips: vec![mip(1, 1, vec![0; 4])],
        masked: false,
        clamp: [true, false],
        lod_set: 0,
        min_lod: 0,
        animation: None,
    };
    let ImageSampler::Descriptor(sampler) = texture_to_ui_image(&texture, None, false).unwrap().sampler else {
        panic!("no sampler descriptor")
    };
    assert_eq!((sampler.address_mode_u, sampler.address_mode_v), (ImageAddressMode::ClampToEdge, ImageAddressMode::Repeat));
}

#[test]
fn a_masked_ui_image_cuts_at_half_alpha_and_an_additive_one_keeps_every_colour() {
    let texture = Texture {
        format: TextureFormat::Rgba8,
        palette: None,
        mips: vec![mip(2, 2, [0, 127, 128, 255].map(|a| [120, 60, 30, a]).concat())],
        masked: false,
        clamp: [true, false],
        lod_set: 0,
        min_lod: 0,
        animation: None,
    };
    let images = [
        (texture_to_masked_ui_image(&texture, None), [[0; 4], [0; 4], [30, 60, 120, 255], [30, 60, 120, 255], [15, 30, 60, 128]]),
        (texture_to_ui_image(&texture, None, true), [[30, 60, 120, 0]; 5]),
    ];
    for (image, texels) in images {
        let image = image.unwrap();
        assert_eq!(image.texture_descriptor.mip_level_count, 2);
        assert_eq!(image.data.unwrap(), texels.concat());
        let ImageSampler::Descriptor(sampler) = image.sampler else { panic!("no sampler descriptor") };
        assert_eq!((sampler.address_mode_u, sampler.address_mode_v), (ImageAddressMode::ClampToEdge, ImageAddressMode::Repeat));
        assert_eq!((sampler.min_filter, sampler.mag_filter, sampler.mipmap_filter), (ImageFilterMode::Linear, ImageFilterMode::Linear, ImageFilterMode::Linear));
    }
}
