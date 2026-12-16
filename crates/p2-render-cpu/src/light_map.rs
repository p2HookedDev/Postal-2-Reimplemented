use std::sync::LazyLock;

use p2_assets::{LightBitmap, LightMap, LightMapTexture, Model, RUNTIME_LIGHT_MAP_SIZE, Texture};
use p2_math::Vector;

use crate::{LightEffect, MeshLight};

const POLY_TWO_SIDED: u32 = 0x100;
const FILTER: [[u32; 3]; 3] = [[24, 40, 24], [40, 64, 40], [24, 40, 24]];
const FILTER_SUM: u32 = 320;

static LIGHT_SQRT: LazyLock<Vec<f32>> = LazyLock::new(|| {
    (0..4096)
        .map(|i| {
            let s = ((i + 1) as f64 / 4096.0).sqrt() as f32;
            (2.0 * s * s * s - 3.0 * s * s + 1.0) / s
        })
        .collect()
});

struct Region {
    min_x: usize,
    min_y: usize,
    width: usize,
    height: usize,
    stride: usize,
    rows: usize,
}

impl Region {
    fn of(bitmap: &LightBitmap, [size_x, size_y]: [usize; 2]) -> Option<Self> {
        let to = |v: i32| usize::try_from(v).ok();
        let (min_x, min_y, max_x, max_y) = (to(bitmap.min[0])?, to(bitmap.min[1])?, to(bitmap.max[0])?, to(bitmap.max[1])?);
        let (stride, rows) = (to(bitmap.stride)?, to(bitmap.rows)?);
        let fits = min_x <= max_x && min_y <= max_y && max_x < size_x && max_y < size_y && stride > 0 && rows > 0 && bitmap.bits.len() >= stride * rows;
        fits.then_some(Self { min_x, min_y, width: max_x - min_x + 1, height: max_y - min_y + 1, stride, rows })
    }
}

pub fn runtime_atlas(
    model: &Model,
    atlas: &LightMapTexture,
    light: impl Fn(i32) -> Option<MeshLight>,
    zone_ambient: impl Fn(i32) -> [f32; 3],
    level_brightness: f32,
) -> Texture {
    let size = RUNTIME_LIGHT_MAP_SIZE as usize;
    let mut data = vec![0u8; size * size * 4];
    for map in atlas.light_maps.iter().filter_map(|&index| model.light_maps.get(usize::try_from(index).ok()?)) {
        let Some(surface) = usize::try_from(map.surface).ok().and_then(|index| model.surfaces.get(index)) else { continue };
        let (Ok(width), Ok(left), Ok(top)) = (usize::try_from(map.size[0]), usize::try_from(map.offset[0]), usize::try_from(map.offset[1])) else { continue };
        let lights: Vec<Option<MeshLight>> = map.bitmaps.iter().map(|bitmap| light(bitmap.light)).collect();
        let texels = light_map_texels(map, surface.plane, surface.poly_flags & POLY_TWO_SIDED != 0, zone_ambient(map.zone), &lights, level_brightness);
        for (y, row) in texels.chunks(width.max(1)).enumerate() {
            for (x, texel) in row.iter().enumerate() {
                let (u, v) = (left + x, top + y);
                if u < size && v < size {
                    data[(v * size + u) * 4..][..4].copy_from_slice(texel);
                }
            }
        }
    }
    LightMapTexture::runtime_texture(data)
}

/// Texels in stored byte order (blue, green, red, alpha), row by row.
pub fn light_map_texels(map: &LightMap, plane: [f32; 4], two_sided: bool, ambient: [f32; 3], lights: &[Option<MeshLight>], level_brightness: f32) -> Vec<[u8; 4]> {
    let size = map.size.map(|s| usize::try_from(s).unwrap_or(0));
    let [r, g, b] = ambient.map(|c| (c * 0.5 * 256.0).floor().clamp(0.0, 255.0) as u8);
    let mut texels = vec![[b, g, r, 255]; size[0] * size[1]];
    let normal = Vector::from([plane[0], plane[1], plane[2]]);
    for (bitmap, light) in map.bitmaps.iter().zip(lights) {
        let (Some(light), Some(region)) = (light, Region::of(bitmap, size)) else { continue };
        let shadow = smooth(&bitmap.bits, &region);
        let lit = illuminate(&shadow, &region, map, size, normal, two_sided, light);
        merge(&mut texels, size[0], &region, &lit, light.color(level_brightness));
    }
    texels
}

