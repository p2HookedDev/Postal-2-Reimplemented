use bevy::app::{App, Plugin, Startup, Update};
use bevy::asset::{Asset, Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::camera::{Camera, Camera2d, Camera3d, ClearColorConfig, ImageRenderTarget, RenderTarget};
use bevy::color::Color;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::Core3d;
use bevy::core_pipeline::upscaling::upscaling;
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Local, Or, Query, Res, ResMut, Resource, Single, SystemSet, With, Without};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::math::Vec4;
use bevy::shape::Rectangle;
use bevy::mesh::{Mesh, Mesh2d};
use bevy::reflect::TypePath;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::{
    AsBindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId, CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d, FragmentState,
    Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, ShaderStages, ShaderType, SpecializedRenderPipeline,
    SpecializedRenderPipelines, TextureFormat, TextureSampleType, TextureUsages, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::{Shader, ShaderRef};
use bevy::sprite_render::{Material2d, Material2dPlugin, MeshMaterial2d};
use bevy::window::{PrimaryWindow, Window};
use bevy_egui::render::egui_pass;

use p2_host::settings::{BRIGHTNESS, CONTRAST, GAMMA, Settings};
use crate::world::components::CanvasLayer;
use crate::post::tone::TonePlugin;
use crate::world::view::HudCamera;
use crate::gpu::screen_pass::{PassUniformOffset, PassUniforms, ViewBindGroups, follow_view_pass, prepare_pass_uniforms};
use crate::gpu::shaders::{add_shaders};

const GAMMA_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle("gamma.wgsl");
const GAMMA_LAYER: usize = 3;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum GammaSystems {
    Apply,
}

pub struct GammaPlugin;

impl Plugin for GammaPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, ["gamma.wgsl"]);
        app.add_plugins((
            Material2dPlugin::<GammaMaterial>::default(),
            TonePlugin,
            ExtractComponentPlugin::<HudRamp>::default(),
        ))
        .add_systems(Startup, setup)
        .add_systems(Update, apply.in_set(GammaSystems::Apply));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_gpu_resource::<PassUniforms<HudRamp>>()
            .init_gpu_resource::<SpecializedRenderPipelines<HudRampPipeline>>()
            .add_systems(RenderStartup, init_hud_ramp_pipeline)
            .add_systems(Render, prepare_hud_ramp_pipelines.in_set(RenderSystems::Prepare))
            .add_systems(Render, prepare_pass_uniforms::<HudRamp>.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, draw_hud_ramp.after(egui_pass).before(upscaling));
    }
}


#[derive(Component, ShaderType, Debug, Clone, Copy, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, HudRampPipelineId, PassUniformOffset<Self>))]
struct HudRamp {
    ramp: Vec4,
}

#[derive(Resource)]
struct HudRampPipeline {
    layout: BindGroupLayoutDescriptor,
    fullscreen: FullscreenShader,
}

#[derive(Component)]
struct HudRampPipelineId(CachedRenderPipelineId);

fn init_hud_ramp_pipeline(mut commands: Commands, fullscreen: Res<FullscreenShader>) {
    let layout = BindGroupLayoutDescriptor::new(
        "hud_ramp",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (binding_types::texture_2d(TextureSampleType::Float { filterable: false }), binding_types::uniform_buffer::<HudRamp>(true)),
        ),
    );
    commands.insert_resource(HudRampPipeline { layout, fullscreen: fullscreen.clone() });
}

impl SpecializedRenderPipeline for HudRampPipeline {
    type Key = TextureFormat;

    fn specialize(&self, format: TextureFormat) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("hud_ramp".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: GAMMA_SHADER,
                entry_point: Some("hud_fragment".into()),
                targets: vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })],
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

fn prepare_hud_ramp_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<HudRampPipeline>>,
    pipeline: Res<HudRampPipeline>,
    views: Query<(Entity, &ExtractedView), With<HudRamp>>,
) {
    for (entity, view) in &views {
        let id = pipelines.specialize(&pipeline_cache, &pipeline, view.target_format);
        commands.entity(entity).insert(HudRampPipelineId(id));
    }
}

