use p2_math::Vector;

use crate::enums::{EPhysics, EProbe};
use crate::physics::PawnStep;
use crate::{Error, Kind, ObjectId, LoaderRef, Value, Vm};
use super::add_time;
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn profile_start(&self) -> Option<std::time::Instant> {
        (self.diagnostics.tick_profile.is_some() || self.diagnostics.script_trace.is_some()).then(std::time::Instant::now)
    }

    pub(crate) fn profile_phase(&mut self, name: &str, start: Option<std::time::Instant>) {
        let Some(start) = start else { return };
        if let Some(profile) = &mut self.diagnostics.tick_profile {
            add_time(profile, name, start.elapsed());
        }
        self.trace_phase(name, start);
    }

    pub fn tick_actor(&mut self, actor: ObjectId, delta: f32) -> Result<(), Error> {
        if self.store.is_deleted(actor) {
            return Ok(());
        }
        if self.frozen(actor) {
            if self.store.is_a(actor, Kind::InternetLink) {
                return self.link_tick(actor);
            }
            return if self.store.is_a(actor, Kind::SceneManager) { self.scene_tick(actor, delta) } else { self.emitter_tick(actor) };
        }
        if self.still_rests(actor)? {
            if self.store.read_or(actor, classes::Actor::LifeSpan, 0.0) != 0.0 {
                let delta = self.owner_time(actor, delta);
                self.age(actor, delta)?;
            }
            return self.emitter_tick(actor);
        }
        if !self.fps_pawn_tick(actor, delta)? {
            return Ok(());
        }
        let delta = self.owner_time(actor, delta);
        let phase = self.profile_start();
        self.update_animation(actor, delta)?;
        self.profile_phase("phase: animation", phase);
        if self.store.is_deleted(actor) {
            return Ok(());
        }
        let phase = self.profile_start();
        if !self.store.is_a(actor, Kind::PlayerController) {
            self.event(actor, crate::states::Event::Tick, [Value::Float(delta)])?;
        } else if self.player() == Some(actor) {
            self.player_tick(actor, delta)?;
        }
        self.profile_phase("phase: Tick event", phase);
        let phase = self.profile_start();
        self.tick(actor, delta)?;
        self.profile_phase("phase: state code", phase);
        if self.store.is_deleted(actor) {
            return Ok(());
        }
        let phase = self.profile_start();
        self.update_timers(actor, delta)?;
        let expired = self.age(actor, delta)?;
        self.profile_phase("phase: timers and lifespan", phase);
        if expired || self.store.is_deleted(actor) {
            return Ok(());
        }
        if self.store.is_a(actor, Kind::Pawn) {
            if self.store.physics_of(actor) != Some(EPhysics::None) {
                let phase = self.profile_start();
                let result = self.pawn_physics(actor, delta);
                self.profile_phase("phase: pawn physics", phase);
                let step = result?;
                let acceleration = self.store.vector(actor, classes::Actor::Acceleration);
                self.store.set_vector(actor, classes::Pawn::OldAcceleration, acceleration);
                if step == PawnStep::Done {
                    self.post_touch(actor)?;
                }
            }
            if self.store.is_deleted(actor) {
                return Ok(());
            }
            let phase = self.profile_start();
            let result = self.pawn_tick_special(actor, delta);
            self.profile_phase("phase: movement animation", phase);
            result
        } else if self.store.is_a(actor, Kind::Mover) {
            self.mover_modes(actor, delta)?;
            if self.store.is_deleted(actor) {
                return Ok(());
            }
            self.actor_rotation(actor, delta)?;
            self.post_touch(actor)
        } else {
            let phase = self.profile_start();
            self.actor_physics(actor, delta)?;
            if self.store.is_deleted(actor) {
                return Ok(());
            }
            self.actor_rotation(actor, delta)?;
            self.post_touch(actor)?;
            self.profile_phase("phase: actor physics", phase);
            if self.store.is_a(actor, Kind::Controller) {
                let phase = self.profile_start();
                if self.store.is_a(actor, Kind::PlayerController) {
                    self.player_sight(actor, delta)?;
                } else {
                    self.controller_tick(actor, delta)?;
                }
                self.profile_phase("phase: controller tick", phase);
            }
            if self.store.is_a(actor, Kind::SceneManager) {
                self.scene_tick(actor, delta)?;
            }
            if self.store.is_a(actor, Kind::LineOfSightTrigger) {
                self.line_of_sight_trigger_tick(actor)?;
            }
            if self.store.is_a(actor, Kind::SunCorona) {
                self.sun_corona_tick(actor)?;
            }
            if self.store.is_a(actor, Kind::InternetLink) {
                self.link_tick(actor)?;
            }
            self.emitter_tick(actor)
        }
    }

    fn age(&mut self, actor: ObjectId, delta: f32) -> Result<bool, Error> {
        let life = self.store.read_or(actor, classes::Actor::LifeSpan, 0.0);
        if life == 0.0 {
            return Ok(false);
        }
        let left = life - delta;
        self.store.set_unstamped(actor, classes::Actor::LifeSpan, Value::Float(left));
        if left > 1e-4 {
            return Ok(false);
        }
        self.destroy(actor)?;
        Ok(true)
    }

    fn update_timers(&mut self, actor: ObjectId, delta: f32) -> Result<(), Error> {
        let rate = self.store.read_or(actor, classes::Actor::TimerRate, 0.0);
        if rate <= 0.0 {
            return Ok(());
        }
        let counter = self.store.read_or(actor, classes::Actor::TimerCounter, 0.0) + delta;
        if counter < rate {
            self.store.set(actor, classes::Actor::TimerCounter, Value::Float(counter));
            return Ok(());
        }
        self.store.set(actor, classes::Actor::TimerCounter, Value::Float(timer_left(counter, rate)));
        if !self.store.read_or(actor, classes::Actor::bTimerLoop, false) {
            self.store.set(actor, classes::Actor::TimerRate, Value::Float(0.0));
        }
        self.event(actor, crate::states::Event::Timer, Vec::new())
    }

    fn frozen(&self, actor: ObjectId) -> bool {
        let stasis = self.store.read_or(actor, classes::Actor::bStasis, false);
        if (!stasis && !self.store.is_a(actor, Kind::Controller)) || self.store.is_a(actor, Kind::FPSPawn) || self.store.is_a(actor, Kind::PlayerController) {
            return false;
        }
        stasis || self.store.read_or(actor, classes::Controller::Pawn, None).is_some_and(|pawn| self.pawn_sleeps_unseen(pawn))
    }

    fn pawn_sleeps_unseen(&self, pawn: ObjectId) -> bool {
        let now = self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0));
        self.store.read_or(pawn, classes::Actor::bStasis, false)
            && matches!(self.store.physics_of(pawn), Some(EPhysics::None | EPhysics::Rotating))
            && now - self.store.read_or(pawn, classes::Actor::LastRenderTime, 0.0) > STASIS_UNSEEN_SECONDS
    }

    fn owner_time(&self, actor: ObjectId, delta: f32) -> f32 {
        let dilation = self.time_dilation();
        if dilation <= 0.0 || dilation == 1.0 {
            return delta;
        }
        let real_time = if self.store.is_a(actor, Kind::Controller) {
            self.store.is_a(actor, Kind::PlayerController)
        } else {
            self.store.read_or(actor, classes::Actor::Owner, None).is_some_and(|owner| {
                self.player() == Some(owner)
                    || self.is_player_pawn(owner)
                    || (self.store.is_a(actor, Kind::FPSPawn) && self.store.read_or(actor, classes::FPSPawn::bIgnoreTimeDilation, false))
            })
        };
        if real_time { delta / dilation } else { delta }
    }

    fn still_rests(&mut self, actor: ObjectId) -> Result<bool, Error> {
        let written = self.store.object(actor).written();
        if self.script.states.rested_at(actor).is_some_and(|at| written < at) {
            return Ok(true);
        }
        let rests = self.rests(actor)?;
        self.script.states.set_rested(actor, rests.then_some(self.store.stamp));
        Ok(rests)
    }

    fn rests(&mut self, actor: ObjectId) -> Result<bool, Error> {
        if [Kind::Pawn, Kind::Controller, Kind::Mover, Kind::SceneManager, Kind::LineOfSightTrigger, Kind::SunCorona, Kind::InternetLink].into_iter().any(|kind| self.store.is_a(actor, kind))
            || self.has_animation(actor)
            || self.store.physics_of(actor) != Some(EPhysics::None)
            || self.store.read_or(actor, classes::Actor::TimerRate, 0.0) > 0.0
        {
            return Ok(false);
        }
        if let Some(state) = self.script.states.of(actor)
            && (state.code.is_some()
                || state.sleep.is_some()
                || state.finish_anim.is_some()
                || state.finish_interpolation.is_some()
                || state.latent_move.is_some())
        {
            return Ok(false);
        }
        if self.store.rotator_of(actor, classes::Actor::RotationRate) != [0; 3].into()
            && !self.store.read_or(actor, classes::Actor::bInterpolating, false)
            && (self.store.read_or(actor, classes::Actor::bRotateToDesired, false) || self.store.read_or(actor, classes::Actor::bFixedRotationDir, false))
        {
            return Ok(false);
        }
        Ok(!self.is_probing(actor, EProbe::Tick as u32)?)
    }

    fn fps_pawn_tick(&mut self, pawn: ObjectId, delta: f32) -> Result<bool, Error> {
        if !self.store.is_a(pawn, Kind::FPSPawn) {
            return Ok(true);
        }
        let now = self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0));
        let rendered = self.store.read_or(pawn, classes::Actor::LastRenderTime, 0.0);
        if let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) {
            if self.store.read_or(controller, classes::Actor::bStasis, false) {
                if !self.store.read_or(pawn, classes::FPSPawn::bSliderStasis, false) && rendered + delta >= now {
                    self.event(controller, crate::states::Event::ComeOutOfStasis, [Value::Bool(false)])?;
                }
            } else {
                let wait = self.store.read_or(pawn, classes::FPSPawn::TimeTillStasis, 0.0);
                if self.store.read_or(pawn, classes::FPSPawn::bAllowStasis, false) && wait > 0.0 && now - rendered > wait && !self.store.read_or(controller, classes::FPSController::bPendingStasis, false) {
                    self.store.set(controller, classes::FPSController::bPendingStasis, Value::Bool(true));
                }
            }
            if self.store.read_or(controller, classes::Actor::bStasis, false) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn tick_actors(&mut self, delta: f32) -> Result<(), Error> {
        self.world.frame += 1;
        let actors: Vec<ObjectId> = self.actors().filter(|&o| self.store.is_a(o, Kind::Actor)).collect();
        for actor in actors {
            self.tick_actor(actor, delta)?;
        }
        Ok(())
    }
}

