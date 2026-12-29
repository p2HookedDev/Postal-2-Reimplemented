use std::any::TypeId;
use std::num::NonZero;
use std::sync::Arc;

use bevy::app::{App, Plugin};
use bevy::asset::uuid::Uuid;
use bevy::asset::{AssetEvent, AssetId, Handle, UntypedAssetId};
use bevy::core_pipeline::core_3d::{AlphaMask3d, Opaque3d, Opaque3dBatchSetKey, Opaque3dBinKey};
use bevy::core_pipeline::prepass::{
    AlphaMask3dPrepass, Opaque3dPrepass, OpaqueNoLightmap3dBatchSetKey, OpaqueNoLightmap3dBinKey,
};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::prelude::{
    Commands, Component, Entity, Local, MessageReader, Mut, Query, Res, ResMut, Resource, With, World,
};
use bevy::ecs::query::QueryState;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::SystemParam;
use bevy::ecs::system::lifetimeless::{Read, SRes};
use bevy::image::Image;
use bevy::log::{error, info, warn};
use bevy::material::AlphaMode;
use bevy::material::key::{ErasedMaterialKey, ErasedMaterialPipelineKey, ErasedMeshPipelineKey};
use bevy::material::MaterialProperties;
use bevy::math::{Affine3, Affine3A, Mat4, UVec2, Vec3, Vec4};
use bevy::mesh::{Indices, Mesh, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{
    LIGHTMAPS_PER_SLAB,
    MeshFlags, MeshPipeline, MeshPipelineKey,
    MeshTransforms, MeshUniform, PreparedMaterial, PrepassFragmentShader, PrepassPipeline, PrepassVertexShader, SetMeshViewBindGroup, SetMeshViewBindingArrayBindGroup, SetPrepassEmptyMaterialBindGroup, SetPrepassViewBindGroup,
    SetPrepassViewEmptyBindGroup, ViewKeyCache, ViewKeyPrepassCache, alpha_mode_pipeline_key,
};
use bevy::platform::collections::HashMap;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::material_bind_groups::{MaterialBindGroupAllocators, MaterialBindGroupIndex, MaterialBindingId};
use bevy::render::mesh::{MeshMetadataFallbackBuffer, RenderMesh};
use bevy::render::mesh::allocator::{MeshAllocator, MeshSlabId, MeshSlabs};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::{
    AddRenderCommand, DrawFunctions, NonMeshEntities, PhaseItem, RenderCommand, RenderCommandResult, SetItemPipeline, TrackedRenderPass, ViewBinnedRenderPhases,
};
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, storage_buffer_sized, uniform_buffer_sized,
};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupEntry, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BindingResource, Buffer, BufferDescriptor, BufferUsages, CachedComputePipelineId,
    BufferId, SamplerId, TextureViewId, ComputePassDescriptor, ComputePipelineDescriptor, IndexFormat, PipelineCache, ShaderStages, StorageBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::settings::WgpuFeatures;
use bevy::render::sync_world::MainEntity;
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ExtractedView, Msaa, RetainedViewEntity};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::shader::Shader;

use p2_render_cpu::{Plane, VisibleZones};

use crate::world::view::SectionMaterial;
use crate::gpu::shaders::{add_shaders};
mod audit;
pub(crate) use audit::enabled as audit_enabled;
mod buffers;
mod build;
mod lightmaps;
mod queue;
mod cull;
mod draw;
use buffers::{
    CullBuffers, ViewBuffers, chunk_table, cull_buffers, cull_pipeline, lightmap_arrays_usable, mesh_bind_groups,
    prepass_reads_material, push_u32s, section_uniform,
};
use build::{extract_modified_meshes, rebuild_if_stale};
use queue::queue_world;
use cull::{cull_views, prepare_world_views};
use draw::{DrawWorld, DrawWorldDepthOnly, DrawWorldPrepass};

const CELL: f32 = 2048.0;
const VIEW_STRIDE: u64 = 256;
const VIEW_SIZE: u64 = 144;
const ARGS_SIZE: u64 = 20;
const COUNT_SIZE: u64 = 4;
const WORKGROUP: u32 = 64;
const ZONED: u32 = 2;
const UNDRAWN: u32 = 4;
const WAIT_LOG_FRAMES: u32 = 300;
const CHUNK_SIZE: u64 = 80;
const CHUNK_FIRST_INDEX_AT: u64 = 32;
const CHUNK_BASE_VERTEX_AT: u64 = 40;

