use std::sync::Arc;
use p2_assets::{Terrain, read_static_mesh_materials};
use p2_collision::{Hit, Primitive, Sides, box_check, line_check_node, mesh_box_check, mesh_line_check, mesh_line_check_at, pull_back, pull_back_units, segment_cylinder, segment_near_box, terrain_box_check, terrain_line_check};
use p2_math::Vector;
use crate::native_id::group;
use crate::natives::vector_arg;
use crate::physics::CYLINDER_PULL_BACK;
use crate::{Error, LoaderRef, ObjectId, Value, Vm};
use super::{WorldTerrain, trace};
use crate::classes;

const OWNER_CHAIN: usize = 64;
const ACTOR_CHECK_PAST_BSP: f32 = 5.0;
const ACTOR_CHECK_PAST_TERRAIN: f32 = 20.0;
const ACTOR_CHECK_EPSILON: f32 = 1e-4;

/// The share of a line its actor check covers: retail ends that check `past` units beyond a BSP or terrain hit.
fn actor_check_share(start: Vector, level_hit: &Hit, past: f32) -> f32 {
    let distance = (level_hit.location - start).size();
    (level_hit.time * (distance + past) / (distance + ACTOR_CHECK_EPSILON)).min(1.0)
}

fn earliest(a: &(Option<ObjectId>, Hit), b: &(Option<ObjectId>, Hit)) -> std::cmp::Ordering {
    a.1.time.total_cmp(&b.1.time)
}

fn keep_earliest(best: &mut Option<(Option<ObjectId>, Hit)>, actor: Option<ObjectId>, hit: Hit) -> bool {
    if best.as_ref().is_none_or(|(_, b)| hit.time.total_cmp(&b.time).is_lt()) {
        *best = Some((actor, hit));
    }
    false
}

impl<L: LoaderRef> Vm<L> {
    pub fn trace_world(&self, start: Vector, end: Vector, extent: Vector) -> Option<Hit> {
        self.trace_world_actor(start, end, extent).map(|(_, hit, _)| hit)
    }

    pub(crate) fn fast_line_clear(&self, start: Vector, end: Vector) -> bool {
        self.world.model.as_ref().is_none_or(|model| p2_collision::fast_line_check(model, start, end))
    }

    /// The first world hit, its actor (the level for BSP, the `TerrainInfo` for terrain) and, for a line on the BSP, the node it hit.
    pub(crate) fn trace_world_actor(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Option<ObjectId>, Hit, Option<usize>)> {
        let meshes = self.trace_static_meshes(start, end, extent).map(|(actor, hit)| (actor, hit, None));
        self.trace_level(start, end, extent).into_iter().chain(meshes).min_by(|a, b| a.1.time.total_cmp(&b.1.time))
    }

    fn trace_level(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Option<ObjectId>, Hit, Option<usize>)> {
        if extent != Vector::ZERO {
            let bsp = self.trace_bsp(start, end, extent).map(|hit| (self.level, hit));
            let terrain = self.terrain_hits(start, end, 0.5, |t| terrain_box_check(t, start, end, extent)).map(|(actor, hit)| (Some(actor), hit));
            return bsp.into_iter().chain(terrain).min_by(earliest).map(|(actor, hit)| (actor, hit, None));
        }
        let bsp = self.world.model.as_ref().and_then(|model| line_check_node(model, start, end)).map(|(hit, node)| (self.level, pull_back(start, end, hit, 0.5), node));
        let terrain = self.terrain_hits(start, end, 0.5, |t| terrain_line_check(t, start, end, Sides::FrontOnly)).map(|(actor, hit)| (Some(actor), hit, None));
        bsp.into_iter().chain(terrain).min_by(|a, b| a.1.time.total_cmp(&b.1.time))
    }

