use std::sync::Arc;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{AssetId, Handle};
use bevy::core_pipeline::core_3d::main_opaque_pass_3d;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Has, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::{Image, ToExtents};
use bevy::math::UVec2;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId, ComputePassDescriptor, ComputePipeline,
    PipelineCache, ShaderStages, ShaderType, TextureDescriptor, TextureDimension, TextureFormat, TextureId,
    TextureUsages, TextureView, TextureViewDescriptor, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, GpuImage};
use bevy::render::view::{ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use p2_host::settings::{ModernLevel, Settings};

use super::screen_ao::{StepPipeline, UNFILTERED, shade_ao, written};
use super::shadow_mask::ScreenTexture;
use crate::MainPassExtraSystems;
use crate::gpu::screen_pass::{PassUniforms, PassView, ViewBindGroups, add_view_pass, follow_view_pass, mip_view, modern_level, tag_pass_views};
use crate::gpu::shaders::add_shaders;
use crate::gpu::stage_encoder::{AfterOpaque, BeforeMain, BeforeMainPasses, StageEncoder};
use crate::world::components::SceneView;
use crate::world::view::ShownScene;
use crate::world::world_pass::WorldCamera;

const FILE: &str = "sky_light.wesl";
const SKY_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "sky light";
const ACCUMULATION_LABEL: &str = "sky light accumulation";
const MIPS_LABEL: &str = "sky light mips";
const CAPTURE_SPAN: &str = "sky_light_capture";
const PUBLISH_SPAN: &str = "sky_light_publish";
const FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const GROUP_SIDE: u32 = 8;
const MAP_SIDE: u32 = 32;
const MIP_SIDE: u32 = MAP_SIDE / 2;
const MIPS: u32 = 5;
const DOWN_MIPS: usize = MIPS as usize - 1;
const PUBLISHED_WIDTH: u32 = 353;
const RATE: f32 = 0.1;
const SKY_LEVEL: u8 = 1;

pub(super) struct SkyLightPlugin;

impl Plugin for SkyLightPlugin {
    fn build(&self, app: &mut App) {
        add_shaders(app, [FILE]);
        add_view_pass::<SkyLight>(app);
        app.add_systems(PostUpdate, follow_sky_light_settings.after(tag_pass_views));
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_gpu_resource::<PassUniforms<SkyParams>>()
            .add_systems(RenderStartup, init_sky_pipeline)
            .add_systems(Render, prepare_sky_light.in_set(RenderSystems::PrepareResources))
            .add_systems(
                Core3d,
                (
                    publish_sky.in_set(BeforeMainPasses).after(shade_ao),
                    capture_sky.in_set(Core3dSystems::MainPass).after(main_opaque_pass_3d).before(MainPassExtraSystems::Bounce),
                ),
            );
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, SkyLightView))]
pub(crate) struct SkyLight {
    map: usize,
}

fn follow_sky_light_settings(
    mut commands: Commands,
    settings: Option<Res<Settings>>,
    scene: Option<Res<ShownScene>>,
    views: Query<(Entity, Has<PassView>, Option<&SkyLight>), With<SceneView>>,
) {
    let map = scene.as_deref().and_then(|scene| scene.lighting.as_ref()).map_or(0, |lighting| Arc::as_ptr(lighting).addr());
    let wanted = sky_light_on(modern_level(settings.as_deref(), ModernLevel::Indirect)).then_some(SkyLight { map });
    for (entity, drawn_in, shown) in &views {
        follow_view_pass(commands.entity(entity), shown, wanted.filter(|_| drawn_in));
    }
}

pub(crate) fn sky_light_on(indirect: u8) -> bool {
    indirect >= SKY_LEVEL
}

#[derive(ShaderType)]
struct SkyParams {
    frame_size: UVec2,
    reset: u32,
    rate: f32,
}

#[derive(Component)]
pub(crate) struct SkyLightView {
    accumulations: [CachedTexture; 2],
    mips: CachedTexture,
    last: usize,
    fresh: bool,
    map: usize,
    screen: Option<AssetId<Image>>,
    params: u32,
}

impl SkyLightView {
    fn new(device: &RenderDevice, map: usize, screen: Option<AssetId<Image>>) -> Self {
        let texture = |label: &'static str, side: u32, mips: u32| {
            let texture = device.create_texture(&TextureDescriptor {
                label: Some(label),
                size: UVec2::splat(side).to_extents(),
                mip_level_count: mips,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: FORMAT,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let default_view = texture.create_view(&TextureViewDescriptor::default());
            CachedTexture { texture, default_view }
        };
        Self {
            accumulations: [texture(ACCUMULATION_LABEL, MAP_SIDE, 1), texture(ACCUMULATION_LABEL, MAP_SIDE, 1)],
            mips: texture(MIPS_LABEL, MIP_SIDE, MIPS),
            last: 0,
            fresh: true,
            map,
            screen,
            params: 0,
        }
    }

    fn texture_ids(&self) -> [TextureId; 3] {
        [self.accumulations[0].texture.id(), self.accumulations[1].texture.id(), self.mips.texture.id()]
    }
}

#[derive(Clone, Copy)]
enum Step {
    Capture,
    DownsampleFirst,
    Downsample,
    Publish,
}

impl Step {
    fn entry(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::DownsampleFirst => "downsample_first",
            Self::Downsample => "downsample",
            Self::Publish => "publish",
        }
    }

