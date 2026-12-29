use p2_math::Vector;
use crate::enums::EPhysics;
use crate::native_id::group;
use crate::interp::{float, int};
use crate::natives::{bool_arg, given, object_arg, optional_float, vec3};
use crate::{Error, LoaderRef, ObjectId, Value, Vm, Kind};
use crate::classes;

const DEFAULT_TARGET_RADIUS: f32 = 50.0;
const PAWN_TARGET_MOVE_TIMER: f32 = 1.2;
const MOVER_WAIT_SECONDS: f32 = 2.0;
const LANDING_WAIT_SECONDS: f32 = 4.0;
const CLEARED_SERPENTINE_TIME: f32 = 999.0;
const STEADY_SERPENTINE_TIME: f32 = 9999.0;
const AIR_CONTROL_GRAVITY_SHARE: f32 = 0.9;
const FALLING_GIVE_UP_RISE: f32 = 96.0;
const MAX_FOLLOWERS: usize = 64;
const SLOPE_RISE_SPAN: f32 = 2.0;
const SLOPE_PROBE_DEPTH: f32 = 6.0;
const SLOPE_MAX_FLOOR_Z: f32 = 0.95;
const SLOPE_MIN_FLOOR_Z: f64 = 0.7;
const SLOPE_GOAL_ROOM: f32 = 15.0;
const ENGINE: &str = "Engine";
const NAVIGATION_POINT: &str = "NavigationPoint";
const NO_RADIUS_MOVE_PAWN: &str = "ERROR--AFPSController::execMoveTowardWithRadius::PAWN NOT A AFPSPawn!";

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

const SLEEP_LATENT: i32 = 384;
const FINISH_ANIM_LATENT: i32 = 385;
const FINISH_INTERPOLATION_LATENT: i32 = 302;

fn latent_action(movement: Option<LatentMove>, finish_anim: bool, finish_interpolation: bool, sleep: Option<f32>) -> i32 {
    match movement {
        Some(movement) => movement.number(),
        None if finish_anim => FINISH_ANIM_LATENT,
        None if finish_interpolation => FINISH_INTERPOLATION_LATENT,
        None if sleep.is_some() => SLEEP_LATENT,
        None => 0,
    }
}