const ACCELERATION_STEPS: f32 = 10.0;
const ACCELERATION_STEP: f32 = 0.1;
const STASIS_UNSEEN_SECONDS: f32 = 5.0;

impl<L: LoaderRef> Vm<L> {
    fn mover_modes(&mut self, mover: ObjectId, delta: f32) -> Result<(), Error> {
        match self.store.physics_of(mover) {
            Some(EPhysics::Falling | EPhysics::Projectile | EPhysics::Trailer) => self.actor_physics(mover, delta),
            _ => self.mover_physics(mover, delta),
        }
    }

    pub(crate) fn autonomous_physics(&mut self, actor: ObjectId, delta: f32) -> Result<(), Error> {
        let acceleration = quantized_acceleration(self.store.vector(actor, classes::Actor::Acceleration));
        self.store.set_vector(actor, classes::Actor::Acceleration, acceleration);
        match self.store.physics_of(actor) {
            Some(EPhysics::None) => return Ok(()),
            _ if self.store.is_a(actor, Kind::Pawn) => {
                if self.pawn_physics(actor, delta)? == PawnStep::FellOut {
                    return Ok(());
                }
                let acceleration = self.store.vector(actor, classes::Actor::Acceleration);
                self.store.set_vector(actor, classes::Pawn::OldAcceleration, acceleration);
            }
            _ if self.store.is_a(actor, Kind::Mover) => {
                self.mover_modes(actor, delta)?;
                self.actor_rotation(actor, delta)?;
            }
            _ => {
                self.actor_physics(actor, delta)?;
                self.actor_rotation(actor, delta)?;
            }
        }
        self.post_touch(actor)
    }

