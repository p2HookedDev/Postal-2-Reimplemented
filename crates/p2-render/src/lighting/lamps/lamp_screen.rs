use std::marker::PhantomData;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use bevy::app::{App, Plugin};
use bevy::asset::Handle;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::prelude::{Commands, Has, Local, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::UVec2;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferId, BufferUsages, CachedComputePipelineId, ComputePassDescriptor,
    ComputePipelineDescriptor, Extent3d, PipelineCache, RawBufferVec, SamplerBindingType, ShaderStages, StorageTextureAccess, Texture, TextureDescriptor, TextureDimension, TextureFormat, TextureId,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue, ViewQuery};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use super::LampAtlas;
use super::book::SMALLEST_BUFFER;
use super::page_bounds::PageBounds;
use super::page_pool::SunSource;
use super::screen_ao::shade_ao;
use super::shadow_mask::{PASS_BINDINGS_DEF, ScreenTexture, view_mask};
use super::sun_leaves::SunLeafBuffer;
use super::sun_squares::{SunLight, extract_sun};
use crate::gpu::readback_ring::ReadbackRing;
use crate::gpu::shaders::{ShaderDef, add_shaders};
use crate::gpu::stage_encoder::{BeforeMain, BeforeMainPasses, Prepared, StageEncoder};
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

const SCATTER_FILE: &str = "page_scatter.wesl";
const SCATTER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(SCATTER_FILE);
const SCATTER_LABEL: &str = "lamp page table scatter";
const SCATTER_ENTRY: &str = "scatter";
const SCATTER_GROUP: u32 = 64;
const FILE: &str = "lamp_screen.wesl";
const SCREEN_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "lamp screen";
const BOOK_LABEL: &str = "lamp screen book";
const REQUESTS_LABEL: &str = "lamp page requests";
const SPAN: &str = "lamp_screen";
const ENTRY: &str = "mark";
const SUN_FILE: &str = "sun_screen.wesl";
const SUN_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(SUN_FILE);
const SUN_LABEL: &str = "sun screen";
const SUN_SPAN: &str = "sun_screen";
const SUN_ENTRY: &str = "sun";
const GROUP_SIDE: u32 = 8;
const MOST_REQUESTS: u32 = 16384;
const WORD_BYTES: u64 = 4;
const WORD_BITS: u64 = 32;
/// The marks counted, the run words taken, the tiles walked inline, the lamps listed, lighting and looked up, then the
/// listed words.
const REQUESTS_HEAD: u64 = 6;
const REQUESTS_BYTES: u64 = WORD_BYTES * (REQUESTS_HEAD + MOST_REQUESTS as u64);
const SCREEN_HEAD_BYTES: u64 = 64;
const TILE_BYTES: u64 = 48;
const BLOCK_WORDS: u64 = (GROUP_SIDE * GROUP_SIDE / 4) as u64;
/// The runs start with room for 8 entries and 4 blocks a tile; a tile past the room is walked inline.
const RUN_WORDS_A_TILE: u64 = 8 + 4 * BLOCK_WORDS;
const MOST_RUN_BYTES: u64 = super::cells::MOST_BOOK_WORDS as u64 * WORD_BYTES;

/// The page table words the main view asked for in the newest frame read back; `fresh` until the allocator clears it.
#[derive(Resource, Default)]
pub(super) struct PageRequests {
    pub(super) words: Vec<u32>,
    pub(super) marked: u32,
    pub(super) run_words: u32,
    pub(super) inline_tiles: u32,
    /// The lamp screen's work: lamps its pixels listed, lamps that lit them, and shadow lookups.
    pub(super) walked: [u32; 3],
    pub(super) fresh: bool,
    pub(super) age: Duration,
    /// The request copy the words came from, and the one this frame's marks go to.
    pub(super) copy: u64,
    pub(super) next_copy: u64,
}

impl PageRequests {
    fn read(&mut self, bytes: &[u8]) -> bool {
        let mut words = bytes.as_chunks::<4>().0.iter().map(|bytes| u32::from_le_bytes(*bytes));
        let (Some(marked), Some(run_words), Some(inline_tiles)) = (words.next(), words.next(), words.next()) else { return false };
        let (Some(listed), Some(lighting), Some(lookups)) = (words.next(), words.next(), words.next()) else { return false };
        self.words.clear();
        self.words.extend(words.take(marked as usize));
        (self.marked, self.run_words, self.inline_tiles, self.walked) = (marked, run_words, inline_tiles, [listed, lighting, lookups]);
        true
    }
}

