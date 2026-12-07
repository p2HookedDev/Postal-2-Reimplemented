use p2_collision::{Primitive, mesh_box_check, pull_back_units, segment_cylinder};
use p2_math::{Rotator, Vector};
use crate::hash::Gather;
use crate::volumes::{OldZone, ZoneEvents};
use crate::world::trace;
use crate::{Error, Kind, LoaderRef, ObjectId, Value, Vm};
use super::{Bases, CYLINDER_PULL_BACK, MOVE_TEST_ADJUST, MoveHit, Sweep, SweepActors, SweepAgainst, nearly_zero};
use crate::classes;

const WALL_NORMAL_Z: f32 = 0.7;

#[derive(Clone, Copy)]
pub(crate) struct MoveOutcome {
    pub hit: MoveHit,
    pub moved: bool,
}

fn move_trace_flags(collide_actors: bool, collide_world: bool) -> u32 {
    let actors = if collide_actors { trace::PAWNS | trace::VOLUMES | trace::OTHERS } else { 0 };
    actors | if collide_world { trace::WORLD } else { 0 }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn sweep(&mut self, mover: ObjectId, sweep: Sweep, against: SweepAgainst, mut touches: Option<&mut Vec<MoveHit>>) -> MoveHit {
        let Sweep { start, delta, radius, height } = sweep;
        let SweepAgainst { world, actors, ignore_bases } = against;
        let length = delta.size();
        let mut best = MoveHit::NONE;
        if length < 1e-4 {
            return best;
        }
        let end = start + delta;
        let extent = Vector::new(radius, radius, height);
        let level = self.level;
        let phase = self.profile_start();
        let bsp = if world { self.trace_bsp(start, end, extent) } else { None };
        self.profile_phase("sweep: bsp", phase);
        let phase = self.profile_start();
        let boxes = if world { self.trace_boxes(start, end, extent) } else { None };
        self.profile_phase("sweep: meshes and terrain", phase);
        let phase = self.profile_start();
        let mut consider = |time: f32, normal: Vector, actor: Option<ObjectId>| {
            if time < best.time {
                best = MoveHit { time, normal, actor };
            }
        };
        if let Some(hit) = bsp {
            consider(hit.time, hit.normal, level);
        }
        if let Some((actor, hit)) = boxes {
            consider(hit.time, hit.normal, actor);
        }
        let mut flags = move_trace_flags(self.store.read_or(mover, classes::Actor::bCollideActors, false), world);
        if actors == SweepActors::AllButPawns {
            flags &= !trace::PAWNS;
        }
        let blocks_traces = if extent == Vector::ZERO { classes::Actor::bBlockZeroExtentTraces } else { classes::Actor::bBlockNonZeroExtentTraces };
        if actors != SweepActors::None && flags != 0 {
            let (low, high) = ([0, 1, 2].map(|i| start[i].min(end[i])), [0, 1, 2].map(|i| start[i].max(end[i])));
            let nearby = self.entries_near([low[0], low[1]], [high[0], high[1]], radius, Gather::Traced);
            self.count(crate::profiling::Work::Sweep);
            self.count_n(crate::profiling::Work::SweepCandidate, nearby.len());
            let blocking = self.blocking(mover);
            for other in nearby.iter().filter(|e| e.blocks).map(|e| e.actor) {
                self.count(crate::profiling::Work::SweepBlockingCandidate);
                if other == mover {
                    continue;
                }
                let placed = self.primitive_placement(other);
                let bounds = placed.and_then(|found| self.placed_bounds_at(other, found));
                let cylinder_of = |vm: &Self| (vm.store.vector(other, classes::Actor::Location), vm.store.read_or(other, classes::Actor::CollisionRadius, 0.0), vm.store.read_or(other, classes::Actor::CollisionHeight, 0.0));
                let (min, max, cylinder) = if let Some((min, max)) = bounds {
                    let grow = Vector::new(radius + 1.0, radius + 1.0, height + 1.0);
                    (min - grow, max + grow, None)
                } else {
                    let (centre, other_radius, other_height) = cylinder_of(self);
                    let (r, h) = (radius + other_radius + 1.0, height + other_height + 1.0);
                    let grow = Vector::new(r, r, h);
                    (centre - grow, centre + grow, Some((centre, other_radius, other_height)))
                };
                if (0..3).any(|i| max[i] < low[i] || min[i] > high[i]) {
                    self.count(crate::profiling::Work::SweepBoundsReject);
                    continue;
                }
                if self.in_owner_chain(mover, other)
                    || self.store.is_deleted(other)
                    || !self.store.read_or(other, classes::Actor::bCollideActors, false)
                    || !self.store.read_or(other, blocks_traces, false)
                    || !self.should_trace(other, Some(mover), flags)
                    || (ignore_bases && self.is_based_on(mover, other))
                {
                    continue;
                }
                let blocks = self.blocked_by_actor(blocking, other) && self.class_blocks(other, mover);
                if blocks && self.is_based_on(other, mover) {
                    continue;
                }
                if !blocks && touches.is_none() {
                    continue;
                }
                self.count(crate::profiling::Work::SweepTested);
                let shape = bounds.and(placed).and_then(|found| self.fill_shape_at(other, found)).and_then(|placement| self.placed_shape(other, &placement));
                let hit = if let Some(shape) = shape {
                    let primitive = if shape.model { Primitive::Brush } else { Primitive::StaticMesh };
                    let back = pull_back_units(primitive, length) / length;
                    mesh_box_check([&*shape.boxes], start, end, extent).map(|hit| ((hit.time - back).clamp(0.0, 1.0), hit.normal))
                } else {
                    let (centre, other_radius, other_height) = cylinder.unwrap_or_else(|| cylinder_of(self));
                    let (r, h) = (radius + other_radius, height + other_height);
                    segment_cylinder(start, end, centre, r, h).map(|hit| ((hit.time - CYLINDER_PULL_BACK).max(0.0), hit.normal))
                };
                let Some((time, normal)) = hit else { continue };
                if blocks {
                    consider(time, normal, Some(other));
                } else if let Some(touches) = touches.as_deref_mut()
                    && !(ignore_bases && self.is_joined_to(mover, other))
                {
                    touches.push(MoveHit { time, normal, actor: Some(other) });
                }
            }
            self.give_entries(nearby);
        }
        self.profile_phase("sweep: actors", phase);
        best
    }

    pub fn move_check(&mut self, actor: ObjectId, start: Vector, delta: Vector) -> Option<(f32, Vector, Option<ObjectId>)> {
        let (radius, height) = self.store.collision_size(actor);
        let hit = self.sweep(actor, Sweep { start, delta, radius, height }, SweepAgainst::WORLD_AND_ACTORS, None);
        (hit.time < 1.0).then_some((hit.time, hit.normal, hit.actor))
    }

    pub(crate) fn move_actor(&mut self, actor: ObjectId, delta: Vector, bases: Bases) -> Result<MoveHit, Error> {
        Ok(self.move_actor_outcome(actor, delta, bases)?.hit)
    }

    /// A refused move keeps its hit, as retail: physics sees no wall from the refusal, only `moved` is false.
    pub(crate) fn move_actor_outcome(&mut self, actor: ObjectId, delta: Vector, bases: Bases) -> Result<MoveOutcome, Error> {
        let rotation = self.store.rotator_of(actor, classes::Actor::Rotation);
        self.move_actor_turning(actor, delta, rotation, bases)
    }

    pub(crate) fn move_actor_turning(&mut self, actor: ObjectId, delta: Vector, rotation: Rotator, bases: Bases) -> Result<MoveOutcome, Error> {
        if self.immovable(actor) {
            return Ok(MoveOutcome { hit: MoveHit::NONE, moved: false });
        }
        let start = self.store.vector(actor, classes::Actor::Location);
        let old_rotation = self.store.rotator_of(actor, classes::Actor::Rotation);
        let turning = rotation != old_rotation;
        if nearly_zero(delta) && !(turning && self.store.array_words(actor, classes::Actor::Attached).is_some_and(|words| !words.is_empty())) {
            self.store.set_vector(actor, classes::Actor::Location, start + delta);
            if turning {
                self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
            }
            self.relocate(actor);
            self.volume_moved(actor);
            return Ok(MoveOutcome { hit: MoveHit::NONE, moved: true });
        }
        if self.is_encroacher(actor) {
            let moved = self.move_encroacher(actor, start + delta, rotation)?;
            return Ok(MoveOutcome { hit: MoveHit::NONE, moved });
        }
        let collides = self.store.read_or(actor, classes::Actor::bCollideActors, false);
        let world = self.store.read_or(actor, classes::Actor::bCollideWorld, false);
        let mut touches = Vec::new();
        let against = SweepAgainst { world, actors: SweepActors::All, ignore_bases: bases == Bases::Ignore };
        let (moved, hit) = if nearly_zero(delta) { (Vector::ZERO, MoveHit::NONE) } else { self.adjusted_sweep(actor, start, delta, against, collides.then_some(&mut touches)) };
        self.store.set_vector(actor, classes::Actor::Location, start + moved);
        if turning {
            self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
        }
        self.relocate(actor);
        if !self.carry_attached(actor, start, moved, old_rotation, rotation)? {
            return Ok(MoveOutcome { hit, moved: false });
        }
        self.update_relative_location(actor);
        if let Some(other) = hit.actor
            && !self.is_based_on(actor, other)
        {
            let world_geometry = Some(other) == self.level || self.store.read_or(other, classes::Actor::bWorldGeometry, false);
            if !world_geometry {
                self.notify_bump(other, actor)?;
            }
            let wall = self.store.is_a(actor, Kind::Pawn) && hit.normal.z < WALL_NORMAL_Z && self.store.is_a(other, Kind::StaticMeshActor);
            if !world_geometry || wall {
                self.notify_bump(actor, other)?;
            }
        }
        touches.sort_by(|a, b| a.time.total_cmp(&b.time));
        for touch in touches.into_iter().filter(|t| t.time < hit.time) {
            if self.store.is_deleted(actor) {
                break;
            }
            if let Some(other) = touch.actor {
                self.begin_touch(actor, other)?;
            }
        }
        if collides && !self.store.is_deleted(actor) {
            self.end_touches(actor)?;
        }
        self.set_zone(actor, ZoneEvents::Sent, OldZone::Region)?;
        Ok(MoveOutcome { hit, moved: hit.time > 0.0 })
    }

    pub(crate) fn adjusted_sweep(&mut self, actor: ObjectId, start: Vector, delta: Vector, against: SweepAgainst, touches: Option<&mut Vec<MoveHit>>) -> (Vector, MoveHit) {
        let (radius, height) = self.store.collision_size(actor);
        let test = delta + ((delta * (1.0 / delta.size())) * MOVE_TEST_ADJUST);
        let hit = self.sweep(actor, Sweep { start, delta: test, radius, height }, against, touches);
        let (moved, time) = pulled_back(delta, hit.time);
        (moved, MoveHit { time, ..hit })
    }
}

