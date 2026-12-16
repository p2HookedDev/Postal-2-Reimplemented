use std::sync::Arc;

use bevy::asset::{AssetId, Handle};
use bevy::ecs::prelude::{Local, Res, ResMut};
use bevy::image::Image;
use bevy::math::UVec4;
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef, VertexBufferLayout};
use bevy::render::diagnostic::DiagnosticsRecorder;
use bevy::render::mesh::allocator::{MeshAllocator, MeshBufferSlice};
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::render_resource::binding_types::{sampler, storage_buffer_read_only_sized, texture_2d};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, Buffer,
    BufferDescriptor, BufferUsages, CachedRenderPipelineId, ColorTargetState, ColorWrites, CommandEncoder, FragmentState, IndexFormat, LoadOp,
    Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, SamplerBindingType,
    ShaderStages, StoreOp, TextureFormat, TextureSampleType, TextureViewId, VertexState,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::GpuImage;
use bevy::shader::Shader;
use rustc_hash::FxHashMap;

use super::LampAtlas;
use crate::gpu::screen_pass::shader_bytes;
use crate::gpu::stage_encoder::{Prepared, StageEncoder};
use super::atlas::{GUARD_TEXELS, NEAR, LampStates, PlainTilesDrawn, record_timed};
use super::book::MoverTileGpu;
use super::faces::DETAIL_UNIT;
use super::movers::{Drawn, MOST_MOVER_TILES, MoverCaster, MoverTile, MoverTiles};
use super::direction_cells::LampRange;

pub(super) const FILE: &str = "mover_caster.wesl";
const MOVER_CASTER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);

const CASTER_SIZE: u64 = 144;
const JOINT_SIZE: u64 = 64;

const MIN: BlendComponent = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Min };
pub(super) const NEAREST: BlendState = BlendState { color: MIN, alpha: MIN };

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Skin {
    Rigid,
    Skinned,
}

pub(super) fn view_rows(axes: [[f32; 3]; 3], lamp_at: [f32; 3], radius: f32, size: u32, tan_half: f32, first_joint: f32) -> [[f32; 4]; 5] {
    let half = 0.5 * size as f32;
    let depth_a = radius / (radius - NEAR).max(1.0);
    let [[ax, ay, az], [bx, by, bz], [cx, cy, cz]] = axes;
    let [px, py, pz] = lamp_at;
    [[ax, ay, az, 0.0], [bx, by, bz, 0.0], [cx, cy, cz, 0.0], [px, py, pz, 1.0 / radius], [(half - GUARD_TEXELS) / half / tan_half, depth_a, -NEAR * depth_a, first_joint]]
}

fn caster_record(bytes: &mut Vec<u8>, tile: &MoverTile, caster: &MoverCaster) {
    let (right, up) = tile.sides();
    let first_joint = caster.joints.as_ref().map_or(0, |joints| joints.start);
    let mut rows = view_rows([right, up, tile.axis].map(|axis| axis.to_array()), tile.lamp_at.to_array(), tile.lamp_radius, tile.size, tile.tan_half, first_joint as f32);
    rows[2][3] = caster.cut.map_or(0.0, |(_, cutoff)| cutoff);
    let world_from_mesh = caster.world_from_mesh.to_cols_array();
    bytes.extend(rows.iter().flatten().chain(&world_from_mesh).flat_map(|value| value.to_le_bytes()));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    x: u32,
    y: u32,
    size: u32,
    lamp: u32,
}

impl Held {
    fn of(tile: &MoverTile) -> Self {
        Self { x: tile.x, y: tile.y, size: tile.size, lamp: tile.lamp }
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.x < other.x + other.size && other.x < self.x + self.size && self.y < other.y + other.size && other.y < self.y + self.size
    }
}

fn forget_under(held: &mut FxHashMap<(u32, u32), Held>, square: &Held) {
    let units = square.size / DETAIL_UNIT;
    for corner in (0..units).flat_map(|y| (0..units).map(move |x| (square.x + x * DETAIL_UNIT, square.y + y * DETAIL_UNIT))) {
        held.remove(&corner);
    }
    for bit in square.size.trailing_zeros() + 1..u32::BITS {
        let corner = (square.x >> bit << bit, square.y >> bit << bit);
        if held.get(&corner).is_some_and(|old| old.overlaps(square)) {
            held.remove(&corner);
        }
    }
}