    fn layout(self) -> BindGroupLayoutDescriptor {
        let stages = ShaderStages::COMPUTE;
        match self {
            Self::Capture => BindGroupLayoutDescriptor::new(
                self.entry(),
                &BindGroupLayoutEntries::with_indices(
                    stages,
                    (
                        (0, binding_types::texture_2d(UNFILTERED)),
                        (1, binding_types::uniform_buffer::<ViewUniform>(true)),
                        (2, binding_types::uniform_buffer::<SkyParams>(true)),
                        (3, binding_types::texture_2d(UNFILTERED)),
                        (4, written(FORMAT)),
                    ),
                ),
            ),
            Self::DownsampleFirst => BindGroupLayoutDescriptor::new(self.entry(), &BindGroupLayoutEntries::with_indices(stages, ((3, binding_types::texture_2d(UNFILTERED)), (6, written(FORMAT))))),
            Self::Downsample => BindGroupLayoutDescriptor::new(self.entry(), &BindGroupLayoutEntries::with_indices(stages, ((5, binding_types::texture_2d(UNFILTERED)), (6, written(FORMAT))))),
            Self::Publish => BindGroupLayoutDescriptor::new(
                self.entry(),
                &BindGroupLayoutEntries::with_indices(stages, ((3, binding_types::texture_2d(UNFILTERED)), (7, binding_types::texture_2d(UNFILTERED)), (8, written(TextureFormat::Rgba32Float)))),
            ),
        }
    }
}

#[derive(Resource)]
pub(super) struct SkyPipeline {
    capture: StepPipeline,
    first: StepPipeline,
    down: StepPipeline,
    publish: StepPipeline,
}

fn init_sky_pipeline(mut commands: Commands, cache: Res<PipelineCache>) {
    let queued = |step: Step| StepPipeline::queue(&cache, SKY_SHADER, step.entry(), step.layout());
    commands.insert_resource(SkyPipeline {
        capture: queued(Step::Capture),
        first: queued(Step::DownsampleFirst),
        down: queued(Step::Downsample),
        publish: queued(Step::Publish),
    });
}

fn prepare_sky_light(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mask: Res<ScreenTexture>,
    mut uniforms: ResMut<PassUniforms<SkyParams>>,
    mut views: Query<(Entity, &ExtractedCamera, &SkyLight, Option<&mut SkyLightView>), With<WorldCamera>>,
) {
    let Some(mut writer) = uniforms.0.get_writer(views.iter().len(), &device, &queue) else { return };
    let screen = mask.image.as_ref().map(Handle::id);
    for (entity, camera, sky, held) in &mut views {
        let mut made = None;
        let held = match held {
            Some(held) => held.into_inner(),
            None => made.insert(SkyLightView::new(&device, sky.map, screen)),
        };
        if (held.map, held.screen) != (sky.map, screen) {
            (held.map, held.screen, held.fresh) = (sky.map, screen, true);
        }
        let frame_size = camera.physical_target_size.unwrap_or_default();
        held.params = writer.write(&SkyParams { frame_size, reset: u32::from(held.fresh), rate: RATE });
        if let Some(made) = made {
            commands.entity(entity).insert(made);
        }
    }
}

pub(super) fn publish_sky(
    view: ViewQuery<&SkyLightView, With<WorldCamera>>,
    cache: Res<PipelineCache>,
    pipeline: Res<SkyPipeline>,
    (mask, images): (Res<ScreenTexture>, Res<RenderAssets<GpuImage>>),
    mut view_groups: Local<ViewBindGroups<(TextureViewId, [TextureId; 3]), [BindGroup; 2]>>,
    mut stage: ResMut<StageEncoder<BeforeMain>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let held = view.into_inner();
    let (Some(publish), Some(screen)) = (cache.get_compute_pipeline(pipeline.publish.id), mask.image.as_ref().and_then(|image| images.get(image))) else {
        return;
    };
    if held.fresh || screen.texture_descriptor.size.width < PUBLISHED_WIDTH {
        return;
    }
    let device = ctx.render_device();
    let groups = view_groups.get_or_make(entity, (screen.texture_view.id(), held.texture_ids()), || {
        let layout = cache.get_bind_group_layout(&pipeline.publish.layout);
        std::array::from_fn(|last| {
            device.create_bind_group(
                LABEL,
                &layout,
                &BindGroupEntries::with_indices(((3, &held.accumulations[last].default_view), (7, &held.mips.default_view), (8, &screen.texture_view))),
            )
        })
    });
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = stage.encoder(device);
    let span = diagnostics.time_span(encoder, PUBLISH_SPAN);
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(LABEL), timestamp_writes: None });
        pass.set_pipeline(publish);
        pass.set_bind_group(0, &groups[held.last], &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    span.end(encoder);
}

