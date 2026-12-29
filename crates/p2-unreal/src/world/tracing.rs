use std::sync::Arc;
use p2_assets::{layer_alpha, read_palette, read_static_mesh_materials, read_texture};
use p2_collision::{Hit, HitSurface, LineShape, Primitive, StaticCylinder, StaticShape, Struck, line_pull_back_units, mesh_box_check_at, mesh_line_check_at, pull_back, pull_back_units, segment_cylinder, segment_near_box};
use p2_math::Vector;
use p2_script::{Objects, Source};
use crate::native_id::group;
use crate::natives::vector_arg;
use crate::collision::Placement;
use crate::hash::Gather;
use crate::physics::CYLINDER_PULL_BACK;
use crate::{Error, LoaderRef, ObjectId, Value, Vm};
use super::{LineBlocking, trace};
use crate::classes;

const ACTOR_CHECK_PAST_BSP: f32 = 5.0;
const ACTOR_CHECK_PAST_TERRAIN: f32 = 20.0;
const ACTOR_CHECK_EPSILON: f32 = 1e-4;
const GATHER_PAST_UNITS: f32 = 8.0;
const TERRAIN_LAYERS: usize = 32;

#[derive(Clone)]
struct LayerAlpha {
    texture: ObjectId,
    alpha: Option<Arc<(u32, u32, Vec<u8>)>>,
}

fn strongest_layer(layers: impl IntoIterator<Item = LayerAlpha>, (x, y): (usize, usize), (width, height): (usize, usize)) -> Option<ObjectId> {
    let mut best = None;
    let mut most = 0;
    for layer in layers {
        let alpha = layer.alpha.as_deref().map_or(0, |(w, h, alpha)| {
            let (w, h) = (*w as usize, *h as usize);
            alpha.get(x * w / width.max(1) + y * h / height.max(1) * w).copied().unwrap_or(0)
        });
        if alpha > most {
            (most, best) = (alpha, Some(layer.texture));
            if most == u8::MAX {
                break;
            }
        }
    }
    best
}

fn actor_check_share(start: Vector, level_hit: &Hit, past: f32) -> f32 {
    let distance = (level_hit.location - start).size();
    (level_hit.time * (distance + past) / (distance + ACTOR_CHECK_EPSILON)).min(1.0)
}

fn gather_end(start: Vector, end: Vector, length: f32, share: f32) -> Vector {
    let gathered = share + CYLINDER_PULL_BACK + GATHER_PAST_UNITS / length;
    if gathered < 1.0 { start.lerp(end, gathered) } else { end }
}

fn keep_earliest(best: &mut Option<(Option<ObjectId>, Hit)>, actor: Option<ObjectId>, hit: Hit) -> bool {
    if best.as_ref().is_none_or(|(_, b)| hit.time.total_cmp(&b.time).is_lt()) {
        *best = Some((actor, hit));
        return true;
    }
    false
}

impl<L: LoaderRef> Vm<L> {
    pub fn trace_static_world(&self, start: Vector, end: Vector, extent: Vector) -> Option<Hit> {
        self.trace_static_world_actor(start, end, extent).map(|(_, hit, _)| hit)
    }

    pub(crate) fn fast_line_clear(&self, start: Vector, end: Vector) -> bool {
        self.world.statics.fast_line_clear(start, end)
    }

    fn struck_actor(&self, struck: Struck) -> Option<ObjectId> {
        match struck {
            Struck::Bsp => self.level,
            Struck::Actor(index) => Some(ObjectId(index)),
        }
    }

    pub(crate) fn trace_static_world_actor(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Option<ObjectId>, Hit, Option<usize>)> {
        self.world.statics.trace(start, end, extent, |owner| self.static_blocks(owner, extent)).map(|(struck, hit, node)| (self.struck_actor(struck), hit, node))
    }

    fn static_blocks(&self, owner: u32, extent: Vector) -> bool {
        let actor = ObjectId(owner);
        let blocks_traces = if extent == Vector::ZERO { classes::Actor::bBlockZeroExtentTraces } else { classes::Actor::bBlockNonZeroExtentTraces };
        !self.static_shape_replaced(actor) && !self.store.is_deleted(actor) && self.store.read_or(actor, classes::Actor::bCollideActors, false) && self.store.read_or(actor, blocks_traces, false)
    }

