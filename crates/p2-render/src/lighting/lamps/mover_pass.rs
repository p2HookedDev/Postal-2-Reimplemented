use bevy::asset::{AssetId, Handle};
use bevy::ecs::prelude::{Local, Query, Res, ResMut, With, Without};
use bevy::image::Image;
use bevy::math::Vec3;
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef, VertexBufferLayout};
use bevy::render::diagnostic::DiagnosticsRecorder;
use bevy::render::mesh::allocator::{MeshAllocator, MeshBufferSlice};
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::render_resource::binding_types::{sampler, storage_buffer_read_only_sized, texture_2d};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, Buffer,
    BufferDescriptor, BufferUsages, CachedRenderPipelineId, ColorTargetState, ColorWrites, CommandEncoder, FragmentState, IndexFormat, LoadOp,
    Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, SamplerBindingType,
    ShaderStages, StoreOp, TextureFormat, TextureSampleType, TextureViewId, VertexFormat, VertexState, VertexStepMode,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::settings::WgpuFeatures;
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::texture::GpuImage;
use bevy::render::view::ExtractedView;
use bevy::shader::{Shader, ShaderDefVal};
use rustc_hash::FxHashMap;

use super::LampAtlas;
use super::atlas::{FACE_AXES, GUARD_TEXELS, LampStates, NEAR, bytes_of, record_timed};
use super::movers::{MoverCaster, MoverLit, MoverTiles};
use super::page_pool::{PagePool, PoolCounts, PoolState};
use super::resting::{RestingProp, RestingProps, RestingRetry, touches_page};
use super::pages::{FACES, PAGE_CONTENT, PAGE_TEXELS, PageDraw, PageDraws, PageKey, PageLayout, overlay_slots, page_crop, pages_across};
use crate::gpu::shaders::ShaderDef;
use crate::gpu::stage_encoder::{Prepared, StageEncoder};
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

pub(super) const FILE: &str = "mover_caster.wesl";
const MOVER_CASTER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "mover pages";

const PAGE_SIZE: u64 = 112;
const BODY_SIZE: u64 = 80;
const CAST_SIZE: u64 = 8;
const JOINT_SIZE: u64 = 64;

const MIN: BlendComponent = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Min };
pub(super) const NEAREST: BlendState = BlendState { color: MIN, alpha: MIN };

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Skin {
    Rigid,
    Skinned,
}

/// How a page is placed in its pool slot: a viewport and scissor per page, or clip distances that let every page of
/// one mesh draw as one instanced call over the whole target.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Placing {
    Viewports,
    ClipDistances,
}

impl Placing {
    fn defs(self) -> Vec<ShaderDefVal> {
        vec![ShaderDefVal::Bool(ShaderDef::ClipDistances.name().into(), self == Self::ClipDistances)]
    }
}

pub(super) fn view_rows(axes: [[f32; 3]; 3], lamp_at: [f32; 3], radius: f32, size: u32, tan_half: f32, first_joint: f32) -> [[f32; 4]; 5] {
    let half = 0.5 * size as f32;
    let depth_a = radius / (radius - NEAR).max(1.0);
    let [[ax, ay, az], [bx, by, bz], [cx, cy, cz]] = axes;
    let [px, py, pz] = lamp_at;
    [[ax, ay, az, 0.0], [bx, by, bz, 0.0], [cx, cy, cz, 0.0], [px, py, pz, 1.0 / radius], [(half - GUARD_TEXELS) / half / tan_half, depth_a, -NEAR * depth_a, first_joint]]
}

struct CasterLayouts {
    caster: BindGroupLayoutDescriptor,
    joints: BindGroupLayoutDescriptor,
    empty: BindGroupLayoutDescriptor,
    image: BindGroupLayoutDescriptor,
    clear: CachedRenderPipelineId,
    placing: Placing,
}

#[derive(Default)]
pub(super) struct MoverDraw {
    layouts: Option<CasterLayouts>,
    pipelines: [FxHashMap<MeshVertexBufferLayoutRef, Option<CachedRenderPipelineId>>; 4],
    image_groups: FxHashMap<AssetId<Image>, (TextureViewId, BindGroup)>,
    empty_group: Option<BindGroup>,
    page_records: Option<(Buffer, ())>,
    body_records: Option<(Buffer, ())>,
    cast_records: Option<(Buffer, ())>,
    joints: Option<(Buffer, BindGroup)>,
    slot_places: Option<(Buffer, ())>,
    by_mover: Vec<usize>,
    bytes: Vec<u8>,
}