impl<L: LoaderRef> Vm<L> {
    #[expect(clippy::too_many_lines, reason = "one dispatch over the movement natives; each arm is short")]
    pub(crate) fn move_native(&mut self, native: group::Move, this: ObjectId, args: &[Value]) -> Result<Option<Value>, Error> {
        let pawn = self.store.read_or(this, classes::Controller::Pawn, None);
        match native {
            group::Move::ReachedDestination => {
                let goal = object_arg(args, 0);
                let reached = goal.is_some_and(|goal| {
                    let location = self.store.vector(this, classes::Actor::Location);
                    let direction = self.store.vector(goal, classes::Actor::Location) - location;
                    self.reached_destination(this, location, direction, Some(goal))
                });
                return Ok(Some(Value::Bool(reached)));
            }
            group::Move::InLatentExecution => {
                let number = args.first().map_or(0, int);
                let current = self.script.states.of(this).map_or(0, |s| latent_action(s.latent_move, s.finish_anim.is_some(), s.finish_interpolation.is_some(), s.sleep));
                return Ok(Some(Value::Bool(current == number)));
            }
            group::Move::MoveTo | group::Move::MoveToWithRadius => {
                let Some(original) = pawn else {
                    if native == group::Move::MoveToWithRadius {
                        self.diagnostics.log.push(NO_RADIUS_MOVE_PAWN.to_owned());
                    }
                    return Ok(None);
                };
                let radius_version = native == group::Move::MoveToWithRadius;
                let destination = vec3(args.first());
                let focus = object_arg(args, 1);
                let (radius, speed, walk) = match radius_version {
                    true => (optional_float(args, 2, DEFAULT_TARGET_RADIUS), optional_float(args, 3, 1.0), bool_arg(args, 4)),
                    false => (0.0, optional_float(args, 2, 1.0), bool_arg(args, 3)),
                };
                let Some(pawn) = self.set_walking(this, original, walk)? else { return Ok(None) };
                self.store.set(this, classes::Controller::MoveTarget, Value::Object(None));
                self.store.set(pawn, classes::Pawn::bReducedSpeed, Value::Bool(false));
                self.store.set(pawn, classes::Pawn::DesiredSpeed, Value::Float(self.desired_speed(pawn, speed)));
                self.store.set(pawn, classes::Pawn::DestinationOffset, Value::Float(0.0));
                self.store.set(pawn, classes::Pawn::NextPathRadius, Value::Float(0.0));
                self.store.set(this, classes::Controller::Focus, Value::Object(focus));
                if radius_version {
                    let timer = self.store.read_or(original, classes::FPSPawn::PathCheckTimePoint, 0.0);
                    self.store.set(this, classes::Controller::MoveTimer, Value::Float(timer));
                    self.store.set(this, classes::FPSController::TargetRadius, Value::Float(radius));
                } else {
                    let distance = (destination - self.store.vector(pawn, classes::Actor::Location)).size();
                    self.set_move_timer(pawn, this, distance);
                }
                self.store.set_vector(this, classes::Controller::Destination, destination);
                if focus.is_none() {
                    self.store.set_vector(this, classes::Controller::FocalPoint, destination);
                }
                self.store.set(this, classes::Controller::bAdvancedTactics, Value::Bool(false));
                let action = if radius_version { LatentMove::MoveToWithRadius } else { LatentMove::MoveTo };
                self.start_move(this, pawn, destination, action);
                self.move_toward(if radius_version { original } else { pawn }, destination, None, radius_version.then_some(radius))?;
            }
            group::Move::MoveToward | group::Move::MoveTowardWithRadius => {
                let (Some(target), Some(original)) = (object_arg(args, 0), pawn) else { return Ok(None) };
                let radius_version = native == group::Move::MoveTowardWithRadius;
                let focus = if given(args, 1) { object_arg(args, 1) } else { Some(target) };
                let first = usize::from(radius_version);
                let radius = if radius_version { optional_float(args, 2, DEFAULT_TARGET_RADIUS) } else { 0.0 };
                let speed = optional_float(args, 2 + first, 1.0);
                let offset = optional_float(args, 3 + first, 0.0);
                let strafing = bool_arg(args, 4 + first);
                let Some(pawn) = self.set_walking(this, original, bool_arg(args, 5 + first))? else { return Ok(None) };
                self.store.set(pawn, classes::Pawn::bReducedSpeed, Value::Bool(false));
                self.store.set(pawn, classes::Pawn::DesiredSpeed, Value::Float(self.desired_speed(pawn, speed)));
                self.store.set(this, classes::Controller::MoveTarget, Value::Object(Some(target)));
                self.store.set(this, classes::Controller::Focus, Value::Object(focus));
                let destination = self.store.vector(target, classes::Actor::Location);
                if radius_version {
                    let timer = self.store.read_or(original, classes::FPSPawn::PathCheckTimeActor, 0.0);
                    self.store.set(this, classes::Controller::MoveTimer, Value::Float(timer));
                    self.store.set(this, classes::FPSController::TargetRadius, Value::Float(radius));
                } else if self.store.is_a(target, Kind::Pawn) {
                    self.store.set(this, classes::Controller::MoveTimer, Value::Float(PAWN_TARGET_MOVE_TIMER));
                } else {
                    let distance = (destination - self.store.vector(pawn, classes::Actor::Location)).size();
                    self.set_move_timer(pawn, this, distance);
                }
                self.store.set_vector(this, classes::Controller::Destination, destination);
                self.store.set(this, classes::Controller::bAdvancedTactics, Value::Bool(strafing));
                let action = if radius_version { LatentMove::MoveTowardWithRadius } else { LatentMove::MoveToward };
                self.start_move(this, pawn, destination, action);
                let mut destination_offset = 0.0;
                let mut moving = pawn;
                if self.store.is_a(target, Kind::NavigationPoint) {
                    if self.store.read_or(target, classes::NavigationPoint::bSpecialMove, false) {
                        self.event(target, crate::states::Event::SuggestMovePreparation, [Value::Object(Some(pawn))])?;
                        let Some(current) = self.store.read_or(this, classes::Controller::Pawn, None) else { return Ok(None) };
                        moving = current;
                    }
                    self.take_current_path(this, moving, target)?;
                    let Some(current) = self.store.read_or(this, classes::Controller::Pawn, None) else { return Ok(None) };
                    moving = current;
                    let straight = self.store.read_or(target, classes::NavigationPoint::bNeverUseStrafing, false) || self.store.read_or(target, classes::NavigationPoint::bForceNoStrafing, false);
                    if !radius_version && !straight {
                        if let Some(path) = self.store.read_or(this, classes::Controller::CurrentPath, None) {
                            self.set_up_serpentine(moving, path);
                        }
                        if self.store.read_or(this, classes::Controller::RouteGoal, None) != Some(target) {
                            let room = (self.store.read_or(moving, classes::Pawn::NextPathRadius, 0.0) - self.store.read_or(moving, classes::Actor::CollisionRadius, 0.0)).max(0.0);
                            destination_offset = (self.rng.frand() * 0.3 + 0.7) * room;
                        }
                    }
                }
                if offset != 0.0 {
                    destination_offset = offset;
                }
                self.store.set(moving, classes::Pawn::DestinationOffset, Value::Float(destination_offset));
                self.store.set(moving, classes::Pawn::NextPathRadius, Value::Float(0.0));
                if !self.store.read_or(this, classes::Controller::bPreparingMove, false) {
                    let destination = self.store.vector(this, classes::Controller::Destination);
                    let goal = self.store.read_or(this, classes::Controller::MoveTarget, None);
                    let radius = radius_version.then(|| self.store.read_or(this, classes::FPSController::TargetRadius, radius));
                    self.move_toward(if radius_version { original } else { moving }, destination, goal, radius)?;
                }
            }
            group::Move::FinishRotation => self.latent_wait(LatentMove::FinishRotation),
            group::Move::EndClimbLadder => self.end_climb_ladder(this, pawn),
            group::Move::StopWaiting => self.stop_waiting(this),
            group::Move::FindStairRotation => {
                let pitch = self.find_stair_rotation(this, pawn, optional_float(args, 0, 0.0));
                return Ok(Some(Value::Int(pitch)));
            }
            group::Move::WaitToSeeEnemy => {
                if let (Some(_), Some(enemy)) = (pawn, self.store.read_or(this, classes::Controller::Enemy, None)) {
                    self.store.set(this, classes::Controller::Focus, Value::Object(Some(enemy)));
                    self.latent_wait(LatentMove::WaitToSeeEnemy);
                }
            }
            group::Move::EAdjustJump => {
                let Some(pawn) = pawn else { return Ok(Some(Value::Vector(Vector::ZERO))) };
                let to = self.store.vector(this, classes::Controller::Destination) - self.store.vector(pawn, classes::Actor::Location);
                let (jump_z, ground_speed) = (self.store.read_or(pawn, classes::Pawn::JumpZ, 0.0), self.store.read_or(pawn, classes::Pawn::GroundSpeed, 0.0));
                let gravity_z = self.gravity_of(pawn).z;
                let velocity = crate::movement_natives::suggest_jump_velocity(to, optional_float(args, 1, 0.0), optional_float(args, 0, 0.0), jump_z, ground_speed, gravity_z);
                return Ok(Some(Value::Vector(velocity)));
            }
            group::Move::WaitForLanding => {
                self.store.set(this, classes::Actor::LatentFloat, Value::Float(LANDING_WAIT_SECONDS));
                if pawn.is_some_and(|p| self.store.physics_of(p) == Some(EPhysics::Falling)) {
                    self.latent_wait(LatentMove::WaitForLanding);
                }
            }
        }
        Ok(None)
    }

    fn latent_wait(&mut self, action: LatentMove) {
        self.script.latent.sleep = Some(0.0);
        self.script.latent.movement = Some(action);
    }

    fn start_move(&mut self, controller: ObjectId, pawn: ObjectId, destination: Vector, action: LatentMove) {
        if let Some(state) = self.script.states.of_mut(controller) {
            state.latent_move = Some(action);
        }
        self.latent_wait(action);
        self.store.set(controller, classes::Controller::bAdjusting, Value::Bool(false));
        self.store.set(controller, classes::Controller::CurrentPath, Value::Object(None));
        self.store.set_vector(controller, classes::Controller::AdjustLoc, destination);
        self.clear_serpentine(pawn);
    }

