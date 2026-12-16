use std::sync::Arc;

use bevy::asset::{AssetId, Handle};
use bevy::ecs::prelude::{DetectChanges, Local, Query, Res, ResMut, Resource, With, Without};
use bevy::image::Image;
use bevy::math::{Mat4, Vec3};
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef, VertexBufferLayout};
use bevy::render::diagnostic::{DiagnosticsRecorder, RecordDiagnostics};
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::render_resource::binding_types::{sampler, storage_buffer_read_only_sized, texture_2d};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, Buffer,
    BufferDescriptor, BufferId, BufferInitDescriptor, BufferUsages, CachedRenderPipelineId, ColorTargetState, ColorWrites, CommandEncoder, FragmentState, IndexFormat, LoadOp,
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

use super::{LAMP_SHADOW_SPAN, LampAtlas};
use super::atlas::{FACE_AXES, LampBake, LampCasters, LampStates, MaskedRange, NEAR, SUN_CELL_MIPS, SunNear};
use super::movers::{MoverCaster, MoverLit, MoverCasts};
use super::page_bounds::PageBounds;
use super::page_pool::{PoolCounts, PoolState};
use super::resting::{PropLight, RestingProp, RestingProps, RestingRetry, touches_page};
use super::pages::{FACES, PAGE_CONTENT, PAGE_TEXELS, PageDraw, PageDraws, PageKey, PageLayout, SUN_SQUARES, overlay_slots, page_crop, pages_across};
use super::sun_squares::{SKY_SQUARE, Square};
use crate::gpu::shaders::ShaderDef;
use crate::gpu::stage_encoder::{Prepared, StageEncoder};
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

pub(super) const FILE: &str = "mover_caster.wesl";
const MOVER_CASTER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "lamp pages";
const FRAGMENT: &str = "fragment";
const MASKED_FRAGMENT: &str = "masked_fragment";

const PAGE_SIZE: u64 = 112;
const BODY_SIZE: u64 = 80;
const CAST_SIZE: u64 = 8;
const JOINT_SIZE: u64 = 64;

const MIN: BlendComponent = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Min };
const NEAREST: BlendState = BlendState { color: MIN, alpha: MIN };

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

struct CasterLayouts {
    caster: BindGroupLayoutDescriptor,
    joints: BindGroupLayoutDescriptor,
    empty: BindGroupLayoutDescriptor,
    image: BindGroupLayoutDescriptor,
    pages: [CachedRenderPipelineId; 3],
    placing: Placing,
}

struct StaticCasters {
    bake: usize,
    vertices: Buffer,
    indices: Buffer,
    masked: Option<Buffer>,
    /// The masked groups whose texture had not loaded when the casters went up.
    unloaded: Vec<usize>,
}

/// The bake whose static casters are up with the page pipelines ready, and the lamps whose masked casters a late
/// texture added, for the page pool to draw again; any late texture adds the sun squares' too.
#[derive(Resource, Default)]
pub(super) struct StaticCastersReady {
    pub(super) bake: Option<usize>,
    pub(super) late: Vec<u32>,
    pub(super) squares_late: bool,
}

/// The static casters wait this many frames for their masked textures before going up without the ones still loading.
const STATIC_WAIT_FRAMES: u32 = 240;

#[derive(Default)]
pub(super) struct MoverDraw {
    layouts: Option<CasterLayouts>,
    statics: Option<StaticCasters>,
    waited: u32,
    pipelines: [FxHashMap<MeshVertexBufferLayoutRef, Option<CachedRenderPipelineId>>; 4],
    image_groups: FxHashMap<AssetId<Image>, (TextureViewId, BindGroup)>,
    empty_group: Option<BindGroup>,
    page_records: Option<(Buffer, ())>,
    body_records: Option<(Buffer, ())>,
    cast_records: Option<(Buffer, ())>,
    records_group: Option<([BufferId; 3], BindGroup)>,
    joints: Option<(Buffer, BindGroup)>,
    by_mover: Vec<usize>,
    page_list: Vec<[[f32; 4]; 7]>,
    bodies: Bodies,
    corners: Vec<(u32, u32)>,
    runs: Vec<Run>,
    static_pages: Vec<PageDraw>,
    casts: Vec<Cast>,
    sun_near: [SunNear; SUN_SQUARES],
    /// The bake and square each `sun_near` was kept for.
    sun_near_for: [Option<(usize, Square)>; SUN_SQUARES],
    sun_ranges: Vec<(Option<usize>, std::ops::Range<u32>)>,
    plan: OverlayPlan,
    overlaid: Vec<(u32, u32)>,
    near_lamp: FxHashMap<u32, (bool, Vec<usize>)>,
    records: Vec<[u32; 2]>,
}

#[derive(Default)]
struct Bodies {
    list: Vec<[f32; 20]>,
    resting_listed: bool,
    resting_written: Option<BufferId>,
    of_caster: Vec<u32>,
    joints: Vec<Mat4>,
    joint_at: FxHashMap<(u32, u32), u32>,
}

impl Bodies {
    fn gather(&mut self, casts: &mut [Cast], movers: &MoverCasts, resting: &[RestingProp]) {
        if !self.resting_listed {
            self.list.clear();
            self.list.extend(resting.iter().map(|prop| body_record(&prop.caster, 0)));
            (self.resting_listed, self.resting_written) = (true, None);
        }
        self.list.truncate(resting.len());
        self.of_caster.clear();
        self.of_caster.resize(movers.casters.len(), u32::MAX);
        self.joints.clear();
        self.joint_at.clear();
        for cast in casts {
            let at = cast.body as usize;
            if self.of_caster[at] == u32::MAX {
                let caster = &movers.casters[at];
                let first_joint = caster.joints.clone().map_or(0, |range| {
                    *self.joint_at.entry((range.start, range.end)).or_insert_with(|| {
                        let first = self.joints.len() as u32;
                        self.joints.extend_from_slice(movers.joints.get(range.start as usize..range.end as usize).unwrap_or_default());
                        first
                    })
                });
                self.of_caster[at] = self.list.len() as u32;
                self.list.push(body_record(caster, first_joint));
            }
            cast.body = self.of_caster[at];
        }
    }
}

