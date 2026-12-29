use p2_math::Vector;
use crate::enums::EPhysics;
use crate::interp::float;
use crate::{Error, LoaderRef, ObjectId, Value, Vm, Kind};
use super::{
    BRAKE_STEP, DEFAULT_GRAVITY, DEFAULT_GROUND_FRICTION, DEFAULT_TERMINAL_VELOCITY, Floor, SOFT_KILL_Z_GRACE, Sweep,
    SweepAgainst, VolumeProps, turned_velocity,
};
use crate::classes;

const BOUNCE_LIFT: f32 = 80.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PawnStep {
    Done,
    FellOut,
}

pub(super) fn clamp_size(v: Vector, limit: f32) -> Vector {
    if v.dot(v) > limit * limit { v.safe_normal() * limit } else { v }
}

impl<L: LoaderRef> Vm<L> {
    pub(super) fn is_human_controlled(&self, pawn: ObjectId) -> bool {
        self.store.read_or(pawn, classes::Pawn::Controller, None).is_some_and(|c| self.store.is_a(c, Kind::PlayerController))
    }

    pub(crate) fn find_floor(&mut self, pawn: ObjectId, start: Vector, radius: f32, height: f32, reach: f32) -> Option<Floor> {
        let bottom = start[2] - height;
        if let Some(hit) = self.trace_lines(start, [start[0], start[1], bottom].into())
            && hit.normal[2] > 0.0
        {
            return Some(Floor { distance: hit.location[2] - bottom, normal: hit.normal });
        }
        let hit = self.sweep(pawn, Sweep { start, delta: [0.0, 0.0, -reach].into(), radius, height }, SweepAgainst::WORLD_AND_ACTORS, None);
        (hit.time < 1.0).then_some(Floor { distance: hit.time * reach, normal: hit.normal })
    }

    pub(crate) fn volume(&self, pawn: ObjectId) -> VolumeProps {
        match self.live_physics_volume(pawn) {
            Some(v) => VolumeProps {
                gravity: self.store.vector(v, classes::PhysicsVolume::Gravity),
                ground_friction: self.store.read_or(v, classes::PhysicsVolume::GroundFriction, 0.0),
                terminal_velocity: self.store.read_or(v, classes::PhysicsVolume::TerminalVelocity, 0.0),
                zone_velocity: self.store.vector(v, classes::PhysicsVolume::ZoneVelocity),
            },
            None => VolumeProps {
                gravity: DEFAULT_GRAVITY,
                ground_friction: DEFAULT_GROUND_FRICTION,
                terminal_velocity: DEFAULT_TERMINAL_VELOCITY,
                zone_velocity: Vector::ZERO,
            },
        }
    }

    pub(crate) fn volume_buoyancy(&mut self, actor: ObjectId) -> (f32, f32) {
        let at = self.store.vector(actor, classes::Actor::Location);
        let (_, height) = self.store.collision_size(actor);
        let (head, feet) = (Vector::new(at[0], at[1], at[2] + height), Vector::new(at[0], at[1], at[2] - height));
        let own = self.live_physics_volume(actor);
        let found = match own.filter(|&volume| self.store.read_or(volume, classes::PhysicsVolume::bWaterVolume, false)) {
            Some(water) => Some((water, self.volume_line_time(water, head, feet).map_or(1.0, |time| 1.0 - time))),
            None => {
                let mut first: Option<(ObjectId, f32)> = None;
                for volume in self.store.object_list(actor, classes::Actor::Touching) {
                    if self.store.is_a(volume, Kind::PhysicsVolume)
                        && let Some(time) = self.volume_line_time(volume, head, feet)
                        && first.is_none_or(|(_, least)| time < least)
                    {
                        first = Some((volume, time));
                    }
                }
                first.map(|(volume, time)| (volume, (1.0 - time) * 0.5))
            }
        };
        found.map_or((0.0, 0.0), |(volume, depth)| (self.store.read_or(actor, classes::Actor::Buoyancy, 0.0) * depth, self.store.read_or(volume, classes::PhysicsVolume::FluidFriction, 0.0) * depth))
    }

    pub(crate) fn bounce_velocity(&self, actor: ObjectId) -> Option<Vector> {
        let volume = self.live_physics_volume(actor)?;
        let push = self.store.vector(volume, classes::PhysicsVolume::ZoneVelocity);
        (self.store.read_or(volume, classes::PhysicsVolume::bBounceVelocity, false) && push != Vector::ZERO).then(|| push + Vector::new(0.0, 0.0, BOUNCE_LIFT))
    }