pub(super) fn pipeline(
    cache: &PipelineCache,
    (shader, shader_defs): (Handle<Shader>, Vec<ShaderDefVal>),
    label: &'static str,
    layout: Vec<BindGroupLayoutDescriptor>,
    [vertex, fragment]: [&'static str; 2],
    buffers: Vec<VertexBufferLayout>,
    blend: Option<BlendState>,
) -> CachedRenderPipelineId {
    cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some(label.into()),
        layout,
        vertex: VertexState { shader: shader.clone(), shader_defs: shader_defs.clone(), entry_point: Some(vertex.into()), buffers, ..Default::default() },
        fragment: Some(FragmentState {
            shader,
            shader_defs,
            entry_point: Some(fragment.into()),
            targets: vec![Some(ColorTargetState { format: TextureFormat::R16Float, blend, write_mask: ColorWrites::ALL })],
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn caster_layouts(cache: &PipelineCache, device: &RenderDevice) -> CasterLayouts {
    let placing = if device.features().contains(WgpuFeatures::CLIP_DISTANCES) { Placing::ClipDistances } else { Placing::Viewports };
    let (clear_vertex, clear_buffers) = match placing {
        Placing::Viewports => ("clear_vertex", Vec::new()),
        Placing::ClipDistances => ("placed_clear_vertex", vec![VertexBufferLayout::from_vertex_formats(VertexStepMode::Instance, [VertexFormat::Float32x4])]),
    };
    CasterLayouts {
        caster: BindGroupLayoutDescriptor::new(
            "mover_caster",
            &BindGroupLayoutEntries::sequential(ShaderStages::VERTEX, (storage_buffer_read_only_sized(false, None), storage_buffer_read_only_sized(false, None), storage_buffer_read_only_sized(false, None))),
        ),
        joints: BindGroupLayoutDescriptor::new("mover_caster_joints", &BindGroupLayoutEntries::single(ShaderStages::VERTEX, storage_buffer_read_only_sized(false, None))),
        empty: BindGroupLayoutDescriptor::new("mover_caster_empty", &[]),
        image: BindGroupLayoutDescriptor::new(
            "mover_caster_image",
            &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering))),
        ),
        clear: pipeline(cache, (MOVER_CASTER_SHADER, placing.defs()), "mover page clear", Vec::new(), [clear_vertex, "clear_fragment"], clear_buffers, None),
        placing,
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
    Some(pipeline(cache, (MOVER_CASTER_SHADER, layouts.placing.defs()), LABEL, groups, entries, vec![buffer], Some(NEAREST)))
}

fn kept<'a, G>(slot: &'a mut Option<(Buffer, G)>, device: &RenderDevice, label: &'static str, size: u64, usage: BufferUsages, group: impl FnOnce(&Buffer) -> G) -> &'a (Buffer, G) {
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
    vertices: MeshBufferSlice<'a>,
    indices: Option<(MeshBufferSlice<'a>, IndexFormat, u32)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Resolved {
    Unknown,
    Draw(u32),
    Never,
    Waiting,
}

struct Draws<'a> {
    resolved: Vec<Resolved>,
    list: Vec<CasterDraw<'a>>,
    ids: FxHashMap<(Skin, Option<AssetId<Image>>, AssetId<Mesh>), u32>,
}

impl<'a> Draws<'a> {
    fn new(casters: usize) -> Self {
        Self { resolved: vec![Resolved::Unknown; casters], list: Vec::new(), ids: FxHashMap::default() }
    }

    fn of(
        &mut self,
        at: usize,
        caster: &MoverCaster,
        sources: &Sources<'a>,
        layouts: &CasterLayouts,
        pipelines: &mut [FxHashMap<MeshVertexBufferLayoutRef, Option<CachedRenderPipelineId>>; 4],
        image_groups: &mut FxHashMap<AssetId<Image>, (TextureViewId, BindGroup)>,
    ) -> Resolved {
        if self.resolved[at] == Resolved::Unknown {
            self.resolved[at] = match caster_draw(caster, sources, layouts, pipelines, image_groups) {
                Ready::Draw(draw) => {
                    let next = self.list.len() as u32;
                    let id = *self.ids.entry((draw.skin, draw.image, caster.mesh)).or_insert(next);
                    if id == next {
                        self.list.push(draw);
                    }
                    Resolved::Draw(id)
                }
                Ready::Never => Resolved::Never,
                Ready::Waiting => Resolved::Waiting,
            };
        }
        self.resolved[at]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cast {
    draw: u32,
    page: u32,
    body: u32,
}

/// One draw call: `instances` index the cast records, `page` aims the viewport when pages are placed by viewports.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    draw: u32,
    page: u32,
    instances: std::ops::Range<u32>,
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
    Ready::Draw(CasterDraw { pipeline, skin, image, vertices, indices })
}

pub(super) fn box_rect(center: Vec3, half: Vec3, face: usize) -> Option<[f32; 4]> {
    let [right, up, axis] = FACE_AXES[face].map(Vec3::from);
    let span = |along: Vec3| (center.dot(along) - half.dot(along.abs()), center.dot(along) + half.dot(along.abs()));
    let (near, far) = span(axis);
    if far <= 0.0 {
        return None;
    }
    // A box that crosses the lamp's plane reaches the face's edge on each side it lies on.
    let spread = |(low, high): (f32, f32)| {
        if near > 0.0 {
            [(low / near).min(low / far), (high / near).max(high / far)]
        } else {
            [if low < 0.0 { -1.0 } else { low / far }, if high > 0.0 { 1.0 } else { high / far }]
        }
    };
    let ([u0, u1], [v0, v1]) = (spread(span(right)), spread(span(-up)));
    (u0 < 1.0 && u1 > -1.0 && v0 < 1.0 && v1 > -1.0).then(|| [u0, v0, u1, v1].map(|edge| edge.clamp(-1.0, 1.0) * 0.5 + 0.5))
}

/// A page's apron and the filter's reach past its edge, in pages: a caster this close to a page shades its taps.
pub(super) const PAGE_EDGE: f32 = 2.0 / PAGE_CONTENT as f32;

#[derive(Debug, PartialEq)]
struct Overlay {
    word: u32,
    key: PageKey,
    levels: u8,
    movers: Vec<u32>,
}

/// A page the lookups read; `index` counts all read pages.
#[derive(Clone, Copy)]
struct ReadPage {
    word: u32,
    key: PageKey,
    index: u32,
}

/// The pages the lookups read, by lamp and face, each list in page-word order: mip, row, column.
#[derive(Default)]
struct ReadPages {
    faces: FxHashMap<(u32, u8), FaceReads>,
    count: usize,
}

/// One face's read pages and, for each mip that has some, its mip and their range.
#[derive(Default)]
struct FaceReads {
    pages: Vec<ReadPage>,
    mips: Vec<(u8, std::ops::Range<usize>)>,
}

impl FaceReads {
    fn rows(&self, range: std::ops::Range<usize>, first: u16, last: u16) -> &[ReadPage] {
        let segment = &self.pages[range];
        let low = segment.partition_point(|page| page.key.y < first);
        let high = segment.partition_point(|page| page.key.y <= last);
        &segment[low..high.max(low)]
    }
}

impl ReadPages {
    fn new(layout: &PageLayout, words: &[u32]) -> Self {
        let mut faces: FxHashMap<(u32, u8), FaceReads> = FxHashMap::default();
        for (word, key) in words.iter().filter_map(|&word| Some((word, layout.key(word)?))) {
            faces.entry((key.lamp, key.face)).or_default().pages.push(ReadPage { word, key, index: 0 });
        }
        let mut count = 0;
        for face in faces.values_mut() {
            face.pages.sort_unstable_by_key(|page| (page.key.mip, page.key.y, page.key.x));
            for page in &mut face.pages {
                page.index = count;
                count += 1;
            }
            let mut start = 0;
            face.mips = face.pages.chunk_by(|a, b| a.key.mip == b.key.mip).map(|run| {
                start += run.len();
                (run[0].key.mip, start - run.len()..start)
            }).collect();
        }
        Self { faces, count: count as usize }
    }

    fn face(&self, lamp: u32, face: u8) -> Option<&FaceReads> {
        self.faces.get(&(lamp, face))
    }
}

/// Each of the pool's `slots` static slots' overlay slot + 1, 0 where no overlay is drawn over its page.
fn overlay_of(overlaid: impl Iterator<Item = (u32, u32)>, pages: &PagePool, slots: u32) -> Vec<u32> {
    let mut of = vec![0; slots as usize];
    for (held, slot) in overlaid.filter_map(|(word, slot)| Some((pages.held(word)?.0, slot))) {
        of[held as usize] = slot + 1;
    }
    of
}

/// Every page the lookups read this frame that a mover's box shades, for every lamp it is lit by, at most `most`
/// pages. Every mover's strongest lamp comes before any mover's next one, nearer movers first; a mover and lamp whose
/// pages no longer fit get none, so a shadow is whole or absent, never cut at a page's edge.
fn plan_overlays(lit: &[MoverLit], layout: &PageLayout, lamp_at: impl Fn(u32) -> Option<Vec3>, read: &ReadPages, eye: Vec3, most: usize) -> Vec<Overlay> {
    let mut order: Vec<&MoverLit> = lit.iter().collect();
    order.sort_by(|a, b| a.rank.cmp(&b.rank).then(a.center.distance_squared(eye).total_cmp(&b.center.distance_squared(eye))));
    let mut planned_at = vec![u32::MAX; read.count];
    let mut planned: Vec<Overlay> = Vec::new();
    let mut touched: Vec<ReadPage> = Vec::new();
    for pair in order {
        let (Some(pages), Some(at)) = (layout.lamps.get(pair.lamp as usize).copied().flatten(), lamp_at(pair.lamp)) else { continue };
        touched.clear();
        for face in 0..FACES as u8 {
            let Some(reads) = read.face(pair.lamp, face) else { continue };
            let Some([u0, v0, u1, v1]) = box_rect(pair.center - at, pair.half, usize::from(face)) else { continue };
            for (mip, range) in reads.mips.iter().cloned() {
                let across = pages_across(pages.levels, mip) as f32;
                let (first, last) = ((v0 * across - PAGE_EDGE).floor().max(0.0), (v1 * across + PAGE_EDGE).ceil() - 1.0);
                if last < first {
                    continue;
                }
                let rows = reads.rows(range, first as u16, last.min(f32::from(u16::MAX)) as u16);
                touched.extend(rows.iter().filter(|page| f32::from(page.key.x) + 1.0 > u0 * across - PAGE_EDGE && f32::from(page.key.x) < u1 * across + PAGE_EDGE));
            }
        }
        let new = touched.iter().filter(|page| planned_at[page.index as usize] == u32::MAX).count();
        if planned.len() + new > most {
            continue;
        }
        for &ReadPage { word, key, index } in &touched {
            let at = &mut planned_at[index as usize];
            if *at == u32::MAX {
                *at = planned.len() as u32;
                planned.push(Overlay { word, key, levels: pages.levels, movers: Vec::new() });
            }
            planned[*at as usize].movers.push(pair.mover);
        }
    }
    planned
}

/// Uploads the page records already in `bytes`, then the bodies' and the casts', and binds the three.
fn upload_records<'a>(
    (device, queue, layout): (&RenderDevice, &RenderQueue, &BindGroupLayout),
    (pages, bodies, casts): (&mut Option<(Buffer, ())>, &mut Option<(Buffer, ())>, &mut Option<(Buffer, ())>),
    bytes: &mut Vec<u8>,
    casters: impl Iterator<Item = &'a MoverCaster>,
    records: &[[u32; 2]],
) -> BindGroup {
    let (page_buffer, ()) = kept(pages, device, "mover page views", (bytes.len() as u64).max(PAGE_SIZE), BufferUsages::STORAGE, |_| ());
    queue.write_buffer(page_buffer, 0, bytes);
    bytes.clear();
    for caster in casters {
        body_record(bytes, caster);
    }
    let (body_buffer, ()) = kept(bodies, device, "mover page bodies", (bytes.len() as u64).max(BODY_SIZE), BufferUsages::STORAGE, |_| ());
    queue.write_buffer(body_buffer, 0, bytes);
    bytes.clear();
    bytes.extend(records.as_flattened().iter().flat_map(|value| value.to_le_bytes()));
    let (cast_buffer, ()) = kept(casts, device, "mover page casts", (bytes.len() as u64).max(CAST_SIZE), BufferUsages::STORAGE, |_| ());
    queue.write_buffer(cast_buffer, 0, bytes);
    device.create_bind_group(None, layout, &BindGroupEntries::sequential((page_buffer.as_entire_binding(), body_buffer.as_entire_binding(), cast_buffer.as_entire_binding())))
}

/// The pool pages drawn this frame that resting props reach, each with its lamp, and their casts: page indices count
/// on from `first_page`, bodies from `first_body`. A page whose prop is still loading is left out and retried.
/// `lit_by`: whether a lamp gives light to any point of a box.
fn resting_casts<'p>(
    pages: &'p [PageDraw],
    props: &[RestingProp],
    (lamp_of, lit_by): (impl Fn(u32) -> Option<(Vec3, f32)>, impl Fn(u32, Vec3, Vec3) -> bool),
    mut resolve: impl FnMut(usize) -> Resolved,
    (casts, retry): (&mut Vec<Cast>, &mut Vec<PageKey>),
    (first_page, first_body): (u32, u32),
) -> Vec<(&'p PageDraw, (Vec3, f32))> {
    let mut near_lamp: FxHashMap<u32, Vec<usize>> = FxHashMap::default();
    let mut reached = Vec::new();
    'pages: for page in pages {
        let Some((lamp_at, radius)) = lamp_of(page.key.lamp) else { continue };
        let lit = |prop: &RestingProp| prop.center.distance(lamp_at) < radius + prop.half.length() && lit_by(page.key.lamp, prop.center - prop.half, prop.center + prop.half);
        let near = near_lamp.entry(page.key.lamp).or_insert_with(|| (0..props.len()).filter(|&at| lit(&props[at])).collect());
        let start = casts.len();
        let index = first_page + reached.len() as u32;
        for &at in near.iter() {
            let prop = &props[at];
            let Some(rect) = box_rect(prop.center - lamp_at, prop.half, usize::from(page.key.face)) else { continue };
            if !touches_page(page.levels, page.key, rect) {
                continue;
            }
            match resolve(at) {
                Resolved::Draw(draw) => casts.push(Cast { draw, page: index, body: first_body + at as u32 }),
                Resolved::Never => {}
                Resolved::Waiting | Resolved::Unknown => {
                    casts.truncate(start);
                    retry.push(page.key);
                    continue 'pages;
                }
            }
        }
        if casts.len() > start {
            reached.push((page, (lamp_at, radius)));
        }
    }
    reached
}