    fn trace_static_meshes(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Option<ObjectId>, Hit)> {
        if extent != Vector::ZERO {
            return self.trace_mesh_boxes(start, end, extent);
        }
        let world = &self.world;
        let length = (end - start).size();
        world
            .line_grid
            .with_near(start, end, 0.0, |near| {
                let (hit, index, _) = mesh_line_check_at(near.iter().map(|&i| &*world.lines[i].shape), start, end)?;
                Some((world.lines[*near.get(index)?].actor, hit))
            })
            .map(|(actor, hit)| (Some(actor), pull_back(start, end, hit, pull_back_units(Primitive::StaticMesh, length))))
    }

    pub(crate) fn trace_boxes(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Option<ObjectId>, Hit)> {
        let terrain = self.terrain_hits(start, end, 0.5, |t| terrain_box_check(t, start, end, extent)).map(|(actor, hit)| (Some(actor), hit));
        terrain.chain(self.trace_mesh_boxes(start, end, extent)).min_by(earliest)
    }

    fn trace_mesh_boxes(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Option<ObjectId>, Hit)> {
        let world = &self.world;
        let length = (end - start).size();
        world.box_grid.with_near(start, end, extent.x.max(extent.y), |near| {
            near.iter()
                .map(|&i| &world.boxes[i])
                .filter_map(|w| {
                    let primitive = if w.model { Primitive::Brush } else { Primitive::StaticMesh };
                    mesh_box_check([&*w.shape], start, end, extent).map(|hit| (Some(w.actor), pull_back(start, end, hit, pull_back_units(primitive, length))))
                })
                .min_by(earliest)
        })
    }

    pub(crate) fn trace_bsp(&self, start: Vector, end: Vector, extent: Vector) -> Option<Hit> {
        self.world.model.as_ref().and_then(|model| box_check(model, &self.world.hulls, start, end, extent))
    }

    /// `ignored` is the actor being placed: retail takes it out of the collision hash before testing.
    pub(crate) fn world_encroached(&mut self, location: Vector, extent: Vector, ignored: Option<ObjectId>) -> bool {
        let reach = extent.x.max(extent.y);
        if self.bsp_encroached(location, extent)
            || self.terrain_encroached(location, extent)
            || self.world.box_grid.with_near(location, location, reach, |near| {
                let traced = near.iter().map(|&i| &self.world.boxes[i]).filter(|w| self.should_trace(w.actor, None, trace::WORLD));
                p2_collision::mesh_box_overlaps(traced.map(|w| &*w.shape), location, extent)
            })
        {
            return true;
        }
        if self.world.moving_geometry.is_empty() {
            return false;
        }
        let nearby = self.collision_hash().near([location.x - reach, location.y - reach], [location.x + reach, location.y + reach]);
        let found = nearby.iter().any(|e| {
            Some(e.actor) != ignored && self.world.is_moving_geometry(e.actor) && {
                self.fill_shape(e.actor);
                self.moving_geometry_encroached(e.actor, location, extent)
            }
        });
        self.give_entries(nearby);
        found
    }

    /// The first `trace::WORLD` hit of a line with no source, leaving out `ignored` as `world_encroached` does.
    pub(crate) fn first_world_hit(&mut self, start: Vector, end: Vector, extent: Vector, ignored: Option<ObjectId>) -> Option<Hit> {
        let mut best = None;
        self.line_check_each(start, end, extent, None, trace::WORLD, |actor, hit| {
            if ignored.is_none() || actor != ignored {
                keep_earliest(&mut best, actor, hit);
            }
            false
        });
        best.map(|(_, hit)| hit)
    }

    /// Whether a `trace::WORLD` line can report `actor`: only the level, terrain, world geometry and movers block it.
    pub(crate) fn world_trace_can_hit(&self, actor: ObjectId) -> bool {
        Some(actor) == self.level
            || self.world.is_static(actor)
            || self.store.is_a(actor, crate::Kind::Mover)
            || self.store.is_a(actor, crate::Kind::TerrainInfo)
            || self.store.read_or(actor, classes::Actor::bWorldGeometry, false)
    }

