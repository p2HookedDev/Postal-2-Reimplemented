use std::marker::PhantomData;

use bevy::app::{App, Plugin, PostUpdate, SubApp};
use bevy::asset::Handle;
use bevy::camera::Camera;
use bevy::color::LinearRgba;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::ecs::entity::{Entity, EntityHashMap};
use bevy::ecs::prelude::{Commands, Component, Has, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::EntityCommands;
use bevy::math::UVec2;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::encase;
use bevy::render::render_resource::encase::internal::WriteInto;
use bevy::render::render_resource::binding_types;
use bevy::render::render_resource::{BindGroupLayoutEntryBuilder, SamplerBindingType, Texture, TextureSampleType, TextureViewDescriptor, TextureViewDimension};
use bevy::render::render_resource::{
    BindGroup, BindGroupLayoutDescriptor, CachedRenderPipelineId, ColorTargetState, CommandEncoder, DynamicUniformBuffer, Extent3d, FragmentState, Operations,
    PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, ShaderType, SpecializedRenderPipeline,
    SpecializedRenderPipelines, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages, TextureView,
};
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::view::{ExtractedView, Msaa};
use bevy::render::camera::ExtractedCamera;
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderSystems};
use bevy::shader::Shader;

use crate::world::components::SceneView;

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct PassView;

struct PassViewPlugin;

impl Plugin for PassViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, tag_pass_views);
    }
}

pub(crate) fn add_view_pass<T: ExtractComponent<RenderApp>>(app: &mut App) {
    if !app.is_plugin_added::<PassViewPlugin>() {
        app.add_plugins(PassViewPlugin);
    }
    app.add_plugins(ExtractComponentPlugin::<T>::default());
}

pub(crate) fn tag_pass_views(mut commands: Commands, views: Query<(Entity, &Camera, &Msaa, Has<DepthPrepass>, Option<&PassView>), With<SceneView>>) {
    for (entity, camera, msaa, depth, tagged) in &views {
        let drawn_in = camera.is_active && matches!(msaa, Msaa::Off) && depth;
        follow_view_pass(commands.entity(entity), tagged, drawn_in.then_some(PassView));
    }
}

pub(crate) fn follow_view_pass<T: Component + PartialEq>(mut view: EntityCommands, shown: Option<&T>, wanted: Option<T>) {
    match wanted {
        Some(wanted) if shown != Some(&wanted) => {
            view.insert(wanted);
        }
        None if shown.is_some() => {
            view.remove::<T>();
        }
        _ => {}
    }
}

pub(crate) fn shader_bytes<T: ShaderType + WriteInto + ?Sized>(value: &T) -> Vec<u8> {
    let mut bytes = encase::StorageBuffer::new(Vec::new());
    match bytes.write(value) {
        Ok(()) => bytes.into_inner(),
        Err(error) => {
            bevy::log::error_once!("a shader buffer was left empty: {error}");
            Vec::new()
        }
    }
}

#[derive(Resource)]
pub(crate) struct PassUniforms<T: ShaderType + WriteInto + Send + Sync + 'static>(pub DynamicUniformBuffer<T>);

impl<T: ShaderType + WriteInto + Send + Sync + 'static> Default for PassUniforms<T> {
    fn default() -> Self {
        Self(DynamicUniformBuffer::default())
    }
}

#[derive(Component)]
pub(crate) struct PassUniformOffset<T: Send + Sync + 'static>(pub u32, PhantomData<fn() -> T>);

pub(crate) fn prepare_pass_uniforms<T: Component + ShaderType + WriteInto>(
    mut commands: Commands,
    views: Query<(Entity, &T, Option<&PassUniformOffset<T>>), With<ExtractedView>>,
    mut buffer: ResMut<PassUniforms<T>>,
    mut written: Local<Vec<(Entity, Vec<u8>)>>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    let now: Vec<(Entity, Vec<u8>)> = views.iter().map(|(view, uniform, _)| (view, shader_bytes(uniform))).collect();
    if buffer.0.buffer().is_some() && views.iter().all(|(_, _, offset)| offset.is_some()) && now == *written {
        return;
    }
    *written = now;
    let Some(mut writer) = buffer.0.get_writer(views.iter().len(), &render_device, &render_queue) else {
        written.clear();
        return;
    };
    for (view, uniform, shown) in &views {
        let offset = writer.write(uniform);
        if shown.is_none_or(|shown| shown.0 != offset) {
            commands.entity(view).insert(PassUniformOffset::<T>(offset, PhantomData));
        }
    }
}

