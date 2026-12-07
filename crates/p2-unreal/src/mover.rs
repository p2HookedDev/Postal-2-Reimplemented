use p2_collision::mesh_box_overlaps;

use p2_math::{Rotator, Vector};
use crate::enums::EPhysics;
use crate::volumes::{OldZone, ZoneEvents};
use crate::interp::{float, int};
use crate::physics::{Bases, nearly_zero};
use crate::world::trace;
use crate::{Error, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const MV_GLIDE_BY_TIME: u8 = 1;
const KEY_COUNT: usize = 8;
const ROTATION_PUSH: f32 = 1.5;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn mover_physics(&mut self, mover: ObjectId, delta: f32) -> Result<(), Error> {
        if self.store.physics_of(mover) != Some(EPhysics::MovingBrush) {
            return Ok(());
        }
        let start = self.store.vector(mover, classes::Actor::Location);
        let key = self.store.read_or(mover, classes::Mover::KeyNum, 0).clamp(0, KEY_COUNT as i32) as usize;
        let mut left = delta;
        while left > 0.0 && self.store.read_or(mover, classes::Actor::bInterpolating, false) {
            let alpha = self.store.read_or(mover, classes::Mover::PhysAlpha, 0.0);
            let mut new_alpha = self.store.read_or(mover, classes::Mover::PhysRate, 0.0) * left + alpha;
            if new_alpha > 1.0 {
                left *= (new_alpha - 1.0) / (new_alpha - alpha);
                new_alpha = 1.0;
            } else {
                left = 0.0;
            }
            let eased = if self.store.read_or(mover, classes::Mover::MoverGlideType, 0u8) == MV_GLIDE_BY_TIME {
                3.0 * new_alpha * new_alpha - 2.0 * new_alpha * new_alpha * new_alpha
            } else {
                new_alpha
            };
            let target: Vector = self.key_members(mover, classes::Mover::KeyPos, key).map_or(Vector::ZERO, |members| members.map(|m| float(&m)).into());
            let (base, old) = (self.store.vector(mover, classes::Mover::BasePos), self.store.vector(mover, classes::Mover::OldPos));
            let location = [0, 1, 2].map(|i| old[i] + (base[i] + target[i] - old[i]) * eased);
            let target: Rotator = self.key_members(mover, classes::Mover::KeyRot, key).map_or(Rotator::new(0, 0, 0), |members| members.map(|m| int(&m)).into());
            let (base, old) = (self.store.rotator_of(mover, classes::Mover::BaseRot), self.store.rotator_of(mover, classes::Mover::OldRot));
            let rotation = [0, 1, 2].map(|i| {
                let difference = base[i].wrapping_add(target[i]).wrapping_sub(old[i]);
                old[i].wrapping_add((difference as f32 * eased) as i32)
            });
            let moved = if self.is_encroacher(mover) {
                self.move_encroacher(mover, location.into(), rotation.into())?
            } else {
                let delta = Vector::from(location) - self.store.vector(mover, classes::Actor::Location);
                self.move_actor_turning(mover, delta, rotation.into(), Bases::Block)?.moved
            };
            if !moved {
                if new_alpha <= alpha {
                    break;
                }
                continue;
            }
            self.store.set(mover, classes::Mover::PhysAlpha, Value::Float(new_alpha));
            if new_alpha == 1.0 {
                self.store.set(mover, classes::Actor::bInterpolating, Value::Bool(false));
                self.event(mover, crate::states::Event::KeyFrameReached, Vec::new())?;
            }
        }
        if delta > 0.0 {
            let end = self.store.vector(mover, classes::Actor::Location);
            self.store.set(mover, classes::Actor::Velocity, Value::Vector([0, 1, 2].map(|i| (end[i] - start[i]) / delta).into()));
        }
        Ok(())
    }

    /// Away from key 0 the key is rewritten relative to key 0, as retail's editor move does.
    pub(crate) fn mover_edit_change(&mut self, mover: ObjectId) {
        let minus = |a: Rotator, b: Rotator| -> Rotator { [0, 1, 2].map(|i| a[i].wrapping_sub(b[i])).into() };
        let plus = |a: Rotator, b: Rotator| -> Rotator { [0, 1, 2].map(|i| a[i].wrapping_add(b[i])).into() };
        let key_pos = |vm: &Self, key| -> Vector { vm.key_members(mover, classes::Mover::KeyPos, key).map_or(Vector::ZERO, |members| members.map(|m| float(&m)).into()) };
        let key_rot = |vm: &Self, key| -> Rotator { vm.key_members(mover, classes::Mover::KeyRot, key).map_or(Rotator::ZERO, |members| members.map(|m| int(&m)).into()) };
        let key = usize::from(self.store.read_or(mover, classes::Mover::KeyNum, 0u8)).min(KEY_COUNT - 1);
        self.store.set(mover, classes::Mover::KeyNum, Value::Byte(key as u8));
        let base_pos = self.store.location(mover) - self.store.vector(mover, classes::Mover::OldPos);
        let base_rot = minus(self.store.rotation(mover), self.store.rotator_of(mover, classes::Mover::OldRot));
        let (mut old_pos, mut old_rot) = (key_pos(self, key), key_rot(self, key));
        let (location, rotation) = (base_pos + old_pos, plus(base_rot, old_rot));
        let (base_pos, base_rot) = if key == 0 {
            (location - old_pos, minus(rotation, old_rot))
        } else {
            old_pos = location - (base_pos + key_pos(self, 0));
            old_rot = minus(rotation, plus(base_rot, key_rot(self, 0)));
            self.store.set_element(mover, classes::Mover::KeyPos, key, Value::Vector(old_pos));
            self.store.set_element(mover, classes::Mover::KeyRot, key, Value::Rotator(old_rot));
            (base_pos, base_rot)
        };
        for (property, value) in [(classes::Mover::BasePos, base_pos), (classes::Mover::OldPos, old_pos), (classes::Actor::Location, base_pos + old_pos)] {
            self.store.set_vector(mover, property, value);
        }
        for (property, value) in [(classes::Mover::BaseRot, base_rot), (classes::Mover::OldRot, old_rot), (classes::Actor::Rotation, rotation)] {
            self.store.set(mover, property, Value::Rotator(value));
        }
    }

    fn key_members(&self, mover: ObjectId, property: impl crate::PropertyName, key: usize) -> Option<[Value; 3]> {
        let field = self.store.field(mover, property)?;
        let crate::memory::Shape::Struct(id) = field.shape else { return None };
        if key >= field.dim as usize {
            return None;
        }
        let base = field.word + key as u32 * field.words;
        let words = &self.store.object(mover).mem().words;
        Some(self.store.memory.get(id).head.map(|(word, shape)| crate::memory::scalar(words.get((base + word) as usize).copied().unwrap_or(0), shape)))
    }

    pub(crate) fn move_encroacher(&mut self, mover: ObjectId, location: Vector, rotation: Rotator) -> Result<bool, Error> {
        if self.immovable(mover) {
            return Ok(false);
        }
        if nearly_zero(location - self.store.vector(mover, classes::Actor::Location)) && rotation == self.store.rotator_of(mover, classes::Actor::Rotation) {
            return Ok(true);
        }
        if self.check_encroachment(mover, location, rotation)? {
            return Ok(false);
        }
        let (old_location, old_rotation) = (self.store.vector(mover, classes::Actor::Location), self.store.rotator_of(mover, classes::Actor::Rotation));
        self.place_mover(mover, location, rotation);
        if !self.carry_attached(mover, old_location, location - old_location, old_rotation, rotation)? {
            return Ok(false);
        }
        self.update_relative_location(mover);
        self.set_zone(mover, ZoneEvents::Sent, OldZone::Region)?;
        self.update_touching(mover)?;
        Ok(true)
    }

    pub(crate) fn check_encroachment(&mut self, mover: ObjectId, location: Vector, rotation: Rotator) -> Result<bool, Error> {
        let overlapped = self.posed(mover, location, rotation, |vm| vm.encroached_blockers(mover));
        for &other in &overlapped {
            if self.store.is_deleted(other) {
                continue;
            }
            if !self.is_encroacher(other) && self.pushed_clear(mover, other, location, rotation)? {
                continue;
            }
            if self.event_bool(mover, crate::states::Event::EncroachingOn, [Value::Object(Some(other))])? {
                return Ok(true);
            }
        }
        for other in overlapped {
            if !self.store.is_deleted(other) {
                self.event(other, crate::states::Event::EncroachedBy, [Value::Object(Some(mover))])?;
            }
        }
        Ok(false)
    }

    pub(crate) fn pushed_clear(&mut self, mover: ObjectId, other: ObjectId, location: Vector, rotation: Rotator) -> Result<bool, Error> {
        let (old_location, old_rotation) = (self.store.vector(mover, classes::Actor::Location), self.store.rotator_of(mover, classes::Actor::Rotation));
        let at = self.store.vector(other, classes::Actor::Location);
        let mut push = location - old_location;
        if rotation != old_rotation {
            let swung = location + turned(old_rotation, rotation, at - old_location);
            push += (swung - at) * ROTATION_PUSH;
        }
        self.move_smooth(other, push)?;
        let volume = self.store.is_a(other, Kind::Volume);
        if self.posed(mover, location, rotation, |vm| if volume { vm.shapes_overlap(mover, other) } else { vm.primitive_overlaps(mover, other) }) {
            return Ok(false);
        }
        // As retail, the push back meets the mover at its new place but its old turn.
        self.posed(mover, location, old_rotation, |vm| vm.move_actor(other, push * (-1.0), Bases::Block))?;
        Ok(true)
    }

    fn encroached_blockers(&mut self, mover: ObjectId) -> Vec<ObjectId> {
        let Some((min, max)) = self.shape_reach(mover) else { return Vec::new() };
        let mut found = Vec::new();
        let nearby = self.colliders_near([min[0], min[1]], [max[0], max[1]], 0.0);
        let blocking = self.blocking(mover);
        let encroacher = self.is_encroacher(mover);
        for other in nearby.iter().map(|e| e.actor) {
            if Some(other) != self.level
                && !self.store.is_deleted(other)
                && self.store.is_a(other, Kind::Actor)
                && self.may_overlap(mover, other)
                && !(encroacher && self.store.read_or(other, classes::Actor::bWorldGeometry, false))
                && self.should_trace(other, Some(mover), trace::ALL_COLLIDING)
                && self.blocked_by_actor(blocking, other)
                && self.primitive_overlaps(mover, other)
            {
                found.push(other);
            }
        }
        self.give_entries(nearby);
        found
    }

    pub(crate) fn primitive_overlaps(&mut self, mover: ObjectId, other: ObjectId) -> bool {
        let (radius, height) = self.store.collision_size(other);
        let (center, extent) = (self.store.vector(other, classes::Actor::Location), Vector::new(radius, radius, height));
        if self.reach_misses_box(mover, center, extent) {
            return false;
        }
        let Some(shape) = self.fill_shape(mover).and_then(|placement| self.placed_shape(mover, &placement)) else { return false };
        mesh_box_overlaps([&*shape.boxes], center, extent)
    }

    fn posed<T>(&mut self, mover: ObjectId, location: Vector, rotation: Rotator, f: impl FnOnce(&mut Self) -> T) -> T {
        let (old_location, old_rotation) = (self.store.vector(mover, classes::Actor::Location), self.store.rotator_of(mover, classes::Actor::Rotation));
        self.store.set_vector(mover, classes::Actor::Location, location);
        self.store.set(mover, classes::Actor::Rotation, Value::Rotator(rotation));
        let result = f(self);
        self.store.set_vector(mover, classes::Actor::Location, old_location);
        self.store.set(mover, classes::Actor::Rotation, Value::Rotator(old_rotation));
        result
    }

    fn place_mover(&mut self, mover: ObjectId, location: Vector, rotation: Rotator) {
        self.store.set_vector(mover, classes::Actor::Location, location);
        self.store.set(mover, classes::Actor::Rotation, Value::Rotator(rotation));
        self.relocate(mover);
    }

    pub(crate) fn finish_interpolation(&mut self, actor: ObjectId) {
        self.script.latent.sleep = Some(0.0);
        self.script.latent.interpolation = Some(actor);
    }

    pub(crate) fn interpolation_finished(&self, actor: ObjectId) -> bool {
        !self.store.read_or(actor, classes::Actor::bInterpolating, false)
    }
}

pub(crate) fn turned(from: Rotator, to: Rotator, offset: Vector) -> Vector {
    to.rotate(from.unrotate(offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turned_offsets_follow_the_rotation() {
        let swung = turned([0, 0, 0].into(), [0, 16384, 0].into(), [100.0, 0.0, 0.0].into());
        assert!(swung[0].abs() < 1e-3 && (swung[1] - 100.0).abs() < 1e-3, "{swung:?}");
        let kept = turned([0, 8000, 0].into(), [0, 8000, 0].into(), [30.0, -40.0, 5.0].into());
        assert!((0..3).all(|i| (kept[i] - [30.0, -40.0, 5.0][i]).abs() < 1e-3), "{kept:?}");
    }
}
