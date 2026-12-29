use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use bevy::app::{App, Plugin, PostUpdate};
use bevy::camera::CameraUpdateSystems;
use bevy::color::Srgba;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::prelude::{Commands, Component, Entity, Local, MessageReader, On, Query, Res, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::math::UVec2;
use bevy::render::RenderApp;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::{BufferDescriptor, BufferUsages, TextureFormat, TextureUsages};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::tasks::{AsyncComputeTaskPool, Task};
use half::f16;
use image::RgbImage;
use p2_host::settings::{ModernLevel, Settings};

use super::ScreenshotRequest;
use crate::FrameSteps;
use crate::post::gamma::display_ramp;
use crate::post::resolution::ScaledScene;

const MAX_IN_FLIGHT: usize = 2;
const STALE_REQUEST: Duration = Duration::from_secs(30);
const HDR_BYTES: usize = 8;

pub(super) struct CapturePlugin;

impl Plugin for CapturePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, take_screenshot.after(CameraUpdateSystems));
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        app.add_plugins(ExtractComponentPlugin::<WorldPhoto>::default());
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(Core3d, capture_world_photo.after(Core3dSystems::PostProcess).before(FrameSteps::CarriedSlots));
        }
    }
}

#[derive(Clone)]
pub struct ScreenshotFile {
    path: Arc<PathBuf>,
    requested: Instant,
}

impl ScreenshotFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path: Arc::new(path), requested: Instant::now() }
    }

    // Both callers own the screenshot and install one consumer, so the pixels move instead of cloning.
    pub fn write_window(&self, event: &mut ScreenshotCaptured) -> Task<()> {
        let image = std::mem::take(&mut event.image);
        let file = self.clone();
        let ready = Instant::now();
        AsyncComputeTaskPool::get().spawn(async move {
            match window_rgb(image) {
                Ok(rgb) => file.save(&rgb, ready),
                Err(error) => bevy::log::error!("Converting {} failed: {error}", file.path.display()),
            }
        })
    }

    fn save(&self, rgb: &RgbImage, ready: Instant) {
        let path = self.path.as_path();
        let create = path.parent().map_or(Ok(()), std::fs::create_dir_all);
        if let Err(error) = create.map_err(image::ImageError::IoError).and_then(|()| rgb.save(path)) {
            bevy::log::error!("Saving {} failed: {error}", path.display());
            return;
        }
        bevy::log::info!("Screenshot saved to {} ({}x{}, request to pixels {:.2} ms, worker {:.2} ms)",
            path.display(), rgb.width(), rgb.height(), ready.duration_since(self.requested).as_secs_f64() * 1000.0, ready.elapsed().as_secs_f64() * 1000.0);
    }
}

fn window_rgb(image: Image) -> Result<RgbImage, String> {
    let image = image.try_into_dynamic().map_err(|error| error.to_string())?;
    if image.as_rgba32f().is_some() || image.as_rgb32f().is_some() {
        let rgb = image.into_rgb32f();
        return Ok(RgbImage::from_fn(rgb.width(), rgb.height(), |x, y| {
            image::Rgb(rgb.get_pixel(x, y).0.map(|value| display_byte(value, [0.5, 0.5, 1.0])))
        }));
    }
    Ok(image.into_rgb8())
}

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
struct WorldPhoto {
    file: ScreenshotFile,
    ramp: [f32; 3],
}

fn take_screenshot(
    mut commands: Commands,
    mut requests: MessageReader<ScreenshotRequest>,
    mut pending: Local<Vec<(Instant, Weak<PathBuf>)>>,
    settings: Option<Res<Settings>>,
    scenes: Query<(Entity, &ScaledScene)>,
    previous: Query<Entity, With<WorldPhoto>>,
    device: Option<Res<RenderDevice>>,
) {
    for entity in &previous {
        commands.entity(entity).remove::<WorldPhoto>();
    }
    if requests.read().count() == 0 {
        return;
    }
    pending.retain(|(when, file)| file.strong_count() > 0 && when.elapsed() < STALE_REQUEST);
    if pending.len() >= MAX_IN_FLIGHT {
        bevy::log::warn!("Screenshot skipped while the previous two pictures are still saving");
        return;
    }
    let Some(folder) = p2_host::game_dir::game_folder().map(|folder| folder.join("Screenshots")) else { return };
    let name = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S_%3f.png").to_string();
    let file = ScreenshotFile::new(folder.join(name));
    pending.push((file.requested, Arc::downgrade(&file.path)));
    if let Some(settings) = settings.as_deref()
        && let Ok((entity, scene)) = scenes.single()
        && wants_world(settings, *scene, device.map_or(0, |d| d.limits().max_buffer_size))
    {
        commands.entity(entity).insert(WorldPhoto { file, ramp: display_ramp(settings) });
        return;
    }
    commands.spawn(Screenshot::primary_window()).observe(move |mut event: On<ScreenshotCaptured>| {
        file.write_window(&mut event).detach();
    });
}