#[derive(Component)]
pub(crate) struct PassPipelineId<T: Send + Sync + 'static>(pub CachedRenderPipelineId, PhantomData<fn() -> T>);

pub(crate) fn prepare_pass_pipelines<T: Component, P: Resource + SpecializedRenderPipeline<Key = TextureFormat>>(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<P>>,
    pipeline: Res<P>,
    views: Query<(Entity, &ExtractedView, Option<&PassPipelineId<T>>, Has<T>), With<ExtractedCamera>>,
) {
    for (entity, view, shown, drawn) in &views {
        let id = pipelines.specialize(&pipeline_cache, &pipeline, view.target_format);
        if drawn && shown.is_none_or(|shown| shown.0 != id) {
            commands.entity(entity).insert(PassPipelineId::<T>(id, PhantomData));
        }
    }
}

pub(crate) fn add_screen_pass<T, P>(render_app: &mut SubApp)
where
    T: Component + ShaderType + WriteInto + Send + Sync + 'static,
    P: Resource + SpecializedRenderPipeline<Key = TextureFormat>,
{
    render_app
        .init_gpu_resource::<PassUniforms<T>>()
        .init_gpu_resource::<SpecializedRenderPipelines<P>>()
        .add_systems(Render, prepare_pass_pipelines::<T, P>.in_set(RenderSystems::Prepare))
        .add_systems(Render, prepare_pass_uniforms::<T>.in_set(RenderSystems::PrepareResources));
}
pub(crate) fn screen_pipeline(
    label: &'static str,
    layout: &BindGroupLayoutDescriptor,
    fullscreen: &FullscreenShader,
    shader: Handle<Shader>,
    entry_point: Option<&'static str>,
    target: ColorTargetState,
) -> RenderPipelineDescriptor {
    RenderPipelineDescriptor {
        label: Some(label.into()),
        layout: vec![layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState { shader, entry_point: entry_point.map(Into::into), targets: vec![Some(target)], ..Default::default() }),
        ..Default::default()
    }
}

pub(crate) struct ViewBindGroups<K, G = BindGroup>(EntityHashMap<[Option<(K, G)>; 2]>);

impl<K, G> Default for ViewBindGroups<K, G> {
    fn default() -> Self {
        Self(EntityHashMap::default())
    }
}

impl<K: PartialEq, G> ViewBindGroups<K, G> {
    pub(crate) fn get_or_make(&mut self, view: Entity, key: K, make: impl FnOnce() -> G) -> &G {
        let held = |slot: &Option<(K, G)>, key: &K| slot.as_ref().is_some_and(|(cached, _)| cached == key);
        use p2_host::frame_stats::{Stat, add};
        // Camera entities can disappear on travel, so bound the views that retain GPU handles.
        if self.0.len() >= 32 && !self.0.contains_key(&view) {
            self.0.clear();
        }
        let slots = self.0.entry(view).or_default();
        if !held(&slots[0], &key) {
            slots.swap(0, 1);
            if !held(&slots[0], &key) {
                slots[0] = None;
            }
        }
        add(if slots[0].is_some() { Stat::ScreenHits } else { Stat::ScreenMisses }, 1);
        &slots[0].get_or_insert_with(|| (key, make())).1
    }
}

fn half_size(full: UVec2) -> UVec2 {
    (full + UVec2::ONE) / 2
}

pub(crate) fn half_viewport(view: &ExtractedView) -> Option<UVec2> {
    let size = UVec2::new(view.viewport.z, view.viewport.w);
    (size.min_element() > 0).then(|| half_size(size))
}

pub(crate) fn mip_view(texture: &Texture, label: &'static str, layer: u32, mip: u32) -> TextureView {
    texture.create_view(&TextureViewDescriptor {
        label: Some(label),
        dimension: Some(TextureViewDimension::D2),
        base_mip_level: mip,
        mip_level_count: Some(1),
        base_array_layer: layer,
        array_layer_count: Some(1),
        ..Default::default()
    })
}

pub(crate) fn quarter_viewport(view: &ExtractedView) -> Option<UVec2> {
    half_viewport(view).map(half_size)
}

pub(crate) fn half_texture(cache: &mut TextureCache, render_device: &RenderDevice, label: &'static str, format: TextureFormat, size: UVec2) -> CachedTexture {
    cache.get(
        render_device,
        TextureDescriptor {
            label: Some(label),
            size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
    )
}

pub(crate) struct ScreenStep<'a> {
    pub(crate) label: &'static str,
    pub(crate) pipeline: &'a RenderPipeline,
    pub(crate) bind_group: &'a BindGroup,
}

