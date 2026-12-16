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
use bevy::math::{Mat4, Vec2, Vec3};
use bevy::mesh::Mesh;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::{Render, RenderApp};
use bevy::transform::TransformSystems;

use super::book::MoverTileGpu;
use super::LampRenderSystems;
use super::direction_cells::DirectionCells;
use super::mover_pass::{self, draw_mover_tiles};
use super::mover_pick::pick_mover_tiles;
use crate::gpu::shaders::add_shaders;
use crate::lighting::actor_light::HardwareLighting;
use crate::world::blended::OpaqueDecals;
use crate::world::lightmapped::BakedLight;
use crate::world::mesh_light::DynamicLit;

pub(super) const MOST_MOVER_TILES: usize = 1024;

pub(super) const TILE_MARGIN: f32 = 1.1;
pub(super) const WIDEST_TILE: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Drawn {
    Kept,
    Again,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MoverTile {
    pub(super) mover: u32,
    pub(super) lamp: u32,
    pub(super) lamp_at: Vec3,
    pub(super) lamp_radius: f32,
    pub(super) axis: Vec3,
    pub(super) tan_half: f32,
    pub(super) near: f32,
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) size: u32,
    pub(super) fade: f32,
    pub(super) drawn: Drawn,
}

impl MoverTile {
    pub(super) fn sides(&self) -> (Vec3, Vec3) {
        let helper = if self.axis.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
        let right = helper.cross(self.axis).normalize();
        (right, self.axis.cross(right))
    }

    pub(super) fn gpu(&self) -> MoverTileGpu {
        let (right, up) = self.sides();
        MoverTileGpu {
            axis: self.axis,
            tan_half: self.tan_half,
            right,
            size: self.size as f32,
            up,
            fade: self.fade,
            corner: Vec2::new(self.x as f32, self.y as f32),
            unused: Vec2::ZERO,
        }
    }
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
    pub(super) tiles: Vec<MoverTile>,
    pub(super) casters: Vec<MoverCaster>,
    pub(super) joints: Vec<Mat4>,
    pub(super) tile_cells: DirectionCells,
}

impl MoverTiles {
    pub fn counts(&self) -> (usize, usize) {
        (self.tiles.len(), self.tiles.chunk_by(|a, b| a.lamp == b.lamp).map(<[MoverTile]>::len).max().unwrap_or(0))
    }
}

/// People's and props' shadows from lamps: tiles picked in the main world, drawn into the lamp atlas each frame.
pub(super) struct MoverTilesPlugin;

impl Plugin for MoverTilesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MoverTiles>();
        app.add_systems(PostUpdate, pick_mover_tiles.after(TransformSystems::Propagate).after(VisibilitySystems::CalculateBounds));
        app.add_plugins(ExtractResourcePlugin::<MoverTiles>::default());
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [mover_pass::FILE]);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(Render, draw_mover_tiles.in_set(LampRenderSystems::MoverTiles));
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

    #[test]
    fn a_tiles_sides_are_square_to_its_axis_and_to_each_other_whichever_way_it_looks() {
        for axis in [Vec3::X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::new(0.3, -0.92, 0.25).normalize(), Vec3::new(-0.6, 0.1, 0.79).normalize()] {
            let tile = MoverTile { mover: 0, lamp: 0, lamp_at: Vec3::ZERO, lamp_radius: 1.0, axis, tan_half: 0.5, near: 0.0, x: 0, y: 0, size: 64, fade: 1.0, drawn: Drawn::Again };
            let (right, up) = tile.sides();
            assert!((right.length() - 1.0).abs() < 1e-5 && (up.length() - 1.0).abs() < 1e-5, "{axis}");
            assert!(right.dot(axis).abs() < 1e-5 && up.dot(axis).abs() < 1e-5 && right.dot(up).abs() < 1e-5, "{axis}");
            assert!(right.cross(up).dot(axis) > 0.99, "{axis}");
        }
    }
}
