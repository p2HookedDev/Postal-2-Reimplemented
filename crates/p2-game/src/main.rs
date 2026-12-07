#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod input;
mod launcher;
mod schedules;
mod window;

use bevy::DefaultPlugins;
use bevy::audio::{AudioPlugin, GlobalVolume, Volume};
use bevy::app::{App, PluginGroup};
use bevy::mesh::MeshPlugin;
use bevy::render::RenderPlugin;
use bevy::render::settings::{Backends, InstanceFlags, WgpuFeatures, WgpuSettings};
use bevy::window::WindowPlugin;
use bevy::winit::WinitPlugin;
use bevy_egui::EguiPlugin;
use p2_bevy_host::P2EnginePlugins;
use p2_bevy_host::diagnostics::{P2DiagnosticsPlugins, log_plugin, start_diagnostics};
use p2_bevy_host::map::MapLoadPlugin;
use p2_render::gpu::mesh_index::MeshIndexPlugin;
// Links our crates from their DLLs instead of into the exe.
use p2_dylib_engine as _;

fn main() {
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    start_diagnostics(&format!("Postal2Reimplemented {}, commit {}, {build} build", env!("CARGO_PKG_VERSION"), env!("P2_COMMIT")));
    p2_bevy_host::play::init_script_stacks();
    let mut wgpu = WgpuSettings { backends: Some(Backends::VULKAN), disabled_features: Some(WgpuFeatures::PIPELINE_STATISTICS_QUERY), ..Default::default() };
    wgpu.instance_flags.remove(InstanceFlags::VALIDATION_INDIRECT_CALL);
    App::new()
        .add_plugins((
            DefaultPlugins
                .set(RenderPlugin { render_creation: wgpu.into(), ..Default::default() })
                .set(WindowPlugin { primary_window: Some(window::primary_window()), ..Default::default() })
                .set(WinitPlugin { run_on_any_thread: true })
                .set(if window::sound_on() { AudioPlugin::default() } else { AudioPlugin { global_volume: GlobalVolume::new(Volume::SILENT), ..Default::default() } })
                .set(log_plugin())
                .add_after::<MeshPlugin>(MeshIndexPlugin)
                .disable::<MeshPlugin>(),
            EguiPlugin::default(),
            P2EnginePlugins,
            P2DiagnosticsPlugins,
            launcher::LauncherPlugin,
            MapLoadPlugin,
            window::GameWindowPlugin,
            input::PlayerInputPlugin,
            schedules::SingleThreadedSchedulesPlugin,
        ))
        .run();
}
