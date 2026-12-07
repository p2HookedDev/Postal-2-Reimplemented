use p2_math::{Rotator, Vector};
use crate::enums::{EDrawType, EPhysics};
use crate::{Error, LoaderRef, ObjectId, Value, Vm, Kind};
use super::{Toward, fixed_turn};
use crate::classes;

const BANK_MIN_SPEED_SQUARED: f32 = 40000.0;
const BANK_MIN_ACCELERATION_SQUARED: f32 = 10000.0;
const WALKING_MAX_ROLL: f32 = 4096.0;
const MAX_ROLL: f32 = 28000.0;
const BANK_EASE_RATE: f32 = 5.0;
const LEVEL_EASE_RATE: f32 = 8.0;
const HALF_TURN: i32 = 0x8000;
const FULL_TURN: i32 = 0x10000;

impl<L: LoaderRef> Vm<L> {
    pub(super) fn pawn_rotation(&mut self, pawn: ObjectId, delta: f32, old_velocity: Vector) -> Result<(), Error> {
        let controller = self.store.read_or(pawn, classes::Pawn::Controller, None);
        let human = controller.is_some_and(|c| self.store.is_a(c, Kind::PlayerController));
        let rotate = match controller {
            Some(c) if human => self.store.read_or(c, classes::Actor::bRotateToDesired, false),
            other => other.is_some(),
        };
        self.store.set(pawn, classes::Actor::bRotateToDesired, Value::Bool(rotate));
        let fixed = false;
        self.store.set(pawn, classes::Actor::bFixedRotationDir, Value::Bool(fixed));
        if let Some(c) = controller.filter(|_| human && rotate) {
            let own = self.store.rotator_of(c, classes::Actor::DesiredRotation);
            let mut desired = self.store.rotator_of(pawn, classes::Actor::DesiredRotation);
            desired.pitch = own.pitch;
            desired.yaw = own.yaw;
            self.store.set(pawn, classes::Actor::DesiredRotation, Value::Rotator(desired));
        }
        let physics = self.store.physics_of(pawn);
        let on_floor = matches!(physics, Some(EPhysics::Walking | EPhysics::RootMotion));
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
        let crawler = self.store.read_or(pawn, classes::Pawn::bCrawler, false);
        let ladder = self.store.read_or(pawn, classes::Pawn::OnLadder, None).filter(|_| physics == Some(EPhysics::Ladder));
        if let Some(ladder) = ladder {
            rotation = self.store.rotator_of(ladder, classes::LadderVolume::WallDir);
        } else if let Some(controller) = controller.filter(|_| rotate) {
            if desired.yaw != rotation.yaw {
                rotation.yaw = fixed_turn(rotation.yaw, desired.yaw, turn, Toward::Desired, fixed);
            }
            if !roll_to_desired && (on_floor || physics == Some(EPhysics::Falling)) && desired.pitch != 0 {
                desired.pitch = 0;
                self.store.set(pawn, classes::Actor::DesiredRotation, Value::Rotator(desired));
            }
            if !(crawler && on_floor) && desired.pitch != rotation.pitch {
                rotation.pitch = fixed_turn(rotation.pitch, desired.pitch, turn, Toward::Desired, fixed);
            }
            if self.store.read_or(controller, classes::Actor::bRotateToDesired, false) {
                let mut own = self.store.rotator_of(controller, classes::Actor::Rotation);
                own.yaw = rotation.yaw;
                let own_desired = self.store.rotator_of(controller, classes::Actor::DesiredRotation);
                own.pitch = fixed_turn(own.pitch, own_desired.pitch, turn, Toward::Desired, fixed);
                self.store.set(controller, classes::Actor::Rotation, Value::Rotator(own));
            }
        }
        match (roll_to_desired, crawler, on_floor) {
            (true, ..) => {
                if desired.roll != rotation.roll {
                    rotation.roll = fixed_turn(rotation.roll, desired.roll, turn, Toward::Desired, fixed);
                }
            }
            (false, true, true) => rotation = crate::projectile::slope_rotation(self.store.vector(pawn, classes::Pawn::Floor), rotation),
            (false, true, false) => {
                let straighten = (rate.yaw as f32 * delta) as i32;
                rotation.pitch = fixed_turn(rotation.pitch, 0, straighten, Toward::Desired, fixed);
                rotation.roll = fixed_turn(rotation.roll, 0, straighten, Toward::Desired, fixed);
            }
            (false, false, _) if rate.roll < 1 => rotation.roll = 0,
            (false, false, _) => rotation.roll = self.banked_roll(pawn, rotation, delta, old_velocity),
        }
        if rotation != self.store.rotator_of(pawn, classes::Actor::Rotation) {
            self.turn_actor(pawn, rotation)?;
        }
        Ok(())
    }

