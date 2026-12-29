use p2_math::Vector;
use crate::enums::EPhysics;
use crate::find_spot::{Placing, find_spot};
use crate::interp::int;
use crate::world::trace;
use crate::{Encroachment, Error, LoaderRef, ObjectId, Value, Vm, Kind};
use super::{
    AIR_BURST_SPEED, Bases, MAX_ITERATIONS, MIN_AIR_CONTROL, MIN_FLOOR_Z, MIN_LANDING_SECONDS, MIN_LANDING_TIME,
    MoveHit, VolumeProps, horizontal_size, pawn::clamp_size, substep, two_wall_adjust,
};
use crate::classes;

const EDGE_PROBE_HEIGHT: f32 = 0.2;
const EDGE_PROBE_DEPTH: f32 = 8.0;
const EDGE_PROBE_EXTENT: f32 = 0.9;
const EDGE_PROBE_FLAGS: u32 = trace::ALL_COLLIDING & !trace::VOLUMES;
const EDGE_SPOT_EXTENT: f32 = 1.1;
const EDGE_JITTER: f32 = 60.0;

pub(crate) fn fall_velocity(old: Vector, acceleration: Vector, tick: f32, lift: f32, fluid_friction: f32) -> Vector {
    (acceleration * ((1.0 - lift) * 0.5 * tick)) + (old * (1.0 - fluid_friction * tick))
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn begin_fall_step(&mut self, actor: ObjectId) -> (Vector, Vector) {
        let old_location = self.store.vector(actor, classes::Actor::Location);
        self.store.set(actor, classes::Actor::bJustTeleported, Value::Bool(false));
        (old_location, self.store.vector(actor, classes::Actor::Velocity))
    }

    pub(crate) fn fall_step_move(&mut self, actor: ObjectId, velocity: Vector, adjusted: Vector) -> Result<Option<MoveHit>, Error> {
        self.store.set_vector(actor, classes::Actor::Velocity, velocity);
        let hit = self.move_actor(actor, adjusted, Bases::Block)?;
        Ok((!self.store.is_deleted(actor)).then_some(hit))
    }

    pub(super) fn phys_falling(&mut self, pawn: ObjectId, delta: f32, mut iterations: u32) -> Result<(), Error> {
        let mut real_acceleration = self.store.vector(pawn, classes::Actor::Acceleration);
        let accel_rate = self.store.read_or(pawn, classes::Pawn::AccelRate, 0.0);
        let (mut acceleration, bound_speed) = self.air_acceleration(pawn, real_acceleration, accel_rate, delta);
        let constant = self.store.vector(pawn, classes::Pawn::ConstantAcceleration);
        let ai = self.store.read_or(pawn, classes::Pawn::Controller, None).is_some_and(|c| self.store.is_a(c, Kind::AIController));
        let mass = self.store.read_or(pawn, classes::Actor::Mass, 0.0);
        let mut remaining = delta;
        while remaining > 0.0 && iterations < MAX_ITERATIONS {
            iterations += 1;
            let tick = substep(remaining);
            remaining -= tick;
            let (old_location, mut old_velocity) = self.begin_fall_step(pawn);
            let VolumeProps { gravity, zone_velocity, .. } = self.volume(pawn);
            let total = (acceleration + gravity) + constant;
            let (buoyancy, fluid_friction) = self.volume_buoyancy(pawn);
            let mut velocity = fall_velocity(old_velocity, total, tick, if buoyancy == 0.0 { 0.0 } else { buoyancy / mass }, fluid_friction);
            if bound_speed != 0.0 && horizontal_size(velocity) > bound_speed {
                let flat = Vector::new(velocity[0], velocity[1], 0.0).safe_normal() * bound_speed;
                velocity = [flat[0], flat[1], velocity[2]].into();
            }
            let adjusted = (velocity + zone_velocity) * tick;
            let Some(hit) = self.fall_step_move(pawn, velocity, adjusted)? else { return Ok(()) };
            if self.store.physics_of(pawn) == Some(EPhysics::Swimming) {
                return self.start_swimming(pawn, old_location, old_velocity, tick, (1.0 - hit.time) * tick + remaining, iterations);
            }
            if hit.time < 1.0 {
                if hit.normal[2] >= MIN_FLOOR_Z {
                    let left = (1.0 - hit.time) * tick + remaining;
                    if !self.store.read_or(pawn, classes::Actor::bJustTeleported, false) && hit.time > MIN_LANDING_TIME && hit.time * tick > MIN_LANDING_SECONDS {
                        let moved = self.store.vector(pawn, classes::Actor::Location) - old_location;
                        self.store.set_vector(pawn, classes::Actor::Velocity, moved * (1.0 / (hit.time * tick)));
                    }
                    return self.process_landed(pawn, hit.normal, hit.actor, left, iterations);
                }
                if real_acceleration == Vector::ZERO && ai {
                    acceleration = Vector::new(velocity[0], velocity[1], 0.0).safe_normal() * accel_rate;
                    real_acceleration = acceleration;
                    self.store.set_vector(pawn, classes::Actor::Acceleration, acceleration);
                } else {
                    self.process_hit_wall(pawn, hit.normal, hit.actor)?;
                }
                let mut slide = (adjusted - (hit.normal * adjusted.dot(hit.normal))) * (1.0 - hit.time);
                if slide.dot(adjusted) >= 0.0 {
                    let again = self.move_actor(pawn, slide, Bases::Block)?;
                    if again.time < 1.0 {
                        if again.normal[2] >= MIN_FLOOR_Z {
                            return self.process_landed(pawn, again.normal, again.actor, 0.0, iterations);
                        }
                        self.process_hit_wall(pawn, again.normal, again.actor)?;
                        slide = two_wall_adjust(adjusted.safe_normal(), slide, again.normal, hit.normal, again.time);
                        let ditch = hit.normal[2] > 0.0 && again.normal[2] > 0.0 && slide[2] == 0.0 && again.normal.dot(hit.normal) < 0.0;
                        let last = self.move_actor(pawn, slide, Bases::Block)?;
                        if ditch || last.normal[2] >= MIN_FLOOR_Z {
                            return self.process_landed(pawn, last.normal, last.actor, 0.0, iterations);
                        }
                    }
                }
                let moved = (self.store.vector(pawn, classes::Actor::Location) - old_location) * (1.0 / tick);
                old_velocity = [moved[0], moved[1], old_velocity[2]].into();
            }
            if !self.store.read_or(pawn, classes::Actor::bJustTeleported, false) {
                let VolumeProps { terminal_velocity: terminal, zone_velocity, .. } = self.volume(pawn);
                let moved = ((self.store.vector(pawn, classes::Actor::Location) - old_location) * (1.0 / tick)) - zone_velocity;
                let velocity = if moved[2] < old_velocity[2] || old_velocity[2] >= 0.0 { (moved * 2.0) - old_velocity } else { moved };
                self.store.set_vector(pawn, classes::Actor::Velocity, clamp_size(velocity, terminal));
            }
        }
        self.store.set_vector(pawn, classes::Actor::Acceleration, real_acceleration);
        Ok(())
    }

    fn air_acceleration(&mut self, pawn: ObjectId, mut acceleration: Vector, accel_rate: f32, delta: f32) -> (Vector, f32) {
        acceleration[2] = 0.0;
        let mut air_control = self.store.read_or(pawn, classes::Pawn::AirControl, 0.0);
        if air_control > MIN_AIR_CONTROL {
            let (radius, height) = self.store.collision_size(pawn);
            let mut test = ((acceleration.safe_normal() * (air_control * accel_rate)) + self.store.vector(pawn, classes::Actor::Velocity)) * delta;
            test[2] = 0.0;
            let at = self.store.vector(pawn, classes::Actor::Location);
            if self.any_hit(at, at + test, [radius, radius, height].into(), Some(pawn), trace::WORLD) {
                air_control = 0.0;
            }
        }
        let speed = horizontal_size(self.store.vector(pawn, classes::Actor::Velocity));
        let mut max_accel = accel_rate * air_control;
        let mut bound_speed = 0.0;
        if speed < AIR_BURST_SPEED && air_control > 0.0 {
            max_accel += (AIR_BURST_SPEED - speed) / delta;
        } else if speed >= self.store.read_or(pawn, classes::Pawn::GroundSpeed, 0.0) {
            if air_control <= MIN_AIR_CONTROL {
                max_accel = 1.0;
            } else {
                bound_speed = speed;
            }
        }
        acceleration = clamp_size(acceleration, max_accel);
        self.store.set_vector(pawn, classes::Actor::Acceleration, acceleration);
        (acceleration, bound_speed)
    }

    fn process_landed(&mut self, pawn: ObjectId, hit_normal: Vector, floor: Option<ObjectId>, left: f32, iterations: u32) -> Result<(), Error> {
        if self.slipped_off_edge(pawn)? {
            return Ok(());
        }
        self.store.set_vector(pawn, classes::Pawn::Floor, hit_normal);
        if self.store.physics_of(pawn) == Some(EPhysics::Falling) {
            let alive = self.store.get(pawn, classes::Pawn::Health).as_ref().map_or(1, int) > 0;
            self.set_physics(pawn, if alive { EPhysics::Walking } else { EPhysics::None }, Some((floor, hit_normal)))?;
        }
        if self.store.physics_of(pawn) == Some(EPhysics::Walking) {
            let direction = self.store.vector(pawn, classes::Actor::Acceleration).safe_normal();
            self.store.set_vector(pawn, classes::Actor::Acceleration, direction);
        }
        let args = [Value::Vector(hit_normal)];
        let handled = match self.store.read_or(pawn, classes::Pawn::Controller, None) {
            Some(controller) => self.event_bool(controller, crate::states::Event::NotifyLanded, args.clone())?,
            None => false,
        };
        if !handled {
            self.event(pawn, crate::states::Event::Landed, args)?;
        }
        // A short remainder skips walking and stasis can freeze the unadjusted contact.
        if left < super::MIN_PHYSICS_TIME
            && iterations < MAX_ITERATIONS
            && !self.store.is_deleted(pawn)
            && self.store.physics_of(pawn) == Some(EPhysics::Walking)
            && self.store.read_or(pawn, classes::Pawn::Controller, None).is_some()
            && floor.is_some()
            && self.store.read_or(pawn, classes::Actor::Base, None) == floor
            && !self.store.read_or(pawn, classes::Actor::bJustTeleported, false)
        {
            let down = super::gravity_direction(self.volume(pawn).gravity) * super::FLOOR_CHECK;
            let (radius, height) = self.store.collision_size(pawn);
            self.settle_on_floor(pawn, Vector::ZERO, down, radius, height)?;
        } else {
            self.start_new_physics(pawn, left, iterations)?;
        }
        if !self.store.is_deleted(pawn) && self.store.read_or(pawn, classes::Pawn::Controller, None).is_none() && self.store.physics_of(pawn) == Some(EPhysics::None) {
            let old = self.store.rotator_of(pawn, classes::Actor::Rotation);
            let tilted = crate::projectile::slope_rotation(hit_normal, old);
            if tilted != old {
                self.turn_actor(pawn, tilted)?;
            }
        }
        Ok(())
    }

    fn slipped_off_edge(&mut self, pawn: ObjectId) -> Result<bool, Error> {
        let location = self.store.vector(pawn, classes::Actor::Location);
        let (radius, height) = self.store.collision_size(pawn);
        let extent = Vector::new(radius, radius, height);
        let below = location - Vector::new(0.0, 0.0, EDGE_PROBE_HEIGHT * height + EDGE_PROBE_DEPTH);
        if self.any_hit(location, below, extent * EDGE_PROBE_EXTENT, Some(pawn), EDGE_PROBE_FLAGS) {
            return Ok(false);
        }
        let mut spot = location;
        if !find_spot(&mut Placing { vm: self, moved: Some(pawn) }, extent * EDGE_SPOT_EXTENT, &mut spot) || spot == location {
            return Ok(false);
        }
        self.far_move_actor(pawn, spot, Encroachment::Checked, crate::actors::FarMove::Detach)?;
        let mut velocity = self.store.vector(pawn, classes::Actor::Velocity);
        for axis in [0, 1] {
            velocity[axis] += self.rng.frand() * EDGE_JITTER - EDGE_JITTER * 0.5;
        }
        self.store.set_vector(pawn, classes::Actor::Velocity, velocity);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pawn_inside_a_trigger_volume_falls_as_fast_as_outside() {
        let (old, tick) = (Vector::new(100.0, 0.0, 550.0), 0.05);
        let outside = fall_velocity(old, Vector::new(0.0, 0.0, -1500.0), tick, 0.0, 0.0);
        assert_eq!(outside, Vector::new(100.0, 0.0, 550.0 - 1500.0 * 0.025));
        let inside = fall_velocity(old, Vector::new(0.0, 0.0, -3000.0), tick, 99.0 * 0.5 / 100.0, 0.3 * 0.5);
        assert!((inside[2] - (550.0 * 0.9925 - 3000.0 * 0.505 * 0.025)).abs() < 1e-3 && (inside[0] - 99.25).abs() < 1e-3, "{inside:?}");
    }
}
