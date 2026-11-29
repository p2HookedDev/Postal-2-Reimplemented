use p2_math::Vector;
use crate::enums::EPhysics;
use crate::native_id::Native;
use crate::interp::{float, int};
use crate::natives::{bool_arg, given, object_arg, optional_float, vec3};
use crate::{Error, LoaderRef, ObjectId, Value, Vm, Prop, Kind};

const DEFAULT_TARGET_RADIUS: f32 = 50.0;
const PAWN_TARGET_MOVE_TIMER: f32 = 1.2;
const LANDING_WAIT_SECONDS: f32 = 4.0;
const CLEARED_SERPENTINE_TIME: f32 = 999.0;
const STEADY_SERPENTINE_TIME: f32 = 9999.0;
const AIR_CONTROL_GRAVITY_SHARE: f32 = 0.9;
const FALLING_GIVE_UP_RISE: f32 = 96.0;
const MAX_FOLLOWERS: usize = 64;

/// Save games store a move as its place in this list, so the order is part of the save format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum LatentMove {
    MoveTo,
    MoveToward,
    FinishRotation,
    WaitForLanding,
    MoveToWithRadius,
    MoveTowardWithRadius,
    WaitToSeeEnemy,
}

impl LatentMove {
    fn number(self) -> i32 {
        match self {
            Self::MoveTo => 501,
            Self::MoveToward => 503,
            Self::FinishRotation => 509,
            Self::WaitForLanding => 528,
            Self::WaitToSeeEnemy => 511,
            Self::MoveToWithRadius => 1276,
            Self::MoveTowardWithRadius => 1278,
        }
    }
}

