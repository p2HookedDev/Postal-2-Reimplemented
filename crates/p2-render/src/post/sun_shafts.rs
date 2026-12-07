use bevy::app::{App, Plugin};
use bevy::asset::Handle;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::{Vec2, Vec4};
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId, CachedRenderPipelineId, ColorTargetState, ColorWrites, FilterMode, PipelineCache, Sampler,
    SamplerDescriptor, ShaderStages, ShaderType, TextureFormat, TextureSampleType, TextureView, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use crate::gpu::screen_pass::{
    PassUniformOffset, PassUniforms, ScreenStep, ViewBindGroups, filtered_texture_and_sampler, half_texture, prepare_pass_uniforms, quarter_viewport, screen_pipeline,
};
use crate::gpu::shaders::add_shaders;
use crate::gpu::stage_encoder::{AfterTonemap, StageEncoder};
use crate::post::tone::draw_tone;

const FILE: &str = "sun_shafts.wesl";
const LABEL: &str = "sun shafts";
const SHAFTS_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const RAYS_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const SOURCE_REACH: f32 = 0.6;

struct Stage {
    label: &'static str,
    entry: &'static str,
}

const STAGES: [Stage; 3] = [
    Stage { label: "sun shafts source", entry: "source" },
    Stage { label: "sun shafts fine", entry: "radial_fine" },
    Stage { label: "sun shafts coarse", entry: "radial_coarse" },
];

pub(crate) struct SunShaftsPlugin;

impl Plugin for SunShaftsPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        crate::gpu::stage_encoder::build(app);
        add_shaders(app, [FILE]);
        app.add_plugins(ExtractComponentPlugin::<SunShafts>::default());
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_gpu_resource::<PassUniforms<SunShafts>>()
            .add_systems(RenderStartup, init_shafts_pipeline)
            .add_systems(Render, (prepare_pass_uniforms::<SunShafts>, prepare_shafts_views).in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, draw_sun_shafts.in_set(Core3dSystems::PostProcess).after(tonemapping).before(draw_tone));
    }
}

#[derive(Component, ShaderType, Debug, Clone, Copy, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, PassUniformOffset<Self>, SunShaftsView))]
pub(crate) struct SunShafts {
    sun: Vec4,
}

impl SunShafts {
    pub(crate) fn new(at: Vec2, aspect: f32) -> Option<Self> {
        if ((-at).max(at - Vec2::ONE).max(Vec2::ZERO) * Vec2::new(aspect, 1.0)).length() >= SOURCE_REACH {
            return None;
        }
        Some(Self { sun: Vec4::new(at.x, at.y, 0.0, aspect) })
    }
}

#[derive(Resource)]
pub(crate) struct SunShaftsPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    stages: [CachedRenderPipelineId; 3],
}

fn init_shafts_pipeline(mut commands: Commands, render_device: Res<RenderDevice>, fullscreen: Res<FullscreenShader>, pipeline_cache: Res<PipelineCache>) {
    let (sampled, filtering) = filtered_texture_and_sampler();
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (sampled, filtering, binding_types::uniform_buffer::<SunShafts>(true), binding_types::texture_2d(TextureSampleType::Depth))),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor { label: LABEL.into(), mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, ..Default::default() });
    let stages = STAGES.map(|stage| {
        let target = ColorTargetState { format: RAYS_FORMAT, blend: None, write_mask: ColorWrites::ALL };
        pipeline_cache.queue_render_pipeline(screen_pipeline(stage.label, &layout, &fullscreen, SHAFTS_SHADER, Some(stage.entry), target))
    });
    commands.insert_resource(SunShaftsPipeline { layout, sampler, stages });
}

#[derive(Component)]
pub(crate) struct SunShaftsView {
    rays: CachedTexture,
    fine: CachedTexture,
}

impl SunShaftsView {
    pub(crate) fn rays(&self) -> &TextureView {
        &self.rays.default_view
    }
}

fn prepare_shafts_views(mut commands: Commands, mut texture_cache: ResMut<TextureCache>, render_device: Res<RenderDevice>, views: Query<(Entity, &ExtractedView), With<SunShafts>>) {
    for (entity, view) in &views {
        let Some(size) = quarter_viewport(view) else {
            continue;
        };
        let rays = half_texture(&mut texture_cache, &render_device, LABEL, RAYS_FORMAT, size);
        let fine = half_texture(&mut texture_cache, &render_device, LABEL, RAYS_FORMAT, size);
        commands.entity(entity).insert(SunShaftsView { rays, fine });
    }
}

pub(crate) fn draw_sun_shafts(
    view: ViewQuery<(&ViewTarget, &ViewPrepassTextures, &PassUniformOffset<SunShafts>, &SunShaftsView)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<SunShaftsPipeline>,
    buffer: Res<PassUniforms<SunShafts>>,
    mut groups: Local<[ViewBindGroups<(TextureViewId, TextureViewId, BufferId)>; 3]>,
    mut after_tonemap: ResMut<StageEncoder<AfterTonemap>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, prepass, offset, textures) = view.into_inner();
    let ([Some(source), Some(fine), Some(coarse)], Some(depth), Some(uniform), Some(uniforms)) =
        (pipeline.stages.map(|id| pipeline_cache.get_render_pipeline(id)), prepass.depth_only_view(), buffer.0.binding(), buffer.0.buffer().map(|uniforms| uniforms.id()))
    else {
        return;
    };
    let (rays, blurred) = (&textures.rays.default_view, &textures.fine.default_view);
    let steps = [(source, target.main_texture_view(), rays), (fine, rays, blurred), (coarse, blurred, rays)];
    let layout = pipeline_cache.get_bind_group_layout(&pipeline.layout);
    let device = ctx.render_device();
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = after_tonemap.encoder(device);
    for ((stage, (render_pipeline, from, into)), groups) in STAGES.iter().zip(steps).zip(groups.iter_mut()) {
        let bind_group = groups.get_or_make(entity, (from.id(), depth.id(), uniforms), || {
            device.create_bind_group(stage.label, &layout, &BindGroupEntries::sequential((from, &pipeline.sampler, uniform.clone(), depth)))
        });
        let span = diagnostics.time_span(encoder, stage.label);
        ScreenStep { label: stage.label, pipeline: render_pipeline, bind_group }.record(device, encoder, into, None, offset.0);
        span.end(encoder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(SunShafts as "Shafts" in FILE, { sun });
    }

    #[test]
    fn the_shader_holds_the_same_source_reach() {
        let source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/sun_shafts.wesl"));
        assert_eq!(shader_const(source, "SOURCE_REACH") as f32, SOURCE_REACH);
    }

    #[test]
    fn the_passes_run_only_while_the_source_reaches_the_screen() {
        let aspect = 16.0 / 9.0;
        assert!(SunShafts::new(Vec2::splat(0.5), aspect).is_some());
        assert!(SunShafts::new(Vec2::new(1.0 + (SOURCE_REACH - 0.01) / aspect, 0.5), aspect).is_some());
        assert!(SunShafts::new(Vec2::new(1.0 + (SOURCE_REACH + 0.01) / aspect, 0.5), aspect).is_none());
        assert!(SunShafts::new(Vec2::new(0.5, -(SOURCE_REACH + 0.01)), aspect).is_none());
    }
}
