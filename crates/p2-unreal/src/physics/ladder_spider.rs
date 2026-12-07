use p2_math::Vector;
use crate::enums::EPhysics;
use crate::physics::pawn::clamp_size;
use crate::physics::{Bases, MAX_ITERATIONS, MAX_STEP_HEIGHT, MAX_SUBSTEP, MoveHit, STEP_AGAIN_SQUARED, Sweep, SweepAgainst, gravity_direction, nearly_zero, turned_velocity, two_wall_adjust};
use crate::{Error, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const SPIDER_FLOOR_CHECK: f32 = MAX_STEP_HEIGHT + 2.0;
const SPIDER_FOOT_CHECK: f32 = 20.0;
const SPIDER_MIN_FLOOR_DIST: f32 = 4.1;
const SPIDER_MAX_FLOOR_DIST: f32 = 4.6;
const SPIDER_LOST_FLOOR: f32 = 8.0;
const SPIDER_WALL_DOT: f32 = 0.1;
const MIN_FALL_TIME: f32 = 0.005;
const FLOOR_DIRECTIONS: [Vector; 6] =
    [Vector::new(0.0, 0.0, 1.0), Vector::new(0.0, 1.0, 0.0), Vector::new(0.0, -1.0, 0.0), Vector::new(1.0, 0.0, 0.0), Vector::new(-1.0, 0.0, 0.0), Vector::new(0.0, 0.0, -1.0)];

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn phys_ladder(&mut self, pawn: ObjectId, delta: f32, iterations: u32) -> Result<(), Error> {
        let iterations = iterations + 1;
        self.store.set_vector(pawn, classes::Actor::Velocity, Vector::ZERO);
        let acceleration = self.store.vector(pawn, classes::Actor::Acceleration);
        if let Some(ladder) = self.store.read_or(pawn, classes::Pawn::OnLadder, None)
            && self.store.read_or(pawn, classes::Pawn::Controller, None).is_some()
            && acceleration != Vector::ZERO
            && self.climb_ladder(pawn, ladder, acceleration, delta, iterations)?
        {
            return Ok(());
        }
        if self.store.read_or(pawn, classes::Pawn::Controller, None).is_none() && !self.store.is_deleted(pawn) {
            self.set_physics(pawn, EPhysics::Falling, None)?;
        }
        Ok(())
    }

    fn climb_ladder(&mut self, pawn: ObjectId, ladder: ObjectId, acceleration: Vector, delta: f32, iterations: u32) -> Result<bool, Error> {
        let look = self.store.vector(ladder, classes::LadderVolume::LookDir);
        let climb = self.store.vector(ladder, classes::LadderVolume::ClimbDir);
        let physical = !self.store.read_or(ladder, classes::LadderVolume::bNoPhysicalLadder, false);
        let climb_up = acceleration.dot(climb + look) > 0.0;
        let ground_speed = self.store.read_or(pawn, classes::Pawn::GroundSpeed, 0.0);
        let mut remaining = delta;
        if physical && climb_up {
            self.store.set_vector(pawn, classes::Actor::Velocity, look * ground_speed);
            let hit = self.move_actor(pawn, look * (remaining * ground_speed), Bases::Block)?;
            remaining *= 1.0 - hit.time;
            if self.store.is_deleted(pawn) {
                return Ok(true);
            }
            if self.store.read_or(pawn, classes::Pawn::OnLadder, None).is_none() {
                self.off_ladder(pawn)?;
                self.start_new_physics(pawn, remaining, iterations)?;
                return Ok(true);
            }
            if remaining == 0.0 {
                return Ok(true);
            }
        }
        let mut velocity = climb * self.store.read_or(pawn, classes::Pawn::LadderSpeed, 0.0);
        if !climb_up {
            velocity *= -1.0;
        }
        self.store.set_vector(pawn, classes::Actor::Velocity, velocity);
        let move_dir = velocity * remaining;
        let hit = self.move_actor(pawn, move_dir, Bases::Block)?;
        remaining *= 1.0 - hit.time;
        if self.store.is_deleted(pawn) {
            return Ok(true);
        }
        if self.store.read_or(pawn, classes::Pawn::OnLadder, None).is_none() {
            if move_dir.dot(self.gravity_of(pawn)) > 0.0 {
                self.set_physics(pawn, EPhysics::Falling, None)?;
                return Ok(true);
            }
            let (radius, height) = self.store.collision_size(pawn);
            let out = move_dir.safe_normal() * (1.1 * height);
            self.move_actor(pawn, out, Bases::Block)?;
            self.move_actor(pawn, look * (0.5 * radius), Bases::Block)?;
            self.move_actor(pawn, (out + move_dir) * (-1.0), Bases::Block)?;
            self.move_actor(pawn, look * (3.0 - 0.5 * radius), Bases::Block)?;
            if self.store.is_deleted(pawn) {
                return Ok(true);
            }
            self.store.set_vector(pawn, classes::Actor::Velocity, Vector::ZERO);
            self.off_ladder(pawn)?;
            self.start_new_physics(pawn, remaining, iterations)?;
            return Ok(true);
        }
        let world = hit.actor.is_some_and(|a| Some(a) == self.level || self.store.read_or(a, classes::Actor::bWorldGeometry, false));
        if hit.time < 1.0 && world {
            let old_location = self.store.vector(pawn, classes::Actor::Location);
            let mut step = look * (ground_speed * remaining);
            if !climb_up {
                step *= -1.0;
            }
            let ground = self.move_actor(pawn, step, Bases::Block)?;
            if ground.time < 1.0 {
                self.step_up(pawn, gravity_direction(self.gravity_of(pawn)), step.safe_normal(), step, ground, 0)?;
                if self.store.read_or(pawn, classes::Pawn::OnLadder, None).is_some() && self.store.physics_of(pawn) != Some(EPhysics::Ladder) {
                    self.set_physics(pawn, EPhysics::Ladder, None)?;
                }
            }
            let moved = self.store.vector(pawn, classes::Actor::Location) - old_location;
            self.store.set_vector(pawn, classes::Actor::Velocity, moved * (1.0 / remaining));
        } else if physical && !climb_up {
            let down = self.move_actor(pawn, climb * (-MAX_STEP_HEIGHT), Bases::Block)?;
            let distance = down.time * MAX_STEP_HEIGHT;
            if down.time == 1.0 {
                self.move_actor(pawn, look * (delta * ground_speed), Bases::Block)?;
            }
            self.move_actor(pawn, climb * distance, Bases::Block)?;
            if !self.store.is_deleted(pawn) && self.store.read_or(pawn, classes::Pawn::OnLadder, None).is_none() {
                self.off_ladder(pawn)?;
            }
        }
        Ok(false)
    }

    fn off_ladder(&mut self, pawn: ObjectId) -> Result<(), Error> {
        let water = self.store.read_or(pawn, classes::Actor::PhysicsVolume, None).is_some_and(|v| self.store.read_or(v, classes::PhysicsVolume::bWaterVolume, false));
        self.set_physics(pawn, if water { EPhysics::Swimming } else { EPhysics::Walking }, None)
    }

    pub(crate) fn phys_spider(&mut self, pawn: ObjectId, delta: f32, mut iterations: u32) -> Result<(), Error> {
        if self.store.read_or(pawn, classes::Pawn::Controller, None).is_none() {
            return Ok(());
        }
        if nearly_zero(self.store.vector(pawn, classes::Pawn::Floor)) && !self.find_new_floor(pawn, delta, iterations)? {
            return Ok(());
        }
        let friction = self.volume(pawn).ground_friction;
        let mut velocity = self.store.vector(pawn, classes::Actor::Velocity);
        let mut acceleration = self.store.vector(pawn, classes::Actor::Acceleration);
        if acceleration == Vector::ZERO {
            let old = velocity;
            velocity = velocity - (velocity * (2.0 * delta * friction));
            if old.dot(velocity) < 0.0 {
                velocity = acceleration;
            }
        } else {
            let accel_dir = acceleration.safe_normal();
            let accel_rate = self.store.read_or(pawn, classes::Pawn::AccelRate, 0.0);
            if acceleration.dot(acceleration) > accel_rate * accel_rate {
                acceleration = accel_dir * accel_rate;
                self.store.set_vector(pawn, classes::Actor::Acceleration, acceleration);
            }
            velocity = turned_velocity(velocity, accel_dir, delta, friction);
        }
        velocity += acceleration * delta;
        let floor = self.store.vector(pawn, classes::Pawn::Floor);
        velocity = velocity - (floor * floor.dot(velocity));
        let max_speed = self.store.read_or(pawn, classes::Pawn::GroundSpeed, 0.0) * self.store.read_or(pawn, classes::Pawn::DesiredSpeed, 0.0);
        velocity = clamp_size(velocity, max_speed);
        self.store.set_vector(pawn, classes::Actor::Velocity, velocity);
        iterations += 1;
        let desired_move = velocity;
        let old_location = self.store.vector(pawn, classes::Actor::Location);
        self.store.set(pawn, classes::Actor::bJustTeleported, Value::Bool(false));
        let (radius, height) = self.store.collision_size(pawn);
        let max_step_squared = (radius * radius).min(MAX_STEP_HEIGHT * MAX_STEP_HEIGHT);
        let mut remaining = delta;
        while remaining > 0.0 && iterations < MAX_ITERATIONS {
            iterations += 1;
            let whole = remaining <= MAX_SUBSTEP
                || (!self.is_human_controlled(pawn) && desired_move.dot(desired_move) * remaining * remaining <= max_step_squared);
            let tick = if whole { remaining } else { MAX_SUBSTEP.min(remaining * 0.5) };
            remaining -= tick;
            let step = desired_move * tick;
            let drop = if nearly_zero(step) {
                remaining = 0.0;
                let (floor, location) = (self.store.vector(pawn, classes::Pawn::Floor), self.store.vector(pawn, classes::Actor::Location));
                let foot = location - (floor * height);
                let hit = self.first_hit(foot, foot - (floor * SPIDER_FOOT_CHECK), Vector::ZERO, Some(pawn), crate::world::trace::WORLD);
                let (distance, actor) = hit.map_or((SPIDER_FOOT_CHECK, None), |(actor, h)| (h.time * SPIDER_FOOT_CHECK, actor));
                self.store.read_or(pawn, classes::Actor::Base, None) != actor || !(SPIDER_MIN_FLOOR_DIST..=SPIDER_MAX_FLOOR_DIST).contains(&distance)
            } else {
                let step_start = self.store.vector(pawn, classes::Actor::Location);
                let hit = self.move_actor(pawn, step, Bases::Block)?;
                if hit.time < 1.0 {
                    self.spider_step_up(pawn, step.safe_normal(), step * (1.0 - hit.time), hit, 0)?;
                }
                if self.store.is_deleted(pawn) {
                    return Ok(());
                }
                if self.store.physics_of(pawn) == Some(EPhysics::Swimming) {
                    return self.start_swimming(pawn, step_start, self.store.vector(pawn, classes::Actor::Velocity), tick, remaining, iterations);
                }
                true
            };
            if !drop {
                continue;
            }
            let (floor, location) = (self.store.vector(pawn, classes::Pawn::Floor), self.store.vector(pawn, classes::Actor::Location));
            let below = self.sweep(pawn, Sweep { start: location, delta: floor * (-SPIDER_FLOOR_CHECK), radius, height }, SweepAgainst::WORLD_AND_ACTORS, None);
            if below.time < 1.0 {
                self.store.set_vector(pawn, classes::Pawn::Floor, below.normal);
                let landed = self.move_actor(pawn, below.normal * (-SPIDER_FLOOR_CHECK), Bases::Block)?;
                if landed.actor != self.store.read_or(pawn, classes::Actor::Base, None) {
                    self.set_base(pawn, landed.actor, landed.normal)?;
                }
            } else {
                self.move_actor(pawn, floor * (-SPIDER_LOST_FLOOR), Bases::Block)?;
                if !self.find_new_floor(pawn, delta, iterations)? {
                    return Ok(());
                }
            }
            if self.store.is_deleted(pawn) {
                return Ok(());
            }
        }
        if !self.store.read_or(pawn, classes::Actor::bJustTeleported, false) {
            let moved = self.store.vector(pawn, classes::Actor::Location) - old_location;
            self.store.set_vector(pawn, classes::Actor::Velocity, moved * (1.0 / delta));
        }
        Ok(())
    }

    fn find_new_floor(&mut self, pawn: ObjectId, delta: f32, iterations: u32) -> Result<bool, Error> {
        let location = self.store.vector(pawn, classes::Actor::Location);
        let (radius, height) = self.store.collision_size(pawn);
        for direction in FLOOR_DIRECTIONS {
            if let Some((floor, hit)) = self.first_hit(location, location - (direction * MAX_STEP_HEIGHT), [radius, radius, height].into(), None, crate::world::trace::WORLD) {
                self.set_base(pawn, floor, hit.normal)?;
                return Ok(true);
            }
        }
        self.event(pawn, crate::states::Event::Falling, Vec::new())?;
        if self.store.is_deleted(pawn) {
            return Ok(false);
        }
        if self.store.physics_of(pawn) == Some(EPhysics::Spider) {
            self.set_physics(pawn, EPhysics::Falling, None)?;
        }
        if self.store.physics_of(pawn) == Some(EPhysics::Falling) && delta > MIN_FALL_TIME {
            self.phys_falling(pawn, delta, iterations)?;
        }
        Ok(false)
    }

    fn spider_step_up(&mut self, pawn: ObjectId, desired_dir: Vector, delta: Vector, mut hit: MoveHit, depth: u32) -> Result<(), Error> {
        let mut floor = self.store.vector(pawn, classes::Pawn::Floor);
        if floor.dot(hit.normal) < SPIDER_WALL_DOT {
            self.move_actor(pawn, floor * MAX_STEP_HEIGHT, Bases::Block)?;
            hit = self.move_actor(pawn, delta, Bases::Block)?;
        } else {
            floor = hit.normal;
            self.store.set_vector(pawn, classes::Pawn::Floor, floor);
            hit = self.move_actor(pawn, delta + [0.0, 0.0, delta.size() * hit.normal[2]].into(), Bases::Block)?;
        }
        if hit.time < 1.0 {
            if floor.dot(hit.normal) < SPIDER_WALL_DOT && hit.time * delta.dot(delta) > STEP_AGAIN_SQUARED && depth < 4 {
                let landed = self.move_actor(pawn, floor * (-MAX_STEP_HEIGHT), Bases::Block)?;
                return self.spider_step_up(pawn, desired_dir, delta * (1.0 - landed.time), landed, depth + 1);
            }
            let old_floor = floor;
            floor = hit.normal;
            self.store.set_vector(pawn, classes::Pawn::Floor, floor);
            let wall = Vector::new(hit.normal[0], hit.normal[1], 0.0).safe_normal();
            let cross_y = floor.cross(old_floor).safe_normal();
            let x = cross_y.cross(old_floor).safe_normal().dot(delta);
            let (y, z) = (cross_y.dot(delta), old_floor.dot(delta));
            let along = ((cross_y.cross(floor) * x) + (cross_y * y)) + (floor * z);
            if along.dot(delta) >= 0.0 {
                let again = self.move_actor(pawn, along, Bases::Block)?;
                if again.time < 1.0 {
                    self.process_hit_wall(pawn, again.normal, again.actor)?;
                    if self.store.physics_of(pawn) == Some(EPhysics::Falling) {
                        return Ok(());
                    }
                    let adjusted = two_wall_adjust(desired_dir, along, again.normal, wall, again.time);
                    self.move_actor(pawn, adjusted, Bases::Block)?;
                }
            }
        }
        self.move_actor(pawn, floor * (-MAX_STEP_HEIGHT), Bases::Block)?;
        Ok(())
    }
}
