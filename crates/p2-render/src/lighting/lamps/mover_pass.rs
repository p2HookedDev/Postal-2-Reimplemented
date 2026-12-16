use std::sync::Arc;

use bevy::asset::{AssetId, Handle};
use bevy::ecs::prelude::{DetectChanges, Query, Res, ResMut, Resource, With, Without};
use bevy::image::Image;
use bevy::math::{Mat4, Vec2, Vec3, Vec4};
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
use bevy::render::texture::GpuImage;
use bevy::render::view::ExtractedView;
use bevy::shader::{Shader, ShaderDefVal};
use rustc_hash::FxHashMap;

use super::{LAMP_SHADOW_SPAN, LampAtlas};
use super::atlas::{FACE_AXES, LampBake, LampCasters, MaskedRange, NEAR, SunNear, eye_fade};
use crate::world::world_pass::WorldSeenZones;
use super::cube_atlas::{SMALLEST_SIDE, Shelves, Tile, held_side, mover_radius, place_all, screen_radius, sphere_in_view};
use super::movers::{MoverCaster, MoverCasts};
use super::resting::{PropLight, RestingProp, RestingProps};
use super::book::SquareRecord;
use super::sun_squares::{ALL_SQUARES, GIANT_REACH, GIANT_WIDTHS, GIANTS, SKY_SQUARE, SUN_SQUARES, Square, SunLight, place_squares};
use crate::gpu::shaders::ShaderDef;
use crate::gpu::stage_encoder::{Prepared, StageEncoder};
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

pub(super) const FILE: &str = "mover_caster.wesl";
const MOVER_CASTER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "lamp shadow atlas";
const FRAGMENT: &str = "fragment";
const MASKED_FRAGMENT: &str = "masked_fragment";

const PAGE_SIZE: u64 = 96;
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

/// How a tile is placed in the atlas: a viewport and scissor per tile, or clip distances that let every tile of one
/// mesh draw as one instanced call over the whole target.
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
}

/// The static casters wait this many frames for their masked textures before going up without the ones still loading.
const STATIC_WAIT_FRAMES: u32 = 240;

