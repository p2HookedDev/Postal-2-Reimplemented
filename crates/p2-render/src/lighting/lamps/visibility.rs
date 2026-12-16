use std::ops::Range;
use std::sync::Arc;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{AssetEventSystems, AssetId, Handle};
use bevy::ecs::prelude::{Local, Res, ResMut};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::math::Vec3;
use bevy::render::diagnostic::DiagnosticsRecorder;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::{Render, RenderApp};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferBinding, BufferInitDescriptor, BufferUsages, CachedComputePipelineId, ComputePassDescriptor,
    ComputePipelineDescriptor, PipelineCache, SamplerBindingType, ShaderStages, StorageTextureAccess, TextureFormat, TextureSampleType, binding_types,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::GpuImage;
use bevy::light::ShadowFilteringMethod;
use bevy::shader::Shader;

use super::atlas::{PlainTilesDrawn, record_timed};
use crate::gpu::screen_pass::shader_bytes;
use super::cells::PatchBox;
use super::grid::{LAMP_TEXEL, PATCH_TEXELS, ShadowSurface, Sides};
use super::shadow_mask::MASK_PASS_DEF;
use crate::gpu::shaders::shadow_filter_def;
use super::{AtlasSizeSystems, LampAtlas, LampRenderSystems, LampSky, LampVisibility, follow_atlas_binding};
use crate::gpu::shaders::add_shaders;
use crate::world::lightmapped::BakedLight;
use crate::gpu::stage_encoder::{Prepared, StageEncoder};

pub(super) const FILE: &str = "lamp_visibility.wesl";
const VISIBILITY_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "lamp visibility";
const EMPTY_LABEL: &str = "lamp visibility empty";
const VISIBILITY_WIDTH: u32 = 4096;
const MOST_VISIBILITY_BYTES: u64 = 64 << 20;
pub const BLOCK_TEXELS: u32 = PATCH_TEXELS + 2;
const GROUP_SIDE: u32 = 8;
const BLOCK_TILES: u32 = BLOCK_TEXELS.div_ceil(GROUP_SIDE);
const MOST_GROUPS: u32 = 65535;
const JOBS_A_FRAME: usize = 4096;
const JOB_BYTES: u64 = size_of::<PatchJob>() as u64;

/// Laid out as the visibility shader reads it (64 bytes); `atlas` packs x in the low 16 bits, y in the high.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PatchJob {
    pub origin: [f32; 3],
    pub groups: u32,
    pub u: [f32; 3],
    pub list: u32,
    pub v: [f32; 3],
    pub size: u32,
    pub normal: [f32; 3],
    pub atlas: u32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct VisibilityPlan {
    pub size: [u32; 2],
    pub jobs: Vec<PatchJob>,
}

pub(super) fn cut(surfaces: &[ShadowSurface]) -> (Vec<[u32; 3]>, Vec<(u32, [u32; 2])>) {
    let (mut firsts, mut patches) = (Vec::with_capacity(surfaces.len()), Vec::new());
    for (index, surface) in surfaces.iter().enumerate() {
        let [across, down] = surface.size.map(|side| side.div_ceil(PATCH_TEXELS));
        firsts.push([patches.len() as u32, across, u32::from(surface.sides == Sides::Two)]);
        for pv in 0..down {
            patches.extend((0..across).map(|pu| (index as u32, [pu * PATCH_TEXELS, pv * PATCH_TEXELS])));
        }
    }
    (firsts, patches)
}

pub(super) fn grid_point(surface: &ShadowSurface, [u, v]: [f32; 2]) -> Vec3 {
    Vec3::from(surface.origin) + (Vec3::from(surface.u) * u + Vec3::from(surface.v) * v) * LAMP_TEXEL
}

pub(super) fn patch_box(surface: &ShadowSurface, corner: [u32; 2]) -> PatchBox {
    let end = [0, 1].map(|axis| (corner[axis] + PATCH_TEXELS).min(surface.size[axis]) as f32);
    let [u, v] = corner.map(|at| at as f32);
    let points = [[u, v], [end[0], v], [u, end[1]], end].map(|at| grid_point(surface, at));
    let low = points.iter().fold(Vec3::MAX, |low, &point| low.min(point)) - LAMP_TEXEL;
    let high = points.iter().fold(Vec3::MIN, |high, &point| high.max(point)) + LAMP_TEXEL;
    PatchBox { low: low.to_array(), high: high.to_array(), normal: surface.normal, sides: surface.sides }
}