const ZONE_COUNT: usize = 256;
const MAX_ZONE_SETS: usize = 4096;
const MAX_ZONE_PLANES: usize = 16384;

const CULL_FILE: &str = "world_cull.wesl";
const CULL_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(CULL_FILE);
const CULL_LABEL: &str = "world cull";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chunk {
    pub(crate) first_index: u32,
    pub(crate) index_count: u32,
    pub(crate) center: Vec3,
    pub(crate) half: Vec3,
}

pub fn chunks_of(mesh: &mut Mesh) -> Option<Arc<[Chunk]>> {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return None;
    }
    let positions = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
    let indices: Vec<u32> = match mesh.indices() {
        Some(indices) => indices.iter().map(|index| index as u32).collect(),
        None => (0..positions.len() as u32).collect(),
    };
    let wide = !matches!(mesh.indices(), Some(Indices::U16(_)));
    let at = |index: u32| Vec3::from(positions[index as usize]);
    let mut triangles: Vec<([i32; 3], [u32; 3])> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[a, b, c]| {
            let cell = ((at(a) + at(b) + at(c)) / (3.0 * CELL)).floor().as_ivec3().to_array();
            (cell, [a, b, c])
        })
        .collect();
    triangles.sort_by_key(|(cell, _)| *cell);
    let mut chunks = Vec::new();
    let mut sorted = Vec::with_capacity(indices.len());
    for group in triangles.chunk_by(|a, b| a.0 == b.0) {
        let points = || group.iter().flat_map(|(_, triangle)| triangle).map(|&index| at(index));
        let (min, max) = points().fold((Vec3::MAX, Vec3::MIN), |(min, max), point| (min.min(point), max.max(point)));
        chunks.push(Chunk { first_index: sorted.len() as u32, index_count: group.len() as u32 * 3, center: (min + max) / 2.0, half: (max - min) / 2.0 });
        sorted.extend(group.iter().flat_map(|(_, triangle)| triangle));
    }
    mesh.insert_indices(if wide { Indices::U32(sorted) } else { Indices::U16(sorted.into_iter().map(|index| index as u16).collect()) });
    Some(chunks.into())
}

#[derive(Clone)]
pub struct WorldSection {
    pub mesh: AssetId<Mesh>,
    pub material: UntypedAssetId,
    pub world_from_local: Affine3A,
    pub lightmap: Option<AssetId<Image>>,
    pub chunks: Arc<[Chunk]>,
    pub casts: bool,
    pub drawn: bool,
    pub zones: Option<Vec<u8>>,
}

#[derive(Resource, Clone, Copy, PartialEq, Eq, ExtractResource)]
#[extract_app(RenderApp)]
pub struct WorldSeenZones(pub [u32; 8]);

impl Default for WorldSeenZones {
    fn default() -> Self {
        Self([u32::MAX; 8])
    }
}

#[derive(Resource, Clone, Default, PartialEq, ExtractResource)]
#[extract_app(RenderApp)]
pub struct WorldZoneVolumes {
    pub sets: Vec<[u32; 4]>,
    pub planes: Vec<Vec4>,
}

impl WorldZoneVolumes {
    pub(crate) fn fill(&mut self, walk: &VisibleZones, origin: Vec3) {
        self.sets.clear();
        self.planes.clear();
        if let Some((planes, volumes, occluders)) = walk.zone_sets() {
            self.fill_sets(planes, volumes, occluders, origin);
        }
    }

    fn fill_sets(&mut self, planes: &[Plane], volumes: &[Vec<std::ops::Range<usize>>], occluders: &[Vec<std::ops::Range<usize>>], origin: Vec3) {
        let set_count: usize = volumes.iter().chain(occluders).map(Vec::len).sum();
        if ZONE_COUNT + set_count > MAX_ZONE_SETS || planes.len() > MAX_ZONE_PLANES {
            return;
        }
        let sets = &mut self.sets;
        sets.resize(ZONE_COUNT, [0; 4]);
        let push = |sets: &mut Vec<[u32; 4]>, ranges: Option<&Vec<std::ops::Range<usize>>>| {
            let (first, ranges) = (sets.len() as u32, ranges.map_or(&[][..], Vec::as_slice));
            sets.extend(ranges.iter().map(|range| [range.start as u32, range.len() as u32, 0, 0]));
            [first, ranges.len() as u32]
        };
        for zone in 0..ZONE_COUNT {
            let [first_volume, volume_count] = push(sets, volumes.get(zone));
            let [first_occluder, occluder_count] = push(sets, occluders.get(zone));
            sets[zone] = [first_volume, volume_count, first_occluder, occluder_count];
        }
        self.planes.extend(planes.iter().map(|plane| {
            let normal = Vec3::from(p2_bevy_assets::to_bevy(plane.normal));
            normal.extend(-plane.d - normal.dot(origin))
        }));
    }
}

