use super::{ImageAnimation, Picture, UvModifier};
use crate::texture::image_2d;
use bevy::image::{ImageSampler, ImageSamplerDescriptor};
use half::f16;
use wgpu_types::TextureFormat;

/// Half floats share the filterable decal array on devices without float32 filtering.
pub struct ProjectorUv {
    modifiers: Vec<UvModifier>,
    size: [f32; 2],
    texels: [[f16; 4]; 3],
}

impl ProjectorUv {
    pub(super) fn tick(&mut self, seconds: f64) -> bool {
        let rows = UvModifier::projected_rows(&self.modifiers, seconds, self.size).map(|row| row.map(f16::from_f32));
        if self.texels[..2] == rows {
            return false;
        }
        self.texels[..2].copy_from_slice(&rows);
        true
    }

    pub(super) fn write(&self, data: &mut [u8]) {
        for (pair, value) in data.as_chunks_mut::<2>().0.iter_mut().zip(self.texels.iter().flatten()) {
            pair.copy_from_slice(&value.to_le_bytes());
        }
    }
}

impl Picture {
    pub fn projector_uv(&self, modifiers: Vec<UvModifier>, size: [f32; 2], clamp: [bool; 2]) -> Option<Self> {
        if modifiers.is_empty() {
            return None;
        }
        let mut uv = ProjectorUv { modifiers, size, texels: [[f16::ZERO; 4]; 3] };
        uv.tick(0.0);
        for (i, length) in self.image.size().to_array().into_iter().enumerate() {
            if clamp[i] {
                uv.texels[2][i] = f16::from_f32(0.5 / length.max(1) as f32);
            }
        }
        let mut data = vec![0; 24];
        uv.write(&mut data);
        let sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
        let image = image_2d([3, 1, 1], TextureFormat::Rgba16Float, (data, 1), sampler);
        let animation = uv.modifiers.iter().any(UvModifier::changes_with_time).then(|| ImageAnimation::Projector(Box::new(uv)));
        Some(Self::new(image, animation))
    }
}