/// The lamp screen's tile records after their head, and its runs, for a view of `size` pixels.
pub(super) fn screen_bytes(size: UVec2) -> [u64; 2] {
    let tiles = u64::from(size.x.div_ceil(GROUP_SIDE)) * u64::from(size.y.div_ceil(GROUP_SIDE));
    [SCREEN_HEAD_BYTES + TILE_BYTES * tiles, (RUN_WORDS_A_TILE * WORD_BYTES * tiles).min(MOST_RUN_BYTES)]
}

/// The runs' bytes after a frame asked for `asked` words: half again past that when `bytes` held less, at most a binding.
pub(super) fn grown_runs(bytes: u64, asked: u32) -> u64 {
    let asked = u64::from(asked);
    if asked * WORD_BYTES <= bytes { bytes } else { ((asked + asked / 2) * WORD_BYTES).min(MOST_RUN_BYTES) }
}

/// The run words the newest frame read back asked for: the render world writes them, the main world grows the runs.
#[derive(Resource, Clone, Default)]
pub(super) struct RunWordsAsked(Arc<AtomicU32>);

impl RunWordsAsked {
    pub(super) fn get(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Resource)]
struct RequestsRead {
    requests: Buffer,
    ring: ReadbackRing,
}

#[derive(Resource)]
struct ScreenPipeline {
    no_normals: (Texture, TextureView),
    no_mask: (Texture, TextureView),
    no_bounds: (Texture, TextureView),
    layout: BindGroupLayoutDescriptor,
    book: BindGroupLayoutDescriptor,
    lamps: CachedComputePipelineId,
    sun: CachedComputePipelineId,
    /// Zeroed book buffers the sun pass reads until the lamp book is made: the read ones, the tiles and the blocks.
    no_book: [Buffer; 3],
}

/// The page pool's table, in the lamp lists buffer.
pub(super) enum PageTable {}
/// The static slots' overlay slots, in the lamp states buffer.
pub(super) enum OverlaySlots {}

/// Scatters one (word, value) list a frame into the buffer `T` names; each target keeps its own list, which a second
/// scatter in the same frame would overwrite before the GPU reads it.
#[derive(Resource)]
pub(super) struct TableScatter<T: Send + Sync + 'static = PageTable> {
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
    list: RawBufferVec<[u32; 2]>,
    group: Option<([BufferId; 2], BindGroup)>,
    target: PhantomData<T>,
}

impl<T: Send + Sync + 'static> TableScatter<T> {
    fn new(layout: BindGroupLayoutDescriptor, id: CachedComputePipelineId) -> Self {
        Self { layout, id, list: RawBufferVec::new(BufferUsages::STORAGE), group: None, target: PhantomData }
    }

    pub(super) fn ready(&self, cache: &PipelineCache) -> bool {
        cache.get_compute_pipeline(self.id).is_some()
    }

    /// Uploads `changes` as one list, after a head that counts them, and scatters them in this frame's prepared passes.
    pub(super) fn scatter(&mut self, changes: &[(u32, u32)], target: &Buffer, cache: &PipelineCache, device: &RenderDevice, queue: &RenderQueue, stage: &mut StageEncoder<Prepared>) {
        let Some(pipeline) = cache.get_compute_pipeline(self.id).filter(|_| !changes.is_empty()) else { return };
        let list = self.list.values_mut();
        list.clear();
        list.push([changes.len() as u32, 0]);
        list.extend(changes.iter().map(|&(word, value)| [word, value]));
        self.list.reserve(self.list.len().next_power_of_two(), device);
        self.list.write_buffer(device, queue);
        let Some(buffer) = self.list.buffer() else { return };
        let ids = [buffer.id(), target.id()];
        self.group.take_if(|(made, _)| *made != ids);
        let (_, group) = self
            .group
            .get_or_insert_with(|| (ids, device.create_bind_group(SCATTER_LABEL, &cache.get_bind_group_layout(&self.layout), &BindGroupEntries::sequential((buffer.as_entire_binding(), target.as_entire_binding())))));
        let mut pass = stage.encoder(device).begin_compute_pass(&ComputePassDescriptor { label: Some(SCATTER_LABEL), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &*group, &[]);
        pass.dispatch_workgroups((changes.len() as u32).div_ceil(SCATTER_GROUP), 1, 1);
    }
}