    pub(crate) fn bsp_encroached(&self, location: Vector, extent: Vector) -> bool {
        self.world.model.as_ref().is_some_and(|model| p2_collision::point_check(model, &self.world.hulls, location, extent).is_some())
    }

    fn terrain_encroached(&self, location: Vector, extent: Vector) -> bool {
        let up = Vector::new(0.0, 0.0, extent.z);
        let (top, bottom, flat) = (location + up, location - up, Vector::new(extent.x, extent.y, 0.0));
        self.collidable_terrains().any(|t| terrain_box_check(&t.terrain, top, bottom, flat).is_some_and(|hit| self.zone_at(pull_back(top, bottom, hit, 0.5).location + up) == t.zone))
    }

    fn moving_geometry_encroached(&self, actor: ObjectId, location: Vector, extent: Vector) -> bool {
        if self.store.is_deleted(actor)
            || !self.store.read_or(actor, classes::Actor::bCollideActors, false)
            || !self.store.read_or(actor, classes::Actor::bBlockNonZeroExtentTraces, false)
            || !self.should_trace(actor, None, trace::WORLD)
        {
            return false;
        }
        match self.primitive_placement(actor) {
            Some((_, _, placement)) => self.placed_shape(actor, &placement).is_some_and(|shape| p2_collision::mesh_box_overlaps([&*shape.boxes], location, extent)),
            None => {
                let (radius, height) = self.store.collision_size(actor);
                crate::actors::cylinders_meet(self.store.vector(actor, classes::Actor::Location), location, radius + extent.x, height + extent.z)
            }
        }
    }

    pub(super) fn collidable_terrains(&self) -> impl Iterator<Item = &WorldTerrain> {
        self.world.terrains.iter().filter(|t| t.zone.is_some_and(|zone| self.store.read_or(zone, classes::ZoneInfo::bTerrainZone, false)))
    }

    fn terrain_hits(&self, start: Vector, end: Vector, pull: f32, check: impl Fn(&Terrain) -> Option<Hit>) -> impl Iterator<Item = (ObjectId, Hit)> {
        self.collidable_terrains().filter_map(move |t| {
            let hit = pull_back(start, end, check(&t.terrain)?, pull);
            (self.zone_at(hit.location) == t.zone).then_some((t.actor, hit))
        })
    }

    pub(crate) fn trace_lines(&self, start: Vector, end: Vector) -> Option<Hit> {
        let world = &self.world;
        let terrain = self.terrain_hits(start, end, 0.0, |t| terrain_line_check(t, start, end, Sides::FrontOnly)).map(|(_, hit)| hit);
        let mesh = world.line_grid.with_near(start, end, 0.0, |near| mesh_line_check(near.iter().map(|&i| &*world.lines[i].shape), start, end));
        terrain.chain(mesh).min_by(|a, b| a.time.total_cmp(&b.time))
    }

    pub(crate) fn owner_chain(&self, actor: ObjectId) -> impl Iterator<Item = ObjectId> {
        std::iter::successors(Some(actor), |&at| self.store.read_or(at, classes::Actor::Owner, None)).take(OWNER_CHAIN)
    }

    pub(crate) fn is_owned_by(&self, actor: ObjectId, owner: ObjectId) -> bool {
        self.owner_chain(actor).any(|at| at == owner)
    }