fn draw_hud_ramp(
    view: ViewQuery<(&ViewTarget, &HudRampPipelineId, &PassUniformOffset<HudRamp>)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<HudRampPipeline>,
    buffer: Res<PassUniforms<HudRamp>>,
    mut groups: Local<ViewBindGroups<(TextureViewId, BufferId)>>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, id, offset) = view.into_inner();
    let (Some(render_pipeline), Some(uniform), Some(uniforms)) =
        (pipeline_cache.get_render_pipeline(id.0), buffer.0.binding(), buffer.0.buffer().map(|uniforms| uniforms.id()))
    else {
        return;
    };
    let post = target.post_process_write();
    let bind_group = groups.get_or_make(entity, (post.source.id(), uniforms), || {
        ctx.render_device().create_bind_group("hud_ramp", &pipeline_cache.get_bind_group_layout(&pipeline.layout), &BindGroupEntries::sequential((post.source, uniform)))
    });
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "hud_ramp");
    {
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("hud_ramp"),
            color_attachments: &[Some(RenderPassColorAttachment { view: post.destination, depth_slice: None, resolve_target: None, ops: Operations::default() })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_render_pipeline(render_pipeline);
        pass.set_bind_group(0, bind_group, &[offset.0]);
        pass.draw(0..3, 0..1);
    }
    span.end(ctx.command_encoder());
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
struct GammaMaterial {
    #[uniform(0)]
    ramp: Vec4,
    #[texture(1)]
    #[sampler(2)]
    scene: Handle<Image>,
}

impl Material2d for GammaMaterial {
    fn vertex_shader() -> ShaderRef {
        ShaderRef::Handle(GAMMA_SHADER)
    }

    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(GAMMA_SHADER)
    }
}

#[derive(Resource)]
struct Gamma {
    image: Handle<Image>,
    material: Handle<GammaMaterial>,
    camera: Entity,
    ramp: Option<[f32; 3]>,
}

fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>, mut materials: ResMut<Assets<GammaMaterial>>, mut meshes: ResMut<Assets<Mesh>>) {
    let mut image = Image::new_target_texture(1, 1, TextureFormat::Rgba8UnormSrgb, None);
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let image = images.add(image);
    let material = materials.add(GammaMaterial { ramp: Vec4::new(0.5, 0.5, 1.0, 0.0), scene: image.clone() });
    let layers = RenderLayers::layer(GAMMA_LAYER);
    commands.spawn((Mesh2d(meshes.add(Rectangle::new(2.0, 2.0))), MeshMaterial2d(material.clone()), layers.clone(), NoFrustumCulling));
    let camera = commands
        .spawn((Camera2d, layers, bevy::render::view::Msaa::Off, Camera { is_active: false, order: 9, clear_color: ClearColorConfig::Custom(Color::BLACK), ..Default::default() }))
        .id();
    commands.insert_resource(Gamma { image, material, camera, ramp: None });
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn apply(
    mut commands: Commands,
    settings: Res<Settings>,
    mut gamma: ResMut<Gamma>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<GammaMaterial>>,
    mut cameras: Query<&mut RenderTarget, (Or<(With<Camera3d>, With<CanvasLayer>)>, Without<HudCamera>)>,
    mut ramp_camera: Query<&mut Camera>,
    hud: Query<(Entity, Option<&HudRamp>), With<HudCamera>>,
) {
    let last = gamma.ramp;
    let [b, c, g] = match last {
        Some(ramp) if !settings.is_changed() => ramp,
        _ => {
            let ramp = [(BRIGHTNESS, 0.5), (CONTRAST, 0.5), (GAMMA, 1.0)].map(|(query, default)| settings.number(query, default));
            gamma.ramp = Some(ramp);
            ramp
        }
    };
    let g = g.max(0.01);
    let active = (b, c, g) != (0.5, 0.5, 1.0);
    let ramp = Vec4::new(b, c, g, 0.0);
    // A HUD camera ramps the finished frame; only without one does the world draw into the ramp image.
    let retarget = active && hud.is_empty();
    if retarget {
        let size = Extent3d { width: window.physical_width().max(1), height: window.physical_height().max(1), depth_or_array_layers: 1 };
        if images.get(&gamma.image).is_some_and(|image| image.texture_descriptor.size != size)
            && let Some(mut image) = images.get_mut(&gamma.image)
        {
            image.resize(size);
        }
        if materials.get(&gamma.material).is_some_and(|material| material.ramp != ramp)
            && let Some(mut material) = materials.get_mut(&gamma.material)
        {
            material.ramp = ramp;
        }
    }
    let scale_factor = window.scale_factor();
    let wanted = retarget.then_some(&gamma.image);
    for mut target in &mut cameras {
        let current = match &*target {
            RenderTarget::Image(image) if image.handle == gamma.image => Some((&image.handle, image.scale_factor)),
            // A camera drawing into its own image, such as a warp portal's, keeps it.
            RenderTarget::Image(_) => continue,
            _ => None,
        };
        if current != wanted.map(|handle| (handle, scale_factor)) {
            *target = wanted.map_or_else(RenderTarget::default, |handle| RenderTarget::Image(ImageRenderTarget { handle: handle.clone(), scale_factor }));
        }
    }
    if let Ok(mut camera) = ramp_camera.get_mut(gamma.camera)
        && camera.is_active != retarget
    {
        camera.is_active = retarget;
    }
    for (entity, shown) in &hud {
        follow_view_pass(commands.entity(entity), shown, active.then_some(HudRamp { ramp }));
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::ecs::world::World;

    use super::*;
    use crate::world::components::SceneView;
    use p2_host::settings::MODERN_GRAPHICS;

    struct Wired {
        world: World,
        ramped: Handle<Image>,
        portal: Handle<Image>,
        ramp_camera: Entity,
        cameras: [Entity; 3],
    }

    fn wired(modern: &str, brightness: &str) -> Wired {
        let mut world = World::new();
        world.insert_resource(Settings::read(|query| match query {
            MODERN_GRAPHICS => modern.to_owned(),
            BRIGHTNESS => brightness.to_owned(),
            _ => String::new(),
        }));
        let mut images = Assets::<Image>::default();
        let ramped = images.add(Image::new_target_texture(1, 1, TextureFormat::Rgba8UnormSrgb, None));
        let portal = images.add(Image::new_target_texture(1, 1, TextureFormat::Rgba8UnormSrgb, None));
        let mut materials = Assets::<GammaMaterial>::default();
        let material = materials.add(GammaMaterial { ramp: Vec4::new(0.5, 0.5, 1.0, 0.0), scene: ramped.clone() });
        world.insert_resource(images);
        world.insert_resource(materials);
        let ramp_camera = world.spawn((Camera2d, Camera { is_active: false, ..Default::default() })).id();
        world.insert_resource(Gamma { image: ramped.clone(), material, camera: ramp_camera, ramp: None });
        world.spawn((Window::default(), PrimaryWindow));
        let portal_target = RenderTarget::Image(ImageRenderTarget { handle: portal.clone(), scale_factor: 1.0 });
        let cameras = [
            world.spawn((Camera3d::default(), SceneView::default())).id(),
            world.spawn((Camera3d::default(), CanvasLayer(0))).id(),
            world.spawn((Camera3d::default(), portal_target)).id(),
        ];
        Wired { world, ramped, portal, ramp_camera, cameras }
    }

    impl Wired {
        fn apply(&mut self) -> ([Option<Handle<Image>>; 3], bool) {
            self.world.run_system_once(apply).expect("runs");
            let targets = self.cameras.map(|camera| match self.world.get::<RenderTarget>(camera) {
                Some(RenderTarget::Image(image)) => Some(image.handle.clone()),
                _ => None,
            });
            (targets, self.world.get::<Camera>(self.ramp_camera).is_some_and(|camera| camera.is_active))
        }
    }

    #[test]
    fn the_hud_camera_ramps_the_finished_frame_so_no_camera_is_retargeted() {
        for modern in ["False", "True"] {
            for (brightness, ramp) in [("", None), ("0.7", Some(HudRamp { ramp: Vec4::new(0.7, 0.5, 1.0, 0.0) }))] {
                let mut wired = wired(modern, brightness);
                let hud = wired.world.spawn((Camera3d::default(), HudCamera)).id();
                let (targets, ramp_camera_on) = wired.apply();
                assert_eq!((targets, ramp_camera_on), ([None, None, Some(wired.portal.clone())], false));
                assert_eq!(wired.world.get::<HudRamp>(hud).copied(), ramp);
            }
        }
    }

    #[test]
    fn without_a_hud_camera_the_world_draws_into_the_ramp_image_only_while_it_is_on() {
        let mut off = wired("True", "");
        assert_eq!(off.apply(), ([None, None, Some(off.portal.clone())], false));
        let mut on = wired("True", "0.7");
        let ramped = Some(on.ramped.clone());
        assert_eq!(on.apply(), ([ramped.clone(), ramped, Some(on.portal.clone())], true));
    }

    #[test]
    fn the_world_and_the_hud_take_the_ramp_from_one_function() {
        let module = naga::front::wgsl::parse_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/gamma.wgsl"))).expect("parses");
        let ramp = module.functions.iter().find(|(_, function)| function.name.as_deref() == Some("ramp")).map(|(handle, _)| handle).expect("a ramp function");
        for entry in ["fragment", "hud_fragment"] {
            let point = module.entry_points.iter().find(|point| point.name == entry).expect("an entry point");
            let calls_ramp = point.function.body.iter().any(|statement| matches!(statement, naga::Statement::Call { function, .. } if *function == ramp));
            assert!(calls_ramp, "{entry}");
        }
    }

    #[test]
    fn gamma_shader_is_valid_wgsl() {
        let module = naga::front::wgsl::parse_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/gamma.wgsl"))).expect("parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .expect("validates");
    }
}
