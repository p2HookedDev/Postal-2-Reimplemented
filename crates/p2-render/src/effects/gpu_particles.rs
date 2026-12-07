use std::collections::VecDeque;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{AssetId, Handle};
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::entity::Entity;
use bevy::ecs::message::MessageWriter;
use bevy::ecs::prelude::{Commands, Component, Has, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::light::ShadowFilteringMethod;
use bevy::math::{Vec3, Vec4};
use bevy::pbr::{GpuLights, LightMeta, ShadowSamplers, ViewLightsUniformOffset, ViewShadowBindings};
use bevy::render::extract_component::ExtractComponent;
use bevy::render::globals::{GlobalsBuffer, GlobalsUniform};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    AddressMode, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, Buffer,
    BufferDescriptor, BufferId, BufferInitDescriptor, BufferUsages, CachedComputePipelineId, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    ComputePassDescriptor, ComputePipelineDescriptor, FilterMode, FragmentState, PipelineCache, RenderPassDescriptor, RenderPipelineDescriptor, Sampler,
    SamplerBindingType, SamplerDescriptor, ShaderStages, SpecializedRenderPipeline, SpecializedRenderPipelines, TextureFormat, TextureId, TextureSampleType,
    TextureViewId, VertexState, binding_types,
};
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::ShaderType;
use bevy::render::render_resource::encase::ShaderSize;
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::time::Time;
use p2_bevy_assets::to_bevy;
use p2_host::settings::{ModernLevel, Settings, modern_on, modern_turned_off};

use crate::MainPassExtraSystems;
use crate::gpu::stage_encoder::{AfterOpaque, StageEncoder};
use crate::world::components::SceneView;
use crate::effects::debris::PieceBirths;
use crate::world::frame_facts::FrameFacts;
use crate::effects::liquids::LiquidSpray;
use crate::effects::particle_draw::{ParticleDrawSystems, ParticleDraws, draw_particles};
use crate::shadows::sun_levels::SunLevelAtlas;
use crate::effects::particle_frame::{Blast, DrawnParticles, push_from_person_hits};
use crate::effects::particle_material::PARTICLE_LEVELS;
use crate::effects::particle_throw::{Gore, LONGEST_DROPLET_LIFE, Spawner};
use crate::gpu::screen_pass::{PassView, ViewBindGroups, add_view_pass, follow_view_pass, modern_level, shader_bytes, tag_pass_views};
use crate::gpu::shaders::{add_libraries, add_shaders, shadow_filter_def};

const FILE: &str = "gpu_particles.wesl";
const LABEL: &str = "gpu particles";
const STEP_LABEL: &str = "gpu particles step";
const SUN_LABEL: &str = "gpu particles sun";
const SUN_LEVELS_LABEL: &str = "gpu particles sun levels";
const NONE_LABEL: &str = "gpu particles none";
const DROPLET_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
/// Constants here mirror `gpu_particles.wesl`.
pub(crate) const TEXTURE_SLOTS: usize = 8;
const DROPLET_BYTES: u64 = Droplet::SHADER_SIZE.get();
const POOL_PER_LEVEL: u32 = 4096;
const POOL_CAP: u32 = 40960;
const PUSHES: usize = 8;
const WORKGROUP: u32 = 64;
const PUFF_SUN: f32 = 0.5;
const LIGHT_LIMIT: f32 = 2.0;
pub(crate) const UNLIT: Vec4 = Vec4::new(1.0, 1.0, 1.0, 0.0);
pub(crate) const STREAK: f32 = 1.0;
pub(crate) const MIST: f32 = 2.0;
pub(crate) const UNPUSHED: f32 = 1.0;
const LIFE_MARGIN: f64 = 1.0;

/// Keeps the frame's alpha, the sun rays' mask.
pub(crate) const OVER: BlendState = BlendState {
    color: BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::OneMinusSrcAlpha, operation: BlendOperation::Add },
    alpha: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
};

pub struct GpuParticlesPlugin;

#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct GpuParticleSystems;

