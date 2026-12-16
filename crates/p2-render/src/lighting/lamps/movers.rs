use std::ops::Range;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::AssetId;
use bevy::camera::visibility::VisibilitySystems;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::prelude::Resource;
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