    pub(crate) fn gravity_of(&self, pawn: ObjectId) -> Vector {
        match self.live_physics_volume(pawn) {
            Some(v) => self.store.vector(v, classes::PhysicsVolume::Gravity),
            None => DEFAULT_GRAVITY,
        }
    }

    pub(crate) fn kill_z(&self, actor: ObjectId) -> Option<f32> {
        let zone = self.region_of(actor).and_then(|(zone, _, _)| zone).or(self.level)?;
        let kill_z = self.store.read_or(zone, classes::ZoneInfo::KillZ, 0.0);
        let walking = self.store.physics_of(actor) == Some(EPhysics::Walking);
        Some(if self.store.read_or(zone, classes::ZoneInfo::bSoftKillZ, false) && !walking { kill_z - SOFT_KILL_Z_GRACE } else { kill_z })
    }

    /// A level without zones has no outside here, while retail would count all of it as zone 0.
    pub(crate) fn out_of_world(&self, actor: ObjectId) -> bool {
        let zone_zero = self.region_of(actor).is_some_and(|(_, _, number)| number == 0);
        zone_zero && self.has_zones() && !self.store.read_or(actor, classes::Actor::bIgnoreOutOfWorld, false)
    }

    pub(crate) fn pawn_physics(&mut self, pawn: ObjectId, delta: f32) -> Result<PawnStep, Error> {
        if self.store.is_a(pawn, Kind::Vehicle) {
            return self.vehicle_physics(pawn, delta).map(|()| PawnStep::Done);
        }
        let controller = self.store.read_or(pawn, classes::Pawn::Controller, None);
        if controller.is_some() && controller == self.player() && !self.options.player_physics {
            return Ok(PawnStep::Done);
        }
        let start = self.store.vector(pawn, classes::Actor::Location);
        if controller.is_some()
            && self.kill_z(pawn).is_some_and(|kill_z| start[2] < kill_z)
        {
            self.event(pawn, crate::states::Event::FellOutOfWorld, Vec::new())?;
            if self.store.is_deleted(pawn) {
                return Ok(PawnStep::FellOut);
            }
        }
        if self.store.read_or(pawn, classes::Actor::bCollideWorld, false) && self.out_of_world(pawn) {
            self.event(pawn, crate::states::Event::FellOutOfWorld, Vec::new())?;
            return Ok(PawnStep::FellOut);
        }
        let old_velocity = self.store.vector(pawn, classes::Actor::Velocity);
        self.store.set(pawn, classes::Pawn::OldZ, Value::Float(start[2]));
        if self.store.read_or(pawn, classes::Pawn::bWantsToCrouch, false) {
            if !self.store.read_or(pawn, classes::Pawn::bIsCrouched, false) {
                self.crouch(pawn)?;
            } else if self.store.read_or(pawn, classes::Pawn::bTryToUncrouch, false) {
                let left = self.store.read_or(pawn, classes::Pawn::UncrouchTime, 0.0) - delta;
                self.store.set(pawn, classes::Pawn::UncrouchTime, Value::Float(left));
                if left <= 0.0 {
                    self.store.set(pawn, classes::Pawn::bWantsToCrouch, Value::Bool(false));
                    self.store.set(pawn, classes::Pawn::bTryToUncrouch, Value::Bool(false));
                }
            }
        }
        if self.store.read_or(pawn, classes::FPSPawn::bWantsToDeathCrawl, false) && !self.store.read_or(pawn, classes::FPSPawn::bIsDeathCrawling, false) {
            self.death_crawl(pawn)?;
        }
        self.start_new_physics(pawn, delta, 0)?;
        if self.store.is_deleted(pawn) {
            return Ok(PawnStep::Done);
        }
        let gravity = matches!(self.store.physics_of(pawn), Some(EPhysics::Falling | EPhysics::Walking));
        self.store.set(pawn, classes::Pawn::bSimulateGravity, Value::Bool(gravity));
        if self.store.read_or(pawn, classes::Pawn::bIsCrouched, false) && !self.store.read_or(pawn, classes::Pawn::bWantsToCrouch, false) {
            self.uncrouch(pawn)?;
        }
        if self.store.read_or(pawn, classes::FPSPawn::bIsDeathCrawling, false) && !self.store.read_or(pawn, classes::FPSPawn::bWantsToDeathCrawl, false) {
            self.end_death_crawl(pawn)?;
        }
        if let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) {
            let timer = self.store.read_or(controller, classes::Controller::MoveTimer, 0.0) - delta;
            self.store.set(controller, classes::Controller::MoveTimer, Value::Float(timer));
            let physics = self.store.physics_of(pawn);
            if !self.store.read_or(pawn, classes::Actor::bInterpolating, false) && !matches!(physics, Some(EPhysics::Karma | EPhysics::KarmaRagDoll)) && self.turning(pawn) {
                self.pawn_rotation(pawn, delta, old_velocity)?;
                if self.store.is_deleted(pawn) {
                    return Ok(PawnStep::Done);
                }
            }
        }
        self.end_pawn_physics(pawn, delta, start).map(|()| PawnStep::Done)
    }

    fn turning(&self, pawn: ObjectId) -> bool {
        self.store.read_or(pawn, classes::Pawn::bCrawler, false)
            || self.store.rotator_of(pawn, classes::Actor::Rotation) != self.store.rotator_of(pawn, classes::Actor::DesiredRotation)
            || self.store.rotator_of(pawn, classes::Actor::RotationRate).roll > 0
            || self.is_human_controlled(pawn)
    }

    fn end_pawn_physics(&mut self, pawn: ObjectId, delta: f32, start: Vector) -> Result<(), Error> {
        let average = self.store.read_or(pawn, classes::Pawn::AvgPhysicsTime, 0.0) * 0.8 + delta * 0.2;
        self.store.set(pawn, classes::Pawn::AvgPhysicsTime, Value::Float(average));
        if self.store.vector(pawn, classes::Actor::Location) != start {
            let phase = self.profile_start();
            self.update_touching(pawn)?;
            self.profile_phase("touching", phase);
        }
        Ok(())
    }

    fn vehicle_physics(&mut self, vehicle: ObjectId, delta: f32) -> Result<(), Error> {
        let start = self.store.vector(vehicle, classes::Actor::Location);
        let old_velocity = self.store.vector(vehicle, classes::Actor::Velocity);
        self.store.set(vehicle, classes::Pawn::OldZ, Value::Float(start[2]));
        self.store.set(vehicle, classes::Pawn::bSimulateGravity, Value::Bool(false));
        if self.store.read_or(vehicle, classes::Vehicle::bActivated, false) {
            match self.store.physics_of(vehicle) {
                Some(EPhysics::Falling) => {
                    self.phys_falling(vehicle, delta, 0)?;
                    self.store.set(vehicle, classes::Pawn::bSimulateGravity, Value::Bool(true));
                }
                Some(EPhysics::Flying) => self.phys_flying(vehicle, delta)?,
                _ => {}
            }
            if self.store.is_deleted(vehicle) {
                return Ok(());
            }
            if self.store.read_or(vehicle, classes::Pawn::Controller, None).is_some() && !self.store.read_or(vehicle, classes::Actor::bInterpolating, false) && self.turning(vehicle) {
                self.pawn_rotation(vehicle, delta, old_velocity)?;
            }
        }
        self.end_pawn_physics(vehicle, delta, start)
    }

    fn crouch(&mut self, pawn: ObjectId) -> Result<(), Error> {
        let fps = self.store.is_a(pawn, Kind::FPSPawn);
        let crouched = self.crouch_size(pawn);
        if !fps && self.store.collision_size(pawn) == crouched {
            return Ok(());
        }
        if fps && self.store.read_or(pawn, classes::FPSPawn::bIsDeathCrawling, false) {
            self.store.set(pawn, classes::FPSPawn::bIsDeathCrawling, Value::Bool(false));
            self.store.set_vector(pawn, classes::Actor::PrePivot, Vector::ZERO);
            let standing = self.default_collision_size(pawn);
            self.set_collision_size(pawn, standing);
        }
        let Some(adjust) = self.lower_to(pawn, crouched)? else { return Ok(()) };
        if !fps || !self.store.read_or(pawn, classes::Pawn::bIsCrouched, false) {
            self.store.set_vector(pawn, classes::Actor::PrePivot, [0.0, 0.0, adjust].into());
        }
        self.store.set(pawn, classes::Pawn::bIsCrouched, Value::Bool(true));
        self.event(pawn, crate::states::Event::StartCrouch, [Value::Float(adjust)])
    }

    fn uncrouch(&mut self, pawn: ObjectId) -> Result<(), Error> {
        if self.store.object(pawn).class.is_none() || (self.store.is_a(pawn, Kind::FPSPawn) && self.store.read_or(pawn, classes::FPSPawn::bIsDeathCrawling, false)) {
            return Ok(());
        }
        let Some(adjust) = self.raise_to_standing(pawn, |vm| vm.crouch_size(pawn))? else { return Ok(()) };
        self.store.set_vector(pawn, classes::Actor::PrePivot, Vector::ZERO);
        self.store.set(pawn, classes::Pawn::bIsCrouched, Value::Bool(false));
        self.event(pawn, crate::states::Event::EndCrouch, [Value::Float(adjust)])
    }

    pub(crate) fn crouch_size(&self, pawn: ObjectId) -> (f32, f32) {
        (self.store.read_or(pawn, classes::Pawn::CrouchRadius, 0.0), self.store.read_or(pawn, classes::Pawn::CrouchHeight, 0.0))
    }

    fn death_crawl(&mut self, pawn: ObjectId) -> Result<(), Error> {
        let crawl = (self.store.read_or(pawn, classes::FPSPawn::DeathCrawlRadius, 0.0), self.store.read_or(pawn, classes::FPSPawn::DeathCrawlHeight, 0.0));
        if self.store.collision_size(pawn) == crawl {
            return Ok(());
        }
        if self.store.read_or(pawn, classes::Pawn::bIsCrouched, false) {
            self.store.set(pawn, classes::Pawn::bIsCrouched, Value::Bool(false));
            self.store.set_vector(pawn, classes::Actor::PrePivot, Vector::ZERO);
            let standing = self.default_collision_size(pawn);
            self.set_collision_size(pawn, standing);
        }
        let Some(adjust) = self.lower_to(pawn, crawl)? else { return Ok(()) };
        self.store.set(pawn, classes::FPSPawn::bIsDeathCrawling, Value::Bool(true));
        self.store.set_vector(pawn, classes::Actor::PrePivot, [0.0, 0.0, adjust].into());
        self.event(pawn, crate::states::Event::StartDeathCrawl, [Value::Float(adjust)])
    }

    fn lower_to(&mut self, pawn: ObjectId, size: (f32, f32)) -> Result<Option<f32>, Error> {
        let (radius, height) = self.store.collision_size(pawn);
        self.set_collision_size(pawn, size);
        let adjust = height - size.1;
        let lowered = self.store.vector(pawn, classes::Actor::Location) - Vector::new(0.0, 0.0, adjust);
        if (radius < size.0 || height < size.1) && self.blocked_at(pawn, lowered) {
            self.store.set_vector(pawn, classes::Actor::PrePivot, Vector::ZERO);
            self.set_collision_size(pawn, (radius, height));
            return Ok(None);
        }
        self.far_move_actor(pawn, lowered, crate::Encroachment::Checked, crate::actors::FarMove::KeepBase)?;
        Ok(Some(adjust))
    }

    fn raise_to_standing(&mut self, pawn: ObjectId, fallback: impl FnOnce(&Self) -> (f32, f32)) -> Result<Option<f32>, Error> {
        let standing = self.default_collision_size(pawn);
        let adjust = standing.1 - self.store.read_or(pawn, classes::Actor::CollisionHeight, 0.0);
        self.set_collision_size(pawn, standing);
        let raised = self.store.vector(pawn, classes::Actor::Location) + Vector::new(0.0, 0.0, adjust);
        if self.blocked_at(pawn, raised) || !self.far_move_actor(pawn, raised, crate::Encroachment::Checked, crate::actors::FarMove::KeepBase)? {
            let size = fallback(self);
            self.set_collision_size(pawn, size);
            return Ok(None);
        }
        Ok(Some(adjust))
    }

    fn end_death_crawl(&mut self, pawn: ObjectId) -> Result<(), Error> {
        if self.store.read_or(pawn, classes::Pawn::bIsCrouched, false) {
            return Ok(());
        }
        let crawl = self.store.collision_size(pawn);
        let Some(adjust) = self.raise_to_standing(pawn, |_| crawl)? else { return Ok(()) };
        self.store.set(pawn, classes::FPSPawn::bIsDeathCrawling, Value::Bool(false));
        self.store.set_vector(pawn, classes::Actor::PrePivot, Vector::ZERO);
        self.event(pawn, crate::states::Event::EndDeathCrawl, [Value::Float(adjust)])
    }

    fn default_collision_size(&self, pawn: ObjectId) -> (f32, f32) {
        let Some(class) = self.store.object(pawn).class else { return self.store.collision_size(pawn) };
        let default = |name: crate::native::Field<f32>| self.store.default_value(class, name).as_ref().map_or(0.0, float);
        (default(classes::Actor::CollisionRadius), default(classes::Actor::CollisionHeight))
    }

    pub(crate) fn set_collision_size(&mut self, pawn: ObjectId, (radius, height): (f32, f32)) {
        self.store.set(pawn, classes::Actor::CollisionRadius, Value::Float(radius));
        self.store.set(pawn, classes::Actor::CollisionHeight, Value::Float(height));
    }

    fn blocked_at(&mut self, pawn: ObjectId, at: Vector) -> bool {
        let from = self.store.vector(pawn, classes::Actor::Location);
        self.store.set_vector(pawn, classes::Actor::Location, at);
        let blocked = self.encroached(pawn).is_some();
        self.store.set_vector(pawn, classes::Actor::Location, from);
        blocked
    }

    pub(super) fn start_new_physics(&mut self, pawn: ObjectId, delta: f32, iterations: u32) -> Result<(), Error> {
        if delta < super::MIN_PHYSICS_TIME {
            return Ok(());
        }
        match self.store.physics_of(pawn) {
            Some(EPhysics::Walking) => self.phys_walking(pawn, delta, iterations),
            Some(EPhysics::Falling) => self.phys_falling(pawn, delta, iterations),
            Some(EPhysics::Swimming) => self.phys_swimming(pawn, delta, iterations),
            Some(EPhysics::Flying) => self.phys_flying(pawn, delta),
            Some(EPhysics::Spider) => self.phys_spider(pawn, delta, iterations),
            Some(EPhysics::Ladder) => self.phys_ladder(pawn, delta, iterations),
            Some(EPhysics::RootMotion) => {
                self.phys_root_motion(pawn);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn velocity_caps(&self, pawn: ObjectId, max_speed: f32) -> (f32, f32) {
        let walking = self.store.read_or(pawn, classes::Pawn::bIsWalking, false) || self.store.read_or(pawn, classes::Pawn::bIsCrouched, false) || self.store.read_or(pawn, classes::FPSPawn::bIsDeathCrawling, false);
        let walking_pct = self.store.read_or(pawn, classes::Pawn::WalkingPct, 0.0);
        let accel_rate = self.store.read_or(pawn, classes::Pawn::AccelRate, 0.0);
        let max_speed = if self.is_human_controlled(pawn) { max_speed } else { max_speed * self.store.read_or(pawn, classes::Pawn::DesiredSpeed, 0.0) };
        if walking { (walking_pct * accel_rate, walking_pct * max_speed) } else { (accel_rate, max_speed) }
    }

    pub(super) fn calc_velocity(&mut self, pawn: ObjectId, accel_dir: Vector, delta: f32, max_speed: f32, friction: f32) {
        let (accel_limit, speed_limit) = self.velocity_caps(pawn, max_speed);
        let mut velocity = self.store.vector(pawn, classes::Actor::Velocity);
        let mut acceleration = self.store.vector(pawn, classes::Actor::Acceleration);
        if acceleration == Vector::ZERO {
            let old = velocity;
            let mut sum = Vector::ZERO;
            let mut remaining = delta;
            while remaining > BRAKE_STEP {
                velocity = velocity - (velocity * (2.0 * BRAKE_STEP * friction));
                if velocity.dot(old) > 0.0 {
                    sum += velocity * (BRAKE_STEP / delta);
                }
                remaining -= BRAKE_STEP;
            }
            velocity = velocity - (velocity * (2.0 * remaining * friction));
            if velocity.dot(old) > 0.0 {
                sum += velocity * (remaining / delta);
            }
            velocity = sum;
            if old.dot(velocity) < 0.0 || velocity.dot(velocity) < 100.0 {
                velocity = Vector::ZERO;
            }
        } else {
            if acceleration.dot(acceleration) > accel_limit * accel_limit {
                acceleration = accel_dir * accel_limit;
            }
            velocity = turned_velocity(velocity, accel_dir, delta, friction);
        }
        velocity += acceleration * delta;
        self.store.set_vector(pawn, classes::Actor::Velocity, clamp_size(velocity, speed_limit));
        self.store.set_vector(pawn, classes::Actor::Acceleration, acceleration);
    }

    pub(crate) fn max_speed(&self, pawn: ObjectId) -> f32 {
        match self.store.physics_of(pawn) {
            Some(EPhysics::Flying) => self.store.read_or(pawn, classes::Pawn::AirSpeed, 0.0),
            Some(EPhysics::Swimming) => self.store.read_or(pawn, classes::Pawn::WaterSpeed, 0.0),
            _ => self.store.read_or(pawn, classes::Pawn::GroundSpeed, 0.0),
        }
    }
}
