use std::ops::Range;

use bevy::app::{App, Plugin};
use bevy::camera::{Camera, CameraProjection, Hdr, PerspectiveProjection};
use bevy::core_pipeline::core_3d::{AlphaMask3d, Opaque3d, Transparent3d};
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::entity::EntityHash;
use bevy::ecs::prelude::{Commands, Component, Entity, Has, Query, Res, ResMut, Resource, With, World};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::SystemParamItem;
use bevy::ecs::system::lifetimeless::{Read, SQuery};
use bevy::material::AlphaMode;
use bevy::math::{FloatOrd, UVec4};
use bevy::mesh::Mesh3d;
use bevy::pbr::{
    DrawMesh, MATERIAL_BIND_GROUP_INDEX, MeshInputUniform, MeshPipeline, MeshUniform, MeshViewBindGroup, PreparedMaterial, RenderMaterialInstances, RenderMeshInstances,
    SetMaterialBindGroup, SetMeshBindGroup, SetMeshViewBindingArrayBindGroup, SpecializedMaterialPipelineCache, get_mesh_instance_world_from_local,
};
use bevy::render::batching::gpu_preprocessing::BatchedInstanceBuffers;
use bevy::render::camera::{ExtractedCamera, MipBias};
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::mesh::RenderMesh;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::{
    AddRenderCommand, CachedRenderPipelinePhaseItem, DrawFunctionId, DrawFunctions, PhaseItem, PhaseItemExtraIndex, RenderCommand, RenderCommandResult, SetItemPipeline,
    SortedPhaseItem, SortedRenderPhasePlugin, TrackedRenderPass, ViewBinnedRenderPhases, ViewSortedRenderPhases, sort_phase_system,
};
use bevy::render::render_resource::{CachedRenderPipelineId, LoadOp, PipelineCache, RenderPassDescriptor, RenderPipelineDescriptor, StoreOp, TextureFormat};
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::sync_world::{MainEntity, RenderEntity, TemporaryRenderEntity};
use bevy::render::view::{ColorGrading, ExtractedView, RenderVisibleEntities, RetainedViewEntity, ViewDepthStencilTexture, ViewTarget, ViewUniformOffset};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderDebugFlags, RenderSystems};
use bevy::transform::components::GlobalTransform;
use indexmap::IndexMap;
use p2_handoff::NEAR_CLIPPING_PLANE;
use rustc_hash::FxHashMap;

use crate::FrameSteps;
use crate::hud::overlay_route::{HudSlotPlan, slot_of_layers};
use crate::world::view::HudCamera;

const SLOT_SUBVIEWS: u32 = 64;
const LABEL: &str = "hud_slot_pass";
const DEPTH_LABEL: &str = "hud_slot_depth";
const OPAQUE_PASS: u8 = 0;

#[derive(Resource, Default)]
struct DepthOnlyPipelines {
    by_color: FxHashMap<CachedRenderPipelineId, CachedRenderPipelineId>,
    unique: Vec<(RenderPipelineDescriptor, CachedRenderPipelineId)>,
}

impl DepthOnlyPipelines {
    fn request(&mut self, cache: &PipelineCache, color: CachedRenderPipelineId) -> bool {
        if self.by_color.contains_key(&color) {
            return true;
        }
        let Some(pipeline) = cache.pipelines().nth(color.id()) else { return false };
        let bevy::render::render_resource::PipelineDescriptor::RenderPipelineDescriptor(descriptor) = &pipeline.descriptor else { return false };
        self.register(color, descriptor, |depth| cache.queue_render_pipeline(depth));
        true
    }

    fn register(&mut self, color: CachedRenderPipelineId, descriptor: &RenderPipelineDescriptor, queue: impl FnOnce(RenderPipelineDescriptor) -> CachedRenderPipelineId) {
        let depth = depth_only_copy(descriptor);
        let id = self.unique.iter().find(|(known, _)| *known == depth).map(|(_, id)| *id).unwrap_or_else(|| {
            let id = queue(depth.clone());
            self.unique.push((depth, id));
            id
        });
        self.by_color.insert(color, id);
    }
}

pub(crate) struct SlotPassPlugin;

impl Plugin for SlotPassPlugin {
    fn build(&self, app: &mut App) {
        crate::gpu::stage_encoder::build(app);
        app.add_plugins(SortedRenderPhasePlugin::<OverlayItem, MeshPipeline>::new(RenderDebugFlags::default()));
    }

