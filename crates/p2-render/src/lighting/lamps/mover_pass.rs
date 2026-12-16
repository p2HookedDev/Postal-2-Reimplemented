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
use rustc_hash::{FxHashMap, FxHashSet};

use super::LampAtlas;
use super::atlas::{FACE_AXES, GUARD_TEXELS, NEAR, bytes_of, record_timed};
use super::movers::{MoverCaster, MoverLit, MoverTiles};
use super::page_pool::{PoolCounts, PoolState, write_words};
use super::resting::{RestingProp, RestingProps, RestingRetry, touches_page};
use super::pages::{FACES, TABLE_SLOT_BITS, PAGE_TEXELS, PageDraw, PageDraws, PageKey, PageLayout, overlay_slots, page_crop, pages_across};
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
    /// Each overlaid page's word and the table value written for it, so an unchanged value is not sent again.
    overlaid: FxHashMap<u32, u32>,
    /// The pool's request list whose writes were last taken into account.
    list_seen: u64,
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

/// The part of a face, 0 to 1 across with rows from the top, that a sphere around `center` (from the lamp) can shade.
pub(super) fn face_rect(center: Vec3, radius: f32, face: usize) -> Option<[f32; 4]> {
    let [right, up, axis] = FACE_AXES[face].map(Vec3::from);
    let (x, y, z) = (center.dot(right), center.dot(up), center.dot(axis));
    if z + radius <= 0.0 {
        return None;
    }
    if z - radius <= 0.0 {
        return Some([0.0, 0.0, 1.0, 1.0]);
    }
    let (near, far) = (z - radius, z + radius);
    let spread = |low: f32, high: f32| [(low / near).min(low / far), (high / near).max(high / far)];
    let ([u0, u1], [v0, v1]) = (spread(x - radius, x + radius), spread(-y - radius, -y + radius));
    (u0 < 1.0 && u1 > -1.0 && v0 < 1.0 && v1 > -1.0).then(|| [u0, v0, u1, v1].map(|edge| edge.clamp(-1.0, 1.0) * 0.5 + 0.5))
}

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

/// A page overlaid last frame keeps its slot, so its table word stays the same while it stays overlaid; a new page
/// takes a slot no kept page holds.
struct OverlaySlots {
    last: FxHashMap<u32, u32>,
    free: Vec<u32>,
}

impl OverlaySlots {
    /// `overlaid`: last frame's table values by word, the overlay slot + 1 above the static slot's bits.
    fn new(planned: impl Iterator<Item = u32>, overlaid: &FxHashMap<u32, u32>, slots: std::ops::Range<u32>) -> Self {
        let last: FxHashMap<u32, u32> =
            planned.filter_map(|word| Some((word, (overlaid.get(&word)? >> TABLE_SLOT_BITS).checked_sub(1)?))).filter(|(_, slot)| slots.contains(slot)).collect();
        let held: FxHashSet<u32> = last.values().copied().collect();
        let free = slots.rev().filter(|slot| !held.contains(slot)).collect();
        Self { last, free }
    }

    fn slot(&self, word: u32) -> Option<u32> {
        self.last.get(&word).or(self.free.last()).copied()
    }

    fn take(&mut self, word: u32) {
        if !self.last.contains_key(&word) {
            self.free.pop();
        }
    }
}