impl<L: LoaderRef> Vm<L> {
    #[expect(clippy::too_many_lines, reason = "one dispatch over the movement natives; each arm is short")]
    pub(crate) fn move_native(&mut self, native: Native, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        let Some(this) = this else { return Ok(None) };
        if native == Native::ReachedDestination {
            let goal = object_arg(args, 0);
            let reached = goal.is_some_and(|goal| {
                let direction = self.store.vector(goal, Prop::Location) - self.store.vector(this, Prop::Location);
                self.reached_destination(this, direction, Some(goal))
            });
            return Ok(Some(Value::Bool(reached)));
        }
        if native == Native::InLatentExecution {
            let number = args.first().map_or(0, int);
            let current = self.script.states.of(this).and_then(|s| s.latent_move);
            return Ok(Some(Value::Bool(current.is_some_and(|m| m.number() == number))));
        }
        let pawn = self.store.object_of(this, Prop::Pawn);
        match native {
            Native::MoveTo | Native::MoveToWithRadius => {
                let Some(pawn) = pawn else { return Ok(None) };
                let radius_version = native == Native::MoveToWithRadius;
                let destination = vec3(args.first());
                let focus = object_arg(args, 1);
                let (radius, speed, walk) = match radius_version {
                    true => (optional_float(args, 2, DEFAULT_TARGET_RADIUS), optional_float(args, 3, 1.0), bool_arg(args, 4)),
                    false => (0.0, optional_float(args, 2, 1.0), bool_arg(args, 3)),
                };
                self.set_walking(pawn, walk)?;
                self.store.set(this, Prop::MoveTarget, Value::Object(None));
                self.store.set(pawn, Prop::bReducedSpeed, Value::Bool(false));
                self.store.set(pawn, Prop::DesiredSpeed, Value::Float(self.desired_speed(pawn, speed)));
                self.store.set(pawn, Prop::DestinationOffset, Value::Float(0.0));
                self.store.set(pawn, Prop::NextPathRadius, Value::Float(0.0));
                self.store.set(this, Prop::Focus, Value::Object(focus));
                if radius_version {
                    let timer = self.store.float_of(pawn, Prop::PathCheckTimePoint);
                    self.store.set(this, Prop::MoveTimer, Value::Float(timer));
                    self.store.set(this, Prop::TargetRadius, Value::Float(radius));
                } else {
                    let distance = (destination - self.store.vector(pawn, Prop::Location)).size();
                    self.set_move_timer(pawn, this, distance);
                }
                self.set_vector(this, Prop::Destination, destination);
                if focus.is_none() {
                    self.set_vector(this, Prop::FocalPoint, destination);
                }
                self.store.set(this, Prop::bAdvancedTactics, Value::Bool(false));
                self.start_move(this, pawn, destination);
                if radius_version {
                    self.move_toward_with_radius(pawn, destination, None, radius)?;
                    self.latent_wait(LatentMove::MoveToWithRadius);
                } else {
                    self.move_toward(pawn, destination, None)?;
                    self.latent_wait(LatentMove::MoveTo);
                }
            }
            Native::MoveToward | Native::MoveTowardWithRadius => {
                let (Some(target), Some(pawn)) = (object_arg(args, 0), pawn) else { return Ok(None) };
                let radius_version = native == Native::MoveTowardWithRadius;
                let focus = if given(args, 1) { object_arg(args, 1) } else { Some(target) };
                let first = usize::from(radius_version);
                let radius = if radius_version { optional_float(args, 2, 50.0) } else { 0.0 };
                let speed = optional_float(args, 2 + first, 1.0);
                let offset = optional_float(args, 3 + first, 0.0);
                let strafing = bool_arg(args, 4 + first);
                self.set_walking(pawn, bool_arg(args, 5 + first))?;
                self.store.set(pawn, Prop::bReducedSpeed, Value::Bool(false));
                self.store.set(pawn, Prop::DesiredSpeed, Value::Float(self.desired_speed(pawn, speed)));
                self.store.set(this, Prop::MoveTarget, Value::Object(Some(target)));
                self.store.set(this, Prop::Focus, Value::Object(focus));
                let destination = self.store.vector(target, Prop::Location);
                if radius_version {
                    let timer = self.store.float_of(pawn, Prop::PathCheckTimeActor);
                    self.store.set(this, Prop::MoveTimer, Value::Float(timer));
                    self.store.set(this, Prop::TargetRadius, Value::Float(radius));
                } else if self.store.is_a(target, Kind::Pawn) {
                    self.store.set(this, Prop::MoveTimer, Value::Float(PAWN_TARGET_MOVE_TIMER));
                } else {
                    let distance = (destination - self.store.vector(pawn, Prop::Location)).size();
                    self.set_move_timer(pawn, this, distance);
                }
                self.set_vector(this, Prop::Destination, destination);
                self.store.set(this, Prop::bAdvancedTactics, Value::Bool(strafing));
                self.start_move(this, pawn, destination);
                let mut destination_offset = 0.0;
                if self.store.is_a(target, Kind::NavigationPoint) {
                    if self.store.flag_of(target, Prop::bSpecialMove) {
                        self.event(target, crate::states::Event::SuggestMovePreparation, [Value::Object(Some(pawn))])?;
                    }
                    self.take_current_path(this, pawn, target)?;
                    let straight = self.store.flag_of(target, Prop::bNeverUseStrafing) || self.store.flag_of(target, Prop::bForceNoStrafing);
                    if !radius_version && !straight {
                        if let Some(path) = self.store.object_of(this, Prop::CurrentPath) {
                            self.set_up_serpentine(pawn, path);
                        }
                        if self.store.object_of(this, Prop::RouteGoal) != Some(target) {
                            let room = (self.store.float_of(pawn, Prop::NextPathRadius) - self.store.float_of(pawn, Prop::CollisionRadius)).max(0.0);
                            destination_offset = (self.rng.frand() * 0.3 + 0.7) * room;
                        }
                    }
                }
                if offset != 0.0 {
                    destination_offset = offset;
                }
                self.store.set(pawn, Prop::DestinationOffset, Value::Float(destination_offset));
                self.store.set(pawn, Prop::NextPathRadius, Value::Float(0.0));
                if !self.store.flag_of(this, Prop::bPreparingMove) {
                    if radius_version {
                        self.move_toward_with_radius(pawn, destination, Some(target), radius)?;
                    } else {
                        self.move_toward(pawn, destination, Some(target))?;
                    }
                }
                self.latent_wait(if radius_version { LatentMove::MoveTowardWithRadius } else { LatentMove::MoveToward });
            }
            Native::FinishRotation => self.latent_wait(LatentMove::FinishRotation),
            Native::EndClimbLadder => self.end_climb_ladder(this, pawn),
            Native::StopWaiting => self.stop_waiting(this),
            Native::FindStairRotation => {
                let pitch = self.find_stair_rotation(this, pawn, optional_float(args, 0, 0.0));
                return Ok(Some(Value::Int(pitch)));
            }
            Native::WaitToSeeEnemy => {
                if let (Some(_), Some(enemy)) = (pawn, self.store.object_of(this, Prop::Enemy)) {
                    self.store.set(this, Prop::Focus, Value::Object(Some(enemy)));
                    self.latent_wait(LatentMove::WaitToSeeEnemy);
                }
            }
            Native::EAdjustJump => {
                let Some(pawn) = pawn else { return Ok(Some(Value::Vector(Vector::ZERO))) };
                let to = self.store.vector(this, Prop::Destination) - self.store.vector(pawn, Prop::Location);
                let (jump_z, ground_speed) = (self.store.float_of(pawn, "JumpZ"), self.store.float_of(pawn, "GroundSpeed"));
                let gravity_z = self.gravity_of(pawn).z;
                let velocity = crate::movement_natives::suggest_jump_velocity(to, optional_float(args, 1, 0.0), optional_float(args, 0, 0.0), jump_z, ground_speed, gravity_z);
                return Ok(Some(Value::Vector(velocity)));
            }
            Native::WaitForLanding => {
                self.store.set(this, Prop::LatentFloat, Value::Float(LANDING_WAIT_SECONDS));
                if pawn.is_some_and(|p| self.store.physics_of(p) == Some(EPhysics::Falling)) {
                    self.latent_wait(LatentMove::WaitForLanding);
                }
            }
            _ => return Err(Error::UnknownNative(format!("{native:?}"))),
        }
        Ok(None)
    }

