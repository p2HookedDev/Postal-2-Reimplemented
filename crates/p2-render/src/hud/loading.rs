use bevy::app::{App, Plugin};
use bevy::core_pipeline::blit::{BlitPipeline, BlitPipelineKey};
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::prelude::{IntoScheduleConfigs, Query, Res, ResMut, Resource};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::{
    BindGroup, CachedRenderPipelineId, LoadOp, PipelineCache, RenderPassDescriptor, SpecializedRenderPipelines, Texture, TextureDescriptor, TextureDimension, TextureUsages,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy_egui::render::egui_pass;

use crate::FrameSteps;
use crate::gpu::stage_encoder::{Prepared, StageEncoder};
use crate::world::view::OverlayCamera;
use super::overlay_route::HUD_SLOT;

#[derive(Resource, Clone, Copy, Default, PartialEq, Eq, ExtractResource)]
#[extract_app(RenderApp)]
pub enum LoadingBackdrop {
    #[default]
    Live,
    Black,
    Travel,
}

#[derive(Resource, Default)]
struct LastFrame {
    source: Option<Texture>,
    frozen: Option<BindGroup>,
    blit: Option<CachedRenderPipelineId>,
}

pub(crate) struct LoadingPlugin;

impl Plugin for LoadingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LoadingBackdrop>().add_plugins(ExtractResourcePlugin::<LoadingBackdrop>::default());
        crate::gpu::stage_encoder::build(app);
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.init_resource::<LastFrame>()
            .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, (
                cover.after(FrameSteps::CarriedSlots).before(egui_pass),
                remember.after(egui_pass).before(FrameSteps::HudRamp),
            ));
    }
}

// The next frame can reuse this texture, so it is copied before any camera renders.
fn remember(view: ViewQuery<(&OverlayCamera, &ViewTarget)>, mode: Res<LoadingBackdrop>, mut last: ResMut<LastFrame>) {
    let (camera, target) = view.into_inner();
    if camera.0 == HUD_SLOT && *mode == LoadingBackdrop::Live {
        last.source = Some(target.main_texture().clone());
    }
}

fn prepare(
    mode: Res<LoadingBackdrop>,
    mut last: ResMut<LastFrame>,
    device: Res<RenderDevice>,
    mut stage: ResMut<StageEncoder<Prepared>>,
    cache: Res<PipelineCache>,
    (blit, mut pipelines): (Res<BlitPipeline>, ResMut<SpecializedRenderPipelines<BlitPipeline>>),
    views: Query<(&OverlayCamera, &ViewTarget)>,
) {
    if *mode != LoadingBackdrop::Travel {
        last.frozen = None;
        if *mode == LoadingBackdrop::Black {
            last.source = None;
        }
    }
    let Some((_, target)) = views.iter().find(|(camera, _)| camera.0 == HUD_SLOT) else { return };
    let key = BlitPipelineKey { target_format: target.main_texture_format(), blend_state: None, samples: 1, source_space: None };
    last.blit = Some(pipelines.specialize(&cache, &blit, key));
    if *mode != LoadingBackdrop::Travel { return; }
    let Some(src) = last.source.take() else { return };
    let image = device.create_texture(&TextureDescriptor {
        label: Some("last gameplay frame"), size: src.size(), format: src.format(), dimension: TextureDimension::D2,
        mip_level_count: 1, sample_count: 1, usage: TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING, view_formats: &[],
    });
    stage.encoder(&device).copy_texture_to_texture(src.as_image_copy(), image.as_image_copy(), src.size());
    last.frozen = Some(blit.create_bind_group(&device, &image.create_view(&Default::default()), &cache));
}

fn cover(
    view: ViewQuery<(&OverlayCamera, &ViewTarget)>, mode: Res<LoadingBackdrop>, last: Res<LastFrame>,
    cache: Res<PipelineCache>, mut ctx: RenderContext,
) {
    let (camera, target) = view.into_inner();
    if camera.0 != HUD_SLOT || *mode == LoadingBackdrop::Live { return; }
    let mut attachment = target.get_unsampled_color_attachment();
    attachment.ops.load = LoadOp::Clear(bevy::color::LinearRgba::BLACK.into());
    let attachments = [Some(attachment)];
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("loading backdrop"), color_attachments: &attachments, ..Default::default()
    });
    if let (Some(group), Some(pipeline)) = (&last.frozen, last.blit.and_then(|id| cache.get_render_pipeline(id))) {
        pass.set_render_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
}