    fn trace_level(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Option<ObjectId>, Hit, Option<HitSurface>)> {
        self.world.statics.level_contact(start, end, extent).map(|(struck, hit, surface)| (self.struck_actor(struck), hit, surface))
    }

    fn trace_static_meshes(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Option<ObjectId>, Hit, Option<HitSurface>)> {
        self.world.statics.mesh_contact(start, end, extent, |owner| self.static_blocks(owner, extent)).map(|(owner, hit, surface)| (Some(ObjectId(owner)), hit, surface))
    }

    pub(crate) fn trace_boxes(&self, start: Vector, end: Vector, extent: Vector) -> Option<(Option<ObjectId>, Hit)> {
        self.world.statics.terrain_and_boxes(start, end, extent, |owner| self.static_blocks(owner, extent)).map(|(owner, hit)| (Some(ObjectId(owner)), hit))
    }

    pub(crate) fn trace_bsp(&self, start: Vector, end: Vector, extent: Vector) -> Option<Hit> {
        self.world.statics.bsp_box(start, end, extent)
    }

    pub(crate) fn world_encroached(&mut self, location: Vector, extent: Vector, ignored: Option<ObjectId>) -> bool {
        let reach = extent.x.max(extent.y);
        let statics = &self.world.statics;
        let traced = |owner: u32| self.static_blocks(owner, extent) && self.should_trace(ObjectId(owner), None, trace::WORLD);
        if statics.bsp_encroached(location, extent) || statics.terrain_encroached(location, extent) || statics.boxes_overlap(location, extent, traced) {
            return true;
        }
        if self.world.moving_geometry.is_empty() {
            return false;
        }
        let nearby = self.collision_hash().near([location.x - reach, location.y - reach], [location.x + reach, location.y + reach], Gather::Traced);
        let found = nearby.iter().any(|e| {
            Some(e.actor) != ignored && self.world.is_moving_geometry(e.actor) && {
                let placed = self.primitive_placement(e.actor);
                if let Some(found) = placed {
                    self.fill_shape_at(e.actor, found);
                }
                self.moving_geometry_encroached(e.actor, placed.map(|(.., placement)| placement), location, extent)
            }
        });
        self.give_entries(nearby);
        found
    }

    pub(crate) fn first_world_hit(&mut self, start: Vector, end: Vector, extent: Vector, ignored: Option<ObjectId>) -> Option<Hit> {
        let mut best = None;
        self.line_check_each(start, end, extent, None, trace::WORLD, |actor, hit, _| {
            if ignored.is_none() || actor != ignored {
                keep_earliest(&mut best, actor, hit);
            }
            false
        });
        best.map(|(_, hit)| hit)
    }

    pub(crate) fn world_trace_can_hit(&self, actor: ObjectId) -> bool {
        Some(actor) == self.level
            || self.world.cached(actor, super::cached::LINE | super::cached::BOX)
            || self.store.is_a(actor, crate::Kind::Mover)
            || self.store.is_a(actor, crate::Kind::TerrainInfo)
            || self.store.read_or(actor, classes::Actor::bWorldGeometry, false)
    }

    pub(crate) fn bsp_encroached(&self, location: Vector, extent: Vector) -> bool {
        self.world.statics.bsp_encroached(location, extent)
    }

    fn moving_geometry_encroached(&self, actor: ObjectId, placement: Option<Placement>, location: Vector, extent: Vector) -> bool {
        if self.store.is_deleted(actor)
            || !self.store.read_or(actor, classes::Actor::bCollideActors, false)
            || !self.store.read_or(actor, classes::Actor::bBlockNonZeroExtentTraces, false)
            || !self.should_trace(actor, None, trace::WORLD)
        {
            return false;
        }
        match placement {
            Some(placement) => self.placed_shape(actor, &placement).is_some_and(|shape| p2_collision::mesh_box_overlaps([&*shape.boxes], location, extent)),
            None => {
                let (radius, height) = self.store.collision_size(actor);
                crate::actors::cylinders_meet(self.store.vector(actor, classes::Actor::Location), location, radius + extent.x, height + extent.z)
            }
        }
    }

