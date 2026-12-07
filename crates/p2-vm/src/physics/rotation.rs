use crate::enums::EPhysics;
use crate::{Error, LoaderRef, ObjectId, Value, Vm, Kind};
use super::{Toward, fixed_turn};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(super) fn pawn_rotation(&mut self, pawn: ObjectId, delta: f32) {
        let controller = self.store.read_or(pawn, classes::Pawn::Controller, None);
        let human = controller.is_some_and(|c| self.store.is_a(c, Kind::PlayerController));
        let rotate = match controller {
            Some(c) if human => self.store.read_or(c, classes::Actor::bRotateToDesired, false),
            other => other.is_some(),
        };
        self.store.set(pawn, classes::Actor::bRotateToDesired, Value::Bool(rotate));
        if let Some(c) = controller.filter(|_| human && rotate) {
            let own = self.store.rotator_of(c, classes::Actor::DesiredRotation);
            let mut desired = self.store.rotator_of(pawn, classes::Actor::DesiredRotation);
            desired.pitch = own.pitch;
            desired.yaw = own.yaw;
            self.store.set(pawn, classes::Actor::DesiredRotation, Value::Rotator(desired));
        }
        let physics = self.store.physics_of(pawn);
        let fixed = self.store.read_or(pawn, classes::Actor::bFixedRotationDir, false);
        let rate = self.store.rotator_of(pawn, classes::Actor::RotationRate);
        let turn_rate = match controller {
            Some(c) if human => if rotate { 2.0 * self.store.read_or(c, classes::PlayerController::EnemyTurnSpeed, 0) as f32 } else { 0.0 },
            Some(c) if rotate && self.store.read_or(c, classes::Controller::Enemy, None).is_some_and(|enemy| self.store.read_or(c, classes::Controller::Focus, None) == Some(enemy)) => {
                self.store.rotator_of(c, classes::Actor::RotationRate).yaw.max(rate.yaw) as f32
            }
            _ => rate.yaw as f32,
        };
        let turn = (turn_rate * delta).round() as i32;
        let mut rotation = self.store.rotator_of(pawn, classes::Actor::Rotation);
        let mut desired = self.store.rotator_of(pawn, classes::Actor::DesiredRotation);
        let roll_to_desired = self.store.read_or(pawn, classes::Pawn::bRollToDesired, false);
        if let Some(controller) = controller.filter(|_| rotate) {
            if desired.yaw != rotation.yaw {
                rotation.yaw = fixed_turn(rotation.yaw, desired.yaw, turn, Toward::Desired, fixed);
            }
            if !roll_to_desired && matches!(physics, Some(EPhysics::Walking | EPhysics::Falling | EPhysics::Ladder)) && desired.pitch != 0 {
                desired.pitch = 0;
                self.store.set(pawn, classes::Actor::DesiredRotation, Value::Rotator(desired));
            }
            if !(self.store.read_or(pawn, classes::Pawn::bCrawler, false) && physics == Some(EPhysics::Walking)) && desired.pitch != rotation.pitch {
                rotation.pitch = fixed_turn(rotation.pitch, desired.pitch, turn, Toward::Desired, fixed);
            }
            if self.store.read_or(controller, classes::Actor::bRotateToDesired, false) {
                let mut own = self.store.rotator_of(controller, classes::Actor::Rotation);
                own.yaw = rotation.yaw;
                let own_desired = self.store.rotator_of(controller, classes::Actor::DesiredRotation);
                own.pitch = fixed_turn(own.pitch, own_desired.pitch, turn, Toward::Desired, self.store.read_or(controller, classes::Actor::bFixedRotationDir, false));
                self.store.set(controller, classes::Actor::Rotation, Value::Rotator(own));
            }
        }
        if roll_to_desired {
            if desired.roll != rotation.roll {
                rotation.roll = fixed_turn(rotation.roll, desired.roll, turn, Toward::Desired, fixed);
            }
        } else if rate.roll < 1 {
            rotation.roll = 0;
        } else {
            let ease = (delta * 8.0).min(1.0);
            let roll = rotation.roll & 0xffff;
            rotation.roll = if roll < 0x8000 { ((1.0 - ease) * roll as f32) as i32 } else { (roll as f32 + (0x10000 - roll) as f32 * ease) as i32 };
        }
        if rotation != self.store.rotator_of(pawn, classes::Actor::Rotation) {
            self.store.set(pawn, classes::Actor::Rotation, Value::Rotator(rotation));
        }
    }

    pub(crate) fn actor_rotation(&mut self, actor: ObjectId, delta: f32) -> Result<(), Error> {
        let rate = self.store.rotator_of(actor, classes::Actor::RotationRate);
        if rate == [0; 3].into() || self.store.read_or(actor, classes::Actor::bInterpolating, false) {
            return Ok(());
        }
        let to_desired = self.store.read_or(actor, classes::Actor::bRotateToDesired, false);
        let fixed = self.store.read_or(actor, classes::Actor::bFixedRotationDir, false);
        let desired = self.store.rotator_of(actor, classes::Actor::DesiredRotation);
        let current = self.store.rotator_of(actor, classes::Actor::Rotation);
        if (!to_desired && !fixed) || (to_desired && current == desired) {
            return Ok(());
        }
        let turn = rate.map(|r| (r as f32 * delta) as i32);
        let mut rotation = current;
        for axis in [1, 0, 2] {
            if turn[axis] != 0 && (!to_desired || desired[axis] != rotation[axis]) {
                rotation[axis] = fixed_turn(rotation[axis], desired[axis], turn[axis], if to_desired { Toward::Desired } else { Toward::Spin }, fixed);
            }
        }
        if rotation != current {
            self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
            self.volume_moved(actor);
        }
        if to_desired && rotation == desired {
            self.event(actor, crate::states::Event::EndedRotation, Vec::new())?;
        }
        Ok(())
    }
}