    fn finish(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_resource::<DrawFunctions<OverlayItem>>()
            .init_resource::<DepthOnlyPipelines>()
            .add_render_command::<OverlayItem, DrawOverlay>()
            .add_systems(ExtractSchedule, extract_carried_views)
            .add_systems(Render, warm_carried_depth.in_set(RenderSystems::Queue))
            .add_systems(
                Render,
                (queue_overlay.in_set(RenderSystems::QueueMeshes), (take_hud_from_main_passes, sort_phase_system::<OverlayItem>).in_set(RenderSystems::PhaseSort)),
            )
            .add_systems(Core3d, draw_carried_slots.in_set(FrameSteps::CarriedSlots));
    }
}

struct CarriedView {
    slot: usize,
    view: Entity,
    group: usize,
}

#[derive(Component)]
struct CarriedViews(Vec<CarriedView>);

#[derive(Component)]
pub(crate) struct CarriedSlotView;

struct OverlayItem {
    order: (usize, u8, FloatOrd),
    entity: (Entity, MainEntity),
    pipeline: CachedRenderPipelineId,
    draw_function: DrawFunctionId,
    batch_range: Range<u32>,
    extra_index: PhaseItemExtraIndex,
    indexed: bool,
}

impl PhaseItem for OverlayItem {
    const AUTOMATIC_BATCHING: bool = false;

    fn entity(&self) -> Entity {
        self.entity.0
    }

    fn main_entity(&self) -> MainEntity {
        self.entity.1
    }

    fn draw_function(&self) -> DrawFunctionId {
        self.draw_function
    }

    fn batch_range(&self) -> &Range<u32> {
        &self.batch_range
    }

    fn batch_range_mut(&mut self) -> &mut Range<u32> {
        &mut self.batch_range
    }

    fn extra_index(&self) -> PhaseItemExtraIndex {
        self.extra_index.clone()
    }

    fn batch_range_and_extra_index_mut(&mut self) -> (&mut Range<u32>, &mut PhaseItemExtraIndex) {
        (&mut self.batch_range, &mut self.extra_index)
    }
}

impl OverlayItem {
    fn with_pipeline(&self, pipeline: CachedRenderPipelineId) -> Self {
        Self {
            order: self.order,
            entity: self.entity,
            pipeline,
            draw_function: self.draw_function,
            batch_range: self.batch_range.clone(),
            extra_index: self.extra_index.clone(),
            indexed: self.indexed,
        }
    }
}

impl SortedPhaseItem for OverlayItem {
    type SortKey = (usize, u8, FloatOrd);

    fn sort_key(&self) -> Self::SortKey {
        self.order
    }

    fn sort(items: &mut IndexMap<(Entity, MainEntity), Self, EntityHash>) {
        items.sort_by_key(|_, item| item.sort_key());
    }

    fn recalculate_sort_keys(_items: &mut IndexMap<(Entity, MainEntity), Self, EntityHash>, _view: &ExtractedView) {}

    fn indexed(&self) -> bool {
        self.indexed
    }
}

impl CachedRenderPipelinePhaseItem for OverlayItem {
    fn cached_pipeline(&self) -> CachedRenderPipelineId {
        self.pipeline
    }
}

struct SetSlotViewBindGroup<const I: usize>;

impl<const I: usize> RenderCommand<OverlayItem> for SetSlotViewBindGroup<I> {
    type Param = SQuery<Read<ViewUniformOffset>>;
    type ViewQuery = (Read<MeshViewBindGroup>, Read<CarriedViews>);
    type ItemQuery = ();

    fn render<'w>(
        item: &OverlayItem,
        (bind_group, carried): (&'w MeshViewBindGroup, &'w CarriedViews),
        _entity: Option<()>,
        slot_offsets: SystemParamItem<'w, '_, Self::Param>,
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        let Some(Ok(slot_offset)) = carried.0.get(item.order.0).map(|slot| slot_offsets.get(slot.view)) else { return RenderCommandResult::Skip };
        let mut offsets = bind_group.main_offsets.clone();
        let Some(view_offset) = offsets.first_mut() else { return RenderCommandResult::Skip };
        *view_offset = slot_offset.offset;
        pass.set_bind_group(I, &bind_group.main, &offsets);
        RenderCommandResult::Success
    }
}

type DrawOverlay = (SetItemPipeline, SetSlotViewBindGroup<0>, SetMeshViewBindingArrayBindGroup<1>, SetMeshBindGroup<2>, SetMaterialBindGroup<MATERIAL_BIND_GROUP_INDEX>, DrawMesh);

