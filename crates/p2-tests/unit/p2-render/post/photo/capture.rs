use super::*;
use bevy::camera::Viewport;
use bevy::render::render_resource::{Extent3d, TextureDimension};
use p2_host::settings::{MODERN_GRAPHICS, MODERN_PHOTO_ACTIVE, MODERN_PHOTO_FULL_SIZE};

const NEUTRAL: [f32; 3] = [0.5, 0.5, 1.0];

#[test]
fn only_a_supersampled_photo_can_replace_a_window_capture() {
    let settings = |modern: &str, photo: &str, full: &str| Settings::read(|key| match key {
        MODERN_GRAPHICS => modern,
        MODERN_PHOTO_ACTIVE => photo,
        MODERN_PHOTO_FULL_SIZE => full,
        _ => "",
    }.to_owned());
    let area = Viewport { physical_size: UVec2::new(1920, 1080), ..Default::default() };
    let world = ScaledScene::new(&area, 200, 8192).unwrap();
    let small = ScaledScene::new(&area, 75, 8192).unwrap();
    let camera = settings("True", "1", "1");
    let bytes = 3840 * 2160 * 8;
    assert!(wants_world(&camera, world, bytes));
    assert!(!wants_world(&camera, world, bytes - 1));
    assert!(!wants_world(&camera, small, bytes));
    for fallback in [settings("True", "1", ""), settings("True", "0", "1"), settings("False", "1", "1")] {
        assert!(!wants_world(&fallback, world, bytes));
    }
}

#[test]
fn mapped_rows_skip_alpha_and_padding_and_keep_top_to_bottom_order() {
    let size = UVec2::new(2, 2);
    let rows = layout(size, 512).unwrap();
    assert_eq!(rows, Rows { stride: 256, bytes: 512 });
    assert!(layout(size, 511).is_none());
    assert!(layout(UVec2::ZERO, 512).is_none());
    let mut data = vec![255; 512];
    for (start, values) in [(0, [0.0, 0.5, 1.0]), (8, [1.0, 0.0, 0.0]), (256, [2.0, -0.5, 0.0]), (264, [0.0, 1.0, 0.0])] {
        for (index, value) in values.into_iter().enumerate() {
            let at = start + index * 2;
            data[at..at + 2].copy_from_slice(&f16::from_f32(value).to_le_bytes());
        }
    }
    assert!(world_rgb(&data[..511], rows, size, NEUTRAL).is_none());
    let image = world_rgb(&data, rows, size, NEUTRAL).unwrap();
    assert_eq!(image.as_raw(), &[0, 188, 255, 255, 0, 0, 255, 0, 0, 0, 255, 0]);
    assert_eq!(display_byte(0.0, [1.0, 0.5, 1.0]), 64);
    assert_eq!(display_byte(0.5, [0.5, 0.5, 2.0]), 219);
}

#[test]
fn the_writer_owns_the_screen_pixels_and_saves_an_opaque_png() {
    AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    let path = std::env::temp_dir().join(format!("p2-window-{}-{}.png", std::process::id(), chrono::Utc::now().timestamp_micros()));
    let file = ScreenshotFile::new(path.clone());
    let image = Image::new(
        Extent3d { width: 2, height: 1, depth_or_array_layers: 1 }, TextureDimension::D2,
        vec![30, 20, 10, 0, 60, 50, 40, 100], TextureFormat::Bgra8UnormSrgb, Default::default(),
    );
    let mut event = ScreenshotCaptured { image, entity: Entity::PLACEHOLDER };
    let writer = file.write_window(&mut event);
    assert_ne!(event.image.width(), 2);
    bevy::tasks::block_on(writer);
    let rgb = image::open(&path).unwrap().into_rgb8();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(rgb.dimensions(), (2, 1));
    assert_eq!(rgb.as_raw(), &[10, 20, 30, 40, 50, 60]);
}