fn wants_world(settings: &Settings, scene: ScaledScene, max_buffer: u64) -> bool {
    settings.photo_active() && settings.modern_level(ModernLevel::PhotoFullSize) > 0 && scene.supersampled() && layout(scene.size, max_buffer).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rows {
    stride: u32,
    bytes: u64,
}

fn layout(size: UVec2, limit: u64) -> Option<Rows> {
    if size.min_element() == 0 {
        return None;
    }
    let width = usize::try_from(size.x).ok()?.checked_mul(HDR_BYTES)?;
    let stride = u32::try_from(RenderDevice::align_copy_bytes_per_row(width)).ok()?;
    let bytes = u64::from(stride) * u64::from(size.y);
    (bytes <= limit).then_some(Rows { stride, bytes })
}

fn capture_world_photo(view: ViewQuery<(&ViewTarget, &WorldPhoto, &ScaledScene)>, mut ctx: RenderContext) {
    let (target, photo, scene) = view.into_inner();
    let texture = target.main_texture();
    let size = UVec2::new(texture.width(), texture.height());
    if size != scene.size || texture.format() != TextureFormat::Rgba16Float || !texture.usage().contains(TextureUsages::COPY_SRC) {
        bevy::log::warn!("Cannot capture the full-size photo from the current world target");
        return;
    }
    let device = ctx.render_device();
    let Some(rows) = layout(size, device.limits().max_buffer_size) else { return };
    let buffer = device.create_buffer(&BufferDescriptor {
        label: Some("photo readback"), size: rows.bytes, usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ, mapped_at_creation: false,
    });
    let encoder = ctx.command_encoder();
    encoder.copy_texture_to_buffer(texture.as_image_copy(), wgpu::TexelCopyBufferInfo {
        buffer: &buffer,
        layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(rows.stride), rows_per_image: None },
    }, texture.size());
    let photo = photo.clone();
    let mapped = buffer.clone();
    // This callback runs on the thread advancing the GPU, so it must not convert or encode.
    encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Read, .., move |result| {
        if let Err(error) = result {
            bevy::log::error!("Photo readback failed: {error}");
            return;
        }
        let ready = Instant::now();
        AsyncComputeTaskPool::get().spawn(async move {
            let Ok(data) = mapped.slice(..).get_mapped_range() else {
                bevy::log::error!("Photo readback has no mapped pixels");
                return;
            };
            let rgb = world_rgb(&data, rows, size, photo.ramp);
            drop(data);
            mapped.unmap();
            if let Some(rgb) = rgb {
                photo.file.save(&rgb, ready);
            } else {
                bevy::log::error!("Photo readback did not match the requested size");
            }
        }).detach();
    });
}

// Must match the display ramp in gamma.wgsl, stopping before its conversion back to linear.
fn display_byte(value: f32, [brightness, contrast, gamma]: [f32; 3]) -> u8 {
    let shown = Srgba::gamma_function_inverse(value.clamp(0.0, 1.0));
    let ramped = shown.powf(gamma.max(0.01).recip()) * (contrast + 0.5) + (brightness - 0.5) * 0.5 - contrast * 0.5 + 0.25;
    (ramped.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn world_rgb(data: &[u8], rows: Rows, size: UVec2, ramp: [f32; 3]) -> Option<RgbImage> {
    if layout(size, data.len() as u64)? != rows {
        return None;
    }
    let table: Vec<_> = (0..=u16::MAX).map(|bits| display_byte(f16::from_bits(bits).to_f32(), ramp)).collect();
    let width = size.x as usize * HDR_BYTES;
    let mut pixels = Vec::with_capacity(size.x as usize * size.y as usize * 3);
    for row in data.chunks_exact(rows.stride as usize).take(size.y as usize) {
        for pixel in row[..width].as_chunks::<HDR_BYTES>().0 {
            let byte = |at: usize| table[usize::from(u16::from_le_bytes([pixel[at], pixel[at + 1]]))];
            pixels.extend_from_slice(&[byte(0), byte(2), byte(4)]);
        }
    }
    RgbImage::from_raw(size.x, size.y, pixels)
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/post/photo/capture.rs"]
mod tests;
