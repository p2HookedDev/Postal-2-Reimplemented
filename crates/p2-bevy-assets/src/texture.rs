use std::sync::atomic::{AtomicBool, Ordering};
use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use p2_assets::combiner::{Input, Mask, StageProgram};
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

fn address_mode(clamp: bool) -> ImageAddressMode {
    if clamp { ImageAddressMode::ClampToEdge } else { ImageAddressMode::Repeat }
}

fn texture_sampler(texture: &Texture, levels: u32) -> ImageSampler {
    texture_quality().sampler(texture.lod_set, texture.min_lod, levels, texture.clamp.map(address_mode))
}

pub(crate) fn movie_poster(texture: &Texture, palette: Option<&[[u8; 4]]>) -> Option<Image> {
    let (width, height, texels) = p2_assets::mip_rgba(texture, 0, palette)?;
    Some(image_2d([width, height, 1], GpuFormat::Rgba8UnormSrgb, (texels.into_flattened(), 1), texture_sampler(texture, 1)))
}

pub(crate) fn valid_mips(texture: &Texture, [width, height]: [u32; 2]) -> impl Iterator<Item = (&[u8], usize)> + Clone {
    let count = width.max(height).checked_ilog2().map_or(0, |exponent| exponent + 1);
    texture.mips.iter().take(count as usize).enumerate().map_while(move |(level, mip)| {
        let expected = ((width >> level).max(1), (height >> level).max(1));
        if mip.data.is_empty() || (mip.width, mip.height) != expected {
            return None;
        }
        let decoded = (mip.width as usize).checked_mul(mip.height as usize)?.checked_mul(4)?;
        let bytes = texture.format.mip_bytes(mip.width, mip.height);
        if bytes == 0 {
            return None;
        }
        Some((mip.data.get(..bytes)?, decoded))
    })
}

impl TextureDecode {
    pub(crate) fn block_format(self, format: TextureFormat) -> Option<GpuFormat> {
        if self != Self::Keep || !BLOCK_COMPRESSION.load(Ordering::Relaxed) {
            return None;
        }
        match format {
            TextureFormat::Dxt1 => Some(GpuFormat::Bc1RgbaUnormSrgb),
            TextureFormat::Dxt3 => Some(GpuFormat::Bc2RgbaUnormSrgb),
            TextureFormat::Dxt5 => Some(GpuFormat::Bc3RgbaUnormSrgb),
            _ => None,
        }
    }
}

pub fn texture_image(texture: &Texture, palette: Option<&[[u8; 4]]>, decode: TextureDecode) -> Option<Image> {
    let compressed = decode.block_format(texture.format);
    let base = texture.mips.first()?;
    let (format, block) = match texture.format {
        // Explicit RGBA decoding crops the padded block to the requested dimensions.
        TextureFormat::Dxt1 | TextureFormat::Dxt3 | TextureFormat::Dxt5 if decode == TextureDecode::Keep => (compressed.unwrap_or(GpuFormat::Rgba8UnormSrgb), 4),
        TextureFormat::Rgba8 => (GpuFormat::Bgra8UnormSrgb, 1),
        _ => (GpuFormat::Rgba8UnormSrgb, 1),
    };
    if base.width == 0 || base.height == 0 || base.width % block != 0 || base.height % block != 0 {
        return None;
    }

    let passthrough = compressed.is_some() || texture.format == TextureFormat::Rgba8;
    let mips = valid_mips(texture, [base.width, base.height]);
    let capacity = mips.clone().try_fold(0usize, |total, (source, decoded)| total.checked_add(if passthrough { source.len() } else { decoded }))?;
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
    let sampler = texture_sampler(texture, levels);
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

pub(crate) fn saved_mip_count(texture: &Texture) -> usize {
    texture.mips.first().map_or(0, |base| valid_mips(texture, [base.width, base.height]).count())
}

// A saved lower level may have different coverage and colours from an average of the level above it.
fn edit_channels(
    texture: &Texture,
    palette: Option<&[[u8; 4]]>,
    edit: impl Fn(usize, [usize; 2], &mut [[u8; 4]]) -> Option<()>,
) -> Option<Image> {
    let base = texture.mips.first()?;
    let mut mips = valid_mips(texture, [base.width, base.height]);
    let levels = mips.clone().count();
    if levels == 0 {
        return None;
    }
    let capacity = if levels > 1 { mips.try_fold(0usize, |total, (_, bytes)| total.checked_add(bytes))? } else { 0 };
    let mut data = Vec::with_capacity(capacity);
    for level in 0..levels {
        let (width, height, mut texels) = p2_assets::mip_rgba(texture, level, palette)?;
        edit(level, [width as usize, height as usize], &mut texels)?;
        if levels == 1 {
            return Some(rgba_mips(width, height, texels, Some(texture)));
        }
        data.extend_from_slice(texels.as_flattened());
    }
    let levels = levels as u32;
    Some(image_2d([base.width, base.height, 1], GpuFormat::Rgba8UnormSrgb, (data, levels), texture_sampler(texture, levels)))
}

pub fn texture_with_opacity(
    texture: &Texture,
    palette: Option<&[[u8; 4]]>,
    opacity: &Texture,
    opacity_palette: Option<&[[u8; 4]]>,
) -> Option<Image> {
    let last = saved_mip_count(opacity).checked_sub(1)?;
    edit_channels(texture, palette, |level, over, texels| {
        let (w, h, mask) = p2_assets::mip_rgba(opacity, level.min(last), opacity_palette)?;
        replace_alpha(texels, over, (w, h, &mask));
        Some(())
    })
}

pub(crate) fn replace_alpha(texels: &mut [[u8; 4]], over: [usize; 2], opacity: (u32, u32, &[[u8; 4]])) {
    let opacity = TexelMap::from(opacity);
    for (index, texel) in texels.iter_mut().enumerate() {
        texel[3] = sample_nearest(opacity, [index % over[0], index / over[0]], over)[3];
    }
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
    let mask = mask.map_or(Mask::None, |map| Mask::Other(Input::Bitmap(map)));
    combined_image(*ops, material1, material2, mask, None).unwrap_or_else(|| rgba_image(material1.0, material1.1, material1.2.to_vec()))
}

type Pixels<'a> = (u32, u32, &'a [[u8; 4]]);