fn pulled_back(delta: Vector, test_time: f32) -> (Vector, f32) {
    if test_time >= 1.0 {
        return (delta, test_time);
    }
    let length = delta.size();
    let direction = delta * (1.0 / length);
    let reach = (length + MOVE_TEST_ADJUST) * test_time;
    if reach <= MOVE_TEST_ADJUST {
        return (Vector::ZERO, 0.0);
    }
    let test = delta + (direction * MOVE_TEST_ADJUST);
    ((test * test_time) - (direction * MOVE_TEST_ADJUST), (reach - MOVE_TEST_ADJUST) / length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movers_and_world_geometry_follow_collide_world_alone() {
        for collide_actors in [false, true] {
            for collide_world in [false, true] {
                let flags = move_trace_flags(collide_actors, collide_world);
                assert_eq!(flags & (trace::MOVERS | trace::LEVEL_GEOMETRY) != 0, collide_world);
                assert_eq!(flags & (trace::PAWNS | trace::VOLUMES | trace::OTHERS) != 0, collide_actors);
                assert_eq!(flags & (trace::ONLY_PROJ_ACTOR | trace::BLOCKING), 0);
            }
        }
    }

    #[test]
    fn a_stop_inside_the_overshoot_is_pulled_back_and_counts_as_a_hit() {
        let delta = Vector::new(10.0, 0.0, 0.0);
        assert_eq!(pulled_back(delta, 1.0), (delta, 1.0));
        let (moved, time) = pulled_back(delta, 11.0 / 12.0);
        assert!((moved.x - 9.0).abs() < 1e-4 && (time - 0.9).abs() < 1e-4);
        assert_eq!(pulled_back(delta, 2.0 / 12.0), (Vector::ZERO, 0.0));
    }
}
