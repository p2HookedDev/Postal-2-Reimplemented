use std::sync::atomic::{AtomicBool, Ordering};
use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use p2_assets::{TexelMap, Texture, TextureFormat, sample_nearest};
use wgpu_types::{Extent3d, TextureDimension, TextureFormat as GpuFormat};
use crate::quality::texture_quality;

static BLOCK_COMPRESSION: AtomicBool = AtomicBool::new(true);

pub fn set_block_compression(supported: bool) {
    BLOCK_COMPRESSION.store(supported, Ordering::Relaxed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureDecode {
    Keep,
    Rgba,
}

pub fn texture_image(texture: &Texture, palette: Option<&[[u8; 4]]>, decode: TextureDecode) -> Option<Image> {
    let compressed = decode == TextureDecode::Keep && BLOCK_COMPRESSION.load(Ordering::Relaxed);
    let base = texture.mips.first()?;
    let (format, block) = match texture.format {
        TextureFormat::Dxt1 if compressed => (GpuFormat::Bc1RgbaUnormSrgb, 4),
        TextureFormat::Dxt3 if compressed => (GpuFormat::Bc2RgbaUnormSrgb, 4),
        TextureFormat::Dxt5 if compressed => (GpuFormat::Bc3RgbaUnormSrgb, 4),
        TextureFormat::Dxt1 | TextureFormat::Dxt3 | TextureFormat::Dxt5 => (GpuFormat::Rgba8UnormSrgb, 4),
        TextureFormat::Rgba8 => (GpuFormat::Bgra8UnormSrgb, 1),
        _ => (GpuFormat::Rgba8UnormSrgb, 1),
    };
    if base.width == 0 || base.height == 0 || base.width % block != 0 || base.height % block != 0 {
        return None;
    }

    let passthrough = match texture.format {
        TextureFormat::Rgba8 => true,
        TextureFormat::Dxt1 | TextureFormat::Dxt3 | TextureFormat::Dxt5 => compressed,
        _ => false,
    };
    let max_levels = base.width.max(base.height).ilog2() + 1;
    let mips = texture.mips.iter().take(max_levels as usize).enumerate().map_while(|(level, mip)| {
        let expected = ((base.width >> level).max(1), (base.height >> level).max(1));
        if mip.data.is_empty() || (mip.width, mip.height) != expected {
            return None;
        }
        let decoded = (mip.width as usize).checked_mul(mip.height as usize)?.checked_mul(4)?;
        let bytes = texture.format.mip_bytes(mip.width, mip.height);
        if bytes == 0 {
            return None;
        }
        let source = mip.data.get(..bytes)?;
        Some((source, if passthrough { bytes } else { decoded }))
    });
    let capacity = mips.clone().try_fold(0usize, |total, (_, bytes)| total.checked_add(bytes))?;
    let mut data = Vec::with_capacity(capacity);
    let mut levels = 0;
    for (level, (source, _)) in mips.enumerate() {
        if passthrough {
            data.extend_from_slice(source);
        } else {
            let Some((_, _, texels)) = p2_assets::mip_rgba(texture, level, palette) else { break };
            data.extend(texels.iter().flatten());
        }
        levels += 1;
    }
    if levels == 0 {
        return None;
    }
    let sampler = texture_quality().sampler(texture.lod_set, texture.min_lod, levels, [ImageAddressMode::Repeat; 2]);
    Some(image_2d([base.width, base.height, 1], format, (data, levels), sampler))
}

pub(crate) fn image_2d([width, height, layers]: [u32; 3], format: GpuFormat, (data, levels): (Vec<u8>, u32), sampler: ImageSampler) -> Image {
    let size = Extent3d { width, height, depth_or_array_layers: layers };
    let mut image = Image::new_uninit(size, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.mip_level_count = levels;
    image.data = Some(data);
    image.sampler = sampler;
    image
}

pub fn texture_with_opacity(
    texture: &Texture,
    palette: Option<&[[u8; 4]]>,
    opacity: &Texture,
    opacity_palette: Option<&[[u8; 4]]>,
) -> Option<Image> {
    let (width, height, mut texels) = p2_assets::mip_rgba(texture, 0, palette)?;
    let (mask_width, mask_height, mask) = p2_assets::mip_rgba(opacity, 0, opacity_palette)?;
    let mask = TexelMap::from((mask_width, mask_height, mask.as_slice()));
    let over = [width as usize, height as usize];
    for (index, texel) in texels.iter_mut().enumerate() {
        texel[3] = sample_nearest(mask, [index % over[0], index / over[0]], over)[3];
    }
    Some(rgba_image(width, height, texels))
}

fn largest<const N: usize>(maps: [(u32, u32, &[[u8; 4]]); N]) -> (u32, u32) {
    maps.into_iter().map(|(w, h, _)| (w, h)).reduce(|best, size| if size.0 * size.1 > best.0 * best.1 { size } else { best }).unwrap_or((1, 1))
}

pub fn texture_combined(
    ops: &p2_assets::CombineOps,
    material1: (u32, u32, &[[u8; 4]]),
    material2: (u32, u32, &[[u8; 4]]),
    mask: Option<(u32, u32, &[[u8; 4]])>,
) -> Image {
    let (width, height) = largest([material1, material2]);
    let over = [width as usize, height as usize];
    let [material1, material2] = [material1, material2].map(TexelMap::from);
    let mask = mask.map(TexelMap::from);
    let texels = (0..over[0] * over[1])
        .map(|i| {
            let at = [i % over[0], i / over[0]];
            ops.texel(sample_nearest(material1, at, over), sample_nearest(material2, at, over), mask.map(|m| sample_nearest(m, at, over)))
        })
        .collect();
    rgba_image(width, height, texels)
}

pub fn texture_with_constant_alpha(texture: &Texture, palette: Option<&[[u8; 4]]>, alpha: u8) -> Option<Image> {
    let (width, height, mut texels) = p2_assets::mip_rgba(texture, 0, palette)?;
    for texel in &mut texels {
        texel[3] = alpha;
    }
    Some(rgba_image(width, height, texels))
}

pub fn alpha_on_black_image(texture: &Texture, palette: Option<&[[u8; 4]]>) -> Option<Image> {
    let (width, height, mut texels) = p2_assets::mip_rgba(texture, 0, palette)?;
    for texel in &mut texels {
        *texel = [0, 0, 0, texel[3]];
    }
    Some(rgba_image(width, height, texels))
}

pub fn texture_glow(diffuse: (u32, u32, &[[u8; 4]]), glow: (u32, u32, &[[u8; 4]]), mask: (u32, u32, &[[u8; 4]])) -> (Image, Image) {
    let (width, height) = largest([mask, glow, diffuse]);
    let over = [width as usize, height as usize];
    let [diffuse, glow, mask] = [diffuse, glow, mask].map(TexelMap::from);
    let (base, lit): (Vec<_>, Vec<_>) = (0..over[0] * over[1])
        .map(|i| {
            let at = [i % over[0], i / over[0]];
            glow_texel(sample_nearest(diffuse, at, over), sample_nearest(glow, at, over), sample_nearest(mask, at, over)[3])
        })
        .unzip();
    (rgba_image(width, height, base), rgba_image(width, height, lit))
}

fn glow_texel(diffuse: [u8; 4], glow: [u8; 4], m: u8) -> ([u8; 4], [u8; 4]) {
    let scale = p2_math::mul_byte_round;
    let [r, g, b, _] = diffuse;
    let [gr, gg, gb, _] = glow;
    ([scale(r, 255 - m), scale(g, 255 - m), scale(b, 255 - m), m], [scale(gr, m), scale(gg, m), scale(gb, m), m])
}

pub fn cube_image(faces: [(u32, u32, &[[u8; 4]]); 6]) -> Image {
    let (width, height) = (faces[0].0.max(1), faces[0].1.max(1));
    let over = [width as usize, height as usize];
    let mut data = Vec::with_capacity((width * height * 24) as usize);
    for face in faces.map(TexelMap::from) {
        for i in 0..over[0] * over[1] {
            data.extend(sample_nearest(face, [i % over[0], i / over[0]], over));
        }
    }
    let mut image = image_2d([width, height, 6], GpuFormat::Rgba8UnormSrgb, (data, 1), ImageSampler::Descriptor(ImageSamplerDescriptor::linear()));
    image.texture_view_descriptor =
        Some(wgpu_types::TextureViewDescriptor { dimension: Some(wgpu_types::TextureViewDimension::Cube), ..Default::default() });
    image
}

fn rgba_image(width: u32, height: u32, texels: Vec<[u8; 4]>) -> Image {
    let (data, levels) = with_mips(width, height, texels);
    let sampler = texture_quality().sampler(0, 0, levels, [ImageAddressMode::Repeat; 2]);
    image_2d([width, height, 1], GpuFormat::Rgba8UnormSrgb, (data, levels), sampler)
}

pub(crate) fn with_mips<const N: usize>(width: u32, height: u32, mut texels: Vec<[u8; N]>) -> (Vec<u8>, u32) {
    let (mut w, mut h) = (width, height);
    let mut data = Vec::with_capacity(texels.len() * N * 4 / 3 + N);
    data.extend(texels.iter().flatten());
    let mut levels = 1;
    while w > 1 && h > 1 && w % 2 == 0 && h % 2 == 0 {
        let previous = texels;
        let (nw, nh) = (w / 2, h / 2);
        texels = (0..nw * nh)
            .map(|i| {
                let (x, y) = (i % nw * 2, i / nw * 2);
                let at = |dx: u32, dy: u32, c: usize| previous.get(((y + dy) * w + x + dx) as usize).map_or(0, |texel| u32::from(texel[c]));
                std::array::from_fn(|c| ((at(0, 0, c) + at(1, 0, c) + at(0, 1, c) + at(1, 1, c) + 2) / 4) as u8)
            })
            .collect();
        data.extend(texels.iter().flatten());
        (w, h) = (nw, nh);
        levels += 1;
    }
    (data, levels)
}

pub fn texture_to_ui_image(texture: &Texture, palette: Option<&[[u8; 4]]>, additive: bool) -> Option<Image> {
    let (width, height, texels) = p2_assets::mip_rgba(texture, 0, palette)?;
    let texels = texels
        .iter()
        .map(|&[r, g, b, a]| {
            if additive {
                return [r, g, b, 0];
            }
            let premultiply = |c: u8| p2_math::mul_byte_round(c, a);
            [premultiply(r), premultiply(g), premultiply(b), a]
        })
        .collect();
    let mut image = rgba_image(width, height, texels);
    image.asset_usage = RenderAssetUsages::all();
    let mode = |clamp: bool| if clamp { ImageAddressMode::ClampToEdge } else { ImageAddressMode::Repeat };
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: mode(texture.clamp[0]),
        address_mode_v: mode(texture.clamp[1]),
        mipmap_filter: ImageFilterMode::Linear,
        ..ImageSamplerDescriptor::linear()
    });
    Some(image)
}

#[cfg(test)]
mod tests {
    use p2_assets::Mip;

    use super::*;

    fn mip(width: u32, height: u32, data: Vec<u8>) -> Mip {
        Mip { width, height, data }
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
        assert_eq!(alpha_on_black_image(&texture, None).unwrap().data.unwrap(), [0, 0, 0, 77]);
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
}
