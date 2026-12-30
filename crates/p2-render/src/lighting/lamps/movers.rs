use std::ops::Range;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{AssetEvent, AssetEventSystems, AssetId, Assets, UntypedAssetId};
use bevy::camera::visibility::VisibilitySystems;
use bevy::color::Alpha;
use bevy::ecs::message::{MessageCursor, Messages};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::prelude::{Changed, DetectChanges, Entity, Local, Or, Query, RemovedComponents, Res, ResMut, Resource, With};
use bevy::ecs::system::SystemParam;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::pbr::{ExtendedMaterial, Material, MeshMaterial3d, StandardMaterial};
use bevy::math::{Mat4, Vec3, Vec4};
use bevy::mesh::Mesh;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp};
use bevy::transform::TransformSystems;
use rustc_hash::FxHashMap;

use super::LampRenderSystems;
use super::atlas_draw;
use super::mover_pick::pick_mover_casts;
use super::resting::{RestingProps, list_resting_props};
use crate::gpu::shaders::add_shaders;
use crate::lighting::actor_light::HardwareLighting;
use crate::world::blended::OpaqueDecals;
use crate::world::components::{FollowActor, FollowBone};
use crate::world::lightmapped::BakedLight;
use crate::world::mesh_light::DynamicLit;
use crate::world::scene::caster_mode;
use crate::world::shader_layers::divides;
use crate::world::view::{AnimatedMaterials, MaterialId, MovingParts};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MoverLit {
    pub(super) mover: u32,
    pub(super) lamp: u32,
    pub(super) center: Vec3,
    pub(super) half: Vec3,
}

