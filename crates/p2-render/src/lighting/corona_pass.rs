use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{AssetId, Handle};
use bevy::camera::visibility::{InheritedVisibility, VisibilitySystems};
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::math::{Vec3, Vec4};
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferId, BufferInitDescriptor, BufferUsages, CachedRenderPipelineId,
    ColorTargetState, ColorWrites, Extent3d, FragmentState, LoadOp, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor,
    SamplerBindingType, SamplerId, ShaderStages, ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines, StoreOp, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureViewId, VertexState, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, GpuImage, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::transform::TransformSystems;
use bevy::transform::components::GlobalTransform;

use crate::FrameSteps;
use crate::gpu::screen_pass::{ViewBindGroups, follow_view_pass, screen_pipeline, shader_bytes};
use crate::gpu::shaders::{add_shaders, shader_handle};
use crate::gpu::stage_encoder::{AfterTonemap, StageEncoder};
use crate::lighting::coronas::{CoronaColor, CoronaLook};
use crate::world::components::SceneView;

const FILE: &str = "corona.wesl";
const LABEL: &str = "coronas";
const COMPOSITE_LABEL: &str = "coronas_composite";
const CORONA_SHADER: Handle<Shader> = shader_handle(FILE);
const CANVAS_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const ADD: BlendState = BlendState {
    color: BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
    alpha: BlendComponent::REPLACE,
};

pub(crate) struct CoronaPassPlugin;

impl Plugin for CoronaPassPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        crate::gpu::stage_encoder::build(app);
        add_shaders(app, [FILE]);
        app.add_plugins(ExtractComponentPlugin::<CoronaQuads>::default())
            .add_systems(PostUpdate, follow_coronas.after(TransformSystems::Propagate).after(VisibilitySystems::VisibilityPropagate));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_gpu_resource::<SpecializedRenderPipelines<CoronaPipeline>>()
            .add_systems(RenderStartup, init_corona_pipeline)
            .add_systems(Render, prepare_canvas.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, add_coronas.in_set(FrameSteps::Coronas));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
pub(crate) struct CoronaQuad {
    center: Vec4,
    right: Vec4,
    up: Vec4,
    color: Vec4,
}

impl CoronaQuad {
    fn new(place: &GlobalTransform, color: [f32; 3]) -> Self {
        let center = place.translation();
        let half_axis = |x, y| (place.transform_point(Vec3::new(x, y, 0.0)) - center).extend(0.0);
        Self { center: center.extend(1.0), right: half_axis(0.5, 0.0), up: half_axis(0.0, 0.5), color: Vec3::from(color).extend(1.0) }
    }
}

#[derive(Component, Clone, Debug, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, CoronaCanvas))]
pub(crate) struct CoronaQuads {
    quads: Vec<CoronaQuad>,
    runs: Vec<(AssetId<Image>, u32)>,
}

fn corona_quads(mut shown: Vec<(AssetId<Image>, CoronaQuad)>) -> Option<CoronaQuads> {
    if shown.is_empty() {
        return None;
    }
    shown.sort_by_key(|&(image, _)| image);
    let runs = shown.chunk_by(|a, b| a.0 == b.0).scan(0, |end, run| {
        *end += run.len() as u32;
        Some((run[0].0, *end))
    });
    Some(CoronaQuads { runs: runs.collect(), quads: shown.into_iter().map(|(_, quad)| quad).collect() })
}

fn follow_coronas(
    mut commands: Commands,
    coronas: Query<(&CoronaLook, &CoronaColor, &GlobalTransform, &InheritedVisibility)>,
    views: Query<(Entity, Option<&CoronaQuads>), With<SceneView>>,
) {
    let shown = coronas.iter().filter(|(.., visible)| visible.get()).map(|(look, color, place, _)| (look.image.id(), CoronaQuad::new(place, color.0)));
    let wanted = corona_quads(shown.collect());
    for (entity, drawn) in &views {
        follow_view_pass(commands.entity(entity), drawn, wanted.clone());
    }
}

#[derive(Resource)]
struct CoronaPipeline {
    quads: BindGroupLayoutDescriptor,
    composite: BindGroupLayoutDescriptor,
    fullscreen: FullscreenShader,
}