fn extract_carried_views(
    mut commands: Commands,
    plan: Extract<Option<Res<HudSlotPlan>>>,
    huds: Extract<Query<(Entity, RenderEntity, &Camera, &GlobalTransform, Has<Hdr>, Option<&ColorGrading>, Option<&MipBias>), With<HudCamera>>>,
    mut phases: ResMut<ViewSortedRenderPhases<OverlayItem>>,
) {
    let Ok((main, render, camera, transform, hdr, grading, bias)) = huds.single() else {
        phases.clear();
        return;
    };
    let carried = plan.as_deref().map_or(&[][..], |plan| plan.carried.as_slice());
    let mut views = Vec::new();
    if let Some(rect) = camera.physical_viewport_rect().filter(|rect| camera.is_active && !rect.is_empty()) {
        let size = rect.size().as_vec2();
        let mut group = 0;
        for (call, slot) in carried.iter().enumerate() {
            group += usize::from(call > 0 && slot.clear_z);
            let view = ExtractedView {
                retained_view_entity: RetainedViewEntity::new(main.into(), None, SLOT_SUBVIEWS + slot.slot as u32),
                clip_from_view: PerspectiveProjection { fov: slot.fov, aspect_ratio: size.x / size.y, near: NEAR_CLIPPING_PLANE, ..Default::default() }.get_clip_from_view(),
                world_from_view: *transform,
                clip_from_world: None,
                target_format: if hdr { TextureFormat::Rgba16Float } else { TextureFormat::Rgba8UnormSrgb },
                viewport: UVec4::from((rect.min, rect.size())),
                color_grading: grading.cloned().unwrap_or_default(),
                invert_culling: camera.invert_culling,
            };
            let view = commands.spawn((view, MipBias(bias.map_or(0.0, |bias| bias.0)), CarriedSlotView, TemporaryRenderEntity::default())).id();
            views.push(CarriedView { slot: slot.slot, view, group });
        }
    }
    let hud = RetainedViewEntity::new(main.into(), None, 0);
    phases.retain(|view, _| *view == hud && !views.is_empty());
    if !views.is_empty() {
        phases.prepare_for_new_frame(hud);
    }
    commands.entity(render).try_insert(CarriedViews(views));
}