/// The scale and offset that move a page's clip position into its slot at `corner` of a `size` target:
/// `xy * place.xy + w * place.zw`, rows from the top as a viewport places them.
fn slot_place((x, y): (u32, u32), (width, height): (u32, u32)) -> [f32; 4] {
    let (page, width, height) = (PAGE_TEXELS as f32, width as f32, height as f32);
    [page / width, page / height, (2.0 * x as f32 + page) / width - 1.0, 1.0 - (2.0 * y as f32 + page) / height]
}

fn page_record(bytes: &mut Vec<u8>, (lamp_at, radius): (Vec3, f32), (key, levels): (PageKey, u8), place: [f32; 4]) {
    let mut rows = view_rows(FACE_AXES[usize::from(key.face)], lamp_at.to_array(), radius, PAGE_TEXELS, 1.0, 0.0);
    rows[4][0] = 1.0;
    let [scale, x, y] = page_crop(levels, key);
    bytes.extend(rows.iter().flatten().chain(&[scale, x, y, 0.0]).chain(&place).flat_map(|value| value.to_le_bytes()));
}

fn body_record(bytes: &mut Vec<u8>, caster: &MoverCaster) {
    let first_joint = caster.joints.as_ref().map_or(0, |joints| joints.start) as f32;
    let cutoff = caster.cut.map_or(0.0, |(_, cutoff)| cutoff);
    bytes.extend(caster.world_from_mesh.to_cols_array().iter().chain(&[cutoff, first_joint, 0.0, 0.0]).flat_map(|value| value.to_le_bytes()));
}

