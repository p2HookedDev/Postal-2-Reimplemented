use bevy::app::{App, Plugin, PostUpdate};
use p2_host::frame_stats::{self, Stat};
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
use bevy::pbr::main_transmissive_pass_3d;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, BufferId,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, FilterMode, MipmapFilterMode, PipelineCache, RenderPipelineDescriptor, Sampler, SamplerDescriptor, ShaderStages,
    SpecializedRenderPipeline, SpecializedRenderPipelines, TextureDescriptor, TextureDimension, TextureFormat, TextureId, TextureSampleType, TextureUsages,
    TextureView, TextureViewId, WgpuFeatures, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use crate::world::components::SceneView;
use p2_host::settings::{ModernLevel, Settings};
use crate::FrameSteps;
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
const DEPTH_NORMAL_LABEL: &str = "bounce light depth and normal";
const QUAD_TAPS: &str = "QUAD_TAPS";
const SPAN: &str = "bounce";
const BOUNCE_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const GATHERED_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const LIGHT_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
/// Depth as f32 bits beside the octahedral normal in two snorm16 halves.
const DEPTH_NORMAL_FORMAT: TextureFormat = TextureFormat::Rg32Uint;
const LIGHT_MIPS: u32 = 4;
const STRENGTH: f32 = 0.25;
const SCREEN_BOUNCE_LEVEL: u8 = 2;

const SCALED: BlendState = BlendState {
    color: BlendComponent { src_factor: BlendFactor::Constant, dst_factor: BlendFactor::Zero, operation: BlendOperation::Add },
    alpha: BlendComponent::REPLACE,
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
            .add_systems(Core3d, bounce.in_set(FrameSteps::Bounce).after(main_transmissive_pass_3d));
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
    prefilter_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen: FullscreenShader,
    quad_taps: bool,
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
    light: CachedTexture,
    gathered: CachedTexture,
    widened: CachedTexture,
    depth_normal: CachedTexture,
}

fn init_bounce_pipeline(mut commands: Commands, fullscreen: Res<FullscreenShader>, render_device: Res<RenderDevice>) {
    let (source, filtering) = filtered_texture_and_sampler();
    let entries = BindGroupLayoutEntries::sequential(
        ShaderStages::FRAGMENT,
        (
            source,
            filtering,
            binding_types::texture_2d(TextureSampleType::Depth),
            binding_types::texture_2d(TextureSampleType::Float { filterable: false }),
            binding_types::uniform_buffer::<ViewUniform>(true),
            binding_types::texture_2d(TextureSampleType::Float { filterable: false }),
            binding_types::texture_2d(TextureSampleType::Uint),
        ),
    );
    let layout = BindGroupLayoutDescriptor::new(LABEL, &entries);
    let prefilter_layout = BindGroupLayoutDescriptor::new(PREFILTER_LABEL, &entries[..entries.len() - 1]);
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: LIGHT_LABEL.into(),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..Default::default()
    });
    commands.insert_resource(BouncePipeline { layout, prefilter_layout, sampler, fullscreen: fullscreen.clone(), quad_taps: render_device.features().contains(WgpuFeatures::SUBGROUP) });
}

impl SpecializedRenderPipeline for BouncePipeline {
    type Key = BounceStep;

    fn specialize(&self, step: BounceStep) -> RenderPipelineDescriptor {
        let (label, entry, format, blend) = match step {
            BounceStep::Prefilter => (PREFILTER_LABEL, "prefilter", LIGHT_FORMAT, None),
            BounceStep::Downsample => (DOWNSAMPLE_LABEL, "downsample", LIGHT_FORMAT, None),
            BounceStep::Gather => (GATHER_LABEL, "gather", GATHERED_FORMAT, Some(SCALED)),
            BounceStep::Widen => (WIDEN_LABEL, "widen", GATHERED_FORMAT, None),
            BounceStep::Composite(format) => (LABEL, "composite", format, None),
        };
        let layout = if step == BounceStep::Prefilter { &self.prefilter_layout } else { &self.layout };
        let mut descriptor = screen_pipeline(label, layout, &self.fullscreen, BOUNCE_SHADER, Some(entry), ColorTargetState { format, blend, write_mask: ColorWrites::ALL });
        if step == BounceStep::Prefilter
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            fragment.targets.push(Some(ColorTargetState { format: DEPTH_NORMAL_FORMAT, blend: None, write_mask: ColorWrites::ALL }));
        }
        if self.quad_taps
            && matches!(step, BounceStep::Composite(_))
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            fragment.shader_defs.push(QUAD_TAPS.into());
        }
        descriptor
    }
}