    fn clear_serpentine(&mut self, pawn: ObjectId) {
        self.store.set(pawn, classes::Pawn::SerpentineTime, Value::Float(CLEARED_SERPENTINE_TIME));
        self.store.set(pawn, classes::Pawn::SerpentineDist, Value::Float(0.0));
    }

    fn take_current_path(&mut self, controller: ObjectId, pawn: ObjectId, target: ObjectId) -> Result<(), Error> {
        let Some(anchor) = self.store.read_or(pawn, classes::Pawn::Anchor, None).filter(|_| self.valid_anchor(pawn)) else { return Ok(()) };
        let path = self.store.objects_of(anchor, classes::NavigationPoint::PathList).flatten().find(|&spec| self.store.read_or(spec, classes::ReachSpec::End, None) == Some(target));
        self.store.set(controller, classes::Controller::CurrentPath, Value::Object(path));
        let Some(path) = path else { return Ok(()) };
        if self.store.read_or(path, classes::ReachSpec::bForced, false) && self.store.read_or(target, classes::NavigationPoint::bSpecialForced, false) {
            self.event(target, crate::states::Event::SuggestMovePreparation, [Value::Object(Some(pawn))])?;
        } else if !self.path_fits(path, pawn) {
            self.event(controller, crate::states::Event::PrepareForMove, [Value::Object(Some(target)), Value::Object(Some(path))])?;
        }
        Ok(())
    }

