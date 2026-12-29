use bevy::app::{App, Plugin, Startup, Update};
use bevy::asset::{Asset, Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::camera::{Camera, Camera2d, Camera3d, ClearColorConfig, ImageRenderTarget, RenderTarget};
use bevy::color::Color;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::blit::BlitPipeline;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Local, Or, Query, Res, ResMut, Resource, Single, SystemSet, With, Without};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::schedule::common_conditions::resource_exists;
use bevy::image::Image;
use bevy::math::Vec4;
use bevy::shape::Rectangle;
use bevy::mesh::{Mesh, Mesh2d, MeshVertexBufferLayoutRef};
use bevy::reflect::TypePath;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::{
    AsBindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId, ColorTargetState, ColorWrites, Extent3d, PipelineCache,
    RenderPipelineDescriptor, ShaderStages, ShaderType, SpecializedMeshPipelineError, SpecializedRenderPipeline, SpecializedRenderPipelines,
    TextureFormat, TextureSampleType, TextureUsages, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::{Shader, ShaderRef};
use bevy::sprite_render::{Material2d, Material2dKey, Material2dPipeline, Material2dPlugin, MeshMaterial2d};
use bevy::window::{PrimaryWindow, Window};
use bevy_egui::render::{EguiPipeline, EguiPipelineKey};

use p2_host::settings::{BRIGHTNESS, CONTRAST, GAMMA, Settings};
use crate::FrameSteps;
use crate::hud::menu_background::full_copy;
use crate::world::components::CanvasLayer;
use crate::post::tone::TonePlugin;
use crate::world::view::{HUD_ORDER, HudCamera, OverlayCamera};
use crate::gpu::screen_pass::{
    PassPipelineId, PassUniformOffset, PassUniforms, ScreenStep, ViewBindGroups, follow_view_pass, screen_pipeline,
};
use crate::gpu::shaders::{add_shaders};
use crate::gpu::screen_pass::add_screen_pass;

const FILE: &str = "gamma.wgsl";
const LABEL: &str = "hud_ramp";
const GAMMA_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const GAMMA_LAYER: usize = 3;
const HUD_FORMATS: [TextureFormat; 2] = [TextureFormat::Rgba8UnormSrgb, TextureFormat::Rgba16Float];

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum GammaSystems {
    Apply,
}

pub struct GammaPlugin;

impl Plugin for GammaPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [FILE]);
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
        add_screen_pass::<HudRamp, HudRampPipeline>(render_app);
        render_app
            .add_systems(RenderStartup, init_hud_ramp_pipeline)
            .add_systems(Core3d, draw_hud_ramp.in_set(FrameSteps::HudRamp));
    }
}


#[derive(Component, ShaderType, Debug, Clone, Copy, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, PassPipelineId<Self>, PassUniformOffset<Self>))]
struct HudRamp {
    ramp: Vec4,
}

#[derive(Resource)]
struct HudRampPipeline {
    layout: BindGroupLayoutDescriptor,
    fullscreen: FullscreenShader,
}

fn init_hud_ramp_pipeline(mut commands: Commands, fullscreen: Res<FullscreenShader>) {
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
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
        screen_pipeline(LABEL, &self.layout, &self.fullscreen, GAMMA_SHADER, Some("hud_fragment"), ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })
    }
}

pub(crate) fn warm_hud_for_switches(app: &mut App) {
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app.add_systems(
        Render,
        (
            warm_egui.run_if(resource_exists::<EguiPipeline>),
            warm_hud_ramp.run_if(resource_exists::<HudRampPipeline>),
            warm_background.run_if(resource_exists::<BlitPipeline>),
        )
            .in_set(RenderSystems::Queue)
            .run_if(hud_first_seen),
    );
}

fn hud_first_seen(device: Res<RenderDevice>, huds: Query<&OverlayCamera, With<ExtractedView>>, mut seen: Local<bool>) -> bool {
    if *seen && !device.is_changed() {
        return false;
    }
    *seen = huds.iter().any(|camera| *camera == OverlayCamera::Hud);
    *seen
}

fn warm_egui(cache: Res<PipelineCache>, egui: Res<EguiPipeline>, mut pipelines: ResMut<SpecializedRenderPipelines<EguiPipeline>>) {
    for target_format in HUD_FORMATS {
        pipelines.specialize(&cache, &egui, EguiPipelineKey { target_format });
    }
}

fn warm_hud_ramp(cache: Res<PipelineCache>, ramp: Res<HudRampPipeline>, mut pipelines: ResMut<SpecializedRenderPipelines<HudRampPipeline>>) {
    for format in HUD_FORMATS {
        pipelines.specialize(&cache, &ramp, format);
    }
}

fn warm_background(cache: Res<PipelineCache>, blit: Res<BlitPipeline>, mut pipelines: ResMut<SpecializedRenderPipelines<BlitPipeline>>) {
    for format in HUD_FORMATS {
        pipelines.specialize(&cache, &blit, full_copy(format));
    }
}

fn draw_hud_ramp(
    view: ViewQuery<(&ViewTarget, &PassPipelineId<HudRamp>, &PassUniformOffset<HudRamp>)>,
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
        ctx.render_device().create_bind_group(LABEL, &pipeline_cache.get_bind_group_layout(&pipeline.layout), &BindGroupEntries::sequential((post.source, uniform)))
    });
    ScreenStep { label: LABEL, pipeline: render_pipeline, bind_group }.draw_into(&mut ctx, &[post.destination], offset.0);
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

    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.entry_point = Some(FRAGMENT_ENTRY.into());
        }
        Ok(())
    }
}

const FRAGMENT_ENTRY: &str = "fragment";

#[derive(Resource)]
struct Gamma {
    image: Handle<Image>,
    material: Handle<GammaMaterial>,
    camera: Entity,
    ramp: Option<[f32; 3]>,
}

pub(super) fn display_ramp(settings: &Settings) -> [f32; 3] {
    [(BRIGHTNESS, 0.5), (CONTRAST, 0.5), (GAMMA, 1.0)].map(|(query, default)| settings.number(query, default))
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
        .spawn((Camera2d, layers, bevy::render::view::Msaa::Off, Camera { is_active: false, order: HUD_ORDER - 1, clear_color: ClearColorConfig::Custom(Color::BLACK), ..Default::default() }))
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
            let ramp = display_ramp(&settings);
            gamma.ramp = Some(ramp);
            ramp
        }
    };
    let g = g.max(0.01);
    let active = (b, c, g) != (0.5, 0.5, 1.0);
    let ramp = Vec4::new(b, c, g, 0.0);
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
#[path = "../../../p2-tests/unit/p2-render/post/gamma.rs"]
mod tests;
