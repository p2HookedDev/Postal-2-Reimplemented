use bevy::anti_alias::contrast_adaptive_sharpening::cas;
use bevy::anti_alias::fxaa::fxaa;
use bevy::anti_alias::smaa::smaa;
use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::Handle;
use bevy::camera::{Camera, CameraUpdateSystems, Projection};
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::light::DirectionalLight;
use bevy::math::{Mat4, Vec2, Vec3, Vec4};
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId, ColorTargetState, ColorWrites, FilterMode, PipelineCache, RenderPipelineDescriptor,
    Sampler, SamplerDescriptor, ShaderStages, ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines, TextureFormat, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::FallbackImageZero;
use bevy::render::view::ViewTarget;
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::transform::TransformSystems;
use bevy::transform::components::GlobalTransform;

use crate::world::components::{SceneView, SunShadow};
use crate::post::sun_shafts::{SunShafts, SunShaftsPlugin, SunShaftsView};
use crate::gpu::screen_pass::{
    PassPipelineId, PassUniformOffset, PassUniforms, ScreenStep, ViewBindGroups, filtered_texture_and_sampler, follow_view_pass, prepare_pass_pipelines, prepare_pass_uniforms,
    screen_pipeline,
};
use p2_host::settings::{NEUTRAL_LEVEL, ModernLevel, Settings};
use crate::gpu::shaders::{add_libraries, add_shaders};
use crate::gpu::stage_encoder::{AfterTonemap, StageEncoder};

const FILE: &str = "tone.wesl";
const LABEL: &str = "tone";
const TONE_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);

pub(crate) struct TonePlugin;

impl Plugin for TonePlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        crate::gpu::stage_encoder::build(app);
        add_libraries(app);
        add_shaders(app, [FILE]);
        app.add_plugins((ExtractComponentPlugin::<ToneEffects>::default(), SunShaftsPlugin))
            .add_systems(PostUpdate, follow_effects.after(TransformSystems::Propagate).after(CameraUpdateSystems));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_gpu_resource::<PassUniforms<ToneEffects>>()
            .init_gpu_resource::<SpecializedRenderPipelines<TonePipeline>>()
            .add_systems(RenderStartup, init_tone_pipeline)
            .add_systems(Render, prepare_pass_pipelines::<ToneEffects, TonePipeline>.in_set(RenderSystems::Prepare))
            .add_systems(Render, prepare_pass_uniforms::<ToneEffects>.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, draw_tone.in_set(Core3dSystems::PostProcess).after(tonemapping).before(fxaa).before(smaa).before(cas));
    }
}

#[derive(Component, ShaderType, Debug, Clone, Copy, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, PassPipelineId<Self>, PassUniformOffset<Self>))]
pub(crate) struct ToneEffects {
    sun: Vec4,
    tint: Vec4,
    grade: Vec4,
    lens: Vec4,
    balance: Vec4,
}

const WARMTH_PER_LEVEL: Vec3 = Vec3::new(0.03, 0.0, -0.04);
const LUMINANCE: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

pub(crate) fn white_balance(warmth: f32) -> Vec3 {
    let gains = Vec3::ONE + WARMTH_PER_LEVEL * warmth;
    gains / gains.dot(LUMINANCE)
}

const RAYS_PER_LEVEL: f32 = 0.108;
const VIGNETTE_PER_LEVEL: f32 = 0.08;
const FRINGE_PER_LEVEL: f32 = 0.0008;
const SATURATION_PER_LEVEL: f32 = 0.1;
const CONTRAST_PER_LEVEL: f32 = 0.05;
const EXPOSURE_STOPS_PER_LEVEL: f32 = 0.2;
const RAYS_FACING: (f32, f32) = (0.1, 0.45);

pub(crate) fn sun_on_screen(clip_from_world: Mat4, forward: Vec3, to_sun: Vec3) -> Option<(Vec2, f32)> {
    let clip = clip_from_world * to_sun.extend(0.0);
    if clip.w <= 0.0 {
        return None;
    }
    let facing = ((forward.dot(to_sun) - RAYS_FACING.0) / (RAYS_FACING.1 - RAYS_FACING.0)).clamp(0.0, 1.0);
    (facing > 0.0).then(|| (Vec2::new(0.5 + 0.5 * clip.x / clip.w, 0.5 - 0.5 * clip.y / clip.w), facing * facing * (3.0 - 2.0 * facing)))
}