    fn latent_wait(&mut self, action: LatentMove) {
        self.script.latent.sleep = Some(0.0);
        self.script.latent.movement = Some(action);
    }

    fn start_move(&mut self, controller: ObjectId, pawn: ObjectId, destination: Vector) {
        self.store.set(controller, Prop::bAdjusting, Value::Bool(false));
        self.store.set(controller, Prop::CurrentPath, Value::Object(None));
        self.set_vector(controller, Prop::AdjustLoc, destination);
        self.clear_serpentine(pawn);
    }

    fn clear_serpentine(&mut self, pawn: ObjectId) {
        self.store.set(pawn, Prop::SerpentineTime, Value::Float(CLEARED_SERPENTINE_TIME));
        self.store.set(pawn, Prop::SerpentineDist, Value::Float(0.0));
    }

    fn take_current_path(&mut self, controller: ObjectId, pawn: ObjectId, target: ObjectId) -> Result<(), Error> {
        let Some(anchor) = self.store.object_of(pawn, Prop::Anchor).filter(|_| self.valid_anchor(pawn)) else { return Ok(()) };
        let path = match self.store.get(anchor, Prop::PathList) {
            Some(Value::Array(list)) => list.iter().find_map(|v| match v {
                &Value::Object(Some(spec)) if self.store.object_of(spec, Prop::End) == Some(target) => Some(spec),
                _ => None,
            }),
            _ => None,
        };
        self.store.set(controller, Prop::CurrentPath, Value::Object(path));
        let Some(path) = path else { return Ok(()) };
        if self.store.flag_of(path, Prop::bForced) && self.store.flag_of(target, Prop::bSpecialForced) {
            self.event(target, crate::states::Event::SuggestMovePreparation, [Value::Object(Some(pawn))])?;
        } else if !self.path_fits(path, pawn) {
            self.event(controller, crate::states::Event::PrepareForMove, [Value::Object(Some(target)), Value::Object(Some(path))])?;
        }
        Ok(())
    }

    fn path_fits(&self, path: ObjectId, pawn: ObjectId) -> bool {
        let size = |name: Prop| self.store.float_of(path, name);
        let moves = crate::nav::move_flags(&self.store, pawn);
        let needs = self.store.int_of(path, Prop::reachFlags);
        size(Prop::CollisionRadius) >= self.store.float_of(pawn, Prop::CollisionRadius).trunc()
            && size(Prop::CollisionHeight) >= self.store.float_of(pawn, Prop::CollisionHeight).trunc()
            && (needs & moves) == needs
            && self.store.float_of(pawn, Prop::MaxFallSpeed).trunc() >= size(Prop::MaxLandingVelocity)
    }

    fn set_up_serpentine(&mut self, pawn: ObjectId, path: ObjectId) {
        let radius = self.store.float_of(pawn, Prop::CollisionRadius);
        let direction = self.store.vector(pawn, Prop::Velocity).safe_normal();
        let room = self.store.float_of(path, Prop::CollisionRadius) - radius;
        let room = if room < 0.0 { 0.0 } else { room.min(radius * 4.0) };
        let mut width = (self.rng.frand() + 0.5) * room;
        let along = match (self.store.object_of(path, Prop::Start), self.store.object_of(path, Prop::End)) {
            (Some(start), Some(end)) => (self.store.vector(end, Prop::Location) - self.store.vector(start, Prop::Location)).safe_normal(),
            _ => Vector::ZERO,
        };
        let dot = direction.dot(along);
        let share = 1.0 - dot * dot * dot * dot;
        let mut time = 0.0;
        if dot >= 0.0 || share >= 0.5 {
            width *= share;
        } else {
            time = 0.8;
        }
        self.store.set(pawn, Prop::SerpentineTime, Value::Float(time));
        self.set_vector(pawn, Prop::SerpentineDir, direction);
        self.store.set(pawn, Prop::SerpentineDist, Value::Float(width));
    }

