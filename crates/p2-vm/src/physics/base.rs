use p2_math::{Rotator, Vector};
use crate::enums::EPhysics;
use crate::volumes::{OldZone, ZoneEvents};
use crate::{Error, LoaderRef, NameId, ObjectId, Value, Vm, Kind};
use super::{
    Bases, FIND_BASE_DEPTH, MAX_BASE_CHAIN, MAX_OWNER_CHAIN, Sweep, SweepAgainst, attached_turn, carried_motion,
    keeps_base, stops,
};
use crate::classes;

const ROOT_UNLOCKED: i32 = 0;
const ROOT_LOCKED: i32 = 1;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn carry_attached(&mut self, base: ObjectId, old_location: Vector, delta: Vector, old_rotation: Rotator, rotation: Rotator) -> Result<bool, Error> {
        let attached = self.store.object_list(base, classes::Actor::Attached);
        let turn = attached_turn(old_rotation, rotation);
        for (i, &other) in attached.iter().enumerate() {
            if self.store.is_deleted(other) {
                continue;
            }
            if rotation != old_rotation
                && let Some(controller) = self.store.read_or(other, classes::Pawn::Controller, None).filter(|_| self.store.is_a(other, Kind::Pawn))
            {
                let view = self.store.rotator_of(controller, classes::Actor::Rotation);
                let mut swung = [0, 1, 2].map(|c| view[c].wrapping_add(turn[c]));
                if !self.store.read_or(other, classes::Pawn::bCrawler, false) {
                    swung[2] = view.roll;
                }
                self.store.set(controller, classes::Actor::Rotation, Value::Rotator(swung.into()));
            }
            let motion = carried_motion(delta, old_rotation, rotation, self.store.vector(other, classes::Actor::RelativeLocation));
            let own = self.store.rotator_of(other, classes::Actor::Rotation);
            let own_turned: Rotator = [0, 1, 2].map(|c| own[c].wrapping_add(turn[c])).into();
            if self.is_encroacher(other) {
                let to = self.store.vector(other, classes::Actor::Location) + motion;
                self.move_encroacher(other, to, own_turned)?;
            } else {
                self.store.set(other, classes::Actor::Rotation, Value::Rotator(own_turned));
                self.move_actor(other, motion, Bases::Ignore)?;
            }
            if self.is_blocked_by(other, base)
                && self.primitive_overlaps(base, other)
                && self.event_bool(base, crate::states::Event::EncroachingOn, [Value::Object(Some(other))])?
            {
                self.store.set_vector(base, classes::Actor::Location, old_location);
                self.store.set(base, classes::Actor::Rotation, Value::Rotator(old_rotation));
                self.relocate(base);
                for &earlier in &attached[..i] {
                    self.move_actor(earlier, delta * (-1.0), Bases::Ignore)?;
                }
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(crate) fn update_relative_location(&mut self, actor: ObjectId) {
        if let Some(base) = self.store.read_or(actor, classes::Actor::Base, None)
            && !self.on_bone(actor)
        {
            let offset = self.store.vector(actor, classes::Actor::Location) - self.store.vector(base, classes::Actor::Location);
            self.store.set_vector(actor, classes::Actor::RelativeLocation, offset);
        }
    }

    /// False when an attached actor refused the turn and the old rotation was put back.
    pub(crate) fn turn_attached(&mut self, actor: ObjectId, old_rotation: Rotator) -> Result<bool, Error> {
        if self.store.objects_of(actor, classes::Actor::Attached).flatten().next().is_none() {
            return Ok(true);
        }
        self.turned_in_place(actor, old_rotation)
    }

    pub(super) fn turned_in_place(&mut self, actor: ObjectId, old_rotation: Rotator) -> Result<bool, Error> {
        let (location, rotation) = (self.store.vector(actor, classes::Actor::Location), self.store.rotator_of(actor, classes::Actor::Rotation));
        if !self.carry_attached(actor, location, Vector::ZERO, old_rotation, rotation)? {
            return Ok(false);
        }
        if self.store.read_or(actor, classes::Actor::bCollideActors, false) && !self.store.is_deleted(actor) {
            self.end_touches(actor)?;
        }
        self.set_zone(actor, ZoneEvents::Sent, OldZone::Region)?;
        Ok(true)
    }

    pub(crate) fn immovable(&self, actor: ObjectId) -> bool {
        self.store.read_or(actor, classes::Actor::bStatic, false) || !self.store.read_or(actor, classes::Actor::bMovable, false)
    }

    pub(crate) fn is_based_on(&self, actor: ObjectId, other: ObjectId) -> bool {
        std::iter::successors(self.store.read_or(actor, classes::Actor::Base, None), |&b| self.store.read_or(b, classes::Actor::Base, None)).take(MAX_BASE_CHAIN).any(|b| b == other)
    }

    /// The actor or one of its bases is `other`, or shares `other`'s non-zero `JoinedTag`.
    pub(crate) fn is_joined_to(&self, actor: ObjectId, other: ObjectId) -> bool {
        let tag = self.store.read_or(other, classes::Actor::JoinedTag, 0);
        std::iter::successors(Some(actor), |&b| self.store.read_or(b, classes::Actor::Base, None))
            .take(MAX_BASE_CHAIN + 1)
            .any(|b| b == other || (tag != 0 && self.store.read_or(b, classes::Actor::JoinedTag, 0) == tag))
    }

    pub(crate) fn in_owner_chain(&self, actor: ObjectId, other: ObjectId) -> bool {
        std::iter::successors(self.store.read_or(actor, classes::Actor::Owner, None), |&o| self.store.read_or(o, classes::Actor::Owner, None)).take(MAX_OWNER_CHAIN).any(|o| o == other)
    }

    pub(crate) fn set_base(&mut self, actor: ObjectId, base: Option<ObjectId>, floor: Vector) -> Result<(), Error> {
        if self.store.is_a(actor, Kind::Pawn) {
            self.store.set_vector(actor, classes::Pawn::Floor, floor);
        }
        if base == Some(actor) || base.is_some_and(|b| self.is_based_on(b, actor)) {
            return Ok(());
        }
        let old = self.store.read_or(actor, classes::Actor::Base, None);
        let world = |vm: &Self, b: ObjectId| Some(b) == vm.level || vm.store.read_or(b, classes::Actor::bWorldGeometry, false);
        if old != base {
            if let Some(old) = old.filter(|&o| !world(self, o)) {
                if let Some(Value::Array(attached)) = self.store.get(old, classes::Actor::Attached) {
                    let kept = attached.into_iter().filter(|a| *a != Value::Object(Some(actor))).collect();
                    self.store.set(old, classes::Actor::Attached, Value::Array(kept));
                }
                self.event(old, crate::states::Event::Detach, [Value::Object(Some(actor))])?;
            }
            self.store.set(actor, classes::Actor::Base, Value::Object(base));
            if let Some(new) = base
                && !self.on_bone(actor)
            {
                let offset = self.store.vector(actor, classes::Actor::Location) - self.store.vector(new, classes::Actor::Location);
                self.store.set_vector(actor, classes::Actor::RelativeLocation, offset);
                self.update_relative_rotation(actor);
            }
            if let Some(new) = base.filter(|&b| !world(self, b)) {
                if let Some(Value::Array(mut attached)) = self.store.get(new, classes::Actor::Attached) {
                    attached.push(Value::Object(Some(actor)));
                    self.store.set(new, classes::Actor::Attached, Value::Array(attached));
                }
                self.event(new, crate::states::Event::Attach, [Value::Object(Some(actor))])?;
            }
            self.event(actor, crate::states::Event::BaseChange, Vec::new())?;
        }
        let base = self.store.read_or(actor, classes::Actor::Base, None);
        if base.is_none_or(|b| world(self, b)) && self.on_bone(actor) {
            self.store.set(actor, classes::Actor::AttachmentBone, Value::Name(NameId::NONE));
        }
        Ok(())
    }

    pub(crate) fn on_bone(&self, actor: ObjectId) -> bool {
        self.store.read_or(actor, classes::Actor::AttachmentBone, NameId::NONE) != NameId::NONE
    }

    pub(crate) fn set_physics(&mut self, actor: ObjectId, physics: EPhysics, floor: Option<(Option<ObjectId>, Vector)>) -> Result<(), Error> {
        self.set_physics_byte(actor, physics as u8, floor)
    }

    pub(crate) fn set_physics_byte(&mut self, actor: ObjectId, physics: u8, floor: Option<(Option<ObjectId>, Vector)>) -> Result<(), Error> {
        let old = self.store.read_or(actor, classes::Actor::Physics, 0u8);
        if old == physics {
            return Ok(());
        }
        if EPhysics::from_byte(old) == Some(EPhysics::RootMotion) {
            self.lock_root_motion(actor, ROOT_UNLOCKED);
        }
        self.store.set(actor, classes::Actor::Physics, Value::Byte(physics));
        self.karma_physics_changed(actor, EPhysics::from_byte(old));
        let mode = EPhysics::from_byte(physics);
        if mode.is_some_and(keeps_base) {
            match floor {
                Some((Some(base), normal)) => {
                    if self.store.read_or(actor, classes::Actor::Base, None) != Some(base) {
                        self.set_base(actor, Some(base), normal)?;
                    }
                }
                _ => self.find_base(actor)?,
            }
            if mode == Some(EPhysics::RootMotion) {
                self.lock_root_motion(actor, ROOT_LOCKED);
            }
        } else if self.store.read_or(actor, classes::Actor::Base, None).is_some() {
            self.set_base(actor, None, [0.0, 0.0, 1.0].into())?;
        }
        if mode.is_some_and(stops) {
            self.store.set_vector(actor, classes::Actor::Velocity, Vector::ZERO);
            self.store.set_vector(actor, classes::Actor::Acceleration, Vector::ZERO);
        }
        if let Some(volume) = self.live_physics_volume(actor) {
            self.event(volume, crate::states::Event::PhysicsChangedFor, [Value::Object(Some(actor))])?;
        }
        Ok(())
    }

    pub(super) fn live_physics_volume(&self, actor: ObjectId) -> Option<ObjectId> {
        self.store.read_or(actor, classes::Actor::PhysicsVolume, None).filter(|&v| self.store.object(v).class.is_some())
    }

    pub(crate) fn find_base(&mut self, actor: ObjectId) -> Result<(), Error> {
        let at = self.store.vector(actor, classes::Actor::Location);
        let (radius, height) = self.store.collision_size(actor);
        let hit = self.sweep(actor, Sweep { start: at, delta: [0.0, 0.0, -FIND_BASE_DEPTH].into(), radius, height }, SweepAgainst::WORLD_AND_ACTORS, None);
        let base = hit.actor;
        if self.store.read_or(actor, classes::Actor::Base, None) != base {
            self.set_base(actor, base, hit.normal)?;
        }
        Ok(())
    }

    pub(crate) fn notify_bump(&mut self, actor: ObjectId, other: ObjectId) -> Result<(), Error> {
        if self.store.is_a(actor, Kind::Pawn)
            && let Some(controller) = self.store.read_or(actor, classes::Pawn::Controller, None)
            && self.event_bool(controller, crate::states::Event::NotifyBump, [Value::Object(Some(other))])?
        {
            return Ok(());
        }
        self.event(actor, crate::states::Event::Bump, [Value::Object(Some(other))])
    }
}
