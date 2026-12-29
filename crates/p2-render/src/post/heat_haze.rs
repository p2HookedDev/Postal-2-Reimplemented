use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::Handle;
use bevy::camera::{Camera, CameraUpdateSystems};
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Has, Local, Query, Res, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::{Mat4, Vec3, Vec4};
use bevy::render::extract_component::ExtractComponent;
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId, ColorTargetState, ColorWrites, FilterMode, PipelineCache, RenderPipelineDescriptor, Sampler,
    SamplerDescriptor, ShaderStages, ShaderType, SpecializedRenderPipeline, TextureFormat, TextureId, TextureSampleType, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::{ViewDepthStencilTexture, ViewTarget};
use bevy::render::{RenderApp, RenderStartup};
use bevy::shader::Shader;
use bevy::transform::components::GlobalTransform;
use bevy::transform::TransformSystems;
use p2_host::settings::{ModernLevel, Settings};
use p2_bevy_assets::to_bevy;

use crate::FrameSteps;
use crate::effects::particle_frame::DrawnParticles;
use crate::gpu::screen_pass::{
    PassPipelineId, PassUniformOffset, PassUniforms, PassView, ScreenStep, ViewBindGroups, add_screen_pass, add_view_pass, filtered_texture_and_sampler, follow_view_pass, screen_pipeline,
    tag_pass_views, visible_depth,
};
use crate::gpu::shaders::{add_shaders, shader_handle};
use crate::modern::modern_level;
use crate::world::components::SceneView;
use crate::world::frame_facts::{FrameFacts, Glow};

const FILE: &str = "heat_haze.wesl";
const LABEL: &str = "heat haze";
const HEAT_SHADER: Handle<Shader> = shader_handle(FILE);
const SOURCES: usize = 16;
const FIRE: f32 = 0.0;
const WAVE: f32 = 1.0;
const FIRE_REACH: f32 = 72.0;
const FIRE_FADE_SECONDS: f32 = 2.0;
const WAVE_SECONDS: f32 = 0.5;
const EDGE_SLACK: f32 = 1.5;

pub(crate) struct HeatHazePlugin;

impl Plugin for HeatHazePlugin {
    fn build(&self, app: &mut App) {
        crate::gpu::stage_encoder::build(app);
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [FILE]);
        add_view_pass::<SceneHeat>(app);
        app.add_systems(PostUpdate, follow_heat.after(TransformSystems::Propagate).after(CameraUpdateSystems).after(tag_pass_views));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        add_screen_pass::<SceneHeat, HeatPipeline>(render_app);
        render_app.add_systems(RenderStartup, init_heat_pipeline).add_systems(Core3d, draw_heat.in_set(FrameSteps::Heat));
    }
}

/// Each source as the screen sees it: `places` centre uv, radius in screen heights and the depth of its near side;
/// `kinds` fire or wave, strength and a wave's progress.
#[derive(Component, ShaderType, Debug, Clone, Copy, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, PassPipelineId<Self>, PassUniformOffset<Self>))]
pub(crate) struct SceneHeat {
    look: Vec4,
    places: [Vec4; SOURCES],
    kinds: [Vec4; SOURCES],
}

#[derive(Clone, Copy)]
struct Source {
    at: Vec3,
    reach: f32,
    kind: f32,
    strength: f32,
    progress: f32,
}

struct Lens {
    view_from_world: Mat4,
    clip_from_view: Mat4,
}

impl Lens {
    fn place(&self, source: &Source) -> Option<(Vec4, f32)> {
        let eye = self.view_from_world.transform_point3(source.at);
        let distance = -eye.z;
        let near = self.clip_from_view.w_axis.z;
        if distance <= near {
            return None;
        }
        let clip = self.clip_from_view * eye.extend(1.0);
        let ndc = clip.truncate() / clip.w;
        if ndc.x.abs() > EDGE_SLACK || ndc.y.abs() > EDGE_SLACK {
            return None;
        }
        let radius = source.reach * self.clip_from_view.y_axis.y / distance * 0.5;
        let front = near / (distance - source.reach).max(near);
        Some((Vec4::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, radius, front), distance))
    }
}

fn heat(lens: &Lens, sources: &[Source], seconds: f32, aspect: f32) -> Option<SceneHeat> {
    let mut placed: Vec<(Vec4, f32, &Source)> = sources.iter().filter_map(|source| lens.place(source).map(|(place, distance)| (place, distance, source))).collect();
    if placed.is_empty() {
        return None;
    }
    placed.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut shown = SceneHeat { look: Vec4::new(seconds, placed.len().min(SOURCES) as f32, aspect, 0.0), places: [Vec4::ZERO; SOURCES], kinds: [Vec4::ZERO; SOURCES] };
    for (index, (place, _, source)) in placed.into_iter().take(SOURCES).enumerate() {
        shown.places[index] = place;
        shown.kinds[index] = Vec4::new(source.kind, source.strength, source.progress, index as f32);
    }
    Some(shown)
}

