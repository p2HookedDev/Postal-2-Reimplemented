#![allow(dead_code, reason = "each test binary uses a part of this module")]

use bevy::app::PluginGroup;
use std::path::PathBuf;
use std::time::Duration;

use bevy::app::App;
use bevy::asset::{AssetApp, AssetPlugin};
use bevy::audio::AudioSource;
use bevy::camera::visibility::Visibility;
use bevy::image::Image;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::StandardMaterial;
use bevy::time::TimeUpdateStrategy;
use bevy::MinimalPlugins;
use p2_bevy_host::animation::AnimationPlugin;
use p2_render::P2RenderPlugins;
use p2_bevy_host::play::PlayPlugin;

#[path = "../../p2-render/common/mod.rs"]
mod renderer;
#[allow(unused_imports, reason = "each test binary uses a part of this module")]
pub(crate) use renderer::{CapturedFrame, compiling, headless_renderer, offscreen_renderer, quad};

pub(crate) fn game_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("P2_GAME_DIR").map(PathBuf::from);
    if dir.is_none() {
        eprintln!("P2_GAME_DIR unset, skipping");
    }
    dir
}

pub(crate) fn played_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), bevy::transform::TransformPlugin, PlayPlugin, AnimationPlugin, p2_bevy_host::FrameOrderPlugin, p2_bevy_host::map::MapPresentPlugin))
        .add_plugins(P2RenderPlugins.build().disable::<p2_render::post::gamma::GammaPlugin>().disable::<p2_render::modern::ModernGraphicsPlugin>())
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<StandardMaterial>()
        .init_asset::<SkinnedMeshInverseBindposes>()
        .init_asset::<AudioSource>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 60.0)))
        .register_required_components::<Mesh3d, Visibility>();
    app
}

