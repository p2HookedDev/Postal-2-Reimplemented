#![allow(dead_code, reason = "each test binary uses a part of this module")]

use std::sync::Arc;

use bevy::DefaultPlugins;
use bevy::app::{App, PluginGroup};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::color::{Color, LinearRgba};
use bevy::ecs::bundle::Bundle;
use bevy::light::{CascadeShadowConfig, DirectionalLight};
use bevy::math::Vec3;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::prelude::Transform;
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::window::{ExitCondition, WindowPlugin};
use bevy::winit::WinitPlugin;
use p2_collision::MeshSet;
use p2_render::modern::SUN_OVERLAP;
use p2_render::world::components::SunCasts;
use p2_render::world::level_collision::{LevelCollision, StaticCollision};
use p2_render::world::view::{MOVER_LAYER, SUN_VIEW_LAYER, SunShadow};

pub(crate) fn quad(half: f32, z: f32, color: [f32; 4]) -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    let corners = [[-half, -half, z], [half, -half, z], [half, half, z], [-half, half, z]];
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, corners.to_vec());
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.5, 0.5]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.5, 0.5]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![color; 4]);
    mesh.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
    mesh
}

pub(crate) fn compiling(app: &App) -> bool {
    app.get_sub_app(bevy::render::RenderApp).is_some_and(|render| render.world().resource::<bevy::render::render_resource::PipelineCache>().waiting_pipelines().next().is_some())
}

#[allow(dead_code, reason = "not every test file names its stuck pipelines")]
pub(super) fn stuck_pipelines(app: &App) -> String {
    use bevy::render::render_resource::{CachedPipelineState, PipelineCache};
    let Some(render) = app.get_sub_app(bevy::render::RenderApp) else { return String::new() };
    let cache = render.world().resource::<PipelineCache>();
    cache.pipelines().filter(|pipeline| !matches!(pipeline.state, CachedPipelineState::Ok(_))).map(|pipeline| format!("{:?}", pipeline.state)).collect::<Vec<_>>().join(" | ")
}

pub(crate) fn headless_renderer(app: &mut App) {
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin { primary_window: None, exit_condition: ExitCondition::DontExit, ..Default::default() })
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    );
}

/// Frames after a scene first draws that cover the lamp bake and the atlas's first draws.
pub(crate) const POOL_FRAMES: u32 = 120;

/// The modern sun as the game spawns it; the shadow atlas serves it once a world camera with prepasses looks.
pub(crate) fn pool_sun(color: LinearRgba, toward: Vec3) -> impl Bundle {
    let up = if toward.normalize_or_zero().y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    (
        SunShadow,
        SunCasts(true),
        DirectionalLight { color: Color::LinearRgba(color), illuminance: 1.0, shadow_maps_enabled: false, affects_lightmapped_mesh_diffuse: false, ..DirectionalLight::default() },
        CascadeShadowConfig { overlap_proportion: SUN_OVERLAP, ..CascadeShadowConfig::default() },
        Transform::IDENTITY.looking_to(toward, up),
        RenderLayers::from_layers(&[SUN_VIEW_LAYER, MOVER_LAYER]),
    )
}

pub(crate) fn level_casting(casters: &[[[f32; 3]; 3]]) -> LevelCollision {
    LevelCollision(Some(Arc::new(StaticCollision {
        model: p2_assets::Model::default(),
        terrains: Vec::new(),
        meshes: Vec::new(),
        mesh_set: MeshSet::default(),
        solid_meshes: Vec::new(),
        solid_set: MeshSet::default(),
        lamp_casters: casters.iter().map(|triangle| triangle.map(p2_bevy_assets::from_bevy)).collect(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    })))
}

pub(crate) fn roof(half: f32, height: f32) -> [[[f32; 3]; 3]; 2] {
    let corner = |x: f32, z: f32| [x * half, height, z * half];
    [[corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0)], [corner(-1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]]
}

pub(crate) fn update_and_wait(app: &mut App) {
    app.update();
    let device = app.sub_app(bevy::render::RenderApp).world().resource::<bevy::render::renderer::RenderDevice>();
    device.poll(bevy::render::render_resource::PollType::wait_indefinitely()).expect("the GPU finishes the frame");
}