    fn start_new_serpentine(&mut self, pawn: ObjectId, path: ObjectId, along: Vector, start: Vector) {
        let mut side = Vector::new(along[1], -along[0], along[2]);
        if side.dot(self.store.vector(pawn, Prop::Location) - start) > 0.0 {
            side *= -1.0;
        }
        let room = self.store.float_of(path, Prop::CollisionRadius);
        let radius = self.store.float_of(pawn, Prop::CollisionRadius);
        let tactics = self.store.object_of(pawn, Prop::Controller).is_some_and(|c| self.store.flag_of(c, Prop::bAdvancedTactics));
        let (time, width) = if tactics {
            if self.rng.frand() >= 0.2 {
                let forced = (radius * 4.0 / room).min(1.0);
                (0.0, (room - radius) * (self.rng.frand() * (1.0 - forced) + forced))
            } else {
                (self.rng.frand() * 0.4 + 0.1, self.store.float_of(pawn, Prop::SerpentineDist))
            }
        } else {
            let width = self.rng.frand();
            if self.rng.frand() < 0.4 {
                side *= -1.0;
            }
            (STEADY_SERPENTINE_TIME, width * (room - radius).max(0.0))
        };
        self.set_vector(pawn, Prop::SerpentineDir, side);
        self.store.set(pawn, Prop::SerpentineTime, Value::Float(time));
        self.store.set(pawn, Prop::SerpentineDist, Value::Float(width));
    }

    fn serpentine_heading(&mut self, pawn: ObjectId, path: ObjectId, mut heading: Vector, destination: Vector, distance: f32) -> Vector {
        let Some(start) = self.store.object_of(path, Prop::Start).map(|s| self.store.vector(s, Prop::Location)) else { return heading };
        let along = (destination - start).safe_normal();
        let location = self.store.vector(pawn, Prop::Location);
        let aside = location - (start + along * along.dot(location - start));
        let time = self.store.float_of(pawn, Prop::SerpentineTime);
        if time > 0.0 {
            let time = time - self.store.float_of(pawn, Prop::AvgPhysicsTime);
            self.store.set(pawn, Prop::SerpentineTime, Value::Float(time));
            let width = self.store.float_of(pawn, Prop::SerpentineDist);
            if time <= 0.0 {
                self.start_new_serpentine(pawn, path, along, start);
            } else if width > 0.0 && width * 2.0 > distance {
                self.clear_serpentine(pawn);
            } else if width > 0.0 {
                let side = self.store.vector(pawn, Prop::SerpentineDir);
                heading = if aside.size_squared() < width * width || side.dot(aside) <= 0.0 {
                    (heading + side * 0.2).safe_normal()
                } else {
                    (destination - location + side * width).safe_normal()
                };
            }
        }
        if self.store.float_of(pawn, Prop::SerpentineTime) <= 0.0 {
            let width = self.store.float_of(pawn, Prop::SerpentineDist);
            let side = self.store.vector(pawn, Prop::SerpentineDir);
            if width * 2.0 > distance {
                self.clear_serpentine(pawn);
            } else if aside.size_squared() < width * width || side.dot(aside) <= 0.0 {
                heading = (heading + side).safe_normal();
            } else {
                self.start_new_serpentine(pawn, path, along, start);
            }
        }
        heading
    }

    fn set_walking(&mut self, pawn: ObjectId, walk: bool) -> Result<(), Error> {
        if walk != self.store.flag_of(pawn, Prop::bIsWalking) {
            self.event(pawn, crate::states::Event::SetWalking, [Value::Bool(walk)])?;
        }
        Ok(())
    }

    fn desired_speed(&self, pawn: ObjectId, speed: f32) -> f32 {
        let max = self.store.float_of(pawn, Prop::MaxDesiredSpeed);
        if max < 0.0 { 0.0 } else { speed.min(max) }
    }

    fn set_move_timer(&mut self, pawn: ObjectId, controller: ObjectId, distance: f32) {
        let desired = self.store.float_of(pawn, Prop::DesiredSpeed);
        let timer = if desired == 0.0 {
            0.5
        } else {
            let walking = self.store.flag_of(pawn, Prop::bIsWalking) || self.store.flag_of(pawn, Prop::bIsCrouched);
            let factor = if walking { 2.0_f32.max(1.0 / self.store.float_of(pawn, Prop::WalkingPct)) } else { 2.0 };
            factor * distance / (self.max_speed(pawn) * desired) + 1.0
        };
        self.store.set(controller, Prop::MoveTimer, Value::Float(timer));
    }