impl MoverLit {
    pub(super) fn key(&self) -> (u32, u32) {
        (self.lamp, self.mover)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct MoverCaster {
    pub(super) mesh: AssetId<Mesh>,
    pub(super) world_from_mesh: Mat4,
    pub(super) joints: Option<Range<u32>>,
    pub(super) mover: u32,
    pub(super) cut: Option<CasterCut>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CasterCut {
    pub(super) image: AssetId<Image>,
    pub(super) cutoff: f32,
    pub(super) uv: [Vec4; 2],
}

pub(super) type CutKey = (AssetId<Image>, u32, [[u32; 4]; 2]);

impl CasterCut {
    pub(super) fn key(self) -> CutKey {
        (self.image, self.cutoff.to_bits(), self.uv.map(|row| row.to_array().map(f32::to_bits)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum SectionCast {
    Skip,
    Solid,
    Masked(CasterCut),
}

type CastInputs = Option<SectionCast>;
pub(super) type CastMaterials = FxHashMap<UntypedAssetId, CastInputs>;

fn cast_inputs<M: Material + MovingParts>(id: AssetId<M>, store: Option<&Assets<M>>, animated: Option<&AnimatedMaterials>) -> CastInputs
where
    MaterialId: From<AssetId<M>>,
{
    let material = store?.get(id)?;
    let (base, layers) = material.base_with_layers()?;
    let cutoff = match caster_mode(base.alpha_mode, base.base_color.alpha()) {
        AlphaMode::Opaque => return Some(SectionCast::Solid),
        AlphaMode::Mask(cutoff @ ..=1.0) => cutoff,
        _ => return Some(SectionCast::Skip),
    };
    if let Some((image, uv)) = material.staged_opacity() {
        return Some(SectionCast::Masked(CasterCut { image, cutoff, uv }));
    }
    let image = base.base_color_texture.as_ref().or_else(|| animated?.stage_base(id.into()));
    let Some(image) = image else { return Some(SectionCast::Solid) };
    let uv = if let Some(layers) = layers.filter(|layers| divides(layers.base_u, layers.base_v)) {
        [layers.base_u, layers.base_v]
    } else {
        let [a, d, b, e, c, f] = base.uv_transform.to_cols_array();
        [Vec4::new(a, b, c, 0.0), Vec4::new(d, e, f, 0.0)]
    };
    Some(SectionCast::Masked(CasterCut { image: image.id(), cutoff, uv }))
}

#[derive(SystemParam)]
pub(super) struct MaterialOf<'w, 's, M: Material + MovingParts> {
    handles: Query<'w, 's, &'static MeshMaterial3d<M>>,
    store: Option<Res<'w, Assets<M>>>,
}

impl<M: Material + MovingParts> MaterialOf<'_, '_, M>
where
    MaterialId: From<AssetId<M>>,
{
    fn inputs(&self, entity: Entity, animated: Option<&AnimatedMaterials>) -> CastInputs {
        self.used(entity, animated)?.1
    }

    fn used(&self, entity: Entity, animated: Option<&AnimatedMaterials>) -> Option<(UntypedAssetId, CastInputs)> {
        let id = self.handles.get(entity).ok()?.0.id();
        Some((id.untyped(), cast_inputs(id, self.store.as_deref(), animated)))
    }
}

#[derive(SystemParam)]
pub(super) struct MaterialChanges<'w, 's, M: Material + MovingParts> {
    given: Query<'w, 's, (), (Changed<MeshMaterial3d<M>>, Or<(With<FollowActor>, With<FollowBone>)>)>,
    taken: RemovedComponents<'w, 's, MeshMaterial3d<M>>,
    store: Option<Res<'w, Assets<M>>>,
    events: Option<Res<'w, Messages<AssetEvent<M>>>>,
    cursor: Local<'s, MessageCursor<AssetEvent<M>>>,
}

impl<M: Material + MovingParts> MaterialChanges<'_, '_, M>
where
    MaterialId: From<AssetId<M>>,
{
    fn any(&mut self, used: &CastMaterials, follower: &impl Fn(Entity) -> bool, animated: Option<&AnimatedMaterials>) -> bool {
        let edited = self.events.as_deref().is_some_and(|events| {
            self.cursor.read(events).fold(false, |edited, event| {
                let (AssetEvent::Added { id } | AssetEvent::Modified { id } | AssetEvent::Removed { id } | AssetEvent::Unused { id } | AssetEvent::LoadedWithDependencies { id }) = event;
                let now = || cast_inputs(*id, self.store.as_deref(), animated);
                edited | used.get(&id.untyped()).is_some_and(|&was| was != now())
            })
        });
        let taken = self.taken.read().fold(false, |taken, entity| taken | follower(entity));
        edited | taken | !self.given.is_empty()
    }
}

#[derive(SystemParam)]
pub(super) struct SectionCasts<'w, 's> {
    standard: MaterialOf<'w, 's, StandardMaterial>,
    lit: MaterialOf<'w, 's, ExtendedMaterial<StandardMaterial, DynamicLit>>,
    actor: MaterialOf<'w, 's, ExtendedMaterial<StandardMaterial, HardwareLighting>>,
    baked: MaterialOf<'w, 's, ExtendedMaterial<StandardMaterial, BakedLight>>,
    blended: MaterialOf<'w, 's, ExtendedMaterial<StandardMaterial, OpaqueDecals>>,
    animated: Option<Res<'w, AnimatedMaterials>>,
}

impl SectionCasts<'_, '_> {
    pub(super) fn of(&self, entity: Entity) -> Option<Option<CasterCut>> {
        let held = self.animated.as_deref();
        let inputs = self.standard.inputs(entity, held)
            .or_else(|| self.lit.inputs(entity, held))
            .or_else(|| self.actor.inputs(entity, held))
            .or_else(|| self.baked.inputs(entity, held))
            .or_else(|| self.blended.inputs(entity, held));
        match inputs.unwrap_or(SectionCast::Solid) {
            SectionCast::Skip => None,
            SectionCast::Solid => Some(None),
            SectionCast::Masked(cut) => Some(Some(cut)),
        }
    }

    pub(super) fn materials(&self, entity: Entity) -> impl Iterator<Item = (UntypedAssetId, CastInputs)> {
        let held = self.animated.as_deref();
        [self.standard.used(entity, held), self.lit.used(entity, held), self.actor.used(entity, held), self.baked.used(entity, held), self.blended.used(entity, held)].into_iter().flatten()
    }
}

#[derive(SystemParam)]
pub(super) struct SectionChanges<'w, 's> {
    standard: MaterialChanges<'w, 's, StandardMaterial>,
    lit: MaterialChanges<'w, 's, ExtendedMaterial<StandardMaterial, DynamicLit>>,
    actor: MaterialChanges<'w, 's, ExtendedMaterial<StandardMaterial, HardwareLighting>>,
    baked: MaterialChanges<'w, 's, ExtendedMaterial<StandardMaterial, BakedLight>>,
    blended: MaterialChanges<'w, 's, ExtendedMaterial<StandardMaterial, OpaqueDecals>>,
    animated: Option<Res<'w, AnimatedMaterials>>,
}

impl SectionChanges<'_, '_> {
    pub(super) fn any(&mut self, used: &CastMaterials, follower: &impl Fn(Entity) -> bool) -> bool {
        let held = self.animated.as_deref();
        self.standard.any(used, follower, held) | self.lit.any(used, follower, held) | self.actor.any(used, follower, held) | self.baked.any(used, follower, held) | self.blended.any(used, follower, held)
    }
}

#[derive(Resource, Clone, Default)]
pub struct MoverCasts {
    pub(super) lit: Vec<MoverLit>,
    pub(super) casters: Vec<MoverCaster>,
    pub(super) joints: Vec<Mat4>,
    pub(super) boxes: Vec<(Vec3, Vec3)>,
    pub(super) sunlit: Vec<bool>,
}

impl MoverCasts {
    pub fn counts(&self) -> (usize, usize) {
        (self.lit.len(), self.lit.chunk_by(|a, b| a.lamp == b.lamp).map(<[MoverLit]>::len).max().unwrap_or(0))
    }
}

fn extract_mover_casts(main: Res<MainWorld>, mut render: ResMut<MoverCasts>) {
    let Some(casts) = main.get_resource_ref::<MoverCasts>().filter(|casts| casts.is_changed()) else { return };
    render.lit.clone_from(&casts.lit);
    render.boxes.clone_from(&casts.boxes);
    render.casters.clone_from(&casts.casters);
    render.joints.clone_from(&casts.joints);
    render.sunlit.clone_from(&casts.sunlit);
}

pub(super) struct MoverCastsPlugin;

impl Plugin for MoverCastsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MoverCasts>().init_resource::<RestingProps>();
        app.add_systems(PostUpdate, (pick_mover_casts, list_resting_props.after(AssetEventSystems)).after(TransformSystems::Propagate).after(VisibilitySystems::CalculateBounds));
        app.add_plugins(ExtractResourcePlugin::<RestingProps>::default());
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [atlas_draw::FILE]);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.init_resource::<MoverCasts>().init_resource::<atlas_draw::CasterShare>().init_resource::<atlas_draw::CubeAtlasState>();
            render.add_systems(ExtractSchedule, (extract_mover_casts, atlas_draw::invalidate_changed_masks));
            render.add_systems(Render, atlas_draw::draw_cube_atlas.in_set(LampRenderSystems::Atlas));
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/lighting/lamps/movers.rs"]
mod tests;