impl Plugin for GpuParticlesPlugin {
    fn build(&self, app: &mut App) {
        crate::gpu::stage_encoder::build(app);
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_libraries(app);
        add_shaders(app, [FILE]);
        add_view_pass::<GpuDroplets>(app);
        app.add_message::<LiquidSpray>();
        app.init_resource::<Spawner>().init_resource::<PieceBirths>().add_systems(
            PostUpdate,
            (
                (note_sources.run_if(modern_on(ModernLevel::GpuParticles)), (|mut spawner: ResMut<Spawner>| spawner.forget()).run_if(modern_turned_off(ModernLevel::GpuParticles)))
                    .before(draw_particles),
                push_from_person_hits.after(draw_particles),
                throw_droplets.after(tag_pass_views),
            )
                .chain()
                .in_set(GpuParticleSystems)
                .in_set(ParticleDrawSystems),
        );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_gpu_resource::<SpecializedRenderPipelines<DropletPipeline>>()
            .add_systems(RenderStartup, init_droplet_pipeline)
            .add_systems(Render, prepare_pools.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, gpu_particles.in_set(MainPassExtraSystems::GpuParticles));
    }
}

/// Must match `Droplet` in `gpu_particles.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, PartialEq)]
pub(crate) struct Droplet {
    /// Age in seconds in `w`.
    pub(crate) place: Vec4,
    /// Lifetime in seconds in `w`.
    pub(crate) velocity: Vec4,
    /// Half size in `w`.
    pub(crate) colour: Vec4,
    pub(crate) rect: Vec4,
    /// Texture slot, kind (a chunk, `STREAK` or `MIST`), turn in radians, gravity.
    pub(crate) shape: Vec4,
    /// The normal of the surface it lies on, zero in the air; `UNPUSHED` in `w` when no push moves it.
    pub(crate) rest: Vec4,
    /// Display light at birth; the sun's share in `w`.
    pub(crate) light: Vec4,
}

/// Must match `Push` in `gpu_particles.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
struct Push {
    place: Vec4,
    speed: Vec4,
}

/// Must match `Frame` in `gpu_particles.wesl`.
#[derive(ShaderType)]
struct Frame {
    seconds: f32,
    count: u32,
    pushes: u32,
    first: u32,
    push: [Push; PUSHES],
}

pub(crate) fn pool_size(level: u8) -> u32 {
    (POOL_PER_LEVEL * u32::from(level)).min(POOL_CAP)
}

#[derive(Component, Debug, Clone, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, DropletPool))]
pub struct GpuDroplets {
    pool: u32,
    map: u32,
    seconds: f32,
    newborn: Vec<Droplet>,
    pushes: Vec<Push>,
    textures: Vec<AssetId<Image>>,
}

