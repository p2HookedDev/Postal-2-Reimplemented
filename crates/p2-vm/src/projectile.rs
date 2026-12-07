use p2_math::{Rotator, Vector};

use crate::enums::{EDrawType, EPhysics};
use crate::physics::{Bases, fall_velocity, MAX_ITERATIONS, MIN_FLOOR_Z, MIN_LANDING_SECONDS, MIN_LANDING_TIME, MoveHit, VolumeProps, nearly_zero, substep, two_wall_adjust};
use crate::world::trace;
use crate::{Encroachment, Error, LoaderRef, ObjectId, Value, Vm, Kind};
use crate::classes;

/// A projectile in a water volume loses this share of its speed per second per unit of `FluidFriction`.
const WATER_DRAG: f32 = 0.2;

/// A floor steeper than this tilts a landed actor that orients on slopes; a flatter one levels it.
const SLOPE_FLOOR_Z: f32 = 0.95;
const LEDGE_PUSHES: i32 = 5;
/// How far below its corners a decoration looks for floor, and how far past its bottom below its centre.
const LEDGE_PROBE: f32 = 8.0;
/// The push off a ledge is twice the landing speed, kept between these.
const LEDGE_SPEED_MIN: f32 = 30.0;
/// The ledge test's centre trace starts this far down the decoration's height.
const LEDGE_START: f32 = 0.8;
/// The corners the ledge test probes, as signs of half the collision radius: c0 (+,+), c1 (-,+), c2 (-,-), c3 (+,-).
const LEDGE_CORNERS: [(f32, f32); 4] = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)];

/// The rotation a landed actor takes on its floor: yaw kept, pitch along the floor, roll across it.
fn slope_rotation(floor: Vector, rotation: Rotator) -> Rotator {
    if floor.z >= SLOPE_FLOOR_Z || nearly_zero(floor) {
        return Rotator { pitch: 0, yaw: rotation.yaw, roll: 0 };
    }
    let facing = Rotator { pitch: 0, yaw: rotation.yaw, roll: rotation.roll }.vector();
    let along = facing - floor * facing.dot(floor);
    Rotator { pitch: along.rotation().pitch, yaw: rotation.yaw, roll: along.cross(floor).rotation().pitch }
}

/// The push off a ledge from which corners found no floor (1 clear, 0 floor), or none when the overhang does not
/// reach both diagonals.
fn ledge_push([c0, c1, c2, c3]: [f32; 4], fall_speed: f32, radius: f32) -> Option<Vector> {
    if c0 + c1 + c2 + c3 <= 1.0 || c0 + c2 == 0.0 || c1 + c3 == 0.0 {
        return None;
    }
    let speed = fall_speed.clamp(LEDGE_SPEED_MIN, LEDGE_SPEED_MIN + radius);
    Some(Vector::new(c0 + c3 - c1 - c2, c0 + c1 - c2 - c3, 0.5) * (2.0 * speed))
}