    pub(crate) fn poll_latent_move(&mut self, controller: ObjectId, action: LatentMove, delta: f32) -> Result<bool, Error> {
        let pawn = self.store.object_of(controller, Prop::Pawn);
        let timed_out = self.store.float_of(controller, Prop::MoveTimer) < 0.0;
        match action {
            LatentMove::MoveTo | LatentMove::MoveToWithRadius => {
                let Some(pawn) = pawn.filter(|_| !timed_out) else { return Ok(true) };
                let radius = self.store.float_of(controller, Prop::TargetRadius);
                let step = |vm: &mut Self, to: Vector| match action {
                    LatentMove::MoveTo => vm.move_toward(pawn, to, None),
                    _ => vm.move_toward_with_radius(pawn, to, None, radius),
                };
                if self.poll_adjust(controller, step)? {
                    return Ok(false);
                }
                step(self, self.store.vector(controller, Prop::Destination))
            }
            LatentMove::MoveToward | LatentMove::MoveTowardWithRadius => {
                let target = self.store.object_of(controller, Prop::MoveTarget);
                let (Some(target), Some(pawn)) = (target, pawn) else { return Ok(true) };
                if timed_out {
                    return Ok(true);
                }
                if self.store.flag_of(controller, Prop::bPreparingMove) {
                    return Ok(false);
                }
                let radius = self.store.float_of(controller, Prop::TargetRadius);
                let step = |vm: &mut Self, to: Vector| match action {
                    LatentMove::MoveToward => vm.move_toward(pawn, to, Some(target)),
                    _ => vm.move_toward_with_radius(pawn, to, Some(target), radius),
                };
                if self.poll_adjust(controller, step)? {
                    return Ok(false);
                }
                let mut destination = self.store.vector(target, Prop::Location);
                match self.store.physics_of(pawn) {
                    Some(EPhysics::Flying) if self.store.is_a(target, Kind::Pawn) => destination[2] += 0.7 * self.store.float_of(target, Prop::CollisionHeight),
                    Some(EPhysics::Spider) => destination -= self.store.vector(pawn, Prop::Floor) * self.store.float_of(target, Prop::CollisionRadius),
                    _ => {}
                }
                self.set_vector(controller, Prop::Destination, destination);
                let desired = self.store.float_of(pawn, Prop::DesiredSpeed);
                let done = step(self, destination)?;
                if let Some(target) = self.store.object_of(controller, Prop::MoveTarget) {
                    let location = self.store.vector(target, Prop::Location);
                    self.set_vector(controller, Prop::Destination, location);
                    if self.store.is_a(target, Kind::Pawn) {
                        self.store.set(pawn, Prop::DesiredSpeed, Value::Float(desired));
                        let in_water = self.store.object_of(target, Prop::PhysicsVolume).is_some_and(|v| self.store.flag_of(v, Prop::bWaterVolume));
                        if in_water && !self.store.flag_of(pawn, Prop::bCanSwim) {
                            self.store.set(controller, Prop::MoveTimer, Value::Float(-1.0));
                        }
                    }
                }
                Ok(done)
            }
            LatentMove::FinishRotation => {
                let Some(pawn) = pawn else { return Ok(true) };
                Ok(self.turned_to_desired(pawn))
            }
            LatentMove::WaitToSeeEnemy => {
                let (Some(pawn), Some(_)) = (pawn, self.store.object_of(controller, Prop::Enemy)) else { return Ok(true) };
                let now = self.level.map_or(0.0, |level| self.store.float_of(level, Prop::TimeSeconds));
                if now - self.store.float_of(controller, Prop::LastSeenTime) > 0.1 {
                    return Ok(false);
                }
                Ok(self.turned_to_desired(pawn))
            }
            LatentMove::WaitForLanding => {
                if pawn.is_some_and(|p| self.store.physics_of(p) != Some(EPhysics::Falling)) {
                    return Ok(true);
                }
                let left = self.store.float_of(controller, Prop::LatentFloat) - delta;
                self.store.set(controller, Prop::LatentFloat, Value::Float(left));
                if left < 0.0 {
                    self.event(controller, crate::states::Event::LongFall, Vec::new())?;
                }
                Ok(false)
            }
        }
    }

    pub(crate) fn move_toward(&mut self, pawn: ObjectId, destination: Vector, goal: Option<ObjectId>) -> Result<bool, Error> {
        self.move_toward_with(pawn, destination, goal, None)
    }

    pub(crate) fn move_toward_with_radius(&mut self, pawn: ObjectId, destination: Vector, goal: Option<ObjectId>, radius: f32) -> Result<bool, Error> {
        self.move_toward_with(pawn, destination, goal, Some(radius))
    }