fn follow_effects(
    mut commands: Commands,
    settings: Res<Settings>,
    views: Query<(Entity, &Camera, &GlobalTransform, &Projection, Option<&ToneEffects>, Option<&SunShafts>), With<SceneView>>,
    suns: Query<(&DirectionalLight, &GlobalTransform), With<SunShadow>>,
) {
    let level = |query: ModernLevel| f32::from(settings.modern_level(query));
    let around_neutral = |query: ModernLevel| level(query) - f32::from(NEUTRAL_LEVEL);
    let photo_around = |query: ModernLevel| if settings.photo_active() { around_neutral(query) } else { 0.0 };
    let rays = level(ModernLevel::GodRays) * RAYS_PER_LEVEL;
    let sun = suns.iter().map(|(light, place)| (light.color.to_linear(), place)).find(|(color, _)| color.red + color.green + color.blue > 0.0);
    for (entity, camera, eye, projection, shown, shafts_shown) in &views {
        if !settings.modern_graphics() {
            follow_view_pass(commands.entity(entity), shown, None);
            follow_view_pass(commands.entity(entity), shafts_shown, None);
            continue;
        }
        let aspect = camera.physical_target_size().map_or(1.0, |size| size.x.max(1) as f32 / size.y.max(1) as f32);
        let mut wanted = ToneEffects {
            sun: Vec4::new(0.5, 0.5, 0.0, aspect),
            tint: Vec4::ONE,
            grade: Vec4::new(
                (photo_around(ModernLevel::PhotoExposure) * EXPOSURE_STOPS_PER_LEVEL).exp2(),
                1.0 + around_neutral(ModernLevel::Saturation) * SATURATION_PER_LEVEL,
                1.0 + photo_around(ModernLevel::PhotoContrast) * CONTRAST_PER_LEVEL,
                level(ModernLevel::Vignette) * VIGNETTE_PER_LEVEL,
            ),
            lens: {
                let panini = match projection {
                    Projection::Perspective(perspective) => crate::world::modern_view::panini(settings.modern_level(ModernLevel::Panini), perspective.fov, aspect),
                    _ => Vec3::ZERO,
                };
                Vec4::new(level(ModernLevel::ChromaticAberration) * FRINGE_PER_LEVEL, panini.x, panini.y, panini.z)
            },
            balance: white_balance(photo_around(ModernLevel::PhotoWarmth)).extend(1.0),
        };
        let mut shafts = None;
        if rays > 0.0
            && let Some((color, place)) = sun
            && let Some((at, facing)) = sun_on_screen(camera.clip_from_view() * eye.to_matrix().inverse(), eye.forward().as_vec3(), place.back().as_vec3())
            && let Some(reaching) = SunShafts::new(at, aspect)
        {
            let brightest = color.red.max(color.green).max(color.blue);
            wanted.sun = Vec4::new(at.x, at.y, rays * facing, aspect);
            wanted.tint = Vec4::new(color.red / brightest, color.green / brightest, color.blue / brightest, 1.0);
            shafts = Some(reaching);
        }
        follow_view_pass(commands.entity(entity), shown, Some(wanted));
        follow_view_pass(commands.entity(entity), shafts_shown, shafts);
    }
}

#[derive(Resource)]
pub(crate) struct TonePipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen: FullscreenShader,
}

fn init_tone_pipeline(mut commands: Commands, render_device: Res<RenderDevice>, fullscreen: Res<FullscreenShader>) {
    let (sampled, filtering) = filtered_texture_and_sampler();
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (sampled, filtering, binding_types::uniform_buffer::<ToneEffects>(true), filtered_texture_and_sampler().0)),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor { label: LABEL.into(), mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, ..Default::default() });
    commands.insert_resource(TonePipeline { layout, sampler, fullscreen: fullscreen.clone() });
}

impl SpecializedRenderPipeline for TonePipeline {
    type Key = TextureFormat;

    fn specialize(&self, format: TextureFormat) -> RenderPipelineDescriptor {
        screen_pipeline(LABEL, &self.layout, &self.fullscreen, TONE_SHADER, None, ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(crate) fn draw_tone(
    view: ViewQuery<(&ViewTarget, &PassPipelineId<ToneEffects>, &PassUniformOffset<ToneEffects>, Option<&SunShaftsView>)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<TonePipeline>,
    buffer: Res<PassUniforms<ToneEffects>>,
    no_shafts: Res<FallbackImageZero>,
    mut groups: Local<ViewBindGroups<(TextureViewId, TextureViewId, BufferId)>>,
    mut stage: ResMut<StageEncoder<AfterTonemap>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, id, offset, shafts) = view.into_inner();
    let (Some(render_pipeline), Some(uniform), Some(uniforms)) =
        (pipeline_cache.get_render_pipeline(id.0), buffer.0.binding(), buffer.0.buffer().map(|uniforms| uniforms.id()))
    else {
        return;
    };
    let shafts = shafts.map_or(&no_shafts.texture_view, SunShaftsView::rays);
    let post = target.post_process_write();
    let bind_group = groups.get_or_make(entity, (post.source.id(), shafts.id(), uniforms), || {
        ctx.render_device().create_bind_group(
            LABEL,
            &pipeline_cache.get_bind_group_layout(&pipeline.layout),
            &BindGroupEntries::sequential((post.source, &pipeline.sampler, uniform, shafts)),
        )
    });
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = stage.encoder(ctx.render_device());
    let span = diagnostics.time_span(encoder, LABEL);
    ScreenStep { label: LABEL, pipeline: render_pipeline, bind_group }.record(ctx.render_device(), encoder, post.destination, None, offset.0);
    span.end(encoder);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_is_placed_on_the_screen_and_fades_as_the_view_turns_away() {
        let clip_from_world = Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, 0.0, -1.0), Vec4::new(0.0, 0.0, 0.1, 0.0));
        let (at, facing) = sun_on_screen(clip_from_world, Vec3::NEG_Z, Vec3::NEG_Z).expect("the sun ahead");
        assert_eq!((at, facing), (Vec2::splat(0.5), 1.0));
        let up_right = Vec3::new(0.3, 0.3, -1.0).normalize();
        let (at, _) = sun_on_screen(clip_from_world, Vec3::NEG_Z, up_right).expect("the sun up and to the right");
        assert!(at.x > 0.5 && at.y < 0.5, "{at}");
        assert_eq!(sun_on_screen(clip_from_world, Vec3::NEG_Z, Vec3::Z), None);
        assert_eq!(sun_on_screen(clip_from_world, Vec3::NEG_Z, Vec3::new(1.0, 0.0, -0.05).normalize()), None);
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(ToneEffects as "Post" in FILE, { sun, tint, grade, lens, balance });
    }
}
