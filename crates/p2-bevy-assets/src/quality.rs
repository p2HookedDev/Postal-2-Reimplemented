use std::sync::Mutex;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};

const LOD_SET_LABEL: &str = "lod set ";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextureQuality {
    pub detail: [u8; 5],
    pub min_lod: i32,
    pub max_lod: i32,
    pub anisotropy: u16,
    pub trilinear: bool,
    pub detail_textures: bool,
    pub detail_mip_bias: f32,
    pub no_fractal_anim: bool,
}

impl Default for TextureQuality {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl TextureQuality {
    const DEFAULT: Self = Self { detail: [0; 5], min_lod: 0, max_lod: i32::MAX, anisotropy: 1, trilinear: true, detail_textures: true, detail_mip_bias: -0.5, no_fractal_anim: false };

    pub fn detail_level(text: &str) -> u8 {
        let text = text.trim();
        let named = ["high", "medium", "low", "ultralow"].iter().position(|name| name.eq_ignore_ascii_case(text));
        named.map_or_else(|| text.parse().unwrap_or(0).min(3), |index| index as u8)
    }

    pub fn skipped_mips(&self, lod_set: u8, min_lod: i32, mips: u32) -> u32 {
        let Some(&detail) = usize::from(lod_set).checked_sub(1).and_then(|set| self.detail.get(set)) else { return 0 };
        let mips = mips as i32;
        let mut skip = i32::from(detail).min(mips - 1);
        if mips - skip < self.min_lod {
            skip = (mips - self.min_lod).max(0);
        }
        if self.max_lod < mips - skip {
            skip = skip.max(mips - self.max_lod);
        }
        skip.max(min_lod).clamp(0, (mips - 1).max(0)) as u32
    }

    fn filters(&self) -> (u16, ImageFilterMode) {
        let anisotropy = self.anisotropy.clamp(1, 16);
        let mipmap_filter = if self.trilinear || anisotropy > 1 { ImageFilterMode::Linear } else { ImageFilterMode::Nearest };
        (anisotropy, mipmap_filter)
    }

    pub fn same_sampling(&self, other: &Self) -> bool {
        self.detail == other.detail && self.min_lod == other.min_lod && self.max_lod == other.max_lod && self.filters() == other.filters()
    }

    pub fn refreshed_sampler(&self, image: &Image) -> Option<ImageSamplerDescriptor> {
        let ImageSampler::Descriptor(now) = &image.sampler else { return None };
        let (lod_set, min_lod) = now.label.as_deref()?.strip_prefix(LOD_SET_LABEL)?.split_once(' ')?;
        let lod_min_clamp = self.skipped_mips(lod_set.parse().ok()?, min_lod.parse().ok()?, image.texture_descriptor.mip_level_count) as f32;
        let (anisotropy_clamp, mipmap_filter) = self.filters();
        if (now.lod_min_clamp, now.anisotropy_clamp, now.mipmap_filter) == (lod_min_clamp, anisotropy_clamp, mipmap_filter) {
            return None;
        }
        Some(ImageSamplerDescriptor { lod_min_clamp, anisotropy_clamp, mipmap_filter, ..now.clone() })
    }

    pub fn sampler(&self, lod_set: u8, min_lod: i32, mips: u32, wrap: [ImageAddressMode; 2]) -> ImageSampler {
        let (anisotropy_clamp, mipmap_filter) = self.filters();
        ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: wrap[0],
            address_mode_v: wrap[1],
            mipmap_filter,
            lod_min_clamp: self.skipped_mips(lod_set, min_lod, mips) as f32,
            anisotropy_clamp,
            label: Some(format!("{LOD_SET_LABEL}{lod_set} {min_lod}")),
            ..ImageSamplerDescriptor::linear()
        })
    }
}

static QUALITY: Mutex<TextureQuality> = Mutex::new(TextureQuality::DEFAULT);

pub fn set_texture_quality(quality: TextureQuality) {
    *QUALITY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = quality;
}

pub fn texture_quality() -> TextureQuality {
    *QUALITY.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

static TERRAIN_DETAIL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

pub fn set_terrain_detail(per_quad: usize) {
    TERRAIN_DETAIL.store(per_quad.max(1), std::sync::atomic::Ordering::Relaxed);
}

pub fn terrain_detail() -> usize {
    TERRAIN_DETAIL.load(std::sync::atomic::Ordering::Relaxed)
}

static CHARACTER_SMOOTHING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_character_smoothing(level: u8) {
    CHARACTER_SMOOTHING.store(level, std::sync::atomic::Ordering::Relaxed);
}

pub fn character_smoothing() -> u8 {
    CHARACTER_SMOOTHING.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-bevy-assets/quality.rs"]
mod tests;
