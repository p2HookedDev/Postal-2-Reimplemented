use std::ops::Range;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{AssetEvent, AssetEventSystems, AssetId, Assets, Handle, UntypedAssetId};
use bevy::camera::visibility::VisibilitySystems;
use bevy::ecs::message::{MessageCursor, Messages};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::prelude::{Changed, DetectChanges, Entity, Local, Or, Query, RemovedComponents, Res, ResMut, Resource, With};
use bevy::ecs::system::SystemParam;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::pbr::{ExtendedMaterial, Material, MaterialExtension, MeshMaterial3d, StandardMaterial};
use bevy::math::{Mat4, Vec3};
use bevy::mesh::Mesh;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderStartup};
use bevy::transform::TransformSystems;
use rustc_hash::FxHashMap;

use super::LampRenderSystems;
use super::mover_pass::{self, draw_caster_pages};
use super::mover_pick::pick_mover_casts;
use super::page_bounds::{self, init_page_bounds};
use super::page_pool::run_page_pool;
use super::resting::{RestingProps, RestingRetry, list_resting_props, stale_resting_pages};
use crate::gpu::shaders::add_shaders;
use crate::lighting::actor_light::HardwareLighting;
use crate::world::blended::OpaqueDecals;
use crate::world::components::{FollowActor, FollowBone};
use crate::world::lightmapped::BakedLight;
use crate::world::mesh_light::DynamicLit;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MoverLit {
    pub(super) mover: u32,
    pub(super) lamp: u32,
    pub(super) center: Vec3,
    pub(super) half: Vec3,
    pub(super) rank: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct MoverCaster {
    pub(super) mesh: AssetId<Mesh>,
    pub(super) world_from_mesh: Mat4,
    pub(super) joints: Option<Range<u32>>,
    pub(super) mover: u32,
    pub(super) cut: Option<(AssetId<Image>, f32)>,
}

fn section_cast(mode: AlphaMode, image: Option<&Handle<Image>>) -> Option<Option<(AssetId<Image>, f32)>> {
    match (mode, image) {
        (AlphaMode::Mask(cutoff @ ..=1.0), Some(image)) => Some(Some((image.id(), cutoff))),
        // A staged material keeps its images in its layers, not the base: it casts solid, as before alpha tests.
        (AlphaMode::Opaque, _) | (AlphaMode::Mask(..=1.0), None) => Some(None),
        _ => None,
    }
}

fn cast_inputs(base: Option<&StandardMaterial>) -> Option<(AlphaMode, Option<AssetId<Image>>)> {
    base.map(|base| (base.alpha_mode, base.base_color_texture.as_ref().map(Handle::id)))
}

pub(super) trait BaseOf {
    fn base_of(&self) -> &StandardMaterial;
}

impl BaseOf for StandardMaterial {
    fn base_of(&self) -> &StandardMaterial {
        self
    }
}

impl<E: MaterialExtension> BaseOf for ExtendedMaterial<StandardMaterial, E> {
    fn base_of(&self) -> &StandardMaterial {
        &self.base
    }
}

#[derive(SystemParam)]
pub(super) struct MaterialOf<'w, 's, M: Material + BaseOf> {
    handles: Query<'w, 's, &'static MeshMaterial3d<M>>,
    store: Option<Res<'w, Assets<M>>>,
}

impl<M: Material + BaseOf> MaterialOf<'_, '_, M> {
    fn base(&self, entity: Entity) -> Option<&StandardMaterial> {
        Some(self.store.as_deref()?.get(&self.handles.get(entity).ok()?.0)?.base_of())
    }

    fn used(&self, entity: Entity) -> Option<(UntypedAssetId, Option<(AlphaMode, Option<AssetId<Image>>)>)> {
        let handle = &self.handles.get(entity).ok()?.0;
        Some((handle.id().untyped(), cast_inputs(self.store.as_deref().and_then(|store| store.get(handle)).map(BaseOf::base_of))))
    }
}

#[derive(SystemParam)]
pub(super) struct MaterialChanges<'w, 's, M: Material + BaseOf> {
    given: Query<'w, 's, (), (Changed<MeshMaterial3d<M>>, Or<(With<FollowActor>, With<FollowBone>)>)>,
    taken: RemovedComponents<'w, 's, MeshMaterial3d<M>>,
    store: Option<Res<'w, Assets<M>>>,
    events: Option<Res<'w, Messages<AssetEvent<M>>>>,
    cursor: Local<'s, MessageCursor<AssetEvent<M>>>,
}

impl<M: Material + BaseOf> MaterialChanges<'_, '_, M> {
    fn any(&mut self, used: &FxHashMap<UntypedAssetId, Option<(AlphaMode, Option<AssetId<Image>>)>>, follower: &impl Fn(Entity) -> bool) -> bool {
        let edited = self.events.as_deref().is_some_and(|events| {
            self.cursor.read(events).fold(false, |edited, event| {
                let (AssetEvent::Added { id } | AssetEvent::Modified { id } | AssetEvent::Removed { id } | AssetEvent::Unused { id } | AssetEvent::LoadedWithDependencies { id }) = event;
                let now = || cast_inputs(self.store.as_deref().and_then(|store| store.get(*id)).map(BaseOf::base_of));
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
}

impl SectionCasts<'_, '_> {
    /// None: the section casts no lamp shadow; a section with no known material casts solid.
    pub(super) fn of(&self, entity: Entity) -> Option<Option<(AssetId<Image>, f32)>> {
        let base = self.standard.base(entity).or_else(|| self.lit.base(entity)).or_else(|| self.actor.base(entity)).or_else(|| self.baked.base(entity)).or_else(|| self.blended.base(entity));
        base.map_or(Some(None), |base| section_cast(base.alpha_mode, base.base_color_texture.as_ref()))
    }

    pub(super) fn materials(&self, entity: Entity) -> impl Iterator<Item = (UntypedAssetId, Option<(AlphaMode, Option<AssetId<Image>>)>)> {
        [self.standard.used(entity), self.lit.used(entity), self.actor.used(entity), self.baked.used(entity), self.blended.used(entity)].into_iter().flatten()
    }
}

#[derive(SystemParam)]
pub(super) struct SectionChanges<'w, 's> {
    standard: MaterialChanges<'w, 's, StandardMaterial>,
    lit: MaterialChanges<'w, 's, ExtendedMaterial<StandardMaterial, DynamicLit>>,
    actor: MaterialChanges<'w, 's, ExtendedMaterial<StandardMaterial, HardwareLighting>>,
    baked: MaterialChanges<'w, 's, ExtendedMaterial<StandardMaterial, BakedLight>>,
    blended: MaterialChanges<'w, 's, ExtendedMaterial<StandardMaterial, OpaqueDecals>>,
}

impl SectionChanges<'_, '_> {
    /// Every kind's news is read, so none is seen twice.
    pub(super) fn any(&mut self, used: &FxHashMap<UntypedAssetId, Option<(AlphaMode, Option<AssetId<Image>>)>>, follower: &impl Fn(Entity) -> bool) -> bool {
        self.standard.any(used, follower) | self.lit.any(used, follower) | self.actor.any(used, follower) | self.baked.any(used, follower) | self.blended.any(used, follower)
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

/// Hands a changed pick to the render world as a copy: the next pick compares against this one, so a pose that comes
/// back to an older pick's is still news.
fn extract_mover_casts(main: Res<MainWorld>, mut render: ResMut<MoverCasts>) {
    let Some(casts) = main.get_resource_ref::<MoverCasts>().filter(|casts| casts.is_changed()) else { return };
    render.lit.clone_from(&casts.lit);
    render.boxes.clone_from(&casts.boxes);
    render.casters.clone_from(&casts.casters);
    render.joints.clone_from(&casts.joints);
    render.sunlit.clone_from(&casts.sunlit);
}

/// People's and props' shadows from lamps: mover and lamp pairs picked in the main world, drawn into the shadow pages each frame.
pub(super) struct MoverCastsPlugin;

impl Plugin for MoverCastsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MoverCasts>().init_resource::<RestingProps>();
        app.add_systems(PostUpdate, (pick_mover_casts, list_resting_props.after(AssetEventSystems)).after(TransformSystems::Propagate).after(VisibilitySystems::CalculateBounds));
        app.add_plugins(ExtractResourcePlugin::<RestingProps>::default());
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [mover_pass::FILE, page_bounds::FILE]);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.init_resource::<RestingRetry>().init_resource::<MoverCasts>();
            render.add_systems(ExtractSchedule, extract_mover_casts);
            render.add_systems(RenderStartup, init_page_bounds);
            render.add_systems(Render, stale_resting_pages.in_set(LampRenderSystems::Pages).before(run_page_pool));
            render.add_systems(Render, draw_caster_pages.in_set(LampRenderSystems::Pages).after(run_page_pool));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_casts_as_the_static_atlas_takes_it() {
        let image = Handle::<Image>::default();
        assert_eq!(section_cast(AlphaMode::Opaque, None), Some(None));
        assert_eq!(section_cast(AlphaMode::Mask(0.5), Some(&image)), Some(Some((image.id(), 0.5))));
        assert_eq!(section_cast(AlphaMode::Mask(0.5), None), Some(None));
        assert_eq!(section_cast(AlphaMode::Mask(2.0), Some(&image)), None);
        assert_eq!(section_cast(AlphaMode::Blend, Some(&image)), None);
        assert_eq!(section_cast(AlphaMode::Add, None), None);
    }
}