    fn path_fits(&self, path: ObjectId, pawn: ObjectId) -> bool {
        let size = |name: crate::native::Field<i32>| self.store.read_or(path, name, 0.0);
        let moves = crate::nav::move_flags(&self.store, pawn);
        let needs = self.store.read_or(path, classes::ReachSpec::reachFlags, 0);
        size(classes::ReachSpec::CollisionRadius) >= self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0).trunc()
            && size(classes::ReachSpec::CollisionHeight) >= self.store.read_or(pawn, classes::Actor::CollisionHeight, 0.0).trunc()
            && (needs & moves) == needs
            && self.store.read_or(pawn, classes::Pawn::MaxFallSpeed, 0.0).trunc() >= size(classes::ReachSpec::MaxLandingVelocity)
    }

    fn set_up_serpentine(&mut self, pawn: ObjectId, path: ObjectId) {
        let radius = self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0);
        let direction = self.store.vector(pawn, classes::Actor::Velocity).safe_normal();
        let room = self.store.read_or(path, classes::ReachSpec::CollisionRadius, 0.0) - radius;
        let room = if room < 0.0 { 0.0 } else { room.min(radius * 4.0) };
        let mut width = (self.rng.frand() + 0.5) * room;
        let along = match (self.store.read_or(path, classes::ReachSpec::Start, None), self.store.read_or(path, classes::ReachSpec::End, None)) {
            (Some(start), Some(end)) => (self.store.vector(end, classes::Actor::Location) - self.store.vector(start, classes::Actor::Location)).safe_normal(),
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
        self.store.set(pawn, classes::Pawn::SerpentineTime, Value::Float(time));
        self.store.set_vector(pawn, classes::Pawn::SerpentineDir, direction);
        self.store.set(pawn, classes::Pawn::SerpentineDist, Value::Float(width));
    }

    fn start_new_serpentine(&mut self, pawn: ObjectId, path: ObjectId, along: Vector, start: Vector) {
        let mut side = Vector::new(along[1], -along[0], along[2]);
        if side.dot(self.store.vector(pawn, classes::Actor::Location) - start) > 0.0 {
            side *= -1.0;
        }
        let room = self.store.read_or(path, classes::ReachSpec::CollisionRadius, 0.0);
        let radius = self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0);
        let tactics = self.store.read_or(pawn, classes::Pawn::Controller, None).is_some_and(|c| self.store.read_or(c, classes::Controller::bAdvancedTactics, false));
        let (time, width) = if tactics {
            if self.rng.frand() >= 0.2 {
                let forced = (radius * 4.0 / room).min(1.0);
                (0.0, (room - radius) * (self.rng.frand() * (1.0 - forced) + forced))
            } else {
                (self.rng.frand() * 0.4 + 0.1, self.store.read_or(pawn, classes::Pawn::SerpentineDist, 0.0))
            }
        } else {
            let width = self.rng.frand();
            if self.rng.frand() < 0.4 {
                side *= -1.0;
            }
            (STEADY_SERPENTINE_TIME, width * (room - radius).max(0.0))
        };
        self.store.set_vector(pawn, classes::Pawn::SerpentineDir, side);
        self.store.set(pawn, classes::Pawn::SerpentineTime, Value::Float(time));
        self.store.set(pawn, classes::Pawn::SerpentineDist, Value::Float(width));
    }

    fn serpentine_heading(&mut self, pawn: ObjectId, path: ObjectId, mut heading: Vector, destination: Vector, distance: f32) -> Vector {
        let Some(start) = self.store.read_or(path, classes::ReachSpec::Start, None).map(|s| self.store.vector(s, classes::Actor::Location)) else { return heading };
        let along = (destination - start).safe_normal();
        let location = self.store.vector(pawn, classes::Actor::Location);
        let aside = location - (start + along * along.dot(location - start));
        let time = self.store.read_or(pawn, classes::Pawn::SerpentineTime, 0.0);
        if time > 0.0 {
            let time = time - self.store.read_or(pawn, classes::Pawn::AvgPhysicsTime, 0.0);
            self.store.set(pawn, classes::Pawn::SerpentineTime, Value::Float(time));
            let width = self.store.read_or(pawn, classes::Pawn::SerpentineDist, 0.0);
            if time <= 0.0 {
                self.start_new_serpentine(pawn, path, along, start);
            } else if width > 0.0 && width * 2.0 > distance {
                self.clear_serpentine(pawn);
            } else if width > 0.0 {
                let side = self.store.vector(pawn, classes::Pawn::SerpentineDir);
                heading = if aside.size_squared() < width * width || side.dot(aside) <= 0.0 {
                    (heading + side * 0.2).safe_normal()
                } else {
                    (destination - location + side * width).safe_normal()
                };
            }
        }
        if self.store.read_or(pawn, classes::Pawn::SerpentineTime, 0.0) <= 0.0 {
            let width = self.store.read_or(pawn, classes::Pawn::SerpentineDist, 0.0);
            let side = self.store.vector(pawn, classes::Pawn::SerpentineDir);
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

    fn set_walking(&mut self, controller: ObjectId, pawn: ObjectId, walk: bool) -> Result<Option<ObjectId>, Error> {
        if walk == self.store.read_or(pawn, classes::Pawn::bIsWalking, false) {
            return Ok(Some(pawn));
        }
        self.event(pawn, crate::states::Event::SetWalking, [Value::Bool(walk)])?;
        // The radius variants keep the original pawn only for the timer and first step.
        Ok(self.store.read_or(controller, classes::Controller::Pawn, None))
    }

    fn desired_speed(&self, pawn: ObjectId, speed: f32) -> f32 {
        let max = self.store.read_or(pawn, classes::Pawn::MaxDesiredSpeed, 0.0);
        if max < 0.0 { 0.0 } else { speed.min(max) }
    }

    fn set_move_timer(&mut self, pawn: ObjectId, controller: ObjectId, distance: f32) {
        let desired = self.store.read_or(pawn, classes::Pawn::DesiredSpeed, 0.0);
        let timer = if desired == 0.0 {
            0.5
        } else {
            let walking = self.store.read_or(pawn, classes::Pawn::bIsWalking, false) || self.store.read_or(pawn, classes::Pawn::bIsCrouched, false);
            let factor = if walking { 2.0_f32.max(1.0 / self.store.read_or(pawn, classes::Pawn::WalkingPct, 0.0)) } else { 2.0 };
            factor * distance / (self.max_speed(pawn) * desired) + 1.0
        };
        let waits_for_mover = self.store.read_or(controller, classes::Controller::bPreparingMove, false) && self.store.read_or(controller, classes::Controller::PendingMover, None).is_some();
        let timer = if waits_for_mover { timer + MOVER_WAIT_SECONDS } else { timer };
        self.store.set(controller, classes::Controller::MoveTimer, Value::Float(timer));
    }

    pub(crate) fn poll_latent_move(&mut self, controller: ObjectId, action: LatentMove, delta: f32) -> Result<bool, Error> {
        let pawn = self.store.read_or(controller, classes::Controller::Pawn, None);
        let timed_out = self.store.read_or(controller, classes::Controller::MoveTimer, 0.0) < 0.0;
        match action {
            LatentMove::MoveTo | LatentMove::MoveToWithRadius => {
                let Some(pawn) = pawn.filter(|_| !timed_out) else { return Ok(true) };
                let radius = (action == LatentMove::MoveToWithRadius).then(|| self.store.read_or(controller, classes::FPSController::TargetRadius, 0.0));
                let step = |vm: &mut Self, to: Vector| vm.move_toward(pawn, to, None, radius);
                if self.poll_adjust(controller, step)? {
                    return Ok(false);
                }
                step(self, self.store.vector(controller, classes::Controller::Destination))
            }
            LatentMove::MoveToward | LatentMove::MoveTowardWithRadius => {
                let target = self.store.read_or(controller, classes::Controller::MoveTarget, None);
                let (Some(target), Some(pawn)) = (target, pawn) else { return Ok(true) };
                if timed_out {
                    return Ok(true);
                }
                if self.store.read_or(controller, classes::Controller::bPreparingMove, false) {
                    return Ok(false);
                }
                let radius = (action == LatentMove::MoveTowardWithRadius).then(|| self.store.read_or(controller, classes::FPSController::TargetRadius, 0.0));
                if self.poll_adjust(controller, |vm: &mut Self, to: Vector| vm.move_toward(pawn, to, Some(target), radius))? {
                    return Ok(false);
                }
                let Some(target) = self.store.read_or(controller, classes::Controller::MoveTarget, None) else { return Ok(false) };
                let mut destination = self.store.vector(target, classes::Actor::Location);
                match self.store.physics_of(pawn) {
                    Some(EPhysics::Flying) if self.store.is_a(target, Kind::Pawn) => destination[2] += 0.7 * self.store.read_or(target, classes::Actor::CollisionHeight, 0.0),
                    Some(EPhysics::Spider) => destination -= self.store.vector(pawn, classes::Pawn::Floor) * self.store.read_or(target, classes::Actor::CollisionRadius, 0.0),
                    _ => {}
                }
                self.store.set_vector(controller, classes::Controller::Destination, destination);
                let desired = self.store.read_or(pawn, classes::Pawn::DesiredSpeed, 0.0);
                let done = self.move_toward(pawn, destination, Some(target), radius)?;
                if let Some(target) = self.store.read_or(controller, classes::Controller::MoveTarget, None) {
                    let location = self.store.vector(target, classes::Actor::Location);
                    self.store.set_vector(controller, classes::Controller::Destination, location);
                    if self.store.is_a(target, Kind::Pawn) {
                        self.store.set(pawn, classes::Pawn::DesiredSpeed, Value::Float(desired));
                        let in_water = self.store.read_or(target, classes::Actor::PhysicsVolume, None).is_some_and(|v| self.store.read_or(v, classes::PhysicsVolume::bWaterVolume, false));
                        if in_water && !self.store.read_or(pawn, classes::Pawn::bCanSwim, false) {
                            self.store.set(controller, classes::Controller::MoveTimer, Value::Float(-1.0));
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
                let (Some(pawn), Some(_)) = (pawn, self.store.read_or(controller, classes::Controller::Enemy, None)) else { return Ok(true) };
                let now = self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0));
                if now - self.store.read_or(controller, classes::Controller::LastSeenTime, 0.0) > 0.1 {
                    return Ok(false);
                }
                Ok(self.turned_to_desired(pawn))
            }
            LatentMove::WaitForLanding => {
                if pawn.is_some_and(|p| self.store.physics_of(p) != Some(EPhysics::Falling)) {
                    return Ok(true);
                }
                let left = self.store.read_or(controller, classes::Actor::LatentFloat, 0.0) - delta;
                self.store.set(controller, classes::Actor::LatentFloat, Value::Float(left));
                if left < 0.0 {
                    self.event(controller, crate::states::Event::LongFall, Vec::new())?;
                }
                Ok(false)
            }
        }
    }

    fn move_toward(&mut self, pawn: ObjectId, destination: Vector, goal: Option<ObjectId>, radius: Option<f32>) -> Result<bool, Error> {
        let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) else { return Ok(false) };
        let goal = if self.store.read_or(controller, classes::Controller::bAdjusting, false) { None } else { goal };
        let location = self.store.vector(pawn, classes::Actor::Location);
        let physics = self.store.physics_of(pawn);
        let mut direction = destination - location;
        match physics {
            Some(EPhysics::Walking) => direction[2] = 0.0,
            Some(EPhysics::Falling) => return Ok(self.air_control(pawn, direction)),
            Some(EPhysics::Ladder) => {
                if let Some(ladder) = self.store.read_or(pawn, classes::Pawn::OnLadder, None) {
                    return self.climb_toward(pawn, ladder, direction, goal, radius);
                }
            }
            _ => {}
        }
        self.touch_pickup_target(pawn, controller, location)?;
        let distance = direction.size();
        let fly = !self.store.read_or(pawn, classes::Pawn::bCanStrafe, false) && matches!(physics, Some(EPhysics::Flying | EPhysics::Swimming));
        if self.reached_goal(pawn, destination - location, goal, radius) {
            if radius.is_some() && !fly {
                self.store.set_vector(pawn, classes::Actor::Acceleration, Vector::ZERO);
            }
            if let Some(goal) = goal.filter(|&g| self.store.is_a(g, Kind::NavigationPoint)) {
                self.store.set(pawn, classes::Pawn::Anchor, Value::Object(Some(goal)));
            }
            self.event(controller, crate::states::Event::HitPathGoal, [Value::Object(goal), Value::Vector(destination)])?;
            return Ok(true);
        }
        let heading = if fly {
            self.store.rotator_of(pawn, classes::Actor::Rotation).vector()
        } else if distance > 0.0 {
            let heading = direction * (1.0 / distance);
            match self.store.read_or(controller, classes::Controller::CurrentPath, None) {
                Some(path) => self.serpentine_heading(pawn, path, heading, destination, distance),
                None => heading,
            }
        } else {
            direction
        };
        let accel_rate = self.store.read_or(pawn, classes::Pawn::AccelRate, 0.0);
        let mut acceleration = self.store.vector(pawn, classes::Actor::Acceleration);
        acceleration = if radius.is_some() || (acceleration[0] == 0.0 && acceleration[1] == 0.0) {
            heading * accel_rate
        } else {
            (acceleration * 0.8) + (heading * (accel_rate * 0.2))
        };
        let move_target = self.store.read_or(controller, classes::Controller::MoveTarget, None);
        let chased = if radius.is_some() { Kind::FPSPawn } else { Kind::Pawn };
        if !self.store.read_or(controller, classes::Controller::bAdjusting, false)
            && let Some(target) = move_target.filter(|&t| self.store.is_a(t, chased))
        {
            self.store.set_vector(pawn, classes::Actor::Acceleration, acceleration);
            let reach = self.store.read_or(target, classes::Actor::CollisionRadius, 0.0) + self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0) + 0.8 * self.store.read_or(pawn, classes::Pawn::MeleeRange, 0.0);
            return Ok(distance < reach);
        }
        let velocity = self.store.vector(pawn, classes::Actor::Velocity);
        let speed = velocity.size();
        if !fly && speed > 100.0 {
            let velocity_dir = velocity * (1.0 / speed);
            let correction = (1.0 - velocity_dir.dot(heading)) * 0.2 * speed;
            acceleration -= (velocity_dir - heading) * correction;
        }
        self.store.set_vector(pawn, classes::Actor::Acceleration, acceleration);
        if distance >= self.store.read_or(pawn, classes::Pawn::AvgPhysicsTime, 0.0) * 1.4 * speed {
            return Ok(false);
        }
        let mut desired = self.store.read_or(pawn, classes::Pawn::DesiredSpeed, 0.0);
        if !self.store.read_or(pawn, classes::Pawn::bReducedSpeed, false) {
            desired *= 0.51;
            self.store.set(pawn, classes::Pawn::bReducedSpeed, Value::Bool(true));
        }
        if speed > 0.0 {
            desired = desired.min(200.0 / speed);
        }
        self.store.set(pawn, classes::Pawn::DesiredSpeed, Value::Float(desired));
        Ok(fly)
    }

    fn air_control(&mut self, pawn: ObjectId, direction: Vector) -> bool {
        let Some(volume) = self.store.read_or(pawn, classes::Actor::PhysicsVolume, None) else { return false };
        let default_gravity = match self.store.object(volume).class.and_then(|c| self.store.default_value(c, classes::PhysicsVolume::Gravity)) {
            Some(Value::Vector(gravity)) => gravity[2],
            _ => 0.0,
        };
        if self.store.vector(volume, classes::PhysicsVolume::Gravity)[2] <= default_gravity * AIR_CONTROL_GRAVITY_SHARE {
            return false;
        }
        let flat = Vector::new(direction[0], direction[1], 0.0).safe_normal();
        self.store.set_vector(pawn, classes::Actor::Acceleration, flat * self.store.read_or(pawn, classes::Pawn::AccelRate, 0.0));
        self.store.vector(pawn, classes::Actor::Velocity)[2] < 0.0 && direction[2] > FALLING_GIVE_UP_RISE
    }

    fn climb_toward(&mut self, pawn: ObjectId, ladder: ObjectId, direction: Vector, goal: Option<ObjectId>, radius: Option<f32>) -> Result<bool, Error> {
        if self.reached_goal(pawn, direction, goal, radius) {
            self.store.set_vector(pawn, classes::Actor::Acceleration, Vector::ZERO);
            if let Some(goal) = goal.filter(|&g| self.store.is_a(g, Kind::NavigationPoint)) {
                self.store.set(pawn, classes::Pawn::Anchor, Value::Object(Some(goal)));
            }
            return Ok(true);
        }
        let heading = direction.safe_normal();
        self.store.set_vector(pawn, classes::Actor::Acceleration, heading);
        let climb = self.store.vector(ladder, classes::LadderVolume::ClimbDir) + self.store.vector(ladder, classes::LadderVolume::LookDir);
        let steps_off = goal.is_some_and(|g| {
            self.store.read_or(g, classes::Actor::PhysicsVolume, None) != Some(ladder)
                && heading.dot(climb) > 0.0
                && self.store.vector(g, classes::Actor::Location)[2] < self.store.vector(pawn, classes::Actor::Location)[2]
        });
        if steps_off {
            self.set_physics(pawn, EPhysics::Falling, None)?;
        }
        self.store.set_vector(pawn, classes::Actor::Acceleration, heading * self.store.read_or(pawn, classes::Pawn::LadderSpeed, 0.0));
        Ok(false)
    }

    fn touch_pickup_target(&mut self, pawn: ObjectId, controller: ObjectId, location: Vector) -> Result<(), Error> {
        let Some(target) = self.store.read_or(controller, classes::Controller::MoveTarget, None).filter(|&t| self.store.is_a(t, Kind::Pickup)) else { return Ok(()) };
        let offset = location - self.store.vector(target, classes::Actor::Location);
        let radius = self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0);
        if offset[2].abs() < self.store.read_or(pawn, classes::Actor::CollisionHeight, 0.0) && offset[0] * offset[0] + offset[1] * offset[1] < radius * radius {
            self.event(target, crate::states::Event::Touch, [Value::Object(Some(pawn))])?;
        }
        Ok(())
    }

    pub(crate) fn adjust_from_wall(&mut self, controller: ObjectId, hit_normal: Vector, wall: ObjectId) -> Result<(), Error> {
        let moving = self.script.states.of(controller).and_then(|s| s.latent_move).is_some_and(|m| matches!(m, LatentMove::MoveTo | LatentMove::MoveToward));
        if !moving || !self.store.is_a(controller, Kind::AIController) || !self.store.read_or(controller, classes::AIController::bAdjustFromWalls, false) {
            return Ok(());
        }
        let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None) else { return Ok(()) };
        let target = self.store.read_or(controller, classes::Controller::MoveTarget, None);
        if let Some(target) = target.filter(|&t| self.store.is_a(wall, Kind::Mover) && self.has_level_geometry(t, wall)) {
            let prepared = self.store.is_a(target, Kind::NavigationPoint)
                && self.event_bool(target, crate::states::Event::SuggestMovePreparation, [Value::Object(Some(pawn))])?;
            if !prepared {
                self.event(controller, crate::states::Event::NotifyHitMover, [Value::Vector(hit_normal), Value::Object(Some(wall))])?;
            }
            return Ok(());
        }
        if !self.store.read_or(controller, classes::Controller::bAdjusting, false) {
            let side = self.store.vector(pawn, classes::Pawn::SerpentineDir) * (-1.0);
            self.store.set_vector(pawn, classes::Pawn::SerpentineDir, side);
            if self.pick_wall_adjust(controller, hit_normal)? {
                return Ok(());
            }
        }
        self.store.set(controller, classes::Controller::MoveTimer, Value::Float(-1.0));
        Ok(())
    }

    fn has_level_geometry(&self, actor: ObjectId, other: ObjectId) -> bool {
        if !self.store.is_a(actor, Kind::Door) {
            return actor == other && self.store.read_or(actor, classes::Actor::bWorldGeometry, false);
        }
        let mut mover = self.store.read_or(actor, classes::Door::MyDoor, None);
        for _ in 0..MAX_FOLLOWERS {
            match mover {
                Some(m) if m == other => return true,
                Some(m) => mover = self.store.read_or(m, classes::Mover::Follower, None),
                None => return false,
            }
        }
        false
    }

    pub(crate) fn level_geometry(&self, actor: ObjectId) -> Option<ObjectId> {
        if self.store.is_a(actor, Kind::Door) {
            return self.store.read_or(actor, classes::Door::MyDoor, None);
        }
        self.store.read_or(actor, classes::Actor::bWorldGeometry, false).then_some(actor)
    }

    pub(crate) fn reached_destination(&mut self, pawn: ObjectId, from: Vector, direction: Vector, goal: Option<ObjectId>) -> bool {
        let height = self.store.read_or(pawn, classes::Actor::CollisionHeight, 0.0);
        let radius = self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0);
        let (mut up, mut down, mut reach) = (2.0 * self.default_height(pawn) - height, height, radius);
        if let Some(goal) = goal {
            let goal_height = self.store.read_or(goal, classes::Actor::CollisionHeight, 0.0);
            let goal_radius = self.store.read_or(goal, classes::Actor::CollisionRadius, 0.0);
            if self.store.is_a(goal, Kind::Ladder) {
                let ladder = self.store.read_or(pawn, classes::Pawn::OnLadder, None);
                return ladder.is_some_and(|ladder| direction.dot(self.store.vector(ladder, classes::LadderVolume::ClimbDir)).abs() < height);
            }
            if self.store.is_a(goal, Kind::NavigationPoint) {
                up = up.max(goal_height + 2.0 - height + crate::physics::MAX_STEP_HEIGHT);
                down = down.max(height + 2.0 + crate::physics::MAX_STEP_HEIGHT - goal_height);
                reach = goal_radius + radius;
            } else if self.store.is_a(goal, Kind::Pawn) {
                up = up.max(goal_height);
                down = down.max(goal_height);
                let melee = self.store.read_or(pawn, classes::Pawn::MeleeRange, 0.0).min(radius * 1.5);
                reach = (radius + melee + goal_radius) * 1.5;
            } else {
                up += goal_height;
                down += goal_height;
                if self.store.read_or(goal, classes::Actor::bBlockActors, false) {
                    reach = goal_radius + radius;
                }
            }
            reach += self.store.read_or(pawn, classes::Pawn::DestinationOffset, 0.0);
        }
        if direction[0] * direction[0] + direction[1] * direction[1] > reach * reach {
            return false;
        }
        let rise = direction[2];
        let limit = if rise > 0.0 { up } else { down };
        if rise.abs() <= limit {
            return true;
        }
        rise.abs() <= limit * SLOPE_RISE_SPAN && self.slope_reached(pawn, from, rise, goal)
    }

    fn slope_reached(&mut self, pawn: ObjectId, at: Vector, rise: f32, goal: Option<ObjectId>) -> bool {
        let (radius, height) = self.store.collision_size(pawn);
        let below = at - Vector::new(0.0, 0.0, SLOPE_PROBE_DEPTH);
        let hit = self.first_hit(at, below, Vector::new(radius, radius, height), Some(pawn), crate::world::trace::WORLD);
        let floor_z = hit.map_or(0.0, |(_, hit)| hit.normal[2]);
        let goal_radius = match goal {
            Some(goal) => self.store.read_or(goal, classes::Actor::CollisionRadius, 0.0),
            None => self.find_class(ENGINE, NAVIGATION_POINT).ok().and_then(|class| self.store.default_value(class, classes::Actor::CollisionRadius)).as_ref().map_or(0.0, float),
        };
        slope_reaches(rise, floor_z, radius, self.default_height(pawn), goal_radius)
    }

    fn poll_adjust(&mut self, controller: ObjectId, step: impl Fn(&mut Self, Vector) -> Result<bool, Error>) -> Result<bool, Error> {
        if !self.store.read_or(controller, classes::Controller::bAdjusting, false) {
            return Ok(false);
        }
        let target = self.store.vector(controller, classes::Controller::AdjustLoc);
        let adjusting = !step(self, target)?;
        self.store.set(controller, classes::Controller::bAdjusting, Value::Bool(adjusting));
        Ok(adjusting)
    }

    fn turned_to_desired(&self, pawn: ObjectId) -> bool {
        let yaw = (self.store.rotator_of(pawn, classes::Actor::DesiredRotation).yaw - (self.store.rotator_of(pawn, classes::Actor::Rotation).yaw & 0xffff)).abs();
        !(2000..=63535).contains(&yaw)
    }

    fn default_height(&self, pawn: ObjectId) -> f32 {
        let height = self.store.read_or(pawn, classes::Actor::CollisionHeight, 0.0);
        self.store.object(pawn).class.and_then(|c| self.store.default_value(c, classes::Actor::CollisionHeight)).as_ref().map_or(height, float)
    }

    fn reached_goal(&mut self, pawn: ObjectId, direction: Vector, goal: Option<ObjectId>, radius: Option<f32>) -> bool {
        match radius {
            Some(radius) => self.reached_destination_with_radius(pawn, direction, goal, radius),
            None => {
                let location = self.store.vector(pawn, classes::Actor::Location);
                self.reached_destination(pawn, location, direction, goal)
            }
        }
    }

    fn reached_destination_with_radius(&mut self, pawn: ObjectId, direction: Vector, goal: Option<ObjectId>, radius: f32) -> bool {
        let (pawn_radius, height) = self.store.collision_size(pawn);
        let offset = self.store.read_or(pawn, classes::Pawn::DestinationOffset, 0.0);
        let height_limit = |goal: ObjectId| self.store.read_or(goal, classes::Actor::CollisionHeight, 0.0) + height;
        let (reach, limit) = match goal {
            None => (radius, height + radius),
            Some(goal) if self.store.is_a(goal, Kind::Ladder) => {
                let ladder = self.store.read_or(pawn, classes::Pawn::OnLadder, None);
                return ladder.is_some_and(|ladder| direction.dot(self.store.vector(ladder, classes::LadderVolume::ClimbDir)).abs() < height);
            }
            Some(goal) if self.store.is_a(goal, Kind::Door) => (self.store.read_or(goal, classes::Actor::CollisionRadius, 0.0) + offset, height_limit(goal)),
            Some(goal) if self.store.is_a(goal, Kind::NavigationPoint) => (pawn_radius + offset, height_limit(goal)),
            Some(goal) => (radius + offset, height_limit(goal)),
        };
        let rise = direction[2];
        if direction[0] * direction[0] + direction[1] * direction[1] > reach * reach || rise.abs() > limit * SLOPE_RISE_SPAN {
            return false;
        }
        if rise.abs() <= limit {
            return true;
        }
        let location = self.store.vector(pawn, classes::Actor::Location);
        self.slope_reached(pawn, location, rise, goal)
    }

    pub(crate) fn controller_tick(&mut self, controller: ObjectId, delta: f32) -> Result<(), Error> {
        self.controller_sight(controller, delta)?;
        if self.store.is_deleted(controller) {
            return Ok(());
        }
        if let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None).filter(|&p| !self.store.is_deleted(p)) {
            if self.store.read_or(pawn, classes::Actor::bRotateToDesired, false) {
                let focus = self.store.read_or(controller, classes::Controller::Focus, None);
                let focal_point = self.store.vector(controller, classes::Controller::FocalPoint);
                self.rotate_toward(pawn, focus, focal_point);
            }
            let rotation = self.store.rotator_of(pawn, classes::Actor::Rotation);
            self.store.set(controller, classes::Actor::Rotation, Value::Rotator(rotation));
        }
        if self.paused() {
            return Ok(());
        }
        self.check_monitored_pawn(controller)
    }

    fn rotate_toward(&mut self, pawn: ObjectId, focus: Option<ObjectId>, focal_point: Vector) {
        let physics = self.store.physics_of(pawn);
        if physics == Some(EPhysics::Spider) || self.store.read_or(pawn, classes::Pawn::bRollToDesired, false) {
            return;
        }
        if !self.store.read_or(pawn, classes::Pawn::bCanStrafe, false) && matches!(physics, Some(EPhysics::Flying | EPhysics::Swimming)) {
            let ahead = self.store.rotator_of(pawn, classes::Actor::Rotation).vector() * self.store.read_or(pawn, classes::Pawn::AccelRate, 0.0);
            self.store.set_vector(pawn, classes::Actor::Acceleration, ahead);
        }
        let location = self.store.vector(pawn, classes::Actor::Location);
        let controller = self.store.read_or(pawn, classes::Pawn::Controller, None);
        let point = match focus {
            None => focal_point,
            Some(focus) => {
                let at = self.store.vector(focus, classes::Actor::Location);
                let moving = self.store.vector(pawn, classes::Actor::Velocity) != Vector::ZERO;
                let path_start = controller
                    .filter(|&c| moving && self.store.is_a(focus, Kind::NavigationPoint) && self.store.read_or(c, classes::Controller::MoveTarget, None) == Some(focus))
                    .and_then(|c| self.store.read_or(c, classes::Controller::CurrentPath, None))
                    .and_then(|path| self.store.read_or(path, classes::ReachSpec::Start, None));
                path_start.map_or(at, |start| location + (at - self.store.vector(start, classes::Actor::Location)))
            }
        };
        let mut desired = (point - location).rotation();
        desired.yaw &= 0xffff;
        let toward_pawn = controller.and_then(|c| self.store.read_or(c, classes::Controller::MoveTarget, None)).is_some_and(|t| self.store.is_a(t, Kind::Pawn));
        if physics == Some(EPhysics::Walking) && !toward_pawn {
            desired.pitch = 0;
        }
        self.store.set(pawn, classes::Actor::DesiredRotation, Value::Rotator(desired));
    }
}