/// A counting sort by draw, so each draw is one instanced call over consecutive records.
fn group_casts(casts: &[Cast], draws: usize) -> (Vec<[u32; 2]>, Vec<Run>) {
    let mut starts = vec![0u32; draws + 1];
    for cast in casts {
        starts[cast.draw as usize + 1] += 1;
    }
    for at in 1..starts.len() {
        starts[at] += starts[at - 1];
    }
    let runs = starts.windows(2).zip(0..).filter(|(range, _)| range[0] < range[1]).map(|(range, draw)| Run { draw, page: 0, instances: range[0]..range[1] }).collect();
    let mut records = vec![[0; 2]; casts.len()];
    for cast in casts {
        let next = &mut starts[cast.draw as usize];
        records[*next as usize] = [cast.page, cast.body];
        *next += 1;
    }
    (records, runs)
}

/// The first `cleared` pages are overlays, cleared before drawing; the pages after them are pool pages drawn this
/// frame, which the resting props draw over.
#[derive(Clone, Copy)]
enum Aim<'a> {
    Viewports { corners: &'a [(u32, u32)], cleared: usize },
    /// Each overlay slot's `slot_place` as an instance buffer, their count and the pool's first row.
    Atlas { places: &'a Buffer, cleared: u32, pool_top: u32 },
}

#[expect(clippy::too_many_arguments, reason = "one render pass, its target and everything it binds")]
fn draw_overlays(
    encoder: &mut CommandEncoder,
    device: &RenderDevice,
    target: &GpuImage,
    clear: &RenderPipeline,
    aim: Aim,
    (draws, runs): (&[CasterDraw], &[Run]),
    records: &BindGroup,
    joints: Option<&BindGroup>,
    (empty, images): (&BindGroup, &FxHashMap<AssetId<Image>, (TextureViewId, BindGroup)>),
) {
    let pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some(LABEL),
        color_attachments: &[Some(RenderPassColorAttachment { view: &target.texture_view, depth_slice: None, resolve_target: None, ops: Operations { load: LoadOp::Load, store: StoreOp::Store } })],
        ..Default::default()
    });
    let mut pass = TrackedRenderPass::new(device, pass);
    let aim_at = |pass: &mut TrackedRenderPass, (x, y): (u32, u32)| {
        pass.set_viewport(x as f32, y as f32, PAGE_TEXELS as f32, PAGE_TEXELS as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, PAGE_TEXELS, PAGE_TEXELS);
    };
    pass.set_render_pipeline(clear);
    match aim {
        Aim::Viewports { corners, cleared } => {
            for &corner in &corners[..cleared] {
                aim_at(&mut pass, corner);
                pass.draw(0..3, 0..1);
            }
        }
        Aim::Atlas { places, cleared, pool_top } => {
            let size = target.texture_descriptor.size;
            pass.set_scissor_rect(0, pool_top, size.width, size.height - pool_top);
            if cleared > 0 {
                pass.set_vertex_buffer(0, places.slice(..));
                pass.draw(0..3, 0..cleared);
            }
        }
    }
    let mut aimed = None;
    for run in runs {
        let draw = &draws[run.draw as usize];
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
        if let Aim::Viewports { corners, .. } = aim
            && aimed != Some(run.page)
        {
            aimed = Some(run.page);
            aim_at(&mut pass, corners[run.page as usize]);
        }
        pass.set_vertex_buffer(0, draw.vertices.buffer.slice(..));
        let instances = run.instances.clone();
        match &draw.indices {
            Some((indices, format, count)) => {
                pass.set_index_buffer(indices.buffer.slice(..), *format);
                pass.draw_indexed(indices.range.start..indices.range.start + count, draw.vertices.range.start as i32, instances);
            }
            None => pass.draw(draw.vertices.range.clone(), instances),
        }
    }
}