fn page_pipeline(placing: Placing, layout: Vec<BindGroupLayoutDescriptor>, [vertex, fragment]: [&'static str; 2], buffers: Vec<VertexBufferLayout>, blend: Option<BlendState>) -> RenderPipelineDescriptor {
    let shader_defs = placing.defs();
    RenderPipelineDescriptor {
        label: Some(LABEL.into()),
        layout,
        vertex: VertexState { shader: MOVER_CASTER_SHADER, shader_defs: shader_defs.clone(), entry_point: Some(vertex.into()), buffers, ..Default::default() },
        fragment: Some(FragmentState {
            shader: MOVER_CASTER_SHADER,
            shader_defs,
            entry_point: Some(fragment.into()),
            targets: vec![Some(ColorTargetState { format: TextureFormat::R16Float, blend, write_mask: ColorWrites::ALL })],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn page_pipelines(placing: Placing, [caster, empty, image]: [&BindGroupLayoutDescriptor; 3]) -> [RenderPipelineDescriptor; 3] {
    let vertices = |formats: &[VertexFormat]| vec![VertexBufferLayout::from_vertex_formats(VertexStepMode::Vertex, formats.iter().copied())];
    let clear = match placing {
        Placing::Viewports => "clear_vertex",
        Placing::ClipDistances => "placed_clear_vertex",
    };
    [
        page_pipeline(placing, vec![caster.clone()], [clear, "clear_fragment"], Vec::new(), None),
        page_pipeline(placing, vec![caster.clone()], ["static_vertex", FRAGMENT], vertices(&[VertexFormat::Float32x3]), Some(NEAREST)),
        page_pipeline(
            placing,
            vec![caster.clone(), empty.clone(), image.clone()],
            ["static_masked_vertex", MASKED_FRAGMENT],
            vertices(&[VertexFormat::Float32x3, VertexFormat::Float32x2, VertexFormat::Float32]),
            Some(NEAREST),
        ),
    ]
}

fn caster_layouts(cache: &PipelineCache, device: &RenderDevice) -> CasterLayouts {
    let placing = if device.features().contains(WgpuFeatures::CLIP_DISTANCES) { Placing::ClipDistances } else { Placing::Viewports };
    let caster = BindGroupLayoutDescriptor::new(
        "mover_caster",
        &BindGroupLayoutEntries::sequential(ShaderStages::VERTEX, (storage_buffer_read_only_sized(false, None), storage_buffer_read_only_sized(false, None), storage_buffer_read_only_sized(false, None))),
    );
    let empty = BindGroupLayoutDescriptor::new("mover_caster_empty", &[]);
    let image = BindGroupLayoutDescriptor::new(
        "mover_caster_image",
        &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering))),
    );
    CasterLayouts {
        pages: page_pipelines(placing, [&caster, &empty, &image]).map(|descriptor| cache.queue_render_pipeline(descriptor)),
        caster,
        joints: BindGroupLayoutDescriptor::new("mover_caster_joints", &BindGroupLayoutEntries::single(ShaderStages::VERTEX, storage_buffer_read_only_sized(false, None))),
        empty,
        image,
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
        [if skin == Skin::Rigid { "rigid_masked_vertex" } else { "skinned_masked_vertex" }, MASKED_FRAGMENT]
    } else {
        if skin == Skin::Rigid {
            groups.pop();
        }
        [entry, FRAGMENT]
    };
    let buffer = layout.0.get_layout(&attributes).ok()?;
    Some(cache.queue_render_pipeline(page_pipeline(layouts.placing, groups, entries, vec![buffer], Some(NEAREST))))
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
    vertices: (&'a Buffer, std::ops::Range<u32>),
    indices: Option<(&'a Buffer, IndexFormat, std::ops::Range<u32>)>,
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
            Some(indices) => Some((indices.buffer, index_format, indices.range.start..indices.range.start + count)),
            None => return Ready::Waiting,
        },
        RenderMeshBufferInfo::NonIndexed => None,
    };
    Ready::Draw(CasterDraw { pipeline, skin, image, vertices: (vertices.buffer, vertices.range), indices })
}

/// A lamp face's static draws, its solid casters then each of its lamp's masked ranges; with no face, a sun square's
/// masked ones: its solid casters draw a page at a time.
fn static_draws<'a>(bake: &'a LampBake, face: Option<(&'a LampCasters, usize)>, statics: &'a StaticCasters, (solid, masked): (&'a RenderPipeline, &'a RenderPipeline)) -> impl Iterator<Item = CasterDraw<'a>> {
    let (solid, ranges): (_, &[MaskedRange]) = match face {
        Some((casters, face)) => {
            let indices = casters.faces[face]..casters.faces[face + 1];
            let draw = (!indices.is_empty()).then_some(CasterDraw { pipeline: solid, skin: Skin::Rigid, image: None, vertices: (&statics.vertices, 0..0), indices: Some((&statics.indices, IndexFormat::Uint32, indices)) });
            (draw, bake.masked_of(casters))
        }
        None => (None, &[]),
    };
    let masked = statics.masked.iter().flat_map(move |vertices| {
        ranges.iter().map(move |range| CasterDraw {
            pipeline: masked,
            skin: Skin::Rigid,
            image: Some(bake.masked_images[range.group].id()),
            vertices: (vertices, range.first..range.first + range.count),
            indices: None,
        })
    });
    solid.into_iter().chain(masked)
}

/// Uploads the bake's static casters once their masked textures have loaded or the wait is over; a texture that loads
/// after that names the lamps whose casters it adds in `late`.
fn follow_static(statics: &mut Option<StaticCasters>, waited: &mut u32, ready: &mut StaticCastersReady, bake: &Arc<LampBake>, images: &RenderAssets<GpuImage>, device: &RenderDevice) {
    let key = Arc::as_ptr(bake).addr();
    let loaded = |group: usize| images.get(&bake.masked_images[group]).is_some();
    if let Some(casters) = statics.as_mut().filter(|casters| casters.bake == key) {
        let late: Vec<usize> = casters.unloaded.extract_if(.., |group| loaded(*group)).collect();
        if !late.is_empty() {
            ready.late.extend(bake.lamps_using(|group| late.contains(&group)));
            ready.squares_late = true;
        }
        return;
    }
    *waited += 1;
    let unloaded: Vec<usize> = (0..bake.masked_images.len()).filter(|&group| !loaded(group)).collect();
    if *waited < STATIC_WAIT_FRAMES && !unloaded.is_empty() {
        return;
    }
    *waited = 0;
    let buffer = |label: &'static str, contents: &[u8], usage: BufferUsages| device.create_buffer_with_data(&BufferInitDescriptor { label: Some(label), contents, usage });
    *statics = Some(StaticCasters {
        bake: key,
        vertices: buffer("lamp static vertices", bytemuck::cast_slice(&bake.vertices), BufferUsages::VERTEX),
        indices: buffer("lamp static indices", bytemuck::cast_slice(&bake.indices), BufferUsages::INDEX),
        masked: (!bake.masked_vertices.is_empty()).then(|| buffer("lamp static masked vertices", bytemuck::cast_slice(&bake.masked_vertices), BufferUsages::VERTEX)),
        unloaded,
    });
    ready.bake = Some(key);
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

/// Where an owner's pages see their casters from: a lamp's place and radius, or a sun square.
#[derive(Clone, Copy, Debug)]
pub(super) enum PageView {
    Lamp { at: Vec3, radius: f32 },
    Square(Square),
}

impl PageView {
    /// The part of a face of the owner's pages that a box around `center` with `half` its sides shades.
    pub(super) fn rect(&self, face: u8, center: Vec3, half: Vec3) -> Option<[f32; 4]> {
        match self {
            Self::Lamp { at, .. } => box_rect(center - *at, half, usize::from(face)),
            Self::Square(square) => square.rect(center, half),
        }
    }
}

/// A page's apron and the filter's reach past its edge, in pages: a caster this close to a page shades its taps.
pub(super) const PAGE_EDGE: f32 = 2.0 / PAGE_CONTENT as f32;

#[derive(Debug, PartialEq)]
struct Overlay {
    word: u32,
    key: PageKey,
    levels: u8,
    /// Its movers in `OverlayPlan::movers`.
    movers: std::ops::Range<u32>,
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
pub(super) struct ReadPages {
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
    /// `pages` in word order, which keeps each face's pages together in page-word order.
    pub(super) fn new(pages: &[(u32, PageKey)]) -> Self {
        let mut read = Self::default();
        for face in pages.chunk_by(|(_, a), (_, b)| (a.lamp, a.face) == (b.lamp, b.face)) {
            read.set_face((face[0].1.lamp, face[0].1.face), face);
        }
        read
    }

    /// Puts one face's read pages, in word order, in place of its old ones: as many keep their indices, any other count
    /// counts on from the pages already read.
    pub(super) fn set_face(&mut self, (lamp, face): (u32, u8), pages: &[(u32, PageKey)]) {
        let reads = self.faces.entry((lamp, face)).or_default();
        let first = match reads.pages.first() {
            Some(page) if reads.pages.len() == pages.len() => page.index,
            _ => {
                self.count += pages.len();
                (self.count - pages.len()) as u32
            }
        };
        reads.pages.clear();
        reads.pages.extend(pages.iter().zip(first..).map(|(&(word, key), index)| ReadPage { word, key, index }));
        let mut start = 0;
        reads.mips.clear();
        reads.mips.extend(reads.pages.chunk_by(|a, b| a.key.mip == b.key.mip).map(|run| {
            start += run.len();
            (run[0].key.mip, start - run.len()..start)
        }));
    }

    fn face(&self, lamp: u32, face: u8) -> Option<&FaceReads> {
        self.faces.get(&(lamp, face))
    }
}

/// The overlays planned this frame with their movers, and the scratch that plans them, kept across frames.
#[derive(Default)]
struct OverlayPlan {
    overlays: Vec<Overlay>,
    movers: Vec<u32>,
    order: Vec<MoverLit>,
    planned_at: Vec<u32>,
    touched: Vec<ReadPage>,
    /// (overlay, mover) in plan order.
    pairs: Vec<(u32, u32)>,
}

impl OverlayPlan {
    /// Every page the lookups read this frame that a mover's box shades, for every lamp or sun square it is lit by, at
    /// most `most` pages. Every mover's strongest lamp comes before any mover's next one, nearer movers first; a mover
    /// and lamp whose pages no longer fit get none, so a shadow is whole or absent, never cut at a page's edge.
    fn plan(&mut self, lit: impl IntoIterator<Item = MoverLit>, layout: &PageLayout, view_of: impl Fn(u32) -> Option<PageView>, read: &ReadPages, eye: Vec3, most: usize) {
        let Self { overlays, movers, order, planned_at, touched, pairs } = self;
        order.clear();
        order.extend(lit);
        order.sort_by(|a, b| a.rank.cmp(&b.rank).then(a.center.distance_squared(eye).total_cmp(&b.center.distance_squared(eye))));
        planned_at.clear();
        planned_at.resize(read.count, u32::MAX);
        overlays.clear();
        pairs.clear();
        for pair in order.iter() {
            let (Some(pages), Some(view)) = (layout.lamps.get(pair.lamp as usize).copied().flatten(), view_of(pair.lamp)) else { continue };
            touched.clear();
            for face in 0..FACES as u8 {
                let Some(reads) = read.face(pair.lamp, face) else { continue };
                let Some(rect @ [_, v0, _, v1]) = view.rect(face, pair.center, pair.half) else { continue };
                for (mip, range) in reads.mips.iter().cloned() {
                    let across = pages_across(pages.levels, mip) as f32;
                    let (first, last) = ((v0 * across - PAGE_EDGE).floor().max(0.0), (v1 * across + PAGE_EDGE).ceil() - 1.0);
                    if last < first {
                        continue;
                    }
                    let rows = reads.rows(range, first as u16, last.min(f32::from(u16::MAX)) as u16);
                    touched.extend(rows.iter().filter(|page| touches_page(pages.levels, page.key, rect)));
                }
            }
            let new = touched.iter().filter(|page| planned_at[page.index as usize] == u32::MAX).count();
            if overlays.len() + new > most {
                continue;
            }
            for &ReadPage { word, key, index } in touched.iter() {
                let at = &mut planned_at[index as usize];
                if *at == u32::MAX {
                    *at = overlays.len() as u32;
                    overlays.push(Overlay { word, key, levels: pages.levels, movers: 0..0 });
                }
                pairs.push((*at, pair.mover));
            }
        }
        // A counting sort by overlay, which keeps each overlay's movers in plan order.
        for &(at, _) in pairs.iter() {
            overlays[at as usize].movers.end += 1;
        }
        let mut start = 0;
        for overlay in overlays.iter_mut() {
            let count = overlay.movers.end;
            overlay.movers = start..start;
            start += count;
        }
        movers.clear();
        movers.resize(pairs.len(), 0);
        for &(at, mover) in pairs.iter() {
            let range = &mut overlays[at as usize].movers;
            movers[range.end as usize] = mover;
            range.end += 1;
        }
    }

    fn movers(&self, overlay: &Overlay) -> &[u32] {
        &self.movers[overlay.movers.start as usize..overlay.movers.end as usize]
    }
}

/// Uploads the page records, then the bodies', the resting props' only when listed again or the buffer grew, and the
/// casts', and binds the three, again only when one of their buffers grew.
fn upload_records<'g>(
    (device, queue, layout): (&RenderDevice, &RenderQueue, &BindGroupLayout),
    (pages, body_records, casts, group): (&mut Option<(Buffer, ())>, &mut Option<(Buffer, ())>, &mut Option<(Buffer, ())>, &'g mut Option<([BufferId; 3], BindGroup)>),
    (page_list, bodies, resting): (&[[[f32; 4]; 7]], &mut Bodies, usize),
    records: &[[u32; 2]],
) -> &'g BindGroup {
    let (page_buffer, ()) = kept(pages, device, "mover page views", (size_of_val(page_list) as u64).max(PAGE_SIZE), BufferUsages::STORAGE, |_| ());
    queue.write_buffer(page_buffer, 0, bytemuck::cast_slice(page_list));
    let (body_buffer, ()) = kept(body_records, device, "mover page bodies", (size_of_val(&bodies.list[..]) as u64).max(BODY_SIZE), BufferUsages::STORAGE, |_| ());
    let first = if bodies.resting_written == Some(body_buffer.id()) { resting } else { 0 };
    queue.write_buffer(body_buffer, first as u64 * BODY_SIZE, bytemuck::cast_slice(&bodies.list[first..]));
    bodies.resting_written = Some(body_buffer.id());
    let (cast_buffer, ()) = kept(casts, device, "mover page casts", (size_of_val(records) as u64).max(CAST_SIZE), BufferUsages::STORAGE, |_| ());
    queue.write_buffer(cast_buffer, 0, bytemuck::cast_slice(records));
    let ids = [page_buffer.id(), body_buffer.id(), cast_buffer.id()];
    *group = group.take().filter(|(made, _)| *made == ids);
    &group
        .get_or_insert_with(|| (ids, device.create_bind_group(None, layout, &BindGroupEntries::sequential((page_buffer.as_entire_binding(), body_buffer.as_entire_binding(), cast_buffer.as_entire_binding())))))
        .1
}

/// The casts of resting props into the pool pages drawn this frame, whose page records come first in their order;
/// their bodies come first, in the props' order. A prop still loading waits in `retry` until it resolves, then its box
/// goes to `ready` if it casts. `lit_by`: whether a prop casts into an owner's pages.
fn resting_casts(
    pages: &[PageDraw],
    props: &[RestingProp],
    (view_of, lit_by): (impl Fn(u32) -> Option<PageView>, impl Fn(u32, &RestingProp) -> bool),
    mut resolve: impl FnMut(usize) -> Resolved,
    (casts, retry, near_lamp): (&mut Vec<Cast>, &mut RestingRetry, &mut FxHashMap<u32, (bool, Vec<usize>)>),
) {
    retry.waiting.retain(|&entity| {
        let Ok(at) = props.binary_search_by_key(&entity, |prop| prop.entity) else { return false };
        let resolved = resolve(at);
        retry.ready.extend(matches!(resolved, Resolved::Draw(_)).then_some((props[at].center, props[at].half)));
        matches!(resolved, Resolved::Waiting | Resolved::Unknown)
    });
    for (filled, _) in near_lamp.values_mut() {
        *filled = false;
    }
    for (page, index) in pages.iter().zip(0u32..) {
        let Some(view) = view_of(page.key.lamp) else { continue };
        let (filled, near) = near_lamp.entry(page.key.lamp).or_default();
        if !*filled {
            near.clear();
            near.extend((0..props.len()).filter(|&at| lit_by(page.key.lamp, &props[at])));
            *filled = true;
        }
        for &at in near.iter() {
            let prop = &props[at];
            let Some(rect) = view.rect(page.key.face, prop.center, prop.half) else { continue };
            if !touches_page(page.levels, page.key, rect) {
                continue;
            }
            match resolve(at) {
                Resolved::Draw(draw) => casts.push(Cast { draw, page: index, body: at as u32 }),
                Resolved::Never => {}
                Resolved::Waiting | Resolved::Unknown => {
                    retry.waiting.insert(prop.entity);
                }
            }
        }
    }
}

/// The scale and offset that move a page's clip position into its slot at `corner` of a `size` target:
/// `xy * place.xy + w * place.zw`, rows from the top as a viewport places them.
fn slot_place((x, y): (u32, u32), (width, height): (u32, u32)) -> [f32; 4] {
    let (page, width, height) = (PAGE_TEXELS as f32, width as f32, height as f32);
    [page / width, page / height, (2.0 * x as f32 + page) / width - 1.0, 1.0 - (2.0 * y as f32 + page) / height]
}

/// The page's whole view, a lamp's 90 degree face with no guard texels or a sun square, cropped to the page and its
/// apron, and its `place`.
fn page_record(view: PageView, (key, levels): (PageKey, u8), place: [f32; 4]) -> [[f32; 4]; 7] {
    let [right, up, axis, at, depth] = match view {
        PageView::Lamp { at, radius } => {
            let depth_a = radius / (radius - NEAR).max(1.0);
            let [right, up, axis] = FACE_AXES[usize::from(key.face)].map(|[a, b, c]| [a, b, c, 0.0]);
            [right, up, axis, at.extend(1.0 / radius).to_array(), [0.0, depth_a, -NEAR * depth_a, 0.0]]
        }
        PageView::Square(square) => square.page_rows(),
    };
    let [scale, x, y] = page_crop(levels, key);
    [right, up, axis, at, depth, [scale, x, y, 0.0], place]
}

fn body_record(caster: &MoverCaster, first_joint: u32) -> [f32; 20] {
    let cutoff = caster.cut.map_or(0.0, |(_, cutoff)| cutoff);
    let mut record = [0.0; 20];
    record[..16].copy_from_slice(&caster.world_from_mesh.to_cols_array());
    record[16..18].copy_from_slice(&[cutoff, first_joint as f32]);
    record
}

/// A counting sort by draw, so each draw is one instanced call over consecutive records.
fn group_casts(casts: &[Cast], draws: usize, records: &mut Vec<[u32; 2]>, runs: &mut Vec<Run>) {
    let mut starts = vec![0u32; draws + 1];
    for cast in casts {
        starts[cast.draw as usize + 1] += 1;
    }
    for at in 1..starts.len() {
        starts[at] += starts[at - 1];
    }
    runs.extend(starts.windows(2).zip(0..).filter(|(range, _)| range[0] < range[1]).map(|(range, draw)| Run { draw, page: 0, instances: range[0]..range[1] }));
    records.clear();
    records.resize(casts.len(), [0; 2]);
    for cast in casts {
        let next = &mut starts[cast.draw as usize];
        records[*next as usize] = [cast.page, cast.body];
        *next += 1;
    }
}

/// Clears every page, `corners` holding each page record's slot, then draws the runs.
#[expect(clippy::too_many_arguments, reason = "one render pass, its target and everything it binds")]
fn draw_pages(
    encoder: &mut CommandEncoder,
    device: &RenderDevice,
    target: &GpuImage,
    clear: &RenderPipeline,
    (placing, corners): (Placing, &[(u32, u32)]),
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
    pass.set_bind_group(0, records, &[]);
    match placing {
        Placing::Viewports => {
            for &corner in corners {
                aim_at(&mut pass, corner);
                pass.draw(0..3, 0..1);
            }
        }
        Placing::ClipDistances => pass.draw(0..3, 0..corners.len() as u32),
    }
    let mut aimed = None;
    for run in runs {
        let draw = &draws[run.draw as usize];
        pass.set_render_pipeline(draw.pipeline);
        if let (Skin::Skinned, Some(joints)) = (draw.skin, joints) {
            pass.set_bind_group(1, joints, &[]);
        }
        if let Some((_, image)) = draw.image.and_then(|image| images.get(&image)) {
            if draw.skin == Skin::Rigid {
                pass.set_bind_group(1, empty, &[]);
            }
            pass.set_bind_group(2, image, &[]);
        }
        if placing == Placing::Viewports && aimed != Some(run.page) {
            aimed = Some(run.page);
            aim_at(&mut pass, corners[run.page as usize]);
        }
        let (vertices, range) = &draw.vertices;
        pass.set_vertex_buffer(0, vertices.slice(..));
        let instances = run.instances.clone();
        match &draw.indices {
            Some((indices, format, indexed)) => {
                pass.set_index_buffer(indices.slice(..), *format);
                pass.draw_indexed(indexed.clone(), range.start as i32, instances);
            }
            None => pass.draw(range.clone(), instances),
        }
    }
}

/// Each pool page drawn this frame from the bake's static casters, with the props at rest over it, and people's,
/// props' and movers' depth in an overlay of every pool page they shade; the lamp states carry each static slot's
/// overlay slot. One clear takes every page, and each lamp face's static casters draw once over its pages.
#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
#[expect(clippy::too_many_lines, reason = "the static casters' upload, the page and overlay records and the one caster pass")]
pub(super) fn draw_caster_pages(
    movers: Res<MoverCasts>,
    atlas: Res<LampAtlas>,
    pool: Res<PoolState>,
    (mut draws, mut ready): (ResMut<PageDraws>, ResMut<StaticCastersReady>),
    (images, meshes, allocator, storage): (Res<RenderAssets<GpuImage>>, Res<RenderAssets<RenderMesh>>, Res<MeshAllocator>, Res<RenderAssets<GpuShaderBuffer>>),
    (cache, device, queue): (Res<PipelineCache>, Res<RenderDevice>, Res<RenderQueue>),
    views: Query<&ExtractedView, (With<WorldCamera>, Without<ChildCamera>)>,
    mut stage: ResMut<StageEncoder<Prepared>>,
    recorder: Option<Res<DiagnosticsRecorder>>,
    mut state: Local<MoverDraw>,
    (counts, resting, mut retry, mut lamp_states, mut bounds): (Res<PoolCounts>, Res<RestingProps>, ResMut<RestingRetry>, ResMut<LampStates>, ResMut<PageBounds>),
) {
    let MoverDraw { layouts, statics, waited, pipelines, image_groups, empty_group, page_records, body_records, cast_records, records_group, joints, by_mover, page_list, bodies, corners, runs, static_pages, casts, sun_near, sun_near_for, sun_ranges, plan, overlaid, near_lamp, records } = &mut *state;
    bodies.resting_listed &= !resting.is_changed();
    let layouts = layouts.get_or_insert_with(|| caster_layouts(&cache, &device));
    let (Some(bake), Some(book), Some(image)) = (atlas.bake.as_ref(), atlas.book.as_ref(), atlas.image.as_ref()) else {
        ready.bake = None;
        *statics = None;
        image_groups.clear();
        return;
    };
    // A bind group holds its texture alive: an older map's go with its casters.
    if statics.as_ref().is_some_and(|casters| casters.bake != Arc::as_ptr(bake).addr()) {
        image_groups.clear();
    }
    let pages_ready = layouts.pages.map(|id| cache.get_render_pipeline(id));
    let image = images.get(image);
    if image.is_some() && pages_ready.iter().all(Option::is_some) {
        follow_static(statics, waited, &mut ready, bake, &images, &device);
    }
    let Some(pages) = storage.get(&book.lists).and_then(|lists| pool.serving(atlas.pages.as_ref(), lists.buffer.id())) else { return };
    let first_overlay = atlas.static_slots();
    let target = image.filter(|_| atlas.pool_on() && draws.pool_side == atlas.pool_side);
    let statics = statics.as_ref().filter(|casters| casters.bake == Arc::as_ptr(bake).addr());
    let (Some(target), [Some(clear), Some(solid), Some(masked)], Some(statics)) = (target, pages_ready, statics) else {
        draws.dropped |= !draws.draws.is_empty();
        overlaid.clear();
        lamp_states.record_overlays(bake, book.states.id(), first_overlay, overlaid);
        return;
    };
    draws.dropped = false;
    let room = overlay_slots(atlas.pool_slots());
    let eye = views.iter().next().map_or(Vec3::ZERO, |view| view.world_from_view.translation());
    let layout = pages.layout();
    let view_of = |owner: u32| match bake.casters(owner) {
        Some(casters) => Some(PageView::Lamp { at: Vec3::from(casters.position), radius: casters.radius }),
        None => pool.squares[layout.square(owner)?].map(PageView::Square),
    };
    // A mover the sun reaches casts its one shadow into the sun squares whose pixels can show it.
    let sun_reached = &movers.sunlit;
    let sunlit = (0..SKY_SQUARE).filter_map(|at| Some((at, pool.squares[at]?, pool.squares[..at].iter().rev().find_map(|finer| *finer)))).flat_map(|(at, square, finer)| {
        let lit = (0u32..).zip(&movers.boxes).filter(move |&(mover, &(center, half))| sun_reached.get(mover as usize).is_some_and(|&sun| sun) && square.reads_box(finer.as_ref(), eye, center, half));
        lit.map(move |(mover, &(center, half))| MoverLit { mover, lamp: layout.square_owner(at), center, half, rank: 0 })
    });
    plan.plan(movers.lit.iter().copied().chain(sunlit), layout, view_of, pages.read_pages(), eye, room as usize);
    counts.add(|tally| (tally.overlays, tally.overlay_room) = (tally.overlays.max(plan.overlays.len() as u32), room));
    let sources = Sources { meshes: &meshes, allocator: &allocator, cache: &cache, images: &images, device: &device };
    by_mover.clear();
    by_mover.extend(0..movers.casters.len());
    by_mover.sort_unstable_by_key(|&at| (movers.casters[at].mover, at));
    page_list.clear();
    let mut kinds = Draws::new(movers.casters.len() + resting.0.len());
    let size = target.texture_descriptor.size;
    let place = |slot: u32| slot_place(draws.corner(slot), (size.width, size.height));
    corners.clear();
    runs.clear();
    static_pages.clear();
    static_pages.extend(draws.draws.iter().copied().filter(|page| view_of(page.key.lamp).is_some()));
    static_pages.sort_unstable_by_key(|page| (page.key.lamp, page.key.face));
    // A square's runs hold while it and the bake stay; they are kept again only for a square with pages to draw.
    for (at, square) in pool.squares.iter().copied().enumerate() {
        let kept_for = square.map(|square| (Arc::as_ptr(bake).addr(), square));
        let owner = layout.square_owner(at);
        if let Some((_, square)) = kept_for
            && sun_near_for[at] != kept_for
            && static_pages.iter().any(|page| page.key.lamp == owner)
        {
            bake.sun_near(|center, half| square.rect(center, half).is_some(), &mut sun_near[at]);
            sun_near_for[at] = kept_for;
        }
    }
    for face_pages in static_pages.chunk_by(|a, b| (a.key.lamp, a.key.face) == (b.key.lamp, b.key.face)) {
        let (key, first) = (face_pages[0].key, corners.len() as u32);
        let Some(view) = view_of(key.lamp) else { continue };
        for page in face_pages {
            page_list.push(page_record(view, (page.key, page.levels), place(page.slot)));
            if let (PageView::Square(square), Some(near)) = (view, layout.square(key.lamp).map(|at| &sun_near[at])) {
                let at = corners.len() as u32;
                let touches = |center, half| square.rect(center, half).is_some_and(|rect| touches_page(page.levels, page.key, rect));
                bake.sun_ranges(near, page.key.mip < SUN_CELL_MIPS, touches, sun_ranges);
                for (group, vertices) in sun_ranges.iter().cloned() {
                    let draw = match (group, &statics.masked) {
                        (None, _) => CasterDraw { pipeline: solid, skin: Skin::Rigid, image: None, vertices: (&statics.vertices, vertices), indices: None },
                        (Some(group), Some(buffer)) if image_group(bake.masked_images[group].id(), &sources, layouts, image_groups) => {
                            CasterDraw { pipeline: masked, skin: Skin::Rigid, image: Some(bake.masked_images[group].id()), vertices: (buffer, vertices), indices: None }
                        }
                        _ => continue,
                    };
                    runs.push(Run { draw: kinds.list.len() as u32, page: at, instances: at..at + 1 });
                    kinds.list.push(draw);
                }
            }
            corners.push(draws.corner(page.slot));
        }
        for draw in static_draws(bake, bake.casters(key.lamp).map(|casters| (casters, usize::from(key.face))), statics, (solid, masked)) {
            if draw.image.is_some_and(|image| !image_group(image, &sources, layouts, image_groups)) {
                continue;
            }
            let (at, pages) = (kinds.list.len() as u32, first..corners.len() as u32);
            match layouts.placing {
                Placing::Viewports => runs.extend(pages.map(|page| Run { draw: at, page, instances: page..page + 1 })),
                Placing::ClipDistances => runs.push(Run { draw: at, page: first, instances: pages }),
            }
            kinds.list.push(draw);
        }
    }
    casts.clear();
    overlaid.clear();
    let mut drawn = 0;
    for overlay in &plan.overlays {
        let Some(view) = view_of(overlay.key.lamp) else { continue };
        let start = casts.len();
        let page = corners.len() as u32;
        let slot = first_overlay + drawn;
        // A mover with a caster still loading casts on no page this frame, the same on each, so its shadow stays whole
        // and the page's other movers keep theirs.
        'movers: for &mover in plan.movers(overlay) {
            let first = by_mover.partition_point(|&at| movers.casters[at].mover < mover);
            let count = by_mover[first..].partition_point(|&at| movers.casters[at].mover == mover);
            let mover_start = casts.len();
            for &at in &by_mover[first..first + count] {
                match kinds.of(at, &movers.casters[at], &sources, layouts, pipelines, image_groups) {
                    Resolved::Draw(draw) => casts.push(Cast { draw, page, body: at as u32 }),
                    Resolved::Never => {}
                    Resolved::Waiting | Resolved::Unknown => {
                        casts.truncate(mover_start);
                        continue 'movers;
                    }
                }
            }
        }
        if casts.len() == start {
            continue;
        }
        page_list.push(page_record(view, (overlay.key, overlay.levels), place(slot)));
        corners.push(draws.corner(slot));
        drawn += 1;
        overlaid.extend(pages.held(overlay.word).map(|(held, _)| (held, slot + 1)));
    }
    lamp_states.record_overlays(bake, book.states.id(), first_overlay, overlaid);
    let mover_casts = casts.len();
    let first_resting = movers.casters.len();
    let resolve = |at: usize| kinds.of(first_resting + at, &resting.0[at].caster, &sources, layouts, pipelines, image_groups);
    // A resting prop casts its one shadow: into the sun squares where the sun reaches it, else into its brightest lamp's pages.
    let lit_by = |owner: u32, prop: &RestingProp| match layout.square(owner) {
        Some(at) => prop.light == PropLight::Sun && pool.squares[at].is_some_and(|square| square.rect(prop.center, prop.half).is_some()),
        None => prop.light == PropLight::Lamp(owner) && bake.casts_on(owner, prop.center, prop.half),
    };
    resting_casts(static_pages, &resting.0, (view_of, lit_by), resolve, (&mut *casts, &mut retry, near_lamp));
    if corners.is_empty() {
        return;
    }
    bodies.gather(&mut casts[..mover_casts], &movers, &resting.0);
    match layouts.placing {
        Placing::Viewports => {
            records.clear();
            records.extend(casts.iter().map(|cast| [cast.page, cast.body]));
            runs.extend(casts.iter().zip(0..).map(|(cast, at)| Run { draw: cast.draw, page: cast.page, instances: at..at + 1 }));
        }
        Placing::ClipDistances => group_casts(casts, kinds.list.len(), records, runs),
    }
    let record_group = upload_records((&device, &queue, &cache.get_bind_group_layout(&layouts.caster)), (page_records, body_records, cast_records, records_group), (page_list, &mut *bodies, resting.0.len()), records);
    let joint_group = if kinds.list.iter().any(|draw| draw.skin == Skin::Skinned) {
        let joint_layout = cache.get_bind_group_layout(&layouts.joints);
        let (joint_buffer, group) = kept(joints, &device, "mover page joints", (size_of_val(&bodies.joints[..]) as u64).max(JOINT_SIZE), BufferUsages::STORAGE, |buffer| {
            device.create_bind_group(None, &joint_layout, &BindGroupEntries::single(buffer.as_entire_binding()))
        });
        queue.write_buffer(joint_buffer, 0, bytemuck::cast_slice(&bodies.joints));
        Some(group)
    } else {
        None
    };
    let empty = empty_group.get_or_insert_with(|| device.create_bind_group(None, &cache.get_bind_group_layout(&layouts.empty), &[]));
    let (encoder, recorder) = (stage.encoder(&device), recorder.as_deref());
    let span = recorder.time_span(encoder, LAMP_SHADOW_SPAN);
    draw_pages(encoder, &device, target, clear, (layouts.placing, corners), (&kinds.list, runs), record_group, joint_group, (empty, image_groups));
    bounds.write(corners, target, (&cache, &device, &queue), encoder);
    span.end(encoder);
}

#[cfg(test)]
mod tests {
    use bevy::math::{Mat4, Vec2, Vec4};

    use super::*;
    use crate::lighting::lamps::pages::{PAGE_APRON, SQUARE_LEVELS, SUN_SQUARES};
    use crate::lighting::lamps::sun_squares::{SQUARE_DEPTH_UNITS, eye_over, low_sun, place_squares, sun_of};
    use crate::gpu::shaders::shader_const;

    const SHADER: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/mover_caster.wesl"));

    #[test]
    fn the_static_pipelines_step_over_the_bakes_vertices() {
        let layout = BindGroupLayoutDescriptor::new("test", &[]);
        for placing in [Placing::Viewports, Placing::ClipDistances] {
            let [_, solid, masked] = page_pipelines(placing, [&layout; 3]);
            assert_eq!([solid, masked].map(|pipeline| pipeline.vertex.buffers[0].array_stride), [size_of::<[f32; 3]>() as u64, size_of::<[f32; 6]>() as u64]);
        }
    }

    #[test]
    fn a_page_record_holds_the_faces_view_its_crop_and_its_placing_and_a_body_record_the_casters_transform_cutoff_and_first_joint() {
        let overlay = Overlay { word: 0, key: PageKey { lamp: 0, face: 4, mip: 0, x: 1, y: 0 }, levels: 2, movers: 0..1 };
        let page = page_record(PageView::Lamp { at: Vec3::new(1.0, 2.0, 3.0), radius: 108.0 }, (overlay.key, overlay.levels), [0.25, 0.5, -0.75, 0.125]);
        assert_eq!(size_of_val(&page), PAGE_SIZE as usize);
        let page = page.as_flattened();
        assert_eq!(&page[..12], FACE_AXES[4].map(|[a, b, c]| [a, b, c, 0.0]).as_flattened());
        assert_eq!(page[12..16], [1.0, 2.0, 3.0, 1.0 / 108.0]);
        assert_eq!(page[20..23], page_crop(2, overlay.key));
        assert_eq!(page[24..28], [0.25, 0.5, -0.75, 0.125]);
        let caster = MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::from_translation(Vec3::new(4.0, 5.0, 6.0)), joints: Some(7..9), mover: 0, cut: Some((AssetId::default(), 0.5)) };
        let body = body_record(&caster, 3);
        assert_eq!(size_of_val(&body), BODY_SIZE as usize);
        assert_eq!(body[12..15], [4.0, 5.0, 6.0]);
        assert_eq!(body[16..18], [0.5, 3.0]);
    }

    #[test]
    fn the_bodies_hold_the_resting_props_then_each_mover_caster_a_cast_uses_once_with_only_the_joints_it_uses() {
        let caster = |mover: u32, joints: Option<std::ops::Range<u32>>| MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::from_translation(Vec3::splat(mover as f32)), joints, mover, cut: None };
        let joints = (0..10).map(|at| Mat4::from_translation(Vec3::splat(at as f32))).collect();
        let movers = MoverCasts { casters: vec![caster(0, Some(2..5)), caster(1, None), caster(2, Some(7..9)), caster(3, Some(2..5))], joints, ..MoverCasts::default() };
        let mut prop = RestingProp { entity: bevy::ecs::prelude::Entity::from_raw_u32(1).unwrap(), caster: caster(9, None), center: Vec3::ZERO, half: Vec3::ONE, light: PropLight::Unlit };
        let mut casts: Vec<Cast> = [2, 0, 2, 3].into_iter().zip(0..).map(|(body, page)| Cast { draw: 0, page, body }).collect();
        let mut bodies = Bodies::default();
        bodies.gather(&mut casts, &movers, std::slice::from_ref(&prop));
        assert_eq!(casts.iter().map(|cast| cast.body).collect::<Vec<_>>(), [1, 2, 1, 3], "after the one resting prop, in the order the casts first use them");
        assert_eq!(bodies.list.iter().map(|body| [body[12], body[17]]).collect::<Vec<_>>(), [[9.0, 0.0], [2.0, 0.0], [0.0, 2.0], [3.0, 2.0]]);
        assert_eq!(bodies.joints, [7, 8, 2, 3, 4].map(|at| movers.joints[at]), "a range two casters use is uploaded once");
        prop.caster = caster(6, None);
        bodies.gather(&mut [], &movers, std::slice::from_ref(&prop));
        assert_eq!(bodies.list.iter().map(|body| body[12]).collect::<Vec<_>>(), [9.0], "the resting props are listed again only once they change");
        bodies.resting_listed = false;
        bodies.gather(&mut [], &movers, std::slice::from_ref(&prop));
        assert_eq!(bodies.list.iter().map(|body| body[12]).collect::<Vec<_>>(), [6.0]);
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
    fn a_square_page_record_lands_a_point_on_its_texel_in_the_slot_and_stores_its_height_under_the_anchor() {
        let light = low_sun();
        let [right, up, toward] = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| light * axis);
        let square = place_squares(&sun_of(light, &[512.0]), eye_over(light, Vec2::new(256.0, -128.0), 40.0), &[None; SUN_SQUARES])[0].unwrap();
        let (size, corner) = ((8192, 4096), (1024, 640));
        let place = slot_place(corner, size);
        for (mip, [a, b, along]) in [(0, [300.0, -100.0, 50.0]), (1, [-200.0, 300.0, -900.0]), (2, [700.0, 250.0, 4000.0])] {
            let point = a * right + b * up + along * toward;
            let coord = square.uv(point) * (PAGE_CONTENT * pages_across(SQUARE_LEVELS, mip)) as f32;
            let page = (coord / PAGE_CONTENT as f32).floor();
            let key = PageKey { lamp: 0, face: 0, mip, x: page.x as u16, y: page.y as u16 };
            let record = page_record(PageView::Square(square), (key, SQUARE_LEVELS), place);
            let row = |at: usize| Vec4::from_array(record[at]);
            let (from_lamp, crop) = (point - row(3).truncate(), row(5));
            let along = from_lamp.dot(row(2).truncate()) + row(2).w;
            let clip = (Vec2::new(from_lamp.dot(row(0).truncate()), from_lamp.dot(row(1).truncate())) - Vec2::new(crop.y, crop.z) * along) * crop.x;
            let [x, y] = in_atlas([clip.x, clip.y, along], place);
            let texel = Vec2::new((x + 1.0) * 0.5 * size.0 as f32, (1.0 - y) * 0.5 * size.1 as f32);
            let expected = Vec2::new(corner.0 as f32, corner.1 as f32) + PAGE_APRON as f32 + coord - page * PAGE_CONTENT as f32;
            assert!(texel.distance(expected) < 2e-2, "mip {mip}: {texel} against {expected}");
            assert_eq!(row(4).z, 0.5, "every caster along the light is drawn");
            let stored = from_lamp.y * row(3).w;
            assert!((stored - (0.0 - point.y) / SQUARE_DEPTH_UNITS).abs() < 1e-7, "the height under the anchor, at 0 for an eye 40 up: {stored}");
        }
    }

    #[test]
    fn casts_of_one_draw_sit_together_in_plan_order_over_consecutive_records() {
        let casts: Vec<Cast> = [2, 1, 2, 1, 3].into_iter().zip(0..).map(|(draw, page)| Cast { draw, page, body: 10 + page }).collect();
        let (mut records, mut runs) = (Vec::new(), Vec::new());
        group_casts(&casts, 5, &mut records, &mut runs);
        assert_eq!(records, [[1, 11], [3, 13], [0, 10], [2, 12], [4, 14]]);
        assert_eq!(runs, [Run { draw: 1, page: 0, instances: 0..2 }, Run { draw: 2, page: 0, instances: 2..4 }, Run { draw: 3, page: 0, instances: 4..5 }]);
    }

    #[test]
    fn a_resting_prop_casts_into_each_drawn_page_it_reaches_and_one_still_loading_hands_on_its_box_once_it_casts() {
        let caster = MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::IDENTITY, joints: None, mover: 0, cut: None };
        let mut entities = [1, 2].map(|raw| bevy::ecs::prelude::Entity::from_raw_u32(raw).unwrap());
        entities.sort_unstable();
        let prop = |entity, x: f32| RestingProp { entity, caster: caster.clone(), center: Vec3::new(x, 0.0, 200.0), half: Vec3::splat(6.0), light: PropLight::Unlit };
        let props = [prop(entities[0], 0.0), prop(entities[1], 5000.0)];
        let page = |lamp: u32, x: u16| PageDraw { slot: 0, key: PageKey { lamp, face: 4, mip: 0, x, y: 1 }, levels: 2 };
        let pages = [page(0, 1), page(0, 0), page(1, 1)];
        let lamp_at = |lamp: u32| Some(PageView::Lamp { at: Vec3::new(1000.0 * lamp as f32, 0.0, 0.0), radius: 600.0 });
        let (mut casts, mut retry, mut near) = (Vec::new(), RestingRetry::default(), FxHashMap::default());
        let all = |lamp: u32, prop: &RestingProp| prop.center.distance(Vec3::new(1000.0 * lamp as f32, 0.0, 0.0)) < 600.0 + prop.half.length();
        resting_casts(&pages, &props, (lamp_at, all), |_| Resolved::Draw(3), (&mut casts, &mut retry, &mut near));
        assert_eq!(casts, [Cast { draw: 3, page: 0, body: 0 }, Cast { draw: 3, page: 1, body: 0 }], "into the first two pages' records");
        assert!(retry.waiting.is_empty() && retry.ready.is_empty());
        casts.clear();
        resting_casts(&pages, &props, (lamp_at, all), |_| Resolved::Waiting, (&mut casts, &mut retry, &mut near));
        assert!(casts.is_empty() && retry.waiting.iter().eq([&props[0].entity]));
        resting_casts(&[], &props, (lamp_at, all), |_| Resolved::Waiting, (&mut casts, &mut retry, &mut near));
        assert!(retry.waiting.iter().eq([&props[0].entity]) && retry.ready.is_empty(), "a prop stuck loading draws no page again");
        resting_casts(&[], &props, (lamp_at, all), |_| Resolved::Never, (&mut casts, &mut retry, &mut near));
        assert!(retry.waiting.is_empty() && retry.ready.is_empty(), "a prop that loads to cast nothing draws no page again");
        resting_casts(&pages, &props, (lamp_at, all), |_| Resolved::Waiting, (&mut casts, &mut retry, &mut near));
        resting_casts(&[], &props, (lamp_at, all), |_| Resolved::Draw(3), (&mut casts, &mut retry, &mut near));
        assert!(retry.waiting.is_empty() && retry.ready == [(props[0].center, props[0].half)]);
        retry.ready.clear();
        resting_casts(&pages, &props, (lamp_at, |_, _| false), |_| Resolved::Draw(3), (&mut casts, &mut retry, &mut near));
        assert!(casts.is_empty() && retry.waiting.is_empty(), "a prop no lamp lights casts into no page");
    }

    #[test]
    fn the_shader_reads_records_of_the_written_sizes() {
        assert_eq!(shader_const(SHADER, "PAGE_BYTES"), PAGE_SIZE as f64);
        assert_eq!(shader_const(SHADER, "BODY_BYTES"), BODY_SIZE as f64);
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
        let layout = PageLayout::new(0..u32::MAX, 0, &[Some(600.0); 2], 0).unwrap();
        let lamp_at = |lamp: u32| Some(PageView::Lamp { at: Vec3::new(1000.0 * lamp as f32, 0.0, 0.0), radius: 600.0 });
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
                    words.push((layout.word(key).unwrap(), key));
                }
            }
        }
        words.sort_unstable();
        let read = ReadPages::new(&words);
        let mut plan = OverlayPlan::default();
        plan.plan(lit, &layout, lamp_at, &read, Vec3::ZERO, usize::MAX);
        let planned = &plan.overlays;
        assert!(planned.iter().all(|overlay| overlay.key.face == 4 && overlay.key.x == pages_across(levels, overlay.key.mip) as u16 / 2));
        assert_eq!(planned.iter().filter(|overlay| overlay.key.lamp == 0).count(), usize::from(levels), "the centre page at every mip, finest included");
        assert!(planned.iter().filter(|overlay| overlay.key.lamp == 0).all(|overlay| plan.movers(overlay) == [0, 1]));
        assert!(planned.iter().any(|overlay| overlay.key.lamp == 1 && plan.movers(overlay) == [2]));
        plan.plan(lit, &layout, lamp_at, &ReadPages::default(), Vec3::ZERO, usize::MAX);
        assert!(plan.overlays.is_empty());
        plan.plan(lit, &layout, lamp_at, &read, Vec3::ZERO, usize::from(levels));
        assert!(plan.overlays.len() == usize::from(levels) && plan.overlays.iter().all(|overlay| overlay.key.lamp == 0 && plan.movers(overlay) == [0, 1]), "movers on pages already overlaid join them");
        plan.plan(lit, &layout, lamp_at, &read, Vec3::ZERO, usize::from(levels) - 1);
        assert!(plan.overlays.is_empty(), "a shadow that does not fit whole gets no page");
        let second = [MoverLit { rank: 1, ..pair(0, 1, Vec3::new(1000.0, 0.0, 100.0)) }, pair(1, 0, near)];
        plan.plan(second, &layout, lamp_at, &read, Vec3::new(1000.0, 0.0, 0.0), usize::from(levels));
        assert!(plan.overlays.len() == usize::from(levels) && plan.overlays.iter().all(|overlay| overlay.key.lamp == 0), "a far mover's strongest lamp goes before a near mover's second");
    }
}