    fn post_touch(&mut self, actor: ObjectId) -> Result<(), Error> {
        let Some(pending) = self.store.read_or(actor, classes::Actor::PendingTouch, None) else { return Ok(()) };
        self.event(pending, crate::states::Event::PostTouch, [Value::Object(Some(actor))])?;
        let Some(pending) = self.store.read_or(actor, classes::Actor::PendingTouch, None) else { return Ok(()) };
        let next = self.store.read_or(pending, classes::Actor::PendingTouch, None);
        self.store.set(actor, classes::Actor::PendingTouch, Value::Object(next));
        self.store.set(pending, classes::Actor::PendingTouch, Value::Object(None));
        Ok(())
    }
}

fn quantized_acceleration(acceleration: Vector) -> Vector {
    [0, 1, 2].map(|i| (acceleration[i] * ACCELERATION_STEPS) as i32 as f32 * ACCELERATION_STEP).into()
}

fn timer_left(counter: f32, rate: f32) -> f32 {
    counter - (counter / rate).trunc() * rate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autonomous_physics_truncates_acceleration_to_tenths() {
        let rounded = quantized_acceleration([12.345, -0.07, -99.99].into());
        assert_eq!([rounded[0], rounded[1], rounded[2]], [123.0 * ACCELERATION_STEP, 0.0, -999.0 * ACCELERATION_STEP]);
    }

    #[test]
    fn autonomous_physics_without_physics_leaves_the_touch_queue() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let class = package.class("Actor", None);
        package.property(class, "Physics", PropertyType::Byte, 0);
        package.property(class, "Acceleration", PropertyType::Struct(vector), 0);
        package.property(class, "PendingTouch", PropertyType::Object, 0);
        let dir = package.write_to_temp("autonomous-no-physics").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let [actor, waiting] = [(); 2].map(|()| vm.new_object(class, None));
        vm.store.set(actor, classes::Actor::Acceleration, Value::Vector([12.345, 0.0, 0.0].into()));
        vm.store.set(actor, classes::Actor::PendingTouch, Value::Object(Some(waiting)));
        vm.autonomous_physics(actor, 0.1).unwrap();
        assert_eq!(vm.store.read_or(actor, classes::Actor::PendingTouch, None), Some(waiting));
        assert_eq!(vm.store.vector(actor, classes::Actor::Acceleration)[0], 123.0 * ACCELERATION_STEP);
    }

    #[test]
    fn a_pawn_that_fell_out_of_the_world_gives_no_pending_touch() {
        use p2_test_package::token::Token;
        use p2_test_package::{PackageBuilder, PropertyType, Script};
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let actor = package.class("Actor", None);
        package.property(actor, "Location", PropertyType::Struct(vector), 0);
        package.property(actor, "Physics", PropertyType::Byte, 0);
        let deleted = package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
        package.property(actor, "PendingTouch", PropertyType::Object, 0);
        let touched = package.int_property(actor, "Touched", 0);
        let post_touch = package.function(actor, "PostTouch", 0);
        package.script(post_touch, Script::new().token(Token::Let).token(Token::InstanceVariable).object(touched).token(Token::IntConst).int(1).token(Token::Return).token(Token::Nothing));
        let pawn = package.class("Pawn", Some(actor));
        package.property(pawn, "Controller", PropertyType::Object, 0);
        let fell = package.function(pawn, "FellOutOfWorld", 0);
        package.script(fell, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(deleted).token(Token::True).token(Token::Return).token(Token::Nothing));
        let level = package.class("LevelInfo", Some(actor));
        package.property(level, "KillZ", PropertyType::Float, 0);
        let dir = package.write_to_temp("fell-out-post-touch").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let [actor, pawn, level] = ["Actor", "Pawn", "LevelInfo"].map(|name| vm.find_class("Fixture", name).unwrap());
        let (toucher, faller, level) = (vm.new_object(actor, None), vm.new_object(pawn, None), vm.new_object(level, None));
        vm.store.set(level, classes::ZoneInfo::KillZ, Value::Float(-50.0));
        vm.level = Some(level);
        vm.store.set(faller, classes::Pawn::Controller, Value::Object(Some(toucher)));
        vm.store.set(faller, classes::Actor::Physics, Value::Byte(EPhysics::Walking as u8));
        vm.store.set(faller, classes::Actor::Location, Value::Vector([0.0, 0.0, -100.0].into()));
        vm.store.set(faller, classes::Actor::PendingTouch, Value::Object(Some(toucher)));
        vm.autonomous_physics(faller, 0.1).unwrap();
        assert!(vm.store.is_deleted(faller));
        assert_eq!(vm.store.get(toucher, "Touched"), Some(Value::Int(0)));
    }

    #[test]
    fn timer_keeps_only_the_part_of_a_period_after_a_hitch() {
        assert!((timer_left(0.43, 0.1) - 0.03).abs() < 1e-5);
        assert!((timer_left(0.125, 0.1) - 0.025).abs() < 1e-5);
        assert!(timer_left(0.5, 0.5).abs() < 1e-6);
    }
}