    fn move_toward_with(&mut self, pawn: ObjectId, destination: Vector, goal: Option<ObjectId>, radius: Option<f32>) -> Result<bool, Error> {
        let Some(controller) = self.store.object_of(pawn, Prop::Controller) else { return Ok(false) };
        let goal = if self.store.flag_of(controller, Prop::bAdjusting) { None } else { goal };
        let location = self.store.vector(pawn, Prop::Location);
        let physics = self.store.physics_of(pawn);
        let mut direction = destination - location;
        match physics {
            Some(EPhysics::Walking) => direction[2] = 0.0,
            Some(EPhysics::Falling) if radius.is_some() => {
                let flat = Vector::new(direction[0], direction[1], 0.0).safe_normal();
                let accel = flat * self.store.float_of(pawn, Prop::AccelRate);
                self.set_vector(pawn, Prop::Acceleration, accel);
                return Ok(false);
            }
            Some(EPhysics::Falling) => return Ok(self.air_control(pawn, direction)),
            Some(EPhysics::Ladder) if radius.is_none() => {
                if let Some(ladder) = self.store.object_of(pawn, Prop::OnLadder) {
                    return self.climb_toward(pawn, ladder, direction, goal);
                }
            }
            _ => {}
        }
        if radius.is_none() {
            self.touch_pickup_target(pawn, controller, location)?;
        }
        let distance = direction.size();
        let fly = !self.store.flag_of(pawn, Prop::bCanStrafe) && matches!(physics, Some(EPhysics::Flying | EPhysics::Swimming));
        let to_goal = destination - location;
        let reached = match radius {
            Some(radius) => self.reached_destination_with_radius(pawn, to_goal, goal, radius),
            None => self.reached_destination(pawn, to_goal, goal),
        };
        if reached {
            if radius.is_some() && !fly {
                self.set_vector(pawn, Prop::Acceleration, Vector::ZERO);
            }
            if let Some(goal) = goal.filter(|&g| self.store.is_a(g, Kind::NavigationPoint)) {
                self.store.set(pawn, Prop::Anchor, Value::Object(Some(goal)));
            }
            self.event(controller, crate::states::Event::HitPathGoal, [Value::Object(goal), Value::Vector(destination)])?;
            return Ok(true);
        }
        let heading = if fly {
            self.store.rotator_of(pawn, Prop::Rotation).vector()
        } else if distance > 0.0 {
            let heading = direction * (1.0 / distance);
            match (radius, self.store.object_of(controller, Prop::CurrentPath)) {
                (None, Some(path)) => self.serpentine_heading(pawn, path, heading, destination, distance),
                _ => heading,
            }
        } else {
            direction
        };
        let accel_rate = self.store.float_of(pawn, Prop::AccelRate);
        let mut acceleration = self.store.vector(pawn, Prop::Acceleration);
        acceleration = if radius.is_some() || (acceleration[0] == 0.0 && acceleration[1] == 0.0) {
            heading * accel_rate
        } else {
            (acceleration * 0.8) + (heading * (accel_rate * 0.2))
        };
        let move_target = self.store.object_of(controller, Prop::MoveTarget);
        if !self.store.flag_of(controller, Prop::bAdjusting)
            && let Some(target) = move_target.filter(|&t| self.store.is_a(t, Kind::Pawn))
        {
            self.set_vector(pawn, Prop::Acceleration, acceleration);
            let reach = self.store.float_of(target, Prop::CollisionRadius) + self.store.float_of(pawn, Prop::CollisionRadius) + 0.8 * self.store.float_of(pawn, Prop::MeleeRange);
            return Ok(distance < reach);
        }
        let velocity = self.store.vector(pawn, Prop::Velocity);
        let speed = velocity.size();
        if !fly && speed > 100.0 {
            let velocity_dir = velocity * (1.0 / speed);
            let correction = (1.0 - velocity_dir.dot(heading)) * 0.2 * speed;
            acceleration -= (velocity_dir - heading) * correction;
        }
        self.set_vector(pawn, Prop::Acceleration, acceleration);
        if distance >= self.store.float_of(pawn, Prop::AvgPhysicsTime) * 1.4 * speed {
            return Ok(false);
        }
        let mut desired = self.store.float_of(pawn, Prop::DesiredSpeed);
        if !self.store.flag_of(pawn, Prop::bReducedSpeed) {
            desired *= 0.51;
            self.store.set(pawn, Prop::bReducedSpeed, Value::Bool(true));
        }
        if speed > 0.0 {
            desired = desired.min(200.0 / speed);
        }
        self.store.set(pawn, Prop::DesiredSpeed, Value::Float(desired));
        Ok(fly)
    }

    fn air_control(&mut self, pawn: ObjectId, direction: Vector) -> bool {
        let Some(volume) = self.store.object_of(pawn, Prop::PhysicsVolume) else { return false };
        let default_gravity = match self.store.object(volume).class.and_then(|c| self.store.default_value(c, Prop::Gravity)) {
            Some(Value::Vector(gravity)) => gravity[2],
            _ => 0.0,
        };
        if self.store.vector(volume, Prop::Gravity)[2] <= default_gravity * AIR_CONTROL_GRAVITY_SHARE {
            return false;
        }
        let flat = Vector::new(direction[0], direction[1], 0.0).safe_normal();
        self.set_vector(pawn, Prop::Acceleration, flat * self.store.float_of(pawn, Prop::AccelRate));
        self.store.vector(pawn, Prop::Velocity)[2] < 0.0 && direction[2] > FALLING_GIVE_UP_RISE
    }