/// People's, props' and movers' depth drawn each frame into an overlay of every pool page they shade; the lamp states
/// carry each static slot's overlay slot.
#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn draw_mover_pages(
    movers: Res<MoverTiles>,
    atlas: Res<LampAtlas>,
    pool: Res<PoolState>,
    draws: Res<PageDraws>,
    (images, meshes, allocator, storage): (Res<RenderAssets<GpuImage>>, Res<RenderAssets<RenderMesh>>, Res<MeshAllocator>, Res<RenderAssets<GpuShaderBuffer>>),
    (cache, device, queue): (Res<PipelineCache>, Res<RenderDevice>, Res<RenderQueue>),
    views: Query<&ExtractedView, (With<WorldCamera>, Without<ChildCamera>)>,
    mut stage: ResMut<StageEncoder<Prepared>>,
    recorder: Option<Res<DiagnosticsRecorder>>,
    mut state: Local<MoverDraw>,
    (counts, resting, mut retry, mut lamp_states): (Res<PoolCounts>, Res<RestingProps>, ResMut<RestingRetry>, ResMut<LampStates>),
) {
    let MoverDraw { layouts, pipelines, image_groups, empty_group, page_records, body_records, cast_records, joints, slot_places, by_mover, bytes } = &mut *state;
    let serving = atlas.book.as_ref().and_then(|book| storage.get(&book.lists)).and_then(|lists| pool.serving(atlas.pages.as_ref(), lists.buffer.id()));
    let (Some(pages), Some(bake), Some(book)) = (serving, atlas.bake.as_ref(), atlas.book.as_ref()) else { return };
    let first_overlay = atlas.static_slots();
    let layouts = layouts.get_or_insert_with(|| caster_layouts(&cache, &device));
    let target = atlas.image.as_ref().and_then(|image| images.get(image)).filter(|_| atlas.pool_on() && draws.pool_side == atlas.pool_side);
    let Some((target, clear)) = target.zip(cache.get_render_pipeline(layouts.clear)) else {
        lamp_states.record_overlays(bake, book.states.id(), vec![0; first_overlay as usize]);
        return;
    };
    let room = overlay_slots(atlas.pool_slots());
    let eye = views.iter().next().map_or(Vec3::ZERO, |view| view.world_from_view.translation());
    let lamp_at = |lamp: u32| bake.casters(lamp).map(|casters| Vec3::from(casters.position));
    let read = ReadPages::new(pages.layout(), pages.read_words());
    let planned = plan_overlays(&movers.lit, pages.layout(), lamp_at, &read, eye, room as usize);
    counts.add(|tally| (tally.overlays, tally.overlay_room) = (tally.overlays.max(planned.len() as u32), room));
    let sources = Sources { meshes: &meshes, allocator: &allocator, cache: &cache, images: &images, device: &device };
    by_mover.clear();
    by_mover.extend(0..movers.casters.len());
    by_mover.sort_unstable_by_key(|&at| (movers.casters[at].mover, at));
    bytes.clear();
    let mut kinds = Draws::new(movers.casters.len() + resting.0.len());
    let mut casts: Vec<Cast> = Vec::new();
    let mut drawn: Vec<(&Overlay, u32)> = Vec::new();
    let size = target.texture_descriptor.size;
    let pool_top = size.height - atlas.pool_rows;
    let corner = |slot: u32| {
        let (x, y) = draws.corner(slot);
        (x, pool_top + y)
    };
    'pages: for overlay in &planned {
        let Some(casters_of) = bake.casters(overlay.key.lamp) else { continue };
        let start = casts.len();
        let page = drawn.len() as u32;
        let slot = first_overlay + page;
        for &mover in &overlay.movers {
            let first = by_mover.partition_point(|&at| movers.casters[at].mover < mover);
            let count = by_mover[first..].partition_point(|&at| movers.casters[at].mover == mover);
            for &at in &by_mover[first..first + count] {
                match kinds.of(at, &movers.casters[at], &sources, layouts, pipelines, image_groups) {
                    Resolved::Draw(draw) => casts.push(Cast { draw, page, body: at as u32 }),
                    Resolved::Never => {}
                    Resolved::Waiting | Resolved::Unknown => {
                        casts.truncate(start);
                        continue 'pages;
                    }
                }
            }
        }
        if casts.len() == start {
            continue;
        }
        page_record(bytes, (Vec3::from(casters_of.position), casters_of.radius), (overlay.key, overlay.levels), slot_place(corner(slot), (size.width, size.height)));
        drawn.push((overlay, slot));
    }
    lamp_states.record_overlays(bake, book.states.id(), overlay_of(drawn.iter().map(|&(overlay, slot)| (overlay.word, slot)), pages, first_overlay));
    let mut corners: Vec<(u32, u32)> = drawn.iter().map(|&(_, slot)| corner(slot)).collect();
    let cleared = corners.len();
    let first_resting = movers.casters.len();
    let lamp_of = |lamp: u32| bake.casters(lamp).map(|casters| (Vec3::from(casters.position), casters.radius));
    let resolve = |at: usize| kinds.of(first_resting + at, &resting.0[at].caster, &sources, layouts, pipelines, image_groups);
    let lit_by = |lamp: u32, low: Vec3, high: Vec3| bake.casts_from(lamp, low, high);
    for (page, lamp) in resting_casts(&draws.draws, &resting.0, (lamp_of, lit_by), resolve, (&mut casts, &mut retry.0), (corners.len() as u32, first_resting as u32)) {
        page_record(bytes, lamp, (page.key, page.levels), slot_place(corner(page.slot), (size.width, size.height)));
        corners.push(corner(page.slot));
    }
    if casts.is_empty() {
        return;
    }
    let (records, runs) = match layouts.placing {
        Placing::Viewports => (
            casts.iter().map(|cast| [cast.page, cast.body]).collect(),
            casts.iter().zip(0..).map(|(cast, at)| Run { draw: cast.draw, page: cast.page, instances: at..at + 1 }).collect(),
        ),
        Placing::ClipDistances => group_casts(&casts, kinds.list.len()),
    };
    let bodies = movers.casters.iter().chain(resting.0.iter().map(|prop| &prop.caster));
    let record_group = upload_records((&device, &queue, &cache.get_bind_group_layout(&layouts.caster)), (page_records, body_records, cast_records), bytes, bodies, &records);
    let joint_group = if kinds.list.iter().any(|draw| draw.skin == Skin::Skinned) {
        let joint_layout = cache.get_bind_group_layout(&layouts.joints);
        bytes.clear();
        bytes.extend(movers.joints.iter().flat_map(|joint| joint.to_cols_array()).flat_map(f32::to_le_bytes));
        let (joint_buffer, group) = kept(joints, &device, "mover page joints", (bytes.len() as u64).max(JOINT_SIZE), BufferUsages::STORAGE, |buffer| {
            device.create_bind_group(None, &joint_layout, &BindGroupEntries::single(buffer.as_entire_binding()))
        });
        queue.write_buffer(joint_buffer, 0, bytes);
        Some(group)
    } else {
        None
    };
    let empty = empty_group.get_or_insert_with(|| device.create_bind_group(None, &cache.get_bind_group_layout(&layouts.empty), &[]));
    let aim = match layouts.placing {
        Placing::Viewports => Aim::Viewports { corners: &corners, cleared },
        Placing::ClipDistances => {
            let places = bytes_of(&corners[..cleared].iter().map(|&at| slot_place(at, (size.width, size.height))).collect::<Vec<_>>());
            let (buffer, ()) = kept(slot_places, &device, "mover page slots", (places.len() as u64).max(PAGE_SIZE), BufferUsages::VERTEX, |_| ());
            queue.write_buffer(buffer, 0, &places);
            Aim::Atlas { places: buffer, cleared: cleared as u32, pool_top }
        }
    };
    record_timed(&device, &mut stage, recorder.as_deref(), |encoder| draw_overlays(encoder, &device, target, clear, aim, (&kinds.list, &runs), &record_group, joint_group, (empty, image_groups)));
}