/// One pass of a projectile's move: the water's drag (`friction` 0 outside water), then the acceleration over the
/// time left.
fn pass_velocity(velocity: Vector, acceleration: Vector, remaining: f32, friction: f32) -> Vector {
    velocity * (1.0 - WATER_DRAG * friction * remaining) + acceleration * remaining
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn actor_physics(&mut self, actor: ObjectId, delta: f32) -> Result<(), Error> {
        match self.store.physics_of(actor) {
            Some(EPhysics::Projectile) if self.karma.limbs.drives(actor) => Ok(()),
            Some(EPhysics::Projectile) => self.phys_projectile(actor, delta),
            Some(EPhysics::Falling) => self.actor_phys_falling(actor, delta, 0),
            Some(EPhysics::Trailer) => self.phys_trailer(actor),
            Some(EPhysics::RootMotion) => {
                self.phys_root_motion(actor);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn phys_trailer(&mut self, actor: ObjectId) -> Result<(), Error> {
        let Some(owner) = self.store.read_or(actor, classes::Actor::Owner, None) else { return Ok(()) };
        if self.store.read_or(actor, classes::Actor::Base, None).is_some() {
            return Ok(());
        }
        let (draw_type, same_rotation) = (self.draw_type_of(actor), self.store.read_or(actor, classes::Actor::bTrailerSameRotation, false));
        let owner_location = self.store.vector(owner, classes::Actor::Location);
        let behind = owner_location - (self.store.rotator_of(owner, classes::Actor::Rotation).vector() * self.store.read_or(actor, classes::Actor::Mass, 0.0));
        if draw_type == Some(EDrawType::Sprite) {
            let to = if self.store.read_or(actor, classes::Actor::bTrailerPrePivot, false) {
                owner_location + self.store.vector(actor, classes::Actor::PrePivot)
            } else if same_rotation {
                behind
            } else {
                owner_location
            };
            return self.place_far_moved(actor, to, Encroachment::Ignored);
        }
        if draw_type == Some(EDrawType::Particle) && same_rotation {
            return self.place_far_moved(actor, behind, Encroachment::Ignored);
        }
        self.place_far_moved(actor, owner_location, Encroachment::Ignored)?;
        let rotation = if same_rotation {
            self.store.rotator_of(owner, classes::Actor::Rotation)
        } else {
            let velocity = self.store.vector(owner, classes::Actor::Velocity);
            if nearly_zero(velocity) { Rotator::new(16384, 0, 0) } else { (velocity * (-1.0)).rotation() }
        };
        self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
        Ok(())
    }

    fn below_kill_z(&mut self, actor: ObjectId) -> Result<bool, Error> {
        let kill_z = self.kill_z(actor).unwrap_or(f32::MIN);
        if self.store.vector(actor, classes::Actor::Location)[2] < kill_z {
            self.event(actor, crate::states::Event::FellOutOfWorld, Vec::new())?;
            return Ok(true);
        }
        Ok(false)
    }

    fn phys_projectile(&mut self, actor: ObjectId, delta: f32) -> Result<(), Error> {
        if self.below_kill_z(actor)? {
            return Ok(());
        }
        if self.out_of_world(actor) {
            self.destroy(actor)?;
            return Ok(());
        }
        let start = self.store.vector(actor, classes::Actor::Location);
        self.store.set(actor, classes::Actor::bJustTeleported, Value::Bool(false));
        let (mut remaining, mut bounces, mut iterations) = (delta, 0, 0);
        while remaining > 0.0 {
            iterations += 1;
            let water = self.store.read_or(actor, classes::Actor::PhysicsVolume, None).filter(|&volume| self.store.object(volume).class.is_some() && self.store.read_or(volume, classes::PhysicsVolume::bWaterVolume, false));
            let friction = water.map_or(0.0, |volume| self.store.read_or(volume, classes::PhysicsVolume::FluidFriction, 0.0));
            let acceleration = self.store.vector(actor, classes::Actor::Acceleration);
            let mut velocity = pass_velocity(self.store.vector(actor, classes::Actor::Velocity), acceleration, remaining, friction);
            let bound = if self.store.is_a(actor, Kind::Projectile) {
                Some(self.store.read_or(actor, classes::Projectile::MaxSpeed, 0.0))
            } else {
                (!nearly_zero(acceleration)).then(|| acceleration.size())
            };
            if let Some(bound) = bound
                && velocity.size() > bound
            {
                velocity = velocity.safe_normal() * bound;
            }
            self.store.set_vector(actor, classes::Actor::Velocity, velocity);
            let tick = remaining;
            remaining = 0.0;
            // Every pass moves by the whole frame's time, a bounce's too, as retail does.
            let hit = self.move_actor(actor, velocity * delta, Bases::Block)?;
            if hit.time < 1.0 && !self.store.is_deleted(actor) && !self.store.read_or(actor, classes::Actor::bJustTeleported, false) {
                self.event(actor, crate::states::Event::HitWall, [Value::Vector(hit.normal), Value::Object(hit.actor)])?;
                if self.store.read_or(actor, classes::Actor::bBounce, false) {
                    if bounces < 2 {
                        remaining = (1.0 - hit.time) * tick;
                    }
                    bounces += 1;
                    if self.store.physics_of(actor) == Some(EPhysics::Falling) {
                        self.actor_phys_falling(actor, remaining, iterations)?;
                        return Ok(());
                    }
                }
            }
            if self.store.is_deleted(actor) || self.store.physics_of(actor) != Some(EPhysics::Projectile) {
                return Ok(());
            }
        }
        if !self.store.read_or(actor, classes::Actor::bBounce, false) && !self.store.read_or(actor, classes::Actor::bJustTeleported, false) && delta > 0.0 {
            let moved = self.store.vector(actor, classes::Actor::Location) - start;
            self.store.set_vector(actor, classes::Actor::Velocity, moved * (1.0 / delta));
        }
        Ok(())
    }

    fn actor_phys_falling(&mut self, actor: ObjectId, delta: f32, mut iterations: u32) -> Result<(), Error> {
        if self.below_kill_z(actor)? {
            return Ok(());
        }
        let mass = self.store.read_or(actor, classes::Actor::Mass, 0.0);
        let mut remaining = delta;
        let mut bounces = 0;
        while remaining > 0.0 && iterations < MAX_ITERATIONS {
            iterations += 1;
            let tick = substep(remaining);
            remaining -= tick;
            let (old_location, mut old_velocity) = self.begin_fall_step(actor);
            let acceleration = self.store.vector(actor, classes::Actor::Acceleration);
            let VolumeProps { gravity, zone_velocity, .. } = self.volume(actor);
            let (buoyancy, fluid_friction) = self.volume_buoyancy(actor);
            let lift = if buoyancy == 0.0 { 0.0 } else { buoyancy / mass };
            let velocity = fall_velocity(old_velocity, (gravity * (1.0 - lift)) + acceleration, tick, 0.0, fluid_friction);
            let adjusted = (velocity + zone_velocity) * tick;
            let Some(hit) = self.fall_step_move(actor, velocity, adjusted)? else { return Ok(()) };
            if hit.time < 1.0 {
                if self.store.read_or(actor, classes::Actor::bBounce, false) {
                    self.event(actor, crate::states::Event::HitWall, [Value::Vector(hit.normal), Value::Object(hit.actor)])?;
                    if self.store.is_deleted(actor) || self.store.physics_of(actor) == Some(EPhysics::None) {
                        return Ok(());
                    }
                    if bounces < 2 {
                        remaining += tick * (1.0 - hit.time);
                    }
                    bounces += 1;
                } else if hit.normal[2] >= MIN_FLOOR_Z {
                    if !self.store.read_or(actor, classes::Actor::bJustTeleported, false) && hit.time > MIN_LANDING_TIME && hit.time * tick > MIN_LANDING_SECONDS {
                        let moved = self.store.vector(actor, classes::Actor::Location) - old_location;
                        self.store.set_vector(actor, classes::Actor::Velocity, moved * (1.0 / (tick * hit.time)));
                    }
                    return self.actor_landed(actor, hit);
                } else {
                    self.actor_hit_wall(actor, hit)?;
                    let old_normal = hit.normal;
                    let mut slide = (adjusted - (hit.normal * adjusted.dot(hit.normal))) * (1.0 - hit.time);
                    if slide.dot(adjusted) >= 0.0 {
                        if slide[2] > 0.0 {
                            slide *= 0.5;
                        }
                        let second = self.move_actor(actor, slide, Bases::Block)?;
                        if second.time < 1.0 {
                            if second.normal[2] >= MIN_FLOOR_Z {
                                return self.actor_landed(actor, second);
                            }
                            self.actor_hit_wall(actor, second)?;
                            let desired = adjusted.safe_normal();
                            let along = two_wall_adjust(desired, slide, second.normal, old_normal, second.time);
                            let ditch = old_normal[2] > 0.0 && second.normal[2] > 0.0 && along[2] == 0.0 && second.normal.dot(old_normal) < 0.0;
                            let third = self.move_actor(actor, along, Bases::Block)?;
                            if ditch || (third.time < 1.0 && third.normal[2] >= MIN_FLOOR_Z) {
                                return self.actor_landed(actor, if third.time < 1.0 { third } else { second });
                            }
                        }
                    }
                    let moved = self.store.vector(actor, classes::Actor::Location) - old_location;
                    old_velocity = [moved[0] / tick, moved[1] / tick, old_velocity[2]].into();
                }
            }
            if self.store.is_deleted(actor) || self.store.physics_of(actor) != Some(EPhysics::Falling) {
                return Ok(());
            }
            if !self.store.read_or(actor, classes::Actor::bBounce, false) && !self.store.read_or(actor, classes::Actor::bJustTeleported, false) {
                let moved = self.store.vector(actor, classes::Actor::Location) - old_location;
                let VolumeProps { terminal_velocity: terminal, zone_velocity, .. } = self.volume(actor);
                let mut velocity = (moved * (1.0 / tick)) - zone_velocity;
                if velocity[2] < old_velocity[2] || old_velocity[2] >= 0.0 {
                    velocity = (velocity * 2.0) - old_velocity;
                }
                if velocity.dot(velocity) > terminal * terminal {
                    velocity = velocity.safe_normal() * terminal;
                }
                self.store.set_vector(actor, classes::Actor::Velocity, velocity);
            }
        }
        Ok(())
    }

    fn actor_hit_wall(&mut self, actor: ObjectId, hit: MoveHit) -> Result<(), Error> {
        if hit.actor.is_some_and(|wall| self.store.is_a(wall, Kind::Pawn)) {
            return Ok(());
        }
        self.event(actor, crate::states::Event::HitWall, [Value::Vector(hit.normal), Value::Object(hit.actor)])
    }

    fn actor_landed(&mut self, actor: ObjectId, hit: MoveHit) -> Result<(), Error> {
        if let Some(thrown) = self.bounce_velocity(actor) {
            self.store.set_vector(actor, classes::Actor::Velocity, thrown);
            return Ok(());
        }
        if self.store.is_a(actor, Kind::Decoration) {
            if let Some(push) = self.off_ledge(actor) {
                self.store.set_vector(actor, classes::Actor::Velocity, push);
                return Ok(());
            }
            self.store.set(actor, classes::Decoration::numLandings, Value::Int(0));
        }
        self.event(actor, crate::states::Event::Landed, [Value::Vector(hit.normal)])?;
        if !self.store.is_deleted(actor) && self.store.physics_of(actor) == Some(EPhysics::Falling) {
            self.set_physics(actor, EPhysics::None, Some((hit.actor, hit.normal)))?;
            self.store.set_vector(actor, classes::Actor::Velocity, Vector::ZERO);
        }
        if !self.store.is_deleted(actor) && self.store.read_or(actor, classes::Actor::bOrientOnSlope, false) && self.store.physics_of(actor) == Some(EPhysics::None) {
            let old = self.store.rotator_of(actor, classes::Actor::Rotation);
            let tilted = slope_rotation(hit.normal, old);
            if tilted != old {
                self.store.set(actor, classes::Actor::Rotation, Value::Rotator(tilted));
                self.volume_moved(actor);
                self.relocate(actor);
                self.turn_attached(actor, old)?;
            }
        }
        Ok(())
    }

    fn off_ledge(&mut self, actor: ObjectId) -> Option<Vector> {
        let landings = self.store.read_or(actor, classes::Decoration::numLandings, 0);
        if landings >= LEDGE_PUSHES {
            return None;
        }
        let location = self.store.vector(actor, classes::Actor::Location);
        let (radius, height) = self.store.collision_size(actor);
        let below = |depth: f32| location - Vector::new(0.0, 0.0, depth);
        if self.any_hit(below(LEDGE_START * height), below(height + radius + LEDGE_PROBE), Vector::ZERO, Some(actor), trace::PROJ_TARGETS) {
            return None;
        }
        let half = 0.5 * radius;
        let extent = Vector::new(half, half, height);
        let clear = LEDGE_CORNERS.map(|(x, y)| {
            let start = location + Vector::new(x * half, y * half, 0.0);
            let floor = self.any_hit(start, start - Vector::new(0.0, 0.0, LEDGE_PROBE), extent, Some(actor), trace::ALL_COLLIDING | trace::BLOCKING);
            if floor { 0.0 } else { 1.0 }
        });
        let push = ledge_push(clear, -self.store.vector(actor, classes::Actor::Velocity).z, radius)?;
        self.store.set(actor, classes::Decoration::numLandings, Value::Int(landings + 1));
        Some(push)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landed_actor_levels_on_flat_floor_and_tilts_on_a_slope() {
        let facing = Rotator { pitch: 1000, yaw: 16384, roll: 500 };
        assert_eq!(slope_rotation(Vector::new(0.0, 0.0, 1.0), facing), Rotator { pitch: 0, yaw: 16384, roll: 0 });
        let up_the_slope = slope_rotation(Vector::new(0.0, -0.5, 0.866), facing);
        assert!(up_the_slope.pitch > 0 && up_the_slope.yaw == 16384);
        let across = slope_rotation(Vector::new(0.5, 0.0, 0.866), facing);
        assert!(across.pitch == 0 && across.roll != 0);
    }

    #[test]
    fn a_decoration_slides_off_a_ledge_only_when_both_diagonals_overhang() {
        assert_eq!(ledge_push([1.0, 0.0, 0.0, 0.0], 100.0, 20.0), None);
        assert_eq!(ledge_push([1.0, 0.0, 1.0, 0.0], 100.0, 20.0), None);
        assert_eq!(ledge_push([1.0, 0.0, 0.0, 1.0], 100.0, 20.0), Some(Vector::new(2.0, 0.0, 0.5) * 100.0));
        assert_eq!(ledge_push([1.0, 1.0, 0.0, 0.0], 10.0, 20.0), Some(Vector::new(0.0, 2.0, 0.5) * 60.0));
    }

    #[test]
    fn water_slows_a_projectile_before_its_acceleration_adds() {
        let (velocity, acceleration) = (Vector::new(1000.0, 0.0, 0.0), Vector::new(0.0, 0.0, -100.0));
        assert_eq!(pass_velocity(velocity, acceleration, 0.5, 0.0), Vector::new(1000.0, 0.0, -50.0));
        assert_eq!(pass_velocity(velocity, acceleration, 0.5, 2.4), Vector::new(760.0, 0.0, -50.0));
    }
}
