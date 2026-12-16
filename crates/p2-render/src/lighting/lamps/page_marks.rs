use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use bevy::app::{App, Plugin};
use bevy::asset::Handle;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::prelude::{Commands, Has, Local, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::light::ShadowFilteringMethod;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferId, BufferUsages, CachedComputePipelineId, CommandEncoder, ComputePassDescriptor,
    ComputePipelineDescriptor, Extent3d, PipelineCache, RawBufferVec, ShaderStages, Texture, TextureDescriptor, TextureDimension, TextureFormat, TextureId, TextureSampleType, TextureUsages,
    TextureView, TextureViewDescriptor, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue, ViewQuery};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::view::{ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use super::LampAtlas;
use super::shadow_mask::MASK_PASS_DEF;
use crate::gpu::shaders::{add_shaders, shadow_filter_def};
use crate::gpu::stage_encoder::{BeforeMain, BeforeMainPasses, Prepared, StageEncoder};
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

const SCATTER_FILE: &str = "page_scatter.wesl";
const SCATTER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(SCATTER_FILE);
const SCATTER_LABEL: &str = "lamp page table scatter";
const SCATTER_ENTRY: &str = "scatter";
const SCATTER_GROUP: u32 = 64;
const FILE: &str = "lamp_page_marks.wesl";
const MARKS_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "lamp page marks";
const BOOK_LABEL: &str = "lamp page marks book";
const REQUESTS_LABEL: &str = "lamp page requests";
const SPAN: &str = "lamp_page_marks";
const ENTRY: &str = "mark";
const GROUP_SIDE: u32 = 8;
const MOST_REQUESTS: u32 = 16384;
const WORD_BYTES: u64 = 4;
const WORD_BITS: u64 = 32;
const REQUESTS_BYTES: u64 = WORD_BYTES * (1 + MOST_REQUESTS as u64);
const READ_SLOTS: usize = 3;
const FREE: u8 = 0;
const WAITING: u8 = 1;
const MAPPED: u8 = 2;

/// The page table words the main view asked for in the newest frame read back; `fresh` until the allocator clears it.
#[derive(Resource, Default)]
pub(super) struct PageRequests {
    pub(super) words: Vec<u32>,
    pub(super) fresh: bool,
    pub(super) age: Duration,
}

struct ReadSlot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    frame: u64,
    copied: Instant,
}

#[derive(Resource)]
struct RequestsRead {
    requests: Buffer,
    slots: [ReadSlot; READ_SLOTS],
    writing: Option<usize>,
    frame: u64,
}

impl RequestsRead {
    fn copy_out(&mut self, encoder: &mut CommandEncoder) {
        if self.writing.is_some() {
            return;
        }
        let Some(index) = self.slots.iter().position(|slot| slot.state.load(Ordering::Acquire) == FREE) else { return };
        self.frame += 1;
        let slot = &mut self.slots[index];
        encoder.copy_buffer_to_buffer(&self.requests, 0, &slot.buffer, 0, REQUESTS_BYTES);
        slot.frame = self.frame;
        slot.copied = Instant::now();
        slot.state.store(WAITING, Ordering::Release);
        self.writing = Some(index);
    }
}

#[derive(Resource)]
struct MarksPipeline {
    no_normals: (Texture, TextureView),
    layout: BindGroupLayoutDescriptor,
    book: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
}

/// Scatters the page pool's table changes into the lamp lists buffer: one (word, value) list a frame.
#[derive(Resource)]
pub(super) struct TableScatter {
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
    list: RawBufferVec<[u32; 2]>,
}

impl TableScatter {
    pub(super) fn ready(&self, cache: &PipelineCache) -> bool {
        cache.get_compute_pipeline(self.id).is_some()
    }

