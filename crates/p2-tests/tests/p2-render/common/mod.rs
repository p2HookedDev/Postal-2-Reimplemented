#![allow(dead_code, reason = "each test binary uses a part of this module")]

use std::sync::{Arc, Once};

use bevy::DefaultPlugins;
use bevy::app::{App, PluginGroup, PluginGroupBuilder};
use bevy::asset::{Assets, RenderAssetUsages};
use bevy::camera::RenderTarget;
use bevy::camera::visibility::RenderLayers;
use bevy::color::{Color, LinearRgba};
use bevy::ecs::bundle::Bundle;
use bevy::ecs::prelude::{On, ResMut, Resource, World};
use bevy::image::Image;
use bevy::light::{CascadeShadowConfig, DirectionalLight};
use bevy::log::LogPlugin;
use bevy::math::Vec3;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::prelude::Transform;
use bevy::render::error_handler::RenderErrorHandler;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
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
    offscreen_renderer(app, |plugins| plugins.disable::<PipelinedRenderingPlugin>());
}

pub(crate) fn offscreen_renderer(app: &mut App, customize: impl FnOnce(PluginGroupBuilder) -> PluginGroupBuilder) {
    static LOG: Once = Once::new();
    LOG.call_once(|| {
        app.add_plugins(LogPlugin::default());
    });
    app.add_plugins(customize(
        DefaultPlugins
            .set(WindowPlugin { primary_window: None, exit_condition: ExitCondition::DontExit, ..Default::default() })
            .disable::<LogPlugin>()
            .disable::<WinitPlugin>(),
    ));
    app.insert_resource(RenderErrorHandler(|error, _, _| panic!("{:?} render error: {}", error.ty, error.description)));
}

pub(crate) const ATLAS_FRAMES: u32 = 120;

#[derive(Resource, Default)]
pub(crate) struct CapturedFrame(Option<Vec<u8>>);

impl CapturedFrame {
    pub(crate) fn target(world: &mut World, side: u32) -> RenderTarget {
        let mut image = Image::new_target_texture(side, side, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(image);
        world.insert_resource(Self::default());
        world.spawn(Readback::texture(target.clone())).observe(|mut event: On<ReadbackComplete>, mut frame: ResMut<Self>| {
            frame.0 = Some(std::mem::take(&mut event.data));
        });
        RenderTarget::Image(target.into())
    }

    pub(crate) fn take(world: &mut World) -> Option<Vec<u8>> {
        world.resource_mut::<Self>().0.take()
    }
}

pub(crate) fn modern_sun(color: LinearRgba, toward: Vec3) -> impl Bundle {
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

pub(crate) fn placed_panels(
    world: &mut World,
    tag: &str,
    corners: [[f32; 3]; 3],
    actors: &[(p2_handoff::ObjectId, p2_math::Vector, f32)],
) -> p2_render::world::level::StaticParts {
    use p2_assets::Model;
    use p2_bevy_assets::{library::Library, unreal_transform};
    use p2_math::{Rotator, Vector};
    use p2_render::effects::animated_images::AnimatedImages;
    use p2_render::lighting::actor_light::LightEnvironment;
    use p2_render::world::level::{MaterialCache, MeshPlacing, PendingAssets, Placement, StaticLevel, static_models};

    let mut package = p2_test_package::PackageBuilder::new("Statics");
    let class = package.class("StaticMesh", None);
    let mesh = package.static_mesh(class, "Panel", corners);
    let system = package.write_to_temp(&format!("{tag}/System")).expect("the package is written");
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").expect("the settings are written");
    let mut library = Library::new(None);
    let (game, id) = library.open(system.parent().expect("a game folder"), "System/Statics.u").expect("the package opens");
    let source = game.clone();
    let (pkg, file) = source.data(id);
    let placings = actors.iter().map(|&(actor, location, scale_x)| {
        let placement = Placement { location, rotation: Rotator::ZERO, scale: Vector::new(scale_x, 1.0, 1.0), pre_pivot: Vector::ZERO };
        let transform = unreal_transform(location, placement.rotation, placement.scale, placement.pre_pivot);
        MeshPlacing { actor, transform, instance: None, placement: Some(placement), floor: None, follow: None, fixed: Some(placement), only_from: None, lod: None, shadow_cast: true }
    }).collect();
    let mut pending = PendingAssets::new(world.resource(), &Assets::default(), &Assets::default());
    let (model, environment) = (Model::default(), LightEnvironment::new(Default::default(), Vec::new(), 1.0));
    let level = StaticLevel { pkg, file, model: &model, environment: &environment, sky_zone: None };
    let (parts, missing, merged) = static_models(game, &mut pending, &MaterialCache::default(), &level, [(((id, mesh), Vec::new()), placings)].into());
    assert_eq!((missing, merged, parts.models.len(), parts.lamp_casters.len()), (0, 1, 1, actors.len()), "expected one batch with a caster per panel");
    pending.insert(&mut world.resource_mut::<Assets<Mesh>>(), &mut Assets::default(), &mut Assets::default(), &mut AnimatedImages::default());
    parts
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
        bsp_opaque: Default::default(),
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
