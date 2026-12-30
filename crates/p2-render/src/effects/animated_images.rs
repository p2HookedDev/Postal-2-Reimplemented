use bevy::app::{App, Plugin, Update};
use bevy::asset::{AssetId, Assets, Handle};
use bevy::ecs::prelude::{Commands, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture, TextureAspect};
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::time::Time;
use p2_bevy_assets::library::{ImageAnimation, MovieTexture, Picture};

pub(crate) struct AnimatedImagesPlugin;

impl Plugin for AnimatedImagesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AnimatedImages>().add_systems(Update, animate_images.in_set(crate::RenderFollowSystems));
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(ExtractSchedule, write_stepped_images);
        }
    }
}

#[derive(Clone, Copy)]
pub struct MovieFrame<'a> {
    pub path: &'a str,
    pub size: [u32; 2],
    pub rgba: &'a [u8],
    pub changed: bool,
}

struct Screen {
    image: AssetId<Image>,
    movie: MovieTexture,
    waiting: bool,
}

struct Playing {
    image: AssetId<Image>,
    animation: ImageAnimation,
    sharp: Option<AssetId<Image>>,
}

#[derive(Resource, Default)]
pub struct AnimatedImages {
    screens: Vec<Screen>,
    animations: Vec<Playing>,
    pub(crate) stepped: Vec<AssetId<Image>>,
    seconds: f64,
}

impl AnimatedImages {
    pub(crate) fn seconds(&self) -> f64 {
        self.seconds
    }

    pub(crate) fn add(&mut self, image: AssetId<Image>, animation: ImageAnimation) {
        match animation {
            ImageAnimation::Movie(movie) => self.screens.push(Screen { image, movie: *movie, waiting: true }),
            animation => self.animations.push(Playing { image, animation, sharp: None }),
        }
    }

    pub(crate) fn animation(&self, image: AssetId<Image>) -> Option<&ImageAnimation> {
        self.animations.iter().find(|playing| playing.image == image).map(|playing| &playing.animation)
    }

    pub(crate) fn sharp_copy(&mut self, image: AssetId<Image>, copy: AssetId<Image>) {
        if let Some(playing) = self.animations.iter_mut().find(|playing| playing.image == image) {
            playing.sharp = Some(copy);
        }
    }

    pub(crate) fn replace(&mut self, image: AssetId<Image>, animation: Option<ImageAnimation>) {
        self.screens.retain(|screen| screen.image != image);
        self.animations.retain(|playing| playing.image != image);
        self.stepped.retain(|&id| id != image);
        if let Some(animation) = animation {
            self.add(image, animation);
        }
    }

    pub fn movies(&self) -> impl Iterator<Item = &MovieTexture> {
        self.screens.iter().map(|screen| &screen.movie)
    }

    pub fn present_movie(&mut self, images: &mut Assets<Image>, commands: &mut Commands, frame: MovieFrame<'_>) {
        let [width, height] = frame.size;
        let bytes = (width as usize).checked_mul(height as usize).and_then(|pixels| pixels.checked_mul(4));
        if frame.rgba.is_empty() || bytes != Some(frame.rgba.len()) {
            return;
        }

        let mut resized = std::collections::HashSet::new();
        for screen in &mut self.screens {
            if (!screen.waiting && !frame.changed) || !screen.movie.path.eq_ignore_ascii_case(frame.path) {
                continue;
            }
            let id = screen.image;
            let Some(image) = images.get_mut_untracked(id) else { continue };
            if image.size().to_array() == frame.size {
                let Some(data) = image.data.as_mut().filter(|data| data.len() == frame.rgba.len()) else { continue };
                data.copy_from_slice(frame.rgba);
                self.stepped.push(id);
            } else {
                let Some(mut image) = images.get_mut(id) else { continue };
                image.texture_descriptor.size.width = width;
                image.texture_descriptor.size.height = height;
                image.texture_descriptor.usage.remove(bevy::render::render_resource::TextureUsages::COPY_DST);
                image.data = Some(frame.rgba.to_vec());
                self.stepped.retain(|&image| image != id);
                resized.insert(id);
            }
            screen.waiting = false;
        }
        if !resized.is_empty() {
            commands.queue(move |world: &mut bevy::ecs::world::World| crate::world::view::rebind_materials(world, &resized));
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
    let AnimatedImages { animations, screens, stepped, seconds } = &mut *animated;
    screens.retain(|screen| images.contains(screen.image));
    if !facts.paused {
        *seconds += time.delta_secs_f64();
    }
    stepped.clear();
    animations.retain_mut(|Playing { image, animation, sharp }| {
        if !images.contains(*image) {
            return false;
        }
        // A newly visible projector needs the absolute transform even while paused.
        let advance = !facts.paused || matches!(animation, ImageAnimation::Projector(_));
        if advance && animation.tick(delta, *seconds) {
            for id in std::iter::once(*image).chain(*sharp) {
                if let Some(data) = images.get_mut_untracked(id).and_then(|image| image.data.as_mut()) {
                    animation.write(data);
                    stepped.push(id);
                }
            }
        }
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

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/effects/animated_images.rs"]
mod tests;