fn changed_ranges<'a>(before: &'a [LampRange], now: &'a [LampRange]) -> impl Iterator<Item = (u32, UVec4)> + 'a {
    let lost = before.iter().filter(move |old| now.iter().all(|range| range.lamp != old.lamp)).map(|old| (old.lamp, UVec4::ZERO));
    let fresh = now.iter().filter(move |range| !before.contains(range)).map(|range| (range.lamp, range.held()));
    lost.chain(fresh)
}

struct CasterLayouts {
    caster: BindGroupLayoutDescriptor,
    joints: BindGroupLayoutDescriptor,
    empty: BindGroupLayoutDescriptor,
    image: BindGroupLayoutDescriptor,
    clear: CachedRenderPipelineId,
}

#[derive(Default)]
pub(super) struct MoverDraw {
    cell_rows: Vec<[f32; 4]>,
    tile_row: Vec<u8>,
    layouts: Option<CasterLayouts>,
    pipelines: [FxHashMap<MeshVertexBufferLayoutRef, Option<CachedRenderPipelineId>>; 4],
    image_groups: FxHashMap<AssetId<Image>, (TextureViewId, BindGroup)>,
    empty_group: Option<BindGroup>,
    caster_records: Option<(Buffer, BindGroup)>,
    joints: Option<(Buffer, BindGroup)>,
    key: Option<(usize, AssetId<Image>, AssetId<ShaderBuffer>)>,
    held: FxHashMap<(u32, u32), Held>,
    ranges: Vec<LampRange>,
    by_mover: Vec<usize>,
    bytes: Vec<u8>,
}

pub(super) fn pipeline(
    cache: &PipelineCache,
    shader: Handle<Shader>,
    label: &'static str,
    layout: Vec<BindGroupLayoutDescriptor>,
    [vertex, fragment]: [&'static str; 2],
    buffers: Vec<VertexBufferLayout>,
    blend: Option<BlendState>,
) -> CachedRenderPipelineId {
    cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some(label.into()),
        layout,
        vertex: VertexState { shader: shader.clone(), entry_point: Some(vertex.into()), buffers, ..Default::default() },
        fragment: Some(FragmentState {
            shader,
            entry_point: Some(fragment.into()),
            targets: vec![Some(ColorTargetState { format: TextureFormat::R16Float, blend, write_mask: ColorWrites::ALL })],
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn caster_layouts(cache: &PipelineCache) -> CasterLayouts {
    CasterLayouts {
        caster: BindGroupLayoutDescriptor::new("mover_caster", &BindGroupLayoutEntries::single(ShaderStages::VERTEX, storage_buffer_read_only_sized(false, None))),
        joints: BindGroupLayoutDescriptor::new("mover_caster_joints", &BindGroupLayoutEntries::single(ShaderStages::VERTEX, storage_buffer_read_only_sized(false, None))),
        empty: BindGroupLayoutDescriptor::new("mover_caster_empty", &[]),
        image: BindGroupLayoutDescriptor::new(
            "mover_caster_image",
            &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering))),
        ),
        clear: pipeline(cache, MOVER_CASTER_SHADER, "mover tile clear", Vec::new(), ["clear_vertex", "clear_fragment"], Vec::new(), None),
    }
}

fn caster_pipeline(cache: &PipelineCache, layouts: &CasterLayouts, layout: &MeshVertexBufferLayoutRef, skin: Skin, masked: bool) -> Option<CachedRenderPipelineId> {
    let (mut attributes, entry, mut groups) = match skin {
        Skin::Rigid => (vec![Mesh::ATTRIBUTE_POSITION.at_shader_location(0)], "rigid_vertex", vec![layouts.caster.clone(), layouts.empty.clone()]),
        Skin::Skinned => (
            vec![Mesh::ATTRIBUTE_POSITION.at_shader_location(0), Mesh::ATTRIBUTE_JOINT_INDEX.at_shader_location(1), Mesh::ATTRIBUTE_JOINT_WEIGHT.at_shader_location(2)],
            "skinned_vertex",
            vec![layouts.caster.clone(), layouts.joints.clone()],
        ),
    };
    let entries = if masked {
        attributes.push(Mesh::ATTRIBUTE_UV_0.at_shader_location(3));
        groups.push(layouts.image.clone());
        [if skin == Skin::Rigid { "rigid_masked_vertex" } else { "skinned_masked_vertex" }, "masked_fragment"]
    } else {
        if skin == Skin::Rigid {
            groups.pop();
        }
        [entry, "fragment"]
    };
    let buffer = layout.0.get_layout(&attributes).ok()?;
    Some(pipeline(cache, MOVER_CASTER_SHADER, "mover tile", groups, entries, vec![buffer], Some(NEAREST)))
}

fn kept<'a>(slot: &'a mut Option<(Buffer, BindGroup)>, device: &RenderDevice, label: &'static str, size: u64, usage: BufferUsages, group: impl FnOnce(&Buffer) -> BindGroup) -> &'a (Buffer, BindGroup) {
    *slot = slot.take().filter(|(buffer, _)| buffer.size() >= size);
    slot.get_or_insert_with(|| {
        let buffer = device.create_buffer(&BufferDescriptor { label: Some(label), size: size.next_power_of_two(), usage: usage | BufferUsages::COPY_DST, mapped_at_creation: false });
        let group = group(&buffer);
        (buffer, group)
    })
}

struct Sources<'a> {
    meshes: &'a RenderAssets<RenderMesh>,
    allocator: &'a MeshAllocator,
    cache: &'a PipelineCache,
    images: &'a RenderAssets<GpuImage>,
    device: &'a RenderDevice,
}