#[cfg(test)]
mod tests {
    use bevy::math::Mat4;

    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn a_page_record_holds_the_faces_view_its_crop_and_its_placing_and_a_body_record_the_casters_transform_cutoff_and_first_joint() {
        let floats = |bytes: &[u8]| -> Vec<f32> { bytes.as_chunks::<4>().0.iter().map(|chunk| f32::from_le_bytes(*chunk)).collect() };
        let overlay = Overlay { word: 0, key: PageKey { lamp: 0, face: 4, mip: 0, x: 1, y: 0 }, levels: 2, movers: vec![0] };
        let mut bytes = Vec::new();
        page_record(&mut bytes, (Vec3::new(1.0, 2.0, 3.0), 108.0), (overlay.key, overlay.levels), [0.25, 0.5, -0.75, 0.125]);
        assert_eq!(bytes.len(), PAGE_SIZE as usize);
        let page = floats(&bytes);
        assert_eq!(page[12..16], [1.0, 2.0, 3.0, 1.0 / 108.0]);
        assert_eq!(page[16], 1.0);
        assert_eq!(page[20..23], page_crop(2, overlay.key));
        assert_eq!(page[24..28], [0.25, 0.5, -0.75, 0.125]);
        let caster = MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::from_translation(Vec3::new(4.0, 5.0, 6.0)), joints: Some(7..9), mover: 0, cut: Some((AssetId::default(), 0.5)) };
        bytes.clear();
        body_record(&mut bytes, &caster);
        assert_eq!(bytes.len(), BODY_SIZE as usize);
        let body = floats(&bytes);
        assert_eq!(body[12..15], [4.0, 5.0, 6.0]);
        assert_eq!(body[16..18], [0.5, 7.0]);
    }

    fn in_atlas([x, y, w]: [f32; 3], place: [f32; 4]) -> [f32; 2] {
        [(x * place[0] + w * place[2]) / w, (y * place[1] + w * place[3]) / w]
    }

    #[test]
    fn a_pages_corners_land_on_its_slots_corners_in_the_target() {
        let (width, height) = (8192, 4096);
        for (x, y) in [(0, 0), (128, 3840), (8064, 1024)] {
            let place = slot_place((x, y), (width, height));
            for w in [1.0, 37.5] {
                for ([u, v], (column, row)) in [([-1.0, 1.0], (x, y)), ([1.0, -1.0], (x + PAGE_TEXELS, y + PAGE_TEXELS))] {
                    let [ndc_x, ndc_y] = in_atlas([u * w, v * w, w], place);
                    let (at_x, at_y) = ((ndc_x + 1.0) * 0.5 * width as f32, (1.0 - ndc_y) * 0.5 * height as f32);
                    assert!((at_x - column as f32).abs() < 1e-2 && (at_y - row as f32).abs() < 1e-2, "{x} {y} {w}: {at_x} {at_y}");
                }
            }
        }
    }

    #[test]
    fn casts_of_one_draw_sit_together_in_plan_order_over_consecutive_records() {
        let casts: Vec<Cast> = [2, 1, 2, 1, 3].into_iter().zip(0..).map(|(draw, page)| Cast { draw, page, body: 10 + page }).collect();
        let (records, runs) = group_casts(&casts, 5);
        assert_eq!(records, [[1, 11], [3, 13], [0, 10], [2, 12], [4, 14]]);
        assert_eq!(runs, [Run { draw: 1, page: 0, instances: 0..2 }, Run { draw: 2, page: 0, instances: 2..4 }, Run { draw: 3, page: 0, instances: 4..5 }]);
    }

    #[test]
    fn overlay_of_holds_each_overlaid_static_slots_overlay_slot_and_clears_when_its_page_is_evicted() {
        let layout = std::sync::Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(40.0)]).unwrap());
        let [a, b, c] = [0, 1, 2].map(|x| layout.word(PageKey { lamp: 0, face: 0, mip: 0, x, y: 0 }).unwrap());
        let mut pool = PagePool::new(layout, 2);
        pool.frame(&[a, b], &[]);
        let slot_a = pool.held(a).unwrap().0 as usize;
        let overlaid = [(a, 7), (c, 9)];
        let mut expected = [0; 2];
        expected[slot_a] = 8;
        assert_eq!(overlay_of(overlaid.into_iter(), &pool, 2), expected, "c is not resident, so it marks no static slot");
        pool.frame(&[b, c], &[]);
        assert_eq!(pool.held(c).map(|(slot, _)| slot as usize), Some(slot_a), "c took evicted a's slot");
        assert_eq!(overlay_of([(a, 7)].into_iter(), &pool, 2), [0, 0]);
        expected[slot_a] = 10;
        assert_eq!(overlay_of(overlaid.into_iter(), &pool, 2), expected);
    }

    #[test]
    fn a_resting_prop_casts_into_each_drawn_page_it_reaches_and_a_page_with_a_prop_still_loading_is_retried() {
        let caster = MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::IDENTITY, joints: None, mover: 0, cut: None };
        let prop = |x: f32| RestingProp { entity: bevy::ecs::prelude::Entity::from_raw_u32(1).unwrap(), caster: caster.clone(), center: Vec3::new(x, 0.0, 200.0), half: Vec3::splat(6.0) };
        let props = [prop(0.0), prop(5000.0)];
        let page = |lamp: u32, x: u16| PageDraw { slot: 0, key: PageKey { lamp, face: 4, mip: 0, x, y: 1 }, levels: 2 };
        let pages = [page(0, 1), page(0, 0), page(1, 1)];
        let lamp_of = |lamp: u32| Some((Vec3::new(1000.0 * lamp as f32, 0.0, 0.0), 600.0));
        let (mut casts, mut retry) = (Vec::new(), Vec::new());
        let all = |_, _, _| true;
        let reached = resting_casts(&pages, &props, (lamp_of, all), |_| Resolved::Draw(3), (&mut casts, &mut retry), (7, 20));
        assert_eq!(reached.iter().map(|(page, _)| page.key).collect::<Vec<_>>(), [pages[0].key, pages[1].key]);
        assert_eq!(casts, [Cast { draw: 3, page: 7, body: 20 }, Cast { draw: 3, page: 8, body: 20 }]);
        assert!(retry.is_empty());
        casts.clear();
        assert!(resting_casts(&pages, &props, (lamp_of, all), |_| Resolved::Waiting, (&mut casts, &mut retry), (0, 0)).is_empty());
        assert!(casts.is_empty() && retry == [pages[0].key, pages[1].key]);
        retry.clear();
        assert!(resting_casts(&pages, &props, (lamp_of, |_, _, _| false), |_| Resolved::Draw(3), (&mut casts, &mut retry), (0, 0)).is_empty(), "a prop no lamp lights casts into no page");
        assert!(casts.is_empty() && retry.is_empty());
    }

    #[test]
    fn the_shader_reads_records_of_the_written_sizes() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/mover_caster.wesl"));
        assert_eq!(shader_const(shader, "PAGE_BYTES"), PAGE_SIZE as f64);
        assert_eq!(shader_const(shader, "BODY_BYTES"), BODY_SIZE as f64);
    }

    #[test]
    fn a_box_shades_the_faces_it_lies_in_front_of_and_its_rectangle_holds_every_point_of_it() {
        let (ahead, half) = (Vec3::new(10.0, -20.0, 200.0), Vec3::new(30.0, 10.0, 40.0));
        let seen = |point: Vec3, face: usize| {
            let [right, up, axis] = FACE_AXES[face].map(Vec3::from);
            (point.dot(axis) > 0.0).then(|| (point.dot(right) / point.dot(axis) * 0.5 + 0.5, -point.dot(up) / point.dot(axis) * 0.5 + 0.5))
        };
        let points = |center: Vec3| (0..125).map(move |at| center + half * (Vec3::new((at % 5) as f32, (at / 5 % 5) as f32, (at / 25) as f32) * 0.5 - 1.0));
        let [u0, v0, u1, v1] = box_rect(ahead, half, 4).unwrap();
        assert!(u1 - u0 < 0.25 && v1 - v0 < 0.1, "tight around a small far box: {u0} {v0} {u1} {v1}");
        assert_eq!(box_rect(ahead, half, 5), None);
        for center in [ahead, Vec3::new(25.0, 5.0, 30.0), Vec3::new(-100.0, 60.0, -20.0), Vec3::ZERO] {
            for face in 0..6 {
                let rect = box_rect(center, half, face);
                for (u, v) in points(center).filter_map(|point| seen(point, face)).filter(|&(u, v)| u > 0.0 && u < 1.0 && v > 0.0 && v < 1.0) {
                    let [u0, v0, u1, v1] = rect.expect("a face that sees a point of the box has a rectangle");
                    assert!(u0 <= u + 1e-5 && u <= u1 + 1e-5 && v0 <= v + 1e-5 && v <= v1 + 1e-5, "{center} face {face}: {u} {v} outside {u0} {v0} {u1} {v1}");
                }
            }
        }
        assert_eq!(box_rect(Vec3::new(0.0, 0.0, 10.0), half, 4), Some([0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn a_mover_overlays_each_read_page_it_touches_once_with_every_mover_on_it_nearest_first_up_to_the_most() {
        let layout = PageLayout::new(0..u32::MAX, 0, &[Some(600.0); 2]).unwrap();
        let lamp_at = |lamp: u32| Some(Vec3::new(1000.0 * lamp as f32, 0.0, 0.0));
        let pair = |mover: u32, lamp: u32, at: Vec3| MoverLit { mover, lamp, center: at, half: Vec3::splat(12.0), rank: 0 };
        let near = Vec3::new(0.0, 0.0, 100.0);
        let lit = [pair(0, 0, near), pair(1, 0, near), pair(2, 1, Vec3::new(1000.0, 0.0, 100.0))];
        let levels = layout.lamps[0].unwrap().levels;
        let mut words = Vec::new();
        for lamp in 0..2 {
            for mip in 0..levels {
                let across = pages_across(levels, mip) as u16;
                let corner = (across >= 8).then_some((4, 0, 0));
                for (face, x, y) in [Some((4, across / 2, across / 2)), corner, Some((5, across / 2, across / 2))].into_iter().flatten() {
                    let key = PageKey { lamp, face, mip, x, y };
                    words.push(layout.word(key).unwrap());
                }
            }
        }
        let read = ReadPages::new(&layout, &words);
        let planned = plan_overlays(&lit, &layout, lamp_at, &read, Vec3::ZERO, usize::MAX);
        assert!(planned.iter().all(|overlay| overlay.key.face == 4 && overlay.key.x == pages_across(levels, overlay.key.mip) as u16 / 2));
        assert_eq!(planned.iter().filter(|overlay| overlay.key.lamp == 0).count(), usize::from(levels), "the centre page at every mip, finest included");
        assert!(planned.iter().filter(|overlay| overlay.key.lamp == 0).all(|overlay| overlay.movers == [0, 1]));
        assert!(planned.iter().any(|overlay| overlay.key.lamp == 1 && overlay.movers == [2]));
        assert!(plan_overlays(&lit, &layout, lamp_at, &ReadPages::default(), Vec3::ZERO, usize::MAX).is_empty());
        let capped = plan_overlays(&lit, &layout, lamp_at, &read, Vec3::ZERO, usize::from(levels));
        assert!(capped.len() == usize::from(levels) && capped.iter().all(|overlay| overlay.key.lamp == 0 && overlay.movers == [0, 1]), "movers on pages already overlaid join them");
        assert!(plan_overlays(&lit, &layout, lamp_at, &read, Vec3::ZERO, usize::from(levels) - 1).is_empty(), "a shadow that does not fit whole gets no page");
        let second = [MoverLit { rank: 1, ..pair(0, 1, Vec3::new(1000.0, 0.0, 100.0)) }, pair(1, 0, near)];
        let ranked = plan_overlays(&second, &layout, lamp_at, &read, Vec3::new(1000.0, 0.0, 0.0), usize::from(levels));
        assert!(ranked.len() == usize::from(levels) && ranked.iter().all(|overlay| overlay.key.lamp == 0), "a far mover's strongest lamp goes before a near mover's second");
    }
}
