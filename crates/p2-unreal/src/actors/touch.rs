use crate::{Error, Kind, ObjectId, LoaderRef, Value, Vm};
use super::{OverlapSide, cylinders_meet, overlap_allowed, same_members};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    fn overlap_side(&self, actor: ObjectId) -> OverlapSide {
        OverlapSide {
            brush: self.store.read_or(actor, classes::Actor::Brush, None).is_some() && self.store.is_a(actor, Kind::Brush),
            encroacher: self.is_encroacher(actor),
            only_affect_pawns: self.store.read_or(actor, classes::Actor::bOnlyAffectPawns, false),
            pawn: self.store.is_a(actor, Kind::Pawn),
            blocks_extent: self.store.read_or(actor, classes::Actor::bBlockNonZeroExtentTraces, false),
        }
    }

    pub(crate) fn may_overlap(&self, actor: ObjectId, other: ObjectId) -> bool {
        self.may_overlap_from(self.overlap_side(actor), actor, other)
    }

    fn may_overlap_from(&self, side: OverlapSide, actor: ObjectId, other: ObjectId) -> bool {
        overlap_allowed(side, self.overlap_side(other))
            && actor != other
            && !self.is_joined_to(actor, other)
            && !self.is_joined_to(other, actor)
    }

    pub fn update_touching(&mut self, actor: ObjectId) -> Result<(), Error> {
        let mut now = self.hash.spare_actors.pop().unwrap_or_default();
        self.touched_now(actor, &mut now);
        let unchanged = self
            .store.array_words(actor, classes::Actor::Touching)
            .map_or(now.is_empty(), |words| same_members(words.iter().filter_map(|&w| crate::memory::object(w)), &now));
        let result = if unchanged { Ok(()) } else { self.retouch(actor, &now) };
        now.clear();
        self.hash.spare_actors.push(now);
        result
    }

    fn touched_now(&mut self, actor: ObjectId, now: &mut Vec<ObjectId>) {
        if !self.store.read_or(actor, classes::Actor::bCollideActors, false) || self.store.is_deleted(actor) {
            return;
        }
        let at = self.store.vector(actor, classes::Actor::Location);
        let (radius, height) = self.store.collision_size(actor);
        let blocking = self.blocking(actor);
        let side = self.overlap_side(actor);
        let by_primitive = self.overlaps_by_primitive(actor);
        let cylinders = |vm: &Self, other: ObjectId| {
            let (r, h) = vm.store.collision_size(other);
            cylinders_meet(at, vm.store.vector(other, classes::Actor::Location), radius + r, height + h)
        };
        let can_touch = |vm: &Self, other: ObjectId| {
            other != actor
                && !vm.store.is_deleted(other)
                && vm.store.is_a(other, Kind::Actor)
                && vm.store.read_or(other, classes::Actor::bCollideActors, false)
                && !vm.blocked_by_actor(blocking, other)
                && (by_primitive || cylinders(vm, other) || vm.overlaps_by_primitive(other))
                && vm.may_overlap_from(side, actor, other)
                && (side.encroacher || !vm.in_owner_chain(actor, other) || vm.touches(actor, other))
        };
        let nearby = self.colliders_near([at[0], at[1]], [at[0], at[1]], radius);
        self.count(crate::profiling::Work::Touch);
        self.count_n(crate::profiling::Work::TouchCandidate, nearby.len());
        now.extend(nearby.iter().map(|e| e.actor).filter(|&other| can_touch(self, other) && self.shapes_overlap(actor, other)));
        self.give_entries(nearby);
    }

    fn retouch(&mut self, actor: ObjectId, now: &[ObjectId]) -> Result<(), Error> {
        let mut before = self.hash.spare_actors.pop().unwrap_or_default();
        before.extend(self.store.objects_of(actor, classes::Actor::Touching).flatten());
        for other in missing_from(&before, now) {
            self.end_touch(actor, other)?;
        }
        for other in missing_from(now, &before) {
            self.begin_touch(actor, other)?;
        }
        before.clear();
        self.hash.spare_actors.push(before);
        Ok(())
    }

    pub(super) fn touches(&self, actor: ObjectId, other: ObjectId) -> bool {
        self.store.array_words(actor, classes::Actor::Touching).is_some_and(|words| words.iter().any(|&w| crate::memory::object(w) == Some(other)))
    }

    pub(super) fn drop_touching(&mut self, actor: ObjectId, other: ObjectId) {
        self.store.edit_words(actor, classes::Actor::Touching, |words| words.retain(|&w| crate::memory::object(w).is_some_and(|o| o != other)));
    }

    fn end_touch(&mut self, actor: ObjectId, other: ObjectId) -> Result<(), Error> {
        if self.touches(actor, other) {
            self.event(actor, crate::states::Event::UnTouch, [Value::Object(Some(other))])?;
        }
        self.drop_touching(actor, other);
        if self.touches(other, actor) {
            self.event(other, crate::states::Event::UnTouch, [Value::Object(Some(actor))])?;
            self.drop_touching(other, actor);
        }
        Ok(())
    }

    pub(crate) fn end_touches(&mut self, actor: ObjectId) -> Result<(), Error> {
        for other in self.store.object_list(actor, classes::Actor::Touching) {
            if self.store.is_deleted(other) || !self.may_overlap(actor, other) || !self.shapes_overlap(actor, other) {
                self.end_touch(actor, other)?;
            }
        }
        Ok(())
    }

    pub(crate) fn begin_touch(&mut self, actor: ObjectId, other: ObjectId) -> Result<(), Error> {
        if self.touch_side(actor, other)? && !self.store.is_deleted(other) {
            self.touch_side(other, actor)?;
        }
        Ok(())
    }

    pub(crate) fn link_touching(&mut self, actor: ObjectId, other: ObjectId) -> bool {
        if self.touches(actor, other) {
            return false;
        }
        self.store.edit_words(actor, classes::Actor::Touching, |words| words.push(crate::memory::object_word(Some(other))));
        self.link_static(actor);
        true
    }

    fn touch_side(&mut self, actor: ObjectId, other: ObjectId) -> Result<bool, Error> {
        if !self.link_touching(actor, other) {
            return Ok(true);
        }
        self.event(actor, crate::states::Event::Touch, [Value::Object(Some(other))])?;
        Ok(!self.store.is_deleted(actor) && self.touches(actor, other))
    }

    pub(super) fn overlapping(&mut self, actor: ObjectId) -> Vec<ObjectId> {
        let at = self.store.vector(actor, classes::Actor::Location);
        let nearby = self.colliders_near([at[0], at[1]], [at[0], at[1]], self.store.read_or(actor, classes::Actor::CollisionRadius, 0.0));
        let overlapping = nearby
            .iter()
            .map(|e| e.actor)
            .filter(|&other| {
                other != actor
                    && self.store.is_a(other, Kind::Actor)
                    && !self.store.is_deleted(other)
                    && self.store.read_or(other, classes::Actor::bCollideActors, false)
                    && self.may_overlap(actor, other)
                    && self.shapes_overlap(actor, other)
            })
            .collect();
        self.give_entries(nearby);
        overlapping
    }

    pub(crate) fn set_collision(&mut self, actor: ObjectId, changes: [Option<bool>; 3]) -> Result<(), Error> {
        use classes::Actor;

        let was = self.store.read_or(actor, Actor::bCollideActors, false);
        let [collide, block_actors, block_players] = changes;
        let now = collide.unwrap_or(was);
        let actors = block_actors.unwrap_or_else(|| self.store.read_or(actor, Actor::bBlockActors, false));
        let players = block_players.unwrap_or_else(|| self.store.read_or(actor, Actor::bBlockPlayers, false));
        self.while_unlinked(actor, |vm| -> Result<(), Error> {
            if was && !now {
                // UnTouch sees the old flags and can change the remaining contact list.
                loop {
                    let Some(other) = vm.store.objects_of(actor, Actor::Touching).flatten().next() else { break };
                    vm.end_touch(other, actor)?;
                }
            }
            vm.store.set(actor, Actor::bCollideActors, Value::Bool(now));
            vm.store.set(actor, Actor::bBlockActors, Value::Bool(actors));
            vm.store.set(actor, Actor::bBlockPlayers, Value::Bool(players));
            Ok(())
        })?;
        if !was && now {
            for other in self.encroachment_found(actor) {
                if self.store.is_deleted(actor) {
                    break;
                }
                if !self.store.is_deleted(other)
                    && !self.is_joined_to(other, actor)
                    && self.store.read_or(actor, Actor::Owner, None) != Some(other)
                    && !self.is_blocked_by(actor, other)
                {
                    self.begin_touch(actor, other)?;
                }
            }
        }
        self.store.set(actor, Actor::bNetDirty, Value::Bool(true));
        Ok(())
    }
}