fn follow_heat(
    mut commands: Commands,
    settings: Option<Res<Settings>>,
    facts: Res<FrameFacts>,
    drawn: Option<Res<DrawnParticles>>,
    mut waves: Local<Vec<(Vec3, f32, f32)>>,
    views: Query<(Entity, &Camera, &GlobalTransform, Has<PassView>, Option<&SceneHeat>), With<SceneView>>,
) {
    let now = facts.level_time;
    waves.retain(|&(_, _, born)| (0.0..WAVE_SECONDS).contains(&(now - born)));
    waves.extend(drawn.as_deref().map_or(&[][..], |drawn| &drawn.explosions).iter().map(|blast| (Vec3::from(to_bevy(blast.at)) + facts.origin, blast.radius, now)));
    let on = modern_level(settings.as_deref(), ModernLevel::FireLight) > 0;
    let fires = facts.glows.iter().filter_map(|glow| {
        let Glow::Fire { life_left } = glow.kind else { return None };
        let strength = if life_left > 0.0 { (life_left / FIRE_FADE_SECONDS).min(1.0) } else { 1.0 };
        Some(Source { at: Vec3::from(to_bevy(glow.location)) + facts.origin, reach: FIRE_REACH, kind: FIRE, strength, progress: 0.0 })
    });
    let blasts = waves.iter().map(|&(at, reach, born)| Source { at, reach, kind: WAVE, strength: 1.0, progress: (now - born) / WAVE_SECONDS });
    let sources: Vec<Source> = if on { fires.chain(blasts).collect() } else { Vec::new() };
    for (entity, camera, transform, drawn_in, shown) in &views {
        let aspect = camera.logical_viewport_size().map_or(1.0, |size| size.x / size.y.max(1.0));
        let lens = Lens { view_from_world: transform.affine().inverse().into(), clip_from_view: camera.clip_from_view() };
        let wanted = drawn_in.then(|| heat(&lens, &sources, now, aspect)).flatten();
        follow_view_pass(commands.entity(entity), shown, wanted);
    }
}

#[derive(Resource)]
struct HeatPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen: FullscreenShader,
}

fn init_heat_pipeline(mut commands: Commands, device: Res<RenderDevice>, fullscreen: Res<FullscreenShader>) {
    let (sampled, filtering) = filtered_texture_and_sampler();
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (sampled, filtering, binding_types::uniform_buffer::<SceneHeat>(true), binding_types::texture_2d(TextureSampleType::Depth))),
    );
    let sampler = device.create_sampler(&SamplerDescriptor { label: LABEL.into(), mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, ..Default::default() });
    commands.insert_resource(HeatPipeline { layout, sampler, fullscreen: fullscreen.clone() });
}

impl SpecializedRenderPipeline for HeatPipeline {
    type Key = TextureFormat;

    fn specialize(&self, format: TextureFormat) -> RenderPipelineDescriptor {
        screen_pipeline(LABEL, &self.layout, &self.fullscreen, HEAT_SHADER, None, ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })
    }
}

fn draw_heat(
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, &PassPipelineId<SceneHeat>, &PassUniformOffset<SceneHeat>)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<HeatPipeline>,
    buffer: Res<PassUniforms<SceneHeat>>,
    mut groups: Local<ViewBindGroups<(TextureViewId, TextureId, BufferId)>>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, view_depth, id, offset) = view.into_inner();
    let (Some(render_pipeline), Some(depth), Some(uniform), Some(uniforms)) =
        (pipeline_cache.get_render_pipeline(id.0), visible_depth(view_depth), buffer.0.binding(), buffer.0.buffer().map(|uniforms| uniforms.id()))
    else {
        return;
    };
    let post = target.post_process_write();
    let bind_group = groups.get_or_make(entity, (post.source.id(), view_depth.texture().id(), uniforms), || {
        ctx.render_device().create_bind_group(LABEL, &pipeline_cache.get_bind_group_layout(&pipeline.layout), &BindGroupEntries::sequential((post.source, &pipeline.sampler, uniform, depth)))
    });
    ScreenStep { label: LABEL, pipeline: render_pipeline, bind_group }.draw_into(&mut ctx, &[post.destination], offset.0);
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/post/heat_haze.rs"]
mod tests;