pub(crate) struct WorldPlacement {
    pub(crate) world_from_local: Affine3A,
    pub(crate) chunks: Arc<[Chunk]>,
    pub(crate) casts: bool,
    pub(crate) drawn: bool,
    pub(crate) zones: Option<Vec<u8>>,
}

#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct WorldDraws {
    pub sections: Arc<[WorldSection]>,
}

impl Default for WorldDraws {
    fn default() -> Self {
        Self { sections: Arc::new([]) }
    }
}

#[derive(Resource, Default)]
struct WorldAssets {
    meshes: Vec<Handle<Mesh>>,
    images: Vec<Handle<Image>>,
    materials: Vec<SectionMaterial>,
}

#[derive(SystemParam)]
pub(crate) struct WorldTargets<'w, 's> {
    draws: ResMut<'w, WorldDraws>,
    assets: ResMut<'w, WorldAssets>,
    device: Option<Res<'w, RenderDevice>>,
    pending: Local<'s, Vec<WorldSection>>,
}

impl WorldTargets<'_, '_> {
    pub(crate) fn clear(&mut self) {
        self.draws.sections = Arc::new([]);
        self.assets.meshes.clear();
        self.assets.images.clear();
        self.assets.materials.clear();
        self.pending.clear();
    }

    pub(crate) fn supported(&self) -> bool {
        self.device.as_ref().is_some_and(|device| device.features().contains(WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT | WgpuFeatures::INDIRECT_FIRST_INSTANCE))
    }

    pub(crate) fn add(&mut self, mesh: &Handle<Mesh>, material: &SectionMaterial, lightmap: Option<&Handle<Image>>, placement: WorldPlacement) {
        let WorldPlacement { world_from_local, chunks, casts, drawn, zones } = placement;
        if chunks.is_empty() {
            return;
        }
        self.assets.meshes.push(mesh.clone());
        self.assets.materials.push(material.clone());
        self.assets.images.extend(lightmap.cloned());
        self.pending.push(WorldSection { mesh: mesh.id(), material: material.id(), world_from_local, lightmap: lightmap.map(Handle::id), chunks, casts, drawn, zones });
    }

    pub(crate) fn finish(&mut self) {
        if !self.pending.is_empty() {
            self.draws.sections = std::mem::take(&mut *self.pending).into();
        }
    }
}

#[derive(Component, Clone, Default, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct WorldCamera;

#[derive(Component)]
pub(crate) struct WorldBucketIndex(usize);

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorldCullSlot(u32);

#[derive(PartialEq, Eq, Hash)]
struct BucketKey {
    type_id: TypeId,
    material_key: ErasedMaterialKey,
    material_bits: ErasedMeshPipelineKey,
    alpha: MeshPipelineKey,
    mask: bool,
    mesh_bits: u64,
    layout: MeshVertexBufferLayoutRef,
    group: MaterialBindGroupIndex,
    slabs: MeshSlabs,
    lightmap_slab: Option<usize>,
}

struct Bucket {
    entity: Entity,
    type_id: TypeId,
    mesh: AssetId<Mesh>,
    layout: MeshVertexBufferLayoutRef,
    mesh_bits: MeshPipelineKey,
    properties: Arc<MaterialProperties>,
    group: MaterialBindGroupIndex,
    slabs: MeshSlabs,
    index_format: IndexFormat,
    mask: bool,
    first_draw: u32,
    draws: u32,
    mesh_group: usize,
}

