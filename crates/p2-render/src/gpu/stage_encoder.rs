use std::marker::PhantomData;

use bevy::anti_alias::contrast_adaptive_sharpening::cas;
use bevy::anti_alias::fxaa::fxaa;
use bevy::anti_alias::smaa::smaa;
use bevy::app::App;
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::prelude::{ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::render::render_resource::{CommandEncoder, CommandEncoderDescriptor};
use bevy::render::renderer::{PendingCommandBuffers, RenderContext, RenderDevice};
use bevy::render::{Render, RenderApp, RenderSystems};

use bevy::anti_alias::taa::temporal_anti_alias;
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::upscaling::upscaling;
use bevy_egui::render::egui_pass;

use crate::FrameSteps::*;

pub(crate) struct Prepared;
pub(crate) struct BeforeMain;
pub(crate) struct AfterOpaque;
pub(crate) struct AfterTonemap;

#[derive(Resource)]
pub(crate) struct StageEncoder<S: Send + Sync + 'static> {
    encoder: Option<CommandEncoder>,
    stage: PhantomData<S>,
}

impl<S: Send + Sync + 'static> Default for StageEncoder<S> {
    fn default() -> Self {
        Self { encoder: None, stage: PhantomData }
    }
}

impl<S: Send + Sync + 'static> StageEncoder<S> {
    pub(crate) fn encoder(&mut self, device: &RenderDevice) -> &mut CommandEncoder {
        self.encoder.get_or_insert_with(|| device.create_command_encoder(&CommandEncoderDescriptor { label: Some(std::any::type_name::<S>()) }))
    }
}

pub(crate) fn build(app: &mut App) {
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    if render.world().contains_resource::<StageEncoder<Prepared>>() {
        return;
    }
    render
        .init_resource::<StageEncoder<Prepared>>()
        .init_resource::<StageEncoder<BeforeMain>>()
        .init_resource::<StageEncoder<AfterOpaque>>()
        .init_resource::<StageEncoder<AfterTonemap>>()
        .configure_sets(
            Core3d,
            (
                (DecalBins, SunScreen, ScreenAo, SkyPublish, ScreenHeader, SubmitBeforeMain).chain().after(Core3dSystems::Prepass).before(Core3dSystems::MainPass),
                (SkyCapture, Bounce, GlassCopy, GpuParticles, Liquids, SubmitAfterOpaque)
                    .chain()
                    .in_set(Core3dSystems::MainPass)
                    .after(main_opaque_pass_3d)
                    .before(main_transparent_pass_3d),
                Reflections.in_set(Core3dSystems::EarlyPostProcess).before(temporal_anti_alias),
                Heat.in_set(Core3dSystems::EarlyPostProcess).after(Reflections).before(temporal_anti_alias),
                Bloom.in_set(Core3dSystems::PostProcess).before(tonemapping),
                (SunShafts, Coronas, Tone, SubmitAfterTonemap).chain().in_set(Core3dSystems::PostProcess).after(tonemapping).before(fxaa).before(smaa).before(cas),
                Blur.in_set(Core3dSystems::PostProcess).after(fxaa).after(smaa).after(cas),
                CarriedSlots.after(Core3dSystems::PostProcess).before(egui_pass),
                HudRamp.after(egui_pass).before(upscaling),
            ),
        )
        .add_systems(Render, submit_prepared.in_set(RenderSystems::PrepareBindGroups))
        .add_systems(
            Core3d,
            (
                submit_stage::<BeforeMain>.in_set(SubmitBeforeMain),
                submit_stage::<AfterOpaque>.in_set(SubmitAfterOpaque),
                submit_stage::<AfterTonemap>.in_set(SubmitAfterTonemap),
            ),
        );
}

pub(crate) fn submit_stage<S: Send + Sync + 'static>(mut stage: ResMut<StageEncoder<S>>, mut ctx: RenderContext) {
    if let Some(encoder) = stage.encoder.take() {
        ctx.push_encoder(encoder);
    }
}

fn submit_prepared(mut stage: ResMut<StageEncoder<Prepared>>, mut pending: ResMut<PendingCommandBuffers>) {
    if let Some(encoder) = stage.encoder.take() {
        pending.push_encoder(encoder, "prepared passes");
    }
}