    pub(crate) fn should_trace(&self, actor: ObjectId, source: Option<ObjectId>, flags: u32) -> bool {
        use crate::Kind;
        let source_not_pawn = source.is_some_and(|s| !self.store.is_a(s, Kind::Pawn));
        if self.store.is_a(actor, Kind::Pawn) {
            return !(self.store.read_or(actor, classes::Actor::bOnlyAffectPawns, false) && source_not_pawn) && (flags & trace::PAWNS != 0 || self.blocks_coronas(actor, flags));
        }
        if self.store.is_a(actor, Kind::Mover) {
            return flags & trace::MOVERS != 0;
        }
        if source.is_some_and(|s| self.store.read_or(s, classes::Actor::bOnlyAffectPawns, false)) || (self.store.read_or(actor, classes::Actor::bOnlyAffectPawns, false) && source_not_pawn) {
            return false;
        }
        let volume = self.store.is_a(actor, Kind::Volume);
        if volume && self.store.is_a(actor, Kind::BlockingVolume) && source.is_none_or(|s| !self.class_blocks(actor, s)) {
            return false;
        }
        if !volume && self.blocks_coronas(actor, flags) {
            return true;
        }
        if self.store.read_or(actor, classes::Actor::bWorldGeometry, false) && flags & trace::LEVEL_GEOMETRY != 0 {
            return true;
        }
        if flags & (if volume { trace::VOLUMES } else { trace::OTHERS }) == 0 || (!volume && self.store.read_or(actor, classes::Actor::bWorldGeometry, false)) {
            return false;
        }
        if flags & trace::ONLY_PROJ_ACTOR != 0 {
            self.store.read_or(actor, classes::Actor::bProjTarget, false) || (self.store.read_or(actor, classes::Actor::bBlockActors, false) && self.store.read_or(actor, classes::Actor::bBlockPlayers, false))
        } else if flags & trace::BLOCKING != 0 {
            source.is_some_and(|s| self.is_blocked_by(s, actor))
        } else {
            true
        }
    }

    pub(crate) fn line_check(&mut self, start: Vector, end: Vector, extent: Vector, source: Option<ObjectId>, flags: u32) -> Vec<(Option<ObjectId>, Hit)> {
        let mut hits = Vec::new();
        self.line_check_each(start, end, extent, source, flags, |actor, hit| {
            hits.push((actor, hit));
            false
        });
        hits.sort_by(|a, b| a.1.time.total_cmp(&b.1.time));
        hits
    }

    pub(crate) fn first_hit(&mut self, start: Vector, end: Vector, extent: Vector, source: Option<ObjectId>, flags: u32) -> Option<(Option<ObjectId>, Hit)> {
        let mut best = None;
        self.line_check_each(start, end, extent, source, flags, |actor, hit| keep_earliest(&mut best, actor, hit));
        best
    }

    pub(crate) fn keep_line_of_sight(&mut self, source: Option<ObjectId>, from: Vector, items: &mut Vec<Value>) {
        items.retain(|item| match item {
            &Value::Object(Some(object)) => {
                let to = self.store.vector(object, classes::Actor::Location);
                self.first_hit(from, to, Vector::ZERO, source, trace::WORLD).is_none_or(|(actor, _)| actor == Some(object))
            }
            _ => false,
        });
    }

    pub(crate) fn any_hit(&mut self, start: Vector, end: Vector, extent: Vector, source: Option<ObjectId>, flags: u32) -> bool {
        let mut blocked = false;
        self.line_check_each(start, end, extent, source, flags, |_, _| {
            blocked = true;
            true
        });
        blocked
    }

    /// Pawns and Karma props drawn as static meshes block coronas too, not only world geometry.
    fn blocks_coronas(&self, actor: ObjectId, flags: u32) -> bool {
        flags & trace::CORONA != 0 && self.draw_type_of(actor) == Some(crate::enums::EDrawType::StaticMesh) && self.store.read_or(actor, classes::Actor::StaticMesh, None).is_some()
    }

    pub fn corona_blocked(&mut self, eye: Vector, light: Vector) -> bool {
        self.any_hit(eye, light, Vector::ZERO, None, trace::WORLD | trace::CORONA)
    }

    /// Whether a mover lies on the line from a sound to its listener; the sounding actor itself is skipped.
    pub fn mover_between(&mut self, sound: Vector, listener: Vector, source: ObjectId) -> bool {
        self.any_hit(sound, listener, Vector::ZERO, Some(source), trace::MOVERS)
    }

