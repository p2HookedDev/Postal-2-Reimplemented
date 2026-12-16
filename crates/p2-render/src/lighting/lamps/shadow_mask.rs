use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::{Camera, CameraUpdateSystems};
use bevy::core_pipeline::prepass::{NormalPrepass, ViewPrepassTextures};
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::prelude::{Commands, Has, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::light::ShadowFilteringMethod;
use bevy::math::UVec2;
use bevy::pbr::contact_shadows::{ContactShadows, ContactShadowsBuffer, ContactShadowsUniform, ViewContactShadowsUniformOffset};
use bevy::pbr::{GpuLights, LATE_SHADOW_PASS, LightMeta, ShadowSamplers, ViewLightsUniformOffset, ViewShadowBindings, per_view_shadow_pass};
use bevy::platform::collections::HashMap;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferId, BufferUsages, CachedComputePipelineId, CommandEncoder, ComputePassDescriptor,
    ComputePipeline, ComputePipelineDescriptor, Extent3d, Origin3d, PipelineCache, SamplerBindingType, ShaderStages, StorageTextureAccess, TexelCopyTextureInfo, Texture, TextureAspect,
    TextureDescriptor, TextureDimension, TextureFormat, TextureId, TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue, ViewQuery};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{Msaa, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use p2_host::settings::{ModernLevel, Settings};

use super::atlas::write_rows;
use super::screen_ao::{StepPipeline, UNFILTERED, written};
use super::sky_light::publish_sky;
use super::sun_leaves::SunLeafBuffer;
use super::{AtlasSizeSystems, MaterialAtlas, MaterialSlot, follow_atlas};
use crate::gpu::screen_pass::{ViewBindGroups, modern_level};
use crate::gpu::shaders::{add_shaders, shadow_filter_def};
use crate::gpu::stage_encoder::{BeforeMain, BeforeMainPasses, StageEncoder};
use crate::modern::sun_gate::SunOnScreen;
use crate::shadows::sun_levels::SunLevelAtlas;
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

const FILE: &str = "lamp_mask.wesl";
const MASK_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "lamp shadow mask";
const SUN_LABEL: &str = "lamp shadow mask sun";
pub(super) const MASK_PASS_DEF: &str = "LAMP_MASK_PASS";
const GROUP_SIDE: u32 = 8;
const SUN_ROWS_FROM: u32 = 1;
const SUN_PIXELS: u32 = 4;
pub(super) const AO_PIXELS: u32 = 4;
const MOVERS_LABEL: &str = "lamp shadow mask sun movers";
const MOVERS_BYTES: u64 = 4;
const READ_SLOTS: usize = 3;
const FREE: u8 = 0;
const WAITING: u8 = 1;
const MAPPED: u8 = 2;
const HEADER_FILE: &str = "screen_header.wesl";
const HEADER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(HEADER_FILE);
const HEADER_LABEL: &str = "screen header";
const HEADER_ENTRY: &str = "mark_header";
const HEADER_TEXEL: u32 = 5;
const ONE_TEXEL: Extent3d = Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };

struct ReadSlot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

#[derive(Resource)]
pub(super) struct MoversRead {
    seen: Buffer,
    slots: [ReadSlot; READ_SLOTS],
    writing: Option<usize>,
}

impl MoversRead {
    fn copy_out(&mut self, encoder: &mut CommandEncoder) {
        if self.writing.is_some() {
            return;
        }
        let Some(index) = self.slots.iter().position(|slot| slot.state.load(Ordering::Acquire) == FREE) else { return };
        let slot = &self.slots[index];
        encoder.copy_buffer_to_buffer(&self.seen, 0, &slot.buffer, 0, MOVERS_BYTES);
        slot.state.store(WAITING, Ordering::Release);
        self.writing = Some(index);
    }
}

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct ShadowMask {
    pub(super) image: Option<Handle<Image>>,
    size: UVec2,
    softness: u8,
}

impl MaterialAtlas for ShadowMask {
    const SLOT: MaterialSlot = MaterialSlot::NormalMap;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.image.clone()
    }
}

