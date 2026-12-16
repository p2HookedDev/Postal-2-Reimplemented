use std::ops::Range;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{AssetId, Assets, Handle};
use bevy::camera::visibility::VisibilitySystems;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::prelude::{Entity, Query, Res, Resource};
use bevy::ecs::system::SystemParam;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::pbr::{ExtendedMaterial, Material, MaterialExtension, MeshMaterial3d, StandardMaterial};
use bevy::math::{Mat4, Vec3};
use bevy::mesh::Mesh;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::{Render, RenderApp};
use bevy::transform::TransformSystems;

use super::LampRenderSystems;
use super::mover_pass::{self, draw_mover_pages};
use super::mover_pick::pick_mover_tiles;
use super::page_pool::run_page_pool;
use super::resting::{RestingProps, RestingRetry, list_resting_props, stale_resting_pages};
use crate::gpu::shaders::add_shaders;
use crate::lighting::actor_light::HardwareLighting;
use crate::world::blended::OpaqueDecals;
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
}

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub struct MoverTiles {
    pub(super) lit: Vec<MoverLit>,
    pub(super) casters: Vec<MoverCaster>,
    pub(super) joints: Vec<Mat4>,
}

impl MoverTiles {
    pub fn counts(&self) -> (usize, usize) {
        (self.lit.len(), self.lit.chunk_by(|a, b| a.lamp == b.lamp).map(<[MoverLit]>::len).max().unwrap_or(0))
    }
}

/// People's and props' shadows from lamps: mover and lamp pairs picked in the main world, drawn into the shadow pages each frame.
pub(super) struct MoverTilesPlugin;

impl Plugin for MoverTilesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MoverTiles>().init_resource::<RestingProps>();
        app.add_systems(PostUpdate, (pick_mover_tiles, list_resting_props).after(TransformSystems::Propagate).after(VisibilitySystems::CalculateBounds));
        app.add_plugins((ExtractResourcePlugin::<MoverTiles>::default(), ExtractResourcePlugin::<RestingProps>::default()));
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [mover_pass::FILE]);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.init_resource::<RestingRetry>();
            render.add_systems(Render, stale_resting_pages.in_set(LampRenderSystems::Pages).before(run_page_pool));
            render.add_systems(Render, draw_mover_pages.in_set(LampRenderSystems::Pages).after(super::page_draws::draw_lamp_pages));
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