fn init_corona_pipeline(mut commands: Commands, fullscreen: Res<FullscreenShader>) {
    let quads = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                binding_types::uniform_buffer::<ViewUniform>(true),
                binding_types::storage_buffer_read_only_sized(false, None),
                binding_types::texture_2d(TextureSampleType::Float { filterable: true }),
                binding_types::sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let unfiltered = TextureSampleType::Float { filterable: false };
    let composite = BindGroupLayoutDescriptor::new(
        COMPOSITE_LABEL,
        &BindGroupLayoutEntries::with_indices(ShaderStages::FRAGMENT, ((4, binding_types::texture_2d(unfiltered)), (5, binding_types::texture_2d(unfiltered)))),
    );
    commands.insert_resource(CoronaPipeline { quads, composite, fullscreen: fullscreen.clone() });
}

impl SpecializedRenderPipeline for CoronaPipeline {
    type Key = Option<TextureFormat>;

    fn specialize(&self, view_format: Option<TextureFormat>) -> RenderPipelineDescriptor {
        let Some(format) = view_format else {
            return RenderPipelineDescriptor {
                label: Some(LABEL.into()),
                layout: vec![self.quads.clone()],
                vertex: VertexState { shader: CORONA_SHADER, entry_point: Some("vertex".into()), ..Default::default() },
                fragment: Some(FragmentState {
                    shader: CORONA_SHADER,
                    entry_point: Some("quad".into()),
                    targets: vec![Some(ColorTargetState { format: CANVAS_FORMAT, blend: Some(ADD), write_mask: ColorWrites::ALL })],
                    ..Default::default()
                }),
                ..Default::default()
            };
        };
        screen_pipeline(COMPOSITE_LABEL, &self.composite, &self.fullscreen, CORONA_SHADER, Some("composite"), ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })
    }
}