fn note_sources(drawn: Option<Res<DrawnParticles>>, mut spawner: ResMut<Spawner>) {
    match drawn.as_deref() {
        Some(drawn) => spawner.note(drawn),
        None => spawner.forget(),
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn throw_droplets(
    mut commands: Commands,
    settings: Option<Res<Settings>>,
    time: Res<Time>,
    facts: Res<FrameFacts>,
    drawn: Option<Res<DrawnParticles>>,
    views: Query<(Entity, Has<PassView>, Option<&GpuDroplets>), With<SceneView>>,
    mut spawner: ResMut<Spawner>,
    mut births: ResMut<PieceBirths>,
    mut sprays: MessageWriter<LiquidSpray>,
    draws: Option<Res<ParticleDraws>>,
) {
    let level = modern_level(settings.as_deref(), ModernLevel::GpuParticles);
    let any_view = level > 0 && views.iter().any(|(_, drawn_in, _)| drawn_in);
    let lit = facts.in_play && modern_level(settings.as_deref(), ModernLevel::ParticleLight) > 0;
    let rooms = draws.as_deref().filter(|_| lit);
    let light_at = |parent: Entity| rooms.and_then(|draws| draws.light_of(parent)).map_or(UNLIT, |room| room.min(Vec3::splat(LIGHT_LIMIT)).extend(PUFF_SUN));
    let gore = if modern_level(settings.as_deref(), ModernLevel::Gore) > 0 { Gore::Extra } else { Gore::Retail };
    let newborn = match drawn.as_deref() {
        Some(drawn) if any_view => spawner.throw(drawn, level, gore, facts.in_play.then_some(facts.origin), facts.game_step, &facts.person_hits, light_at, &mut births),
        _ => Vec::new(),
    };
    sprays.write_batch(spawner.sprays.drain(..));
    let seconds = facts.capped_step(time.delta_secs(), 0.1);
    let (pool, map) = (pool_size(level), drawn.as_deref().map_or(0, |drawn| drawn.level));
    let pushes: Vec<Push> = drawn.as_deref().map_or(&[][..], |drawn| &drawn.blasts).iter().take(PUSHES).map(|blast| push_of(blast, facts.origin)).collect();
    let textures: Vec<AssetId<Image>> = spawner.textures.iter().map(Handle::id).collect();
    for (entity, drawn_in, shown) in &views {
        let droplets = (level > 0 && drawn_in).then(|| GpuDroplets { pool, map, seconds, newborn: newborn.clone(), pushes: pushes.clone(), textures: textures.clone() });
        follow_view_pass(commands.entity(entity), shown, droplets);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RingWrite {
    pub(crate) slot: u32,
    pub(crate) from: usize,
    pub(crate) len: usize,
}

pub(crate) fn ring_writes(cursor: u32, size: u32, count: usize) -> (Vec<RingWrite>, u32) {
    let size = size as usize;
    if size == 0 {
        return (Vec::new(), 0);
    }
    let kept = count.min(size);
    let (from, cursor) = (count - kept, cursor as usize % size);
    let first = kept.min(size - cursor);
    let mut writes = Vec::new();
    if first > 0 {
        writes.push(RingWrite { slot: cursor as u32, from, len: first });
    }
    if kept > first {
        writes.push(RingWrite { slot: 0, from: from + first, len: kept - first });
    }
    (writes, ((cursor + kept) % size) as u32)
}

fn push_of(blast: &Blast, origin: Vec3) -> Push {
    let [wx, wy, wz] = to_bevy(blast.way);
    Push { place: (Vec3::from(to_bevy(blast.at)) + origin).extend(blast.radius), speed: Vec4::new(blast.push, wx, wy, wz) }
}

fn frame_bytes(seconds: f32, (first, count): (u32, u32), pushes: &[Push]) -> Vec<u8> {
    let push = std::array::from_fn(|at| pushes.get(at).copied().unwrap_or_default());
    shader_bytes(&Frame { seconds, count, pushes: pushes.len().min(PUSHES) as u32, first, push })
}

#[derive(Resource)]
pub struct DropletPipeline {
    sun_layout: BindGroupLayoutDescriptor,
    simulate_layout: BindGroupLayoutDescriptor,
    draw_layout: BindGroupLayoutDescriptor,
    none_layout: BindGroupLayoutDescriptor,
    levels_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    simulate: Option<CachedComputePipelineId>,
}

#[derive(Default)]
struct DropletGroups {
    sun: ViewBindGroups<(TextureViewId, [BufferId; 3])>,
    stepped: ViewBindGroups<(BufferId, TextureId, BufferId)>,
    shown: ViewBindGroups<(TextureId, BufferId, [TextureViewId; TEXTURE_SLOTS])>,
    none: ViewBindGroups<()>,
    levels: ViewBindGroups<TextureViewId>,
}

fn droplet_filter(filter: Option<&ShadowFilteringMethod>) -> ShadowFilteringMethod {
    match filter.copied().unwrap_or_default() {
        ShadowFilteringMethod::Hardware2x2 => ShadowFilteringMethod::Hardware2x2,
        _ => ShadowFilteringMethod::Gaussian,
    }
}

#[derive(Component)]
pub struct DropletPool {
    buffer: Buffer,
    frame: Buffer,
    draw: CachedRenderPipelineId,
    size: u32,
    map: u32,
    cursor: u32,
    lives: Lives,
    span: (u32, u32),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Lives {
    clock: f64,
    births: VecDeque<(f64, u32)>,
}

impl Lives {
    fn step(&mut self, seconds: f32, born: usize) {
        self.clock += f64::from(seconds);
        if born > 0 {
            self.births.push_back((self.clock + f64::from(LONGEST_DROPLET_LIFE) + LIFE_MARGIN, u32::try_from(born).unwrap_or(u32::MAX)));
        }
        while self.births.front().is_some_and(|&(dead, _)| self.clock > dead) {
            self.births.pop_front();
        }
    }

    fn live(&self, size: u32) -> u32 {
        self.births.iter().fold(0_u32, |sum, &(_, born)| sum.saturating_add(born)).min(size)
    }
}

fn init_droplet_pipeline(mut commands: Commands, device: Res<RenderDevice>) {
    let sun_layout = BindGroupLayoutDescriptor::new(
        SUN_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::VERTEX_FRAGMENT | ShaderStages::COMPUTE,
            (
                (0, binding_types::uniform_buffer::<ViewUniform>(true)),
                (1, binding_types::uniform_buffer::<GpuLights>(true)),
                (5, binding_types::texture_2d_array(TextureSampleType::Depth)),
                (6, binding_types::sampler(SamplerBindingType::Comparison)),
                (11, binding_types::uniform_buffer::<GlobalsUniform>(false)),
            ),
        ),
    );
    let simulate_layout = BindGroupLayoutDescriptor::new(
        STEP_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, binding_types::storage_buffer_sized(false, None)),
                (1, binding_types::texture_2d(TextureSampleType::Depth)),
                (3, binding_types::uniform_buffer_sized(false, None)),
            ),
        ),
    );
    let none_layout = BindGroupLayoutDescriptor::new(NONE_LABEL, &[]);
    let levels_layout = BindGroupLayoutDescriptor::new(
        SUN_LEVELS_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            ((5, binding_types::texture_2d(TextureSampleType::Float { filterable: true })), (6, binding_types::sampler(SamplerBindingType::Filtering))),
        ),
    );
    let draw_layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::VERTEX_FRAGMENT,
            (
                (1, binding_types::texture_2d(TextureSampleType::Depth)),
                (4, binding_types::storage_buffer_read_only_sized(false, None)),
                (5, binding_types::sampler(SamplerBindingType::Filtering)),
                (6, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (7, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (8, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (9, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (10, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (11, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (12, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (13, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
            ),
        ),
    );
    let sampler = device.create_sampler(&SamplerDescriptor {
        label: LABEL.into(),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..Default::default()
    });
    commands.insert_resource(DropletPipeline { sun_layout, simulate_layout, draw_layout, none_layout, levels_layout, sampler, simulate: None });
}

impl SpecializedRenderPipeline for DropletPipeline {
    type Key = (TextureFormat, &'static str);

    fn specialize(&self, (format, filter): Self::Key) -> RenderPipelineDescriptor {
        let shader_defs = vec![PARTICLE_LEVELS.into(), filter.into()];
        RenderPipelineDescriptor {
            label: Some(LABEL.into()),
            layout: vec![self.sun_layout.clone(), self.draw_layout.clone(), self.none_layout.clone(), self.levels_layout.clone()],
            vertex: VertexState { shader: DROPLET_SHADER, entry_point: Some("vertex".into()), shader_defs: shader_defs.clone(), ..Default::default() },
            fragment: Some(FragmentState {
                shader: DROPLET_SHADER,
                entry_point: Some("fragment".into()),
                shader_defs,
                targets: vec![Some(ColorTargetState { format, blend: Some(OVER), write_mask: ColorWrites::ALL })],
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

fn prepare_pools(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<DropletPipeline>>,
    mut pipeline: ResMut<DropletPipeline>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut views: Query<(Entity, &ExtractedView, &GpuDroplets, Option<&mut DropletPool>, Option<&ShadowFilteringMethod>)>,
) {
    for (entity, view, droplets, pool, filter) in &mut views {
        if pipeline.simulate.is_none() {
            pipeline.simulate = Some(cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some(STEP_LABEL.into()),
                layout: vec![pipeline.sun_layout.clone(), pipeline.simulate_layout.clone()],
                shader: DROPLET_SHADER,
                shader_defs: vec![PARTICLE_LEVELS.into()],
                entry_point: Some("simulate".into()),
                ..Default::default()
            }));
        }
        let draw = pipelines.specialize(&cache, &pipeline, (view.target_format, shadow_filter_def(droplet_filter(filter))));
        let mut created = None;
        let pool = match pool.filter(|pool| pool.size == droplets.pool && pool.map == droplets.map) {
            Some(pool) => pool.into_inner(),
            None => {
                let buffer = device.create_buffer(&BufferDescriptor {
                    label: Some(LABEL),
                    size: u64::from(droplets.pool) * DROPLET_BYTES,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let frame = device.create_buffer_with_data(&BufferInitDescriptor {
                    label: Some("gpu particles frame"),
                    contents: &frame_bytes(droplets.seconds, (0, 0), &droplets.pushes),
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                });
                created.insert(DropletPool { buffer, frame, draw, size: droplets.pool, map: droplets.map, cursor: 0, lives: Lives::default(), span: (0, 0) })
            }
        };
        let bytes = shader_bytes(droplets.newborn.as_slice());
        let (writes, cursor) = ring_writes(pool.cursor, pool.size, droplets.newborn.len());
        let stride = DROPLET_BYTES as usize;
        for RingWrite { slot, from, len } in writes {
            if let Some(range) = bytes.get(from * stride..(from + len) * stride) {
                queue.write_buffer(&pool.buffer, u64::from(slot) * DROPLET_BYTES, range);
            }
        }
        pool.lives.step(droplets.seconds, droplets.newborn.len());
        let live = pool.lives.live(pool.size);
        (pool.cursor, pool.draw, pool.span) = (cursor, draw, ((cursor + pool.size - live) % pool.size.max(1), live));
        queue.write_buffer(&pool.frame, 0, &frame_bytes(droplets.seconds, pool.span, &droplets.pushes));
        if let Some(pool) = created {
            commands.entity(entity).insert(pool);
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn gpu_particles(
    view: ViewQuery<(&ViewTarget, &ViewPrepassTextures, &ViewUniformOffset, &ViewLightsUniformOffset, &ViewShadowBindings, &DropletPool, &GpuDroplets)>,
    cache: Res<PipelineCache>,
    pipeline: Res<DropletPipeline>,
    (view_uniforms, light_meta, shadow_samplers, globals): (Res<ViewUniforms>, Res<LightMeta>, Res<ShadowSamplers>, Res<GlobalsBuffer>),
    (images, fallback, atlas): (Res<RenderAssets<GpuImage>>, Res<FallbackImage>, Option<Res<SunLevelAtlas>>),
    mut groups: Local<DropletGroups>,
    mut stage: ResMut<StageEncoder<AfterOpaque>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (target, prepass, offset, lights_offset, shadows, pool, droplets) = view.into_inner();
    let (first, live) = pool.span;
    if live == 0 {
        return;
    }
    let (Some(simulate), Some(draw), Some(depth), Some(depth_texture), Some(uniform), Some(uniforms), Some(lights), Some(lights_buffer), Some(globals_binding), Some(globals_buffer)) = (
        pipeline.simulate.and_then(|id| cache.get_compute_pipeline(id)),
        cache.get_render_pipeline(pool.draw),
        prepass.depth_only_view(),
        prepass.depth.as_ref().map(|depth| depth.texture.texture.id()),
        view_uniforms.uniforms.binding(),
        view_uniforms.uniforms.buffer().map(|uniforms| uniforms.id()),
        light_meta.view_gpu_lights.binding(),
        light_meta.view_gpu_lights.buffer().map(|lights| lights.id()),
        globals.buffer.binding(),
        globals.buffer.buffer().map(|globals| globals.id()),
    ) else {
        return;
    };
    let texture = |slot: usize| &droplets.textures.get(slot).and_then(|&id| images.get(id)).unwrap_or(&fallback.d2).texture_view;
    let atlas = atlas.as_deref().and_then(|atlas| atlas.image.as_ref()).and_then(|image| images.get(image)).unwrap_or(&fallback.d2);
    let cascades = &shadows.directional_light_depth_texture_view;
    let device = ctx.render_device();
    let DropletGroups { sun, stepped, shown, none, levels } = &mut *groups;
    let sun = sun.get_or_make(entity, (cascades.id(), [uniforms, lights_buffer, globals_buffer]), || {
        device.create_bind_group(
            SUN_LABEL,
            &cache.get_bind_group_layout(&pipeline.sun_layout),
            &BindGroupEntries::with_indices(((0, uniform), (1, lights), (5, cascades), (6, &shadow_samplers.directional_light_comparison_sampler), (11, globals_binding))),
        )
    });
    let stepped = stepped.get_or_make(entity, (pool.buffer.id(), depth_texture, pool.frame.id()), || {
        device.create_bind_group(
            STEP_LABEL,
            &cache.get_bind_group_layout(&pipeline.simulate_layout),
            &BindGroupEntries::with_indices(((0, pool.buffer.as_entire_binding()), (1, depth), (3, pool.frame.as_entire_binding()))),
        )
    });
    let none = none.get_or_make(entity, (), || device.create_bind_group(NONE_LABEL, &cache.get_bind_group_layout(&pipeline.none_layout), &[]));
    let levels = levels.get_or_make(entity, atlas.texture_view.id(), || {
        device.create_bind_group(
            SUN_LEVELS_LABEL,
            &cache.get_bind_group_layout(&pipeline.levels_layout),
            &BindGroupEntries::with_indices(((5, &atlas.texture_view), (6, &atlas.sampler))),
        )
    });
    let shown = shown.get_or_make(entity, (depth_texture, pool.buffer.id(), std::array::from_fn(|slot| texture(slot).id())), || {
        device.create_bind_group(
            LABEL,
            &cache.get_bind_group_layout(&pipeline.draw_layout),
            &BindGroupEntries::with_indices((
                (1, depth),
                (4, pool.buffer.as_entire_binding()),
                (5, &pipeline.sampler),
                (6, texture(0)),
                (7, texture(1)),
                (8, texture(2)),
                (9, texture(3)),
                (10, texture(4)),
                (11, texture(5)),
                (12, texture(6)),
                (13, texture(7)),
            )),
        )
    });
    let offsets = [offset.offset, lights_offset.offset];
    let encoder = stage.encoder(device);
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(encoder, LABEL);
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(STEP_LABEL), timestamp_writes: None });
        pass.set_pipeline(simulate);
        pass.set_bind_group(0, sun, &offsets);
        pass.set_bind_group(1, stepped, &[]);
        pass.dispatch_workgroups(live.div_ceil(WORKGROUP), 1, 1);
    }
    let mut pass = TrackedRenderPass::new(device, encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some(LABEL),
        color_attachments: &[Some(target.get_color_attachment())],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    }));
    pass.set_render_pipeline(draw);
    pass.set_bind_group(0, sun, &offsets);
    pass.set_bind_group(1, shown, &[]);
    pass.set_bind_group(2, none, &[]);
    pass.set_bind_group(3, levels, &[]);
    let end = first + live;
    if end > pool.size {
        pass.draw(0..(end - pool.size) * 6, 0..1);
        pass.draw(first * 6..pool.size * 6, 0..1);
    } else {
        pass.draw(first * 6..end * 6, 0..1);
    }
    drop(pass);
    span.end(encoder);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;
    use p2_math::Vector;

    #[test]
    fn the_shaders_hold_the_same_light_and_push_numbers() {
        let sprites = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/particle.wesl"));
        assert_eq!(shader_const(sprites, "PUFF_SUN") as f32, PUFF_SUN);
        assert_eq!(shader_const(sprites, "LIGHT_LIMIT") as f32, LIGHT_LIMIT);
        let droplets = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/gpu_particles.wesl"));
        assert_eq!(shader_const(droplets, "LIGHT_LIMIT") as f32, LIGHT_LIMIT);
        let debris = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/debris.wesl"));
        assert_eq!(shader_const(debris, "LIGHT_LIMIT") as f32, LIGHT_LIMIT);
        assert_eq!(shader_const(droplets, "PUSHES"), PUSHES as f64);
        assert_eq!(shader_const(droplets, "UNPUSHED"), f64::from(UNPUSHED));
        assert_eq!(shader_const(droplets, "STREAK") as f32, STREAK);
        assert_eq!(shader_const(droplets, "MIST") as f32, MIST);
    }

    #[test]
    fn the_pool_grows_with_the_level_up_to_its_cap() {
        assert_eq!(pool_size(0), 0);
        assert_eq!(pool_size(5), 5 * POOL_PER_LEVEL);
        assert_eq!(pool_size(10), POOL_CAP);
        assert_eq!(pool_size(20), POOL_CAP);
    }

    #[test]
    fn the_pool_is_quiet_only_once_its_longest_droplet_is_over() {
        let longest = LONGEST_DROPLET_LIFE;
        let mut lives = Lives::default();
        lives.step(0.1, 0);
        assert_eq!(lives.live(64), 0, "an empty pool is quiet");
        lives.step(0.1, 3);
        assert_eq!(lives.live(64), 3);
        for _ in 0..100 {
            lives.step(0.0, 0);
        }
        assert_eq!(lives.live(64), 3, "a pause does not run the clock out");
        lives.step(longest * 0.5, 2);
        lives.step(longest * 0.5, 0);
        assert_eq!(lives.live(64), 5, "a droplet is never cut short");
        assert_eq!(lives.live(4), 4, "never more than the pool");
        lives.step(1.5, 0);
        assert_eq!(lives.live(64), 2, "the first births are over, the later ones still live");
        lives.step(longest, 0);
        assert_eq!(lives.live(64), 0);
        lives.step(0.1, 1);
        assert_eq!(lives.live(64), 1, "a new droplet wakes the pool");
    }

    #[test]
    fn ring_writes_wrap_and_keep_the_newest() {
        assert_eq!(ring_writes(2, 8, 3), (vec![RingWrite { slot: 2, from: 0, len: 3 }], 5));
        assert_eq!(ring_writes(6, 8, 4), (vec![RingWrite { slot: 6, from: 0, len: 2 }, RingWrite { slot: 0, from: 2, len: 2 }], 2));
        assert_eq!(ring_writes(3, 4, 10), (vec![RingWrite { slot: 3, from: 6, len: 1 }, RingWrite { slot: 0, from: 7, len: 3 }], 3));
        assert_eq!(ring_writes(5, 8, 0), (Vec::new(), 5));
        assert_eq!(ring_writes(5, 0, 3), (Vec::new(), 0));
    }

    #[test]
    fn a_push_holds_its_place_reach_and_speed() {
        Frame::assert_uniform_compat();
        let push = push_of(&Blast { at: Vector::new(1.0, 2.0, 3.0), radius: 48.0, push: 450.0, way: Vector::ZERO }, Vec3::new(10.0, 0.0, 0.0));
        assert_eq!((push.place.w, push.speed.x), (48.0, 450.0));
        assert_eq!(push.place.truncate(), Vec3::from(to_bevy(Vector::new(1.0, 2.0, 3.0))) + Vec3::new(10.0, 0.0, 0.0));
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(Droplet as "Droplet" in FILE, { place, velocity, colour, rect, shape, rest, light });
        shader_layout!(Push as "Push" in FILE, { place, speed });
        shader_layout!(Frame as "Frame" in FILE, { seconds, count, pushes, first, push });
    }
}