struct CaptureGroups {
    capture: [BindGroup; 2],
    first: [BindGroup; 2],
    down: [BindGroup; DOWN_MIPS],
}

fn capture_sky(
    view: ViewQuery<(&ViewTarget, &ViewUniformOffset, &mut SkyLightView), With<WorldCamera>>,
    cache: Res<PipelineCache>,
    pipeline: Res<SkyPipeline>,
    (view_uniforms, params): (Res<ViewUniforms>, Res<PassUniforms<SkyParams>>),
    mut view_groups: Local<ViewBindGroups<(TextureViewId, BufferId, BufferId, [TextureId; 3]), CaptureGroups>>,
    mut stage: ResMut<StageEncoder<AfterOpaque>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, view_offset, mut held) = view.into_inner();
    let (Some(capture), Some(first), Some(down)) = (pipeline.capture.ready(&cache), pipeline.first.ready(&cache), pipeline.down.ready(&cache)) else {
        return;
    };
    let (Some(view_uniform), Some(view_buffer), Some(params_uniform), Some(params_buffer)) = (
        view_uniforms.uniforms.binding(),
        view_uniforms.uniforms.buffer().map(|buffer| buffer.id()),
        params.0.binding(),
        params.0.buffer().map(|buffer| buffer.id()),
    ) else {
        return;
    };
    let frame = target.main_texture_view();
    let device = ctx.render_device();
    let key = (frame.id(), view_buffer, params_buffer, held.texture_ids());
    let groups = view_groups.get_or_make(entity, key, || {
        let accumulation = |index: usize| &held.accumulations[index].default_view;
        let mips: [TextureView; MIPS as usize] = std::array::from_fn(|mip| mip_view(&held.mips.texture, MIPS_LABEL, 0, mip as u32));
        CaptureGroups {
            capture: std::array::from_fn(|last| {
                device.create_bind_group(
                    LABEL,
                    &pipeline.capture.bind_layout(&cache),
                    &BindGroupEntries::with_indices(((0, frame), (1, view_uniform.clone()), (2, params_uniform.clone()), (3, accumulation(last)), (4, accumulation(1 - last)))),
                )
            }),
            first: std::array::from_fn(|last| device.create_bind_group(LABEL, &pipeline.first.bind_layout(&cache), &BindGroupEntries::with_indices(((3, accumulation(1 - last)), (6, &mips[0]))))),
            down: std::array::from_fn(|mip| device.create_bind_group(LABEL, &pipeline.down.bind_layout(&cache), &BindGroupEntries::with_indices(((5, &mips[mip]), (6, &mips[mip + 1]))))),
        }
    });
    let (last, params_at) = (held.last, held.params);
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = stage.encoder(device);
    let span = diagnostics.time_span(encoder, CAPTURE_SPAN);
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(LABEL), timestamp_writes: None });
        let mut run = |compute: &ComputePipeline, group: &BindGroup, offsets: &[u32], side: u32| {
            pass.set_pipeline(compute);
            pass.set_bind_group(0, group, offsets);
            pass.dispatch_workgroups(side.div_ceil(GROUP_SIDE), side.div_ceil(GROUP_SIDE), 1);
        };
        run(capture, &groups.capture[last], &[view_offset.offset, params_at], MAP_SIDE);
        run(first, &groups.first[last], &[], MIP_SIDE);
        for (mip, group) in (1..MIPS).zip(&groups.down) {
            run(down, group, &[], MIP_SIDE >> mip);
        }
    }
    span.end(encoder);
    held.last = 1 - last;
    held.fresh = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_pass_dispatches_and_publishes_the_sizes_the_shader_declares() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/sky_light.wesl"));
        let mip_texels: u32 = (0..MIPS).map(|mip| (MIP_SIDE >> mip).pow(2)).sum();
        assert_eq!(MIP_SIDE >> (MIPS - 1), 1);
        assert_eq!(shader_const(shader, "MIP_TEXELS"), f64::from(mip_texels));
        assert_eq!(shader_const(shader, "MIPS_FROM") + f64::from(mip_texels), f64::from(PUBLISHED_WIDTH));
        assert_eq!(shader_const(shader, "GROUP_SIDE"), f64::from(GROUP_SIDE));
        assert_eq!(shader_const(shader, "MAP_SIDE"), f64::from(MAP_SIDE));
        assert_eq!(shader_const(shader, "MIP_SIDE"), f64::from(MIP_SIDE));
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(SkyParams as "SkyParams" in FILE, { frame_size, reset, rate });
    }
}