struct CasterDraw<'a> {
    pipeline: &'a RenderPipeline,
    skin: Skin,
    image: Option<AssetId<Image>>,
    tile: u32,
    record: u32,
    vertices: MeshBufferSlice<'a>,
    indices: Option<(MeshBufferSlice<'a>, IndexFormat, u32)>,
}

enum Ready<'a> {
    Draw(CasterDraw<'a>),
    Never,
    Waiting,
}

fn image_group(image: AssetId<Image>, sources: &Sources, layouts: &CasterLayouts, groups: &mut FxHashMap<AssetId<Image>, (TextureViewId, BindGroup)>) -> bool {
    let Some(gpu) = sources.images.get(image) else { return false };
    if groups.get(&image).is_none_or(|(view, _)| *view != gpu.texture_view.id()) {
        let layout = sources.cache.get_bind_group_layout(&layouts.image);
        let group = sources.device.create_bind_group(None, &layout, &BindGroupEntries::sequential((&gpu.texture_view, &gpu.sampler)));
        groups.insert(image, (gpu.texture_view.id(), group));
    }
    true
}

fn caster_draw<'a>(
    caster: &MoverCaster,
    sources: &Sources<'a>,
    layouts: &CasterLayouts,
    pipelines: &mut [FxHashMap<MeshVertexBufferLayoutRef, Option<CachedRenderPipelineId>>; 4],
    image_groups: &mut FxHashMap<AssetId<Image>, (TextureViewId, BindGroup)>,
) -> Ready<'a> {
    let Some(mesh) = sources.meshes.get(caster.mesh) else { return Ready::Waiting };
    let skin = if caster.joints.is_some() { Skin::Skinned } else { Skin::Rigid };
    let image = caster.cut.map(|(image, _)| image);
    if image.is_some_and(|image| !image_group(image, sources, layouts, image_groups)) {
        return Ready::Waiting;
    }
    let pipelines = &mut pipelines[skin as usize * 2 + usize::from(image.is_some())];
    let id = match pipelines.get(&mesh.layout) {
        Some(&id) => id,
        None => *pipelines.entry(mesh.layout.clone()).or_insert_with(|| caster_pipeline(sources.cache, layouts, &mesh.layout, skin, image.is_some())),
    };
    let Some(id) = id else { return Ready::Never };
    let (Some(pipeline), Some(vertices)) = (sources.cache.get_render_pipeline(id), sources.allocator.mesh_vertex_slice(&caster.mesh)) else { return Ready::Waiting };
    let indices = match mesh.buffer_info {
        RenderMeshBufferInfo::Indexed { count, index_format } => match sources.allocator.mesh_index_slice(&caster.mesh) {
            Some(_) if count == 0 => return Ready::Never,
            Some(indices) => Some((indices, index_format, count)),
            None => return Ready::Waiting,
        },
        RenderMeshBufferInfo::NonIndexed => None,
    };
    Ready::Draw(CasterDraw { pipeline, skin, image, tile: 0, record: 0, vertices, indices })
}

