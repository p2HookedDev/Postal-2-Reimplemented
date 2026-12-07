use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::Handle;
use bevy::color::LinearRgba;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Has, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::ToExtents;
use bevy::math::UVec2;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, BufferId,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, FilterMode, MipmapFilterMode, PipelineCache, RenderPipelineDescriptor, Sampler, SamplerDescriptor, ShaderStages,
    SpecializedRenderPipeline, SpecializedRenderPipelines, TextureDescriptor, TextureDimension, TextureFormat, TextureId, TextureSampleType, TextureUsages,
    TextureView, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use crate::world::components::SceneView;
use p2_host::settings::{ModernLevel, Settings};
use crate::MainPassExtraSystems;
use crate::gpu::stage_encoder::{AfterOpaque, StageEncoder};
use crate::gpu::screen_pass::{
    PassView, ScreenStep, ViewBindGroups, add_view_pass, filtered_texture_and_sampler, follow_view_pass, half_texture, half_viewport, mip_view, screen_pipeline, tag_pass_views,
};
use crate::gpu::shaders::{add_libraries, add_shaders};

const FILE: &str = "bounce.wesl";
const LABEL: &str = "bounce light";
const GATHER_LABEL: &str = "bounce light gather";
const PREFILTER_LABEL: &str = "bounce light prefilter";
const DOWNSAMPLE_LABEL: &str = "bounce light downsample";
const WIDEN_LABEL: &str = "bounce light widen";
const LIGHT_LABEL: &str = "bounce light mips";
const FRAME_LABEL: &str = "bounce light frame";
const DEPTH_NORMAL_LABEL: &str = "bounce light depth and normal";
const SPAN: &str = "bounce";
const BOUNCE_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const GATHERED_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const LIGHT_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const DEPTH_NORMAL_FORMAT: TextureFormat = TextureFormat::Rgba32Float;
const LIGHT_MIPS: u32 = 4;
const STRENGTH: f32 = 0.25;
const SCREEN_BOUNCE_LEVEL: u8 = 2;

const SCALED: BlendState = BlendState {
    color: BlendComponent { src_factor: BlendFactor::Constant, dst_factor: BlendFactor::Zero, operation: BlendOperation::Add },
    alpha: BlendComponent::REPLACE,
};

const ADD: BlendState = BlendState {
    color: BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
    alpha: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
};

pub(crate) struct BounceLightPlugin;

impl Plugin for BounceLightPlugin {
    fn build(&self, app: &mut App) {
        crate::gpu::stage_encoder::build(app);
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_libraries(app);
        add_shaders(app, [FILE]);
        add_view_pass::<BounceLight>(app);
        app.add_systems(PostUpdate, follow_bounce_settings.after(tag_pass_views));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_gpu_resource::<SpecializedRenderPipelines<BouncePipeline>>()
            .add_systems(RenderStartup, init_bounce_pipeline)
            .add_systems(Render, prepare_bounce_views.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, bounce.in_set(MainPassExtraSystems::Bounce));
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, BounceView))]
pub(crate) struct BounceLight(f32);

pub(crate) fn strength(indirect: u8) -> Option<f32> {
    (indirect >= SCREEN_BOUNCE_LEVEL).then_some(STRENGTH)
}

fn follow_bounce_settings(mut commands: Commands, settings: Option<Res<Settings>>, views: Query<(Entity, Has<PassView>, Option<&BounceLight>), With<SceneView>>) {
    let wanted = strength(settings.as_ref().map_or(0, |settings| settings.modern_level(ModernLevel::Indirect)));
    for (entity, drawn_in, shown) in &views {
        follow_view_pass(commands.entity(entity), shown, wanted.filter(|_| drawn_in).map(BounceLight));
    }
}

#[derive(Resource)]
pub(crate) struct BouncePipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen: FullscreenShader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum BounceStep {
    Prefilter,
    Downsample,
    Gather,
    Widen,
    Composite(TextureFormat),
}

#[derive(Component)]
pub(crate) struct BounceView {
    prefilter: CachedRenderPipelineId,
    downsample: CachedRenderPipelineId,
    gather: CachedRenderPipelineId,
    widen: CachedRenderPipelineId,
    composite: CachedRenderPipelineId,
    frame: CachedTexture,
    light: CachedTexture,
    gathered: CachedTexture,
    widened: CachedTexture,
    depth_normal: CachedTexture,
}