const PREFILTER_SPAN: &str = "bounce/prefilter";
const DOWNSAMPLE_SPAN: &str = "bounce/downsample";
const GATHER_SPAN: &str = "bounce/gather";
const WIDEN_SPAN: &str = "bounce/widen";
const COMPOSITE_SPAN: &str = "bounce/composite";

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
    views: Query<(Entity, &ExtractedView), With<BounceLight>>,
) {
    for (entity, view) in &views {
        let Some(size) = half_viewport(view) else {
            continue;
        };
        let mut specialize = |step| pipelines.specialize(&pipeline_cache, &pipeline, step);
        commands.entity(entity).insert(BounceView {
            prefilter: specialize(BounceStep::Prefilter),
            downsample: specialize(BounceStep::Downsample),
            gather: specialize(BounceStep::Gather),
            widen: specialize(BounceStep::Widen),
            composite: specialize(BounceStep::Composite(view.target_format)),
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
    view: ViewQuery<(&ViewTarget, &ViewPrepassTextures, &ViewUniformOffset, &BounceLight, &BounceView)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<BouncePipeline>,
    view_uniforms: Res<ViewUniforms>,
    mut view_groups: Local<ViewBindGroups<(TextureId, TextureId, TextureId, TextureId, TextureId, TextureId, TextureViewId, BufferId), BounceGroups>>,
    mut stage: ResMut<StageEncoder<AfterOpaque>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, prepass, offset, light, prepared) = view.into_inner();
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
    let prefilter_layout = pipeline_cache.get_bind_group_layout(&pipeline.prefilter_layout);
    let device = ctx.render_device();
    let frame = target.main_texture_view();
    let key = (
        target.main_texture().id(),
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
            device.create_bind_group(label, &layout, &BindGroupEntries::sequential((source, &pipeline.sampler, depth, normals, uniform.clone(), frame, depth_normal)))
        };
        let depth_normal = &prepared.depth_normal.default_view;
        let mips: Vec<TextureView> = (0..prepared.light.texture.mip_level_count()).map(|mip| mip_view(&prepared.light.texture, LIGHT_LABEL, 0, mip)).collect();
        BounceGroups {
            prefilter: device.create_bind_group(
                PREFILTER_LABEL,
                &prefilter_layout,
                &BindGroupEntries::sequential((frame, &pipeline.sampler, depth, normals, uniform.clone(), frame)),
            ),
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
    let size = prepared.gathered.texture.size();
    frame_stats::add(Stat::BounceViews, 1);
    frame_stats::add(Stat::BounceKiloPixels, u64::from(size.width * size.height) / 1000);
    frame_stats::add(Stat::BounceMips, groups.mips.len() as u64);
    let step = diagnostics.time_span(encoder, PREFILTER_SPAN);
    ScreenStep { label: PREFILTER_LABEL, pipeline: prefilter, bind_group: &groups.prefilter }.record(device, encoder, &[first_mip, &prepared.depth_normal.default_view], None, at);
    step.end(encoder);
    let step = diagnostics.time_span(encoder, DOWNSAMPLE_SPAN);
    for (mip, bind_group) in smaller_mips.iter().zip(&groups.downsample) {
        ScreenStep { label: DOWNSAMPLE_LABEL, pipeline: downsample, bind_group }.record(device, encoder, &[mip], None, at);
    }
    step.end(encoder);
    let scale = Some(LinearRgba::rgb(light.0, light.0, light.0));
    let step = diagnostics.time_span(encoder, GATHER_SPAN);
    ScreenStep { label: GATHER_LABEL, pipeline: gather, bind_group: &groups.gather }.record(device, encoder, &[&prepared.gathered.default_view], scale, at);
    step.end(encoder);
    let step = diagnostics.time_span(encoder, WIDEN_SPAN);
    ScreenStep { label: WIDEN_LABEL, pipeline: widen, bind_group: &groups.widen }.record(device, encoder, &[&prepared.widened.default_view], None, at);
    step.end(encoder);
    let post = target.post_process_write();
    let step = diagnostics.time_span(encoder, COMPOSITE_SPAN);
    ScreenStep { label: LABEL, pipeline: composite, bind_group: &groups.composite }.record(device, encoder, &[post.destination], None, at);
    step.end(encoder);
    span.end(encoder);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::{Vec2, Vec3};

    #[test]
    fn only_the_ultra_indirect_level_draws_the_screen_bounce() {
        assert!((0..SCREEN_BOUNCE_LEVEL).all(|level| strength(level).is_none()));
        assert_eq!(strength(SCREEN_BOUNCE_LEVEL), Some(STRENGTH));
    }

    fn snorm16(value: f32) -> u32 {
        u32::from((0.5 + 32767.0 * value.clamp(-1.0, 1.0)).floor() as i16 as u16)
    }

    fn unsnorm16(bits: u32) -> f32 {
        (f32::from(bits as u16 as i16) / 32767.0).max(-1.0)
    }

    fn sign_not_zero(value: f32) -> f32 {
        if value >= 0.0 { 1.0 } else { -1.0 }
    }

    fn pack_normal(n: Vec3) -> u32 {
        let p = Vec2::new(n.x, n.y) / (n.x.abs() + n.y.abs() + n.z.abs());
        let p = if n.z < 0.0 { (Vec2::ONE - Vec2::new(p.y.abs(), p.x.abs())) * Vec2::new(sign_not_zero(p.x), sign_not_zero(p.y)) } else { p };
        snorm16(p.x) | (snorm16(p.y) << 16)
    }

    fn unpack_normal(packed: u32) -> Vec3 {
        let e = Vec2::new(unsnorm16(packed), unsnorm16(packed >> 16));
        let z = 1.0 - e.x.abs() - e.y.abs();
        let xy = e - Vec2::new(sign_not_zero(e.x), sign_not_zero(e.y)) * (-z).max(0.0);
        xy.extend(z).normalize()
    }

    #[test]
    fn the_packed_normal_round_trips_ten_times_finer_than_the_prepass_normal() {
        use bevy::core_pipeline::prepass::NORMAL_PREPASS_FORMAT;
        assert_eq!(NORMAL_PREPASS_FORMAT, TextureFormat::Rgb10a2Unorm);
        let prepass_step = 2.0 / 1023.0;
        let (rings, around) = (181, 360);
        let sphere = (0..rings).flat_map(|ring| {
            let polar = std::f32::consts::PI * ring as f32 / (rings - 1) as f32;
            (0..around).map(move |step| {
                let azimuth = std::f32::consts::TAU * step as f32 / around as f32;
                Vec3::new(polar.sin() * azimuth.cos(), polar.sin() * azimuth.sin(), polar.cos())
            })
        });
        let worst = sphere.map(|n| (unpack_normal(pack_normal(n)) - n).length()).fold(0.0, f32::max);
        assert!(worst < prepass_step / 10.0, "worst round trip {worst}");
        for axis in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
            assert!(unpack_normal(pack_normal(axis * 0.6)).distance(axis) < 1e-4, "{axis}");
        }
    }

    #[test]
    fn light_mips_stop_at_one_texel_and_at_the_cap() {
        assert_eq!(light_mips(UVec2::ONE), 1);
        assert_eq!(light_mips(UVec2::new(4, 2)), 3);
        assert_eq!(light_mips(UVec2::new(960, 540)), LIGHT_MIPS);
    }
}
