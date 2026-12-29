use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::Handle;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::Core3d;
use bevy::diagnostic::FrameCount;
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::entity::{Entity, EntityHashMap};
use bevy::ecs::prelude::{Commands, Component, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::Vec4;
use bevy::render::camera::ExtractedCamera;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId, ColorTargetState, ColorWrites, Extent3d, PipelineCache, RenderPipelineDescriptor,
    ShaderStages, ShaderType, SpecializedRenderPipeline, TextureDescriptor, TextureDimension, TextureFormat, TextureId, TextureSampleType, TextureUsages,
    TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use crate::FrameSteps;
use crate::gpu::screen_pass::{
    PassPipelineId, PassUniformOffset, PassUniforms, ScreenStep, ViewBindGroups, follow_view_pass, screen_pipeline,
};
use crate::gpu::shaders::{add_libraries, add_shaders, shader_handle};
use crate::world::components::SceneView;
use crate::world::frame_facts::FrameFacts;
use crate::gpu::screen_pass::add_screen_pass;

const FILE: &str = "motion_blur.wesl";
const LABEL: &str = "motion_blur";
const HISTORY: [&str; 2] = ["motion_blur_history_a", "motion_blur_history_b"];
const BLUR_SHADER: Handle<Shader> = shader_handle(FILE);
const UNBLURRED_FRAME_TIME: f32 = 0.1;

pub(crate) struct MotionBlurPlugin;

impl Plugin for MotionBlurPlugin {
    fn build(&self, app: &mut App) {
        crate::gpu::stage_encoder::build(app);
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_libraries(app);
        add_shaders(app, [FILE]);
        app.init_resource::<BlurMoment>()
            .add_plugins((ExtractComponentPlugin::<SceneBlur>::default(), ExtractResourcePlugin::<BlurMoment>::default()))
            .add_systems(PostUpdate, follow_blur);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        add_screen_pass::<SceneBlur, BlurPipeline>(render_app);
        render_app
            .add_systems(RenderStartup, init_blur_pipeline)
            .add_systems(Render, prepare_history.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, draw_blur.in_set(FrameSteps::Blur));
    }
}

#[derive(Component, ShaderType, Debug, Clone, Copy, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, PassPipelineId<Self>, PassUniformOffset<Self>, BlurHistory))]
pub(crate) struct SceneBlur {
    weight: Vec4,
}

#[derive(Resource, ExtractResource, Debug, Clone, Copy, Default, PartialEq)]
#[extract_app(RenderApp)]
struct BlurMoment {
    world: u64,
    level_time: f32,
}

impl BlurMoment {
    fn elapsed_since(self, last: Self) -> Option<f32> {
        (self.world == last.world && self.level_time >= last.level_time).then_some(self.level_time - last.level_time)
    }
}

fn new_frame_share(blur: p2_handoff::MotionBlur, frame_time: f32) -> f32 {
    let strength = ((1.0 - frame_time / UNBLURRED_FRAME_TIME) * blur.alpha).clamp(0.0, 1.0);
    (f32::from(blur.blur_alpha) * strength + 255.0 * (1.0 - strength)).trunc() / 255.0
}

fn follow_blur(
    mut commands: Commands,
    facts: Res<FrameFacts>,
    mut moment: ResMut<BlurMoment>,
    views: Query<(Entity, Option<&SceneBlur>), With<SceneView>>,
) {
    let share = facts.motion_blur.map(|blur| {
        let now = BlurMoment { world: facts.world_generation, level_time: facts.level_time };
        let elapsed = now.elapsed_since(*moment);
        moment.set_if_neq(now);
        elapsed.map_or(1.0, |step| new_frame_share(blur, step))
    });
    for (entity, shown) in &views {
        let wanted = share.map(|weight| SceneBlur { weight: Vec4::new(if shown.is_some() { weight } else { 1.0 }, 0.0, 0.0, 0.0) });
        follow_view_pass(commands.entity(entity), shown, wanted);
    }
}

#[derive(Component)]
pub(crate) struct BlurHistory {
    read: CachedTexture,
    write: CachedTexture,
}

struct DrawnBlur {
    frame: u32,
    written: TextureId,
    moment: BlurMoment,
}

#[derive(Default)]
struct DrawnBlurs(EntityHashMap<DrawnBlur>);

impl DrawnBlurs {
    fn hold(&self, view: Entity, read: TextureId, frame: u32, moment: BlurMoment) -> bool {
        self.0.get(&view).is_some_and(|last| {
            last.frame.wrapping_add(1) == frame && last.written == read && moment.elapsed_since(last.moment).is_some()
        })
    }

    fn record(&mut self, view: Entity, drawn: DrawnBlur) {
        self.0.retain(|_, last| last.frame == drawn.frame || last.frame.wrapping_add(1) == drawn.frame);
        self.0.insert(view, drawn);
    }
}

fn prepare_history(
    mut commands: Commands,
    mut cache: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    frames: Res<FrameCount>,
    views: Query<(Entity, &ExtractedCamera, &ExtractedView), With<SceneBlur>>,
) {
    for (entity, camera, view) in &views {
        let Some(size) = camera.physical_target_size.filter(|size| size.x > 0 && size.y > 0) else {
            commands.entity(entity).remove::<BlurHistory>();
            continue;
        };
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

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn draw_blur(
    view: ViewQuery<(&ViewTarget, &BlurHistory, &PassPipelineId<SceneBlur>, &PassUniformOffset<SceneBlur>)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<BlurPipeline>,
    buffer: Res<PassUniforms<SceneBlur>>,
    frames: Res<FrameCount>,
    moment: Res<BlurMoment>,
    mut drawn: Local<DrawnBlurs>,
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
    // A frame mixed with itself is unchanged, so unwritten or stale history never shows.
    let before = if drawn.hold(entity, history.read.texture.id(), frames.0, *moment) { &history.read.default_view } else { post.source };
    let history_slot = &mut groups[usize::from(frames.0.is_multiple_of(2))];
    let bind_group = history_slot.get_or_make(entity, (post.source.id(), before.id(), uniforms), || {
        ctx.render_device().create_bind_group(
            LABEL,
            &pipeline_cache.get_bind_group_layout(&pipeline.layout),
            &BindGroupEntries::sequential((post.source, before, uniform)),
        )
    });
    ScreenStep { label: LABEL, pipeline: render_pipeline, bind_group }.draw_into(&mut ctx, &[post.destination, &history.write.default_view], offset.0);
    drawn.record(entity, DrawnBlur { frame: frames.0, written: history.write.texture.id(), moment: *moment });
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/post/motion_blur.rs"]
mod tests;