pub(crate) fn combined_image<'a>(
    ops: p2_assets::CombineOps,
    a: Pixels<'a>,
    b: Pixels<'a>,
    mask: Mask<Pixels<'a>>,
    opacity: Option<Pixels<'_>>,
) -> Option<Image> {
    let (width, height) = largest([a, b]);
    let program = ops.bitmap_stages(a, b, mask).ok()?;
    let mut texels = stage_texels(&program, [width, height]);
    if let Some(opacity) = opacity {
        replace_alpha(&mut texels, [width as usize, height as usize], opacity);
    }
    Some(rgba_image(width, height, texels))
}

pub(crate) fn stage_texels<T: AsRef<[[u8; 4]]>>(program: &StageProgram<(u32, u32, T)>, [width, height]: [u32; 2]) -> Vec<[u8; 4]> {
    let over = [width as usize, height as usize];
    (0..over[0] * over[1])
        .map(|i| {
            let at = [i % over[0], i / over[0]];
            program.rgba(|(w, h, texels)| sample_nearest(TexelMap::from((*w, *h, texels.as_ref())), at, over))
        })
        .collect()
}

pub fn texture_with_constant_alpha(texture: &Texture, palette: Option<&[[u8; 4]]>, alpha: u8) -> Option<Image> {
    edit_channels(texture, palette, |_, _, texels| {
        for texel in texels {
            texel[3] = alpha;
        }
        Some(())
    })
}

pub fn alpha_on_color_image(texture: &Texture, palette: Option<&[[u8; 4]]>, rgb: [u8; 3]) -> Option<Image> {
    edit_channels(texture, palette, |_, _, texels| {
        for texel in texels {
            texel[..3].copy_from_slice(&rgb);
        }
        Some(())
    })
}

pub fn texture_glow(diffuse: (u32, u32, &[[u8; 4]]), glow: (u32, u32, &[[u8; 4]]), mask: (u32, u32, &[[u8; 4]])) -> (Image, Image) {
    glow_with_reflection(diffuse, glow, mask, None)
}

pub(crate) fn glow_with_reflection(diffuse: Pixels<'_>, glow: Pixels<'_>, mask: Pixels<'_>, reflection: Option<Pixels<'_>>) -> (Image, Image) {
    let (width, height) = largest([mask, glow, diffuse, reflection.unwrap_or(mask)]);
    let over = [width as usize, height as usize];
    let (mut base, lit) = glow_texels([diffuse, glow, mask], over, glow_texel);
    if let Some(reflection) = reflection {
        replace_alpha(&mut base, over, reflection);
    }
    (rgba_image(width, height, base), rgba_image(width, height, lit))
}

pub(crate) fn glow_under_opacity(diffuse: Pixels<'_>, glow: Pixels<'_>, mask: Pixels<'_>) -> (Image, Image) {
    let (width, height) = largest([mask, glow, diffuse]);
    let (base, lit) = glow_texels([diffuse, glow, mask], [width as usize, height as usize], opacity_glow_texel);
    (rgba_image(width, height, base), rgba_image(width, height, lit))
}