/// One light's shadow over a light map as retail smooths it: the region's first lumel, its size, and a byte a lumel
/// of the region row by row, 254 fully lit.
pub fn smoothed_shadow(bitmap: &LightBitmap, map: &LightMap) -> Option<([usize; 2], [usize; 2], Vec<u8>)> {
    let region = Region::of(bitmap, map.size.map(|side| usize::try_from(side).unwrap_or(0)))?;
    let shadow = smooth(&bitmap.bits, &region);
    let row = shadow.len() / region.rows.max(1);
    let texels = (0..region.height).flat_map(|y| (0..region.width).map(move |x| (x, y))).map(|(x, y)| shadow.get(y * row + x).copied().unwrap_or(0)).collect();
    Some(([region.min_x, region.min_y], [region.width, region.height], texels))
}

fn smooth(bits: &[u8], region: &Region) -> Vec<u8> {
    let width = region.stride * 8;
    if region.height == 1 {
        return vec![255; width.max(region.width)];
    }
    let rows = region.rows;
    let bit = |x: usize, y: usize| u32::from(bits.get(y * region.stride + x / 8).copied().unwrap_or(0) >> (x % 8) & 1);
    (0..rows)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let near = [(y + 1).min(rows - 1), y, y.saturating_sub(1)];
            let cols = [x.saturating_sub(1), x, (x + 1).min(width - 1)];
            let sum: u32 = FILTER.iter().zip(near).map(|(weights, row)| weights.iter().zip(cols).map(|(w, col)| w * bit(col, row)).sum::<u32>() * 255 / FILTER_SUM).sum();
            sum as u8
        })
        .collect()
}

fn floor_byte(value: f32) -> u8 {
    value.floor() as i32 as u8
}

fn illuminate(shadow: &[u8], region: &Region, map: &LightMap, [size_x, size_y]: [usize; 2], normal: Vector, two_sided: bool, light: &MeshLight) -> Vec<u8> {
    let (width, height, src_stride) = (region.width, region.height, region.stride * 8);
    let src = |x: usize, y: usize| shadow.get(y * src_stride + x).copied().unwrap_or(0);
    let mut out = vec![0u8; width * height];
    if light.effect == LightEffect::Sunlight {
        let dot = normal.dot(Vector::ZERO - light.rotation.vector());
        let dot = if two_sided { dot.abs() } else { dot.max(0.0) };
        for y in 0..size_y {
            for x in 0..size_x {
                if let Some(texel) = out.get_mut(y * width + x) {
                    *texel = floor_byte(f32::from(src(x, y)) * dot);
                }
            }
        }
        return out;
    }
    let (base, axis_x, axis_y) = (Vector::from(map.base), Vector::from(map.axis_x), Vector::from(map.axis_y));
    let radius = light.world_radius();
    let r_radius = (1.0 / f64::from(radius.max(1.0))) as f32;
    let r_radius_mult = (f64::from(r_radius) * 4093.0 * f64::from(r_radius)) as f32;
    let diffuse = (normal.dot(light.location - base) / radius).abs();
    let origin = base - light.location + axis_x * (region.min_x as f32 + 0.5) + axis_y * (region.min_y as f32 + 0.5);
    if !matches!(light.effect, LightEffect::Spotlight | LightEffect::StaticSpot | LightEffect::NonIncidence | LightEffect::Shell | LightEffect::Cylinder) {
        forward_differenced(&mut out, region, src, [origin, axis_x, axis_y], r_radius_mult * 4096.0, diffuse);
        return out;
    }
    let mut row = origin;
    for y in 0..height {
        let mut v = row;
        for x in 0..width {
            out[y * width + x] = spatial_lumel(light, v, src(x, y), r_radius, r_radius_mult, diffuse);
            v += axis_x;
        }
        row = v - axis_x * width as f32 + axis_y;
    }
    out
}

