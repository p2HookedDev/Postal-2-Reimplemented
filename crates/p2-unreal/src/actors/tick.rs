use p2_math::{Vector, trunc_i32};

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
            return if self.store.is_a(actor, Kind::SceneManager) { self.scene_tick(actor, delta) } else { self.emitter_tick(actor, delta) };
        }
        if self.still_rests(actor) {
            if self.store.read_or(actor, classes::Actor::LifeSpan, 0.0) != 0.0 {
                let delta = self.owner_time(actor, delta);
                self.age(actor, delta)?;
            }
            return self.emitter_tick(actor, delta);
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
            self.emitter_tick(actor, delta)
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
        self.store.read_or(pawn, classes::Actor::bStasis, false)
            && matches!(self.store.physics_of(pawn), Some(EPhysics::None | EPhysics::Rotating))
            && self.render_age(pawn) > STASIS_UNSEEN_SECONDS
            && self.net_mode() == Some(crate::enums::ENetMode::Standalone)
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

    fn still_rests(&mut self, actor: ObjectId) -> bool {
        let written = self.store.object(actor).written();
        if self.script.states.rested_at(actor).is_some_and(|at| written < at) {
            return true;
        }
        let rests = self.rests(actor);
        self.script.states.set_rested(actor, rests.then_some(self.store.stamp));
        rests
    }

    fn rests(&self, actor: ObjectId) -> bool {
        if [Kind::Pawn, Kind::Controller, Kind::Mover, Kind::SceneManager, Kind::LineOfSightTrigger, Kind::SunCorona, Kind::InternetLink].into_iter().any(|kind| self.store.is_a(actor, kind))
            || self.has_animation(actor)
            || self.store.physics_of(actor) != Some(EPhysics::None)
            || self.store.read_or(actor, classes::Actor::TimerRate, 0.0) > 0.0
        {
            return false;
        }
        if let Some(state) = self.script.states.of(actor)
            && (state.code.is_some() || state.latent != crate::states::Latent::Idle)
        {
            return false;
        }
        if self.store.rotator_of(actor, classes::Actor::RotationRate) != [0; 3].into()
            && !self.store.read_or(actor, classes::Actor::bInterpolating, false)
            && (self.store.read_or(actor, classes::Actor::bRotateToDesired, false) || self.store.read_or(actor, classes::Actor::bFixedRotationDir, false))
        {
            return false;
        }
        !self.is_probing(actor, EProbe::Tick as u32)
    }

    fn fps_pawn_tick(&mut self, pawn: ObjectId, delta: f32) -> Result<bool, Error> {
        if !self.store.is_a(pawn, Kind::FPSPawn) {
            return Ok(true);
        }
        let now = self.world.time_seconds;
        let rendered = self.store.read_or(pawn, classes::Actor::LastRenderTime, 0.0);
        if let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) {
            if self.store.read_or(controller, classes::Actor::bStasis, false) {
                if !self.store.read_or(pawn, classes::FPSPawn::bSliderStasis, false) && f64::from(rendered + delta) >= now {
                    self.event(controller, crate::states::Event::ComeOutOfStasis, [Value::Bool(false)])?;
                }
            } else {
                let wait = self.store.read_or(pawn, classes::FPSPawn::TimeTillStasis, 0.0);
                if self.store.read_or(pawn, classes::FPSPawn::bAllowStasis, false) && wait > 0.0 && f64::from(rendered + wait) < now && !self.store.read_or(controller, classes::FPSController::bPendingStasis, false) {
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
const STASIS_UNSEEN_SECONDS: f64 = 5.0;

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
    [0, 1, 2].map(|i| trunc_i32(acceleration[i] * ACCELERATION_STEPS) as f32 * ACCELERATION_STEP).into()
}

fn timer_left(counter: f32, rate: f32) -> f32 {
    counter - (counter / rate).trunc() * rate
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-unreal/actors/tick/stasis.rs"]
mod stasis;

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-unreal/actors/tick.rs"]
mod tests;