fn slope_reaches(rise: f32, floor_z: f32, radius: f32, default_height: f32, goal_radius: f32) -> bool {
    if floor_z >= SLOPE_MAX_FLOOR_Z || f64::from(floor_z) < SLOPE_MIN_FLOOR_Z {
        return false;
    }
    let tan = f64::from(1.0 / (floor_z * floor_z) - 1.0).sqrt();
    let default_height = f64::from(default_height);
    if rise < 0.0 && f64::from(-rise) < f64::from(radius) * tan + default_height {
        return true;
    }
    goal_radius > radius && f64::from(rise) < f64::from(goal_radius + SLOPE_GOAL_ROOM - radius) * tan + default_height
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pending_latent_answers_with_its_number() {
        assert_eq!(latent_action(Some(LatentMove::MoveToward), false, false, None), 503);
        assert_eq!(latent_action(None, true, false, None), 385);
        assert_eq!(latent_action(None, false, true, None), 302);
        assert_eq!(latent_action(None, false, false, Some(1.5)), 384);
        assert_eq!(latent_action(None, false, false, Some(0.0)), 384);
        assert_eq!(latent_action(None, false, false, None), 0);
    }

    fn fixture(name: &str, build: impl FnOnce(&mut p2_test_package::PackageBuilder, i32)) -> Vm<std::sync::Arc<p2_package::Loader>> {
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, p2_test_package::PropertyType::Float, 0);
        }
        build(&mut package, vector);
        let dir = package.write_to_temp(name).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        Vm::new(std::sync::Arc::new(loader))
    }

    #[test]
    fn a_move_issued_while_waiting_for_a_mover_gets_two_more_seconds() {
        use p2_test_package::PropertyType;
        let mut vm = fixture("move-timer-mover", |package, _| {
            let actor = package.class("Actor", None);
            let pawn = package.class("Pawn", Some(actor));
            package.property(pawn, "DesiredSpeed", PropertyType::Float, 0);
            let controller = package.class("Controller", Some(actor));
            package.property(controller, "MoveTimer", PropertyType::Float, 0);
            package.property(controller, "bPreparingMove", PropertyType::Bool, 0);
            package.property(controller, "PendingMover", PropertyType::Object, 0);
        });
        let pawn = vm.find_class("Fixture", "Pawn").unwrap();
        let controller = vm.find_class("Fixture", "Controller").unwrap();
        let (pawn, controller) = (vm.new_object(pawn, None), vm.new_object(controller, None));
        let timer = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>| {
            vm.set_move_timer(pawn, controller, 500.0);
            vm.store.read_or(controller, classes::Controller::MoveTimer, 0.0)
        };
        assert_eq!(timer(&mut vm), 0.5);
        vm.store.set(controller, classes::Controller::bPreparingMove, Value::Bool(true));
        assert_eq!(timer(&mut vm), 0.5);
        vm.store.set(controller, classes::Controller::PendingMover, Value::Object(Some(pawn)));
        assert_eq!(timer(&mut vm), 2.5);
    }

    #[test]
    fn a_ladder_is_reached_only_along_the_ladder_the_pawn_climbs() {
        use p2_test_package::PropertyType;
        let mut vm = fixture("ladder-reached", |package, vector| {
            let actor = package.class("Actor", None);
            package.property(actor, "Location", PropertyType::Struct(vector), 0);
            for name in ["CollisionRadius", "CollisionHeight"] {
                package.property(actor, name, PropertyType::Float, 0);
            }
            let navigation_point = package.class("NavigationPoint", Some(actor));
            package.class("Ladder", Some(navigation_point));
            let pawn = package.class("Pawn", Some(actor));
            package.property(pawn, "OnLadder", PropertyType::Object, 0);
            let volume = package.class("LadderVolume", Some(actor));
            package.property(volume, "ClimbDir", PropertyType::Struct(vector), 0);
        });
        let [pawn, ladder, volume] = ["Pawn", "Ladder", "LadderVolume"].map(|name| vm.find_class("Fixture", name).unwrap());
        let [pawn, ladder, volume] = [pawn, ladder, volume].map(|class| vm.new_object(class, None));
        vm.store.set(pawn, classes::Actor::CollisionHeight, Value::Float(40.0));
        assert!(!vm.reached_destination(pawn, Vector::ZERO, Vector::new(0.0, 0.0, 10.0), Some(ladder)));
        vm.store.set(pawn, classes::Pawn::OnLadder, Value::Object(Some(volume)));
        vm.store.set(volume, classes::LadderVolume::ClimbDir, Value::Vector(Vector::new(0.0, 0.0, 1.0)));
        assert!(vm.reached_destination(pawn, Vector::ZERO, Vector::new(500.0, 0.0, 30.0), Some(ladder)));
        assert!(!vm.reached_destination(pawn, Vector::ZERO, Vector::new(0.0, 0.0, 40.0), Some(ladder)));
    }

    #[test]
    fn a_goal_off_the_height_limit_counts_only_on_a_walkable_slope() {
        assert!(!slope_reaches(-60.0, 1.0, 20.0, 50.0, 40.0));
        assert!(!slope_reaches(-60.0, 0.5, 20.0, 50.0, 40.0));
        assert!(slope_reaches(-60.0, 0.8, 20.0, 50.0, 0.0));
        assert!(slope_reaches(-70.0, 0.8, 20.0, 50.0, 40.0));
        assert!(!slope_reaches(-70.0, 0.8, 20.0, 50.0, 10.0));
        assert!(slope_reaches(70.0, 0.8, 20.0, 50.0, 40.0));
        assert!(!slope_reaches(80.0, 0.8, 20.0, 50.0, 40.0));
    }
}
