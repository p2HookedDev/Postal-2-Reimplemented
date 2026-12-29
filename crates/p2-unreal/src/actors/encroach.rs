use p2_math::Vector;
use crate::find_spot::Placing;
use crate::volumes::{OldZone, ZoneEvents};
use crate::{Error, Kind, ObjectId, LoaderRef, Value, Vm};
use super::{Encroachment, FarMove, cylinders_meet, encroachment_tested};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(super) fn actor_encroachment(&mut self, actor: ObjectId, at: Vector) -> Result<bool, Error> {
        let encroacher = self.is_encroacher(actor);
        let tested = encroachment_tested([
            self.store.read_or(actor, classes::Actor::bCollideActors, false),
            self.store.read_or(actor, classes::Actor::bBlockActors, false),
            self.store.read_or(actor, classes::Actor::bBlockPlayers, false),
            encroacher,
        ]);
        if !tested {
            return Ok(false);
        }
        let found: Vec<ObjectId> = self
            .at_location(actor, at, |vm| vm.encroachment_found(actor))
            .into_iter()
            .filter(|&other| Some(other) != self.level && !self.is_joined_to(other, actor))
            .collect();
        let rotation = self.store.rotator_of(actor, classes::Actor::Rotation);
        for &other in &found {
            if self.store.is_deleted(other) || !self.is_blocked_by(actor, other) {
                continue;
            }
            if encroacher && !self.is_encroacher(other) && self.pushed_clear(actor, other, at, rotation)? {
                continue;
            }
            if self.event_bool(actor, crate::states::Event::EncroachingOn, [Value::Object(Some(other))])? {
                return Ok(true);
            }
        }
        self.end_touches(actor)?;
        for other in found {
            if self.store.is_deleted(actor) {
                break;
            }
            if self.store.is_deleted(other) {
                continue;
            }
            if self.is_blocked_by(actor, other) {
                self.event(other, crate::states::Event::EncroachedBy, [Value::Object(Some(actor))])?;
            } else {
                self.begin_touch(actor, other)?;
            }
        }
        Ok(false)
    }

    fn at_location<T>(&mut self, actor: ObjectId, at: Vector, f: impl FnOnce(&mut Self) -> T) -> T {
        let from = self.store.vector(actor, classes::Actor::Location);
        self.store.set_vector(actor, classes::Actor::Location, at);
        let result = f(self);
        self.store.set_vector(actor, classes::Actor::Location, from);
        result
    }

    pub(super) fn encroachment_found(&mut self, actor: ObjectId) -> Vec<ObjectId> {
        let encroacher = self.is_encroacher(actor);
        self.overlapping(actor)
            .into_iter()
            .filter(|&other| {
                self.should_trace(other, Some(actor), crate::world::trace::ALL_COLLIDING)
                    && !(encroacher && self.store.read_or(other, classes::Actor::bWorldGeometry, false))
            })
            .collect()
    }

    pub(crate) fn encroached(&mut self, actor: ObjectId) -> Option<ObjectId> {
        let blocks = |vm: &Self, object: ObjectId| {
            vm.store.read_or(object, classes::Actor::bCollideActors, false) && vm.store.read_or(object, classes::Actor::bBlockActors, false) && !vm.store.is_deleted(object)
        };
        if !blocks(self, actor) {
            return None;
        }
        let at = self.store.vector(actor, classes::Actor::Location);
        let nearby = self.colliders_near([at[0], at[1]], [at[0], at[1]], self.store.read_or(actor, classes::Actor::CollisionRadius, 0.0));
        let found = nearby
            .iter()
            .map(|e| e.actor)
            .find(|&other| other != actor && self.store.is_a(other, Kind::Actor) && blocks(self, other) && self.shapes_overlap(actor, other));
        self.give_entries(nearby);
        found
    }

    pub(crate) fn cylinders_overlap(&self, a: ObjectId, b: ObjectId) -> bool {
        let ((radius_a, height_a), (radius_b, height_b)) = (self.store.collision_size(a), self.store.collision_size(b));
        cylinders_meet(self.store.vector(a, classes::Actor::Location), self.store.vector(b, classes::Actor::Location), radius_a + radius_b, height_a + height_b)
    }

    pub fn place_far_moved(&mut self, actor: ObjectId, location: Vector, encroachment: Encroachment) -> Result<(), Error> {
        self.far_move_actor(actor, location, encroachment, FarMove::AlreadyChecked).map(drop)
    }

    pub(crate) fn far_move_actor(&mut self, actor: ObjectId, location: Vector, encroachment: Encroachment, how: FarMove) -> Result<bool, Error> {
        if how != FarMove::AlreadyChecked && self.immovable(actor) {
            return Ok(false);
        }
        // Without checks, a detach event or attached children, no callback can observe the old hash entry.
        let checks = how != FarMove::AlreadyChecked && encroachment == Encroachment::Checked;
        let callbacks = checks
            || (how == FarMove::Detach && self.store.read_or(actor, classes::Actor::Base, None).is_some())
            || self.store.array_words(actor, classes::Actor::Attached).is_some_and(|words| !words.is_empty());
        let place = |vm: &mut Self| -> Result<bool, Error> {
            let mut to = location;
            if checks && !vm.far_move_spot(actor, &mut to)? {
                return Ok(false);
            }
            vm.place_actor(actor, to, encroachment, how)?;
            Ok(true)
        };
        let moved = if callbacks {
            self.while_unlinked(actor, place)?
        } else {
            let moved = place(self)?;
            self.relocate(actor);
            moved
        };
        if moved {
            self.set_zone(actor, ZoneEvents::Sent, OldZone::Region)?;
        }
        Ok(moved)
    }

    fn place_actor(&mut self, actor: ObjectId, to: Vector, encroachment: Encroachment, how: FarMove) -> Result<(), Error> {
        if self.store.is_deleted(actor) {
            return Ok(());
        }
        self.store.set(actor, classes::Actor::bJustTeleported, Value::Bool(true));
        if how == FarMove::Detach {
            self.set_base(actor, None, Vector::new(0.0, 0.0, 1.0))?;
        }
        // A child callback can detach another child or move the parent.
        let mut i = 0;
        while let Some(word) = self.store.array_words(actor, classes::Actor::Attached).and_then(|words| words.get(i).copied()) {
            i += 1;
            if let Some(other) = crate::memory::object(word).filter(|&id| !self.store.is_deleted(id)) {
                let target = (self.store.vector(other, classes::Actor::Location) + to) - self.store.vector(actor, classes::Actor::Location);
                self.far_move_actor(other, target, encroachment, FarMove::KeepBase)?;
            }
        }
        if !self.store.is_deleted(actor) {
            self.store.set_vector(actor, classes::Actor::Location, to);
            self.sync_karma_pose(actor);
        }
        Ok(())
    }

    pub(crate) fn needs_fit(&self, flag: impl Fn(crate::native::Field<bool>) -> bool) -> bool {
        flag(classes::Actor::bCollideWorld) || (flag(classes::Actor::bCollideWhenPlacing) && self.net_mode() != Some(crate::enums::ENetMode::Client))
    }

    fn far_move_spot(&mut self, actor: ObjectId, to: &mut Vector) -> Result<bool, Error> {
        if self.needs_fit(|field| self.store.read_or(actor, field, false)) {
            let (radius, height) = self.store.collision_size(actor);
            if !crate::find_spot::find_spot(&mut Placing { vm: self, moved: Some(actor) }, Vector::new(radius, radius, height), to) {
                return Ok(false);
            }
        }
        Ok(self.store.read_or(actor, classes::Actor::bSkipEncroachmentCheck, false) || !self.actor_encroachment(actor, *to)?)
    }
}
