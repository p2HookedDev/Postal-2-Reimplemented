use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::{CommandQueue, World};
use bevy::render::render_resource::{TextureDimension, TextureFormat};

fn movie() -> ImageAnimation {
    ImageAnimation::Movie(Box::new(MovieTexture { path: "Demo.Reel".into(), file: "Clip.roq".into(), frame_rate: 30 }))
}

#[test]
fn only_a_new_movie_size_replaces_the_texture_and_requires_rebinding() {
    let mut animated = AnimatedImages::default();
    let mut images = Assets::<Image>::default();
    let poster = Image::new_fill(Default::default(), TextureDimension::D2, &[1, 2, 3, 4], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::all());
    let id = images.add(poster).id();
    animated.add(id, movie());
    let mut world = World::new();
    let present = |animated: &mut AnimatedImages, images: &mut Assets<Image>, world: &mut World, size, rgba: &[u8], changed| {
        let mut queue = CommandQueue::default();
        let frame = MovieFrame { path: "Demo.Reel", size, rgba, changed };
        animated.present_movie(images, &mut Commands::new(&mut queue, world), frame);
        let rebound = !queue.is_empty();
        queue.apply(world);
        rebound
    };
    for bad in [[0, 0], [u32::MAX; 2], [4, 4]] {
        assert!(!present(&mut animated, &mut images, &mut world, bad, &[8; 8], true));
    }
    assert_eq!(images.get(id).unwrap().data.as_deref().unwrap(), [1, 2, 3, 4]);
    assert!(present(&mut animated, &mut images, &mut world, [2, 1], &[8; 8], false));
    assert_eq!(images.get(id).unwrap().size().to_array(), [2, 1]);
    assert_eq!(images.get(id).unwrap().data.as_deref().unwrap(), [8; 8]);
    assert!(animated.stepped.is_empty());
    assert!(!present(&mut animated, &mut images, &mut world, [2, 1], &[7; 8], false));
    assert!(animated.stepped.is_empty());
    assert_eq!(images.get(id).unwrap().data.as_deref().unwrap(), [8; 8]);
    assert!(!present(&mut animated, &mut images, &mut world, [2, 1], &[6; 8], true));
    assert_eq!(animated.stepped, [id]);
    assert_eq!(images.get(id).unwrap().data.as_deref().unwrap(), [6; 8]);
    animated.replace(id, None);
    assert!(animated.stepped.is_empty());
    assert_eq!(animated.movies().count(), 0);
}

#[test]
fn the_canvas_material_clock_pauses_with_the_scene() {
    let mut world = World::new();
    world.init_resource::<AnimatedImages>();
    world.init_resource::<Time>();
    world.init_resource::<crate::world::frame_facts::FrameFacts>();
    world.init_resource::<Assets<Image>>();
    for (paused, elapsed) in [(false, 0.25), (true, 0.25), (false, 0.5)] {
        world.resource_mut::<crate::world::frame_facts::FrameFacts>().paused = paused;
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(250));
        world.run_system_once(animate_images).unwrap();
        assert_eq!(world.resource::<AnimatedImages>().seconds(), elapsed);
    }
}

#[test]
fn dropping_the_last_scene_image_releases_its_movie_even_while_paused() {
    let mut world = World::new();
    let mut images = Assets::<Image>::default();
    let image = images.add(Image::default());
    let mut animated = AnimatedImages::default();
    animated.add(image.id(), movie());
    world.insert_resource(animated);
    world.init_resource::<Time>();
    world.init_resource::<crate::world::frame_facts::FrameFacts>();
    world.resource_mut::<crate::world::frame_facts::FrameFacts>().paused = true;
    world.insert_resource(images);
    for expected in [1, 0] {
        world.run_system_once(animate_images).unwrap();
        assert_eq!(world.resource::<AnimatedImages>().movies().count(), expected);
        world.resource_mut::<Assets<Image>>().remove(image.id());
    }
}