fn init_bounce_pipeline(mut commands: Commands, fullscreen: Res<FullscreenShader>, render_device: Res<RenderDevice>) {
    let (source, filtering) = filtered_texture_and_sampler();
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                source,
                filtering,
                binding_types::texture_2d(TextureSampleType::Depth),
                binding_types::texture_2d(TextureSampleType::Float { filterable: false }),
                binding_types::uniform_buffer::<ViewUniform>(true),
                binding_types::texture_2d(TextureSampleType::Float { filterable: false }),
                binding_types::texture_2d(TextureSampleType::Float { filterable: false }),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: LIGHT_LABEL.into(),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..Default::default()
    });
    commands.insert_resource(BouncePipeline { layout, sampler, fullscreen: fullscreen.clone() });
}

impl SpecializedRenderPipeline for BouncePipeline {
    type Key = BounceStep;

    fn specialize(&self, step: BounceStep) -> RenderPipelineDescriptor {
        let (label, entry, format, blend) = match step {
            BounceStep::Prefilter => (PREFILTER_LABEL, "prefilter", LIGHT_FORMAT, None),
            BounceStep::Downsample => (DOWNSAMPLE_LABEL, "downsample", LIGHT_FORMAT, None),
            BounceStep::Gather => (GATHER_LABEL, "gather", GATHERED_FORMAT, Some(SCALED)),
            BounceStep::Widen => (WIDEN_LABEL, "widen", GATHERED_FORMAT, None),
            BounceStep::Composite(format) => (LABEL, "composite", format, Some(ADD)),
        };
        let mut descriptor = screen_pipeline(label, &self.layout, &self.fullscreen, BOUNCE_SHADER, Some(entry), ColorTargetState { format, blend, write_mask: ColorWrites::ALL });
        if step == BounceStep::Prefilter
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            fragment.targets.push(Some(ColorTargetState { format: DEPTH_NORMAL_FORMAT, blend: None, write_mask: ColorWrites::ALL }));
        }
        descriptor
    }
}

fn light_mips(size: UVec2) -> u32 {
    size.max_element().checked_ilog2().map_or(1, |log| log + 1).min(LIGHT_MIPS)
}

fn cached_texture(cache: &mut TextureCache, render_device: &RenderDevice, label: &'static str, format: TextureFormat, size: UVec2, mips: u32, usage: TextureUsages) -> CachedTexture {
    cache.get(
        render_device,
        TextureDescriptor { label: Some(label), size: size.to_extents(), mip_level_count: mips, sample_count: 1, dimension: TextureDimension::D2, format, usage, view_formats: &[] },
    )
}