pub(super) fn pack_blocks(groups: &[u32]) -> Option<([u32; 2], Vec<[u32; 2]>)> {
    let (mut x, mut y) = (0, 0);
    let mut places = Vec::with_capacity(groups.len());
    for &count in groups {
        let width = count * BLOCK_TEXELS;
        if width == 0 {
            places.push([0, 0]);
            continue;
        }
        if width > VISIBILITY_WIDTH {
            return None;
        }
        if x + width > VISIBILITY_WIDTH {
            (x, y) = (0, y + BLOCK_TEXELS);
        }
        places.push([x, y]);
        x += width;
    }
    let height = y + BLOCK_TEXELS;
    (x > 0 && u64::from(VISIBILITY_WIDTH) * u64::from(height) * 4 <= MOST_VISIBILITY_BYTES).then_some(([VISIBILITY_WIDTH, height], places))
}

pub(super) fn patch_jobs(surfaces: &[ShadowSurface], patches: &[(u32, [u32; 2])], quads: &[[u32; 4]]) -> Vec<PatchJob> {
    patches
        .iter()
        .zip(quads)
        .filter(|(_, quad)| quad[3] > 0)
        .map(|(&(surface, corner), &[x, y, list, count])| {
            let surface = &surfaces[surface as usize];
            PatchJob {
                origin: grid_point(surface, corner.map(|at| at as f32 - 0.5)).to_array(),
                groups: count.div_ceil(4),
                u: (Vec3::from(surface.u) * LAMP_TEXEL).to_array(),
                list,
                v: (Vec3::from(surface.v) * LAMP_TEXEL).to_array(),
                size: BLOCK_TEXELS,
                normal: surface.normal,
                atlas: x | y << 16,
            }
        })
        .collect()
}

fn job_bytes(jobs: &[PatchJob]) -> Vec<u8> {
    jobs.iter()
        .flat_map(|job| [(job.origin, job.groups), (job.u, job.list), (job.v, job.size), (job.normal, job.atlas)])
        .flat_map(|(vector, word)| vector.map(f32::to_bits).into_iter().chain([word]))
        .flat_map(u32::to_le_bytes)
        .collect()
}

fn next_batch(done: usize, total: usize) -> Range<usize> {
    done..total.min(done + JOBS_A_FRAME)
}

fn dispatch_shape(jobs: u32) -> [u32; 3] {
    [BLOCK_TILES * BLOCK_TILES, jobs.min(MOST_GROUPS), jobs.div_ceil(MOST_GROUPS)]
}

struct VisibilityPipeline {
    empty: BindGroupLayoutDescriptor,
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
}

#[derive(Default)]
pub(super) struct VisibilityCache {
    pipeline: Option<VisibilityPipeline>,
    key: Option<(usize, usize, AssetId<Image>, AssetId<ShaderBuffer>)>,
    jobs: Option<Buffer>,
    done: usize,
}

