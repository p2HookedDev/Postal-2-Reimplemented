use p2_math::{Rotator, Vector};

use crate::enums::{EDrawType, EPhysics};
use crate::physics::{Bases, fall_velocity, MAX_ITERATIONS, MIN_FLOOR_Z, MIN_LANDING_SECONDS, MIN_LANDING_TIME, MoveHit, VolumeProps, nearly_zero, substep, two_wall_adjust};
use crate::{Encroachment, Error, LoaderRef, ObjectId, Value, Vm, Kind};
use crate::classes;

/// A projectile in a water volume loses this share of its speed per second per unit of `FluidFriction`.
const WATER_DRAG: f32 = 0.2;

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
        let Some(owner) = self.store.object_of(actor, classes::Actor::Owner) else { return Ok(()) };
        if self.store.object_of(actor, classes::Actor::Base).is_some() {
            return Ok(());
        }
        let (draw_type, same_rotation) = (self.draw_type_of(actor), self.store.flag_of(actor, classes::Actor::bTrailerSameRotation));
        let owner_location = self.store.vector(owner, classes::Actor::Location);
        let behind = owner_location - (self.store.rotator_of(owner, classes::Actor::Rotation).vector() * self.store.float_of(actor, classes::Actor::Mass));
        if draw_type == Some(EDrawType::Sprite) {
            let to = if self.store.flag_of(actor, classes::Actor::bTrailerPrePivot) {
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
            let water = self.store.object_of(actor, classes::Actor::PhysicsVolume).filter(|&volume| self.store.object(volume).class.is_some() && self.store.flag_of(volume, classes::PhysicsVolume::bWaterVolume));
            let friction = water.map_or(0.0, |volume| self.store.float_of(volume, classes::PhysicsVolume::FluidFriction));
            let acceleration = self.store.vector(actor, classes::Actor::Acceleration);
            let mut velocity = pass_velocity(self.store.vector(actor, classes::Actor::Velocity), acceleration, remaining, friction);
            let bound = if self.store.is_a(actor, Kind::Projectile) {
                Some(self.store.float_of(actor, classes::Projectile::MaxSpeed))
            } else {
                (!nearly_zero(acceleration)).then(|| acceleration.size())
            };
            if let Some(bound) = bound
                && velocity.size() > bound
            {
                velocity = velocity.safe_normal() * bound;
            }
            self.set_vector(actor, classes::Actor::Velocity, velocity);
            let tick = remaining;
            remaining = 0.0;
            // Every pass moves by the whole frame's time, a bounce's too, as retail does.
            let hit = self.move_actor(actor, velocity * delta, Bases::Block)?;
            if hit.time < 1.0 && !self.store.is_deleted(actor) && !self.store.flag_of(actor, classes::Actor::bJustTeleported) {
                self.event(actor, crate::states::Event::HitWall, [Value::Vector(hit.normal), Value::Object(hit.actor)])?;
                if self.store.flag_of(actor, classes::Actor::bBounce) {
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
        if !self.store.flag_of(actor, classes::Actor::bBounce) && !self.store.flag_of(actor, classes::Actor::bJustTeleported) && delta > 0.0 {
            let moved = self.store.vector(actor, classes::Actor::Location) - start;
            self.set_vector(actor, classes::Actor::Velocity, moved * (1.0 / delta));
        }
        Ok(())
    }

    fn actor_phys_falling(&mut self, actor: ObjectId, delta: f32, mut iterations: u32) -> Result<(), Error> {
        if self.below_kill_z(actor)? {
            return Ok(());
        }
        let mass = self.store.float_of(actor, classes::Actor::Mass);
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
                if self.store.flag_of(actor, classes::Actor::bBounce) {
                    self.event(actor, crate::states::Event::HitWall, [Value::Vector(hit.normal), Value::Object(hit.actor)])?;
                    if self.store.is_deleted(actor) || self.store.physics_of(actor) == Some(EPhysics::None) {
                        return Ok(());
                    }
                    if bounces < 2 {
                        remaining += tick * (1.0 - hit.time);
                    }
                    bounces += 1;
                } else if hit.normal[2] >= MIN_FLOOR_Z {
                    if !self.store.flag_of(actor, classes::Actor::bJustTeleported) && hit.time > MIN_LANDING_TIME && hit.time * tick > MIN_LANDING_SECONDS {
                        let moved = self.store.vector(actor, classes::Actor::Location) - old_location;
                        self.set_vector(actor, classes::Actor::Velocity, moved * (1.0 / (tick * hit.time)));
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
            if !self.store.flag_of(actor, classes::Actor::bBounce) && !self.store.flag_of(actor, classes::Actor::bJustTeleported) {
                let moved = self.store.vector(actor, classes::Actor::Location) - old_location;
                let VolumeProps { terminal_velocity: terminal, zone_velocity, .. } = self.volume(actor);
                let mut velocity = (moved * (1.0 / tick)) - zone_velocity;
                if velocity[2] < old_velocity[2] || old_velocity[2] >= 0.0 {
                    velocity = (velocity * 2.0) - old_velocity;
                }
                if velocity.dot(velocity) > terminal * terminal {
                    velocity = velocity.safe_normal() * terminal;
                }
                self.set_vector(actor, classes::Actor::Velocity, velocity);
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
            self.set_vector(actor, classes::Actor::Velocity, thrown);
            return Ok(());
        }
        self.event(actor, crate::states::Event::Landed, [Value::Vector(hit.normal)])?;
        if !self.store.is_deleted(actor) && self.store.physics_of(actor) == Some(EPhysics::Falling) {
            self.set_physics(actor, EPhysics::None, Some((hit.actor, hit.normal)))?;
            self.set_vector(actor, classes::Actor::Velocity, Vector::ZERO);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_slows_a_projectile_before_its_acceleration_adds() {
        let (velocity, acceleration) = (Vector::new(1000.0, 0.0, 0.0), Vector::new(0.0, 0.0, -100.0));
        assert_eq!(pass_velocity(velocity, acceleration, 0.5, 0.0), Vector::new(1000.0, 0.0, -50.0));
        assert_eq!(pass_velocity(velocity, acceleration, 0.5, 2.4), Vector::new(760.0, 0.0, -50.0));
    }
}
