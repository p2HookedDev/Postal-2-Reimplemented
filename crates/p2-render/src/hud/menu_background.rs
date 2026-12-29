use std::time::{Duration, Instant};

use bevy::app::{App, Plugin};
use bevy::camera::NormalizedRenderTarget;
use bevy::core_pipeline::blit::{BlitPipeline, BlitPipelineKey};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::prelude::{Has, IntoScheduleConfigs, Local, Query, Res, ResMut, Resource, With, Without};
use bevy::ecs::schedule::common_conditions::resource_exists;
use bevy::pbr::PendingMeshMaterialQueues;
use bevy::render::camera::ExtractedCamera;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::{
    BindGroup, CachedPipelineState, CachedRenderPipelineId, Extent3d, PipelineCache, RenderPassDescriptor, SpecializedRenderPipelines, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages, WgpuFeatures,
};
use bevy::render::renderer::{RenderAdapter, RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::{ExtractedView, RetainedViewEntity, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderSystems};
use bevy::shader::CachedPipelineId;
use p2_host::settings::Settings;

use crate::FrameSteps;
use crate::gpu::compiling::CompilingPipelines;
use crate::hud::loading::LoadingBackdrop;
use crate::post::resolution::{Resolve, ScaledScene};
use crate::world::view::{ChildCamera, OverlayCamera};
use crate::world::world_pass::WorldCamera;

const LABEL: &str = "menu background";
const QUIET_FRAMES: u32 = 4;
const LONGEST_HOLD: Duration = Duration::from_secs(5);
const LONGEST_JOB: Duration = Duration::from_secs(30);

/// Covers the world behind an open menu while a new graphics mode compiles its first draws.
/// `world` is `FrameFacts::world_generation`.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq, ExtractResource)]
#[extract_app(RenderApp)]
pub enum MenuBackground {
    #[default]
    Live,
    Preparing,
    Capture { world: u64 },
    Hold { world: u64 },
}

impl MenuBackground {
    pub fn follow(self, menu: Option<u64>) -> Self {
        match self {
            Self::Capture { world } | Self::Hold { world } if menu == Some(world) => self,
            _ => Self::Live,
        }
    }
}

pub(crate) struct MenuBackgroundPlugin;

impl Plugin for MenuBackgroundPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MenuBackground>()
            .add_plugins((ExtractResourcePlugin::<MenuBackground>::default(), ExtractResourcePlugin::<ClassicSamples>::default()));
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_gpu_resource::<HeldBackground>()
            .init_gpu_resource::<OptionalHudWork>()
            .add_systems(
                Render,
                (
                    warm_msaa_writeback
                        .in_set(RenderSystems::Queue)
                        .run_if(resource_exists::<BlitPipeline>)
                        .run_if(resource_exists::<ClassicSamples>),
                    follow_menu.in_set(RenderSystems::PrepareResources),
                    follow_optional_work.in_set(RenderSystems::Cleanup).run_if(|work: Res<OptionalHudWork>| !work.idle()),
                ),
            )
            .add_systems(
                Core3d,
                draw_background.after(Core3dSystems::PostProcess).after(FrameSteps::WorldResolve).before(FrameSteps::CarriedSlots),
            );
    }
}

#[derive(Resource, Default)]
pub(crate) struct OptionalHudWork {
    speculative: Option<Job>,
    demanded: Option<Job>,
}

struct Job {
    id: CachedRenderPipelineId,
    hud_format: TextureFormat,
    since: Instant,
}

impl OptionalHudWork {
    pub(crate) fn start(&mut self, moment: Moment, id: CachedRenderPipelineId, hud_format: TextureFormat) {
        let slot = match moment {
            Moment::Busy => return,
            Moment::Quiet => &mut self.speculative,
            Moment::Requested => &mut self.demanded,
        };
        slot.get_or_insert_with(|| Job { id, hud_format, since: Instant::now() });
    }

    fn idle(&self) -> bool {
        self.speculative.is_none() && self.demanded.is_none()
    }

    fn harmless(&self, hud_format: TextureFormat) -> [Option<CachedPipelineId>; 2] {
        [&self.speculative, &self.demanded].map(|slot| slot.as_ref().filter(|job| job.hud_format == hud_format).map(|job| job.id.id()))
    }

    fn follow(&mut self, now: Instant, work: impl Fn(CachedRenderPipelineId) -> Work) {
        for slot in [&mut self.speculative, &mut self.demanded] {
            slot.take_if(|job| work(job.id) == Work::Done || now.duration_since(job.since) >= LONGEST_JOB);
        }
    }
}