fn queue_pipeline(cache: &PipelineCache) -> VisibilityPipeline {
    let empty = BindGroupLayoutDescriptor::new(EMPTY_LABEL, &[]);
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, binding_types::storage_buffer_read_only_sized(false, None)),
                (1, binding_types::texture_storage_2d(TextureFormat::Rgba8Unorm, StorageTextureAccess::WriteOnly)),
                (3, binding_types::storage_buffer_read_only_sized(false, None)),
                (4, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (5, binding_types::sampler(SamplerBindingType::Filtering)),
                (12, binding_types::storage_buffer_read_only_sized(false, None)),
                (13, binding_types::storage_buffer_read_only_sized(false, None)),
                (14, binding_types::storage_buffer_read_only_sized(false, None)),
                (15, binding_types::storage_buffer_read_only_sized(false, None)),
            ),
        ),
    );
    let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some(LABEL.into()),
        layout: vec![empty.clone(), layout.clone()],
        shader: VISIBILITY_SHADER,
        shader_defs: vec![MASK_PASS_DEF.into(), shadow_filter_def(ShadowFilteringMethod::Hardware2x2).into()],
        entry_point: Some("cache".into()),
        ..Default::default()
    });
    VisibilityPipeline { empty, layout, id }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn cache_lamp_visibility(
    visibility: Res<LampVisibility>,
    atlas: Res<LampAtlas>,
    plain: Res<PlainTilesDrawn>,
    images: Res<RenderAssets<GpuImage>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut stage: ResMut<StageEncoder<Prepared>>,
    recorder: Option<Res<DiagnosticsRecorder>>,
    storage: Res<RenderAssets<GpuShaderBuffer>>,
    mut state: Local<VisibilityCache>,
) {
    let (Some(bake), Some(shadows), Some(book), Some(target)) = (&atlas.bake, &atlas.image, &atlas.book, &visibility.image) else { return };
    let bake_key = Arc::as_ptr(bake).addr();
    if plain.0 != Some(bake_key) {
        return;
    }
    let state = &mut *state;
    let key = (bake_key, Arc::as_ptr(&visibility.jobs).addr(), target.id(), book.book.id());
    if state.key != Some(key) {
        state.key = Some(key);
        state.done = 0;
        state.jobs = (!visibility.jobs.is_empty())
            .then(|| device.create_buffer_with_data(&BufferInitDescriptor { label: Some("lamp visibility jobs"), contents: &job_bytes(&visibility.jobs), usage: BufferUsages::STORAGE }));
    }
    if state.done >= visibility.jobs.len() {
        return;
    }
    let pipeline = state.pipeline.get_or_insert_with(|| queue_pipeline(&cache));
    let (Some(compute), Some(jobs), Some(target), Some(shadows)) = (cache.get_compute_pipeline(pipeline.id), &state.jobs, images.get(target), images.get(shadows)) else {
        return;
    };
    let (Some(book_buffer), Some(lists), Some(states), Some(tiles), Some(cells)) =
        (storage.get(&book.book), storage.get(&book.lists), storage.get(&book.states), storage.get(&book.tiles), storage.get(&book.cells))
    else {
        return;
    };
    let batch = next_batch(state.done, visibility.jobs.len());
    let empty = device.create_bind_group(EMPTY_LABEL, &cache.get_bind_group_layout(&pipeline.empty), &[]);
    let group = device.create_bind_group(
        LABEL,
        &cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::with_indices((
            (0, BufferBinding { buffer: jobs, offset: batch.start as u64 * JOB_BYTES, size: None }),
            (1, &target.texture_view),
            (3, book_buffer.buffer.as_entire_binding()),
            (4, &shadows.texture_view),
            (5, &shadows.sampler),
            (12, lists.buffer.as_entire_binding()),
            (13, states.buffer.as_entire_binding()),
            (14, tiles.buffer.as_entire_binding()),
            (15, cells.buffer.as_entire_binding()),
        )),
    );
    let [x, y, z] = dispatch_shape(batch.len() as u32);
    record_timed(&device, &mut stage, recorder.as_deref(), |encoder| {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(LABEL), timestamp_writes: None });
        pass.set_pipeline(compute);
        pass.set_bind_group(0, &empty, &[]);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(x, y, z);
    });
    state.done = batch.end;
    if state.done < visibility.jobs.len() {
        return;
    }
    if let Some(header) = bake.ready_header() {
        queue.write_buffer(&book_buffer.buffer, 0, &shader_bytes(&header));
    }
}

/// Each lamp's visibility cached per BSP texel and the sky seen per texel, made on the GPU once a bake is drawn.
pub(super) struct CachedVisibilityPlugin;