    pub fn zones_seen_from(&self, eye: Vector) -> u64 {
        let Some(model) = self.world.model.as_ref() else { return u64::MAX };
        let Some(leaf) = p2_collision::point_leaf(model, eye).and_then(|leaf| model.leaves.get(leaf)) else { return u64::MAX };
        if leaf.visible_zones == 0 {
            return u64::MAX;
        }
        leaf.visible_zones | 1 | (1u64 << (p2_collision::point_zone(model, eye) & 63))
    }

    pub(crate) fn zones_connected(&self, from: u8, to: u8) -> bool {
        self.world.model.as_ref().and_then(|model| model.zones.get(usize::from(from))).is_some_and(|zone| zone.connectivity[usize::from(to / 64)] >> (to % 64) & 1 != 0)
    }

    pub fn zone_number(&self, point: Vector) -> u8 {
        self.world.model.as_ref().map_or(0, |model| p2_collision::point_zone(model, point))
    }

    /// Portal steps between two zones; 255 when no portals join them.
    pub fn zone_hops_between(&self, zone_a: u8, zone_b: u8) -> u8 {
        let Some(model) = self.world.model.as_ref() else { return 0 };
        let count = model.zones.len().max(1);
        let [a, b] = [zone_a, zone_b].map(usize::from);
        if a < count && b < count { self.world.zone_hops[a * count + b] } else { u8::MAX }
    }

    fn line_check_each(
        &mut self,
        start: Vector,
        end: Vector,
        extent: Vector,
        source: Option<ObjectId>,
        flags: u32,
        mut visit: impl FnMut(Option<ObjectId>, Hit) -> bool,
    ) -> Option<usize> {
        let mut reach = 1.0;
        let timed = self.diagnostics.count_work.then(std::time::Instant::now);
        self.count(crate::profiling::Work::Trace);
        let level = if flags & trace::LEVEL == 0 { None } else { self.trace_level(start, end, extent) };
        let meshes = if flags & trace::LEVEL_GEOMETRY == 0 { None } else { self.trace_static_meshes(start, end, extent).map(|(actor, hit)| (actor, hit, None)) };
        let actor_share = level.as_ref().map_or(1.0, |(actor, hit, _)| actor_check_share(start, hit, if *actor == self.level { ACTOR_CHECK_PAST_BSP } else { ACTOR_CHECK_PAST_TERRAIN }));
        let level_hit = level.into_iter().chain(meshes).min_by(|a, b| a.1.time.total_cmp(&b.1.time));
        let timed = timed.map(|started| {
            self.count_n(crate::profiling::Work::TraceWorldMicros, started.elapsed().as_micros() as usize);
            std::time::Instant::now()
        });
        let node = level_hit.and_then(|(.., node)| node);
        if let Some((actor, hit, _)) = level_hit {
            reach = hit.time;
            if visit(actor, hit) {
                return node;
            }
        }
        if flags & (trace::PAWNS | trace::MOVERS | trace::VOLUMES | trace::OTHERS | trace::LEVEL_GEOMETRY) == 0 {
            return node;
        }
        let zero_extent = extent == Vector::ZERO;
        let blocks_traces = if zero_extent { classes::Actor::bBlockZeroExtentTraces } else { classes::Actor::bBlockNonZeroExtentTraces };
        let length = (end - start).size();
        let candidates = self.colliders_along([start.x, start.y], [end.x, end.y], extent.x.max(extent.y));
        let mut source_owners = [None; OWNER_CHAIN];
        for (slot, owner) in source_owners.iter_mut().zip(source.into_iter().flat_map(|s| self.owner_chain(s))) {
            *slot = Some(owner);
        }
        for entry in &candidates {
            let actor = entry.actor;
            if self.world.is_static(actor)
                || Some(actor) == source
                || self.store.is_deleted(actor)
                || !self.store.read_or(actor, classes::Actor::bCollideActors, false)
                || !self.store.read_or(actor, blocks_traces, false)
                || source_owners.iter().map_while(|&owner| owner).any(|owner| owner == actor)
                || !self.should_trace(actor, source, flags)
            {
                continue;
            }
            self.count(crate::profiling::Work::TraceCandidate);
            let ragdoll = if zero_extent { self.ragdoll_line_check(actor, start, end) } else { None };
            if ragdoll.is_some() {
                self.count(crate::profiling::Work::TraceRagdoll);
            }
            let hit = if let Some(hit) = ragdoll {
                hit
            } else if let Some((min, max)) = self.shape_reach(actor) {
                let near = segment_near_box(start, end, min - extent, max + extent);
                near.then(|| self.fill_shape(actor).and_then(|placement| self.placed_shape(actor, &placement))).flatten().and_then(|shape| {
                    let primitive = if shape.model { Primitive::Brush } else { Primitive::StaticMesh };
                    let units = if zero_extent && shape.model { 0.5 } else { pull_back_units(primitive, length) };
                    if zero_extent { mesh_line_check([&*shape.lines], start, end) } else { mesh_box_check([&*shape.boxes], start, end, extent) }
                        .map(|hit| pull_back(start, end, hit, units))
                })
            } else if self.store.is_a(actor, self.script.lookups.class_names.fluid_surface_info) {
                let height = self.store.vector(actor, classes::Actor::Location)[2];
                crate::collision::fluid_line_check(self.fluid_bounds(actor), height, start, end, extent)
            } else {
                let radius = self.store.read_or(actor, classes::Actor::CollisionRadius, 0.0) + extent.x.max(extent.y);
                let height = self.store.read_or(actor, classes::Actor::CollisionHeight, 0.0) + extent.z;
                segment_cylinder(start, end, self.store.vector(actor, classes::Actor::Location), radius, height).map(|hit| pull_back(start, end, hit, CYLINDER_PULL_BACK * actor_share * length))
            };
            if let Some(hit) = hit.filter(|hit| hit.time <= reach)
                && visit(Some(actor), hit)
            {
                break;
            }
        }
        self.give_entries(candidates);
        if let Some(started) = timed {
            self.count_n(crate::profiling::Work::TraceActorsMicros, started.elapsed().as_micros() as usize);
        }
        node
    }