fn prepare_bounce_views(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<BouncePipeline>>,
    pipeline: Res<BouncePipeline>,
    mut texture_cache: ResMut<TextureCache>,
    render_device: Res<RenderDevice>,
    views: Query<(Entity, &ExtractedView, &ExtractedCamera), With<BounceLight>>,
) {
    for (entity, view, camera) in &views {
        let (Some(size), Some(full)) = (half_viewport(view), camera.physical_target_size) else {
            continue;
        };
        let mut specialize = |step| pipelines.specialize(&pipeline_cache, &pipeline, step);
        commands.entity(entity).insert(BounceView {
            prefilter: specialize(BounceStep::Prefilter),
            downsample: specialize(BounceStep::Downsample),
            gather: specialize(BounceStep::Gather),
            widen: specialize(BounceStep::Widen),
            composite: specialize(BounceStep::Composite(view.target_format)),
            frame: cached_texture(&mut texture_cache, &render_device, FRAME_LABEL, view.target_format, full, 1, TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
            light: cached_texture(&mut texture_cache, &render_device, LIGHT_LABEL, LIGHT_FORMAT, size, light_mips(size), TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING),
            gathered: half_texture(&mut texture_cache, &render_device, GATHER_LABEL, GATHERED_FORMAT, size),
            widened: half_texture(&mut texture_cache, &render_device, WIDEN_LABEL, GATHERED_FORMAT, size),
            depth_normal: half_texture(&mut texture_cache, &render_device, DEPTH_NORMAL_LABEL, DEPTH_NORMAL_FORMAT, size),
        });
    }
}

struct BounceGroups {
    mips: Vec<TextureView>,
    prefilter: BindGroup,
    downsample: Vec<BindGroup>,
    gather: BindGroup,
    widen: BindGroup,
    composite: BindGroup,
}

fn bounce(
    view: ViewQuery<(&ViewTarget, &ExtractedCamera, &ViewPrepassTextures, &ViewUniformOffset, &BounceLight, &BounceView)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<BouncePipeline>,
    view_uniforms: Res<ViewUniforms>,
    mut view_groups: Local<ViewBindGroups<(TextureId, TextureId, TextureId, TextureId, TextureId, TextureId, TextureViewId, BufferId), BounceGroups>>,
    mut stage: ResMut<StageEncoder<AfterOpaque>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, camera, prepass, offset, light, prepared) = view.into_inner();
    let (Some(prefilter), Some(downsample), Some(gather), Some(widen), Some(composite)) = (
        pipeline_cache.get_render_pipeline(prepared.prefilter),
        pipeline_cache.get_render_pipeline(prepared.downsample),
        pipeline_cache.get_render_pipeline(prepared.gather),
        pipeline_cache.get_render_pipeline(prepared.widen),
        pipeline_cache.get_render_pipeline(prepared.composite),
    ) else {
        return;
    };
    let (Some(depth), Some(depth_texture), Some(normals), Some(uniform), Some(uniforms)) = (
        prepass.depth_only_view(),
        prepass.depth.as_ref().map(|depth| depth.texture.texture.id()),
        prepass.normal_view(),
        view_uniforms.uniforms.binding(),
        view_uniforms.uniforms.buffer().map(|buffer| buffer.id()),
    ) else {
        return;
    };
    let layout = pipeline_cache.get_bind_group_layout(&pipeline.layout);
    let device = ctx.render_device();
    let key = (
        prepared.frame.texture.id(),
        prepared.light.texture.id(),
        prepared.gathered.texture.id(),
        prepared.widened.texture.id(),
        prepared.depth_normal.texture.id(),
        depth_texture,
        normals.id(),
        uniforms,
    );
    let groups = view_groups.get_or_make(entity, key, || {
        let group = |label: &'static str, source: &TextureView, depth_normal: &TextureView| {
            device.create_bind_group(label, &layout, &BindGroupEntries::sequential((source, &pipeline.sampler, depth, normals, uniform.clone(), &prepared.frame.default_view, depth_normal)))
        };
        let depth_normal = &prepared.depth_normal.default_view;
        let mips: Vec<TextureView> = (0..prepared.light.texture.mip_level_count()).map(|mip| mip_view(&prepared.light.texture, LIGHT_LABEL, 0, mip)).collect();
        BounceGroups {
            // The prefilter draws into the depth and normal store, which a pass cannot also bind, so the slot holds a stand-in.
            prefilter: group(PREFILTER_LABEL, &prepared.frame.default_view, &prepared.frame.default_view),
            downsample: mips.iter().take(mips.len().saturating_sub(1)).map(|mip| group(DOWNSAMPLE_LABEL, mip, depth_normal)).collect(),
            gather: group(GATHER_LABEL, &prepared.light.default_view, depth_normal),
            widen: group(WIDEN_LABEL, &prepared.gathered.default_view, depth_normal),
            composite: group(LABEL, &prepared.widened.default_view, depth_normal),
            mips,
        }
    });
    let Some((first_mip, smaller_mips)) = groups.mips.split_first() else {
        return;
    };
    let at = offset.offset;
    let encoder = stage.encoder(device);
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(encoder, SPAN);
    encoder.copy_texture_to_texture(target.main_texture().as_image_copy(), prepared.frame.texture.as_image_copy(), prepared.frame.texture.size());
    ScreenStep { label: PREFILTER_LABEL, pipeline: prefilter, bind_group: &groups.prefilter }.record_pair(device, encoder, [first_mip, &prepared.depth_normal.default_view], at);
    for (mip, bind_group) in smaller_mips.iter().zip(&groups.downsample) {
        ScreenStep { label: DOWNSAMPLE_LABEL, pipeline: downsample, bind_group }.record(device, encoder, mip, None, at);
    }
    let scale = Some(LinearRgba::rgb(light.0, light.0, light.0));
    ScreenStep { label: GATHER_LABEL, pipeline: gather, bind_group: &groups.gather }.record(device, encoder, &prepared.gathered.default_view, scale, at);
    ScreenStep { label: WIDEN_LABEL, pipeline: widen, bind_group: &groups.widen }.record(device, encoder, &prepared.widened.default_view, None, at);
    ScreenStep { label: LABEL, pipeline: composite, bind_group: &groups.composite }.record_on_view(device, encoder, target, camera, at);
    span.end(encoder);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_ultra_indirect_level_draws_the_screen_bounce() {
        assert!((0..SCREEN_BOUNCE_LEVEL).all(|level| strength(level).is_none()));
        assert_eq!(strength(SCREEN_BOUNCE_LEVEL), Some(STRENGTH));
    }

    #[test]
    fn light_mips_stop_at_one_texel_and_at_the_cap() {
        assert_eq!(light_mips(UVec2::ONE), 1);
        assert_eq!(light_mips(UVec2::new(4, 2)), 3);
        assert_eq!(light_mips(UVec2::new(960, 540)), LIGHT_MIPS);
    }
}