#[derive(Default)]
struct ScreenGroups {
    marks: Option<(BufferId, Buffer)>,
    view: Option<((TextureId, TextureId, BufferId, BufferId, TextureId, BufferId), BindGroup)>,
    book: Option<(([BufferId; 5], TextureViewId, TextureViewId), BindGroup)>,
}

/// Lists the lamps of each 8x8 tile of the main view, marks the shadow pages its pixels need, keeps each shadow
/// owner's visibility for the tile; then marks the sun's pages, writes the screen sun and reads the requested page list
/// back.
pub(super) struct LampScreenPlugin;

impl Plugin for LampScreenPlugin {
    fn build(&self, app: &mut App) {
        add_shaders(app, [FILE, SUN_FILE, SCATTER_FILE]);
        let asked = RunWordsAsked::default();
        app.insert_resource(asked.clone());
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .insert_resource(asked)
            .init_resource::<PageRequests>()
            .init_resource::<SunSource>()
            .init_resource::<SunLight>()
            .add_systems(ExtractSchedule, extract_sun)
            .add_systems(RenderStartup, init_screen)
            .add_systems(Render, read_requests.in_set(RenderSystems::PrepareResources).before(super::LampRenderSystems::Pages))
            .add_systems(RenderGraph, map_requests.in_set(RenderGraphSystems::Finish))
            .add_systems(Core3d, run_lamp_screen.in_set(BeforeMainPasses).before(shade_ao));
        crate::gpu::stage_encoder::build(app);
    }
}

/// One bit a lists word for the pages pixels read, then as many for the blend bands' next mips.
fn marks_bytes(lists_bytes: u64) -> u64 {
    2 * (lists_bytes / WORD_BYTES).div_ceil(WORD_BITS).max(1) * WORD_BYTES
}

fn init_screen(mut commands: Commands, cache: Res<PipelineCache>, device: Res<RenderDevice>) {
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, binding_types::texture_2d(TextureSampleType::Depth)),
                (1, binding_types::uniform_buffer::<ViewUniform>(true)),
                (2, binding_types::storage_buffer_sized(false, None)),
                (3, binding_types::storage_buffer_sized(false, None)),
                (4, binding_types::texture_2d(TextureSampleType::Float { filterable: false })),
                (5, binding_types::texture_storage_2d(TextureFormat::Rgba32Float, StorageTextureAccess::WriteOnly)),
                (6, binding_types::storage_buffer_read_only_sized(false, None)),
            ),
        ),
    );
    let book = BindGroupLayoutDescriptor::new(
        BOOK_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (3, binding_types::storage_buffer_read_only_sized(false, None)),
                (4, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (5, binding_types::sampler(SamplerBindingType::Filtering)),
                (12, binding_types::storage_buffer_read_only_sized(false, None)),
                (13, binding_types::storage_buffer_read_only_sized(false, None)),
                (14, binding_types::storage_buffer_sized(false, None)),
                (15, binding_types::storage_buffer_sized(false, None)),
                (16, binding_types::texture_2d(TextureSampleType::Uint)),
            ),
        ),
    );
    let pipeline = |label: &'static str, shader: Handle<Shader>, entry: &'static str| {
        cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(label.into()),
            layout: vec![layout.clone(), book.clone()],
            shader,
            shader_defs: [PASS_BINDINGS_DEF, ShaderDef::PageBounds.name()].into_iter().map(Into::into).collect(),
            entry_point: Some(entry.into()),
            ..Default::default()
        })
    };
    let (lamps, sun) = (pipeline(LABEL, SCREEN_SHADER, ENTRY), pipeline(SUN_LABEL, SUN_SHADER, SUN_ENTRY));
    let no_book = std::array::from_fn(|_| device.create_buffer(&BufferDescriptor { label: Some(BOOK_LABEL), size: SMALLEST_BUFFER as u64, usage: BufferUsages::STORAGE, mapped_at_creation: false }));
    let requests = device.create_buffer(&BufferDescriptor {
        label: Some(REQUESTS_LABEL),
        size: REQUESTS_BYTES,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let texel = |format: TextureFormat, usage: TextureUsages| {
        let texture = device.create_texture(&TextureDescriptor {
            label: Some(LABEL),
            size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        let view = texture.create_view(&TextureViewDescriptor::default());
        (texture, view)
    };
    let no_normals = texel(TextureFormat::Rgba8Unorm, TextureUsages::TEXTURE_BINDING);
    let no_mask = texel(TextureFormat::Rgba32Float, TextureUsages::STORAGE_BINDING);
    // Zero reads as bounds never drawn, which settle nothing.
    let no_bounds = texel(TextureFormat::R32Uint, TextureUsages::TEXTURE_BINDING);
    let device = device.wgpu_device();
    let scatter = BindGroupLayoutDescriptor::new(
        SCATTER_LABEL,
        &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (binding_types::storage_buffer_read_only_sized(false, None), binding_types::storage_buffer_sized(false, None))),
    );
    let scatter_id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some(SCATTER_LABEL.into()),
        layout: vec![scatter.clone()],
        shader: SCATTER_SHADER,
        entry_point: Some(SCATTER_ENTRY.into()),
        ..Default::default()
    });
    commands.insert_resource(TableScatter::<OverlaySlots>::new(scatter.clone(), scatter_id));
    commands.insert_resource(TableScatter::<PageTable>::new(scatter, scatter_id));
    commands.insert_resource(ScreenPipeline { no_normals, no_mask, no_bounds, layout, book, lamps, sun, no_book });
    commands.insert_resource(RequestsRead { requests, ring: ReadbackRing::new(device, REQUESTS_LABEL, REQUESTS_BYTES) });
}