#[derive(Resource)]
pub(super) struct MaskPipeline {
    sun: BindGroupLayoutDescriptor,
    sun_contact: BindGroupLayoutDescriptor,
    layout: BindGroupLayoutDescriptor,
    pipelines: HashMap<MaskKey, CachedComputePipelineId>,
}

#[derive(Resource)]
struct HeaderPipeline {
    step: StepPipeline,
    stored: Texture,
    stored_view: TextureView,
    blank: Texture,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct MaskKey {
    filter: &'static str,
    contact: bool,
    softness: u8,
}

impl MaskKey {
    fn for_view(filter: Option<&ShadowFilteringMethod>, contact: bool, softness: u8) -> Self {
        Self { filter: shadow_filter_def(filter.copied().unwrap_or_default()), contact, softness }
    }
}

#[derive(Default)]
/// Keyed on the textures: Bevy makes new prepass depth and cascade views every frame, so the groups hold their own.
pub(super) struct MaskGroups {
    sun: Option<(([TextureId; 2], [BufferId; 2], Option<BufferId>), BindGroup)>,
    textures: Option<((TextureId, [TextureViewId; 3], BufferId), BindGroup)>,
}

fn depth_view(texture: &Texture, dimension: TextureViewDimension) -> TextureView {
    texture.create_view(&TextureViewDescriptor { dimension: Some(dimension), aspect: TextureAspect::DepthOnly, ..Default::default() })
}

/// The screen-space sun shadow mask and the screen texture header.
pub(super) struct ShadowMaskPlugin;

impl Plugin for ShadowMaskPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShadowMask>();
        app.add_systems(PostUpdate, (size_mask.after(CameraUpdateSystems).in_set(AtlasSizeSystems), follow_softness));
        follow_atlas::<ShadowMask>(app);
        app.add_plugins(ExtractResourcePlugin::<ShadowMask>::default());
        add_shaders(app, [FILE, HEADER_FILE]);
        let sight = SunOnScreen::default();
        app.insert_resource(sight.clone());
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .insert_resource(sight)
            .add_systems(RenderStartup, (init_mask_pipeline, init_movers_read, init_header_pipeline))
            .add_systems(Render, (queue_mask_pipeline, unmark_mask, read_movers).in_set(RenderSystems::PrepareResources))
            .add_systems(RenderGraph, map_movers.in_set(RenderGraphSystems::Finish))
            .add_systems(
                Core3d,
                (cast_shadows.in_set(BeforeMainPasses).after(per_view_shadow_pass::<LATE_SHADOW_PASS>), mark_header.in_set(BeforeMainPasses).after(publish_sky)),
            );
        crate::gpu::stage_encoder::build(app);
    }
}

fn size_mask(mut mask: ResMut<ShadowMask>, cameras: Query<(&Camera, Has<NormalPrepass>, &Msaa), With<WorldCamera>>, mut images: ResMut<Assets<Image>>) {
    let size = cameras
        .iter()
        .find_map(|(camera, normals, msaa)| camera.physical_target_size().filter(|_| normals && *msaa == Msaa::Off))
        .filter(|size| size.x > 0 && size.y > 0)
        .unwrap_or(UVec2::ZERO);
    if size == mask.size {
        return;
    }
    mask.size = size;
    mask.image = (size != UVec2::ZERO).then(|| images.add(mask_image(size)));
}

fn follow_softness(settings: Option<Res<Settings>>, mut mask: ResMut<ShadowMask>) {
    let softness = modern_level(settings.as_deref(), ModernLevel::ShadowFilter);
    if mask.softness != softness {
        mask.softness = softness;
    }
}

