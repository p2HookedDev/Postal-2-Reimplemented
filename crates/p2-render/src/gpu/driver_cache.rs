use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::app::{App, Plugin};
use bevy::ecs::prelude::{Commands, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::render::render_resource::{PipelineCache, WgpuFeatures};
use bevy::render::renderer::{RenderAdapterInfo, RenderDevice};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

use super::compiling::CompilingPipelines;
use crate::lighting::lamps::bake_cache::checksum;

const MAGIC: &[u8; 4] = b"P2PC";
const SAVE_GAP: Duration = Duration::from_secs(20);

#[derive(Resource)]
struct DriverCache {
    cache: wgpu::PipelineCache,
    path: PathBuf,
    built: bool,
    saved: Option<Instant>,
}

impl Drop for DriverCache {
    fn drop(&mut self) {
        if self.built
            && let Some(data) = self.cache.get_data()
        {
            let _ = write(&self.path, &data);
        }
    }
}

pub(crate) struct DriverCachePlugin;

impl Plugin for DriverCachePlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app.add_systems(RenderStartup, open_driver_cache).add_systems(Render, save_driver_cache.in_set(RenderSystems::Cleanup));
    }
}

fn sealed(data: &[u8]) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.extend(checksum(data).to_le_bytes());
    bytes.extend(data);
    bytes
}

fn unsealed(bytes: &[u8]) -> Option<&[u8]> {
    let (sum, data) = bytes.strip_prefix(MAGIC)?.split_first_chunk::<8>()?;
    (u64::from_le_bytes(*sum) == checksum(data)).then_some(data)
}

#[expect(unsafe_code, reason = "wgpu cannot check the bytes it hands the driver, so creating a pipeline cache from them is unsafe")]
fn open_driver_cache(mut commands: Commands, device: Res<RenderDevice>, adapter: Res<RenderAdapterInfo>, mut pipelines: ResMut<PipelineCache>) {
    if !device.features().contains(WgpuFeatures::PIPELINE_CACHE) {
        return;
    }
    let (Some(key), Some(folder)) = (wgpu::util::pipeline_cache_key(&adapter), p2_host::game_dir::user_data()) else {
        return;
    };
    let path = folder.join("pipeline-cache").join(format!("{key}.bin"));
    let bytes = std::fs::read(&path).unwrap_or_default();
    let descriptor = wgpu::PipelineCacheDescriptor { label: Some("driver pipeline cache"), data: unsealed(&bytes), fallback: true };
    // SAFETY: only bytes `get_data` wrote for this adapter's key, checksum intact; wgpu also checks the header.
    let cache = unsafe { device.wgpu_device().create_pipeline_cache(&descriptor) };
    pipelines.set_driver_cache(cache.clone());
    commands.insert_resource(DriverCache { cache, path, built: false, saved: None });
}

fn save_driver_cache(compiling: Res<CompilingPipelines>, driver: Option<ResMut<DriverCache>>) {
    let Some(mut driver) = driver else {
        return;
    };
    if compiling.count() > 0 {
        driver.built = true;
        return;
    }
    if !driver.built || driver.saved.is_some_and(|saved| saved.elapsed() < SAVE_GAP) {
        return;
    }
    driver.built = false;
    driver.saved = Some(Instant::now());
    let (cache, path) = (driver.cache.clone(), driver.path.clone());
    std::thread::spawn(move || cache.get_data().map(|data| write(&path, &data)));
}

fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let partial = path.with_extension(format!("{}.partial", std::process::id()));
    std::fs::write(&partial, sealed(data))?;
    std::fs::rename(partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_intact_framed_bytes_come_back() {
        let data: Vec<u8> = (0..=255).cycle().take(4000).collect();
        let bytes = sealed(&data);
        assert_eq!(unsealed(&bytes), Some(&data[..]));
        let mut flipped = bytes.clone();
        flipped[bytes.len() / 2] ^= 0x10;
        for damaged in [flipped, bytes[..bytes.len() - 3].to_vec(), bytes[..10].to_vec(), Vec::new(), data] {
            assert_eq!(unsealed(&damaged), None);
        }
    }
}
