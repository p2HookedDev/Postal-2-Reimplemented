use p2_math::{Rotator, Vector};
use crate::enums::{ENetMode, EPhysics};
use crate::native_id::group;
use crate::interp::NativeOutputs;
use crate::natives::{float_arg, object_arg, set_out, vec3};
use crate::physics::{Bases, gravity_direction, two_wall_adjust};
use crate::senses::SightCheck;
use crate::world::trace;
use crate::{Error, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const VISIBILITY_SCALE: f32 = 1.0 / 128.0;
const WALL_STEP_FACTOR: f32 = 1.5;
const WALL_STEP_BASE: f32 = 16.0;
const WALL_CHECK_SIDE: f32 = 1.4;
const WALL_OUT: f32 = 14.0;
const SLIDE_NORMAL_Z: f32 = 0.2;
const SLIDE_UP: f32 = 0.5;
const SLIDE_DOWN: f32 = -0.2;
const AIM_YAW_DIVISOR: f32 = 15.0;
const AIM_PITCH_DIVISOR: f32 = 18.0;
const AIM_RENDERED_SECONDS: f64 = 0.1;
const OTHER_ZONE_SIGHT: f32 = 0.04;
const PICK_TARGET_REACH_SQUARED: f32 = 4_000_000.0;

const MAX_NAVIGATION_POINTS: i32 = 100_000;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn ai_native(&mut self, native: group::Ai, this: ObjectId, args: &mut [Value], outputs: NativeOutputs<'_>) -> Result<Option<Value>, Error> {
        Ok(Some(match native {
            group::Ai::CanSee => Value::Bool(match object_arg(args, 0) {
                Some(other) => self.see_pawn(this, other, SightCheck::Full),
                None => false,
            }),
            group::Ai::PickWallAdjust => {
                let Some(pawn) = self.store.read_or(this, classes::Controller::Pawn, None) else { return Ok(None) };
                Value::Bool(self.pick_wall_adjust(pawn, vec3(args.first()))?)
            }
            group::Ai::FindPathTowardNearest => {
                let class = match object_arg(args, 0) {
                    Some(class) => self.class_of_object(class)?,
                    None => None,
                };
                Value::Object(self.find_path_toward_nearest(this, class)?)
            }
            group::Ai::MoveSmooth => {
                self.store.set(this, classes::Actor::bJustTeleported, Value::Bool(false));
                Value::Bool(self.move_smooth(this, vec3(args.first()))?)
            }
            group::Ai::AutonomousPhysics => {
                self.autonomous_physics(this, float_arg(args, 0))?;
                return Ok(None);
            }
            group::Ai::GetAssistedAimTarget => Value::Object(self.assisted_aim_target(this, vec3(args.first()))),
            group::Ai::PickAnyTarget => Value::Object(self.pick_any_target(this, args, outputs)),
        }))
    }

    pub(crate) fn see_pawn(&mut self, controller: ObjectId, other: ObjectId, check: SightCheck) -> bool {
        let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None) else { return false };
        if self.store.read_or(controller, classes::Controller::Enemy, None) == Some(other) {
            return self.line_of_sight_to(controller, other, SightCheck::Full);
        }
        let flag = self.store.read_or(controller, classes::Controller::bLOSflag, false);
        self.store.set(controller, classes::Controller::bLOSflag, Value::Bool(!flag));
        let offset = self.store.vector(other, classes::Actor::Location) - self.store.vector(pawn, classes::Actor::Location);
        let distance_squared = offset.dot(offset);
        let reach = (self.store.read_or(other, classes::Pawn::Visibility, 0u8) as f32 * VISIBILITY_SCALE).min(1.0) * self.store.read_or(pawn, classes::Pawn::SightRadius, 0.0);
        let reach_squared = reach * reach;
        if distance_squared > reach_squared {
            return false;
        }
        if check == SightCheck::Periodic {
            if reach_squared * 0.25 < distance_squared && self.rng.frand() < 0.5 {
                return false;
            }
            if self.region_zone(pawn) != self.region_zone(other) && self.rng.frand() * distance_squared > reach_squared * OTHER_ZONE_SIGHT {
                return false;
            }
        }
        let facing = offset.safe_normal().dot(self.store.rotator_of(controller, classes::Actor::Rotation).vector());
        self.store.set(controller, classes::Controller::Stimulus, Value::Float(facing));
        if facing < self.store.read_or(pawn, classes::Pawn::PeripheralVision, 0.0) {
            return false;
        }
        if check == SightCheck::Periodic && self.rng.frand() * distance_squared > reach_squared * 0.01 {
            let flat = Vector::new(offset.x, offset.y, offset.z * 2.0);
            if flat.safe_normal().dot(self.store.rotator_of(controller, classes::Actor::Rotation).vector()) < self.store.read_or(pawn, classes::Pawn::PeripheralVision, 0.0) {
                return false;
            }
            let rise = offset[2].abs();
            if self.rng.frand() < rise * rise / distance_squared {
                return false;
            }
        }
        self.store.set(controller, classes::Controller::Stimulus, Value::Float(1.0));
        self.line_of_sight_to(controller, other, check)
    }

    fn pick_any_target(&mut self, controller: ObjectId, args: &mut [Value], mut outputs: NativeOutputs<'_>) -> Option<ObjectId> {
        let pair = outputs.pair();
        let (fire_dir, start) = (vec3(args.get(2)), vec3(args.get(3)));
        let mut best = None;
        let targets: Vec<ObjectId> = self.actors().filter(|&actor| !self.store.is_deleted(actor) && self.store.read_or(actor, classes::Actor::bProjTarget, false) && !self.store.is_a(actor, Kind::Pawn)).collect();
        for target in targets {
            let offset = self.store.vector(target, classes::Actor::Location) - start;
            let along = fire_dir.dot(offset);
            let distance_squared = offset.dot(offset);
            if along <= 0.0 || distance_squared >= PICK_TARGET_REACH_SQUARED {
                continue;
            }
            let distance = distance_squared.sqrt();
            let aim = along / distance;
            if aim > float_arg(args, 0) && self.line_of_sight_to(controller, target, SightCheck::Full) {
                set_out(args, 0, Value::Float(aim));
                outputs.publish(self, 0, Value::Float(aim));
                pair.set_distance(args, distance);
                outputs.publish(self, 1, Value::Float(distance));
                best = Some(target);
            }
        }
        best
    }

    fn assisted_aim_target(&mut self, weapon: ObjectId, start: Vector) -> Option<ObjectId> {
        use std::ops::Bound::{Excluded, Unbounded};
        let level = self.level?;
        if self.net_mode() != Some(ENetMode::Standalone) {
            return None;
        }
        let auto_aim = self.store.read_or(level, classes::LevelInfo::Game, None).map_or(1.0, |game| self.store.read_or(game, classes::GameInfo::AutoAim, 0.0));
        let assist = 1.0 - auto_aim;
        let (yaw_limit, pitch_limit) = (assist / AIM_YAW_DIVISOR, assist / AIM_PITCH_DIVISOR);
        let instigator = self.store.read_or(weapon, classes::Actor::Instigator, None)?;
        let view = match self.store.read_or(instigator, classes::Pawn::Controller, None) {
            Some(controller) => self.store.rotator_of(controller, classes::Actor::Rotation),
            None => self.store.rotator_of(instigator, classes::Actor::Rotation),
        };
        let mut from = Unbounded;
        while let Some((pawn, location)) = self.store.actor_ids.range((from, Unbounded)).find_map(|&pawn| {
            let eligible = self.store.is_a(pawn, Kind::Pawn) && !self.store.is_deleted(pawn)
                && self.render_age(pawn) < AIM_RENDERED_SECONDS && self.store.read_or(pawn, classes::Pawn::Health, 0) > 0;
            if !eligible {
                return None;
            }
            let location = self.store.vector(pawn, classes::Actor::Location);
            let offset = location - start;
            let target = offset.rotation();
            let to = offset.safe_normal();
            let yaw_off = to.dot(Rotator::new(target.pitch, view.yaw, 0).vector()).clamp(-1.0, 1.0).acos();
            let pitch_off = to.dot(Rotator::new(view.pitch, target.yaw, 0).vector()).clamp(-1.0, 1.0).acos();
            (yaw_off < self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0) * yaw_limit
                && pitch_off < self.store.read_or(pawn, classes::Actor::CollisionHeight, 0.0) * pitch_limit).then_some((pawn, location))
        }) {
            if !self.any_hit(start, location, Vector::ZERO, Some(weapon), trace::WORLD) {
                return Some(pawn);
            }
            from = Excluded(pawn);
        }
        None
    }

    pub(crate) fn pick_wall_adjust(&mut self, pawn: ObjectId, hit_normal: Vector) -> Result<bool, Error> {
        const JUMP_HEIGHT: f32 = 96.0;
        let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) else { return Ok(false) };
        let physics = self.store.physics_of(pawn);
        match physics {
            Some(EPhysics::Falling) => return Ok(false),
            Some(EPhysics::Swimming | EPhysics::Flying) => {
                let Some(adjust) = self.pick_3d_wall_adjust(controller, pawn) else { return Ok(false) };
                self.set_adjust_location(controller, adjust);
                return Ok(true);
            }
            _ => {}
        }
        let location = self.store.vector(pawn, classes::Actor::Location);
        let (radius, height) = self.store.collision_size(pawn);
        let view = location + Vector::new(0.0, 0.0, self.store.read_or(pawn, classes::Pawn::BaseEyeHeight, 0.0));
        let destination = self.store.vector(controller, classes::Controller::Destination);
        let to = destination - location;
        let flat = Vector::new(to.x, to.y, 0.0);
        if to[2] < height && flat.dot(flat) - radius * radius < 0.0 {
            return Ok(false);
        }
        let distance = flat.size();
        if distance == 0.0 {
            return Ok(false);
        }
        let ahead = flat * (1.0 / distance);
        let goal = self.store.read_or(controller, classes::Controller::MoveTarget, None).and_then(|t| self.level_geometry(t));
        let blocked = |vm: &mut Self, from: Vector, to: Vector, extent: Vector| vm.any_hit(from, to, extent, Some(pawn), trace::WORLD);
        let blocker = |vm: &mut Self, from: Vector| vm.first_hit(from, destination, Vector::ZERO, Some(pawn), trace::WORLD).and_then(|(actor, _)| actor.or(vm.level));
        let mut step = radius * WALL_STEP_FACTOR + WALL_STEP_BASE;
        if blocker(self, view) != goal {
            step += radius;
        }
        let mut side = Vector::new(ahead.y, -ahead.x, 0.0);
        let mut check = side * (WALL_CHECK_SIDE * radius);
        let one_side = blocker(self, view + check) != goal;
        if one_side {
            side *= -1.0;
            check *= -1.0;
            if blocker(self, view + check) != goal {
                return Ok(false);
            }
        }
        let out = ahead * WALL_OUT;
        let extent = Vector::new(radius, radius, height);
        if physics == Some(EPhysics::Walking) && self.store.read_or(pawn, classes::Pawn::bCanJump, false) {
            let rise = self.first_hit(location, location + Vector::new(0.0, 0.0, JUMP_HEIGHT), extent, Some(pawn), trace::WORLD).map_or(1.0, |(_, hit)| hit.time);
            let top = location + Vector::new(0.0, 0.0, JUMP_HEIGHT * rise);
            if rise > 0.5 && !blocked(self, top, top + out, extent) {
                let away = Vector::new(-hit_normal.x, -hit_normal.y, 0.0);
                let mut velocity = away * self.store.read_or(pawn, classes::Pawn::GroundSpeed, 0.0);
                velocity[2] = self.store.read_or(pawn, classes::Pawn::JumpZ, 0.0);
                self.store.set_vector(pawn, classes::Actor::Velocity, velocity);
                self.store.set_vector(pawn, classes::Actor::Acceleration, away * self.store.read_or(pawn, classes::Pawn::AccelRate, 0.0));
                self.store.set(pawn, classes::Pawn::bNoJumpAdjust, Value::Bool(true));
                self.set_physics(pawn, EPhysics::Falling, None)?;
                return Ok(true);
            }
        }
        let clear = |vm: &mut Self, aside: Vector| !blocked(vm, location, location + aside, extent) && !blocked(vm, location + aside, location + aside + out, extent);
        side *= step;
        if !clear(self, side) {
            if one_side || blocked(self, view - check, destination, Vector::ZERO) {
                return Ok(false);
            }
            side *= -1.0;
            if !clear(self, side) {
                return Ok(false);
            }
        }
        self.set_adjust_location(controller, location + side);
        Ok(true)
    }

    fn pick_3d_wall_adjust(&mut self, controller: ObjectId, pawn: ObjectId) -> Option<Vector> {
        let location = self.store.vector(pawn, classes::Actor::Location);
        let (radius, height) = self.store.collision_size(pawn);
        let view = location + Vector::new(0.0, 0.0, self.store.read_or(pawn, classes::Pawn::BaseEyeHeight, 0.0));
        let destination = self.store.vector(controller, classes::Controller::Destination);
        let to = destination - location;
        let flat = Vector::new(to.x, to.y, 0.0);
        let extent = Vector::new(radius, radius, height);
        let goal = self.store.read_or(controller, classes::Controller::MoveTarget, None).and_then(|t| self.level_geometry(t));
        let blocked = |vm: &mut Self, from: Vector, to: Vector, extent: Vector| vm.any_hit(from, to, extent, Some(pawn), trace::WORLD);
        let blocker = |vm: &mut Self, from: Vector| vm.first_hit(from, destination, Vector::ZERO, Some(pawn), trace::WORLD).and_then(|(actor, _)| actor.or(vm.level));
        let clear = |vm: &mut Self, step: Vector, probe: Vector| !blocked(vm, location, location + step, extent) && !blocked(vm, location + step, location + step + probe, extent);
        let up = Vector::new(0.0, 0.0, height);
        let mut tried_down = None;
        if to.z < height {
            let flat_squared = flat.dot(flat);
            if flat_squared - radius * radius < 0.0 {
                return None;
            }
            if flat_squared < 4.0 * height * height {
                let down = location.z < destination.z;
                tried_down = Some(down);
                let vertical = if down { -up } else { up };
                if clear(self, vertical, flat.safe_normal() * radius) {
                    return Some(location + vertical);
                }
            }
        }
        let distance = flat.size();
        if distance == 0.0 {
            return None;
        }
        let ahead = flat * (1.0 / distance);
        if to.z > 0.0 && blocker(self, view) != goal && !blocked(self, location, location + up * 2.0, extent) {
            return Some(location + up);
        }
        let mut side = Vector::new(ahead.y, -ahead.x, 0.0);
        let mut check = side * (WALL_CHECK_SIDE * radius);
        let one_side = blocker(self, view + check) != goal;
        if one_side {
            side *= -1.0;
            check *= -1.0;
            if blocker(self, view + check) != goal {
                return None;
            }
        }
        let out = ahead * WALL_OUT;
        side *= radius * WALL_STEP_FACTOR + WALL_STEP_BASE;
        if clear(self, side, out) {
            return Some(location + side);
        }
        if !one_side {
            if blocked(self, view - check, destination, Vector::ZERO) {
                return None;
            }
            if clear(self, -side, out) {
                return Some(location - side);
            }
        }
        [(false, up), (true, -up)]
            .into_iter()
            .find(|&(down, vertical)| tried_down != Some(down) && clear(self, vertical, out))
            .map(|(_, vertical)| location + vertical)
    }

    fn set_adjust_location(&mut self, controller: ObjectId, location: Vector) {
        if self.store.is_a(controller, Kind::AIController) {
            self.store.set_vector(controller, classes::Controller::AdjustLoc, location);
            self.store.set(controller, classes::Controller::bAdjusting, Value::Bool(true));
        }
    }

    fn find_path_toward_nearest(&mut self, controller: ObjectId, class: Option<crate::ClassId>) -> Result<Option<ObjectId>, Error> {
        let (Some(class), Some(_)) = (class, self.store.read_or(controller, classes::Controller::Pawn, None)) else {
            self.diagnostics.log.push(format!("Warning: No goal for FindPathTowardNearest by {}", self.store.object(controller).path));
            return Ok(None);
        };
        self.clear_paths();
        let mut goal = None;
        let mut next = self.level.and_then(|level| self.store.read_or(level, classes::LevelInfo::NavigationPointList, None));
        let mut seen = 0;
        while let Some(node) = next {
            if self.store.object(node).class == Some(class) {
                self.store.set(node, classes::NavigationPoint::bEndPoint, Value::Bool(true));
                goal = Some(node);
            }
            seen += 1;
            next = self.store.read_or(node, classes::NavigationPoint::nextNavigationPoint, None).filter(|_| seen < MAX_NAVIGATION_POINTS);
        }
        let Some(goal) = goal else { return Ok(None) };
        self.find_path(controller, Some(goal), Vector::ZERO, crate::nav::PathReset::Keep)
    }

    pub(crate) fn move_smooth(&mut self, actor: ObjectId, delta: Vector) -> Result<bool, Error> {
        let first = self.move_actor_outcome(actor, delta, Bases::Block)?;
        let hit = first.hit;
        if hit.time < 1.0 {
            let grav_dir = gravity_direction(self.gravity_of(actor));
            let desired_dir = delta.safe_normal();
            let up_down = grav_dir.dot(desired_dir);
            if hit.normal[2].abs() >= SLIDE_NORMAL_Z || up_down >= SLIDE_UP || up_down <= SLIDE_DOWN {
                let mut slide = (delta - (hit.normal * delta.dot(hit.normal))) * (1.0 - hit.time);
                if delta.dot(slide) >= 0.0 {
                    let second = self.move_actor(actor, slide, Bases::Block)?;
                    if second.time < 1.0 {
                        self.smooth_hit_wall(actor, second.normal, second.actor)?;
                        slide = two_wall_adjust(desired_dir, slide, second.normal, hit.normal, second.time);
                        self.move_actor(actor, slide, Bases::Block)?;
                    }
                }
            } else {
                self.step_up(actor, grav_dir, desired_dir, delta * (1.0 - hit.time), hit, 0)?;
            }
        }
        Ok(first.moved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotator_vector_axes() {
        let forward = Rotator::ZERO.vector();
        assert!((forward.x - 1.0).abs() < 1e-5);
        let left = Rotator::new(0, 16384, 0).vector();
        assert!((left.y - 1.0).abs() < 1e-5);
        let up = Rotator::new(16384, 0, 0).vector();
        assert!((up.z - 1.0).abs() < 1e-5);
    }

    #[test]
    fn cross_of_axes() {
        assert_eq!(Vector::new(1.0, 0.0, 0.0).cross(Vector::new(0.0, 1.0, 0.0)), Vector::new(0.0, 0.0, 1.0));
    }
}