fn mask_image(size: UVec2) -> Image {
    let mut image = Image::new_uninit(Extent3d { width: size.x, height: mask_height(size.y), depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::Rgba32Float, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.usage |= TextureUsages::STORAGE_BINDING;
    image
}

pub(super) fn ao_rows_from(rows: u32) -> u32 {
    SUN_ROWS_FROM + rows.div_ceil(SUN_PIXELS)
}

pub(super) fn mask_height(rows: u32) -> u32 {
    ao_rows_from(rows) + rows.div_ceil(2).div_ceil(AO_PIXELS)
}

fn init_mask_pipeline(mut commands: Commands) {
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, binding_types::texture_2d(TextureSampleType::Depth)),
                (1, binding_types::texture_2d(TextureSampleType::Float { filterable: false })),
                (6, binding_types::texture_storage_2d(TextureFormat::Rgba32Float, StorageTextureAccess::WriteOnly)),
                (7, binding_types::storage_buffer_sized(false, None)),
                (8, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (9, binding_types::sampler(SamplerBindingType::Filtering)),
                (10, binding_types::storage_buffer_read_only_sized(false, None)),
            ),
        ),
    );
    let sun = BindGroupLayoutDescriptor::new(
        SUN_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, binding_types::uniform_buffer::<ViewUniform>(true)),
                (1, binding_types::uniform_buffer::<GpuLights>(true)),
                (5, binding_types::texture_2d_array(TextureSampleType::Depth)),
                (6, binding_types::sampler(SamplerBindingType::Comparison)),
                (20, binding_types::texture_2d(TextureSampleType::Depth)),
            ),
        ),
    );
    let sun_contact = BindGroupLayoutDescriptor::new(
        SUN_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, binding_types::uniform_buffer::<ViewUniform>(true)),
                (1, binding_types::uniform_buffer::<GpuLights>(true)),
                (5, binding_types::texture_2d_array(TextureSampleType::Depth)),
                (6, binding_types::sampler(SamplerBindingType::Comparison)),
                (16, binding_types::uniform_buffer::<ContactShadowsUniform>(true)),
                (20, binding_types::texture_2d(TextureSampleType::Depth)),
            ),
        ),
    );
    commands.insert_resource(MaskPipeline { sun, sun_contact, layout, pipelines: HashMap::default() });
}

fn init_movers_read(mut commands: Commands, device: Res<RenderDevice>) {
    let seen = device.create_buffer(&BufferDescriptor {
        label: Some(MOVERS_LABEL),
        size: MOVERS_BYTES,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let device = device.wgpu_device();
    let slot = || ReadSlot {
        buffer: device.create_buffer(&BufferDescriptor { label: Some(MOVERS_LABEL), size: MOVERS_BYTES, usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ, mapped_at_creation: false }),
        state: Arc::default(),
    };
    commands.insert_resource(MoversRead { seen, slots: std::array::from_fn(|_| slot()), writing: None });
}

fn init_header_pipeline(mut commands: Commands, cache: Res<PipelineCache>, device: Res<RenderDevice>) {
    let layout = BindGroupLayoutDescriptor::new(
        HEADER_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            ((0, binding_types::texture_2d(UNFILTERED)), (1, binding_types::uniform_buffer::<ViewUniform>(true)), (2, written(TextureFormat::Rgba32Float))),
        ),
    );
    let texel = |usage: TextureUsages| {
        device.create_texture(&TextureDescriptor {
            label: Some(HEADER_LABEL),
            size: ONE_TEXEL,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba32Float,
            usage,
            view_formats: &[],
        })
    };
    let stored = texel(TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC);
    commands.insert_resource(HeaderPipeline {
        step: StepPipeline::queue(&cache, HEADER_SHADER, HEADER_ENTRY, layout),
        stored_view: stored.create_view(&TextureViewDescriptor::default()),
        stored,
        blank: texel(TextureUsages::COPY_SRC),
    });
}

fn read_movers(read: Option<Res<MoversRead>>, sight: Res<SunOnScreen>) {
    let Some(read) = read else { return };
    for slot in read.slots.iter().filter(|slot| slot.state.load(Ordering::Acquire) == MAPPED) {
        let seen = slot.buffer.get_mapped_range(..).ok().and_then(|view| view.as_chunks::<4>().0.first().map(|bytes| u32::from_le_bytes(*bytes)));
        if let Some(seen) = seen {
            sight.record(seen);
        }
        slot.buffer.unmap();
        slot.state.store(FREE, Ordering::Release);
    }
}

fn map_movers(read: Option<ResMut<MoversRead>>) {
    let Some(mut read) = read else { return };
    let Some(index) = read.writing.take() else { return };
    let slot = &read.slots[index];
    if slot.state.load(Ordering::Acquire) != WAITING {
        return;
    }
    let state = slot.state.clone();
    slot.buffer.map_async(wgpu::MapMode::Read, .., move |result| state.store(if result.is_ok() { MAPPED } else { FREE }, Ordering::Release));
}

fn queue_mask_pipeline(
    cache: Res<PipelineCache>,
    mut pipeline: ResMut<MaskPipeline>,
    mask: Res<ShadowMask>,
    views: Query<(Option<&ShadowFilteringMethod>, Has<ContactShadows>), With<WorldCamera>>,
) {
    let MaskPipeline { sun, sun_contact, layout, pipelines } = &mut *pipeline;
    let softness = mask.softness;
    let settings = [ShadowFilteringMethod::Hardware2x2, ShadowFilteringMethod::Gaussian].into_iter().flat_map(|filter| [false, true].map(move |contact| MaskKey::for_view(Some(&filter), contact, softness)));
    if views.is_empty() {
        return;
    }
    for key in settings.chain(views.iter().map(|(filter, contact)| MaskKey::for_view(filter, contact, softness))) {
        pipelines.entry(key).or_insert_with(|| {
            cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some(LABEL.into()),
                layout: vec![if key.contact { sun_contact.clone() } else { sun.clone() }, layout.clone()],
                shader: MASK_SHADER,
                shader_defs: [Some(MASK_PASS_DEF), Some("DEPTH_PREPASS"), Some(key.filter), key.contact.then_some("CONTACT_SHADOWS"), crate::gpu::shaders::shadow_softness_def(key.softness).map(crate::gpu::shaders::ShaderDef::name)]
                    .into_iter()
                    .flatten()
                    .map(Into::into)
                    .collect(),
                entry_point: Some("shade".into()),
                ..Default::default()
            })
        });
    }
}