fn color_targets<'v>(targets: &[&'v TextureView]) -> Vec<Option<RenderPassColorAttachment<'v>>> {
    targets.iter().map(|&view| Some(RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: Operations::default() })).collect()
}

fn screen_pass<'d>(label: &'d str, attachments: &'d [Option<RenderPassColorAttachment<'d>>]) -> RenderPassDescriptor<'d> {
    RenderPassDescriptor { label: Some(label), color_attachments: attachments, depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None }
}

impl<'a> ScreenStep<'a> {
    fn draw<'w>(self, pass: &mut TrackedRenderPass<'w>, blend_constant: Option<LinearRgba>, offset: u32)
    where
        'a: 'w,
    {
        pass.set_render_pipeline(self.pipeline);
        pass.set_bind_group(0, self.bind_group, &[offset]);
        if let Some(constant) = blend_constant {
            pass.set_blend_constant(constant);
        }
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn draw_into(self, ctx: &mut RenderContext<'_, '_>, targets: &[&TextureView], offset: u32) {
        let diagnostics = ctx.diagnostic_recorder();
        let diagnostics = diagnostics.as_deref();
        let span = diagnostics.time_span(ctx.command_encoder(), self.label);
        {
            let attachments = color_targets(targets);
            let mut pass = ctx.begin_tracked_render_pass(screen_pass(self.label, &attachments));
            self.draw(&mut pass, None, offset);
        }
        span.end(ctx.command_encoder());
    }

    pub(crate) fn record(self, render_device: &RenderDevice, encoder: &mut CommandEncoder, targets: &[&TextureView], blend_constant: Option<LinearRgba>, offset: u32) {
        let attachments = color_targets(targets);
        let mut pass = TrackedRenderPass::new(render_device, encoder.begin_render_pass(&screen_pass(self.label, &attachments)));
        self.draw(&mut pass, blend_constant, offset);
    }
}

pub(crate) fn filtered_texture_and_sampler() -> (BindGroupLayoutEntryBuilder, BindGroupLayoutEntryBuilder) {
    (binding_types::texture_2d(TextureSampleType::Float { filterable: true }), binding_types::sampler(SamplerBindingType::Filtering))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::change_detection::DetectChanges;
    use bevy::ecs::world::World;

    #[test]
    fn bindings_survive_repeated_targets_and_stay_scoped_to_the_view() {
        let mut world = World::new();
        let a = world.spawn_empty().id();
        let b = world.spawn_empty().id();
        let mut groups = ViewBindGroups::default();
        let mut builds = 0;
        for (view, key, expected) in [(a, 1, 1), (a, 2, 2), (a, 2, 2), (a, 1, 1), (b, 1, 3), (a, 3, 4), (a, 2, 5)] {
            let built = groups.get_or_make(view, key, || { builds += 1; builds });
            assert_eq!(*built, expected);
        }
        for _ in 0..64 {
            groups.get_or_make(world.spawn_empty().id(), 1, || 0);
        }
        assert!(groups.0.len() <= 32);
    }

    #[test]
    fn half_size_covers_odd_sides() {
        assert_eq!(half_size(UVec2::new(1921, 1080)), UVec2::new(961, 540));
        assert_eq!(half_size(UVec2::ONE), UVec2::ONE);
    }

    #[derive(Component, Debug, Clone, Copy, PartialEq)]
    struct Pass(u8);

    fn follow(world: &mut World, view: Entity, wanted: Option<Pass>) -> bool {
        world.clear_trackers();
        let shown = world.get::<Pass>(view).copied();
        follow_view_pass(world.commands().entity(view), shown.as_ref(), wanted);
        world.flush();
        world.entity(view).get_ref::<Pass>().is_some_and(|pass| pass.is_changed())
    }

    #[test]
    fn a_view_pass_is_written_only_when_it_changes_and_taken_off_when_unwanted() {
        let mut world = World::new();
        let view = world.spawn_empty().id();
        assert!(follow(&mut world, view, Some(Pass(1))));
        assert!(!follow(&mut world, view, Some(Pass(1))), "the same pass is not written again");
        assert!(follow(&mut world, view, Some(Pass(2))));
        assert_eq!(world.get::<Pass>(view), Some(&Pass(2)));
        follow(&mut world, view, None);
        assert_eq!(world.get::<Pass>(view), None);
        follow(&mut world, view, None);
        assert_eq!(world.get::<Pass>(view), None);
    }
}
