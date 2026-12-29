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
    writes: CacheWrites,
}

#[derive(Default)]
struct CacheWrites {
    dirty: bool,
    known: usize,
    attempted: Option<Instant>,
    worker: Option<std::thread::JoinHandle<io::Result<()>>>,
}

impl CacheWrites {
    fn finish(&mut self) {
        if let Some(worker) = self.worker.take()
            && let Err(error) = worker.join().unwrap_or_else(|_| Err(io::Error::other("cache writer panicked")))
        {
            bevy::log::warn!("pipeline cache: {error}");
            self.dirty = true;
        }
    }

    fn due(&mut self, now: Instant, count: usize, compiling: bool) -> bool {
        if self.worker.as_ref().is_some_and(std::thread::JoinHandle::is_finished) {
            self.finish();
        }
        // A pipeline can finish between two polls, including within a single frame.
        self.dirty |= compiling || self.known != count;
        self.known = count;
        if !self.dirty || compiling || self.worker.is_some() || self.attempted.is_some_and(|at| now.duration_since(at) < SAVE_GAP) {
            return false;
        }
        self.attempted = Some(now);
        true
    }
}

impl Drop for DriverCache {
    fn drop(&mut self) {
        self.writes.finish();
        if self.writes.dirty && let Err(error) = store_driver_bytes(&self.cache, &self.path) {
            bevy::log::warn!("pipeline cache: {error}");
        }
    }
}

pub(crate) struct DriverCachePlugin;

impl Plugin for DriverCachePlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app.add_systems(RenderStartup, open_driver_cache).add_systems(Render, save_driver_cache.in_set(RenderSystems::Cleanup).after(super::compiling::count_compiling));
    }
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
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            bevy::log::warn!("pipeline cache: read failed: {error}");
            Vec::new()
        }
    };
    let descriptor = wgpu::PipelineCacheDescriptor { label: Some("driver pipeline cache"), data: unsealed(&bytes), fallback: true };
    if let Some(data) = descriptor.data {
        bevy::log::info!("pipeline cache: submitting {} KiB to the driver", data.len() / 1024);
    } else if !bytes.is_empty() {
        bevy::log::warn!("pipeline cache: ignoring incomplete or damaged data");
    }
    // SAFETY: only bytes `get_data` wrote for this adapter's key, checksum intact; wgpu also checks the header.
    let cache = unsafe { device.wgpu_device().create_pipeline_cache(&descriptor) };
    pipelines.set_driver_cache(cache.clone());
    commands.insert_resource(DriverCache { cache, path, writes: CacheWrites::default() });
}

fn save_driver_cache(compiling: Res<CompilingPipelines>, pipelines: Res<PipelineCache>, driver: Option<ResMut<DriverCache>>) {
    let Some(mut driver) = driver else { return };
    if !driver.writes.due(Instant::now(), pipelines.pipelines().count(), compiling.count() > 0) {
        return;
    }
    let (cache, path) = (driver.cache.clone(), driver.path.clone());
    match std::thread::Builder::new().name("pipeline cache save".into()).spawn(move || store_driver_bytes(&cache, &path)) {
        Ok(worker) => {
            driver.writes.dirty = false;
            driver.writes.worker = Some(worker);
        }
        Err(error) => bevy::log::warn!("pipeline cache: could not start writer: {error}"),
    }
}

fn store_driver_bytes(cache: &wgpu::PipelineCache, path: &Path) -> io::Result<()> {
    let data = cache.get_data().ok_or_else(|| io::Error::other("no driver cache data available"))?;
    write_cache_file(path, &data)?;
    bevy::log::info!("pipeline cache: saved {} KiB", data.len() / 1024);
    Ok(())
}

fn write_cache_file(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let partial = path.with_extension(format!("{}.partial", std::process::id()));
    {
        let mut file = std::fs::File::create(&partial)?;
        file.write_all(MAGIC)?;
        file.write_all(&checksum(data).to_le_bytes())?;
        file.write_all(data)?;
    }
    std::fs::rename(partial, path)
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/gpu/driver_cache.rs"]
mod tests;

#[cfg(test)]
include!("../../../p2-tests/unit/p2-render/gpu/driver_cache/support.rs");
