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
mod tests {
    use std::sync::Arc;

    use p2_collision::{LineShape, MeshCollision, Primitive, StaticShape, StaticWorld};
    use p2_math::{Rotator, Vector};
    use p2_test_package::{PackageBuilder, PropertyType};

    use super::{actor_slot, cached};
    use crate::{LineBlocking, Value, Vm, classes};

    #[test]
    fn script_trace_returns_the_floor_material_with_two_omitted_arguments_and_clears_it_on_a_miss() {
        use p2_assets::{BspNode, BspSurface, Model, Vert};
        use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_OUT_PARM, CPF_PARM, FUNC_NATIVE};
        use p2_test_package::{DefaultValue, Script, token::Token};

        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for component in ["X", "Y", "Z"] {
            package.property(vector, component, PropertyType::Float, 0);
        }
        const TYPE: &str = "SurfaceType";
        const OUTPUT: &str = "Surface";
        let material = package.class("Material", None);
        package.property(material, TYPE, PropertyType::Byte, 0);
        let floor = package.object(material, "Floor");
        package.default_value(floor, TYPE, DefaultValue::Byte(3));
        let next = package.object(material, "NextFloor");
        package.default_value(next, TYPE, DefaultValue::Byte(7));
        let actor = package.class("Actor", None);
        let surface = package.property(actor, OUTPUT, PropertyType::ObjectOf(material), 0);
        let trace = package.function(actor, "Trace", FUNC_NATIVE);
        let out = CPF_PARM | CPF_OUT_PARM;
        let opt = CPF_PARM | CPF_OPTIONAL_PARM;
        for (name, flags) in [("HitLocation", out), ("HitNormal", out), ("End", CPF_PARM), ("Start", opt)] {
            package.property(trace, name, PropertyType::Struct(vector), flags);
        }
        package.property(trace, "Actors", PropertyType::Bool, opt);
        package.property(trace, "Extent", PropertyType::Struct(vector), opt);
        package.property(trace, "Material", PropertyType::ObjectOf(material), opt | CPF_OUT_PARM);
        let probe = package.function(actor, "Probe", 0);
        let end = package.property(probe, "End", PropertyType::Struct(vector), CPF_PARM);
        let loc = package.property(probe, "Location", PropertyType::Struct(vector), 0);
        let normal = package.property(probe, "Normal", PropertyType::Struct(vector), 0);
        package.script(probe, Script::new().token(Token::Return).token(Token::FinalFunction).object(trace)
            .token(Token::LocalVariable).object(loc).token(Token::LocalVariable).object(normal)
            .token(Token::LocalVariable).object(end).token(Token::VectorConst).int(0).int(0).int(10f32.to_bits() as i32)
            .token(Token::Nothing).token(Token::Nothing).token(Token::InstanceVariable).object(surface).token(Token::EndFunctionParms));
        let dir = package.write_to_temp("script-floor-material").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let actor = vm.find_class("Fixture", "Actor").unwrap();
        let level = vm.new_object(actor, None);
        let walker = vm.new_object(actor, None);
        let probe = vm.find_function(actor, "Probe").unwrap().unwrap();
        let plane = [0.0, 0.0, 1.0, 0.0];
        let model = Model {
            root_outside: true,
            points: vec![[-20.0, 0.0, 0.0], [1.0, -20.0, 0.0], [1.0, 20.0, 0.0], [20.0, 0.0, 0.0]],
            verts: [0, 1, 2, 1, 3, 2].into_iter().map(|point| Vert { point, side: None }).collect(),
            nodes: (0..2).map(|surface| BspNode {
                plane, node_flags: 0, vert_pool: 3 * surface, surface, back: None, front: None, coplanar: (surface == 0).then_some(1), collision_bound: None,
                render_bound: None, zones: [0; 2], num_vertices: 3, leaves: [-1; 2], section: None, first_vertex: 0, light_map: None,
            }).collect(),
            surfaces: [floor, next].into_iter().map(|material| BspSurface {
                material, poly_flags: 0, base: 0, normal: 0, texture_u: 0, texture_v: 0, brush_poly: None, actor: 0, plane, light_map_scale: 32.0,
            }).collect(),
            ..Model::default()
        };
        vm.level = Some(level);
        vm.world.map = Some(probe.package);
        vm.world.statics = Arc::new(StaticWorld::new(Some(model), Vec::new(), Some(level.0)));
        let end = |x, z| [Value::Vector(Vector::new(x, 0.0, z))];
        for (x, expected) in [(0.0, 3), (2.04, 3), (3.0, 7)] {
            assert_eq!(vm.call(&probe, Some(walker), actor, end(x, -10.0)).unwrap(), Some(Value::Object(Some(level))));
            let Some(Value::Object(Some(hit))) = vm.store.get(walker, OUTPUT) else { panic!("no floor material") };
            assert_eq!(vm.store.get(hit, TYPE), Some(Value::Byte(expected)));
        }
        assert_eq!(vm.call(&probe, Some(walker), actor, end(0.0, 5.0)).unwrap(), Some(Value::Object(None)));
        assert_eq!(vm.store.get(walker, OUTPUT), Some(Value::Object(None)));
        assert!(vm.diagnostics.missing_natives.is_empty());
    }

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