    #[expect(clippy::unnecessary_wraps, reason = "every native dispatcher has this shape: `natives::call` returns its result")]
    pub(crate) fn trace_native(&mut self, native: group::Trace, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        let here = this.map_or(Vector::ZERO, |this| self.store.vector(this, classes::Actor::Location));
        if native == group::Trace::FastTrace {
            let end = vector_arg(args, 0).unwrap_or(here);
            let start = vector_arg(args, 1).unwrap_or(here);
            return Ok(Some(Value::Bool(!self.any_hit(start, end, Vector::ZERO, this, trace::WORLD))));
        }
        let end = vector_arg(args, 2).unwrap_or(here);
        let start = vector_arg(args, 3).unwrap_or(here);
        let actors = match args.get(4) {
            None | Some(Value::Map) => this.is_some_and(|this| self.store.read_or(this, classes::Actor::bCollideActors, false)),
            Some(value) => crate::interp::truthy(value),
        };
        let extent = vector_arg(args, 5).unwrap_or(Vector::ZERO);
        let flags = if actors { trace::PROJ_TARGETS } else { trace::WORLD };
        let mut first = None;
        let node = self.line_check_each(start, end, extent, this, flags, |actor, hit| keep_earliest(&mut first, actor, hit));
        let Some((actor, hit)) = first else {
            // A miss still writes the zeroed result: scripts keeping `HitLocation` see (0, 0, 0), not the previous hit.
            for slot in args.iter_mut().take(2) {
                *slot = Value::Vector(Vector::ZERO);
            }
            if let Some(slot @ Value::Object(_)) = args.get_mut(6) {
                *slot = Value::Object(None);
            }
            return Ok(Some(Value::Object(None)));
        };
        if let Some(slot) = args.get_mut(0) {
            *slot = Value::Vector(hit.location);
        }
        if let Some(slot) = args.get_mut(1) {
            *slot = Value::Vector(hit.normal);
        }
        if matches!(args.get(6), Some(Value::Object(_))) {
            let material = if extent == Vector::ZERO { self.hit_material(actor, start, end, hit.location, node) } else { None };
            args[6] = Value::Object(material);
        }
        Ok(Some(Value::Object(actor)))
    }

