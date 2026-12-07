use p2_assets::{fan_triangles, read_level, read_model, read_terrain, read_texture, texture_heights};
use p2_collision::BspHulls;
use p2_package::PackageId;
use p2_script::{Objects, Source};
use crate::{Kind, LoaderRef, ObjectId, Vm};
use super::{LevelMesh, ShapeGrid, World, WorldShape, WorldTerrain, brush_corners, face_along};
use crate::classes;

fn flag_actor(flags: &mut Vec<bool>, actor: ObjectId) {
    let i = actor.0 as usize;
    if flags.len() <= i {
        flags.resize(i + 1, false);
    }
    flags[i] = true;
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
            terrains.push(WorldTerrain { terrain, actor: object, zone: None });
        }
        let zone_refs: Vec<i32> = model.as_ref().map(|model| model.zones.iter().map(|zone| zone.actor).collect()).unwrap_or_default();
        let zone_actors = zone_refs
            .into_iter()
            .map(|reference: i32| reference.checked_sub(1).and_then(|export| usize::try_from(export).ok()).and_then(|export| self.load_object(map, export).ok()))
            .collect();
        let hulls = model.as_ref().map(BspHulls::new).unwrap_or_default();
        let zone_hops = model.as_ref().map(p2_collision::zone_hops).unwrap_or_default();
        self.world = World { map: Some(map), model, zone_hops, hulls, zone_actors, terrains, ..World::default() };
        for i in 0..self.world.terrains.len() {
            let zone = self.zone_at(self.world.terrains[i].terrain.location).filter(|&zone| Some(zone) != self.level);
            self.world.terrains[i].zone = zone;
        }
        self.hash = crate::hash::CollisionHash::default();
        let actors: Vec<_> = self.actors().collect();
        for actor in actors {
            if self.store.is_deleted(actor) {
                continue;
            }
            let world_geometry = [classes::Actor::bStatic, classes::Actor::bWorldGeometry, classes::Actor::bCollideActors].into_iter().all(|f| self.store.read_or(actor, f, false));
            if !world_geometry || (self.store.is_a(actor, Kind::BlockingVolume) && self.store.read_or(actor, classes::BlockingVolume::bClassBlocker, false)) {
                let moving = !self.store.read_or(actor, classes::Actor::bStatic, false);
                if moving && (self.store.is_a(actor, Kind::Mover) || self.store.read_or(actor, classes::Actor::bWorldGeometry, false)) {
                    self.fill_shape(actor);
                    flag_actor(&mut self.world.moving_geometry, actor);
                }
                continue;
            }
            let Some(shape) = self.fill_shape(actor).and_then(|placement| self.placed_shape(actor, &placement)).cloned() else { continue };
            if self.store.read_or(actor, classes::Actor::bBlockNonZeroExtentTraces, false) {
                self.world.boxes.push(WorldShape { shape: shape.boxes, model: shape.model, actor });
            }
            if self.store.read_or(actor, classes::Actor::bBlockZeroExtentTraces, false) {
                self.world.lines.push(WorldShape { shape: shape.lines, model: shape.model, actor });
            }
            flag_actor(&mut self.world.static_actors, actor);
        }
        self.world.box_grid = ShapeGrid::new(&self.world.boxes);
        self.world.line_grid = ShapeGrid::new(&self.world.lines);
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
        if let Some(model) = &self.world.model {
            let (mut positions, mut triangles) = (Vec::new(), Vec::new());
            for polygon in model.polygons() {
                let Some(node) = model.nodes.get(polygon.node).filter(|n| n.node_flags & NF_NOT_CSG == 0) else { continue };
                let first = triangles.len();
                fan(&mut positions, &mut triangles, &polygon.positions);
                face_along(&positions, &mut triangles[first..], [node.plane[0], node.plane[1], node.plane[2]].into());
            }
            meshes.push(LevelMesh { vertices: positions, triangles });
        }
        for terrain in self.collidable_terrains().map(|t| &t.terrain) {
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