#[expect(clippy::too_many_arguments, reason = "one render pass, its target and everything it binds")]
fn draw_squares(
    encoder: &mut CommandEncoder,
    device: &RenderDevice,
    target: &GpuImage,
    clear: &RenderPipeline,
    squares: &[&MoverTile],
    casts: &[CasterDraw],
    records: &BindGroup,
    joints: Option<&BindGroup>,
    (empty, images): (&BindGroup, &FxHashMap<AssetId<Image>, (TextureViewId, BindGroup)>),
) {
    let pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("mover tiles"),
        color_attachments: &[Some(RenderPassColorAttachment { view: &target.texture_view, depth_slice: None, resolve_target: None, ops: Operations { load: LoadOp::Load, store: StoreOp::Store } })],
        ..Default::default()
    });
    let mut pass = TrackedRenderPass::new(device, pass);
    pass.set_render_pipeline(clear);
    for tile in squares {
        pass.set_viewport(tile.x as f32, tile.y as f32, tile.size as f32, tile.size as f32, 0.0, 1.0);
        pass.set_scissor_rect(tile.x, tile.y, tile.size, tile.size);
        pass.draw(0..3, 0..1);
    }
    let mut aimed = None;
    for draw in casts {
        pass.set_render_pipeline(draw.pipeline);
        pass.set_bind_group(0, records, &[]);
        if let (Skin::Skinned, Some(joints)) = (draw.skin, joints) {
            pass.set_bind_group(1, joints, &[]);
        }
        if let Some((_, image)) = draw.image.and_then(|image| images.get(&image)) {
            if draw.skin == Skin::Rigid {
                pass.set_bind_group(1, empty, &[]);
            }
            pass.set_bind_group(2, image, &[]);
        }
        if aimed != Some(draw.tile) {
            aimed = Some(draw.tile);
            let tile = squares[draw.tile as usize];
            pass.set_viewport(tile.x as f32, tile.y as f32, tile.size as f32, tile.size as f32, 0.0, 1.0);
            pass.set_scissor_rect(tile.x, tile.y, tile.size, tile.size);
        }
        pass.set_vertex_buffer(0, draw.vertices.buffer.slice(..));
        let record = draw.record..draw.record + 1;
        match &draw.indices {
            Some((indices, format, count)) => {
                pass.set_index_buffer(indices.buffer.slice(..), *format);
                pass.draw_indexed(indices.range.start..indices.range.start + count, draw.vertices.range.start as i32, record);
            }
            None => pass.draw(draw.vertices.range.clone(), record),
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn draw_mover_tiles(
    movers: Res<MoverTiles>,
    atlas: Res<LampAtlas>,
    images: Res<RenderAssets<GpuImage>>,
    meshes: Res<RenderAssets<RenderMesh>>,
    allocator: Res<MeshAllocator>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut stage: ResMut<StageEncoder<Prepared>>,
    recorder: Option<Res<DiagnosticsRecorder>>,
    plain: Res<PlainTilesDrawn>,
    storage: Res<RenderAssets<GpuShaderBuffer>>,
    mut states: ResMut<LampStates>,
    mut state: Local<MoverDraw>,
) {
    let (Some(bake), Some(image), Some(book)) = (&atlas.bake, &atlas.image, &atlas.book) else {
        state.key = None;
        return;
    };
    if plain.0 != Some(Arc::as_ptr(bake).addr()) {
        return;
    }
    let (Some(target), Some(cell_buffer), Some(tile_buffer)) = (images.get(image), storage.get(&book.cells), storage.get(&book.tiles)) else { return };
    let key = (Arc::as_ptr(bake).addr(), image.id(), book.book.id());
    let state = &mut *state;
    if state.key != Some(key) {
        state.key = Some(key);
        state.held.clear();
        state.ranges.clear();
        state.cell_rows.clear();
        state.tile_row.clear();
        state.image_groups.clear();
    }
    let cells = &movers.tile_cells;
    if !cells.rows.is_empty() && state.cell_rows != cells.rows {
        let words: Vec<u8> = cells.rows.iter().flatten().flat_map(|&slot| (slot as u32).to_le_bytes()).collect();
        queue.write_buffer(&cell_buffer.buffer, 0, &words);
        state.cell_rows.clone_from(&cells.rows);
    }
    let tiles = &movers.tiles[..movers.tiles.len().min(MOST_MOVER_TILES)];
    for (lamp, held) in changed_ranges(&state.ranges, &cells.ranges) {
        if let Some(lamp) = states.lamp(bake, book.states.id(), lamp) {
            lamp.held = held;
        }
    }
    state.ranges.clone_from(&cells.ranges);
    if tiles.is_empty() {
        return;
    }
    let MoverDraw { layouts, pipelines, image_groups, empty_group, caster_records, joints, held, by_mover, bytes, tile_row, .. } = state;
    for again in tiles.iter().filter(|tile| tile.drawn == Drawn::Again).map(Held::of) {
        forget_under(held, &again);
    }
    let layouts = layouts.get_or_insert_with(|| caster_layouts(&cache));
    if let Some(clear) = cache.get_render_pipeline(layouts.clear) {
        let sources = Sources { meshes: &meshes, allocator: &allocator, cache: &cache, images: &images, device: &device };
        bytes.clear();
        by_mover.clear();
        let mut casts: Vec<CasterDraw> = Vec::new();
        let mut squares: Vec<&MoverTile> = Vec::new();
        'tiles: for tile in tiles {
            if tile.drawn == Drawn::Kept && held.get(&(tile.x, tile.y)) == Some(&Held::of(tile)) {
                continue;
            }
            if by_mover.is_empty() {
                by_mover.extend(0..movers.casters.len());
                by_mover.sort_unstable_by_key(|&at| (movers.casters[at].mover, at));
            }
            let first = by_mover.partition_point(|&at| movers.casters[at].mover < tile.mover);
            let count = by_mover[first..].partition_point(|&at| movers.casters[at].mover == tile.mover);
            let start = casts.len();
            for caster in by_mover[first..first + count].iter().map(|&at| &movers.casters[at]) {
                match caster_draw(caster, &sources, layouts, pipelines, image_groups) {
                    Ready::Draw(mut draw) => {
                        (draw.tile, draw.record) = (squares.len() as u32, casts.len() as u32);
                        caster_record(bytes, tile, caster);
                        casts.push(draw);
                    }
                    Ready::Never => {}
                    Ready::Waiting => {
                        casts.truncate(start);
                        bytes.truncate(start * CASTER_SIZE as usize);
                        continue 'tiles;
                    }
                }
            }
            squares.push(tile);
        }
        casts.sort_unstable_by_key(|draw| (draw.skin, draw.pipeline.id(), draw.image, draw.tile, draw.vertices.buffer.id(), draw.indices.as_ref().map(|(indices, ..)| indices.buffer.id())));
        if !squares.is_empty() {
            let caster_layout = cache.get_bind_group_layout(&layouts.caster);
            let (record_buffer, record_group) = kept(caster_records, &device, "mover tile casters", (bytes.len() as u64).max(CASTER_SIZE), BufferUsages::STORAGE, |buffer| {
                device.create_bind_group(None, &caster_layout, &BindGroupEntries::single(buffer.as_entire_binding()))
            });
            queue.write_buffer(record_buffer, 0, bytes);
            let joint_group = if casts.iter().any(|draw| draw.skin == Skin::Skinned) {
                let joint_layout = cache.get_bind_group_layout(&layouts.joints);
                bytes.clear();
                bytes.extend(movers.joints.iter().flat_map(|joint| joint.to_cols_array()).flat_map(f32::to_le_bytes));
                let (joint_buffer, group) = kept(joints, &device, "mover tile joints", (bytes.len() as u64).max(JOINT_SIZE), BufferUsages::STORAGE, |buffer| {
                    device.create_bind_group(None, &joint_layout, &BindGroupEntries::single(buffer.as_entire_binding()))
                });
                queue.write_buffer(joint_buffer, 0, bytes);
                Some(group)
            } else {
                None
            };
            let empty = empty_group.get_or_insert_with(|| device.create_bind_group(None, &cache.get_bind_group_layout(&layouts.empty), &[]));
            record_timed(&device, &mut stage, recorder.as_deref(), |encoder| draw_squares(encoder, &device, target, clear, &squares, &casts, record_group, joint_group, (empty, image_groups)));
            for tile in &squares {
                let drawn = Held::of(tile);
                forget_under(held, &drawn);
                held.insert((drawn.x, drawn.y), drawn);
            }
        }
    }
    let row: Vec<MoverTileGpu> = tiles.iter().map(|tile| if held.get(&(tile.x, tile.y)) == Some(&Held::of(tile)) { tile.gpu() } else { MoverTileGpu { fade: 0.0, ..tile.gpu() } }).collect();
    let row = shader_bytes(&row);
    if row != *tile_row {
        queue.write_buffer(&tile_buffer.buffer, 0, &row);
        *tile_row = row;
    }
}

#[cfg(test)]
mod tests {
    use bevy::math::{Mat4, Vec3};

    use super::super::direction_cells::lamp_ranges;
    use super::*;

    fn tile(lamp: u32) -> MoverTile {
        MoverTile { mover: 0, lamp, lamp_at: Vec3::ZERO, lamp_radius: 100.0, axis: Vec3::Z, tan_half: 0.5, near: 0.0, x: 0, y: 0, size: 64, fade: 1.0, drawn: Drawn::Again }
    }

    #[test]
    fn a_casters_record_holds_the_tiles_view_its_cutoff_its_first_joint_and_its_placing() {
        let tile = MoverTile { lamp_at: Vec3::new(1.0, 2.0, 3.0), lamp_radius: 108.0, ..tile(0) };
        let caster = MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::from_translation(Vec3::new(4.0, 5.0, 6.0)), joints: Some(7..9), mover: 0, cut: Some((AssetId::default(), 0.5)) };
        let mut bytes = Vec::new();
        caster_record(&mut bytes, &tile, &caster);
        caster_record(&mut bytes, &tile, &caster);
        assert_eq!(bytes.len(), 2 * CASTER_SIZE as usize);
        assert_eq!(bytes[..CASTER_SIZE as usize], bytes[CASTER_SIZE as usize..]);
        let floats: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|chunk| f32::from_le_bytes(*chunk)).collect();
        let expected = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.5, 1.0, 2.0, 3.0, 1.0 / 108.0, 1.8125, 1.08, -8.64, 7.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0,
            4.0, 5.0, 6.0, 1.0,
        ];
        assert_eq!(expected.len() * 4, CASTER_SIZE as usize);
        for (at, (got, want)) in floats.iter().zip(expected).enumerate() {
            assert!((got - want).abs() < 1e-5, "float {at}: {got} against {want}");
        }
    }

    #[test]
    fn only_lamps_whose_run_changed_are_written_and_a_lamp_that_lost_its_tiles_is_zeroed() {
        let before: Vec<LampRange> = lamp_ranges(&[2, 2, 5, 7, 7, 7].map(tile)).collect();
        let now: Vec<LampRange> = lamp_ranges(&[2, 2, 7, 7, 7, 7].map(tile)).collect();
        assert_eq!(changed_ranges(&before, &now).collect::<Vec<_>>(), [(5, UVec4::ZERO), (7, UVec4::new(2, 4, 0, 0))]);
        assert!(changed_ranges(&now, &now).next().is_none());
    }

    #[test]
    fn when_the_tiles_go_from_some_to_none_every_lamp_that_had_tiles_is_zeroed() {
        let before: Vec<LampRange> = lamp_ranges(&[2, 5, 5].map(tile)).collect();
        assert_eq!(changed_ranges(&before, &[]).collect::<Vec<_>>(), [(2, UVec4::ZERO), (5, UVec4::ZERO)]);
    }

    #[test]
    fn a_square_overlaps_the_squares_it_shares_texels_with_and_not_those_it_only_touches() {
        let square = |x: u32, y: u32, size: u32| Held { x, y, size, lamp: 0 };
        assert!(square(0, 0, 64).overlaps(&square(32, 32, 64)));
        assert!(square(0, 0, 128).overlaps(&square(64, 64, 32)));
        assert!(!square(0, 0, 64).overlaps(&square(64, 0, 64)));
        assert!(!square(0, 0, 64).overlaps(&square(0, 64, 32)));
    }

    #[test]
    fn a_drawn_square_forgets_the_held_squares_inside_it_and_around_it_and_no_others() {
        let square = |x: u32, y: u32, size: u32| Held { x, y, size, lamp: 0 };
        let mut held: FxHashMap<(u32, u32), Held> = [square(0, 0, 512), square(512, 0, 64), square(640, 0, 128), square(768, 128, 64), square(512, 256, 64)].into_iter().map(|held| ((held.x, held.y), held)).collect();
        forget_under(&mut held, &square(64, 64, 64));
        forget_under(&mut held, &square(512, 0, 256));
        let mut left: Vec<(u32, u32)> = held.into_keys().collect();
        left.sort_unstable();
        assert_eq!(left, [(512, 256), (768, 128)]);
    }
}
