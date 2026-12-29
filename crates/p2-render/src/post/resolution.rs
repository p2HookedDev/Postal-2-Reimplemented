//! Resolve the post-processed world into the native overlay stack before its first draw.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use bevy::app::{App, Plugin};
use bevy::camera::{Camera, CameraOutputMode, Hdr, RenderTarget, Viewport};
use bevy::color::LinearRgba;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::prelude::{Component, Query, Res, ResMut, Resource, With, Without};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::SystemParam;
use bevy::math::UVec2;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState, ColorWrites, FilterMode, LoadOp, PipelineCache,
    RenderPassDescriptor, Sampler, SamplerDescriptor, ShaderStages, TextureFormat, TextureViewId,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::{Msaa, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::window::WindowRef;
use p2_host::settings::Settings;

use crate::FrameSteps;
use crate::gpu::screen_pass::{ViewBindGroups, filtered_texture_and_sampler, screen_pipeline};
use crate::gpu::shaders::{add_shaders, shader_handle};
use crate::hud::overlay_route::HUD_SLOT;
use crate::world::view::{HudCamera, OverlayCamera, SceneView};

const FILE: &str = "world_resolve.wesl";
const LABEL: &str = "world resolve";
const FORMAT: TextureFormat = TextureFormat::Rgba16Float;
// Supersampling multiplies the cost of the full G-buffer and post chain.
const MAX_SUPERSAMPLED_PIXELS: u64 = 4096 * 4096;

pub(crate) struct WorldScalePlugin;

impl Plugin for WorldScalePlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [FILE]);
        let support = Support::default();
        app.insert_resource(support.clone()).add_plugins(ExtractComponentPlugin::<ScaledScene>::default());
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.insert_resource(support)
            .init_gpu_resource::<Resolve>()
            .add_systems(RenderStartup, |support: Res<Support>| support.0.ready_limit.store(0, Ordering::Release))
            .add_systems(Render, prepare_world_resolve.in_set(RenderSystems::Queue))
            .add_systems(Core3d, resolve.after(Core3dSystems::PostProcess).before(FrameSteps::CarriedSlots));
    }
}

#[derive(Default)]
struct PipelineState {
    requested: AtomicBool,
    ready_limit: AtomicU32,
}

#[derive(Resource, Clone, Default)]
struct Support(Arc<PipelineState>);

#[cfg(test)]
pub(crate) fn test_device_limit(app: &mut App, limit: u32) {
    let support = Support::default();
    support.0.ready_limit.store(limit, Ordering::Release);
    app.insert_resource(support);
}

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug, ExtractComponent)]
#[extract_app(RenderApp)]
pub(crate) struct ScaledScene {
    pub(crate) size: UVec2,
    origin: UVec2,
    extent: UVec2,
}

impl ScaledScene {
    pub(super) fn new(area: &Viewport, percent: u32, limit: u32) -> Option<Self> {
        let extent = area.physical_size;
        if percent == 100 || extent.min_element() == 0 || limit == 0 {
            return None;
        }
        let scaled = |n: u32| ((u64::from(n) * u64::from(percent) + 50) / 100).max(1);
        let (x, y) = (scaled(extent.x), scaled(extent.y));
        if x.max(y) > u64::from(limit) || (percent > 100 && x * y > MAX_SUPERSAMPLED_PIXELS) {
            return None;
        }
        let size = UVec2::new(x as u32, y as u32);
        (size != extent).then_some(Self { size, origin: area.physical_position, extent })
    }

    pub(super) fn supersampled(self) -> bool {
        self.size.cmpgt(self.extent).any()
    }

    fn destination(self, window: UVec2) -> Option<Viewport> {
        let size = self.extent.min(window.saturating_sub(self.origin));
        (size.min_element() > 0).then_some(Viewport { physical_position: self.origin, physical_size: size, ..Default::default() })
    }
}

#[derive(SystemParam)]
pub(crate) struct WorldResolution<'w, 's> {
    settings: Option<Res<'w, Settings>>,
    support: Option<Res<'w, Support>>,
    hud: Query<'w, 's, (&'static Camera, &'static RenderTarget, &'static Msaa), (With<HudCamera>, With<Hdr>, Without<SceneView>)>,
}

impl WorldResolution<'_, '_> {
    pub(crate) fn choose(&self, viewport: Option<&Viewport>, camera: &Camera, target: &RenderTarget, previous: Option<&ScaledScene>) -> Option<ScaledScene> {
        let support = &self.support.as_ref()?.0;
        let percent = self.settings.as_ref()?.render_percent();
        if percent == 100 {
            return None;
        }
        support.requested.store(true, Ordering::Relaxed);
        let primary = matches!(target, RenderTarget::Window(WindowRef::Primary));
        let owned = matches!(target, RenderTarget::None { size } if previous.is_some_and(|s| *size == s.size));
        if !(primary || owned) || !matches!(camera.output_mode, CameraOutputMode::Skip) {
            return None;
        }
        let (hud, RenderTarget::Window(WindowRef::Primary), Msaa::Off) = self.hud.single().ok()? else { return None };
        if !hud.is_active {
            return None;
        }
        let area = viewport?;
        let limit = support.ready_limit.load(Ordering::Acquire);
        let plan = ScaledScene::new(area, percent, limit);
        if plan.is_none() && limit > 0 && area.physical_size.min_element() >= 16 {
            bevy::log::warn_once!("requested world scale exceeds the texture or pixel limit, keeping native resolution");
        }
        plan
    }
}

struct Pipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    id: CachedRenderPipelineId,
}