    fn climb_toward(&mut self, pawn: ObjectId, ladder: ObjectId, direction: Vector, goal: Option<ObjectId>) -> Result<bool, Error> {
        if self.reached_destination(pawn, direction, goal) {
            self.set_vector(pawn, Prop::Acceleration, Vector::ZERO);
            if let Some(goal) = goal.filter(|&g| self.store.is_a(g, Kind::NavigationPoint)) {
                self.store.set(pawn, Prop::Anchor, Value::Object(Some(goal)));
            }
            return Ok(true);
        }
        let heading = direction.safe_normal();
        self.set_vector(pawn, Prop::Acceleration, heading);
        let climb = self.store.vector(ladder, Prop::ClimbDir) + self.store.vector(ladder, Prop::LookDir);
        let steps_off = goal.is_some_and(|g| {
            self.store.object_of(g, Prop::PhysicsVolume) != Some(ladder)
                && heading.dot(climb) > 0.0
                && self.store.vector(g, Prop::Location)[2] < self.store.vector(pawn, Prop::Location)[2]
        });
        if steps_off {
            self.set_physics(pawn, EPhysics::Falling, None)?;
        }
        self.set_vector(pawn, Prop::Acceleration, heading * self.store.float_of(pawn, Prop::LadderSpeed));
        Ok(false)
    }

    fn touch_pickup_target(&mut self, pawn: ObjectId, controller: ObjectId, location: Vector) -> Result<(), Error> {
        let Some(target) = self.store.object_of(controller, Prop::MoveTarget).filter(|&t| self.store.is_a(t, Kind::Pickup)) else { return Ok(()) };
        let offset = location - self.store.vector(target, Prop::Location);
        let radius = self.store.float_of(pawn, Prop::CollisionRadius);
        if offset[2].abs() < self.store.float_of(pawn, Prop::CollisionHeight) && offset[0] * offset[0] + offset[1] * offset[1] < radius * radius {
            self.event(target, crate::states::Event::Touch, [Value::Object(Some(pawn))])?;
        }
        Ok(())
    }

    pub(crate) fn adjust_from_wall(&mut self, controller: ObjectId, hit_normal: Vector, wall: ObjectId) -> Result<(), Error> {
        let moving = self.script.states.of(controller).and_then(|s| s.latent_move).is_some_and(|m| matches!(m, LatentMove::MoveTo | LatentMove::MoveToward));
        if !moving || !self.store.is_a(controller, Kind::AIController) || !self.store.flag_of(controller, Prop::bAdjustFromWalls) {
            return Ok(());
        }
        let Some(pawn) = self.store.object_of(controller, Prop::Pawn) else { return Ok(()) };
        let target = self.store.object_of(controller, Prop::MoveTarget);
        if let Some(target) = target.filter(|&t| self.store.is_a(wall, Kind::Mover) && self.has_level_geometry(t, wall)) {
            let prepared = self.store.is_a(target, Kind::NavigationPoint)
                && self.event_bool(target, crate::states::Event::SuggestMovePreparation, [Value::Object(Some(pawn))])?;
            if !prepared {
                self.event(controller, crate::states::Event::NotifyHitMover, [Value::Vector(hit_normal), Value::Object(Some(wall))])?;
            }
            return Ok(());
        }
        if !self.store.flag_of(controller, Prop::bAdjusting) {
            let side = self.store.vector(pawn, Prop::SerpentineDir) * (-1.0);
            self.set_vector(pawn, Prop::SerpentineDir, side);
            if self.pick_wall_adjust(controller, hit_normal)? {
                return Ok(());
            }
        }
        self.store.set(controller, Prop::MoveTimer, Value::Float(-1.0));
        Ok(())
    }

    fn has_level_geometry(&self, actor: ObjectId, other: ObjectId) -> bool {
        if !self.store.is_a(actor, Kind::Door) {
            return actor == other && self.store.flag_of(actor, Prop::bWorldGeometry);
        }
        let mut mover = self.store.object_of(actor, Prop::MyDoor);
        for _ in 0..MAX_FOLLOWERS {
            match mover {
                Some(m) if m == other => return true,
                Some(m) => mover = self.store.object_of(m, Prop::Follower),
                None => return false,
            }
        }
        false
    }

    pub(crate) fn level_geometry(&self, actor: ObjectId) -> Option<ObjectId> {
        if self.store.is_a(actor, Kind::Door) {
            return self.store.object_of(actor, Prop::MyDoor);
        }
        self.store.flag_of(actor, Prop::bWorldGeometry).then_some(actor)
    }

