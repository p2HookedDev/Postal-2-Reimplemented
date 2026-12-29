use bevy::app::{App, Plugin, Update};
use bevy::asset::{AssetId, Assets, Handle};
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture, TextureAspect};
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::time::Time;
use p2_bevy_assets::library::{ImageAnimation, Picture};

pub(crate) struct AnimatedImagesPlugin;

impl Plugin for AnimatedImagesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AnimatedImages>().add_systems(Update, animate_images.in_set(crate::RenderFollowSystems));
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(ExtractSchedule, write_stepped_images);
        }
    }
}

#[derive(Resource, Default)]
pub struct AnimatedImages {
    animations: Vec<(AssetId<Image>, ImageAnimation)>,
    stepped: Vec<AssetId<Image>>,
    seconds: f64,
}

impl AnimatedImages {
    pub(crate) fn add(&mut self, image: AssetId<Image>, animation: ImageAnimation) {
        self.animations.push((image, animation));
    }

    pub(crate) fn replace(&mut self, image: AssetId<Image>, animation: Option<ImageAnimation>) {
        self.animations.retain(|(id, _)| *id != image);
        self.stepped.retain(|&id| id != image);
        if let Some(animation) = animation {
            self.add(image, animation);
        }
    }

    pub fn add_picture(&mut self, images: &mut Assets<Image>, picture: Picture) -> Handle<Image> {
        let (image, animation) = picture.into_parts();
        let handle = images.add(image);
        if let Some(animation) = animation {
            self.add(handle.id(), animation);
        }
        handle
    }
}

pub(crate) fn animate_images(time: Res<Time>, facts: Res<crate::world::frame_facts::FrameFacts>, mut animated: ResMut<AnimatedImages>, mut images: ResMut<Assets<Image>>) {
    let delta = if facts.paused { 0.0 } else { time.delta_secs() };
    let AnimatedImages { animations, stepped, seconds } = &mut *animated;
    if !facts.paused {
        *seconds += time.delta_secs_f64();
    }
    stepped.clear();
    animations.retain_mut(|(id, animation)| {
        if !animation.tick(delta, *seconds) {
            return images.contains(*id);
        }
        let Some(image) = images.get_mut_untracked(*id) else { return false };
        if let Some(data) = image.data.as_mut() {
            animation.write(data);
        }
        stepped.push(*id);
        true
    });
}

fn write_stepped_images(animated: Extract<Res<AnimatedImages>>, images: Extract<Res<Assets<Image>>>, prepared: Res<RenderAssets<GpuImage>>, queue: Res<RenderQueue>) {
    for id in &animated.stepped {
        if let (Some(image), Some(gpu)) = (images.get(*id), prepared.get(*id))
            && gpu.texture_descriptor == image.texture_descriptor
        {
            write_mips(&queue, &gpu.texture, image);
        }
    }
}

fn write_mips(queue: &RenderQueue, texture: &Texture, image: &Image) {
    let descriptor = &image.texture_descriptor;
    let (Some(data), Some(block_bytes)) = (image.data.as_deref(), descriptor.format.block_copy_size(None)) else { return };
    let (block_width, block_height) = descriptor.format.block_dimensions();
    let mut start = 0;
    for mip in 0..descriptor.mip_level_count {
        let Some(size) = descriptor.mip_level_size(mip) else { return };
        let physical = size.physical_size(descriptor.format);
        let bytes_per_row = physical.width / block_width * block_bytes;
        let rows = physical.height / block_height;
        let end = start + (bytes_per_row * rows) as usize;
        let Some(bytes) = data.get(start..end) else { return };
        queue.write_texture(
            TexelCopyTextureInfo { texture, mip_level: mip, origin: Origin3d::ZERO, aspect: TextureAspect::All },
            bytes,
            TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: Some(rows) },
            physical,
        );
        start = end;
    }
}