fn glow_texels(
    maps: [Pixels<'_>; 3],
    over: [usize; 2],
    texel: impl Fn([u8; 4], [u8; 4], u8) -> ([u8; 4], [u8; 4]),
) -> (Vec<[u8; 4]>, Vec<[u8; 4]>) {
    let maps = maps.map(TexelMap::from);
    (0..over[0] * over[1])
        .map(|i| {
            let at = [i % over[0], i / over[0]];
            let [diffuse, glow, mask] = maps.map(|map| sample_nearest(map, at, over));
            texel(diffuse, glow, mask[3])
        })
        .unzip()
}

fn glow_texel(diffuse: [u8; 4], glow: [u8; 4], m: u8) -> ([u8; 4], [u8; 4]) {
    let scale = p2_math::mul_byte_round;
    let [r, g, b, _] = diffuse;
    let [gr, gg, gb, _] = glow;
    ([scale(r, 255 - m), scale(g, 255 - m), scale(b, 255 - m), m], [scale(gr, m), scale(gg, m), scale(gb, m), m])
}

// The glow's zero alpha keeps a later blended pass from covering the dimmed base again.
fn opacity_glow_texel(diffuse: [u8; 4], glow: [u8; 4], m: u8) -> ([u8; 4], [u8; 4]) {
    let opacity = diffuse[3];
    let ([r, g, b, _], [gr, gg, gb, _]) = glow_texel(diffuse, glow, p2_math::mul_byte_round(m, opacity));
    ([r, g, b, opacity], [gr, gg, gb, 0])
}

pub fn cube_image(faces: [(u32, u32, &[[u8; 4]]); 6]) -> Image {
    let edge = faces[0].0.min(faces[0].1).max(1);
    let over = [edge as usize; 2];
    let mut data = Vec::with_capacity(over[0] * over[1] * 24);
    for face in faces.map(TexelMap::from) {
        for i in 0..over[0] * over[1] {
            data.extend(sample_nearest(face, [i % over[0], i / over[0]], over));
        }
    }
    cube_layers(edge, GpuFormat::Rgba8UnormSrgb, data, 1, None)
}

pub(crate) fn cube_layers(edge: u32, format: GpuFormat, data: Vec<u8>, levels: u32, first: Option<&Texture>) -> Image {
    let (set, min) = first.map_or((0, 0), |texture| (texture.lod_set, texture.min_lod));
    let sampler = texture_quality().sampler(set, min, levels, [ImageAddressMode::ClampToEdge; 2]);
    let mut image = image_2d([edge, edge, 6], format, (data, levels), sampler);
    image.data_order = wgpu_types::TextureDataOrder::LayerMajor;
    image.texture_view_descriptor =
        Some(wgpu_types::TextureViewDescriptor { dimension: Some(wgpu_types::TextureViewDimension::Cube), ..Default::default() });
    image
}

fn rgba_image(width: u32, height: u32, texels: Vec<[u8; 4]>) -> Image {
    rgba_mips(width, height, texels, None)
}

pub(crate) fn rgba_mips(width: u32, height: u32, texels: Vec<[u8; 4]>, texture: Option<&Texture>) -> Image {
    let (data, levels) = with_mips(width, height, texels);
    let sampler = match texture {
        Some(source) => texture_sampler(source, levels),
        None => texture_quality().sampler(0, 0, levels, [ImageAddressMode::Repeat; 2]),
    };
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
    let (width, height, mut texels) = p2_assets::mip_rgba(texture, 0, palette)?;
    for pixel in &mut texels {
        if additive {
            pixel[3] = 0;
        } else {
            premultiply(pixel);
        }
    }
    Some(ui_image(width, height, texels, texture.clamp))
}

pub fn texture_to_masked_ui_image(texture: &Texture, palette: Option<&[[u8; 4]]>) -> Option<Image> {
    let (width, height, mut texels) = p2_assets::mip_rgba(texture, 0, palette)?;
    for pixel in &mut texels {
        let [r, g, b, a] = *pixel;
        *pixel = if a > 127 { [r, g, b, 255] } else { [0; 4] };
    }
    Some(ui_image(width, height, texels, texture.clamp))
}

pub(crate) fn premultiply(pixel: &mut [u8; 4]) {
    let alpha = pixel[3];
    for channel in &mut pixel[..3] {
        *channel = p2_math::mul_byte_round(*channel, alpha);
    }
}

/// The UI adds each texel's colour whole and keeps `1 - alpha` of the screen.
pub(crate) fn ui_image(width: u32, height: u32, texels: Vec<[u8; 4]>, clamp: [bool; 2]) -> Image {
    let mut image = rgba_image(width, height, texels);
    image.asset_usage = RenderAssetUsages::all();
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: address_mode(clamp[0]),
        address_mode_v: address_mode(clamp[1]),
        mipmap_filter: ImageFilterMode::Linear,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-bevy-assets/texture.rs"]
mod tests;