    /// The roll of a pawn leaning into its turn; banking also moves the stored roll to the target's side of the circle.
    fn banked_roll(&mut self, pawn: ObjectId, rotation: Rotator, delta: f32, old_velocity: Vector) -> i32 {
        let walking = self.store.physics_of(pawn) == Some(EPhysics::Walking);
        let rate_roll = self.store.rotator_of(pawn, classes::Actor::RotationRate).roll;
        let velocity = self.store.vector(pawn, classes::Actor::Velocity);
        let acceleration = (velocity - old_velocity) * (1.0 / delta);
        let banks = (!walking || velocity.size_squared() >= BANK_MIN_SPEED_SQUARED) && acceleration.size_squared() > BANK_MIN_ACCELERATION_SQUARED;
        if !banks {
            return level_roll(rotation.roll, delta);
        }
        let max_roll = if walking { WALKING_MAX_ROLL } else { MAX_ROLL };
        let side = Rotator { roll: 0, ..rotation }.unrotate(acceleration)[1];
        let lean = side * max_roll / self.store.read_or(pawn, classes::Pawn::AccelRate, 0.0);
        let target = if side <= 0.0 { ((lean + FULL_TURN as f32) as i32).max(FULL_TURN - rate_roll) } else { (lean as i32).min(rate_roll) };
        let mut current = self.store.rotator_of(pawn, classes::Actor::Rotation);
        current.roll = same_side(current.roll & 0xffff, target);
        self.store.set(pawn, classes::Actor::Rotation, Value::Rotator(current));
        let ease = (delta * BANK_EASE_RATE).min(1.0);
        ((1.0 - ease) * current.roll as f32 + target as f32 * ease) as i32
    }

    pub(crate) fn actor_rotation(&mut self, actor: ObjectId, delta: f32) -> Result<(), Error> {
        let rate = self.store.rotator_of(actor, classes::Actor::RotationRate);
        if rate == [0; 3].into() || self.store.read_or(actor, classes::Actor::bInterpolating, false) || self.immovable(actor) {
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
            self.turn_actor(actor, rotation)?;
        }
        if !self.store.is_deleted(actor)
            && self.store.read_or(actor, classes::Actor::bRotateToDesired, false)
            && self.store.rotator_of(actor, classes::Actor::Rotation) == self.store.rotator_of(actor, classes::Actor::DesiredRotation)
        {
            self.event(actor, crate::states::Event::EndedRotation, Vec::new())?;
        }
        Ok(())
    }

    /// A move by no distance to a new rotation; false when an encroached or carried actor refused it.
    pub(crate) fn turn_actor(&mut self, actor: ObjectId, rotation: Rotator) -> Result<bool, Error> {
        let carries = self.store.objects_of(actor, classes::Actor::Attached).flatten().next().is_some();
        let solid_mesh = self.store.read_or(actor, classes::Actor::bBlockActors, false)
            && self.draw_type_of(actor) == Some(EDrawType::StaticMesh)
            && !self.store.read_or(actor, classes::Actor::bUseCylinderCollision, false);
        let full_move = carries || solid_mesh;
        if full_move && self.is_encroacher(actor) {
            let location = self.store.vector(actor, classes::Actor::Location);
            return self.move_encroacher(actor, location, rotation);
        }
        let old_rotation = self.store.rotator_of(actor, classes::Actor::Rotation);
        self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
        self.volume_moved(actor);
        self.relocate(actor);
        if full_move { self.turned_in_place(actor, old_rotation) } else { Ok(true) }
    }
}

fn same_side(roll: i32, target: i32) -> i32 {
    match target <= HALF_TURN {
        true if roll > HALF_TURN => roll - FULL_TURN,
        false if roll < HALF_TURN => roll + FULL_TURN,
        _ => roll,
    }
}

/// Not wrapped first, so a negative roll rises to 0.
fn level_roll(roll: i32, delta: f32) -> i32 {
    let ease = (delta * LEVEL_EASE_RATE).min(1.0);
    if roll < HALF_TURN { ((1.0 - ease) * roll as f32) as i32 } else { ((FULL_TURN - roll) as f32 * ease + roll as f32) as i32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banking_moves_the_current_roll_to_the_target_side() {
        assert_eq!(same_side(65000, 100), -536);
        assert_eq!(same_side(100, 60000), 65636);
        assert_eq!(same_side(100, 200), 100);
        assert_eq!(same_side(65000, 60000), 65000);
    }

    #[test]
    fn roll_eases_back_to_level_from_either_side() {
        assert_eq!(level_roll(1000, 0.0625), 500);
        assert_eq!(level_roll(65000, 0.0625), 65268);
        assert_eq!(level_roll(-536, 1.0), 0);
    }
}