// A finished job is forgotten before the next extraction, which can queue the same pipeline for a changed shader.
fn follow_optional_work(mut optional: ResMut<OptionalHudWork>, cache: Res<PipelineCache>, compiling: Option<Res<CompilingPipelines>>) {
    if !compiling.is_some_and(|compiling| compiling.shown()) {
        *optional = OptionalHudWork::default();
        return;
    }
    optional.follow(Instant::now(), |id| match cache.get_render_pipeline_state(id) {
        CachedPipelineState::Queued | CachedPipelineState::Creating(_) => Work::Pending,
        _ => Work::Done,
    });
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Moment {
    Busy,
    Quiet,
    Requested,
}

impl Moment {
    pub(crate) fn now(compiling: &CompilingPipelines, background: MenuBackground, backdrop: LoadingBackdrop, optional: Option<&OptionalHudWork>) -> Self {
        let shown = compiling.shown() && backdrop == LoadingBackdrop::Live;
        match background {
            MenuBackground::Preparing if shown && optional.is_none_or(|optional| optional.demanded.is_none()) => Self::Requested,
            MenuBackground::Live if shown && compiling.count() == 0 && optional.is_none_or(OptionalHudWork::idle) => Self::Quiet,
            _ => Self::Busy,
        }
    }
}

#[derive(Resource)]
struct ClassicSamples(u32);

impl ExtractResource<RenderApp> for ClassicSamples {
    type Source = Settings;

    fn extract_resource(settings: &Settings) -> Self {
        Self(settings.classic_msaa_samples())
    }
}

pub(crate) fn full_copy(target_format: TextureFormat) -> BlitPipelineKey {
    BlitPipelineKey { target_format, blend_state: None, samples: 1, source_space: None }
}

pub(crate) fn samples_supported(device: &RenderDevice, adapter: &RenderAdapter, format: TextureFormat, samples: u32) -> bool {
    let features = if device.features().contains(WgpuFeatures::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES) {
        adapter.get_texture_format_features(format)
    } else {
        format.guaranteed_format_features(device.features())
    };
    features.flags.sample_count_supported(samples)
}

// Until Bevy's writeback pipeline is ready, the HUD's multisampled passes resolve over the background.
fn warm_msaa_writeback(
    samples: Res<ClassicSamples>,
    huds: Query<&OverlayCamera, With<ExtractedView>>,
    (device, adapter): (Res<RenderDevice>, Res<RenderAdapter>),
    (cache, blit): (Res<PipelineCache>, Res<BlitPipeline>),
    mut pipelines: ResMut<SpecializedRenderPipelines<BlitPipeline>>,
    mut asked: Local<u32>,
) {
    if device.is_changed() {
        *asked = 0;
    }
    if samples.0 <= 1 || *asked == samples.0 || !huds.iter().any(|camera| *camera == OverlayCamera::Hud) {
        return;
    }
    *asked = samples.0;
    let format = TextureFormat::Rgba8UnormSrgb;
    if samples_supported(&device, &adapter, format, samples.0) {
        pipelines.specialize(&cache, &blit, BlitPipelineKey { samples: samples.0, ..full_copy(format) });
    }
}

#[derive(Resource, Default)]
enum HeldBackground {
    #[default]
    Empty,
    Wanted { world: u64, view: SavedView },
    Shown(Picture),
}

struct Picture {
    hold: HoldSpan,
    view: SavedView,
    source: BindGroup,
}

#[derive(Clone, PartialEq)]
struct SavedView {
    scene: RetainedViewEntity,
    hud: RetainedViewEntity,
    target: NormalizedRenderTarget,
    size: Extent3d,
}

struct HoldSpan {
    world: u64,
    since: Instant,
    quiet: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Work {
    Pending,
    Done,
}

impl HoldSpan {
    fn lasts(&mut self, wanted: MenuBackground, now: Instant, work: Work) -> bool {
        let quiet = matches!(wanted, MenuBackground::Hold { .. }) && work == Work::Done;
        self.quiet = if quiet { self.quiet + 1 } else { 0 };
        wanted.follow(Some(self.world)) != MenuBackground::Live && self.quiet < QUIET_FRAMES && now.duration_since(self.since) < LONGEST_HOLD
    }
}

fn work_left(mut waiting: impl Iterator<Item = CachedPipelineId>, compiling: Option<&CompilingPipelines>, ignored: [Option<CachedPipelineId>; 2]) -> Work {
    if waiting.any(|id| !ignored.contains(&Some(id))) || compiling.is_some_and(|compiling| compiling.waiting_draws() > 0) { Work::Pending } else { Work::Done }
}

fn follow_menu(
    (wanted, backdrop): (Res<MenuBackground>, Res<LoadingBackdrop>),
    (cache, compiling): (Res<PipelineCache>, Option<Res<CompilingPipelines>>),
    scenes: Query<(&ExtractedView, &ViewTarget, Has<ScaledScene>), (With<WorldCamera>, Without<ChildCamera>)>,
    huds: Query<(&OverlayCamera, &ExtractedCamera, &ExtractedView, &ViewTarget)>,
    mut held: ResMut<HeldBackground>,
) {
    if matches!(*held, HeldBackground::Empty) && !matches!(*wanted, MenuBackground::Capture { .. }) {
        return;
    }
    if *wanted == MenuBackground::Live || *backdrop != LoadingBackdrop::Live {
        *held = HeldBackground::Empty;
        return;
    }
    let mut huds = huds.iter().filter(|(overlay, ..)| **overlay == OverlayCamera::Hud);
    let view = match (scenes.single(), huds.next(), huds.next()) {
        (Ok((scene, world, scaled)), Some((_, camera, overlay, hud)), None) if scaled || world.main_texture().id() == hud.main_texture().id() => {
            camera.target.clone().map(|target| SavedView {
                scene: scene.retained_view_entity,
                hud: overlay.retained_view_entity,
                target,
                size: hud.main_texture().size(),
            })
        }
        _ => None,
    };
    if let HeldBackground::Shown(picture) = &mut *held {
        let same = view.as_ref() == Some(&picture.view);
        if !same || !picture.hold.lasts(*wanted, Instant::now(), work_left(cache.waiting_pipelines(), compiling.as_deref(), [None; 2])) {
            *held = HeldBackground::Empty;
        }
        return;
    }
    *held = match (*wanted, view) {
        (MenuBackground::Capture { world }, Some(view)) => HeldBackground::Wanted { world, view },
        _ => HeldBackground::Empty,
    };
}

fn draw_background(
    view: ViewQuery<(&ExtractedView, &ViewTarget), (With<WorldCamera>, Without<ChildCamera>)>,
    huds: Query<(&OverlayCamera, &ExtractedView, &ViewTarget)>,
    (resolve, pending, optional): (Res<Resolve>, Option<Res<PendingMeshMaterialQueues>>, Res<OptionalHudWork>),
    (cache, compiling): (Res<PipelineCache>, Option<Res<CompilingPipelines>>),
    (blit, mut pipelines): (Res<BlitPipeline>, ResMut<SpecializedRenderPipelines<BlitPipeline>>),
    mut held: ResMut<HeldBackground>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    let (scene, target) = view.into_inner();
    let saved = match &*held {
        HeldBackground::Empty => return,
        HeldBackground::Wanted { view, .. } => view,
        HeldBackground::Shown(picture) => &picture.view,
    };
    if saved.scene != scene.retained_view_entity {
        return;
    }
    let Some((_, _, hud)) = huds.iter().find(|(role, view, _)| **role == OverlayCamera::Hud && view.retained_view_entity == saved.hud) else { return };
    match &*held {
        HeldBackground::Wanted { world, view } => {
            let native = hud.main_texture();
            let missing = pending.as_ref().and_then(|queues| queues.0.get(&view.scene)).is_some_and(|queue| !queue.current_frame.is_empty());
            let complete = (target.main_texture().id() == native.id() || resolve.reached(entity, native.id()))
                && !missing
                && work_left(cache.waiting_pipelines(), compiling.as_deref(), optional.harmless(hud.main_texture_format())) == Work::Done;
            if !complete || !native.usage().contains(TextureUsages::COPY_SRC) {
                return;
            }
            let copy = ctx.render_device().create_texture(&TextureDescriptor {
                label: Some(LABEL),
                size: view.size,
                format: native.format(),
                dimension: TextureDimension::D2,
                mip_level_count: 1,
                sample_count: 1,
                usage: TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let source = blit.create_bind_group(ctx.render_device(), &copy.create_view(&Default::default()), &cache);
            ctx.command_encoder().copy_texture_to_texture(native.as_image_copy(), copy.as_image_copy(), view.size);
            let hold = HoldSpan { world: *world, since: Instant::now(), quiet: 0 };
            let picture = Picture { hold, view: view.clone(), source };
            *held = HeldBackground::Shown(picture);
        }
        HeldBackground::Shown(picture) => {
            let id = pipelines.specialize(&cache, &blit, full_copy(hud.main_texture_format()));
            let Some(pipeline) = cache.get_render_pipeline(id) else { return };
            let attachments = [Some(hud.get_unsampled_color_attachment())];
            let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor { label: Some(LABEL), color_attachments: &attachments, ..Default::default() });
            pass.set_render_pipeline(pipeline);
            pass.set_bind_group(0, &picture.source, &[]);
            pass.draw(0..3, 0..1);
        }
        HeldBackground::Empty => {}
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/hud/menu_background.rs"]
mod tests;