    pub(crate) fn reached_destination(&self, pawn: ObjectId, direction: Vector, goal: Option<ObjectId>) -> bool {
        let height = self.store.float_of(pawn, Prop::CollisionHeight);
        let radius = self.store.float_of(pawn, Prop::CollisionRadius);
        let default_height = self.store.object(pawn).class.and_then(|c| self.store.default_value(c, Prop::CollisionHeight)).as_ref().map_or(height, float);
        let (mut up, mut down, mut reach) = (2.0 * default_height - height, height, radius);
        if let Some(goal) = goal {
            let goal_height = self.store.float_of(goal, Prop::CollisionHeight);
            let goal_radius = self.store.float_of(goal, Prop::CollisionRadius);
            if self.store.is_a(goal, Kind::NavigationPoint) {
                up = up.max(goal_height + 2.0 - height + crate::physics::MAX_STEP_HEIGHT);
                down = down.max(height + 2.0 + crate::physics::MAX_STEP_HEIGHT - goal_height);
                reach = goal_radius + radius;
            } else if self.store.is_a(goal, Kind::Pawn) {
                up = up.max(goal_height);
                down = down.max(goal_height);
                let melee = self.store.float_of(pawn, Prop::MeleeRange).min(radius * 1.5);
                reach = (radius + melee + goal_radius) * 1.5;
            } else {
                up += goal_height;
                down += goal_height;
                if self.store.flag_of(goal, Prop::bBlockActors) {
                    reach = goal_radius + radius;
                }
            }
            reach += self.store.float_of(pawn, Prop::DestinationOffset);
        }
        within(direction, reach, up, down)
    }

    fn poll_adjust(&mut self, controller: ObjectId, step: impl Fn(&mut Self, Vector) -> Result<bool, Error>) -> Result<bool, Error> {
        if !self.store.flag_of(controller, Prop::bAdjusting) {
            return Ok(false);
        }
        let target = self.store.vector(controller, Prop::AdjustLoc);
        let adjusting = !step(self, target)?;
        self.store.set(controller, Prop::bAdjusting, Value::Bool(adjusting));
        Ok(adjusting)
    }

    fn turned_to_desired(&self, pawn: ObjectId) -> bool {
        let yaw = (self.store.rotator_of(pawn, Prop::DesiredRotation).yaw - (self.store.rotator_of(pawn, Prop::Rotation).yaw & 0xffff)).abs();
        !(2000..=63535).contains(&yaw)
    }

    fn reached_destination_with_radius(&self, pawn: ObjectId, direction: Vector, goal: Option<ObjectId>, radius: f32) -> bool {
        let height = self.store.float_of(pawn, Prop::CollisionHeight);
        let (threshold, reach) = match goal {
            None => (height + radius, radius),
            Some(goal) => (height + self.store.float_of(goal, Prop::CollisionHeight), radius + self.store.float_of(pawn, Prop::DestinationOffset)),
        };
        within(direction, reach, threshold, threshold)
    }

    pub(crate) fn controller_tick(&mut self, controller: ObjectId, delta: f32) -> Result<(), Error> {
        self.controller_sight(controller, delta)?;
        if self.store.is_deleted(controller) {
            return Ok(());
        }
        let Some(pawn) = self.store.object_of(controller, Prop::Pawn).filter(|&p| !self.store.is_deleted(p)) else { return Ok(()) };
        if self.store.flag_of(pawn, Prop::bRotateToDesired) {
            let focus = self.store.object_of(controller, Prop::Focus);
            let focal_point = self.store.vector(controller, Prop::FocalPoint);
            self.rotate_toward(pawn, focus, focal_point);
        }
        let rotation = self.store.rotator_of(pawn, Prop::Rotation);
        self.store.set(controller, Prop::Rotation, Value::Rotator(rotation));
        Ok(())
    }

    fn rotate_toward(&mut self, pawn: ObjectId, focus: Option<ObjectId>, focal_point: Vector) {
        let physics = self.store.physics_of(pawn);
        if physics == Some(EPhysics::Spider) {
            return;
        }
        if !self.store.flag_of(pawn, Prop::bCanStrafe) && matches!(physics, Some(EPhysics::Flying | EPhysics::Swimming)) {
            let ahead = self.store.rotator_of(pawn, Prop::Rotation).vector() * self.store.float_of(pawn, Prop::AccelRate);
            self.set_vector(pawn, Prop::Acceleration, ahead);
        }
        let point = focus.map_or(focal_point, |f| self.store.vector(f, Prop::Location));
        let mut desired = (point - self.store.vector(pawn, Prop::Location)).rotation();
        desired.yaw &= 0xffff;
        let toward_pawn = self.store.object_of(pawn, Prop::Controller).and_then(|c| self.store.object_of(c, Prop::MoveTarget)).is_some_and(|t| self.store.is_a(t, Kind::Pawn));
        if physics == Some(EPhysics::Walking) && !toward_pawn {
            desired.pitch = 0;
        }
        self.store.set(pawn, Prop::DesiredRotation, Value::Rotator(desired));
    }
}

fn within(direction: Vector, reach: f32, up: f32, down: f32) -> bool {
    if direction[0] * direction[0] + direction[1] * direction[1] > reach * reach {
        return false;
    }
    let threshold = if direction[2] > 0.0 { up } else { down };
    direction[2].abs() <= threshold
}