#[derive(Component)]
pub(crate) struct CoronaCanvas {
    quads_pipeline: CachedRenderPipelineId,
    composite: CachedRenderPipelineId,
    canvas: CachedTexture,
    quads: Buffer,
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn prepare_canvas(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<CoronaPipeline>>,
    pipeline: Res<CoronaPipeline>,
    mut cache: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    views: Query<(Entity, &ExtractedCamera, &ExtractedView, &CoronaQuads, Option<&CoronaCanvas>)>,
    scene_views: Query<&ExtractedView, With<crate::world::world_pass::WorldCamera>>,
    compiling: Option<Res<crate::gpu::compiling::CompilingPipelines>>,
) {
    if compiling.is_some_and(|state| !state.shown()) {
        for view in &scene_views {
            pipelines.specialize(&pipeline_cache, &pipeline, None);
            pipelines.specialize(&pipeline_cache, &pipeline, Some(view.target_format));
        }
    }
    for (entity, camera, view, coronas, prepared) in &views {
        let Some(size) = camera.physical_target_size else { continue };
        let canvas = cache.get(
            &device,
            TextureDescriptor {
                label: Some(LABEL),
                size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: CANVAS_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        let bytes = shader_bytes(&coronas.quads);
        let quads = match prepared.filter(|prepared| prepared.quads.size() >= bytes.len() as u64) {
            Some(prepared) => {
                queue.write_buffer(&prepared.quads, 0, &bytes);
                prepared.quads.clone()
            }
            None => device.create_buffer_with_data(&BufferInitDescriptor { label: Some(LABEL), contents: &bytes, usage: BufferUsages::STORAGE | BufferUsages::COPY_DST }),
        };
        let quads_pipeline = pipelines.specialize(&pipeline_cache, &pipeline, None);
        let composite = pipelines.specialize(&pipeline_cache, &pipeline, Some(view.target_format));
        commands.entity(entity).insert(CoronaCanvas { quads_pipeline, composite, canvas, quads });
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn add_coronas(
    view: ViewQuery<(&ViewTarget, &ExtractedCamera, &ViewUniformOffset, &CoronaQuads, &CoronaCanvas)>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<CoronaPipeline>,
    view_uniforms: Res<ViewUniforms>,
    images: Res<RenderAssets<GpuImage>>,
    mut run_groups: Local<ViewBindGroups<(BufferId, BufferId, Vec<(TextureViewId, SamplerId)>), Vec<BindGroup>>>,
    mut composite_groups: Local<ViewBindGroups<(TextureViewId, TextureViewId)>>,
    mut after_tonemap: ResMut<StageEncoder<AfterTonemap>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, camera, offset, coronas, prepared) = view.into_inner();
    let (Some(add_quads), Some(composite), Some(uniform), Some(uniforms)) = (
        pipeline_cache.get_render_pipeline(prepared.quads_pipeline),
        pipeline_cache.get_render_pipeline(prepared.composite),
        view_uniforms.uniforms.binding(),
        view_uniforms.uniforms.buffer().map(|buffer| buffer.id()),
    ) else {
        return;
    };
    let device = ctx.render_device();
    let starts = std::iter::once(0).chain(coronas.runs.iter().map(|&(_, end)| end));
    let runs: Vec<_> = coronas.runs.iter().zip(starts).filter_map(|(&(image, end), start)| Some((images.get(image)?, start..end))).collect();
    let key = (uniforms, prepared.quads.id(), runs.iter().map(|(image, _)| (image.texture_view.id(), image.sampler.id())).collect());
    let groups = run_groups.get_or_make(entity, key, || {
        let layout = pipeline_cache.get_bind_group_layout(&pipeline.quads);
        runs.iter()
            .map(|(image, _)| {
                let entries = BindGroupEntries::sequential((uniform.clone(), prepared.quads.as_entire_binding(), &image.texture_view, &image.sampler));
                device.create_bind_group(LABEL, &layout, &entries)
            })
            .collect()
    });
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = after_tonemap.encoder(device);
    let span = diagnostics.time_span(encoder, LABEL);
    {
        let clear = Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store };
        let mut pass = TrackedRenderPass::new(
            device,
            encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some(LABEL),
                color_attachments: &[Some(RenderPassColorAttachment { view: &prepared.canvas.default_view, depth_slice: None, resolve_target: None, ops: clear })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }),
        );
        if let Some(viewport) = camera.viewport.as_ref() {
            pass.set_camera_viewport(viewport);
        }
        pass.set_render_pipeline(add_quads);
        for (group, (_, range)) in groups.iter().zip(&runs) {
            pass.set_bind_group(0, group, &[offset.offset]);
            pass.draw(0..6, range.clone());
        }
    }
    let post = target.post_process_write();
    let group = composite_groups.get_or_make(entity, (post.source.id(), prepared.canvas.default_view.id()), || {
        let entries = BindGroupEntries::with_indices(((4, post.source), (5, &prepared.canvas.default_view)));
        device.create_bind_group(COMPOSITE_LABEL, &pipeline_cache.get_bind_group_layout(&pipeline.composite), &entries)
    });
    {
        let mut pass = TrackedRenderPass::new(
            device,
            encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some(COMPOSITE_LABEL),
                color_attachments: &[Some(RenderPassColorAttachment { view: post.destination, depth_slice: None, resolve_target: None, ops: Operations::default() })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }),
        );
        pass.set_render_pipeline(composite);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
    span.end(encoder);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::uuid::Uuid;

    #[test]
    fn quads_group_by_texture_and_each_run_ends_where_the_next_starts() {
        let [first, second] = [1, 2].map(|n| AssetId::<Image>::Uuid { uuid: Uuid::from_u128(n) });
        let place = GlobalTransform::from_translation(Vec3::new(1.0, 2.0, 3.0));
        let quad = |red| CoronaQuad::new(&place, [red, 0.0, 0.0]);
        let drawn = corona_quads(vec![(second, quad(0.1)), (first, quad(0.2)), (second, quad(0.3))]).expect("three coronas");
        assert_eq!(drawn.runs, [(first, 1), (second, 3)]);
        assert_eq!(drawn.quads[0].color.x, 0.2);
        assert_eq!(drawn.quads[0].right, Vec4::new(0.5, 0.0, 0.0, 0.0));
        assert!(corona_quads(Vec::new()).is_none());
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(CoronaQuad as "Quad" in FILE, { center, right, up, color });
    }
}