struct Built {
    sections: Arc<[WorldSection]>,
    buckets: Vec<Bucket>,
    chunk_count: u32,
    instances: StorageBuffer<Vec<MeshUniform>>,
    cull: CullBuffers,
    outputs: Option<ViewBuffers>,
    mesh_groups: Vec<BindGroup>,
    materials: Vec<(UntypedAssetId, MaterialBindingId, Arc<MaterialProperties>)>,
    mesh_slices: HashMap<AssetId<Mesh>, (u32, u32, MeshSlabs)>,
    mesh_chunks: HashMap<AssetId<Mesh>, Vec<(u32, u32)>>,
    mesh_sections: HashMap<AssetId<Mesh>, Vec<u32>>,
    metadata_buffers: Vec<(MeshSlabId, BufferId)>,
    lightmaps: lightmaps::LightmapBindings,
}

#[derive(Resource, Default)]
pub(crate) struct WorldPass {
    built: Option<Built>,
    pipeline: Option<(BindGroupLayoutDescriptor, CachedComputePipelineId)>,
    queued: HashMap<RetainedViewEntity, (MeshPipelineKey, Option<MeshPipelineKey>)>,
    waited_frames: u32,
    audit: audit::VisibilityAudit,
}

#[derive(Resource, Default)]
struct ModifiedMeshes(Vec<AssetId<Mesh>>);

// These batched sections bypass Bevy's pending material queues.
fn report_world_pending(
    shared: Option<Res<crate::gpu::compiling::CompilingPipelines>>,
    draws: Option<Res<WorldDraws>>,
    pass: Res<WorldPass>,
    cameras: Query<(&ExtractedView, &WorldCullSlot), (With<WorldCamera>, bevy::ecs::query::Without<crate::world::view::ChildCamera>)>,
) {
    let Some(shared) = shared else { return };
    let sections = draws.map_or(0, |draws| draws.sections.len());
    let ready = sections == 0 || pass.built.as_ref().and_then(|built| built.outputs.as_ref()).is_some_and(|outputs| {
        cameras.iter().any(|(camera, slot)| outputs.pending.get(slot.0 as usize) == Some(&false) && pass.queued.contains_key(&camera.retained_view_entity))
    });
    shared.set_world_pending(if ready { 0 } else { sections });
}

pub struct WorldPassPlugin;