    pub(crate) fn trace_lines(&self, start: Vector, end: Vector) -> Option<Hit> {
        self.world.statics.lines(start, end, |owner| self.static_blocks(owner, Vector::ZERO))
    }

    pub fn particle_line_blocking(&self, actor: ObjectId) -> LineBlocking {
        use crate::Kind;
        let flags = [classes::Actor::bCollideActors, classes::Actor::bBlockZeroExtentTraces, classes::Actor::bWorldGeometry];
        if self.store.is_deleted(actor)
            || !flags.into_iter().all(|flag| self.store.read_or(actor, flag, false))
            || self.store.read_or(actor, classes::Actor::bOnlyAffectPawns, false)
            || self.store.is_a(actor, Kind::Pawn)
            || self.store.is_a(actor, Kind::Mover)
        {
            LineBlocking::Passes
        } else if self.is_class_blocker(actor) {
            LineBlocking::ByClass
        } else {
            LineBlocking::Stops
        }
    }

    pub fn static_line_cached(&self, actor: ObjectId) -> bool {
        self.world.cached(actor, super::cached::LINE | super::cached::CYLINDER)
    }

    pub fn static_shape_replaced(&self, actor: ObjectId) -> bool {
        self.world.cached(actor, super::cached::REPLACED)
    }

    pub fn line_shape(&mut self, actor: ObjectId) -> Option<LineShape> {
        if let Some(shape) = self.fill_shape(actor).and_then(|placement| self.placed_shape(actor, &placement)) {
            let primitive = if shape.model { Primitive::Brush } else { Primitive::StaticMesh };
            return Some(LineShape::Mesh(StaticShape { shape: Arc::clone(&shape.lines), primitive, owner: actor.0 }));
        }
        if self.store.is_a(actor, self.script.lookups.class_names.fluid_surface_info) {
            return None;
        }
        let (radius, height) = self.store.collision_size(actor);
        Some(LineShape::Cylinder(StaticCylinder { owner: actor.0, location: self.store.vector(actor, classes::Actor::Location), radius, height }))
    }

    pub fn owner_chain(&self, actor: ObjectId) -> impl Iterator<Item = ObjectId> {
        std::iter::successors(Some(actor), |&at| self.store.read_or(at, classes::Actor::Owner, None)).take(self.store.objects.len())
    }

    pub fn is_owned_by(&self, actor: ObjectId, owner: ObjectId) -> bool {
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
        self.line_check_each(start, end, extent, source, flags, |actor, hit, _| {
            hits.push((actor, hit));
            false
        });
        hits.sort_by(|a, b| a.1.time.total_cmp(&b.1.time));
        hits
    }

    pub(crate) fn first_hit(&mut self, start: Vector, end: Vector, extent: Vector, source: Option<ObjectId>, flags: u32) -> Option<(Option<ObjectId>, Hit)> {
        self.first_contact(start, end, extent, source, flags).0
    }

    pub(super) fn first_contact(&mut self, start: Vector, end: Vector, extent: Vector, source: Option<ObjectId>, flags: u32) -> (Option<(Option<ObjectId>, Hit)>, Option<HitSurface>) {
        let mut best = None;
        let mut surface = None;
        self.line_check_each(start, end, extent, source, flags, |actor, hit, contact| {
            if keep_earliest(&mut best, actor, hit) {
                surface = contact;
            }
            false
        });
        (best, surface)
    }

    pub(crate) fn first_found_is(&mut self, source: Option<ObjectId>, from: Vector, actor: ObjectId) -> bool {
        let to = self.store.vector(actor, classes::Actor::Location);
        let mut found = None;
        self.line_check_each(from, to, Vector::ZERO, source, trace::WORLD, |hit, _, _| {
            found = Some(hit);
            true
        });
        found.is_none_or(|hit| hit == Some(actor))
    }

    pub(crate) fn any_hit(&mut self, start: Vector, end: Vector, extent: Vector, source: Option<ObjectId>, flags: u32) -> bool {
        let mut blocked = false;
        self.line_check_each(start, end, extent, source, flags | trace::STOP_AT_FIRST_HIT, |_, _, _| {
            blocked = true;
            true
        });
        blocked
    }

