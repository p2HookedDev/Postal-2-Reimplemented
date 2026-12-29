use std::any::TypeId;
use std::ops::Range;
use std::sync::Arc;

use bevy::app::{App, Plugin};
use bevy::camera::{Camera, CameraProjection, Hdr, PerspectiveProjection};
use bevy::core_pipeline::core_3d::{AlphaMask3d, Opaque3d, Transparent3d};
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::entity::EntityHash;
use bevy::ecs::prelude::{Commands, Component, Entity, Has, Query, Res, ResMut, Resource, With, World};
use bevy::ecs::query::QueryState;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Local, SystemParamItem};
use bevy::ecs::system::lifetimeless::{Read, SQuery};
use bevy::ecs::world::Mut;
use bevy::material::key::{ErasedMaterialKey, ErasedMaterialPipelineKey, ErasedMeshPipelineKey};
use bevy::material::{AlphaMode, MaterialProperties};
use bevy::math::{FloatOrd, UVec4};
use bevy::mesh::{Mesh, Mesh3d, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{
    DrawMesh, MATERIAL_BIND_GROUP_INDEX, MaterialPipelineSpecializer, MeshInputUniform, MeshPipeline, MeshPipelineKey, MeshUniform, MeshViewBindGroup, PreparedMaterial,
    RenderMaterialInstances, RenderMeshInstances, SetMaterialBindGroup, SetMeshBindGroup, SetMeshViewBindingArrayBindGroup, SpecializedMaterialPipelineCache, StandardMaterial,
    ViewKeyCache, base_specialize, get_mesh_instance_world_from_local,
};
use bevy::render::batching::gpu_preprocessing::BatchedInstanceBuffers;
use bevy::render::camera::{ExtractedCamera, MipBias};
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::mesh::RenderMesh;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::{
    AddRenderCommand, CachedRenderPipelinePhaseItem, DrawFunctionId, DrawFunctions, PhaseItem, PhaseItemExtraIndex, RenderCommand, RenderCommandResult, SetItemPipeline,
    SortedPhaseItem, SortedRenderPhasePlugin, TrackedRenderPass, ViewBinnedRenderPhases, ViewSortedRenderPhases, sort_phase_system,
};
use bevy::render::render_resource::{
    AsBindGroup, CachedRenderPipelineId, LoadOp, PipelineCache, RenderPassDescriptor, RenderPipelineDescriptor, SpecializedMeshPipelines, StoreOp, TextureFormat,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::sync_world::{MainEntity, RenderEntity, TemporaryRenderEntity};
use bevy::render::view::{ColorGrading, ExtractedView, RenderVisibleEntities, RetainedViewEntity, ViewDepthStencilTexture, ViewTarget, ViewUniformOffset};
use bevy::render::{Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderDebugFlags, RenderSystems};
use bevy::transform::components::GlobalTransform;
use indexmap::IndexMap;
use p2_handoff::NEAR_CLIPPING_PLANE;
use rustc_hash::FxHashMap;

use crate::FrameSteps;
use crate::gpu::compiling::CompilingPipelines;
use crate::hud::loading::LoadingBackdrop;
use crate::hud::menu_background::{MenuBackground, Moment, OptionalHudWork};
use crate::hud::overlay_route::{CarriedSlot, HudSlotPlan, slot_of_layers};
use crate::lighting::actor_light::{ActorLitMaterial, HardwareLighting};
use crate::lighting::lamps::ScreenTexture;
use crate::modern::{ModernFlags, ModernKey};
use crate::world::view::HudCamera;

mod other_mode;
use other_mode::{CarriedDraw, ModeLooks, ModeWarmup, OtherMode, Request};

const SLOT_SUBVIEWS: u32 = 64;
const LABEL: &str = "hud_slot_pass";
const DEPTH_LABEL: &str = "hud_slot_depth";
const OPAQUE_PASS: u8 = 0;
const SKINNED_STRIDE: u64 = 56;
const SKINNED_ATTRIBUTES: [MeshVertexAttribute; 5] =
    [Mesh::ATTRIBUTE_POSITION, Mesh::ATTRIBUTE_NORMAL, Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_JOINT_WEIGHT, Mesh::ATTRIBUTE_JOINT_INDEX];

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
        app.add_plugins((SortedRenderPhasePlugin::<OverlayItem, MeshPipeline>::new(RenderDebugFlags::default()), ExtractResourcePlugin::<ModeLooks>::default()));
    }

    fn finish(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_resource::<DrawFunctions<OverlayItem>>()
            .init_gpu_resource::<DepthOnlyPipelines>()
            .init_gpu_resource::<OtherMode>()
            .add_render_command::<OverlayItem, DrawOverlay>()
            .add_systems(ExtractSchedule, extract_carried_views)
            .add_systems(Render, warm_carried_depth.in_set(RenderSystems::Queue).after(queue_overlay))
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

fn depth_groups(slots: &[CarriedSlot]) -> impl Iterator<Item = (usize, &CarriedSlot)> {
    let mut group = 0;
    slots.iter().enumerate().map(move |(index, slot)| {
        group += usize::from(index > 0 && slot.clear_z);
        (group, slot)
    })
}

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
        for (group, slot) in depth_groups(carried) {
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
            let view = commands.spawn((view, MipBias(bias.map_or(0.0, |bias| bias.0)), TemporaryRenderEntity::default())).id();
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

struct CarriedSection {
    layout: MeshVertexBufferLayoutRef,
    mesh_key: MeshPipelineKey,
    properties: Arc<MaterialProperties>,
}

#[derive(Default)]
struct CarriedWarmup {
    section: Option<CarriedSection>,
    look: Option<CarriedLook>,
    color: Option<CachedRenderPipelineId>,
    shown: bool,
}

impl CarriedWarmup {
    fn follow(&mut self, shown: bool, device_changed: bool) {
        if device_changed || (self.shown && !shown) {
            *self = Self::default();
        }
        self.shown = shown;
    }

    fn take_drained(&mut self, moment: Moment) -> Option<((CarriedSection, CarriedLook), CachedRenderPipelineId)> {
        if self.color.is_some() && moment != Moment::Quiet {
            return None;
        }
        self.section.take().zip(self.look.take()).zip(self.color.take())
    }
}

#[derive(Clone, Copy, PartialEq)]
struct CarriedLook {
    hud: RetainedViewEntity,
    mesh: MeshPipelineKey,
    modern: ModernKey,
    screen_bound: bool,
}

fn warm_carried_depth(world: &mut World, huds: &mut QueryState<&ExtractedView, With<CarriedViews>>, mut warmup: Local<CarriedWarmup>) {
    let next = world.get_resource_mut::<OtherMode>().and_then(|mut other| other.next.take());
    let Some(compiling) = world.get_resource::<CompilingPipelines>() else {
        *warmup = CarriedWarmup::default();
        return;
    };
    let shown = compiling.shown();
    let background = world.get_resource::<MenuBackground>().copied().unwrap_or_default();
    let backdrop = world.get_resource::<LoadingBackdrop>().copied().unwrap_or_default();
    let moment = Moment::now(compiling, background, backdrop, world.get_resource::<OptionalHudWork>());
    warmup.follow(shown, world.is_resource_changed::<RenderDevice>());
    if shown {
        // The load screen waits for every requested pipeline, so the optional masked one waits for play.
        if let Some(((section, look), color)) = warmup.take_drained(moment)
            && carried_look(world, huds, &section) == Some(look)
            && carried_pair_ready(world, color)
        {
            let CarriedSection { layout, properties, .. } = section;
            Request { key: look.masked().pipeline_key(), layout, properties, hud_format: look.mesh.target_format() }.send(world, moment);
        } else if let Some(next) = next.filter(|_| moment != Moment::Busy) {
            next.send(world, moment);
        }
        return;
    }
    if let Some(id) = warmup.color
        && !world.get_resource::<DepthOnlyPipelines>().is_some_and(|depth| depth.by_color.contains_key(&id))
    {
        world.try_resource_scope(|world, mut depth: Mut<DepthOnlyPipelines>| world.get_resource::<PipelineCache>().is_some_and(|cache| depth.request(cache, id)));
    }
    if warmup.section.is_none() {
        warmup.section = carried_section(world);
    }
    let CarriedWarmup { section: Some(section), look: warmed, color, .. } = &mut *warmup else { return };
    let Some(look) = carried_look(world, huds, section) else { return };
    if *warmed == Some(look) {
        return;
    }
    let can_specialize = world.contains_resource::<PipelineCache>()
        && world.contains_resource::<MeshPipeline>()
        && world.contains_resource::<SpecializedMeshPipelines<MaterialPipelineSpecializer>>();
    if can_specialize {
        *warmed = Some(look);
        *color = base_specialize(world, look.pipeline_key(), &section.layout, &section.properties).ok();
    }
}

fn carried_look(world: &World, huds: &mut QueryState<&ExtractedView, With<CarriedViews>>, section: &CarriedSection) -> Option<CarriedLook> {
    let hud = huds.single(world).ok()?.retained_view_entity;
    let &view = world.get_resource::<ViewKeyCache>()?.get(&hud)?;
    CarriedLook::from_view(world, hud, view | section.mesh_key)
}

fn carried_pair_ready(world: &World, color: CachedRenderPipelineId) -> bool {
    let (Some(cache), Some(depth)) = (world.get_resource::<PipelineCache>(), world.get_resource::<DepthOnlyPipelines>()) else { return false };
    let ready = |id: CachedRenderPipelineId| cache.get_render_pipeline(id).is_some();
    ready(color) && depth.by_color.get(&color).copied().is_some_and(ready)
}

fn carried_section(world: &World) -> Option<CarriedSection> {
    let materials = world.get_resource::<ErasedRenderAssets<PreparedMaterial>>()?;
    let mut looks = materials.iter().filter(|(id, _)| id.type_id() == TypeId::of::<ActorLitMaterial>()).map(|(_, material)| &material.properties);
    let properties = looks.find(|look| look.alpha_mode == AlphaMode::Opaque && !look.reads_view_transmission_texture)?.clone();
    let mesh = world.get_resource::<RenderAssets<RenderMesh>>()?.iter().map(|(_, mesh)| mesh).find(|mesh| {
        let layout = &mesh.layout.0;
        mesh.primitive_topology() == PrimitiveTopology::TriangleList
            && layout.layout().array_stride == SKINNED_STRIDE
            && SKINNED_ATTRIBUTES.into_iter().all(|attribute| layout.contains(attribute))
    })?;
    let mesh_key = MeshPipelineKey::from_bits_retain(mesh.key_bits.bits()) | properties.mesh_pipeline_key_bits.downcast::<MeshPipelineKey>();
    Some(CarriedSection { layout: mesh.layout.clone(), mesh_key, properties })
}

impl CarriedLook {
    fn from_view(world: &World, hud: RetainedViewEntity, mesh: MeshPipelineKey) -> Option<Self> {
        let modern = world.get_resource::<ModernFlags>()?.key;
        let screen_bound = world.get_resource::<ScreenTexture>().is_some_and(|screen| screen.image.is_some());
        Some(Self { hud, mesh, modern, screen_bound })
    }

    fn masked(self) -> Self {
        Self { mesh: self.mesh | MeshPipelineKey::MAY_DISCARD, ..self }
    }

    fn pipeline_key(self) -> ErasedMaterialPipelineKey {
        let look = ActorLitMaterial {
            base: StandardMaterial { normal_map_texture: self.screen_bound.then(Default::default), ..Default::default() },
            extension: HardwareLighting { overlay: true, modern: self.modern, ..Default::default() },
        };
        ErasedMaterialPipelineKey {
            type_id: TypeId::of::<ActorLitMaterial>(),
            mesh_key: ErasedMeshPipelineKey::new(self.mesh),
            material_key: ErasedMaterialKey::new(look.bind_group_data()),
        }
    }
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
    mut mode_warmup: ModeWarmup,
    mut phases: ResMut<ViewSortedRenderPhases<OverlayItem>>,
    views: Query<(&ExtractedView, &RenderVisibleEntities, &CarriedViews)>,
) {
    let draw_function = draw_functions.read().id::<DrawOverlay>();
    let mut other_mode_pending = false;
    for (view, visible, carried) in &views {
        let (Some(phase), Some(view_pipelines), Some(visible)) =
            (phases.get_mut(&view.retained_view_entity), pipelines.get(&view.retained_view_entity), visible.get::<Mesh3d>())
        else {
            continue;
        };
        let Some(first) = carried.0.first() else { continue };
        let rangefinder = view.rangefinder3d();
        let mut plan = mode_warmup.plan(view.retained_view_entity);
        for (_, &main_entity) in visible.iter_visible() {
            let Some(mesh_instance) = mesh_instances.render_mesh_queue_data(main_entity) else { continue };
            let Some(slot) = mesh_instance.render_layers.as_ref().and_then(slot_of_layers) else { continue };
            let Some(call) = slot.checked_sub(first.slot).filter(|&call| call < carried.0.len()) else { continue };
            let (Some(&pipeline), Some(material_instance)) = (view_pipelines.get(&main_entity), material_instances.instances.get(&main_entity)) else { continue };
            let (Some(material), Some(mesh), Some(slabs)) =
                (materials.get(material_instance.asset_id), meshes.get(mesh_instance.mesh_asset_id()), allocator.mesh_slabs(&mesh_instance.mesh_asset_id()))
            else {
                continue;
            };
            let (pass, distance) = match material.properties.alpha_mode {
                AlphaMode::Opaque => (OPAQUE_PASS, 0.0),
                AlphaMode::Mask(_) | AlphaMode::AlphaToCoverage => (1, 0.0),
                AlphaMode::Blend | AlphaMode::Premultiplied | AlphaMode::Add | AlphaMode::Multiply => {
                    let world_from_local = get_mesh_instance_world_from_local(main_entity, mesh_instance.current_uniform_index, &mesh_instances, instance_buffers.as_deref());
                    (2, rangefinder.distance(&world_from_local.transform_point3(mesh.aabb_center)) + material.properties.depth_bias)
                }
            };
            if pass == OPAQUE_PASS {
                depth_only.request(&pipeline_cache, pipeline);
            }
            if let Some(plan) = &mut plan {
                let draw = CarriedDraw { color: pipeline, pass, material: material_instance.asset_id.type_id(), mesh, properties: &material.properties };
                mode_warmup.follow(plan, &draw, &pipeline_cache);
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
        if let Some(plan) = plan {
            other_mode_pending |= mode_warmup.finish(plan, &pipeline_cache, &mut depth_only);
        }
    }
    mode_warmup.report(other_mode_pending);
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
    let cache = world.resource::<PipelineCache>();
    let group_of = |index: usize| carried.0.get(phase.items[index].order.0).map(|view| view.group);
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let count = phase.items.len();
    let mut start = 0;
    loop {
        let end = (start + 1..count).find(|&index| group_of(index) != group_of(start)).unwrap_or(count);
        let early: Vec<OverlayItem> = (start..end)
            .map(|index| &phase.items[index])
            .filter(|item| item.order.1 == OPAQUE_PASS && cache.get_render_pipeline(item.pipeline).is_some())
            .filter_map(|item| depth_only.by_color.get(&item.pipeline).map(|&pipeline| item.with_pipeline(pipeline)))
            .collect();
        let mut depth_attachment = depth.get_attachment(StoreOp::Store);
        // A later clear still applies when every draw before it was culled.
        if start < end && group_of(start) != Some(0)
            && let Some(ops) = depth_attachment.depth_ops.as_mut()
        {
            ops.load = LoadOp::Clear(0.0);
        }
        if !early.is_empty() {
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
            depth_attachment = depth.get_attachment(StoreOp::Store);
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
#[path = "../../../p2-tests/unit/p2-render/hud/slot_pass.rs"]
mod tests;
