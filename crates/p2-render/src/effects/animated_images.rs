use bevy::app::{App, Plugin, Update};
use bevy::asset::{AssetId, Assets, Handle};
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::time::Time;
use p2_bevy_assets::library::{ImageAnimation, Picture};
use rustc_hash::FxHashSet;

pub(crate) struct AnimatedImagesPlugin;

impl Plugin for AnimatedImagesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AnimatedImages>().add_systems(Update, animate_images.in_set(crate::RenderFollowSystems));
    }
}

#[derive(Resource, Default)]
pub struct AnimatedImages {
    animations: Vec<(AssetId<Image>, ImageAnimation)>,
    images: FxHashSet<AssetId<Image>>,
}

impl AnimatedImages {
    pub fn add(&mut self, image: AssetId<Image>, animation: ImageAnimation) {
        self.animations.push((image, animation));
        self.images.insert(image);
    }

    pub fn animates(&self, image: AssetId<Image>) -> bool {
        self.images.contains(&image)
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

pub fn animate_images(time: Res<Time>, facts: Res<crate::world::frame_facts::FrameFacts>, mut animated: ResMut<AnimatedImages>, mut images: ResMut<Assets<Image>>) {
    let delta = if facts.paused { 0.0 } else { time.delta_secs() };
    let AnimatedImages { animations, images: animating } = &mut *animated;
    let count = animations.len();
    animations.retain_mut(|(id, animation)| {
        if !animation.tick(delta) {
            return images.contains(*id);
        }
        let Some(mut image) = images.get_mut(*id) else { return false };
        if let Some(data) = image.data.as_mut() {
            animation.write(data);
        }
        true
    });
    if animations.len() < count {
        animating.retain(|id| images.contains(*id));
    }
}