fn spatial_lumel(light: &MeshLight, v: Vector, shadow: u8, r_radius: f32, r_radius_mult: f32, diffuse: f32) -> u8 {
    let s = f32::from(shadow);
    if light.effect == LightEffect::Cylinder {
        let level = ((1.0 - f64::from((v.x * v.x + v.y * v.y) * r_radius * r_radius)) * f64::from(s)) as f32;
        return (level.floor() as i32).max(0) as u8;
    }
    let d2 = v.dot(v);
    let index = (d2 * r_radius_mult).round_ties_even();
    if shadow == 0 || index.is_nan() || index > 4095.0 {
        return 0;
    }
    let table = LIGHT_SQRT[index as usize];
    match light.effect {
        LightEffect::Spotlight | LightEffect::StaticSpot => {
            let sine = light.cone_sine();
            let rsine = (1.0 / (1.0 - f64::from(sine))) as f32;
            let along = light.rotation.vector().dot(v);
            if along <= 0.0 || along * along <= d2 * (sine * sine) {
                return 0;
            }
            let falloff = (1.0 / d2.sqrt()) * (along * rsine) - rsine * sine;
            floor_byte(s * falloff * falloff * diffuse * table)
        }
        LightEffect::NonIncidence => floor_byte(s * (1.0 - d2.sqrt() * r_radius).max(0.0)),
        _ => {
            let t = d2.sqrt() * r_radius;
            if t >= 1.0 || f64::from(t) <= 0.8 {
                return 0;
            }
            floor_byte(((1.0 - (f64::from(t) - 0.9).abs() * 10.0) * f64::from(s)) as f32)
        }
    }
}

/// Squared distance stepped in fixed point; adding 2^23 leaves the rounded level in the float's low byte.
fn forward_differenced(out: &mut [u8], region: &Region, src: impl Fn(usize, usize) -> u8, [origin, axis_x, axis_y]: [Vector; 3], scale: f32, diffuse: f32) {
    let round = |a: Vector, b: Vector| (a.dot(b) * scale).round_ties_even();
    let (dist, du, dv) = (round(origin, origin), round(origin, axis_x), round(origin, axis_y));
    let (duu, dvv, duv) = (round(axis_x, axis_x), round(axis_y, axis_y), round(axis_x, axis_y));
    let (mut interp00, mut interp10, interp20) = (dist as i32, (dv * 2.0 + dvv) as i32, (dvv * 2.0) as i32);
    let (mut interp01, interp11, interp02) = ((du * 2.0 + duu) as i32, (duv * 2.0) as i32, (duu * 2.0) as i32);
    for y in 0..region.height {
        let (mut inner0, mut inner1) = (interp00 as u32, interp01 as u32);
        for x in 0..region.width {
            let shadow = src(x, y);
            out[y * region.width + x] = if shadow != 0 && inner0 < 4096 * 4096 {
                (f32::from(shadow) * diffuse * LIGHT_SQRT[(inner0 >> 12) as usize] + 8_388_608.0).to_bits() as u8
            } else {
                0
            };
            inner0 = inner0.wrapping_add(inner1);
            inner1 = inner1.wrapping_add(interp02 as u32);
        }
        interp00 = interp00.wrapping_add(interp10);
        interp10 = interp10.wrapping_add(interp20);
        interp01 = interp01.wrapping_add(interp11);
    }
}

fn ceil_log_two(n: u32) -> u32 {
    if n <= 1 { 0 } else { 32 - (n - 1).leading_zeros() }
}

fn channel_palette(c: f32) -> [u8; 256] {
    let shift = 32u32.wrapping_sub(ceil_log_two((c * 256.0) as u32)) & 31;
    let step = (1i32.wrapping_shl(shift) as f32 * c).floor() as i32 as u32;
    let mut acc = 0u32;
    std::array::from_fn(|_| {
        let level = (acc >> shift).min(255) as u8;
        acc = acc.wrapping_add(step);
        level
    })
}

fn merge(texels: &mut [[u8; 4]], size_x: usize, region: &Region, lit: &[u8], color: [f32; 3]) {
    let [r, g, b] = color.map(channel_palette);
    for (i, &level) in lit.iter().enumerate() {
        let (x, y) = (region.min_x + i % region.width, region.min_y + i / region.width);
        if let Some(texel) = texels.get_mut(y * size_x + x) {
            let level = usize::from(level);
            for (channel, add) in texel.iter_mut().zip([b[level], g[level], r[level], 255]) {
                *channel = channel.saturating_add(add);
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
}