fn read_requests(read: Option<Res<RequestsRead>>, mut requests: ResMut<PageRequests>, asked: Res<RunWordsAsked>) {
    let Some(read) = read else { return };
    requests.next_copy = read.ring.copies() + 1;
    read.ring.drain(|bytes, copy, copied| {
        if !requests.read(bytes) {
            return ControlFlow::Continue(());
        }
        (requests.fresh, requests.age, requests.copy) = (true, copied.elapsed(), copy);
        asked.0.store(requests.run_words, Ordering::Relaxed);
        ControlFlow::Break(())
    });
}

fn map_requests(read: Option<ResMut<RequestsRead>>) {
    if let Some(mut read) = read {
        read.ring.map_written();
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn run_lamp_screen(
    view: ViewQuery<(&ViewPrepassTextures, &ViewUniformOffset, Has<ChildCamera>), With<WorldCamera>>,
    cache: Res<PipelineCache>,
    pipeline: Res<ScreenPipeline>,
    (atlas, storage, images, view_uniforms, bounds): (Res<LampAtlas>, Res<RenderAssets<GpuShaderBuffer>>, Res<RenderAssets<GpuImage>>, Res<ViewUniforms>, Option<Res<PageBounds>>),
    (mask, source, leaves, fallback): (Res<ScreenTexture>, Res<SunSource>, Option<Res<SunLeafBuffer>>, Res<FallbackImage>),
    mut groups: Local<ScreenGroups>,
    mut stage: ResMut<StageEncoder<BeforeMain>>,
    mut read: ResMut<RequestsRead>,
    ctx: RenderContext,
) {
    let (prepass, offset, child) = view.into_inner();
    if child {
        return;
    }
    let Some(leaves) = leaves else { return };
    let book = atlas.book.as_ref().and_then(|book| Some([storage.get(&book.book)?, storage.get(&book.lists)?, storage.get(&book.states)?, storage.get(&book.screen_tiles)?, storage.get(&book.screen_blocks)?].map(|gpu| &gpu.buffer)));
    // Without the pool or the lamp book the sun pass still writes the screen sun, from the sun's leaves.
    let pool_on = atlas.pool_on() && book.is_some();
    let [no_read, no_tiles, no_blocks] = &pipeline.no_book;
    let bound = book.unwrap_or([no_read, no_read, no_read, no_tiles, no_blocks]);
    let shadows = atlas.image.as_ref().and_then(|image| images.get(image)).filter(|_| pool_on).unwrap_or(&fallback.d2);
    let (normal_texture, normals) = prepass.normal.as_ref().map_or((&pipeline.no_normals.0, &pipeline.no_normals.1), |normal| (&normal.texture.texture, &normal.texture.default_view));
    let size = prepass.size;
    let target = view_mask(&mask, &images, size).filter(|_| source.screen);
    let lamps = cache.get_compute_pipeline(pipeline.lamps).filter(|_| pool_on);
    if pool_on && lamps.is_none() {
        return;
    }
    let (Some(sun), Some(depth), Some(depth_texture), Some(uniform), Some(uniforms)) = (
        cache.get_compute_pipeline(pipeline.sun),
        prepass.depth_only_view(),
        prepass.depth.as_ref().map(|depth| &depth.texture.texture),
        view_uniforms.uniforms.binding(),
        view_uniforms.uniforms.buffer(),
    ) else {
        return;
    };
    if depth_texture.sample_count() > 1 {
        return;
    }
    let device = ctx.render_device();
    let groups = &mut *groups;
    let [_, lists, ..] = bound;
    let lists_id = lists.id();
    groups.marks.take_if(|(held, _)| *held != lists_id);
    let (_, marks) = &*groups.marks.get_or_insert_with(|| {
        let buffer = device.create_buffer(&BufferDescriptor { label: Some(LABEL), size: marks_bytes(lists.size()), usage: BufferUsages::STORAGE | BufferUsages::COPY_DST, mapped_at_creation: false });
        (lists_id, buffer)
    });
    let (mask_texture, mask_view) = target.map_or((&pipeline.no_mask.0, &pipeline.no_mask.1), |target| (&target.texture, &target.texture_view));
    let view_key = (depth_texture.id(), normal_texture.id(), uniforms.id(), marks.id(), mask_texture.id(), leaves.buffer.id());
    groups.view.take_if(|(held, _)| *held != view_key);
    let (_, view_group) = &*groups.view.get_or_insert_with(|| {
        let entries = BindGroupEntries::with_indices((
            (0, depth),
            (1, uniform),
            (2, marks.as_entire_binding()),
            (3, read.requests.as_entire_binding()),
            (4, normals),
            (5, mask_view),
            (6, leaves.buffer.as_entire_binding()),
        ));
        (view_key, device.create_bind_group(LABEL, &cache.get_bind_group_layout(&pipeline.layout), &entries))
    });
    let page_bounds = bounds.as_deref().and_then(|bounds| bounds.view(shadows)).unwrap_or(&pipeline.no_bounds.1);
    let book_key = (bound.map(Buffer::id), shadows.texture_view.id(), page_bounds.id());
    groups.book.take_if(|(held, _)| *held != book_key);
    let (_, book_group) = &*groups.book.get_or_insert_with(|| {
        let [book_buffer, lists, states, tiles, blocks] = bound.map(|buffer| buffer.as_entire_binding());
        let entries = BindGroupEntries::with_indices(((3, book_buffer), (4, &shadows.texture_view), (5, &shadows.sampler), (12, lists), (13, states), (14, tiles), (15, blocks), (16, page_bounds)));
        (book_key, device.create_bind_group(BOOK_LABEL, &cache.get_bind_group_layout(&pipeline.book), &entries))
    });
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = stage.encoder(device);
    encoder.clear_buffer(marks, 0, None);
    encoder.clear_buffer(&read.requests, 0, Some(REQUESTS_HEAD * WORD_BYTES));
    // The sun's few large pages go first, so a lamp request overflow never drops them.
    for (compute, label, span) in [(Some(sun), SUN_LABEL, SUN_SPAN), (lamps, LABEL, SPAN)].into_iter().filter_map(|(compute, label, span)| Some((compute?, label, span))) {
        let span = diagnostics.time_span(encoder, span);
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(label), timestamp_writes: None });
            pass.set_pipeline(compute);
            pass.set_bind_group(0, view_group, &[offset.offset]);
            pass.set_bind_group(1, book_group, &[]);
            pass.dispatch_workgroups(size.width.div_ceil(GROUP_SIDE), size.height.div_ceil(GROUP_SIDE), 1);
        }
        span.end(encoder);
    }
    if pool_on {
        let RequestsRead { requests, ring } = &mut *read;
        ring.copy_in(encoder, requests, REQUESTS_BYTES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    const SHADER: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_screen.wesl"));
    const BOOK: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_book.wesl"));
    const MARKS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/page_marks.wesl"));
    const SUN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/sun_screen.wesl"));

    fn shader_word(name: &str) -> u32 {
        shader_const(SHADER, name) as u32
    }

    fn book_word(name: &str) -> u32 {
        shader_const(BOOK, name) as u32
    }

    /// The shader's byte for a visibility, and what a material reads back from it.
    fn visibility_byte(seen: f32) -> u8 {
        (seen.clamp(0.0, 1.0).sqrt() * 255.0).round() as u8
    }

    fn byte_visibility(byte: u8) -> f32 {
        (f32::from(byte) / 255.0).powi(2)
    }

    #[derive(Debug, PartialEq)]
    enum Class {
        Lit,
        Drop,
        Mixed,
    }

    /// The shader's class for an owner with `levels` page mips from each pixel's visibility, None where the pixel's walk
    /// did not reach it.
    fn class(seen: &[Option<f32>], levels: u32) -> Class {
        let bytes = seen.iter().flatten().map(|&seen| visibility_byte(seen));
        let (shown, shaded) = bytes.fold((false, false), |(shown, shaded), byte| (shown || byte > 0, shaded || byte < 255));
        match (shown, shaded) {
            (false, _) if levels > 0 => Class::Drop,
            (true, true) => Class::Mixed,
            _ => Class::Lit,
        }
    }

    #[test]
    fn the_passes_dispatch_the_groups_the_shaders_declare() {
        assert_eq!(book_word("SCREEN_TILE_SIDE"), GROUP_SIDE);
        let tile_group = "@workgroup_size(SCREEN_TILE_SIDE, SCREEN_TILE_SIDE, 1)";
        assert!(SHADER.contains(tile_group) && SUN.contains(tile_group), "one dispatch size serves both passes");
        let scatter = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/page_scatter.wesl"));
        assert_eq!(shader_const(scatter, "GROUP_SIZE"), f64::from(SCATTER_GROUP));
    }

    #[test]
    fn the_request_list_holds_its_head_and_as_many_words_as_the_shader_writes() {
        assert_eq!(shader_const(MARKS, "MOST_REQUESTS"), f64::from(MOST_REQUESTS));
        assert_eq!(REQUESTS_BYTES, 4 * (6 + 16384));
    }

    #[test]
    fn a_request_list_reads_the_marks_counted_past_its_room_the_run_words_taken_the_inline_tiles_the_walk_and_its_words() {
        let list = |head: [u32; 6], words: &[u32]| head.iter().chain(words).flat_map(|word| word.to_le_bytes()).collect::<Vec<u8>>();
        let mut requests = PageRequests::default();
        assert!(requests.read(&list([2, 40, 3, 50, 20, 6], &[7, 8, 9])));
        assert_eq!((requests.marked, requests.run_words, requests.inline_tiles, requests.walked, &requests.words[..]), (2, 40, 3, [50, 20, 6], &[7, 8][..]));
        let full = list([MOST_REQUESTS + 100, 0, 0, 0, 0, 0], &[5; MOST_REQUESTS as usize]);
        assert_eq!(full.len() as u64, REQUESTS_BYTES);
        assert!(requests.read(&full));
        assert_eq!((requests.marked, requests.words.len()), (MOST_REQUESTS + 100, MOST_REQUESTS as usize));
        assert!(!requests.read(&[0; 8]));
    }

    #[test]
    fn the_screen_buffers_hold_a_head_a_record_and_a_run_a_tile_well_under_a_binding() {
        assert_eq!(16 * book_word("SCREEN_HEAD_QUADS"), SCREEN_HEAD_BYTES as u32);
        assert_eq!(16 * book_word("TILE_QUADS"), TILE_BYTES as u32);
        assert_eq!(MOST_RUN_BYTES, 128 << 20);
        for (width, height, tiles) in [(1920, 1080, 240 * 135), (2560, 1440, 320 * 180), (3840, 2160, 480 * 270)] {
            let [records, runs] = screen_bytes(UVec2::new(width, height));
            assert_eq!((records, runs), (64 + 48 * tiles, 288 * tiles));
            assert!(records.max(runs) < MOST_RUN_BYTES);
        }
        assert_eq!(screen_bytes(UVec2::new(7680, 4320))[1], MOST_RUN_BYTES);
    }

    #[test]
    fn a_tiles_counts_and_an_entry_keep_each_field_whole_at_its_most() {
        let [owners_shift, inline, record, mask_shift, code_shift, first_block, block_words] =
            ["TILE_OWNERS_SHIFT", "TILE_INLINE", "ENTRY_RECORD", "ENTRY_MASK_SHIFT", "ENTRY_CODE_SHIFT", "CODE_FIRST_BLOCK", "BLOCK_WORDS"].map(book_word);
        let [lists, lamps, owners] = ["MOST_TILE_LISTS", "MOST_TILE_LAMPS", "MOST_TILE_OWNERS"].map(shader_word);
        assert_eq!((lists, lamps, owners), (4, 256, 64));
        let counts = lamps | owners << owners_shift | inline;
        assert_eq!((counts & ((1 << owners_shift) - 1), (counts & !inline) >> owners_shift), (lamps, owners));
        let (mask, code) = ((1 << lists) - 1, u32::MAX >> code_shift);
        let entry = record | mask << mask_shift | code << code_shift;
        assert_eq!((entry & record, (entry >> mask_shift) & mask, entry >> code_shift), (record, mask, code));
        assert_eq!(record, u32::from(u16::MAX));
        assert!(mask_shift + lists <= code_shift);
        assert!(book_word("CODE_LIT") < first_block && first_block + owners - 1 <= code, "every block of a tile has a code");
        assert_eq!(u64::from(block_words), BLOCK_WORDS);
        assert_eq!(32 * shader_word("PIXEL_WORDS"), 3 * book_word("SCREEN_TILE_SIDE").pow(2), "two slot bits and a walked bit a pixel");
    }

    #[test]
    fn a_visibility_byte_keeps_dark_and_lit_exact_and_the_rest_close() {
        assert!(SHADER.contains("round(sqrt(saturate(seen)) * 255.0)"), "the shader's byte is the one these tests read");
        assert_eq!((visibility_byte(0.0), visibility_byte(1.0)), (0, 255));
        assert_eq!((byte_visibility(0), byte_visibility(255)), (0.0, 1.0));
        for step in 0..=1000u16 {
            let seen = f32::from(step) / 1000.0;
            assert!((byte_visibility(visibility_byte(seen)) - seen).abs() <= 1.0 / 255.0, "{seen}");
        }
    }

    #[test]
    fn an_owner_is_dropped_lit_or_given_a_block_by_what_its_pixels_saw() {
        assert_eq!(class(&[Some(0.0), None, Some(1e-6)], 5), Class::Drop);
        assert_eq!(class(&[None; 4], 5), Class::Drop);
        assert_eq!(class(&[None; 4], 0), Class::Lit, "a lamp without pages lights unshadowed");
        assert_eq!(class(&[Some(1.0), None, Some(0.999)], 5), Class::Lit);
        assert_eq!(class(&[Some(1.0), Some(0.0)], 5), Class::Mixed);
        assert_eq!(class(&[Some(0.5)], 5), Class::Mixed);
    }

    #[test]
    fn the_runs_grow_half_again_past_the_words_asked_in_whole_words_and_never_past_a_binding() {
        let runs = screen_bytes(UVec2::new(1920, 1080))[1];
        let words = (runs / WORD_BYTES) as u32;
        assert_eq!(grown_runs(runs, words), runs);
        assert_eq!(grown_runs(runs, words / 2), runs, "the runs never shrink");
        let more = u64::from(words + 1001);
        assert_eq!(grown_runs(runs, words + 1001), (more + more / 2) * WORD_BYTES);
        assert_eq!(grown_runs(0, 1) % WORD_BYTES, 0);
        assert_eq!(grown_runs(runs, u32::MAX), MOST_RUN_BYTES);
        assert_eq!(grown_runs(MOST_RUN_BYTES, u32::MAX), MOST_RUN_BYTES);
    }

    #[test]
    fn only_a_surface_turned_clearly_away_from_a_lamp_skips_its_pages() {
        assert!((-0.5..0.0).contains(&shader_const(MARKS, "BACK_FACING")), "a lit or grazing surface keeps its pages");
    }

    #[test]
    fn the_marks_hold_one_bit_a_lists_word() {
        assert_eq!(marks_bytes(4 * 32), 8);
        assert_eq!(marks_bytes(4 * 33), 16);
        assert_eq!(marks_bytes(0), 8);
        assert_eq!(shader_const(MARKS, "OPTIONAL_WORD"), f64::from(super::super::pages::OPTIONAL_WORD));
    }

    #[test]
    fn a_tile_writes_whole_texels_of_the_screen_suns_four_rows() {
        let reads = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
        assert_eq!(shader_const(reads, "SCREEN_SUN_PIXELS"), 4.0);
        assert_eq!(GROUP_SIDE % 4, 0);
    }
}