impl Plugin for WorldPassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldDraws>().init_resource::<WorldAssets>().init_resource::<WorldSeenZones>().init_resource::<WorldZoneVolumes>();
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [CULL_FILE]);
        app.add_plugins((
            ExtractResourcePlugin::<WorldDraws>::default(),
            ExtractResourcePlugin::<WorldSeenZones>::default(),
            ExtractResourcePlugin::<WorldZoneVolumes>::default(),
            ExtractComponentPlugin::<WorldCamera>::default(),
        ));
    }

    fn finish(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_resource::<WorldPass>()
            .init_resource::<ModifiedMeshes>()
            .add_render_command::<Opaque3d, DrawWorld>()
            .add_render_command::<AlphaMask3d, DrawWorld>()
            .add_render_command::<Opaque3dPrepass, DrawWorldPrepass>()
            .add_render_command::<Opaque3dPrepass, DrawWorldDepthOnly>()
            .add_render_command::<AlphaMask3dPrepass, DrawWorldPrepass>()
            .add_systems(ExtractSchedule, extract_modified_meshes)
            .add_systems(Render, queue_world.in_set(RenderSystems::QueueMeshes))
            .add_systems(Render, report_world_pending.in_set(RenderSystems::Cleanup))
            .add_systems(Render, prepare_world_views.in_set(RenderSystems::PrepareResources))
            .add_systems(
                Core3d,
                cull_views
                    .before(Core3dSystems::Prepass)
                    .before(bevy::pbr::per_view_shadow_pass::<{ bevy::pbr::EARLY_SHADOW_PASS }>)
                    .before(bevy::pbr::shared_shadow_pass::<{ bevy::pbr::EARLY_SHADOW_PASS }>),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::buffers::world_center_half;
    use super::cull::view_planes;
    use bevy::asset::RenderAssetUsages;
    use bevy::camera::CameraProjection;

    fn strip(x_starts: &[f32]) -> Mesh {
        let positions: Vec<[f32; 3]> = x_starts.iter().flat_map(|&x| [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]]).collect();
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh
    }

    #[test]
    fn triangles_gather_by_cell_and_every_chunk_keeps_its_box() {
        let mut mesh = strip(&[0.0, 5000.0, 10.0]);
        let chunks = chunks_of(&mut mesh).unwrap();
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks.iter().map(|chunk| chunk.index_count).sum::<u32>(), 9);
        assert_eq!(chunks[0].first_index, 0);
        assert_eq!(chunks[0].index_count, 6);
        assert_eq!(chunks[0].center.x, 5.5);
        assert_eq!(chunks[1].center.x, 5000.5);
        let indices: Vec<usize> = mesh.indices().unwrap().iter().collect();
        assert_eq!(indices, [0, 1, 2, 6, 7, 8, 3, 4, 5]);
    }

    #[test]
    fn a_box_follows_rotation_and_scale() {
        let chunk = Chunk { first_index: 0, index_count: 3, center: Vec3::X, half: Vec3::new(1.0, 2.0, 3.0) };
        let turned = Affine3A::from_scale_rotation_translation(Vec3::splat(2.0), bevy::math::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), Vec3::Z);
        let (center, half) = world_center_half(&turned, &chunk);
        assert!(center.abs_diff_eq(Vec3::new(0.0, 2.0, 1.0), 1e-5));
        assert!(half.abs_diff_eq(Vec3::new(4.0, 2.0, 6.0), 1e-5));
    }

    #[test]
    fn planes_keep_what_the_camera_sees_and_drop_what_is_behind_it() {
        let clip = bevy::camera::PerspectiveProjection { near: 1.0, ..Default::default() }.get_clip_from_view();
        let planes = view_planes(clip);
        let seen = |point: Vec3| planes.iter().all(|plane| plane.truncate().dot(point) + plane.w >= 0.0);
        assert!(seen(Vec3::new(0.0, 0.0, -100.0)));
        assert!(seen(Vec3::new(0.0, 0.0, -100_000.0)));
        assert!(!seen(Vec3::new(0.0, 0.0, 100.0)));
        assert!(!seen(Vec3::new(1000.0, 0.0, -100.0)));
    }

    #[test]
    fn zone_volumes_lay_out_by_zone_and_move_to_world_space() {
        let plane = Plane::from([0.0, 0.0, 1.0, 10.0]);
        let origin = Vec3::new(5.0, 7.0, 9.0);
        let mut volumes = vec![Vec::new(); 2];
        volumes[1].push(0..1);
        let occluders = vec![std::iter::once(0..2).collect()];
        let mut out = WorldZoneVolumes::default();
        out.fill_sets(&[plane, plane], &volumes, &occluders, origin);
        let first = ZONE_COUNT as u32;
        assert_eq!(out.sets[0], [first, 0, first, 1]);
        assert_eq!(out.sets[1], [first + 1, 1, first + 2, 0]);
        assert_eq!(out.sets[ZONE_COUNT], [0, 2, 0, 0]);
        assert_eq!(out.sets[ZONE_COUNT + 1], [0, 1, 0, 0]);
        let inside = |walk: Vec3| out.planes[0].truncate().dot(Vec3::from(p2_bevy_assets::to_bevy(walk)) + origin) + out.planes[0].w;
        assert_eq!(inside(Vec3::new(3.0, 4.0, 10.0)), 0.0);
        assert!(inside(Vec3::new(0.0, 0.0, 11.0)) > 0.0);
        assert!(inside(Vec3::new(0.0, 0.0, 9.0)) < 0.0);
        let mut reused = WorldZoneVolumes { sets: vec![[7; 4]; 300], planes: vec![Vec4::ONE; 3] };
        reused.fill(&VisibleZones::default(), origin);
        assert!(reused == WorldZoneVolumes::default());
        reused.fill_sets(&[plane, plane], &volumes, &occluders, origin);
        assert!(reused == out);
    }

    #[test]
    fn zone_volumes_over_the_caps_are_left_out() {
        let planes = vec![Plane::from([1.0, 0.0, 0.0, 0.0]); MAX_ZONE_PLANES + 1];
        let mut out = WorldZoneVolumes::default();
        out.fill_sets(&planes, &[std::iter::once(0..1).collect()], &[], Vec3::ZERO);
        assert!(out.sets.is_empty());
        let sets = vec![vec![0..1; MAX_ZONE_SETS]];
        out.fill_sets(&planes[..1], &sets, &[], Vec3::ZERO);
        assert!(out.sets.is_empty());
    }
}