    fn hit_material(&mut self, actor: Option<ObjectId>, start: Vector, end: Vector, location: Vector, node: Option<usize>) -> Option<ObjectId> {
        if actor.is_some() && actor == self.level {
            let model = self.world.model.as_ref()?;
            let node = p2_collision::coplanar_node_at(model, node?, location)?;
            let material = model.surfaces.get(model.nodes.get(node)?.surface)?.material;
            let map = self.world.map?;
            let loader = self.loader.clone();
            let id = self.object_ref(&loader.package(map).package, map, material)?;
            self.load_stub(id);
            return Some(id);
        }
        let mesh_actor = actor?;
        let shape = self.fill_shape(mesh_actor).and_then(|placement| self.placed_shape(mesh_actor, &placement))?;
        let (_, _, triangle) = mesh_line_check_at([&*shape.lines], start, end)?;
        let slot = shape.lines.slot(triangle)? as usize;
        if let Some(Value::Array(skins)) = self.store.get(mesh_actor, classes::Actor::Skins)
            && let Some(&Value::Object(Some(skin))) = skins.get(slot)
        {
            self.load_stub(skin);
            return Some(skin);
        }
        let mesh = self.store.read_or(mesh_actor, classes::Actor::StaticMesh, None)?;
        let loader = self.loader.clone();
        let (package, materials) = match self.world.mesh_materials.get(&mesh) {
            Some(known) => known.clone()?,
            None => {
                let read = loader.loaded_export_by_path_of_class(&self.store.object(mesh).path, crate::bones::STATIC_MESH).and_then(|(package, export)| {
                    let source = loader.package(package);
                    let materials = read_static_mesh_materials(&source.package, &source.data, &source.package.exports[export]).ok()?;
                    Some((package, Arc::<[i32]>::from(materials)))
                });
                self.world.mesh_materials.insert(mesh, read.clone());
                read?
            }
        };
        let source = loader.package(package);
        let id = self.object_ref(&source.package, package, *materials.get(slot)?)?;
        self.load_stub(id);
        Some(id)
    }

    pub(crate) fn trace_actors_items(&mut self, this: Option<ObjectId>, args: &[Value]) -> Vec<Value> {
        let class = match args.first() {
            Some(&Value::Object(Some(class))) => match self.class_of_object(class) {
                Ok(Some(class)) => Some(class),
                _ => return Vec::new(),
            },
            _ => None,
        };
        let here = this.map_or(Vector::ZERO, |this| self.store.vector(this, classes::Actor::Location));
        let (end, start, extent) = (vector_arg(args, 3).unwrap_or(here), vector_arg(args, 4).unwrap_or(here), vector_arg(args, 5).unwrap_or(Vector::ZERO));
        self.line_check(start, end, extent, this, trace::ALL_COLLIDING)
            .into_iter()
            .map(|(actor, hit)| match actor {
                Some(actor) if !self.store.is_deleted(actor) && class.is_none_or(|class| self.store.object(actor).class.is_some_and(|of| self.store.ancestors(of).any(|c| c == class))) => Value::Struct(vec![
                    Value::Object(Some(actor)),
                    Value::Vector(hit.location),
                    Value::Vector(hit.normal),
                ]),
                _ => Value::Map,
            })
            .collect()
    }
}
