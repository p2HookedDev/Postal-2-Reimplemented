use p2_math::Vector;
use crate::enums::{ENetMode, ENetRole, EPhysics};
use crate::volumes::{OldZone, ZoneEvents};
use crate::{ClassId, Error, Kind, ObjectId, LoaderRef, Value, Vm};
use super::{BEGUN_EVENTS, SPAWN_EVENTS, SpawnExtras};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn dynamic_actors(&mut self) -> Vec<ObjectId> {
        let mut dynamic = std::mem::take(&mut self.store.dynamic_ids);
        let actors = dynamic.walk(|actor| self.store.read_or(actor, classes::Actor::bStatic, false));
        self.store.dynamic_ids = dynamic;
        actors
    }

    fn next_destroy_walk_actor(&mut self, after: Option<ObjectId>) -> Option<ObjectId> {
        if !self.store.dynamic_ids.unsorted.is_empty() {
            let mut dynamic = std::mem::take(&mut self.store.dynamic_ids);
            dynamic.sort_new(|actor| self.store.read_or(actor, classes::Actor::bStatic, false));
            self.store.dynamic_ids = dynamic;
        }
        self.store.dynamic_ids.next_after(after)
    }

    fn list_linked_statics(&mut self) {
        if self.store.dynamic_ids.linked_statics.is_none() {
            let holds_links = |actor: ObjectId| self.store.read_or(actor, classes::Actor::Owner, None).is_some() || self.store.array_words(actor, classes::Actor::Touching).is_some_and(|words| !words.is_empty());
            let linked = self.actors().filter(|&actor| self.store.read_or(actor, classes::Actor::bStatic, false) && holds_links(actor)).collect();
            self.store.dynamic_ids.linked_statics = Some(linked);
        }
    }

    pub(super) fn link_static(&mut self, actor: ObjectId) {
        let is_static = self.store.read_or(actor, classes::Actor::bStatic, false);
        if is_static && let Some(list) = &mut self.store.dynamic_ids.linked_statics {
            list.insert(actor);
        }
    }

    pub fn set_level(&mut self, level: ObjectId) {
        if self.level != Some(level) {
            self.level = Some(level);
            self.restore_level_time(level);
        }
    }

    pub fn level(&self) -> Option<ObjectId> {
        self.level
    }

    pub fn spawn(&mut self, class: ClassId, owner: Option<ObjectId>, placement: [Option<Value>; 2]) -> Result<Option<ObjectId>, Error> {
        self.spawn_actor(class, owner, None, placement)
    }

    pub(crate) fn spawn_actor(
        &mut self,
        class: ClassId,
        owner: Option<ObjectId>,
        instigator: Option<ObjectId>,
        placement: [Option<Value>; 2],
    ) -> Result<Option<ObjectId>, Error> {
        self.spawn_actor_with(class, owner, instigator, placement, SpawnExtras::default())
    }

    pub(crate) fn spawn_actor_with(
        &mut self,
        class: ClassId,
        owner: Option<ObjectId>,
        instigator: Option<ObjectId>,
        mut placement: [Option<Value>; 2],
        extras: SpawnExtras,
    ) -> Result<Option<ObjectId>, Error> {
        let advanced = !extras.properties.is_empty();
        let fixed = self.store.default_flag(class, classes::Actor::bStatic) || self.store.default_flag(class, classes::Actor::bNoDelete);
        if !self.store.class(class).is_actor() || (fixed && !advanced) || self.store.class(class).abstract_class {
            return Ok(None);
        }
        if !advanced && let Some(value) = &placement[0] {
            let default_float = |vm: &Self, name: crate::native::Field<f32>| match vm.store.default_value(class, name) {
                Some(Value::Float(value)) => value,
                _ => 0.0,
            };
            if self.needs_fit(|field| self.store.default_flag(class, field)) {
                let (radius, height) = (default_float(self, classes::Actor::CollisionRadius), default_float(self, classes::Actor::CollisionHeight));
                let mut location = crate::natives::vec3(Some(value));
                if !crate::find_spot::find_spot(&mut crate::find_spot::Placing { vm: self, moved: None }, Vector::new(radius, radius, height), &mut location) {
                    let name = self.store.name(self.store.class(class).name).to_owned();
                    self.diagnostics.log.push(format!("SpawnActor failed because {name} won't fit at the specified location"));
                    return Ok(None);
                }
                placement[0] = Some(Value::Vector(location));
            }
        }
        let actor = self.new_object(class, None);
        let scene = self.store.is_a(actor, Kind::SceneManager);
        if scene {
            self.construct_scene_manager(actor);
        }
        if self.store.is_a(actor, Kind::InternetLink) {
            self.construct_link(actor);
        }
        for (name, text) in &extras.properties {
            self.import_property_text(actor, name, text);
        }
        self.instance_emitters(actor);
        if self.store.is_a(actor, self.script.lookups.class_names.hud) {
            self.construct_hud_movies(actor)?;
        }
        if self.store.is_a(actor, Kind::PlayerController) {
            self.store.set(actor, classes::PlayerController::ShowFlags, Value::Int(crate::show::PLAYER_SHOW_FLAGS.cast_signed()));
            self.store.set(actor, classes::PlayerController::RendMap, Value::Int(crate::show::PLAYER_REND_MAP));
        }
        self.store.set(actor, classes::Actor::Level, Value::Object(self.level));
        self.store.set(actor, classes::Actor::Tag, Value::Name(self.store.class(class).name));
        self.store.set(actor, classes::Actor::Region, Value::Struct(vec![Value::Object(self.level), Value::Int(-1), Value::Byte(0)]));
        if let Some(skin) = extras.skin {
            let word = crate::memory::object_word(Some(skin));
            self.store.edit_words(actor, classes::Actor::Skins, |skins| match skins.first_mut() {
                Some(first) => *first = word,
                None => skins.push(word),
            });
        }
        let [location, rotation] = placement.map(|value| value.filter(|value| matches!(value, Value::Struct(_) | Value::Vector(_) | Value::Rotator(_))));
        if let Some(location) = location {
            self.store.set(actor, classes::Actor::Location, location);
        }
        if let Some(rotation) = rotation {
            self.store.set(actor, classes::Actor::Rotation, rotation);
        }
        let level_volume = self.level.and_then(|level| self.store.read_or(level, classes::Actor::PhysicsVolume, None));
        self.store.set(actor, classes::Actor::PhysicsVolume, Value::Object(level_volume));
        self.relocate(actor);
        self.set_owner(actor, owner)?;
        self.store.set(actor, classes::Actor::Instigator, Value::Object(instigator));
        for event in SPAWN_EVENTS {
            self.event(actor, event, Vec::new())?;
            if self.store.is_deleted(actor) {
                return Ok(None);
            }
        }
        self.set_zone(actor, ZoneEvents::Sent, OldZone::Level)?;
        if self.store.is_deleted(actor) {
            return Ok(None);
        }
        let at = self.store.vector(actor, classes::Actor::Location);
        if !advanced && self.while_unlinked(actor, |vm| vm.spawn_blocked(actor, at))? {
            return Ok(None);
        }
        for event in BEGUN_EVENTS {
            if self.store.is_deleted(actor) {
                return Ok(None);
            }
            self.event(actor, event, Vec::new())?;
            self.volume_list_may_change(actor);
            if scene && matches!(event, crate::states::Event::PostBeginPlay) && !self.store.is_deleted(actor) {
                self.prepare_path(actor);
            }
        }
        // SpawnActor checks deletion after PostBeginPlay, but returns the pointer
        // even if SetInitialState or PostNetBeginPlay destroys the actor.
        if self.store.is_deleted(actor) {
            return Ok(Some(actor));
        }
        let bases_itself = self.store.read_or(actor, classes::Actor::Base, None).is_none()
            && self.store.read_or(actor, classes::Actor::bCollideWorld, false)
            && self.store.read_or(actor, classes::Actor::bShouldBaseAtStartup, false)
            && matches!(self.store.physics_of(actor), Some(EPhysics::None | EPhysics::Rotating));
        if bases_itself {
            self.find_base(actor)?;
        }
        if self.net_mode() != Some(ENetMode::Client) {
            self.event(actor, crate::states::Event::PostNetBeginPlay, Vec::new())?;
        }
        if !self.store.is_deleted(actor) {
            self.karma_mover_spawned(actor);
        }
        Ok(Some(actor))
    }

    fn spawn_blocked(&mut self, actor: ObjectId, at: Vector) -> Result<bool, Error> {
        if !self.actor_encroachment(actor, at)? {
            return Ok(false);
        }
        self.destroy(actor)?;
        self.diagnostics.log.push(format!("SpawnActor failed because {} was encroaching", self.store.object(actor).path));
        Ok(true)
    }

    pub(crate) fn set_owner(&mut self, actor: ObjectId, owner: Option<ObjectId>) -> Result<(), Error> {
        if let Some(old) = self.store.read_or(actor, classes::Actor::Owner, None) {
            self.event(old, crate::states::Event::LostChild, [Value::Object(Some(actor))])?;
        }
        self.store.set(actor, classes::Actor::Owner, Value::Object(owner));
        self.link_static(actor);
        if let Some(new) = owner {
            self.event(new, crate::states::Event::GainedChild, [Value::Object(Some(actor))])?;
        }
        self.store.set(actor, classes::Actor::bNetDirty, Value::Bool(true));
        Ok(())
    }

    fn instance_emitters(&mut self, actor: ObjectId) {
        if !self.store.is_a(actor, Kind::Emitter) {
            return;
        }
        let Some(Value::Array(templates)) = self.store.get(actor, classes::Emitter::Emitters) else { return };
        let emitters = templates
            .into_iter()
            .map(|template| match template {
                Value::Object(Some(template)) => Value::Object(Some(self.duplicate_object(template))),
                other => other,
            })
            .collect();
        self.store.set(actor, classes::Emitter::Emitters, Value::Array(emitters));
    }

    pub fn destroy(&mut self, actor: ObjectId) -> Result<bool, Error> {
        if self.store.read_or(actor, classes::Actor::bStatic, false) || self.store.read_or(actor, classes::Actor::bNoDelete, false) {
            return Ok(false);
        }
        if self.store.is_deleted(actor) {
            return Ok(true);
        }
        let role = ENetRole::from_byte(self.store.read_or(actor, classes::Actor::Role, ENetRole::Authority as u8));
        if role != Some(ENetRole::Authority) && !self.store.read_or(actor, classes::Actor::bNetTemporary, false) {
            return Ok(false);
        }
        self.store.set(actor, classes::Actor::bPendingDelete, Value::Bool(true));
        self.event(actor, crate::states::Event::EndState, Vec::new())?;
        if self.store.is_deleted(actor) {
            return Ok(true);
        }
        self.event(actor, crate::states::Event::Destroyed, Vec::new())?;
        self.volume_list_may_change(actor);
        if self.store.read_or(actor, classes::Actor::Base, None).is_some() {
            self.set_base(actor, None, [0.0, 0.0, 1.0].into())?;
            if self.store.is_deleted(actor) {
                return Ok(true);
            }
        }
        let mut i = 0;
        while let Some(word) = self.store.array_words(actor, classes::Actor::Attached).and_then(|words| words.get(i).copied()) {
            if let Some(attached) = crate::memory::object(word) {
                self.set_base(attached, None, [0.0, 0.0, 1.0].into())?;
            }
            i += 1;
        }
        if self.store.is_deleted(actor) {
            return Ok(true);
        }
        self.list_linked_statics();
        let mut at = None;
        while let Some(other) = self.next_destroy_walk_actor(at) {
            at = Some(other);
            if self.store.read_or(other, classes::Actor::Owner, None) == Some(actor) {
                self.event(actor, crate::states::Event::LostChild, [Value::Object(Some(other))])?;
                self.store.set(other, classes::Actor::Owner, Value::Object(None));
                if self.store.is_deleted(actor) {
                    return Ok(true);
                }
            }
            if self.touches(other, actor) {
                self.drop_touching(actor, other);
                self.event(other, crate::states::Event::UnTouch, [Value::Object(Some(actor))])?;
                self.drop_touching(other, actor);
                if self.store.is_deleted(actor) {
                    return Ok(true);
                }
            }
        }
        if let Some(owner) = self.store.read_or(actor, classes::Actor::Owner, None) {
            self.event(owner, crate::states::Event::LostChild, [Value::Object(Some(actor))])?;
            if self.store.is_deleted(actor) {
                return Ok(true);
            }
        }
        self.script.states.leave(actor);
        self.store.set(actor, classes::Actor::bDeleteMe, Value::Bool(true));
        self.store.set(actor, classes::Actor::DeletedOnTick, Value::Int(self.world.frame as i32));
        self.release_hud_movies(actor);
        self.host.links.close(actor);
        self.store.actor_ids.remove(&actor);
        self.store.dynamic_ids.removed(actor);
        self.relocate(actor);
        self.forget_placed_shape(actor);
        Ok(true)
    }
}
