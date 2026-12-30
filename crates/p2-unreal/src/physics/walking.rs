use p2_math::Vector;
use crate::enums::{EPhysics, EProbe};
use crate::{Error, LoaderRef, ObjectId, Value, Vm, Kind};
use super::{
    Bases, DEFAULT_GROUND_FRICTION, FLOOR_CHECK, MAX_FLOOR_DIST, MAX_ITERATIONS, MAX_STEP_HEIGHT, MAX_STEP_SIDE_Z,
    MIN_FLOOR_DIST, MIN_FLOOR_Z, MIN_SLOPE_FRICTION, MoveHit, SLOPE_SLIDE_FRICTION, STEP_AGAIN_SQUARED, Sweep,
    SweepAgainst, VolumeProps, gravity_direction, horizontal_size, nearly_zero, substep, two_wall_adjust,
};
use crate::classes;

#[derive(Clone, Copy, Default)]
struct Ledge {
    checked_fall: bool,
    must_jump: bool,
}

impl<L: LoaderRef> Vm<L> {
    pub(super) fn phys_walking(&mut self, pawn: ObjectId, delta: f32, mut iterations: u32) -> Result<(), Error> {
        let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) else { return Ok(()) };
        let VolumeProps { gravity, ground_friction, .. } = self.volume(pawn);
        let friction = if ground_friction == DEFAULT_GROUND_FRICTION { self.store.read_or(pawn, classes::Pawn::WalkFriction, 0.0) } else { ground_friction };
        let (desired_move, accel_dir) = self.walking_velocity(pawn, delta, friction);
        let grav_dir = gravity_direction(gravity);
        let down = grav_dir * FLOOR_CHECK;
        let (radius, height) = self.store.collision_size(pawn);
        let start = self.store.vector(pawn, classes::Actor::Location);
        self.store.set(pawn, classes::Actor::bJustTeleported, Value::Bool(false));
        let mut ledge = Ledge::default();
        let mut remaining = delta;
        while remaining > 0.0 && iterations < MAX_ITERATIONS && self.store.read_or(pawn, classes::Pawn::Controller, None).is_some() {
            iterations += 1;
            let tick = substep(remaining);
            remaining -= tick;
            let mut step = desired_move * tick;
            let sub_location = self.store.vector(pawn, classes::Actor::Location);
            if nearly_zero(step) {
                remaining = 0.0;
            } else {
                if (self.store.read_or(pawn, classes::Pawn::bIsWalking, false) || self.store.read_or(pawn, classes::Pawn::bIsCrouched, false))
                    && !self.store.read_or(pawn, classes::Pawn::bCanFly, false)
                    && !self.store.read_or(pawn, classes::Pawn::bCanWalkOffLedges, false)
                {
                    step = self.check_for_ledges(pawn, accel_dir, step, grav_dir, tick, &mut ledge)?;
                    if self.store.read_or(pawn, classes::Pawn::Controller, None).is_some_and(|c| self.store.read_or(c, classes::Controller::MoveTimer, 0.0) == -1.0) {
                        remaining = 0.0;
                    }
                }
                let hit = self.move_actor(pawn, step, Bases::Block)?;
                if hit.time < 1.0 {
                    let length = step.size();
                    self.step_up(pawn, grav_dir, step * (1.0 / length), step * (1.0 - hit.time), hit, 0)?;
                    if self.store.physics_of(pawn) == Some(EPhysics::Falling) {
                        let left = self.walked_time_left(pawn, sub_location, length, tick, remaining);
                        self.event(pawn, crate::states::Event::Falling, Vec::new())?;
                        if self.store.physics_of(pawn) == Some(EPhysics::Flying) {
                            let (air_speed, accel_rate) = (self.store.read_or(pawn, classes::Pawn::AirSpeed, 0.0), self.store.read_or(pawn, classes::Pawn::AccelRate, 0.0));
                            self.store.set_vector(pawn, classes::Actor::Velocity, Vector::new(0.0, 0.0, air_speed));
                            self.store.set_vector(pawn, classes::Actor::Acceleration, Vector::new(0.0, 0.0, accel_rate));
                        }
                        return self.start_new_physics(pawn, left, iterations);
                    }
                }
            }
            if let Some(done) = self.walk_interrupted(pawn, start, tick, remaining, iterations) {
                return done;
            }
            let floor = self.settle_on_floor(pawn, step, down, radius, height)?;
            if let Some(done) = self.walk_interrupted(pawn, start, tick, remaining, iterations) {
                return done;
            }
            if !ledge.must_jump && floor.time < 1.0 && floor.normal[2] >= MIN_FLOOR_Z {
                if floor.normal[2] < 1.0 && floor.normal[2] * friction < SLOPE_SLIDE_FRICTION {
                    let slide = self.gravity_of(pawn) * delta / (2.0 * friction.max(MIN_SLOPE_FRICTION)) * delta;
                    let slip = slide - (floor.normal * slide.dot(floor.normal));
                    if slip.dot(slide) >= 0.0 {
                        self.move_actor(pawn, slip, Bases::Block)?;
                        if !self.store.is_deleted(pawn) && let Some(done) = self.walk_interrupted(pawn, start, tick, remaining, iterations) {
                            return done;
                        }
                    }
                }
                continue;
            }
            if self.ledge_stops(pawn, controller, ledge, start)? {
                return Ok(());
            }
            let length = step.size();
            let left = if length == 0.0 { 0.0 } else { self.walked_time_left(pawn, sub_location, length, tick, remaining) };
            return self.walk_off_ledge(pawn, left, iterations);
        }
        let mut velocity = if !self.store.read_or(pawn, classes::Actor::bJustTeleported, false) && !self.store.read_or(pawn, classes::Pawn::bNoVelocityUpdate, false) {
            (self.store.vector(pawn, classes::Actor::Location) - start) * (1.0 / delta)
        } else {
            self.store.vector(pawn, classes::Actor::Velocity)
        };
        self.store.set(pawn, classes::Pawn::bNoVelocityUpdate, Value::Bool(false));
        velocity[2] = 0.0;
        self.store.set_vector(pawn, classes::Actor::Velocity, velocity);
        Ok(())
    }

    fn walked_time_left(&self, pawn: ObjectId, from: Vector, length: f32, tick: f32, remaining: f32) -> f32 {
        let done = horizontal_size(self.store.vector(pawn, classes::Actor::Location) - from);
        (1.0 - (done / length).min(1.0)) * tick + remaining
    }

    fn walk_interrupted(&mut self, pawn: ObjectId, start: Vector, tick: f32, remaining: f32, iterations: u32) -> Option<Result<(), Error>> {
        if self.store.is_deleted(pawn) {
            return Some(Ok(()));
        }
        (self.store.physics_of(pawn) == Some(EPhysics::Swimming)).then(|| self.start_swimming(pawn, start, self.store.vector(pawn, classes::Actor::Velocity), tick, remaining, iterations))
    }

    fn walking_velocity(&mut self, pawn: ObjectId, delta: f32, friction: f32) -> (Vector, Vector) {
        let mut velocity = self.store.vector(pawn, classes::Actor::Velocity);
        velocity[2] = 0.0;
        self.store.set_vector(pawn, classes::Actor::Velocity, velocity);
        let mut acceleration = self.store.vector(pawn, classes::Actor::Acceleration);
        acceleration[2] = 0.0;
        self.store.set_vector(pawn, classes::Actor::Acceleration, acceleration);
        let accel_dir = acceleration.safe_normal();
        self.calc_velocity(pawn, accel_dir, delta, self.max_speed(pawn), friction);
        let mut desired_move = self.store.vector(pawn, classes::Actor::Velocity);
        desired_move += self.zone_push(pawn, 25.0 * delta);
        desired_move[2] = 0.0;
        (desired_move, accel_dir)
    }

    pub(super) fn settle_on_floor(&mut self, pawn: ObjectId, step: Vector, down: Vector, radius: f32, height: f32) -> Result<MoveHit, Error> {
        let location = self.store.vector(pawn, classes::Actor::Location);
        let mut floor = self.sweep(pawn, Sweep { start: location, delta: down, radius, height }, SweepAgainst::WORLD_AND_ACTORS, None);
        let floor_distance = floor.time * FLOOR_CHECK;
        self.store.set_vector(pawn, classes::Pawn::Floor, floor.normal);
        let walking = |vm: &Self| vm.store.physics_of(pawn) == Some(EPhysics::Walking);
        if floor.normal[2] < MIN_FLOOR_Z && !nearly_zero(step) && step.dot(floor.normal) < 0.0 {
            let up = Vector::new(0.0, 0.0, MAX_STEP_HEIGHT);
            let slide = up - (floor.normal * up.dot(floor.normal));
            floor = self.move_actor(pawn, slide * (-1.0), Bases::Block)?;
            if floor.actor != self.store.read_or(pawn, classes::Actor::Base, None) && walking(self) {
                self.set_base(pawn, floor.actor, floor.normal)?;
            }
        } else if floor.time < 1.0 && (floor.actor != self.store.read_or(pawn, classes::Actor::Base, None) || floor_distance > MAX_FLOOR_DIST) {
            floor = self.move_actor(pawn, down, Bases::Block)?;
            if floor.actor != self.store.read_or(pawn, classes::Actor::Base, None) && walking(self) {
                self.set_base(pawn, floor.actor, floor.normal)?;
            }
        } else if floor_distance < MIN_FLOOR_DIST {
            self.move_actor(pawn, [0.0, 0.0, 0.5 * (MIN_FLOOR_DIST + MAX_FLOOR_DIST) - floor_distance].into(), Bases::Block)?;
        }
        Ok(floor)
    }

    fn check_for_ledges(&mut self, pawn: ObjectId, accel_dir: Vector, delta: Vector, grav_dir: Vector, tick: f32, ledge: &mut Ledge) -> Result<Vector, Error> {
        const DROP_CHECK: f32 = MAX_STEP_HEIGHT + 4.0;
        const SIDE_DROP_CHECK: f32 = MAX_STEP_HEIGHT + 6.0;
        const FACE_DEPTH: f32 = 6.0;
        const LEDGE_SPEED: f32 = 0.8;
        let (radius, height) = self.store.collision_size(pawn);
        let line = |vm: &mut Self, start: Vector, end: Vector, against: SweepAgainst| {
            vm.sweep(pawn, Sweep { start, delta: end - start, radius: 0.0, height: 0.0 }, against, None)
        };
        let location = self.store.vector(pawn, classes::Actor::Location);
        let avoids = self.store.read_or(pawn, classes::Pawn::bAvoidLedges, false);
        let reach = accel_dir * if avoids { 0.5 * radius } else { radius };
        let mut ahead = location + delta + reach;
        if line(self, location, ahead, SweepAgainst::WORLD_AND_ACTORS).time != 1.0 {
            return Ok(delta);
        }
        let size = delta.size();
        let test_down = height + 4.0 + MAX_STEP_HEIGHT.max(radius + size);
        let floor = line(self, ahead, ahead + grav_dir * test_down, SweepAgainst::WORLD_AND_ACTORS);
        if !avoids {
            ahead = location + delta;
        }
        let (floor_z, drop) = (f64::from(floor.normal[2]), f64::from(test_down * floor.time));
        let lost = floor.time == 1.0
            || floor_z < 0.7
            || (drop > f64::from(height) + f64::from(DROP_CHECK)
                && drop > f64::from(1.0 - floor.normal[2] * floor.normal[2]).sqrt() * f64::from(radius + size) / floor_z + f64::from(height + 4.0));
        if !lost || self.ledge_sweep(pawn, ahead, ahead + grav_dir * DROP_CHECK).time != 1.0 {
            return Ok(delta);
        }
        let forward = reach + accel_dir * size + location;
        let delta_dir = delta * (1.0 / size);
        let foot = grav_dir * (height + FACE_DEPTH);
        let face = line(self, foot + location - accel_dir * (radius * 2.0), foot + forward, SweepAgainst::WORLD);
        let side_drop = grav_dir * SIDE_DROP_CHECK;
        let ground_speed = self.store.read_or(pawn, classes::Pawn::GroundSpeed, 0.0);
        let desired_speed = self.store.read_or(pawn, classes::Pawn::DesiredSpeed, 0.0);
        let (mut out, mut veer, side_checked) = if face.time >= 1.0 {
            let out = Vector::new(delta_dir[1], -delta_dir[0], 0.0) * (desired_speed.min(LEDGE_SPEED) * ground_speed * tick);
            let to = location + out;
            if self.ledge_sweep(pawn, location, to).time == 1.0 && self.ledge_sweep(pawn, to, side_drop + to).time == 1.0 {
                (out * -1.0, true, false)
            } else {
                (out, true, true)
            }
        } else if !avoids {
            let mut side = Vector::new(face.normal[1], -face.normal[0], 0.0).safe_normal();
            if accel_dir.dot(side) < 0.0 {
                side *= -1.0;
            }
            let along = accel_dir.dot(side);
            let veer = along < 0.5 || (self.store.read_or(pawn, classes::Pawn::bCanJump, false) && f64::from(along) < 0.7);
            let speed = if f64::from(along) >= 0.7 { desired_speed } else { desired_speed.min(LEDGE_SPEED) };
            (side * (speed * ground_speed * tick), veer, false)
        } else {
            if let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) {
                let timer = if self.store.read_or(pawn, classes::Pawn::bStopAtLedges, false) { -1.0 } else { self.store.read_or(controller, classes::Controller::MoveTimer, 0.0) - 0.25 };
                self.store.set(controller, classes::Controller::MoveTimer, Value::Float(timer));
            }
            (Vector::new(face.normal[0], face.normal[1], 0.0) * (-desired_speed * ground_speed * tick), false, false)
        };
        if self.is_human_controlled(pawn) {
            veer = false;
            if !side_checked {
                let to = reach + out + location;
                if self.ledge_sweep(pawn, location, to).time == 1.0 && self.ledge_sweep(pawn, to, side_drop + to).time == 1.0 {
                    self.store.set_vector(pawn, classes::Actor::Acceleration, Vector::ZERO);
                    out = Vector::ZERO;
                }
            }
        }
        if self.store.read_or(pawn, classes::Pawn::bCanJump, false) {
            if !veer {
                return Ok(out);
            }
            if let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None)
                && self.is_probing(controller, EProbe::MayFall as u32)
            {
                if ledge.checked_fall {
                    return Ok(out);
                }
                ledge.checked_fall = true;
                veer = false;
                self.event(controller, crate::states::Event::MayFall, Vec::new())?;
                if self.store.read_or(pawn, classes::Pawn::bCanJump, false) {
                    ledge.must_jump = true;
                }
            }
            if self.store.read_or(pawn, classes::Pawn::bCanJump, false) {
                return Ok(accel_dir * size);
            }
        }
        if veer {
            let wide = delta_dir * (radius + size) + location;
            let mut hit = self.ledge_sweep(pawn, location, wide);
            if hit.time == 1.0 {
                hit = self.ledge_sweep(pawn, wide, side_drop + wide);
                if hit.time < 1.0 {
                    let near = delta_dir * size + location;
                    hit = self.ledge_sweep(pawn, near, side_drop + near);
                }
            }
            if hit.time < 1.0 {
                return Ok(delta_dir * size);
            }
            if let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) {
                let timer = if tick * 2.0 <= self.rng.frand() { self.store.read_or(controller, classes::Controller::MoveTimer, 0.0) - 0.1 } else { -1.0 };
                self.store.set(controller, classes::Controller::MoveTimer, Value::Float(timer));
            }
        }
        if !side_checked
            && let Some(stopped) = self.ledge_side_lost(pawn, reach + out + location, side_drop, delta_dir, delta_dir * (-ground_speed * tick))
        {
            out = stopped;
        }
        Ok(out)
    }

    fn ledge_side_lost(&mut self, pawn: ObjectId, to: Vector, side_drop: Vector, delta_dir: Vector, back_off: Vector) -> Option<Vector> {
        let location = self.store.vector(pawn, classes::Actor::Location);
        let controller = self.store.read_or(pawn, classes::Pawn::Controller, None);
        let mut hit = self.ledge_sweep(pawn, location, to);
        if hit.time == 1.0 {
            hit = self.ledge_sweep(pawn, to, side_drop + to);
        } else if let Some(controller) = controller
            && delta_dir.dot(hit.normal) < self.store.read_or(controller, classes::Controller::MinHitWall, 0.0)
        {
            self.store.set(controller, classes::Controller::MoveTimer, Value::Float(-1.0));
        }
        if hit.time != 1.0 {
            return None;
        }
        let under = self.ledge_sweep(pawn, location, side_drop + location);
        if let Some(controller) = controller {
            self.store.set(controller, classes::Controller::MoveTimer, Value::Float(-1.0));
        }
        self.store.set_vector(pawn, classes::Actor::Acceleration, Vector::ZERO);
        Some(if under.time == 1.0 { back_off } else { Vector::ZERO })
    }

    fn ledge_sweep(&mut self, pawn: ObjectId, start: Vector, end: Vector) -> MoveHit {
        let (radius, height) = self.store.collision_size(pawn);
        self.sweep(pawn, Sweep { start, delta: end - start, radius, height }, SweepAgainst::WORLD_AND_ACTORS, None)
    }

    fn ledge_stops(&mut self, pawn: ObjectId, controller: ObjectId, ledge: Ledge, start: Vector) -> Result<bool, Error> {
        if !ledge.must_jump && self.store.read_or(pawn, classes::Pawn::bCanJump, false) && !ledge.checked_fall {
            self.event(controller, crate::states::Event::MayFall, Vec::new())?;
        }
        let stops = !self.store.read_or(pawn, classes::Pawn::bCanJump, false)
            || (!self.store.read_or(pawn, classes::Pawn::bCanWalkOffLedges, false) && (self.store.read_or(pawn, classes::Pawn::bIsWalking, false) || self.store.read_or(pawn, classes::Pawn::bIsCrouched, false)));
        if self.store.read_or(pawn, classes::Actor::bJustTeleported, false) || ledge.must_jump || !stops {
            return Ok(false);
        }
        self.store.set_vector(pawn, classes::Actor::Velocity, Vector::ZERO);
        self.store.set_vector(pawn, classes::Actor::Acceleration, Vector::ZERO);
        self.far_move_actor(pawn, start, crate::Encroachment::Checked, crate::actors::FarMove::Detach)?;
        if let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) {
            self.store.set(controller, classes::Controller::MoveTimer, Value::Float(-1.0));
        }
        Ok(true)
    }

    fn walk_off_ledge(&mut self, pawn: ObjectId, left: f32, iterations: u32) -> Result<(), Error> {
        let mut velocity = self.store.vector(pawn, classes::Actor::Velocity);
        velocity[2] = 0.0;
        self.store.set_vector(pawn, classes::Actor::Velocity, velocity);
        self.event(pawn, crate::states::Event::Falling, Vec::new())?;
        if self.store.physics_of(pawn) == Some(EPhysics::Walking) {
            self.set_physics(pawn, EPhysics::Falling, None)?;
        }
        self.start_new_physics(pawn, left, iterations)
    }

    pub(crate) fn step_up(&mut self, actor: ObjectId, grav_dir: Vector, desired_dir: Vector, step: Vector, mut hit: MoveHit, depth: u32) -> Result<(), Error> {
        let pawn = self.store.is_a(actor, Kind::Pawn);
        let down = grav_dir * MAX_STEP_HEIGHT;
        if hit.normal[2].abs() < MAX_STEP_SIDE_Z {
            self.move_actor(actor, down * (-1.0), Bases::Block)?;
            hit = self.move_actor(actor, step, Bases::Block)?;
        } else if !pawn || hit.normal[2] >= MIN_FLOOR_Z || self.store.physics_of(actor) != Some(EPhysics::Walking) {
            let climb = step + [0.0, 0.0, step.size() * hit.normal[2]].into();
            hit = self.move_actor(actor, climb, Bases::Block)?;
        }
        if hit.time < 1.0 {
            let pushed = hit.actor.filter(|&d| {
                pawn && self.is_human_controlled(actor) && self.store.is_a(d, Kind::Decoration) && self.store.read_or(d, classes::Decoration::bPushable, false) && hit.normal.dot(desired_dir) < -0.9
            });
            if let Some(decoration) = pushed {
                self.store.set(actor, classes::Pawn::bNoVelocityUpdate, Value::Bool(true));
                let mass = self.store.read_or(actor, classes::Actor::Mass, 0.0);
                let share = mass / (mass + self.store.read_or(decoration, classes::Actor::Mass, 0.0));
                if share.is_finite() {
                    self.store.set_vector(actor, classes::Actor::Velocity, self.store.vector(actor, classes::Actor::Velocity) * share);
                }
                self.process_hit_wall(actor, hit.normal, Some(decoration))?;
                if self.store.physics_of(actor) == Some(EPhysics::Falling) {
                    return Ok(());
                }
            } else if hit.normal[2].abs() < MAX_STEP_SIDE_Z && step.dot(step) * hit.time > STEP_AGAIN_SQUARED && depth < 4 {
                // The depth cap is ours: a step blocked under a low ceiling could otherwise repeat forever.
                let landed = self.move_actor(actor, down, Bases::Block)?;
                return self.step_up(actor, grav_dir, desired_dir, step * (1.0 - landed.time), landed, depth + 1);
            }
            self.process_hit_wall(actor, hit.normal, hit.actor)?;
            if self.store.physics_of(actor) == Some(EPhysics::Falling) {
                return Ok(());
            }
            let wall = Vector::new(hit.normal[0], hit.normal[1], 0.0).safe_normal();
            let mut slide = (step - (wall * step.dot(wall))) * (1.0 - hit.time);
            if slide.dot(step) >= 0.0 {
                let again = self.move_actor(actor, slide, Bases::Block)?;
                if again.time < 1.0 {
                    self.process_hit_wall(actor, again.normal, again.actor)?;
                    if self.store.physics_of(actor) == Some(EPhysics::Falling) {
                        return Ok(());
                    }
                    slide = two_wall_adjust(desired_dir, slide, again.normal, wall, again.time);
                    self.move_actor(actor, slide, Bases::Block)?;
                }
            }
        }
        self.move_actor(actor, down, Bases::Block)?;
        Ok(())
    }

    pub(crate) fn smooth_hit_wall(&mut self, actor: ObjectId, hit_normal: Vector, wall: Option<ObjectId>) -> Result<(), Error> {
        let mut normal = hit_normal;
        if let Some(controller) = self.store.read_or(actor, classes::Pawn::Controller, None).filter(|_| self.store.is_a(actor, Kind::Pawn)) {
            if self.store.physics_of(actor) == Some(EPhysics::Walking) {
                normal[2] = 0.0;
            }
            if self.event_bool(controller, crate::states::Event::NotifyHitWall, [Value::Vector(normal), Value::Object(wall)])? {
                return Ok(());
            }
        }
        self.event(actor, crate::states::Event::HitWall, [Value::Vector(normal), Value::Object(wall)])
    }

    pub(super) fn process_hit_wall(&mut self, pawn: ObjectId, hit_normal: Vector, wall: Option<ObjectId>) -> Result<(), Error> {
        const WALL_HIT_DROP: f32 = 35.0;
        let Some(wall) = wall.filter(|&w| !self.store.is_a(w, Kind::Pawn)) else { return Ok(()) };
        let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) else {
            return self.event(pawn, crate::states::Event::HitWall, [Value::Vector(hit_normal), Value::Object(Some(wall))]);
        };
        if self.store.vector(pawn, classes::Actor::Acceleration) == Vector::ZERO {
            return Ok(());
        }
        let mut direction = (self.store.vector(controller, classes::Controller::Destination) - self.store.vector(pawn, classes::Actor::Location)).safe_normal();
        let mut normal = hit_normal;
        if self.store.physics_of(pawn) == Some(EPhysics::Walking) {
            direction[2] = 0.0;
            normal[2] = 0.0;
        }
        let args = [Value::Vector(normal), Value::Object(Some(wall))];
        if direction.dot(normal) <= self.store.read_or(controller, classes::Controller::MinHitWall, 0.0)
            && !self.event_bool(controller, crate::states::Event::NotifyHitWall, args.clone())?
        {
            if self.store.physics_of(pawn) != Some(EPhysics::Falling) {
                self.move_actor(pawn, Vector::new(0.0, 0.0, -WALL_HIT_DROP), Bases::Block)?;
                if let Some(current) = self.store.read_or(pawn, classes::Pawn::Controller, None) {
                    self.adjust_from_wall(current, normal, wall)?;
                }
            }
            self.event(pawn, crate::states::Event::HitWall, args)?;
        }
        Ok(())
    }
}