fn warm_carried_depth(world: &mut World, mut pending: bevy::ecs::system::Local<Option<CachedRenderPipelineId>>, mut done: bevy::ecs::system::Local<bool>) {
    use bevy::material::key::{ErasedMaterialPipelineKey, ErasedMeshPipelineKey};
    use bevy::pbr::{MeshPipelineKey, StandardMaterial, ViewKeyCache, base_specialize};
    use crate::gpu::compiling::CompilingPipelines;

    if !world.get_resource::<CompilingPipelines>().is_some_and(|status| !status.shown()) {
        *done = false;
        *pending = None;
        return;
    }
    if *done {
        return;
    }
    if let Some(id) = *pending {
        *done = world.resource_scope(|world, mut pipelines: bevy::ecs::world::Mut<DepthOnlyPipelines>| {
            pipelines.request(world.resource::<PipelineCache>(), id)
        });
        return;
    }
    let Ok(hud) = world.query_filtered::<&ExtractedView, With<CarriedViews>>().single(world) else { return };
    let Some(&view) = world.resource::<ViewKeyCache>().get(&hud.retained_view_entity) else { return };
    let instances = world.resource::<RenderMeshInstances>();
    let meshes = world.resource::<RenderAssets<RenderMesh>>();
    let materials = world.resource::<ErasedRenderAssets<PreparedMaterial>>();
    let standard = std::any::TypeId::of::<StandardMaterial>();
    let Some((layout, bits, properties)) = world.resource::<RenderMaterialInstances>().instances.iter().find_map(|(&entity, instance)| {
        if instance.asset_id.type_id() != standard {
            return None;
        }
        let mesh = meshes.get(instances.render_mesh_queue_data(entity)?.mesh_asset_id())?;
        if mesh.layout.0.layout().array_stride != 56 || !mesh.layout.0.contains(bevy::mesh::Mesh::ATTRIBUTE_JOINT_INDEX) {
            return None;
        }
        let properties = &materials.get(instance.asset_id)?.properties;
        (properties.alpha_mode == AlphaMode::Opaque).then(|| (mesh.layout.clone(), mesh.key_bits.bits(), properties.clone()))
    }) else { return };
    let mesh_key = view | MeshPipelineKey::from_bits_retain(bits) | properties.mesh_pipeline_key_bits.downcast::<MeshPipelineKey>();
    let key = ErasedMaterialPipelineKey { type_id: standard, mesh_key: ErasedMeshPipelineKey::new(mesh_key), material_key: properties.material_key.clone() };
    *pending = base_specialize(world, key, &layout, &properties).ok();
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn queue_overlay(
    draw_functions: Res<DrawFunctions<OverlayItem>>,
    materials: Res<ErasedRenderAssets<PreparedMaterial>>,
    mesh_instances: Res<RenderMeshInstances>,
    material_instances: Res<RenderMaterialInstances>,
    meshes: Res<RenderAssets<RenderMesh>>,
    allocator: Res<MeshAllocator>,
    instance_buffers: Option<Res<BatchedInstanceBuffers<MeshUniform, MeshInputUniform>>>,
    pipelines: Res<SpecializedMaterialPipelineCache>,
    pipeline_cache: Res<PipelineCache>,
    mut depth_only: ResMut<DepthOnlyPipelines>,
    mut phases: ResMut<ViewSortedRenderPhases<OverlayItem>>,
    views: Query<(&ExtractedView, &RenderVisibleEntities, &CarriedViews)>,
) {
    let draw_function = draw_functions.read().id::<DrawOverlay>();
    for (view, visible, carried) in &views {
        let (Some(phase), Some(view_pipelines), Some(visible)) =
            (phases.get_mut(&view.retained_view_entity), pipelines.get(&view.retained_view_entity), visible.get::<Mesh3d>())
        else {
            continue;
        };
        let rangefinder = view.rangefinder3d();
        for (_, &main_entity) in visible.iter_visible() {
            let Some(mesh_instance) = mesh_instances.render_mesh_queue_data(main_entity) else { continue };
            let Some(call) = mesh_instance.render_layers.as_ref().and_then(slot_of_layers).and_then(|slot| carried.0.iter().position(|view| view.slot == slot)) else {
                continue;
            };
            let (Some(&pipeline), Some(material_instance)) = (view_pipelines.get(&main_entity), material_instances.instances.get(&main_entity)) else { continue };
            let (Some(material), Some(mesh), Some(slabs)) =
                (materials.get(material_instance.asset_id), meshes.get(mesh_instance.mesh_asset_id()), allocator.mesh_slabs(&mesh_instance.mesh_asset_id()))
            else {
                continue;
            };
            let (pass, distance) = match material.properties.alpha_mode {
                AlphaMode::Opaque | AlphaMode::AlphaToCoverage => (OPAQUE_PASS, 0.0),
                AlphaMode::Mask(_) => (1, 0.0),
                AlphaMode::Blend | AlphaMode::Premultiplied | AlphaMode::Add | AlphaMode::Multiply => {
                    let world_from_local = get_mesh_instance_world_from_local(main_entity, mesh_instance.current_uniform_index, &mesh_instances, instance_buffers.as_deref());
                    (2, rangefinder.distance(&world_from_local.transform_point3(mesh.aabb_center)) + material.properties.depth_bias)
                }
            };
            if pass == OPAQUE_PASS {
                depth_only.request(&pipeline_cache, pipeline);
            }
            phase.add_transient(OverlayItem {
                order: (call, pass, FloatOrd(distance)),
                entity: (Entity::PLACEHOLDER, main_entity),
                pipeline,
                draw_function,
                batch_range: 0..1,
                extra_index: PhaseItemExtraIndex::None,
                indexed: slabs.index_slab_id.is_some(),
            });
        }
    }
}

fn depth_only_copy(color: &RenderPipelineDescriptor) -> RenderPipelineDescriptor {
    RenderPipelineDescriptor { label: Some(DEPTH_LABEL.into()), fragment: None, ..color.clone() }
}

fn take_hud_from_main_passes(
    huds: Query<(&ExtractedView, &CarriedViews)>,
    mut opaque: ResMut<ViewBinnedRenderPhases<Opaque3d>>,
    mut masked: ResMut<ViewBinnedRenderPhases<AlphaMask3d>>,
    mut translucent: ResMut<ViewSortedRenderPhases<Transparent3d>>,
) {
    for (view, carried) in &huds {
        if carried.0.is_empty() {
            continue;
        }
        let hud = view.retained_view_entity;
        opaque.retain(|view, _| *view != hud);
        masked.retain(|view, _| *view != hud);
        translucent.retain(|view, _| *view != hud);
    }
}

fn draw_carried_slots(
    world: &World,
    view: ViewQuery<(&ExtractedCamera, &ExtractedView, &ViewTarget, &ViewDepthStencilTexture, &CarriedViews)>,
    phases: Res<ViewSortedRenderPhases<OverlayItem>>,
    depth_only: Res<DepthOnlyPipelines>,
    mut ctx: RenderContext,
) {
    let view_entity = view.entity();
    let (camera, extracted, target, depth, carried) = view.into_inner();
    let Some(phase) = phases.get(&extracted.retained_view_entity) else { return };
    let group_of = |index: usize| carried.0.get(phase.items[index].order.0).map(|view| view.group);
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let count = phase.items.len();
    let mut start = 0;
    loop {
        let end = (start + 1..count).find(|&index| group_of(index) != group_of(start)).unwrap_or(count);
        let early: Vec<OverlayItem> = (start..end)
            .map(|index| &phase.items[index])
            .filter(|item| item.order.1 == OPAQUE_PASS)
            .filter_map(|item| depth_only.by_color.get(&item.pipeline).map(|&pipeline| item.with_pipeline(pipeline)))
            .collect();
        if !early.is_empty() {
            let mut depth_attachment = depth.get_attachment(StoreOp::Store);
            if let Some(ops) = depth_attachment.depth_ops.as_mut() {
                ops.load = LoadOp::Clear(0.0);
            }
            let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
                label: Some(DEPTH_LABEL),
                color_attachments: &[],
                depth_stencil_attachment: Some(depth_attachment),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let span = diagnostics.pass_span(&mut pass, DEPTH_LABEL);
            if let Some(viewport) = &camera.viewport {
                pass.set_camera_viewport(viewport);
            }
            draw_depth_only(world, &mut pass, view_entity, &early);
            span.end(&mut pass);
        }
        let mut depth_attachment = depth.get_attachment(StoreOp::Store);
        if let Some(ops) = depth_attachment.depth_ops.as_mut() {
            ops.load = if early.is_empty() { LoadOp::Clear(0.0) } else { LoadOp::Load };
        }
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some(LABEL),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: Some(depth_attachment),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let span = diagnostics.pass_span(&mut pass, LABEL);
        if let Some(viewport) = &camera.viewport {
            pass.set_camera_viewport(viewport);
        }
        if let Err(error) = phase.render_range(&mut pass, world, view_entity, start..end) {
            bevy::log::warn_once!("a carried HUD slot was not drawn: {error}");
        }
        span.end(&mut pass);
        start = end;
        if start == count {
            break;
        }
    }
}

fn draw_depth_only<'w>(world: &'w World, pass: &mut TrackedRenderPass<'w>, view: Entity, items: &[OverlayItem]) {
    let draw_functions = world.resource::<DrawFunctions<OverlayItem>>();
    let mut draw_functions = draw_functions.write();
    draw_functions.prepare(world);
    for item in items {
        let Some(draw) = draw_functions.get_mut(item.draw_function) else { continue };
        if let Err(error) = draw.draw(world, pass, view, item) {
            bevy::log::warn_once!("a carried HUD slot's depth was not drawn: {error}");
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::FragmentState;

    #[test]
    fn hud_depth_shares_fragment_variants_but_preserves_vertex_and_raster_state() {
        let mut depth = DepthOnlyPipelines::default();
        let mut color = RenderPipelineDescriptor { label: Some("first".into()), fragment: Some(FragmentState::default()), ..Default::default() };
        let id = CachedRenderPipelineId::new;
        depth.register(id(1), &color, |d| {
            assert!(d.fragment.is_none());
            id(10)
        });
        color.label = Some("second".into());
        color.fragment.as_mut().unwrap().shader_defs.push("FRAGMENT_ONLY".into());
        depth.register(id(2), &color, |_| panic!("same depth queued twice"));
        color.vertex.shader_defs.push("SKINNED".into());
        depth.register(id(3), &color, |_| id(11));
        color.primitive.unclipped_depth = true;
        depth.register(id(4), &color, |_| id(12));
        assert_eq!(depth.unique.len(), 3);
        assert_eq!([1, 2, 3, 4].map(|i| depth.by_color[&id(i)].id()), [10, 10, 11, 12]);
    }
}