impl Plugin for CachedVisibilityPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LampVisibility>();
        app.init_resource::<LampSky>();
        app.add_systems(PostUpdate, (follow_atlas_binding::<LampVisibility, BakedLight>, follow_atlas_binding::<LampSky, BakedLight>).after(AtlasSizeSystems).before(AssetEventSystems));
        app.add_plugins(ExtractResourcePlugin::<LampVisibility>::default());
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [FILE]);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(Render, cache_lamp_visibility.in_set(LampRenderSystems::Visibility));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    fn surface(size: [u32; 2]) -> ShadowSurface {
        ShadowSurface { origin: [10.0, 20.0, 30.0], u: [1.0, 0.0, 0.0], v: [0.0, 0.0, 1.0], normal: [0.0, -1.0, 0.0], size, sides: Sides::One }
    }

    #[test]
    fn a_job_is_64_bytes() {
        assert_eq!(size_of::<PatchJob>(), 64);
    }

    #[test]
    fn surfaces_are_cut_into_patches_row_by_row() {
        let (firsts, patches) = cut(&[surface([40, 17]), surface([3, 3])]);
        assert_eq!(firsts, [[0, 3, 0], [6, 1, 0]]);
        assert_eq!(patches.len(), 7);
        assert_eq!(patches[4], (0, [16, 16]));
        assert_eq!(patches[6], (1, [0, 0]));
    }

    #[test]
    fn a_patch_box_is_its_texels_grown_by_a_guard_texel() {
        let last = patch_box(&surface([40, 10]), [32, 0]);
        assert_eq!(last.low, [10.0 + 31.0 * 16.0, 4.0, 14.0]);
        assert_eq!(last.high, [10.0 + 41.0 * 16.0, 36.0, 30.0 + 11.0 * 16.0]);
    }

    #[test]
    fn blocks_shelf_pack_side_by_side_and_skip_unlit_patches() {
        let (size, places) = pack_blocks(&[2, 0, 200, 30]).unwrap();
        assert_eq!(places, [[0, 0], [0, 0], [36, 0], [0, 18]]);
        assert_eq!(size, [4096, 36]);
        assert!(pack_blocks(&[0, 0]).is_none());
        assert!(pack_blocks(&[228]).is_none());
        assert!(pack_blocks(&vec![227; 4000]).is_none());
    }

    #[test]
    fn a_job_starts_half_a_texel_before_its_patch() {
        let surfaces = [surface([40, 40])];
        let jobs = patch_jobs(&surfaces, &[(0, [0, 0]), (0, [16, 16])], &[[0, 0, 9, 0], [36, 18, 9, 8]]);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].origin, [10.0 + 15.5 * 16.0, 20.0, 30.0 + 15.5 * 16.0]);
        assert_eq!((jobs[0].groups, jobs[0].list, jobs[0].size, jobs[0].atlas), (2, 9, 18, 36 | 18 << 16));
        assert_eq!(jobs[0].u, [16.0, 0.0, 0.0]);
    }

    #[test]
    fn the_pass_dispatches_the_groups_the_shader_declares() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_visibility.wesl"));
        assert_eq!(shader_const(shader, "GROUP_SIDE"), f64::from(GROUP_SIDE));
        assert_eq!(shader_const(shader, "BLOCK_TILES"), f64::from(BLOCK_TILES));
        assert_eq!(shader_const(shader, "MOST_GROUPS"), f64::from(MOST_GROUPS));
        const { assert!(BLOCK_TILES * GROUP_SIDE >= BLOCK_TEXELS) };
        assert_eq!(dispatch_shape(4096), [9, 4096, 1]);
        assert_eq!(dispatch_shape(70000), [9, 65535, 2]);
        let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_cache.wesl"));
        assert_eq!(shader_const(lit, "CACHED_PATCH"), f64::from(PATCH_TEXELS));
        assert_eq!(shader_const(lit, "CACHED_BLOCK"), f64::from(BLOCK_TEXELS));
    }

    #[test]
    fn jobs_go_a_batch_a_frame_from_an_aligned_offset() {
        assert_eq!(next_batch(0, 10000), 0..4096);
        assert_eq!(next_batch(8192, 10000), 8192..10000);
        assert_eq!(JOBS_A_FRAME as u64 * JOB_BYTES % 256, 0);
    }

    #[test]
    fn a_job_uploads_as_the_shader_reads_it() {
        let job = PatchJob { origin: [1.0, 2.0, 3.0], groups: 4, u: [5.0; 3], list: 6, v: [7.0; 3], size: 18, normal: [0.0, 0.0, 1.0], atlas: 9 };
        let bytes = job_bytes(&[job, job]);
        assert_eq!(bytes.len(), 128);
        assert_eq!(bytes[4..8], 2.0f32.to_le_bytes());
        assert_eq!(bytes[12..16], 4u32.to_le_bytes());
        assert_eq!(bytes[28..32], 6u32.to_le_bytes());
        assert_eq!(bytes[60..64], 9u32.to_le_bytes());
    }
}