    fn blocks_coronas(&self, actor: ObjectId, flags: u32) -> bool {
        flags & trace::CORONA != 0 && self.draw_type_of(actor) == Some(crate::enums::EDrawType::StaticMesh) && self.store.read_or(actor, classes::Actor::StaticMesh, None).is_some()
    }

    pub fn corona_blocked(&mut self, eye: Vector, light: Vector) -> bool {
        self.any_hit(eye, light, Vector::ZERO, None, trace::WORLD | trace::CORONA)
    }

    pub fn zones_seen_from(&self, eye: Vector) -> u64 {
        let Some(model) = self.world.statics.model.as_ref() else { return u64::MAX };
        let Some(leaf) = p2_collision::point_leaf(model, eye).and_then(|leaf| model.leaves.get(leaf)) else { return u64::MAX };
        if leaf.visible_zones == 0 {
            return u64::MAX;
        }
        leaf.visible_zones | 1 | (1u64 << (p2_collision::point_zone(model, eye) & 63))
    }

    pub(crate) fn zones_connected(&self, from: u8, to: u8) -> bool {
        self.world.statics.model.as_ref().and_then(|model| model.zones.get(usize::from(from))).is_some_and(|zone| zone.connectivity[usize::from(to / 64)] >> (to % 64) & 1 != 0)
    }

    pub fn zone_number(&self, point: Vector) -> u8 {
        self.world.statics.zone(point)
    }

    pub fn zone_hops_between(&self, zone_a: u8, zone_b: u8) -> u8 {
        self.world.statics.zone_hops_between(zone_a, zone_b)
    }

