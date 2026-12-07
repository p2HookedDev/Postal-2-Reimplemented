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
    pub(crate) fn build_world(&mut self, map: PackageId) {
        let loader = self.loader.clone();
        let loaded = loader.package(map);
        let (pkg, data) = (&loaded.package, &loaded.data[..]);
        let model = pkg
            .exports
            .iter()
            .find(|e| pkg.object_name(e.class_index) == Some("Level"))
            .and_then(|level| read_level(pkg, data, level).ok())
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
        self.hash = crate::hash::CollisionHash::default();
        let (mut lines, mut boxes, mut cylinders) = (Vec::new(), Vec::new(), Vec::new());
        let actors: Vec<_> = self.actors().collect();
        for actor in actors {
            if self.store.is_deleted(actor) {
                continue;
            }
            let world_geometry = [classes::Actor::bStatic, classes::Actor::bWorldGeometry, classes::Actor::bCollideActors].into_iter().all(|f| self.store.read_or(actor, f, false));
            if !world_geometry || self.is_class_blocker(actor) {
                let moving = !self.store.read_or(actor, classes::Actor::bStatic, false);
                if moving && (self.store.is_a(actor, Kind::Mover) || self.store.read_or(actor, classes::Actor::bWorldGeometry, false)) {
                    self.fill_shape(actor);
                    *actor_slot(&mut self.world.moving_geometry, actor) = true;
                }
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
            if self.store.read_or(actor, classes::Actor::bBlockNonZeroExtentTraces, false) {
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

    pub(crate) fn level_meshes(&self) -> Vec<LevelMesh> {
        /// Set on the nodes of non-solid surfaces only, the one kind retail's Karma skips: sky and portal faces block.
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
mod tests {
    use std::sync::Arc;

    use p2_collision::{LineShape, MeshCollision, Primitive, StaticShape, StaticWorld};
    use p2_math::{Rotator, Vector};
    use p2_test_package::{PackageBuilder, PropertyType};

    use super::{actor_slot, cached};
    use crate::{LineBlocking, Value, Vm, classes};

    #[test]
    fn traces_and_the_particle_line_follow_the_live_collision_flags() {
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let class = package.class("Actor", None);
        package.property(class, "Location", PropertyType::Struct(vector), 0);
        for name in ["CollisionRadius", "CollisionHeight"] {
            package.property(class, name, PropertyType::Float, 0);
        }
        for name in ["bCollideActors", "bBlockZeroExtentTraces", "bWorldGeometry"] {
            package.property(class, name, PropertyType::Bool, 0);
        }
        let dir = package.write_to_temp("live-collision-flags").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let [wall, bucket] = [(); 2].map(|()| vm.new_object(class, None));
        for actor in [wall, bucket] {
            for flag in [classes::Actor::bCollideActors, classes::Actor::bBlockZeroExtentTraces, classes::Actor::bWorldGeometry] {
                vm.store.set(actor, flag, Value::Bool(true));
            }
        }
        let slab = Arc::new(MeshCollision::placed([[[-50.0, -50.0, -5.0], [50.0, -50.0, -5.0], [0.0, 50.0, -5.0]]], Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO));
        let line = StaticShape { shape: slab, primitive: Primitive::StaticMesh, owner: wall.0 };
        vm.world.statics = Arc::new(StaticWorld::new(None, Vec::new(), None).with_shapes(vec![line], Vec::new()));
        *actor_slot(&mut vm.world.static_actors, wall) |= cached::LINE;
        let (from, to) = (Vector::new(0.0, 0.0, 20.0), Vector::new(0.0, 0.0, -20.0));
        assert!(vm.trace_static_world(from, to, Vector::ZERO).is_some());
        assert!(vm.static_line_cached(wall) && !vm.static_line_cached(bucket));
        assert_eq!(vm.particle_line_blocking(wall), LineBlocking::Stops);
        vm.store.set(wall, classes::Actor::bBlockZeroExtentTraces, Value::Bool(false));
        assert!(vm.trace_static_world(from, to, Vector::ZERO).is_none());
        assert_eq!(vm.particle_line_blocking(wall), LineBlocking::Passes);

        vm.store.set(bucket, classes::Actor::Location, Value::Vector([0.0, 0.0, -30.0].into()));
        vm.store.set(bucket, classes::Actor::CollisionRadius, Value::Float(10.0));
        assert_eq!(vm.particle_line_blocking(bucket), LineBlocking::Stops);
        assert!(matches!(vm.line_shape(bucket), Some(LineShape::Cylinder(cylinder)) if cylinder.owner == bucket.0 && cylinder.location.z < -29.0 && cylinder.radius > 9.0));
        vm.store.set(bucket, classes::Actor::bCollideActors, Value::Bool(false));
        assert_eq!(vm.particle_line_blocking(bucket), LineBlocking::Passes);
    }
}
