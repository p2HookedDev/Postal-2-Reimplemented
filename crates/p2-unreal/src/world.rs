use std::sync::Arc;

use p2_assets::Model;
use p2_collision::StaticWorld;
use p2_math::Vector;
use p2_package::PackageId;

use rustc_hash::FxHashMap;

use crate::{LoaderRef, NameId, ObjectId, Vm};
use crate::classes;

mod build;
mod sun_corona;
#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/world/surfaces.rs"]
mod surfaces;
mod tracing;

pub(crate) struct LevelMesh {
    pub(crate) vertices: Vec<[f32; 3]>,
    pub(crate) triangles: Vec<[u32; 3]>,
}

#[derive(Default)]
pub(crate) struct World {
    map: Option<PackageId>,
    statics: Arc<StaticWorld>,
    static_actors: Vec<u8>,
    moving_geometry: Vec<bool>,
    mesh_materials: FxHashMap<ObjectId, Option<(PackageId, Arc<[i32]>)>>,
    terrain_alphas: FxHashMap<ObjectId, Option<Arc<(u32, u32, Vec<u8>)>>>,
    pub(crate) primitives: crate::collision::Primitives,
    pub(crate) frame: u64,
    pub(crate) time_seconds: f64,
    pub(crate) time_seconds_always: f64,
    pub(crate) scene_managers: crate::matinee::SceneManagers,
}

impl World {
    pub(crate) fn cached(&self, actor: ObjectId, shapes: u8) -> bool {
        self.static_actors.get(actor.0 as usize).is_some_and(|&held| held & shapes != 0)
    }

    fn is_moving_geometry(&self, actor: ObjectId) -> bool {
        self.moving_geometry.get(actor.0 as usize).copied().unwrap_or_default()
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn velocity(&self, actor: ObjectId) -> Vector {
        self.store.vector(actor, classes::Actor::Velocity)
    }

    pub fn particle_time_scale(&self, actor: ObjectId) -> f32 {
        let player_owned = self.store.read_or(actor, classes::Actor::Owner, None).is_some_and(|owner| self.player() == Some(owner) || self.is_player_pawn(owner));
        if player_owned { 1.0 } else { self.time_dilation() }
    }

    pub fn time_dilation(&self) -> f32 {
        self.level.map_or(1.0, |level| self.store.read_or(level, classes::LevelInfo::TimeDilation, 0.0))
    }

    pub fn actor_tagged(&self, tag: &str) -> Option<ObjectId> {
        self.actors().find(|&actor| !self.store.is_deleted(actor) && self.store.name(self.store.read_or(actor, classes::Actor::Tag, NameId::NONE)).eq_ignore_ascii_case(tag))
    }

    pub fn static_world(&self) -> &Arc<StaticWorld> {
        &self.world.statics
    }

    pub fn zone_at(&self, point: Vector) -> Option<ObjectId> {
        self.zone_actor(self.zone_number(point))
    }

    pub fn zone_actors(&self) -> impl Iterator<Item = Option<ObjectId>> + '_ {
        let zones = self.world.statics.model.as_ref().map_or(0, |model| model.zones.len());
        (0..=u8::MAX).take(zones).map(move |zone| self.world.statics.zone_owner(zone).map(ObjectId))
    }

    pub fn forced_view_zones(&self, actor: ObjectId) -> Option<Vec<u8>> {
        let tag = self.store.read_or(actor, classes::Actor::ForcedVisibilityZoneTag, NameId::NONE);
        if tag == NameId::NONE {
            return None;
        }
        let matches = |owner: Option<ObjectId>| owner.or(self.level()).is_some_and(|zone| self.store.read_or(zone, classes::Actor::Tag, NameId::NONE) == tag);
        Some((0..=u8::MAX).zip(self.zone_actors()).filter_map(|(number, owner)| matches(owner).then_some(number)).collect())
    }

    pub(crate) fn region_at(&self, point: Vector) -> (Option<ObjectId>, i32, u8) {
        let Some(model) = self.world.statics.model.as_ref() else { return (self.level(), -1, 0) };
        let zone = p2_collision::point_zone(model, point);
        let leaf = p2_collision::point_leaf(model, point).and_then(|leaf| i32::try_from(leaf).ok()).unwrap_or(-1);
        (self.zone_actor(zone), leaf, zone)
    }

    fn zone_actor(&self, zone: u8) -> Option<ObjectId> {
        self.world.statics.zone_owner(zone).map(ObjectId).or_else(|| self.level())
    }

    pub(crate) fn has_zones(&self) -> bool {
        self.world.statics.model.as_ref().is_some_and(|model| !model.zones.is_empty())
    }
}

pub(crate) mod cached {
    pub(crate) const LINE: u8 = 0x1;
    pub(crate) const BOX: u8 = 0x2;
    pub(crate) const CYLINDER: u8 = 0x4;
    pub(crate) const REPLACED: u8 = 0x8;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineBlocking {
    Passes,
    Stops,
    ByClass,
    Mover,
}

pub(crate) mod trace {
    pub(crate) const PAWNS: u32 = 0x1;
    pub(crate) const MOVERS: u32 = 0x2;
    pub(crate) const LEVEL: u32 = 0x4;
    pub(crate) const VOLUMES: u32 = 0x8;
    pub(crate) const OTHERS: u32 = 0x10;
    pub(crate) const ONLY_PROJ_ACTOR: u32 = 0x20;
    pub(crate) const BLOCKING: u32 = 0x40;
    pub(crate) const LEVEL_GEOMETRY: u32 = 0x80;
    pub(crate) const STOP_AT_FIRST_HIT: u32 = 0x200;
    pub(crate) const CORONA: u32 = 0x2000;
    pub(crate) const WORLD: u32 = MOVERS | LEVEL | LEVEL_GEOMETRY;
    pub(crate) const PROJ_TARGETS: u32 = 0xbf;
    pub(crate) const ALL_COLLIDING: u32 = 0x9f;
}

fn face_along(positions: &[[f32; 3]], triangles: &mut [[u32; 3]], normal: Vector) {
    for triangle in triangles {
        let [a, b, c] = triangle.map(|i| Vector::from(positions[i as usize]));
        if (b - a).cross(c - a).dot(normal) < 0.0 {
            triangle.swap(1, 2);
        }
    }
}

pub(crate) fn brush_corners(model: &Model) -> impl Iterator<Item = [f32; 3]> + '_ {
    model.nodes.iter().flat_map(move |node| {
        (node.vert_pool..node.vert_pool + usize::from(node.num_vertices)).filter_map(move |i| model.verts.get(i).and_then(|v| model.points.get(v.point)).copied())
    })
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/world.rs"]
mod tests;
