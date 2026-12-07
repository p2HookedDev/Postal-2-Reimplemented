// Adapted from engine/nvforever/src/gpu_poll.rs, NVForever (GPL-3.0-or-later).
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use bevy::app::{App, Plugin};
use bevy::ecs::prelude::{Commands, Res, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::log::warn;
use bevy::render::render_resource::PollType;
use bevy::render::renderer::RenderDevice;
use bevy::render::{Render, RenderApp, RenderSystems};

const PERIOD: Duration = Duration::from_millis(1);
const THREAD_NAME: &str = "gpu poll";

/// A thread polling the device retires finished submissions off the render thread.
pub(crate) struct DevicePollPlugin;

impl Plugin for DevicePollPlugin {
    fn build(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.add_systems(Render, start_poll.in_set(RenderSystems::Cleanup));
    }
}

/// Joined when the render world drops: a poll still running while the process exits can crash in the driver.
#[derive(Resource)]
struct DevicePoller {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for DevicePoller {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            warn!("{THREAD_NAME}: the thread panicked");
        }
    }
}

fn start_poll(device: Res<RenderDevice>, poller: Option<Res<DevicePoller>>, mut commands: Commands) {
    if poller.is_some() {
        return;
    }
    let device = device.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name(THREAD_NAME.into())
        .spawn(move || {
            while !stopping.load(Ordering::Acquire) {
                std::thread::sleep(PERIOD);
                if let Err(e) = device.poll(PollType::Poll) {
                    warn!("{THREAD_NAME}: stopped, {e}");
                    return;
                }
            }
        })
        .inspect_err(|e| warn!("{THREAD_NAME}: no thread, {e}"))
        .ok();
    commands.insert_resource(DevicePoller { stop, thread });
}