    fn line_check_each(
        &mut self,
        start: Vector,
        end: Vector,
        extent: Vector,
        source: Option<ObjectId>,
        flags: u32,
        mut visit: impl FnMut(Option<ObjectId>, Hit, Option<HitSurface>) -> bool,
    ) {
        let mut reach = 1.0;
        let timed = self.diagnostics.count_work.then(std::time::Instant::now);
        self.count(crate::profiling::Work::Trace);
        let level = if flags & trace::LEVEL == 0 { None } else { self.trace_level(start, end, extent) };
        let stopped = level.is_some() && flags & trace::STOP_AT_FIRST_HIT != 0;
        let meshes = if flags & trace::LEVEL_GEOMETRY == 0 || stopped { None } else { self.trace_static_meshes(start, end, extent) };
        let actor_share = level.as_ref().map_or(1.0, |(actor, hit, _)| actor_check_share(start, hit, if *actor == self.level { ACTOR_CHECK_PAST_BSP } else { ACTOR_CHECK_PAST_TERRAIN }));
        let level_hit = level.into_iter().chain(meshes).min_by(|a, b| a.1.time.total_cmp(&b.1.time));
        let timed = timed.map(|started| {
            self.count_n(crate::profiling::Work::TraceWorldMicros, started.elapsed().as_micros() as usize);
            std::time::Instant::now()
        });
        if let Some((actor, hit, surface)) = level_hit {
            reach = hit.time;
            if visit(actor, hit, surface) || stopped {
                return;
            }
        }
        if flags & (trace::PAWNS | trace::MOVERS | trace::VOLUMES | trace::OTHERS | trace::LEVEL_GEOMETRY) == 0 {
            return;
        }
        let zero_extent = extent == Vector::ZERO;
        let blocks_traces = if zero_extent { classes::Actor::bBlockZeroExtentTraces } else { classes::Actor::bBlockNonZeroExtentTraces };
        let length = (end - start).size();
        let ragdolls = zero_extent && !self.karma.ragdolls.is_empty();
        let gathered = gather_end(start, end, length, if ragdolls { actor_share } else { reach });
        let candidates = self.colliders_along([start.x, start.y], [gathered.x, gathered.y], extent.x.max(extent.y));
        let static_shape = if zero_extent { super::cached::LINE } else { super::cached::BOX };
        for entry in &candidates {
            let actor = entry.actor;
            if self.world.cached(actor, static_shape)
                || Some(actor) == source
                || self.store.is_deleted(actor)
                || !self.store.read_or(actor, classes::Actor::bCollideActors, false)
                || !self.store.read_or(actor, blocks_traces, false)
                || source.is_some_and(|source| self.is_owned_by(source, actor))
                || !self.should_trace(actor, source, flags)
            {
                continue;
            }
            self.count(crate::profiling::Work::TraceCandidate);
            let ragdoll = if zero_extent { self.ragdoll_line_check(actor, start, end, actor_share) } else { None };
            if ragdoll.is_some() {
                self.count(crate::profiling::Work::TraceRagdoll);
            }
            let mut surface = None;
            let hit = if let Some(hit) = ragdoll {
                hit
            } else if let Some(found) = self.primitive_placement(actor)
                && let Some((min, max)) = self.shape_reach_at(actor, found)
            {
                let near = segment_near_box(start, end, min - extent, max + extent);
                near.then(|| self.fill_shape_at(actor, found).and_then(|placement| self.placed_shape(actor, &placement))).flatten().and_then(|shape| {
                    let primitive = if shape.model { Primitive::Brush } else { Primitive::StaticMesh };
                    let units = if zero_extent { line_pull_back_units(primitive, length) } else { pull_back_units(primitive, length) };
                    let hit = if zero_extent {
                        let (hit, _, triangle) = mesh_line_check_at([&*shape.lines], start, end)?;
                        surface = shape.lines.slot(triangle).map(HitSurface::Mesh);
                        hit
                    } else {
                        let (hit, triangle) = mesh_box_check_at(&shape.boxes, start, end, extent)?;
                        surface = shape.boxes.slot(triangle).map(HitSurface::Mesh);
                        hit
                    };
                    Some(pull_back(start, end, hit, units))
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
                && visit(Some(actor), hit, surface)
            {
                break;
            }
        }
        self.give_entries(candidates);
        if let Some(started) = timed {
            self.count_n(crate::profiling::Work::TraceActorsMicros, started.elapsed().as_micros() as usize);
        }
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
        let (first, surface) = self.first_contact(start, end, extent, this, flags);
        let Some((actor, hit)) = first else {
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
            let material = match surface {
                Some(HitSurface::Terrain(x, y)) => actor.and_then(|terrain| self.terrain_material(terrain, (x, y))),
                Some(HitSurface::Bsp(node)) => self.bsp_material(node, hit.location),
                Some(HitSurface::Mesh(slot)) => actor.and_then(|actor| self.mesh_material(actor, slot as usize)),
                None => None,
            };
            args[6] = Value::Object(material);
        }
        Ok(Some(Value::Object(actor)))
    }

    fn terrain_material(&mut self, actor: ObjectId, quad: (usize, usize)) -> Option<ObjectId> {
        let terrain = self.world.statics.terrain_owned_by(actor.0)?;
        let size = (terrain.width, terrain.height);
        let layers = (1..TERRAIN_LAYERS).filter_map(|i| {
            let [Value::Object(Some(texture)), Value::Object(alpha_map)] = self.store.fixed_members(actor, classes::TerrainInfo::Layers, i)? else { return None };
            Some(LayerAlpha { texture, alpha: alpha_map.and_then(|map| self.alpha_map(map)) })
        });
        let texture = strongest_layer(layers, quad, size)?;
        self.load_stub(texture);
        Some(texture)
    }

    fn alpha_map(&mut self, map: ObjectId) -> Option<Arc<(u32, u32, Vec<u8>)>> {
        if let Some(known) = self.world.terrain_alphas.get(&map) {
            return known.clone();
        }
        let loader = self.loader.clone();
        let alpha = self.export_of(map).and_then(|(package, export)| {
            let loaded = loader.package(package);
            let texture = read_texture(&mut Objects::new(&*loader), Source { package: &loaded.package, data: &loaded.data }, export).ok()?;
            let palette = texture.palette.and_then(|palette| {
                let found = loader.resolve_loaded(package, palette)?;
                let loaded = loader.package(found.package);
                read_palette(&loaded.package, &loaded.data, loaded.package.exports.get(found.export?)?).ok()
            });
            layer_alpha(&texture, palette.as_deref()).map(Arc::new)
        });
        self.world.terrain_alphas.insert(map, alpha.clone());
        alpha
    }

    fn bsp_material(&mut self, node: usize, location: Vector) -> Option<ObjectId> {
        let model = self.world.statics.model.as_ref()?;
        let node = p2_collision::coplanar_node_at(model, node, location)?;
        let material = model.surfaces.get(model.nodes.get(node)?.surface)?.material;
        let map = self.world.map?;
        let loader = self.loader.clone();
        let id = self.object_ref(&loader.package(map).package, map, material)?;
        self.load_stub(id);
        Some(id)
    }

    fn mesh_material(&mut self, mesh_actor: ObjectId, slot: usize) -> Option<ObjectId> {
        if let Some(Value::Object(Some(skin))) = self.store.element_of(mesh_actor, classes::Actor::Skins, slot) {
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
        let id = match *materials.get(slot)? {
            0 => {
                let field = classes::Material::DefaultMaterial;
                let class = self.find_class(field.class().package, field.class().name).ok()?;
                let Value::Object(default) = self.store.default_value(class, field)? else { return None };
                default?
            }
            material => self.object_ref(&source.package, package, material)?,
        };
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use crate::ObjectId;
    use super::{LayerAlpha, strongest_layer};

    #[test]
    fn a_terrain_hit_takes_the_texture_of_the_strongest_layer() {
        let layer = |texture, alpha: [u8; 4]| LayerAlpha { texture: ObjectId(texture), alpha: Some(Arc::new((2, 2, alpha.to_vec()))) };
        let layers = [layer(2, [10, 90, 0, 0]), layer(3, [10, 90, 0, 255]), LayerAlpha { texture: ObjectId(4), alpha: None }];
        assert_eq!(strongest_layer(layers.iter().cloned(), (0, 0), (4, 4)), Some(ObjectId(2)));
        assert_eq!(strongest_layer(layers.iter().cloned(), (2, 0), (4, 4)), Some(ObjectId(2)));
        assert_eq!(strongest_layer(layers.iter().cloned(), (3, 3), (4, 4)), Some(ObjectId(3)));
        assert_eq!(strongest_layer(layers.iter().cloned(), (0, 2), (4, 4)), None);
    }

    #[test]
    fn the_actor_gather_reaches_past_every_pulled_back_hit_it_can_keep() {
        use p2_math::Vector;
        use super::gather_end;
        let (start, end) = (Vector::new(-100.0, 20.0, 5.0), Vector::new(49_900.0, 20.0, 5.0));
        let length = (end - start).size();
        let reach = 0.25;
        let farthest_raw_hit = start.lerp(end, reach + 4.0 / length + crate::physics::CYLINDER_PULL_BACK);
        let gathered = gather_end(start, end, length, reach);
        assert!(gathered.x > farthest_raw_hit.x && gathered.x < end.x, "{gathered:?}");
        assert_eq!(gather_end(start, end, length, 1.0), end);
        assert_eq!(gather_end(start, end, length, f32::NAN), end);
        assert_eq!(gather_end(start, start, 0.0, 0.0), start);
        let short = Vector::new(-90.0, 20.0, 5.0);
        assert_eq!(gather_end(start, short, 10.0, 0.5), short);
    }

    #[test]
    fn the_owner_chain_has_no_depth_limit_and_an_owner_loop_ends() {
        use p2_test_package::{PackageBuilder, PropertyType};
        use crate::{Value, Vm, classes};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Actor", None);
        package.property(class, "Owner", PropertyType::Object, 0);
        let dir = package.write_to_temp("owner-chain-depth").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let chain: Vec<ObjectId> = (0..100).map(|_| vm.new_object(class, None)).collect();
        for pair in chain.windows(2) {
            vm.store.set(pair[0], classes::Actor::Owner, Value::Object(Some(pair[1])));
        }
        assert!(vm.is_owned_by(chain[0], chain[99]));
        assert!(vm.is_owned_by(chain[5], chain[5]));
        assert!(!vm.is_owned_by(chain[99], chain[0]));
        assert!(vm.in_owner_chain(chain[0], chain[99]) && !vm.in_owner_chain(chain[5], chain[5]));
        vm.store.set(chain[99], classes::Actor::Owner, Value::Object(Some(chain[0])));
        let stranger = vm.new_object(class, None);
        assert!(!vm.is_owned_by(chain[0], stranger));
    }
}