    /// Uploads `changes` as one list, after a head that counts them, and scatters them in this frame's prepared passes.
    pub(super) fn scatter(&mut self, changes: &[(u32, u32)], lists: &Buffer, cache: &PipelineCache, device: &RenderDevice, queue: &RenderQueue, stage: &mut StageEncoder<Prepared>) {
        let Some(pipeline) = cache.get_compute_pipeline(self.id).filter(|_| !changes.is_empty()) else { return };
        let list = self.list.values_mut();
        list.clear();
        list.push([changes.len() as u32, 0]);
        list.extend(changes.iter().map(|&(word, value)| [word, value]));
        self.list.reserve(self.list.len().next_power_of_two(), device);
        self.list.write_buffer(device, queue);
        let Some(buffer) = self.list.buffer() else { return };
        let group = device.create_bind_group(SCATTER_LABEL, &cache.get_bind_group_layout(&self.layout), &BindGroupEntries::sequential((buffer.as_entire_binding(), lists.as_entire_binding())));
        let mut pass = stage.encoder(device).begin_compute_pass(&ComputePassDescriptor { label: Some(SCATTER_LABEL), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((changes.len() as u32).div_ceil(SCATTER_GROUP), 1, 1);
    }
}

#[derive(Default)]
struct MarkGroups {
    marks: Option<(BufferId, Buffer)>,
    view: Option<((TextureId, TextureId, BufferId, BufferId), BindGroup)>,
    book: Option<([BufferId; 3], BindGroup)>,
}

/// Marks the shadow pages the main view's pixels need and reads the requested page list back.
pub(super) struct PageMarksPlugin;

impl Plugin for PageMarksPlugin {
    fn build(&self, app: &mut App) {
        add_shaders(app, [FILE, SCATTER_FILE]);
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_resource::<PageRequests>()
            .add_systems(RenderStartup, init_marks)
            .add_systems(Render, read_requests.in_set(RenderSystems::PrepareResources).before(super::LampRenderSystems::Pages))
            .add_systems(RenderGraph, map_requests.in_set(RenderGraphSystems::Finish))
            .add_systems(Core3d, mark_pages.in_set(BeforeMainPasses));
        crate::gpu::stage_encoder::build(app);
    }
}

/// One bit a lists word for the pages pixels read, then as many for the blend bands' next mips.
fn marks_bytes(lists_bytes: u64) -> u64 {
    2 * (lists_bytes / WORD_BYTES).div_ceil(WORD_BITS).max(1) * WORD_BYTES
}

fn init_marks(mut commands: Commands, cache: Res<PipelineCache>, device: Res<RenderDevice>) {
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
            ),
        ),
    );
    let book = BindGroupLayoutDescriptor::new(
        BOOK_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (3, binding_types::storage_buffer_read_only_sized(false, None)),
                (12, binding_types::storage_buffer_read_only_sized(false, None)),
                (13, binding_types::storage_buffer_read_only_sized(false, None)),
            ),
        ),
    );
    let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some(LABEL.into()),
        layout: vec![layout.clone(), book.clone()],
        shader: MARKS_SHADER,
        shader_defs: vec![
            MASK_PASS_DEF.into(),
            shadow_filter_def(ShadowFilteringMethod::Hardware2x2).into(),
        ],
        entry_point: Some(ENTRY.into()),
        ..Default::default()
    });
    let requests = device.create_buffer(&BufferDescriptor {
        label: Some(REQUESTS_LABEL),
        size: REQUESTS_BYTES,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let no_normals = device.create_texture(&TextureDescriptor {
        label: Some(LABEL),
        size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let no_normals = (no_normals.clone(), no_normals.create_view(&TextureViewDescriptor::default()));
    let device = device.wgpu_device();
    let slot = || ReadSlot {
        buffer: device.create_buffer(&BufferDescriptor { label: Some(REQUESTS_LABEL), size: REQUESTS_BYTES, usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ, mapped_at_creation: false }),
        state: Arc::default(),
        frame: 0,
        copied: Instant::now(),
    };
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
    commands.insert_resource(TableScatter { layout: scatter, id: scatter_id, list: RawBufferVec::new(BufferUsages::STORAGE) });
    commands.insert_resource(MarksPipeline { no_normals, layout, book, id });
    commands.insert_resource(RequestsRead { requests, slots: std::array::from_fn(|_| slot()), writing: None, frame: 0 });
}

fn read_requests(read: Option<Res<RequestsRead>>, mut requests: ResMut<PageRequests>) {
    let Some(read) = read else { return };
    let mapped = || read.slots.iter().filter(|slot| slot.state.load(Ordering::Acquire) == MAPPED);
    if let Some(newest) = mapped().max_by_key(|slot| slot.frame)
        && let Ok(view) = newest.buffer.get_mapped_range(..)
    {
        let mut words = view.as_chunks::<4>().0.iter().map(|bytes| u32::from_le_bytes(*bytes));
        if let Some(count) = words.next() {
            requests.words.clear();
            requests.words.extend(words.take(count as usize));
            (requests.fresh, requests.age) = (true, newest.copied.elapsed());
        }
    }
    for slot in mapped() {
        slot.buffer.unmap();
        slot.state.store(FREE, Ordering::Release);
    }
}

fn map_requests(read: Option<ResMut<RequestsRead>>) {
    let Some(mut read) = read else { return };
    let Some(index) = read.writing.take() else { return };
    let slot = &read.slots[index];
    if slot.state.load(Ordering::Acquire) != WAITING {
        return;
    }
    let state = slot.state.clone();
    slot.buffer.map_async(wgpu::MapMode::Read, .., move |result| state.store(if result.is_ok() { MAPPED } else { FREE }, Ordering::Release));
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn mark_pages(
    view: ViewQuery<(&ViewPrepassTextures, &ViewUniformOffset, Has<ChildCamera>), With<WorldCamera>>,
    cache: Res<PipelineCache>,
    pipeline: Res<MarksPipeline>,
    (atlas, storage, view_uniforms): (Res<LampAtlas>, Res<RenderAssets<GpuShaderBuffer>>, Res<ViewUniforms>),
    mut groups: Local<MarkGroups>,
    mut stage: ResMut<StageEncoder<BeforeMain>>,
    mut read: ResMut<RequestsRead>,
    ctx: RenderContext,
) {
    let (prepass, offset, child) = view.into_inner();
    if child || !atlas.pool_on() {
        return;
    }
    let Some(book) = &atlas.book else { return };
    let (normal_texture, normals) = prepass.normal.as_ref().map_or((&pipeline.no_normals.0, &pipeline.no_normals.1), |normal| (&normal.texture.texture, &normal.texture.default_view));
    let (Some(compute), Some(depth), Some(depth_texture), Some(uniform), Some(uniforms), Some(book_buffer), Some(lists), Some(states)) = (
        cache.get_compute_pipeline(pipeline.id),
        prepass.depth_only_view(),
        prepass.depth.as_ref().map(|depth| &depth.texture.texture),
        view_uniforms.uniforms.binding(),
        view_uniforms.uniforms.buffer(),
        storage.get(&book.book),
        storage.get(&book.lists),
        storage.get(&book.states),
    ) else {
        return;
    };
    if depth_texture.sample_count() > 1 {
        return;
    }
    let device = ctx.render_device();
    let groups = &mut *groups;
    let lists_id = lists.buffer.id();
    groups.marks.take_if(|(held, _)| *held != lists_id);
    let (_, marks) = &*groups.marks.get_or_insert_with(|| {
        let buffer = device.create_buffer(&BufferDescriptor { label: Some(LABEL), size: marks_bytes(lists.buffer.size()), usage: BufferUsages::STORAGE | BufferUsages::COPY_DST, mapped_at_creation: false });
        (lists_id, buffer)
    });
    let view_key = (depth_texture.id(), normal_texture.id(), uniforms.id(), marks.id());
    groups.view.take_if(|(held, _)| *held != view_key);
    let (_, view_group) = &*groups.view.get_or_insert_with(|| {
        let entries = BindGroupEntries::with_indices(((0, depth), (1, uniform), (2, marks.as_entire_binding()), (3, read.requests.as_entire_binding()), (4, normals)));
        (view_key, device.create_bind_group(LABEL, &cache.get_bind_group_layout(&pipeline.layout), &entries))
    });
    let book_key = [book_buffer.buffer.id(), lists_id, states.buffer.id()];
    groups.book.take_if(|(held, _)| *held != book_key);
    let (_, book_group) = &*groups.book.get_or_insert_with(|| {
        let entries = BindGroupEntries::with_indices(((3, book_buffer.buffer.as_entire_binding()), (12, lists.buffer.as_entire_binding()), (13, states.buffer.as_entire_binding())));
        (book_key, device.create_bind_group(BOOK_LABEL, &cache.get_bind_group_layout(&pipeline.book), &entries))
    });
    let size = prepass.size;
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = stage.encoder(device);
    let span = diagnostics.time_span(encoder, SPAN);
    encoder.clear_buffer(marks, 0, None);
    encoder.clear_buffer(&read.requests, 0, Some(WORD_BYTES));
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(LABEL), timestamp_writes: None });
        pass.set_pipeline(compute);
        pass.set_bind_group(0, view_group, &[offset.offset]);
        pass.set_bind_group(1, book_group, &[]);
        pass.dispatch_workgroups(size.width.div_ceil(GROUP_SIDE), size.height.div_ceil(GROUP_SIDE), 1);
    }
    span.end(encoder);
    read.copy_out(encoder);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    const SHADER: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_page_marks.wesl"));

    #[test]
    fn the_passes_dispatch_the_groups_the_shaders_declare() {
        assert_eq!(shader_const(SHADER, "GROUP_SIDE"), f64::from(GROUP_SIDE));
        let scatter = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/page_scatter.wesl"));
        assert_eq!(shader_const(scatter, "GROUP_SIZE"), f64::from(SCATTER_GROUP));
    }

    #[test]
    fn the_request_list_holds_the_count_and_as_many_words_as_the_shader_writes() {
        assert_eq!(shader_const(SHADER, "MOST_REQUESTS"), f64::from(MOST_REQUESTS));
        assert_eq!(REQUESTS_BYTES, 4 * (1 + 16384));
    }

    #[test]
    fn only_a_surface_turned_clearly_away_from_a_lamp_skips_its_pages() {
        assert!((-0.5..0.0).contains(&shader_const(SHADER, "BACK_FACING")), "a lit or grazing surface keeps its pages");
    }

    #[test]
    fn the_marks_hold_one_bit_a_lists_word() {
        assert_eq!(marks_bytes(4 * 32), 8);
        assert_eq!(marks_bytes(4 * 33), 16);
        assert_eq!(marks_bytes(0), 8);
        assert_eq!(shader_const(SHADER, "OPTIONAL_WORD"), f64::from(super::super::pages::OPTIONAL_WORD));
    }
}
