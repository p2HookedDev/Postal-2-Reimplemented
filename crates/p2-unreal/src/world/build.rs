use std::sync::Arc;

use p2_assets::{fan_triangles, read_level, read_model, read_terrain, read_texture, texture_heights};
use p2_collision::{LineShape, Primitive, StaticShape, StaticWorld};
use p2_package::PackageId;
use p2_script::{Objects, Source};
use crate::{Kind, LoaderRef, ObjectId, Vm};
use super::{LevelMesh, World, brush_corners, cached, face_along};
use crate::classes;

fn actor_slot<T: Clone + Default>(flags: &mut Vec<T>, actor: ObjectId) -> &mut T {
    let i = actor.0 as usize;
    if flags.len() <= i {
        flags.resize(i + 1, T::default());
    }
    &mut flags[i]
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn build_world(&mut self, map: PackageId) -> Vec<i32> {
        let loader = self.loader.clone();
        let loaded = loader.package(map);
        let (pkg, data) = (&loaded.package, &loaded.data[..]);
        let level = pkg
            .exports
            .iter()
            .find(|e| pkg.object_name(e.class_index) == Some("Level"))
            .and_then(|level| read_level(pkg, data, level).ok());
        let model = level.as_ref()
            .and_then(|level| pkg.exports.get(usize::try_from(level.model.checked_sub(1)?).ok()?))
            .and_then(|model| read_model(pkg, data, model).ok());
        let mut terrains = Vec::new();
        for (index, export) in pkg.exports.iter().enumerate() {
            if pkg.object_name(export.class_index) != Some("TerrainInfo") {
                continue;
            }
            let Ok(object) = self.load_object(map, index) else { continue };
            let Some(class) = self.store.object(object).class else { continue };
            let Ok(mut terrain) = read_terrain(pkg, data, export, &self.store.class(class).layout) else { continue };
            let heights = loader.resolve_loaded(map, terrain.heightmap).and_then(|found| {
                let loaded = loader.package(found.package);
                let source = Source { package: &loaded.package, data: &loaded.data };
                let texture = read_texture(&mut Objects::new(&*loader), source, found.export?).ok()?;
                texture_heights(&texture).map(|(_, _, heights)| heights)
            });
            if let Some(heights) = heights {
                terrain.vertices = terrain.vertices_from_heights(&heights);
            } else if terrain.heightmap != 0 || terrain.vertices.is_empty() {
                continue;
            }
            terrains.push((terrain, object.0));
        }
        let zone_refs: Vec<i32> = model.as_ref().map(|model| model.zones.iter().map(|zone| zone.actor).collect()).unwrap_or_default();
        let zone_actors = zone_refs
            .into_iter()
            .map(|reference: i32| reference.checked_sub(1).and_then(|export| usize::try_from(export).ok()).and_then(|export| self.load_object(map, export).ok()).map(|zone| zone.0))
            .collect();
        let statics = StaticWorld::new(model, zone_actors, self.level.map(|level| level.0))
            .with_terrains(terrains, |zone| self.store.read_or(ObjectId(zone), classes::ZoneInfo::bTerrainZone, false));
        self.world = World { map: Some(map), ..World::default() };
        self.cache_world_shapes(statics);
        level.map_or_else(Vec::new, |level| level.actors)
    }

    pub(crate) fn cache_world_shapes(&mut self, statics: StaticWorld) {
        self.hash = crate::hash::CollisionHash::default();
        self.world.static_actors.clear();
        self.world.moving_geometry.clear();
        let (mut lines, mut boxes, mut cylinders) = (Vec::new(), Vec::new(), Vec::new());
        let actors: Vec<_> = self.actors().collect();
        for actor in actors {
            if self.store.is_deleted(actor) {
                continue;
            }
            let fixed = self.store.read_or(actor, classes::Actor::bStatic, false);
            let geometry = self.store.read_or(actor, classes::Actor::bWorldGeometry, false);
            if !fixed || !geometry || self.is_class_blocker(actor) {
                if !fixed && (self.store.is_a(actor, Kind::Mover) || geometry) {
                    self.fill_shape(actor);
                    *actor_slot(&mut self.world.moving_geometry, actor) = true;
                }
                continue;
            }
            let collides = self.store.read_or(actor, classes::Actor::bCollideActors, false);
            let blocks_boxes = self.store.read_or(actor, classes::Actor::bBlockNonZeroExtentTraces, false);
            // A script can enable box queries later, after the level snapshot is sealed.
            if (!collides || !blocks_boxes) && self.primitive_placement(actor).is_some() {
                *actor_slot(&mut self.world.moving_geometry, actor) = true;
            }
            if !collides {
                continue;
            }
            let blocks_lines = self.store.read_or(actor, classes::Actor::bBlockZeroExtentTraces, false);
            let Some(shape) = self.fill_shape(actor).and_then(|placement| self.placed_shape(actor, &placement)).cloned() else {
                if blocks_lines && let Some(LineShape::Cylinder(cylinder)) = self.line_shape(actor) {
                    cylinders.push(cylinder);
                    *actor_slot(&mut self.world.static_actors, actor) |= cached::CYLINDER;
                }
                continue;
            };
            let primitive = if shape.model { Primitive::Brush } else { Primitive::StaticMesh };
            if blocks_boxes {
                boxes.push(StaticShape { shape: shape.boxes, primitive, owner: actor.0 });
                *actor_slot(&mut self.world.static_actors, actor) |= cached::BOX;
            }
            if blocks_lines {
                lines.push(StaticShape { shape: shape.lines, primitive, owner: actor.0 });
                *actor_slot(&mut self.world.static_actors, actor) |= cached::LINE;
            }
        }
        self.world.statics = Arc::new(statics.with_shapes(lines, boxes).with_cylinders(cylinders));
    }

    pub(crate) fn replace_static_shape(&mut self, actor: ObjectId) {
        if self.store.read_or(actor, classes::Actor::bWorldGeometry, false) {
            // The level snapshot is shared with the host. Trace an edited actor through its live shape.
            if let Some(held) = self.world.static_actors.get_mut(actor.0 as usize).filter(|held| **held != 0) {
                *held = cached::REPLACED;
            }
            *actor_slot(&mut self.world.moving_geometry, actor) = true;
        }
    }

    pub(crate) fn level_meshes(&self) -> Vec<LevelMesh> {
        const NF_NOT_CSG: u8 = 0x01;
        let mut meshes = Vec::new();
        let fan = |positions: &mut Vec<[f32; 3]>, triangles: &mut Vec<[u32; 3]>, polygon: &[[f32; 3]]| {
            let base = positions.len() as u32;
            positions.extend_from_slice(polygon);
            triangles.extend(fan_triangles(polygon.len()).map(|t| t.map(|i| base + i as u32)));
        };
        if let Some(model) = self.world.statics.model.as_ref() {
            let (mut positions, mut triangles) = (Vec::new(), Vec::new());
            for polygon in model.polygons() {
                let Some(node) = model.nodes.get(polygon.node).filter(|n| n.node_flags & NF_NOT_CSG == 0) else { continue };
                let first = triangles.len();
                fan(&mut positions, &mut triangles, &polygon.positions);
                face_along(&positions, &mut triangles[first..], [node.plane[0], node.plane[1], node.plane[2]].into());
            }
            meshes.push(LevelMesh { vertices: positions, triangles });
        }
        for terrain in self.world.statics.terrains() {
            let triangles = terrain.karma_triangles().into_iter().map(|t| t.map(|i| i as u32)).collect();
            meshes.push(LevelMesh { vertices: terrain.vertices.clone(), triangles });
        }
        meshes.retain(|mesh| !mesh.triangles.is_empty());
        meshes
    }

    pub(crate) fn karma_blocking_hull(&mut self, volume: ObjectId) -> Option<Vec<[f32; 3]>> {
        let model = self.store.read_or(volume, classes::Actor::Brush, None).and_then(|brush| self.brush_model(brush))?;
        let (location, pre_pivot) = (self.store.vector(volume, classes::Actor::Location), self.store.vector(volume, classes::Actor::PrePivot));
        let axes = self.store.rotator_of(volume, classes::Actor::Rotation).axes();
        Some(brush_corners(&model).map(|p| [0, 1, 2].map(|c| location[c] + (0..3).map(|k| axes[k][c] * (p[k] - pre_pivot[k])).sum::<f32>())).collect())
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-unreal/world/build.rs"]
mod tests;
