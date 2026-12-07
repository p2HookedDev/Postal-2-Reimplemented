use bevy::anti_alias::contrast_adaptive_sharpening::cas;
use bevy::anti_alias::fxaa::fxaa;
use bevy::anti_alias::smaa::smaa;
use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::Handle;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::diagnostic::FrameCount;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::Vec4;
use bevy::render::camera::ExtractedCamera;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId, ColorTargetState, ColorWrites, Extent3d, PipelineCache, RenderPipelineDescriptor,
    ShaderStages, ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use crate::gpu::screen_pass::{
    PassPipelineId, PassUniformOffset, PassUniforms, ScreenStep, ViewBindGroups, follow_view_pass, prepare_pass_pipelines, prepare_pass_uniforms, screen_pipeline,
};
use crate::gpu::shaders::{add_libraries, add_shaders, shader_handle};
use crate::world::components::SceneView;
use crate::world::frame_facts::FrameFacts;

const FILE: &str = "motion_blur.wesl";
const LABEL: &str = "motion_blur";
const HISTORY: [&str; 2] = ["motion_blur_history_a", "motion_blur_history_b"];
const BLUR_SHADER: Handle<Shader> = shader_handle(FILE);
const UNBLURRED_FRAME_TIME: f32 = 0.1;

pub(crate) struct MotionBlurPlugin;

impl Plugin for MotionBlurPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_libraries(app);
        add_shaders(app, [FILE]);
        app.add_plugins(ExtractComponentPlugin::<SceneBlur>::default()).add_systems(PostUpdate, follow_blur);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_gpu_resource::<PassUniforms<SceneBlur>>()
            .init_gpu_resource::<SpecializedRenderPipelines<BlurPipeline>>()
            .add_systems(RenderStartup, init_blur_pipeline)
            .add_systems(Render, prepare_pass_pipelines::<SceneBlur, BlurPipeline>.in_set(RenderSystems::Prepare))
            .add_systems(Render, (prepare_history, prepare_pass_uniforms::<SceneBlur>).in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, draw_blur.in_set(Core3dSystems::PostProcess).after(fxaa).after(smaa).after(cas));
    }
}

#[derive(Component, ShaderType, Debug, Clone, Copy, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, PassPipelineId<Self>, PassUniformOffset<Self>, BlurHistory))]
pub(crate) struct SceneBlur {
    weight: Vec4,
}

/// Retail's weight: `BlurAlpha` at full strength, weaker as frames take longer, rounded to a whole byte.
fn new_frame_share(blur: p2_vm::MotionBlur, frame_time: f32) -> f32 {
    let strength = ((1.0 - frame_time / UNBLURRED_FRAME_TIME) * blur.alpha).clamp(0.0, 1.0);
    (f32::from(blur.blur_alpha) * strength + 255.0 * (1.0 - strength)).trunc() / 255.0
}

fn follow_blur(mut commands: Commands, facts: Res<FrameFacts>, views: Query<(Entity, Option<&SceneBlur>), With<SceneView>>, mut last_time: Local<Option<f32>>) {
    let share = facts.motion_blur.map(|blur| last_time.map_or(1.0, |last| new_frame_share(blur, facts.level_time - last)));
    *last_time = facts.motion_blur.map(|_| facts.level_time);
    for (entity, shown) in &views {
        follow_view_pass(commands.entity(entity), shown, share.map(|share| SceneBlur { weight: Vec4::new(share, 0.0, 0.0, 0.0) }));
    }
}

#[derive(Component)]
pub(crate) struct BlurHistory {
    read: CachedTexture,
    write: CachedTexture,
}

fn prepare_history(
    mut commands: Commands,
    mut cache: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    frames: Res<FrameCount>,
    views: Query<(Entity, &ExtractedCamera, &ExtractedView), With<SceneBlur>>,
) {
    for (entity, camera, view) in &views {
        let Some(size) = camera.physical_target_size else { continue };
        let [first, second] = HISTORY.map(|label| {
            cache.get(
                &device,
                TextureDescriptor {
                    label: Some(label),
                    size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: view.target_format,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
        });
        let (read, write) = if frames.0.is_multiple_of(2) { (first, second) } else { (second, first) };
        commands.entity(entity).insert(BlurHistory { read, write });
    }
}

#[derive(Resource)]
struct BlurPipeline {
    layout: BindGroupLayoutDescriptor,
    fullscreen: FullscreenShader,
}

fn init_blur_pipeline(mut commands: Commands, fullscreen: Res<FullscreenShader>) {
    let texture = || binding_types::texture_2d(TextureSampleType::Float { filterable: false });
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture(), texture(), binding_types::uniform_buffer::<SceneBlur>(true))),
    );
    commands.insert_resource(BlurPipeline { layout, fullscreen: fullscreen.clone() });
}

impl SpecializedRenderPipeline for BlurPipeline {
    type Key = TextureFormat;

    fn specialize(&self, format: TextureFormat) -> RenderPipelineDescriptor {
        let target = ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL };
        let mut descriptor = screen_pipeline(LABEL, &self.layout, &self.fullscreen, BLUR_SHADER, None, target.clone());
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.targets.push(Some(target));
        }
        descriptor
    }
}

fn draw_blur(
    view: ViewQuery<(&ViewTarget, &BlurHistory, &PassPipelineId<SceneBlur>, &PassUniformOffset<SceneBlur>)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<BlurPipeline>,
    buffer: Res<PassUniforms<SceneBlur>>,
    frames: Res<FrameCount>,
    mut groups: Local<[ViewBindGroups<(TextureViewId, TextureViewId, BufferId)>; 2]>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, history, id, offset) = view.into_inner();
    let (Some(render_pipeline), Some(uniform), Some(uniforms)) =
        (pipeline_cache.get_render_pipeline(id.0), buffer.0.binding(), buffer.0.buffer().map(|uniforms| uniforms.id()))
    else {
        return;
    };
    let post = target.post_process_write();
    let history_slot = &mut groups[usize::from(frames.0.is_multiple_of(2))];
    let bind_group = history_slot.get_or_make(entity, (post.source.id(), history.read.default_view.id(), uniforms), || {
        ctx.render_device().create_bind_group(
            LABEL,
            &pipeline_cache.get_bind_group_layout(&pipeline.layout),
            &BindGroupEntries::sequential((post.source, &history.read.default_view, uniform)),
        )
    });
    ScreenStep { label: LABEL, pipeline: render_pipeline, bind_group }.draw_into(&mut ctx, &[post.destination, &history.write.default_view], offset.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_frame_takes_retails_byte_share_by_frame_time() {
        let bullet_time = p2_vm::MotionBlur { blur_alpha: 128, alpha: 1.0 };
        assert_eq!(new_frame_share(bullet_time, 1.0 / 60.0), 149.0 / 255.0);
        assert_eq!(new_frame_share(bullet_time, 0.0), 128.0 / 255.0);
        assert_eq!(new_frame_share(bullet_time, 0.1), 1.0);
        assert_eq!(new_frame_share(bullet_time, 0.5), 1.0);
        assert_eq!(new_frame_share(p2_vm::MotionBlur { blur_alpha: 128, alpha: 0.0 }, 0.0), 1.0);
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(SceneBlur as "Blur" in FILE, { weight });
    }
}