fn unmark_mask(mask: Res<ShadowMask>, images: Res<RenderAssets<GpuImage>>, queue: Res<RenderQueue>) {
    let Some(image) = mask.image.as_ref().and_then(|image| images.get(image)) else { return };
    write_rows(&queue, image, 0, &[[0.0; 4]; 5]);
}

fn ready_pipeline<'a>(pipeline: &MaskPipeline, cache: &'a PipelineCache, key: MaskKey) -> Option<&'a ComputePipeline> {
    let ready = |key: &MaskKey| pipeline.pipelines.get(key).and_then(|id| cache.get_compute_pipeline(*id));
    ready(&key).or_else(|| (0..=3).map(|softness| MaskKey { softness, ..key }).find_map(|key| ready(&key)))
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn cast_shadows(
    view: ViewQuery<
        (&ViewPrepassTextures, &ViewUniformOffset, &ViewLightsUniformOffset, &ViewShadowBindings, Option<&ViewContactShadowsUniformOffset>, Option<&ShadowFilteringMethod>, Has<ChildCamera>),
        With<WorldCamera>,
    >,
    cache: Res<PipelineCache>,
    pipeline: Res<MaskPipeline>,
    (view_uniforms, light_meta, shadow_samplers, contact_buffer): (Res<ViewUniforms>, Res<LightMeta>, Res<ShadowSamplers>, Res<ContactShadowsBuffer>),
    (sun_levels, fallback, leaves): (Res<SunLevelAtlas>, Res<FallbackImage>, Option<Res<SunLeafBuffer>>),
    mask: Res<ShadowMask>,
    images: Res<RenderAssets<GpuImage>>,
    mut groups: Local<MaskGroups>,
    mut stage: ResMut<StageEncoder<BeforeMain>>,
    mut movers: ResMut<MoversRead>,
    ctx: RenderContext,
) {
    let (prepass, offset, lights_offset, shadow_bindings, contact_offset, filter, child) = view.into_inner();
    let contact = contact_offset.zip(contact_buffer.0.binding()).zip(contact_buffer.0.buffer());
    let (Some(compute), Some(depth), Some(normals), Some(uniform), Some(uniforms), Some(lights), Some(lights_buffer), Some(target), Some(leaves)) = (
        ready_pipeline(&pipeline, &cache, MaskKey::for_view(filter, contact.is_some(), mask.softness)),
        prepass.depth.as_ref().map(|depth| &depth.texture.texture),
        prepass.normal_view(),
        view_uniforms.uniforms.binding(),
        view_uniforms.uniforms.buffer(),
        light_meta.view_gpu_lights.binding(),
        light_meta.view_gpu_lights.buffer(),
        mask.image.as_ref().and_then(|image| images.get(image)),
        leaves,
    ) else {
        return;
    };
    let size = prepass.size;
    let multisampled = depth.sample_count() > 1;
    if multisampled || target.texture_descriptor.size.width != size.width || target.texture_descriptor.size.height != mask_height(size.height) {
        return;
    }
    let levels = sun_levels.image.as_ref().and_then(|image| images.get(image)).unwrap_or(&fallback.d2);
    let cascades = &shadow_bindings.directional_light_depth_texture;
    let sun_ids = ([depth.id(), cascades.id()], [uniforms.id(), lights_buffer.id()], contact.as_ref().map(|(_, buffer)| buffer.id()));
    let offsets = [offset.offset, lights_offset.offset, contact.as_ref().map_or(0, |((at, _), _)| at.0)];
    let offsets = &offsets[..2 + usize::from(contact.is_some())];
    if groups.sun.as_ref().is_none_or(|(held, _)| *held != sun_ids) {
        let device = ctx.render_device();
        let comparison = &shadow_samplers.directional_light_comparison_sampler;
        let (cascades, depth) = (&depth_view(cascades, TextureViewDimension::D2Array), &depth_view(depth, TextureViewDimension::D2));
        let made = match contact {
            Some(((_, settings), _)) => device.create_bind_group(
                SUN_LABEL,
                &cache.get_bind_group_layout(&pipeline.sun_contact),
                &BindGroupEntries::with_indices(((0, uniform), (1, lights), (5, cascades), (6, comparison), (16, settings), (20, depth))),
            ),
            None => device.create_bind_group(
                SUN_LABEL,
                &cache.get_bind_group_layout(&pipeline.sun),
                &BindGroupEntries::with_indices(((0, uniform), (1, lights), (5, cascades), (6, comparison), (20, depth))),
            ),
        };
        groups.sun = Some((sun_ids, made));
    }
    let texture_ids = (depth.id(), [normals.id(), target.texture_view.id(), levels.texture_view.id()], leaves.buffer.id());
    if groups.textures.as_ref().is_none_or(|(held, _)| *held != texture_ids) {
        let made = ctx.render_device().create_bind_group(
            LABEL,
            &cache.get_bind_group_layout(&pipeline.layout),
            &BindGroupEntries::with_indices((
                (0, &depth_view(depth, TextureViewDimension::D2)),
                (1, normals),
                (6, &target.texture_view),
                (7, movers.seen.as_entire_binding()),
                (8, &levels.texture_view),
                (9, &levels.sampler),
                (10, leaves.buffer.as_entire_binding()),
            )),
        );
        groups.textures = Some((texture_ids, made));
    }
    let (Some((_, sun)), Some((_, textures))) = (&groups.sun, &groups.textures) else { return };
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = stage.encoder(ctx.render_device());
    let span = diagnostics.time_span(encoder, "lamp_shadow_mask");
    encoder.clear_buffer(&movers.seen, 0, None);
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(LABEL), timestamp_writes: None });
        pass.set_pipeline(compute);
        pass.set_bind_group(0, sun, offsets);
        pass.set_bind_group(1, textures, &[]);
        pass.dispatch_workgroups(size.width.div_ceil(GROUP_SIDE), size.height.div_ceil(GROUP_SIDE), 1);
    }
    span.end(encoder);
    if !child {
        movers.copy_out(encoder);
    }
}