#[derive(Resource, Default)]
pub(super) struct CasterShare {
    layouts: Option<CasterLayouts>,
    statics: Option<StaticCasters>,
    waited: u32,
    image_groups: FxHashMap<AssetId<Image>, (TextureViewId, BindGroup)>,
    empty_group: Option<BindGroup>,
    pipelines: [FxHashMap<MeshVertexBufferLayoutRef, Option<CachedRenderPipelineId>>; 4],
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

fn static_draws<'a>(bake: &'a LampBake, (casters, face): (&'a LampCasters, usize), statics: &'a StaticCasters, (solid, masked): (&'a RenderPipeline, &'a RenderPipeline)) -> impl Iterator<Item = CasterDraw<'a>> {
    let indices = casters.faces[face]..casters.faces[face + 1];
    let solid = (!indices.is_empty()).then_some(CasterDraw { pipeline: solid, skin: Skin::Rigid, image: None, vertices: (&statics.vertices, 0..0), indices: Some((&statics.indices, IndexFormat::Uint32, indices)) });
    let ranges: &[MaskedRange] = bake.masked_of(casters);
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

fn follow_static(statics: &mut Option<StaticCasters>, waited: &mut u32, bake: &Arc<LampBake>, images: &RenderAssets<GpuImage>, device: &RenderDevice) {
    let key = Arc::as_ptr(bake).addr();
    if statics.as_ref().is_some_and(|casters| casters.bake == key) {
        return;
    }
    *waited += 1;
    let unloaded = bake.masked_images.iter().any(|image| images.get(image).is_none());
    if *waited < STATIC_WAIT_FRAMES && unloaded {
        return;
    }
    *waited = 0;
    let buffer = |label: &'static str, contents: &[u8], usage: BufferUsages| device.create_buffer_with_data(&BufferInitDescriptor { label: Some(label), contents, usage });
    *statics = Some(StaticCasters {
        bake: key,
        vertices: buffer("lamp static vertices", bytemuck::cast_slice(&bake.vertices), BufferUsages::VERTEX),
        indices: buffer("lamp static indices", bytemuck::cast_slice(&bake.indices), BufferUsages::INDEX),
        masked: (!bake.masked_vertices.is_empty()).then(|| buffer("lamp static masked vertices", bytemuck::cast_slice(&bake.masked_vertices), BufferUsages::VERTEX)),
    });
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

/// A window's depths start at the eye's distance, where R16F is finest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PageView {
    Lamp { at: Vec3, radius: f32 },
    Square(Square),
    Window { at: Vec3, radius: f32, face: u8, center: Vec2, width: f32, depths: Vec2 },
}

impl PageView {
    pub(super) fn rect(&self, face: u8, center: Vec3, half: Vec3) -> Option<[f32; 4]> {
        match self {
            Self::Lamp { at, .. } => box_rect(center - *at, half, usize::from(face)),
            Self::Square(square) => square.rect(center, half),
            Self::Window { at, face, center: middle, width, .. } => {
                let [u0, v0, u1, v1] = box_rect(center - *at, half, usize::from(*face))?;
                let [u0, v0, u1, v1] = [u0 - middle.x, v0 - middle.y, u1 - middle.x, v1 - middle.y].map(|edge| edge / width + 0.5);
                (u0 < 1.0 && u1 > 0.0 && v0 < 1.0 && v1 > 0.0).then(|| [u0, v0, u1, v1].map(|edge| edge.clamp(0.0, 1.0)))
            }
        }
    }
}

fn upload_records<'g>(
    (device, queue, layout): (&RenderDevice, &RenderQueue, &BindGroupLayout),
    (pages, body_records, casts, group): (&mut Option<(Buffer, ())>, &mut Option<(Buffer, ())>, &mut Option<(Buffer, ())>, &'g mut Option<([BufferId; 3], BindGroup)>),
    (page_list, bodies, resting): (&[[[f32; 4]; 6]], &mut Bodies, usize),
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

/// The scale and offset that move a tile's clip position into its `side`-texel square at `corner` of a `size` target:
/// `xy * place.xy + w * place.zw`, rows from the top as a viewport places them.
fn slot_place((x, y): (u32, u32), side: u32, (width, height): (u32, u32)) -> [f32; 4] {
    let (page, width, height) = (side as f32, width as f32, height as f32);
    [page / width, page / height, (2.0 * x as f32 + page) / width - 1.0, 1.0 - (2.0 * y as f32 + page) / height]
}

fn page_record(view: PageView, face: u8, place: [f32; 4]) -> [[f32; 4]; 6] {
    let lamp_rows = |at: Vec3, radius: f32, face: u8| {
        let depth_a = radius / (radius - NEAR).max(1.0);
        let [right, up, axis] = FACE_AXES[usize::from(face)].map(|[a, b, c]| [a, b, c, 0.0]);
        [right, up, axis, at.extend(1.0 / radius).to_array(), [0.0, depth_a, -NEAR * depth_a, 0.0]]
    };
    let [right, up, axis, at, depth] = match view {
        PageView::Lamp { at, radius } => lamp_rows(at, radius, face),
        PageView::Square(square) => square.page_rows(),
        // The face seen through its window: clip x and y move by the middle and grow by the width, x `(x - c w) / s`.
        PageView::Window { at, radius, face, center, width, depths } => {
            let [right, up, axis, _, depth] = lamp_rows(at, radius, face);
            let (at, depth) = (at.extend(1.0 / depths.y).to_array(), [depth[0], depth[1], depth[2], depths.x]);
            let middle = Vec2::new(2.0 * center.x - 1.0, 1.0 - 2.0 * center.y);
            let shifted = |row: [f32; 4], by: f32| (Vec4::from(row) - by * Vec4::from(axis)) / width;
            [shifted(right, middle.x).to_array(), shifted(up, middle.y).to_array(), axis, at, depth]
        }
   };
    [right, up, axis, at, depth, place]
}

/// Its middle on whole texels, so its texels hold the same rays as it moves.
fn giant_window(at: Vec3, radius: f32, eye: Vec3, world: f32, tile: u32, was: Option<PageView>) -> Option<PageView> {
    let toward = eye - at;
    let face = cube_face(toward);
    let [right, up, axis] = FACE_AXES[usize::from(face)].map(Vec3::from);
    let along = toward.dot(axis);
    if along <= NEAR {
        return None;
    }
    let seen = Vec2::new(toward.dot(right), -toward.dot(up)) / along * 0.5 + 0.5;
    let width = (world / (2.0 * along)).min(1.0).log2().floor().exp2();
    let distance = toward.length();
    if let Some(PageView::Window { face: held, center, width: held_width, depths, .. }) = was
        && (held, held_width) == (face, width)
        && (seen - center).abs().max_element() < 0.25 * width
        && (distance - depths.x).abs() < 0.5 * world
    {
        return was;
    }
    let texel = width / tile as f32;
    let center = ((seen / texel).round() * texel).clamp(Vec2::splat(width / 2.0), Vec2::splat(1.0 - width / 2.0));
    Some(PageView::Window { at, radius, face, center, width, depths: Vec2::new(distance, 2.0 * world) })
}

fn cube_face(from_lamp: Vec3) -> u8 {
    let m = from_lamp.abs();
    if m.x >= m.y && m.x >= m.z {
        return if from_lamp.x > 0.0 { 0 } else { 1 };
    }
    if m.y >= m.z {
        return if from_lamp.y > 0.0 { 2 } else { 3 };
    }
    if from_lamp.z > 0.0 { 4 } else { 5 }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tiled {
    Still,
    Movers,
}

/// Mirrors `giant_shadow` of `lamp_tiles.wesl`.
fn giant_tile(at: usize, sun_side: u32, tiled: Tiled) -> (u32, u32) {
    let slot = 2 * (at - SUN_SQUARES) as u32 + u32::from(tiled == Tiled::Movers);
    (slot % 4 * sun_side, sun_side * 5 / 2 + slot / 4 * sun_side)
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

#[expect(clippy::too_many_arguments, reason = "one render pass, its target and everything it binds")]
fn draw_pages(
    encoder: &mut CommandEncoder,
    device: &RenderDevice,
    target: &GpuImage,
    clear: &RenderPipeline,
    (placing, corners, sides): (Placing, &[(u32, u32)], &[u32]),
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
    let aim_at = |pass: &mut TrackedRenderPass, page: usize| {
        let ((x, y), side) = (corners[page], sides[page]);
        pass.set_viewport(x as f32, y as f32, side as f32, side as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, side, side);
    };
    pass.set_render_pipeline(clear);
    pass.set_bind_group(0, records, &[]);
    match placing {
        Placing::Viewports => {
            for page in 0..corners.len() {
                aim_at(&mut pass, page);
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
            aim_at(&mut pass, run.page as usize);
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

const CUBE_TEXELS_A_FRAME: u64 = 6 * 2048 * 2048;
/// A lamp's face side over its sphere's size on screen: a texel about half a pixel, so an edge shows no steps and a
/// lamp changing side changes no texel that shows.
const OVERSAMPLE: f32 = 2.0;
/// The first frames of a map draw every face waiting, as the loading screen covers them.
const CUBE_LOADING_FRAMES: u32 = 30;
/// In half level square sides; mirrors `atlas_sky` of `lamp_tiles.wesl`.
const SKY_TILE: (u32, u32) = (4, 7);
/// Four to a row in two rows, at most 4096; mover tiles, half as wide, fill the row under them.
pub(super) fn sun_tile_side(width: u32) -> u32 {
    (1 << (width / 4).max(1).ilog2()).min(4096)
}

#[derive(Resource, Default)]
pub(super) struct CubeAtlasState {
    bake: usize,
    band: (u32, u32, u32),
    frames: u32,
    shelves: Option<Shelves>,
    held: Vec<(u32, Tile)>,
    sides: FxHashMap<u32, (u32, u32)>,
    waiting: Vec<(u32, u8, Tile)>,
    drawn: FxHashMap<u32, u8>,
    pub(super) published: FxHashMap<u32, Tile>,
    tally: (usize, [usize; 5]),
    page_records: Option<(Buffer, ())>,
    body_records: Option<(Buffer, ())>,
    cast_records: Option<(Buffer, ())>,
    records_group: Option<([BufferId; 3], BindGroup)>,
    bodies: Bodies,
    joints: Option<(Buffer, BindGroup)>,
    shaded: FxHashMap<u32, u8>,
    retry: Vec<(u32, u8, Tile)>,
    sun: [Option<PageView>; ALL_SQUARES],
    sun_near: [SunNear; ALL_SQUARES],
    sun_ranges: Vec<(Option<usize>, std::ops::Range<u32>)>,
    pub(super) sun_drawn: u32,
    sun_side: u32,
    sun_movers: u32,
    sun_retry: u32,
    squares: [Option<PageView>; ALL_SQUARES],
    giants_wanted: Vec<u32>,
    giants: [Option<u32>; GIANTS],
    seen: FxHashMap<u32, u32>,
    replaced: Vec<u32>,
}

impl CubeAtlasState {
    pub(super) fn square_records(&self) -> [SquareRecord; ALL_SQUARES] {
        std::array::from_fn(|at| match self.squares[at].filter(|_| self.sun_drawn & 1 << at != 0) {
            Some(PageView::Square(square)) => square.record(),
            Some(PageView::Window { face, center, width, depths, .. }) => SquareRecord { right: center.extend(width), middle_x: f32::from(face), up: depths.extend(0.0), levels: 1, ..SquareRecord::default() },
            _ => SquareRecord::default(),
        })
    }

    pub(super) fn sun_tiles(&self) -> (u32, u32) {
        (self.sun_drawn | self.sun_side << 12, self.giants[0].map_or(0, |lamp| lamp + 1))
    }

    fn start(&mut self, bake: usize, band: (u32, u32, u32), largest: u32) {
        *self = Self { bake, band, shelves: Some(Shelves::new(band.1, band.0, band.2, largest)), ..std::mem::take(self) };
        (self.frames, self.held, self.sides, self.waiting, self.drawn, self.published, self.seen) = Default::default();
        (self.bodies, self.shaded, self.retry, self.sun, self.sun_drawn, self.sun_movers, self.sun_retry, self.giants) = Default::default();
    }

    /// A lamp given a new block keeps showing its old tile until its six faces are drawn.
    fn pick(&mut self, bake: &LampBake, view: &ExtractedView, top: u32, shading: &[(u32, Vec3)], (zones, seen): (&[[u32; 8]], [u32; 8])) {
        let eye = view.world_from_view.translation();
        let (proj_y, height) = (view.clip_from_view.y_axis.y, view.viewport.w as f32);
        let mut asked: FxHashMap<u32, f32> = FxHashMap::default();
        for &(lamp, mover) in shading {
            let Some(casters) = bake.casters(lamp) else { continue };
            let radius = mover_radius(eye, Vec3::from(casters.position), mover, proj_y, height, NEAR);
            asked.entry(lamp).and_modify(|most| *most = most.max(radius)).or_insert(radius);
        }
        let clip_from_world = view.clip_from_world.unwrap_or_else(|| view.clip_from_view * view.world_from_view.to_matrix().inverse());
        let mut wanted: Vec<(f32, u32, u32)> = Vec::new();
        let mut unseen: Vec<(u32, u32, u32)> = Vec::new();
        for (lamp, &(position, radius)) in (0u32..).zip(bake.places()) {
            let Some(casters) = bake.casters(lamp).filter(|_| bake.shadow_owner(lamp) == lamp) else { continue };
            let zoned = zones.get(lamp as usize).is_none_or(|mask| mask.iter().zip(&seen).any(|(lamp_bits, seen_bits)| lamp_bits & seen_bits != 0));
            let (side, frames) = self.sides.get(&lamp).copied().unwrap_or((0, 0));
            if !zoned || eye_fade(position, radius, eye) <= 0.0 || !sphere_in_view(clip_from_world, Vec3::from(casters.position), casters.radius) {
                if side > 0 {
                    unseen.push((self.seen.get(&lamp).copied().unwrap_or(0), lamp, side));
                }
                continue;
            }
            self.seen.insert(lamp, self.frames);
            let at = Vec3::from(casters.position);
            let radius_on_screen = screen_radius(eye, at, casters.radius, proj_y, height, NEAR).max(asked.get(&lamp).copied().unwrap_or(0.0));
            wanted.push((radius_on_screen, lamp, held_side(side, OVERSAMPLE * radius_on_screen, top, frames)));
        }
        // The largest on screen first: a lamp whose sphere fills the view outranks a small fill lamp nearer the eye.
        wanted.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        // Out of sight a lamp keeps its tile, last in rank, while the band has room, the last seen first: turning back
        // draws nothing again, and a lamp only loses its tile to one in sight.
        let room = self.shelves.as_ref().map_or(0, Shelves::slots).saturating_sub(wanted.len());
        unseen.sort_unstable_by_key(|&(seen, ..)| std::cmp::Reverse(seen));
        wanted.extend(unseen.into_iter().take(room).map(|(_, lamp, side)| (0.0, lamp, side)));
        self.sides.retain(|lamp, _| wanted.iter().any(|&(_, want, _)| want == *lamp));
        for &(_, lamp, side) in &wanted {
            let held = self.sides.entry(lamp).or_insert((side, 0));
            *held = if held.0 == side { (side, held.1 + 1) } else { (side, 0) };
        }
        self.giants_wanted = wanted.iter().map(|&(_, lamp, _)| lamp).filter(|&lamp| bake.casters(lamp).is_some_and(|casters| casters.radius >= GIANT_REACH)).take(GIANTS).collect();
        let list: Vec<(u32, u32)> = wanted.iter().map(|&(_, lamp, side)| (lamp, side)).collect();
        let Some(shelves) = self.shelves.as_mut() else { return };
        // A lamp placed anew is unpublished until its six faces are drawn: its old block may already hold another lamp's.
        // One that cast a shadow until now goes first, so its new tier takes its place the same frame.
        self.replaced.clear();
        for (lamp, tile) in place_all(shelves, &mut self.held, &list) {
            let shadowed = self.published.remove(&lamp).is_some();
            if shadowed {
                self.replaced.push(lamp);
            }
            self.drawn.insert(lamp, 0);
            self.waiting.retain(|&(waits, ..)| waits != lamp);
            let faces = (0..6u8).map(|face| (lamp, face, tile));
            if shadowed {
                self.waiting.splice(0..0, faces);
            } else {
                self.waiting.extend(faces);
            }
        }
        let held = &self.held;
        let by_side = [2048, 1024, 512, 256, 128].map(|side| held.iter().filter(|(_, tile)| tile.side == side).count());
        let tally = (wanted.len(), by_side);
        if self.tally != tally {
            self.tally = tally;
            bevy::log::info!("cube atlas: {} lamps wanted, tiles of 2048/1024/512/256/128: {by_side:?}, {} without one", wanted.len(), wanted.len() - held.len());
        }
        self.published.retain(|lamp, _| held.iter().any(|(kept, _)| kept == lamp));
        self.waiting.retain(|&(lamp, _, tile)| held.iter().any(|&(kept, at)| kept == lamp && at == tile));
    }
}

#[expect(clippy::too_many_arguments, clippy::too_many_lines, reason = "the atlas pass, its target, the shared caster state and the one draw of static and mover faces")]
pub(super) fn draw_cube_atlas(
    atlas: Res<LampAtlas>,
    (images, meshes, allocator): (Res<RenderAssets<GpuImage>>, Res<RenderAssets<RenderMesh>>, Res<MeshAllocator>),
    (cache, device, queue): (Res<PipelineCache>, Res<RenderDevice>, Res<RenderQueue>),
    views: Query<&ExtractedView, (With<WorldCamera>, Without<ChildCamera>)>,
    mut stage: ResMut<StageEncoder<Prepared>>,
    recorder: Option<Res<DiagnosticsRecorder>>,
    mut share: ResMut<CasterShare>,
    (mut cube, movers, resting, sun, seen_zones): (ResMut<CubeAtlasState>, Res<MoverCasts>, Res<RestingProps>, Res<SunLight>, Option<Res<WorldSeenZones>>),
) {
    let cube = &mut *cube;
    // Before any early return: a change seen on a frame that draws nothing must still relist the resting bodies.
    cube.bodies.resting_listed &= !resting.is_changed();
    let CasterShare { layouts, statics, waited, image_groups, empty_group, pipelines } = &mut *share;
    let layouts = &*layouts.get_or_insert_with(|| caster_layouts(&cache, &device));
    let (Some(bake), Some(image)) = (atlas.bake.as_ref(), atlas.image.as_ref()) else {
        *statics = None;
        image_groups.clear();
        cube.start(0, (0, 0, 0), SMALLEST_SIDE);
        return;
    };
    // A bind group holds its texture alive: an older map's go with its casters.
    if statics.as_ref().is_some_and(|casters| casters.bake != Arc::as_ptr(bake).addr()) {
        image_groups.clear();
    }
    let pages_ready = layouts.pages.map(|id| cache.get_render_pipeline(id));
    let target = images.get(image);
    if target.is_some() && pages_ready.iter().all(Option::is_some) {
        follow_static(statics, waited, bake, &images, &device);
    }
    let (Some(target), [Some(clear), Some(solid), Some(masked)]) = (target, pages_ready) else { return };
    let Some(statics) = statics.as_ref().filter(|casters| casters.bake == Arc::as_ptr(bake).addr()) else { return };
    let Some(view) = views.iter().next().filter(|view| view.viewport.w > 0) else { return };
    let size = target.texture_descriptor.size;
    let sun_side = sun_tile_side(size.width);
    cube.sun_side = sun_side;
    let cube_top = sun_side * 9 / 2;
    let band = (cube_top, size.width, size.height.saturating_sub(cube_top));
    if (cube.bake, cube.band) != (Arc::as_ptr(bake).addr(), band) {
        cube.start(Arc::as_ptr(bake).addr(), band, atlas.cube_top);
    }
    cube.frames += 1;
    let shading: Vec<(u32, Vec3)> = movers.lit.iter().map(|lit| (lit.lamp, lit.center)).chain(resting.0.iter().filter_map(|prop| match prop.light {
        PropLight::Lamp(lamp) => Some((lamp, prop.center)),
        PropLight::Sun | PropLight::Unlit => None,
    })).collect();
    cube.pick(bake, view, atlas.cube_top, &shading, (&atlas.lamp_zones, seen_zones.map_or(WorldSeenZones::default().0, |seen| seen.0)));
    let eye = view.world_from_view.translation();
    let held: [Option<Square>; SUN_SQUARES] = std::array::from_fn(|at| match cube.squares[at] {
        Some(PageView::Square(square)) => Some(square),
        _ => None,
    });
    for (at, square) in place_squares(&sun, eye, &held).into_iter().enumerate() {
        cube.squares[at] = square.map(PageView::Square);
    }
    // A giant keeps its slot while wanted, so two giants trading ranks draw nothing again.
    let wanted = &cube.giants_wanted;
    let mut giants = cube.giants.map(|held| held.filter(|lamp| wanted.contains(lamp)));
    for &lamp in wanted {
        if giants.contains(&Some(lamp)) {
            continue;
        }
        if let Some(free) = giants.iter_mut().find(|slot| slot.is_none()) {
            *free = Some(lamp);
        }
    }
    cube.giants = giants;
    for slot in 0..GIANTS {
        for (level, &width) in GIANT_WIDTHS.iter().enumerate() {
            let at = SUN_SQUARES + slot * GIANT_WIDTHS.len() + level;
            let casters = cube.giants[slot].and_then(|lamp| bake.casters(lamp));
            cube.squares[at] = casters.and_then(|casters| giant_window(Vec3::from(casters.position), casters.radius, eye, width, sun_side, cube.squares[at]));
        }
    }
    // Drawn again, static casters and all, when what shades a face changed.
    let face_mask = |lamp: u32, center: Vec3, half: Vec3| {
        let Some(casters) = bake.casters(lamp) else { return 0u8 };
        let view = PageView::Lamp { at: Vec3::from(casters.position), radius: casters.radius };
        (0..6u8).filter(|&face| view.rect(face, center, half).is_some()).fold(0, |mask, face| mask | 1 << face)
    };
    let mut shaded: FxHashMap<u32, u8> = FxHashMap::default();
    for lit in movers.lit.iter().filter(|lit| cube.published.contains_key(&lit.lamp)) {
        *shaded.entry(lit.lamp).or_default() |= face_mask(lit.lamp, lit.center, lit.half);
    }
    for prop in &resting.0 {
        if let PropLight::Lamp(lamp) = prop.light
            && cube.published.contains_key(&lamp)
        {
            *shaded.entry(lamp).or_default() |= face_mask(lamp, prop.center, prop.half);
        }
    }
    let held = &cube.held;
    let mut faces: Vec<(u32, u8, Tile)> = cube.retry.drain(..).filter(|&(lamp, _, tile)| held.iter().any(|&(kept, at)| kept == lamp && at == tile)).collect();
    let mut retry = Vec::new();
    if movers.is_changed() || resting.is_changed() {
        for (&lamp, &tile) in &cube.published {
            let mask = shaded.get(&lamp).copied().unwrap_or(0) | cube.shaded.get(&lamp).copied().unwrap_or(0);
            faces.extend((0..6u8).filter(|face| mask >> face & 1 != 0).map(|face| (lamp, face, tile)));
        }
        cube.shaded = shaded;
    }
    // Whole lamps within the budget, at least one a frame: a lamp is unshadowed from its placing until its sixth face is
    // drawn, so its faces never wait across frames.
    let budget = if cube.frames <= CUBE_LOADING_FRAMES { u64::MAX } else { CUBE_TEXELS_A_FRAME };
    let mut used = 0u64;
    let mut taken: Vec<u32> = Vec::new();
    let replaced = &cube.replaced;
    cube.waiting.retain(|&(lamp, face, tile)| {
        let texels = 6 * u64::from(tile.side).pow(2);
        // A lamp that cast a shadow until it was placed anew is drawn whole this frame, budget or not: it is never unshadowed.
        if !taken.contains(&lamp) && (used == 0 || used + texels <= budget || replaced.contains(&lamp)) {
            used += texels;
            taken.push(lamp);
        }
        let take = taken.contains(&lamp);
        if take {
            faces.push((lamp, face, tile));
        }
        !take
    });
    faces.sort_unstable_by_key(|&(lamp, face, _)| (lamp, face));
    faces.dedup_by_key(|&mut (lamp, face, _)| (lamp, face));
    if faces.is_empty() && cube.sun_retry == 0 && !movers.is_changed() && !resting.is_changed() && cube.squares.iter().zip(&cube.sun).all(|(now, drawn)| now == drawn) {
        return;
    }
    let sources = Sources { meshes: &meshes, allocator: &allocator, cache: &cache, images: &images, device: &device };
    let mut kinds = Draws::new(movers.casters.len() + resting.0.len());
    let (mut page_list, mut corners, mut sides, mut runs, mut casts) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut by_mover: Vec<usize> = (0..movers.casters.len()).collect();
    by_mover.sort_unstable_by_key(|&at| (movers.casters[at].mover, at));
    for (page, &(lamp, face, tile)) in (0u32..).zip(&faces) {
        let Some(casters) = bake.casters(lamp) else { continue };
        let corner = tile.face(u32::from(face));
        let view = PageView::Lamp { at: Vec3::from(casters.position), radius: casters.radius };
        page_list.push(page_record(view, face, slot_place((corner.x, corner.y), tile.side, (size.width, size.height))));
        corners.push((corner.x, corner.y));
        sides.push(tile.side);
        for draw in static_draws(bake, (casters, usize::from(face)), statics, (solid, masked)) {
            if draw.image.is_some_and(|image| !image_group(image, &sources, layouts, image_groups)) {
                continue;
            }
            runs.push(Run { draw: kinds.list.len() as u32, page, instances: page..page + 1 });
            kinds.list.push(draw);
        }
        for lit in movers.lit.iter().filter(|lit| lit.lamp == lamp && view.rect(face, lit.center, lit.half).is_some()) {
            let first = by_mover.partition_point(|&at| movers.casters[at].mover < lit.mover);
            let count = by_mover[first..].partition_point(|&at| movers.casters[at].mover == lit.mover);
            for &at in &by_mover[first..first + count] {
                match kinds.of(at, &movers.casters[at], &sources, layouts, pipelines, image_groups) {
                    Resolved::Draw(draw) => casts.push(Cast { draw, page, body: at as u32 }),
                    Resolved::Waiting | Resolved::Unknown => retry.push((lamp, face, tile)),
                    Resolved::Never => {}
                }
            }
        }
    }
    let mut sun_props = Vec::new();
    let squares = cube.squares;
    for (at, square) in squares.iter().enumerate() {
        let bit = 1 << at;
        let Some(view) = *square else {
            cube.sun[at] = None;
            cube.sun_drawn &= !bit;
            continue;
        };
        let mut tile = |corner: (u32, u32), side: u32, page_list: &mut Vec<_>| {
            page_list.push(page_record(view, 0, slot_place(corner, side, (size.width, size.height))));
            corners.push(corner);
            sides.push(side);
            page_list.len() as u32 - 1
        };
        let moved = cube.sun[at] != Some(view);
        if moved {
            let page = match at {
                SKY_SQUARE => tile((SKY_TILE.0 * sun_side / 2, SKY_TILE.1 * sun_side / 2), sun_side / 2, &mut page_list),
                at if at > SKY_SQUARE => tile(giant_tile(at, sun_side, Tiled::Still), sun_side, &mut page_list),
                at => tile((at as u32 % 4 * sun_side, at as u32 / 4 * sun_side), sun_side, &mut page_list),
            };
            match view {
                PageView::Square(square) => {
                    bake.sun_near(|center, half| square.rect(center, half).is_some(), &mut cube.sun_near[at]);
                    bake.sun_ranges(&cube.sun_near[at], |center, half| square.rect(center, half).is_some(), &mut cube.sun_ranges);
                    for (group, vertices) in cube.sun_ranges.iter().cloned() {
                        let draw = match (group, &statics.masked) {
                            (None, _) => CasterDraw { pipeline: solid, skin: Skin::Rigid, image: None, vertices: (&statics.vertices, vertices), indices: None },
                            (Some(group), Some(buffer)) if image_group(bake.masked_images[group].id(), &sources, layouts, image_groups) => {
                                CasterDraw { pipeline: masked, skin: Skin::Rigid, image: Some(bake.masked_images[group].id()), vertices: (buffer, vertices), indices: None }
                            }
                            _ => continue,
                        };
                        runs.push(Run { draw: kinds.list.len() as u32, page, instances: page..page + 1 });
                        kinds.list.push(draw);
                    }
                }
                PageView::Window { face, .. } => {
                    let casters = cube.giants[(at - SUN_SQUARES) / GIANT_WIDTHS.len()].and_then(|lamp| bake.casters(lamp));
                    for draw in casters.into_iter().flat_map(|casters| static_draws(bake, (casters, usize::from(face)), statics, (solid, masked))) {
                        if draw.image.is_some_and(|image| !image_group(image, &sources, layouts, image_groups)) {
                            continue;
                        }
                        runs.push(Run { draw: kinds.list.len() as u32, page, instances: page..page + 1 });
                        kinds.list.push(draw);
                    }
                }
                PageView::Lamp { .. } => {}
            }
            cube.sun[at] = Some(view);
            cube.sun_drawn |= bit;
        }
        if at == SKY_SQUARE {
            continue;
        }
        let giant = (at > SKY_SQUARE).then(|| cube.giants[(at - SUN_SQUARES) / GIANT_WIDTHS.len()]).flatten();
        let light = giant.map_or(PropLight::Sun, PropLight::Lamp);
        let shading: Vec<u32> = match giant {
            Some(lamp) => movers.lit.iter().filter(|lit| lit.lamp == lamp && view.rect(0, lit.center, lit.half).is_some()).map(|lit| lit.mover).collect(),
            None => (0u32..).zip(&movers.boxes).filter(|&(mover, &(center, half))| movers.sunlit.get(mover as usize) == Some(&true) && view.rect(0, center, half).is_some()).map(|(mover, _)| mover).collect(),
        };
        let props: Vec<usize> = resting.0.iter().enumerate().filter(|(_, prop)| prop.light == light && view.rect(0, prop.center, prop.half).is_some()).map(|(at, _)| at).collect();
        let holds = !shading.is_empty() || !props.is_empty();
        if !(moved || cube.sun_retry & bit != 0 || (movers.is_changed() || resting.is_changed()) && (holds || cube.sun_movers & bit != 0)) {
            continue;
        }
        let page = if at > SKY_SQUARE { tile(giant_tile(at, sun_side, Tiled::Movers), sun_side, &mut page_list) } else { tile((at as u32 * sun_side / 2, 2 * sun_side), sun_side / 2, &mut page_list) };
        cube.sun_retry &= !bit;
        for mover in shading {
            let first = by_mover.partition_point(|&caster| movers.casters[caster].mover < mover);
            let count = by_mover[first..].partition_point(|&caster| movers.casters[caster].mover == mover);
            for &caster in &by_mover[first..first + count] {
                match kinds.of(caster, &movers.casters[caster], &sources, layouts, pipelines, image_groups) {
                    Resolved::Draw(draw) => casts.push(Cast { draw, page, body: caster as u32 }),
                    Resolved::Waiting | Resolved::Unknown => cube.sun_retry |= bit,
                    Resolved::Never => {}
                }
            }
        }
        sun_props.extend(props.into_iter().map(|prop| (page, at, prop)));
        cube.sun_movers = if holds { cube.sun_movers | bit } else { cube.sun_movers & !bit };
    }    let mover_casts = casts.len();
    for (page, &(lamp, face, tile)) in (0u32..).zip(&faces) {
        let Some(casters) = bake.casters(lamp) else { continue };
        let view = PageView::Lamp { at: Vec3::from(casters.position), radius: casters.radius };
        for (at, prop) in resting.0.iter().enumerate().filter(|(_, prop)| prop.light == PropLight::Lamp(lamp) && view.rect(face, prop.center, prop.half).is_some()) {
            match kinds.of(movers.casters.len() + at, &prop.caster, &sources, layouts, pipelines, image_groups) {
                Resolved::Draw(draw) => casts.push(Cast { draw, page, body: at as u32 }),
                Resolved::Waiting | Resolved::Unknown => retry.push((lamp, face, tile)),
                Resolved::Never => {}
            }
        }
    }
    for (page, square, at) in sun_props {
        match kinds.of(movers.casters.len() + at, &resting.0[at].caster, &sources, layouts, pipelines, image_groups) {
            Resolved::Draw(draw) => casts.push(Cast { draw, page, body: at as u32 }),
            Resolved::Waiting | Resolved::Unknown => cube.sun_retry |= 1 << square,
            Resolved::Never => {}
        }
    }
    retry.dedup();
    cube.retry = retry;
    cube.bodies.gather(&mut casts[..mover_casts], &movers, &resting.0);
    let mut records = Vec::new();
    match layouts.placing {
        Placing::Viewports => {
            records.extend(casts.iter().map(|cast| [cast.page, cast.body]));
            runs.extend(casts.iter().zip(0..).map(|(cast, at)| Run { draw: cast.draw, page: cast.page, instances: at..at + 1 }));
        }
        Placing::ClipDistances => group_casts(&casts, kinds.list.len(), &mut records, &mut runs),
    }
    let layout = cache.get_bind_group_layout(&layouts.caster);
    let group = upload_records((&device, &queue, &layout), (&mut cube.page_records, &mut cube.body_records, &mut cube.cast_records, &mut cube.records_group), (&page_list, &mut cube.bodies, resting.0.len()), &records);
    let joint_group = if kinds.list.iter().any(|draw| draw.skin == Skin::Skinned) {
        let joint_layout = cache.get_bind_group_layout(&layouts.joints);
        let (joint_buffer, group) = kept(&mut cube.joints, &device, "cube atlas joints", (size_of_val(&cube.bodies.joints[..]) as u64).max(JOINT_SIZE), BufferUsages::STORAGE, |buffer| {
            device.create_bind_group(None, &joint_layout, &BindGroupEntries::single(buffer.as_entire_binding()))
        });
        queue.write_buffer(joint_buffer, 0, bytemuck::cast_slice(&cube.bodies.joints));
        Some(group)
    } else {
        None
    };
    let empty = empty_group.get_or_insert_with(|| device.create_bind_group(None, &cache.get_bind_group_layout(&layouts.empty), &[]));
    let (encoder, recorder) = (stage.encoder(&device), recorder.as_deref());
    let span = recorder.time_span(encoder, LAMP_SHADOW_SPAN);
    draw_pages(encoder, &device, target, clear, (layouts.placing, &corners, &sides), (&kinds.list, &runs), group, joint_group, (empty, image_groups));
    span.end(encoder);
    for &(lamp, face, tile) in &faces {
        let drawn = cube.drawn.entry(lamp).or_insert(0);
        *drawn |= 1 << face;
        if *drawn == 0x3f {
            cube.published.insert(lamp, tile);
        }
    }
}#[cfg(test)]
mod tests {
    use bevy::math::{Mat4, Vec2, Vec4};

    use super::*;
    #[test]
    fn a_giant_window_holds_a_mover_inside_it_and_not_one_off_it() {
        let (at, mover, half) = (Vec3::new(-760.7, -13393.5, -14153.4), Vec3::new(8401.0, -20449.7, -9153.2), Vec3::splat(70.0));
        let window = |center: Vec2, width: f32| PageView::Window { at, radius: 250_025.0, face: 0, center, width, depths: Vec2::new(5243.0, 16384.0) };
        assert!(window(Vec2::new(0.3086, 0.8216), 0.25).rect(0, mover, half).is_some(), "the widest window holds the mover");
        assert!(window(Vec2::new(0.3086, 0.8216), 0.015_625).rect(0, mover, half).is_none(), "the finest window is far off it");
        assert!(window(Vec2::new(0.227, 0.885), 0.015_625).rect(0, mover, half).is_some(), "a fine window over it holds it");
    }    use crate::lighting::lamps::sun_squares::{SQUARE_DEPTH_UNITS, eye_over, low_sun, place_squares, sun_of};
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
    fn a_tile_record_holds_the_faces_view_and_its_placing_and_a_body_record_the_casters_transform_cutoff_and_first_joint() {
        let page = page_record(PageView::Lamp { at: Vec3::new(1.0, 2.0, 3.0), radius: 108.0 }, 4, [0.25, 0.5, -0.75, 0.125]);
        assert_eq!(size_of_val(&page), PAGE_SIZE as usize);
        let page = page.as_flattened();
        assert_eq!(&page[..12], FACE_AXES[4].map(|[a, b, c]| [a, b, c, 0.0]).as_flattened());
        assert_eq!(page[12..16], [1.0, 2.0, 3.0, 1.0 / 108.0]);
        assert_eq!(page[20..24], [0.25, 0.5, -0.75, 0.125]);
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
    fn a_tiles_corners_land_on_its_place_in_the_target() {
        const SIDE: u32 = 128;
        let (width, height) = (8192, 4096);
        for (x, y) in [(0, 0), (128, 3840), (8064, 1024)] {
            let place = slot_place((x, y), SIDE, (width, height));
            for w in [1.0, 37.5] {
                for ([u, v], (column, row)) in [([-1.0, 1.0], (x, y)), ([1.0, -1.0], (x + SIDE, y + SIDE))] {
                    let [ndc_x, ndc_y] = in_atlas([u * w, v * w, w], place);
                    let (at_x, at_y) = ((ndc_x + 1.0) * 0.5 * width as f32, (1.0 - ndc_y) * 0.5 * height as f32);
                    assert!((at_x - column as f32).abs() < 1e-2 && (at_y - row as f32).abs() < 1e-2, "{x} {y} {w}: {at_x} {at_y}");
                }
            }
        }
    }

    #[test]
    fn a_square_tile_record_lands_a_point_on_its_texel_in_the_tile_and_stores_its_height_under_the_anchor() {
        let light = low_sun();
        let [right, up, toward] = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| light * axis);
        let square = place_squares(&sun_of(light, &[512.0]), eye_over(light, Vec2::new(256.0, -128.0), 40.0), &[None; SUN_SQUARES])[0].unwrap();
        let (size, corner, side) = ((8192, 4096), (1024, 640), 2048);
        let place = slot_place(corner, side, size);
        for [a, b, along] in [[300.0, -100.0, 50.0], [-200.0, 300.0, -900.0], [700.0, 250.0, 4000.0]] {
            let point = a * right + b * up + along * toward;
            let record = page_record(PageView::Square(square), 0, place);
            let row = |at: usize| Vec4::from_array(record[at]);
            let from_lamp = point - row(3).truncate();
            let along = from_lamp.dot(row(2).truncate()) + row(2).w;
            let clip = Vec2::new(from_lamp.dot(row(0).truncate()), from_lamp.dot(row(1).truncate()));
            let [x, y] = in_atlas([clip.x, clip.y, along], place);
            let texel = Vec2::new((x + 1.0) * 0.5 * size.0 as f32, (1.0 - y) * 0.5 * size.1 as f32);
            let expected = Vec2::new(corner.0 as f32, corner.1 as f32) + square.uv(point) * side as f32;
            assert!(texel.distance(expected) < 2e-2, "{texel} against {expected}");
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
}