/// Every page the lookups read this frame that a mover's sphere shades, for every lamp it is lit by; the movers
/// nearest the eye first, at most `most` pages.
fn plan_overlays(lit: &[MoverLit], layout: &PageLayout, lamp_at: impl Fn(u32) -> Option<Vec3>, read: &ReadPages, eye: Vec3, most: usize) -> Vec<Overlay> {
    let mut order: Vec<&MoverLit> = lit.iter().collect();
    order.sort_by(|a, b| a.center.distance_squared(eye).total_cmp(&b.center.distance_squared(eye)));
    let mut planned_at = vec![u32::MAX; read.count];
    let mut planned: Vec<Overlay> = Vec::new();
    for pair in order {
        let (Some(pages), Some(at)) = (layout.lamps.get(pair.lamp as usize).copied().flatten(), lamp_at(pair.lamp)) else { continue };
        for face in 0..FACES as u8 {
            let Some(reads) = read.face(pair.lamp, face) else { continue };
            let Some([u0, v0, u1, v1]) = face_rect(pair.center - at, pair.radius, usize::from(face)) else { continue };
            for (mip, range) in reads.mips.iter().cloned() {
                let across = pages_across(pages.levels, mip) as f32;
                let (first, last) = ((v0 * across).floor().max(0.0), (v1 * across).ceil() - 1.0);
                if last < first {
                    continue;
                }
                for &ReadPage { word, key, index } in reads.rows(range, first as u16, last.min(f32::from(u16::MAX)) as u16) {
                    let x = f32::from(key.x);
                    if x + 1.0 <= u0 * across || x >= u1 * across {
                        continue;
                    }
                    let at = &mut planned_at[index as usize];
                    if let Some(overlay) = planned.get_mut(*at as usize) {
                        // Pairs are one a mover and lamp and a page has one lamp, so a mover can only repeat back to back.
                        if overlay.movers.last() != Some(&pair.mover) {
                            overlay.movers.push(pair.mover);
                        }
                    } else if planned.len() < most {
                        *at = planned.len() as u32;
                        planned.push(Overlay { word, key, levels: pages.levels, movers: vec![pair.mover] });
                    }
                }
            }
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
fn resting_casts<'p>(
    pages: &'p [PageDraw],
    props: &[RestingProp],
    lamp_of: impl Fn(u32) -> Option<(Vec3, f32)>,
    mut resolve: impl FnMut(usize) -> Resolved,
    (casts, retry): (&mut Vec<Cast>, &mut Vec<PageKey>),
    (first_page, first_body): (u32, u32),
) -> Vec<(&'p PageDraw, (Vec3, f32))> {
    let mut near_lamp: FxHashMap<u32, Vec<usize>> = FxHashMap::default();
    let mut reached = Vec::new();
    'pages: for page in pages {
        let Some((lamp_at, radius)) = lamp_of(page.key.lamp) else { continue };
        let near = near_lamp.entry(page.key.lamp).or_insert_with(|| (0..props.len()).filter(|&at| props[at].center.distance(lamp_at) < radius + props[at].radius).collect());
        let start = casts.len();
        let index = first_page + reached.len() as u32;
        for &at in near.iter() {
            let prop = &props[at];
            let Some(rect) = face_rect(prop.center - lamp_at, prop.radius, usize::from(page.key.face)) else { continue };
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

/// People's, props' and movers' depth drawn each frame into an overlay of every pool page they shade; the page's
/// table word carries the overlay's slot beside the static one.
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
    (counts, resting, mut retry): (Res<PoolCounts>, Res<RestingProps>, ResMut<RestingRetry>),
) {
    let state = &mut *state;
    let lists = atlas.book.as_ref().and_then(|book| storage.get(&book.lists));
    let Some((lists, pages)) = lists.and_then(|lists| Some((lists, pool.serving(atlas.pages.as_ref(), lists.buffer.id())?))) else {
        state.overlaid.clear();
        return;
    };
    let static_word = |word: u32| pages.held(word).map_or(0, |(slot, _)| slot + 1);
    let ready = atlas.bake.as_ref().zip(atlas.image.as_ref().and_then(|image| images.get(image))).filter(|_| atlas.pool_on() && draws.pool_side == atlas.pool_side);
    let Some((bake, target)) = ready else {
        let mut writes: Vec<(u32, u32)> = state.overlaid.drain().map(|(word, _)| (word, static_word(word))).collect();
        write_words(&queue, &lists.buffer, &mut writes);
        return;
    };
    let total = atlas.pool_slots();
    let first_overlay = total - overlay_slots(total);
    let eye = views.iter().next().map_or(Vec3::ZERO, |view| view.world_from_view.translation());
    let lamp_at = |lamp: u32| bake.casters(lamp).map(|casters| Vec3::from(casters.position));
    let read = ReadPages::new(pages.layout(), pages.read_words());
    let planned = plan_overlays(&movers.lit, pages.layout(), lamp_at, &read, eye, overlay_slots(total) as usize);
    counts.add(|tally| (tally.overlays, tally.overlay_room) = (tally.overlays.max(planned.len() as u32), overlay_slots(total)));
    let MoverDraw { layouts, pipelines, image_groups, empty_group, page_records, body_records, cast_records, joints, slot_places, overlaid, list_seen, by_mover, bytes } = state;
    let layouts = layouts.get_or_insert_with(|| caster_layouts(&cache, &device));
    let Some(clear) = cache.get_render_pipeline(layouts.clear) else { return };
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
    let mut slots = OverlaySlots::new(planned.iter().map(|overlay| overlay.word), overlaid, first_overlay..total);
    'pages: for overlay in &planned {
        let Some(casters_of) = bake.casters(overlay.key.lamp) else { continue };
        let Some(slot) = slots.slot(overlay.word) else { continue };
        let start = casts.len();
        let page = drawn.len() as u32;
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
        page_record(bytes, (Vec3::from(casters_of.position), casters_of.radius), (overlay.key, overlay.levels), slot_place(corner(slot), (size.width, size.height)));
        slots.take(overlay.word);
        drawn.push((overlay, slot));
    }
    let now: FxHashMap<u32, u32> = drawn.iter().map(|&(overlay, slot)| (overlay.word, static_word(overlay.word) | ((slot + 1) << TABLE_SLOT_BITS))).collect();
    // A page the pool wrote this list lost its overlay bits, so it is written again even if the value looks unchanged.
    let (written, list) = pages.written();
    let fresh_list = std::mem::replace(list_seen, list) != list;
    let rewritten = |word: &u32| fresh_list && written.binary_search(word).is_ok();
    let mut writes: Vec<(u32, u32)> = overlaid.keys().filter(|word| !now.contains_key(word)).map(|&word| (word, static_word(word))).collect();
    writes.extend(now.iter().filter(|&(word, value)| overlaid.get(word) != Some(value) || rewritten(word)).map(|(&word, &value)| (word, value)));
    write_words(&queue, &lists.buffer, &mut writes);
    *overlaid = now;
    let mut corners: Vec<(u32, u32)> = drawn.iter().map(|&(_, slot)| corner(slot)).collect();
    let cleared = corners.len();
    let first_resting = movers.casters.len();
    let lamp_of = |lamp: u32| bake.casters(lamp).map(|casters| (Vec3::from(casters.position), casters.radius));
    let resolve = |at: usize| kinds.of(first_resting + at, &resting.0[at].caster, &sources, layouts, pipelines, image_groups);
    for (page, lamp) in resting_casts(&draws.draws, &resting.0, lamp_of, resolve, (&mut casts, &mut retry.0), (corners.len() as u32, first_resting as u32)) {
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
    fn an_overlaid_page_keeps_its_slot_and_a_new_page_takes_one_no_kept_page_holds() {
        let overlaid: FxHashMap<u32, u32> = [(10, 3 | (102 << TABLE_SLOT_BITS)), (11, 4 | (101 << TABLE_SLOT_BITS)), (14, 5 | (200 << TABLE_SLOT_BITS))].into_iter().collect();
        let mut slots = OverlaySlots::new([11, 12, 13, 14].into_iter(), &overlaid, 100..104);
        assert_eq!(slots.slot(11), Some(100));
        let new = slots.slot(12).unwrap();
        slots.take(12);
        assert!(new != 100 && (100..104).contains(&new));
        assert_ne!(slots.slot(13), Some(new));
        assert_eq!(slots.slot(11), Some(100), "a kept page's slot never moves");
        assert!((100..104).contains(&slots.slot(14).unwrap()), "a slot outside the overlay range is not kept");
    }

    #[test]
    fn a_resting_prop_casts_into_each_drawn_page_it_reaches_and_a_page_with_a_prop_still_loading_is_retried() {
        let caster = MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::IDENTITY, joints: None, mover: 0, cut: None };
        let prop = |x: f32| RestingProp { entity: bevy::ecs::prelude::Entity::from_raw_u32(1).unwrap(), caster: caster.clone(), center: Vec3::new(x, 0.0, 200.0), radius: 10.0 };
        let props = [prop(0.0), prop(5000.0)];
        let page = |lamp: u32, x: u16| PageDraw { slot: 0, key: PageKey { lamp, face: 4, mip: 0, x, y: 1 }, levels: 2 };
        let pages = [page(0, 1), page(0, 0), page(1, 1)];
        let lamp_of = |lamp: u32| Some((Vec3::new(1000.0 * lamp as f32, 0.0, 0.0), 600.0));
        let (mut casts, mut retry) = (Vec::new(), Vec::new());
        let reached = resting_casts(&pages, &props, lamp_of, |_| Resolved::Draw(3), (&mut casts, &mut retry), (7, 20));
        assert_eq!(reached.iter().map(|(page, _)| page.key).collect::<Vec<_>>(), [pages[0].key, pages[1].key]);
        assert_eq!(casts, [Cast { draw: 3, page: 7, body: 20 }, Cast { draw: 3, page: 8, body: 20 }]);
        assert!(retry.is_empty());
        casts.clear();
        assert!(resting_casts(&pages, &props, lamp_of, |_| Resolved::Waiting, (&mut casts, &mut retry), (0, 0)).is_empty());
        assert!(casts.is_empty() && retry == [pages[0].key, pages[1].key]);
    }

    #[test]
    fn the_shader_reads_records_of_the_written_sizes() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/mover_caster.wesl"));
        assert_eq!(shader_const(shader, "PAGE_BYTES"), PAGE_SIZE as f64);
        assert_eq!(shader_const(shader, "BODY_BYTES"), BODY_SIZE as f64);
    }

    #[test]
    fn a_sphere_shades_the_face_it_lies_in_front_of_and_its_rectangle_holds_it() {
        let ahead = Vec3::new(10.0, -20.0, 200.0);
        let [u0, v0, u1, v1] = face_rect(ahead, 30.0, 4).unwrap();
        let (u, v) = (ahead.x / ahead.z * 0.5 + 0.5, -ahead.y / ahead.z * 0.5 + 0.5);
        assert!(u0 < u && u < u1 && v0 < v && v < v1);
        for edge in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y] {
            let rim = ahead + edge * 30.0;
            let (u, v) = (rim.x / rim.z * 0.5 + 0.5, -rim.y / rim.z * 0.5 + 0.5);
            assert!(u0 <= u && u <= u1 && v0 <= v && v <= v1, "{edge}");
        }
        assert_eq!(face_rect(ahead, 30.0, 5), None);
        assert_eq!(face_rect(Vec3::new(0.0, 0.0, 10.0), 30.0, 4), Some([0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn a_mover_overlays_each_read_page_it_touches_once_with_every_mover_on_it_nearest_first_up_to_the_most() {
        let layout = PageLayout::new(0, [Some((600.0, 0)), Some((600.0, 0))]);
        let lamp_at = |lamp: u32| Some(Vec3::new(1000.0 * lamp as f32, 0.0, 0.0));
        let pair = |mover: u32, lamp: u32, at: Vec3| MoverLit { mover, lamp, center: at, radius: 20.0 };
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
        let capped = plan_overlays(&lit, &layout, lamp_at, &read, Vec3::ZERO, 2);
        assert!(capped.len() == 2 && capped.iter().all(|overlay| overlay.key.lamp == 0));
    }
}