// Every view rewrites the texel, blank when its header cannot be made, so none reads an earlier view's.
fn mark_header(
    view: ViewQuery<(&ViewPrepassTextures, &ViewUniformOffset)>,
    cache: Res<PipelineCache>,
    pipeline: Res<HeaderPipeline>,
    (view_uniforms, mask, images): (Res<ViewUniforms>, Res<ShadowMask>, Res<RenderAssets<GpuImage>>),
    mut view_groups: Local<ViewBindGroups<(TextureViewId, BufferId)>>,
    mut stage: ResMut<StageEncoder<BeforeMain>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (prepass, offset) = view.into_inner();
    let Some(target) = mask.image.as_ref().and_then(|image| images.get(image)) else { return };
    let size = target.texture_descriptor.size;
    if size.width <= HEADER_TEXEL {
        return;
    }
    let sized = size.width == prepass.size.width && size.height == mask_height(prepass.size.height);
    let device = ctx.render_device();
    let encoder = stage.encoder(device);
    // The mask cannot be sampled and stored in one dispatch, so the header goes in its own texture and is copied in.
    let source = match (pipeline.step.ready(&cache), view_uniforms.uniforms.binding(), view_uniforms.uniforms.buffer()) {
        (Some(compute), Some(uniform), Some(buffer)) if sized => {
            let group = view_groups.get_or_make(entity, (target.texture_view.id(), buffer.id()), || {
                device.create_bind_group(HEADER_LABEL, &pipeline.step.bind_layout(&cache), &BindGroupEntries::with_indices(((0, &target.texture_view), (1, uniform), (2, &pipeline.stored_view))))
            });
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(HEADER_LABEL), timestamp_writes: None });
            pass.set_pipeline(compute);
            pass.set_bind_group(0, group, &[offset.offset]);
            pass.dispatch_workgroups(1, 1, 1);
            &pipeline.stored
        }
        _ => &pipeline.blank,
    };
    encoder.copy_texture_to_texture(
        source.as_image_copy(),
        TexelCopyTextureInfo { texture: &target.texture, mip_level: 0, origin: Origin3d { x: HEADER_TEXEL, y: 0, z: 0 }, aspect: TextureAspect::All },
        ONE_TEXEL,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_pass_dispatches_the_groups_the_shader_declares() {
        assert_eq!(shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_mask.wesl")), "GROUP_SIDE"), f64::from(GROUP_SIDE));
    }

    #[test]
    fn the_mask_holds_a_header_row_and_the_suns_rows_and_takes_the_pass_writes() {
        let image = mask_image(UVec2::new(2560, 1440));
        assert_eq!((image.texture_descriptor.size.width, image.texture_descriptor.size.height), (2560, 1 + 360 + 180));
        assert!(image.texture_descriptor.usage.contains(TextureUsages::STORAGE_BINDING));
        assert_eq!(mask_height(5), 1 + 2 + 1);
        assert_eq!(ao_rows_from(5), 1 + 2);
    }

    #[test]
    fn the_ao_rows_hold_as_many_half_rows_a_texel_as_the_shaders_read() {
        let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
        assert_eq!(shader_const(lit, "SCREEN_AO_PIXELS"), f64::from(AO_PIXELS));
    }

    #[test]
    fn the_suns_rows_sit_where_the_shaders_read_them() {
        let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
        assert_eq!(shader_const(lit, "SCREEN_SUN_FROM"), f64::from(SUN_ROWS_FROM));
        assert_eq!(shader_const(lit, "SCREEN_SUN_PIXELS"), f64::from(SUN_PIXELS));
        assert_eq!(SUN_PIXELS, 4, "a channel for each pixel row of a texel");
        assert_eq!(GROUP_SIDE % SUN_PIXELS, 0, "a group's rows fill whole texels");
    }

    #[test]
    fn the_header_texel_sits_where_the_shaders_read_it_between_the_sky_flag_and_the_sky_light() {
        let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
        let texel = f64::from(HEADER_TEXEL);
        assert_eq!(shader_const(lit, "SCREEN_HEADER"), texel);
        assert!(shader_const(lit, "SCREEN_SKY_WRITTEN") < texel && texel < shader_const(lit, "SCREEN_SKY_SH"));
    }
}