fn missing_from<'a>(list: &'a [ObjectId], other: &'a [ObjectId]) -> impl Iterator<Item = ObjectId> + 'a {
    list.iter().copied().filter(|o| !other.contains(o))
}

#[cfg(test)]
mod tests {
    use super::missing_from;
    use crate::ObjectId;

    #[test]
    fn ended_and_begun_keep_list_order() {
        let ids = |list: &[u32]| list.iter().map(|&i| ObjectId(i)).collect::<Vec<_>>();
        let (before, now) = (ids(&[5, 1, 4, 2]), ids(&[3, 2, 6, 5]));
        assert_eq!(missing_from(&before, &now).collect::<Vec<_>>(), ids(&[1, 4]));
        assert_eq!(missing_from(&now, &before).collect::<Vec<_>>(), ids(&[3, 6]));
        assert_eq!(missing_from(&before, &ids(&[2, 4, 1, 5])).count(), 0);
        assert_eq!(missing_from(&[], &now).count(), 0);
        assert_eq!(missing_from(&now, &[]).collect::<Vec<_>>(), now);
    }

    #[test]
    fn an_actor_may_overlap_its_owner_but_not_its_base() {
        use p2_test_package::{PackageBuilder, PropertyType};
        use crate::{Value, Vm, classes};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Actor", None);
        for name in ["Owner", "Base"] {
            package.property(class, name, PropertyType::Object, 0);
        }
        package.property(class, "bBlockNonZeroExtentTraces", PropertyType::Bool, 0);
        let dir = package.write_to_temp("overlap-owner").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let [item, owner] = [(); 2].map(|()| vm.new_object(class, None));
        for actor in [item, owner] {
            vm.store.set(actor, classes::Actor::bBlockNonZeroExtentTraces, Value::Bool(true));
        }
        vm.store.set(item, classes::Actor::Owner, Value::Object(Some(owner)));
        assert!(vm.may_overlap(item, owner) && vm.may_overlap(owner, item));
        vm.store.set(item, classes::Actor::Base, Value::Object(Some(owner)));
        assert!(!vm.may_overlap(item, owner) && !vm.may_overlap(owner, item));
    }
}