#[derive(Default, Resource)]
struct Resolve {
    pipeline: Option<Pipeline>,
    groups: Option<ViewBindGroups<TextureViewId>>,
}

fn prepare_world_resolve(
    support: Res<Support>,
    mut resolve: ResMut<Resolve>,
    views: Query<(), With<ScaledScene>>,
    device: Res<RenderDevice>,
    cache: Res<PipelineCache>,
    fullscreen: Res<FullscreenShader>,
) {
    if !support.0.requested.load(Ordering::Relaxed) {
        return;
    }
    if views.is_empty() {
        resolve.groups = None;
    }
    let pipe = resolve.pipeline.get_or_insert_with(|| {
        let entries = BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, filtered_texture_and_sampler());
        let layout = BindGroupLayoutDescriptor::new(LABEL, &entries);
        let sampler = device.create_sampler(&SamplerDescriptor { min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, ..Default::default() });
        let target = ColorTargetState { format: FORMAT, blend: None, write_mask: ColorWrites::ALL };
        let id = cache.queue_render_pipeline(screen_pipeline(LABEL, &layout, &fullscreen, shader_handle(FILE), None, target));
        Pipeline { layout, sampler, id }
    });
    let limit = if cache.get_render_pipeline(pipe.id).is_some() { device.limits().max_texture_dimension_2d } else { 0 };
    support.0.ready_limit.store(limit, Ordering::Release);
}

fn resolve(
    view: ViewQuery<(&ViewTarget, &ScaledScene)>,
    overlays: Query<(&OverlayCamera, &ViewTarget)>,
    cache: Res<PipelineCache>,
    mut resolve: ResMut<Resolve>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    let (source, scene) = view.into_inner();
    let Some((_, hud)) = overlays.iter().find(|(slot, _)| slot.0 == HUD_SLOT) else { return };
    let native = hud.main_texture();
    let Some(viewport) = scene.destination(UVec2::new(native.width(), native.height())) else { return };
    if hud.main_texture_format() != FORMAT || source.main_texture().id() == native.id() {
        return;
    }
    let Resolve { pipeline, groups } = &mut *resolve;
    let Some(pipe) = pipeline else { return };
    let Some(ready) = cache.get_render_pipeline(pipe.id) else { return };
    let texture = source.main_texture_view();
    let group = groups.get_or_insert_default().get_or_make(entity, texture.id(), || {
        ctx.render_device().create_bind_group(LABEL, &cache.get_bind_group_layout(&pipe.layout), &BindGroupEntries::sequential((texture, &pipe.sampler)))
    });
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), LABEL);
    {
        let mut color = hud.get_unsampled_color_attachment();
        color.ops.load = LoadOp::Clear(LinearRgba::BLACK.into());
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some(LABEL),
            color_attachments: &[Some(color)],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_camera_viewport(&viewport);
        pass.set_render_pipeline(ready);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_world_scales_and_the_display_rect_survives_resize() {
        let area = Viewport { physical_position: UVec2::new(320, 0), physical_size: UVec2::new(1920, 1080), ..Default::default() };
        for (percent, expected) in [(50, (960, 540)), (67, (1286, 724)), (125, (2400, 1350)), (200, (3840, 2160))] {
            let scene = ScaledScene::new(&area, percent, 8192).unwrap();
            assert_eq!(scene.size, UVec2::from(expected));
            let full = scene.destination(UVec2::new(2560, 1080)).unwrap();
            assert_eq!(full.physical_position, area.physical_position);
            assert_eq!(full.physical_size, area.physical_size);
            assert_eq!(scene.destination(UVec2::new(1000, 600)).unwrap().physical_size, UVec2::new(680, 600));
            assert!(scene.destination(UVec2::new(320, 720)).is_none());
            assert!(scene.destination(UVec2::ZERO).is_none());
        }
    }

    #[test]
    fn a_pending_pipeline_or_oversized_request_keeps_the_native_path() {
        let plan = |size, percent, limit| ScaledScene::new(&Viewport { physical_size: size, ..Default::default() }, percent, limit);
        assert!(plan(UVec2::ZERO, 150, 4096).is_none());
        assert!(plan(UVec2::splat(1), 50, 4096).is_none());
        assert!(plan(UVec2::splat(1125), 100, 4096).is_none());
        assert!(plan(UVec2::splat(1125), 125, 0).is_none());
        assert!(plan(UVec2::splat(1125), 200, 2048).is_none());
        assert!(plan(UVec2::splat(u32::MAX), 200, u32::MAX).is_none());
        assert!(plan(UVec2::new(3840, 2160), 200, 16384).is_none());
        assert!(plan(UVec2::new(3840, 2160), 125, 16384).is_some());
        assert!(plan(UVec2::new(7680, 4320), 85, 16384).is_some());
    }
}
