use p2_assets::pose::Frame;
use p2_math::{Rotator, Vector, rotate_by};
use p2_package::PackageId;
use crate::natives::{AUDIO_DEFAULT_RADIUS, orthogonal_rotation};
use crate::{Error, HostCommand, Kind, LoaderRef, NameId, ObjectId, PlayedSound, Value, Vm};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(super) fn next_notify(&mut self, actor: ObjectId, animation: usize, sequence: NameId, old: f32, new: f32) -> Option<(f32, Option<ObjectId>)> {
        let animation = *self.instance(actor)?.linked.get(animation)?;
        let sequences = self.sequences(animation)?;
        let found = sequences.iter().find(|s| s.name == sequence)?;
        let mut best: Option<(f32, Option<(PackageId, usize)>)> = None;
        for &(time, object) in &found.notifies {
            if old < time && time <= new && best.is_none_or(|(earliest, _)| time < earliest) {
                best = Some((time, object));
            }
        }
        let (time, object) = best?;
        Some((time, object.and_then(|(package, export)| self.notify_object(package, export))))
    }

    fn notify_object(&mut self, package: PackageId, export: usize) -> Option<ObjectId> {
        if let Some(&cached) = self.media.anims.notify_objects.get(&(package, export)) {
            return cached;
        }
        let object = self.load_object(package, export).ok();
        self.media.anims.notify_objects.insert((package, export), object);
        object
    }

    pub(crate) fn notify_channel(&self, actor: ObjectId) -> i32 {
        self.instance(actor).map_or(0, |instance| instance.notify_channel)
    }

    fn attach_sub_action(&mut self, notify: ObjectId) {
        let Some(sub_action) = self.store.read_or(notify, classes::AnimNotify_MatSubAction::SubAction, None) else { return };
        let running = |vm: &Self, a: ObjectId| !vm.store.is_deleted(a) && vm.store.is_a(a, Kind::SceneManager) && vm.store.read_or(a, classes::SceneManager::bIsRunning, false);
        let Some(scene) = self.actors().find(|&a| running(self, a)) else { return };
        let mut list = match self.store.get(scene, classes::SceneManager::SubActions) {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        };
        list.push(Value::Object(Some(sub_action)));
        self.store.set(scene, classes::SceneManager::SubActions, Value::Array(list));
        let (now, total) = (self.store.read_or(scene, classes::SceneManager::CurrentTime, 0.0), self.store.read_or(scene, classes::SceneManager::TotalSceneTime, 0.0));
        let (starting, ending) = sub_action_window(now, self.store.read_or(sub_action, classes::MatSubAction::Duration, 0.0), total);
        self.store.set(sub_action, classes::MatSubAction::PctStarting, Value::Float(starting));
        self.store.set(sub_action, classes::MatSubAction::PctEnding, Value::Float(ending));
        self.store.set(sub_action, classes::MatSubAction::PctDuration, Value::Float(ending - starting));
        self.store.set(sub_action, classes::MatSubAction::Status, Value::Byte(crate::enums::ESAStatus::Running as u8));
    }

    pub(super) fn run_notify(&mut self, owner: ObjectId, notify: ObjectId) -> Result<(), Error> {
        let names = &self.script.lookups.class_names;
        let (scripted, script, sound, destroy_effect, effect, mat_sub_action) =
            (names.anim_notify_scripted, names.anim_notify_script, names.anim_notify_sound, names.anim_notify_destroy_effect, names.anim_notify_effect, names.anim_notify_mat_sub_action);
        if self.store.is_a(notify, mat_sub_action) {
            self.attach_sub_action(notify);
            return Ok(());
        }
        if self.store.is_a(notify, scripted) {
            return self.event(notify, crate::states::Event::Notify, [Value::Object(Some(owner))]);
        }
        if self.store.is_a(notify, script) {
            let function = self.store.read_or(notify, classes::AnimNotify_Script::NotifyName, NameId::NONE);
            if function != NameId::NONE {
                let function = self.store.name(function).to_owned();
                self.event(owner, function.as_str(), Vec::new())?;
            }
            return Ok(());
        }
        if self.store.is_a(notify, sound) {
            if let Some(sound) = self.store.read_or(notify, classes::AnimNotify_Sound::Sound, None) {
                let radius = match self.store.read_or(notify, classes::AnimNotify_Sound::Radius, 0) {
                    0 => AUDIO_DEFAULT_RADIUS,
                    radius => radius as f32,
                };
                let volume = (self.store.read_or(notify, classes::AnimNotify_Sound::Volume, 0.0) * self.audio().sound_volume).clamp(0.0, 1.0);
                let sound = self.store.object(sound).path.clone();
                self.subtitle_insert_sound(Some(owner), &sound);
                self.host.commands.push(HostCommand::Sound(PlayedSound { actor: Some(owner), sound, slot: 0, volume, radius, pitch: 1.0, attenuate: true, no_override: false, allow_pause: true, occlusion: crate::ESoundOcclusion::of(self, Some(owner)), flashbang: None, location: None, max_priority: false, in_scene: self.sound_in_scene(Some(owner)), place: crate::SoundPlace::FollowsActor }));
            }
            return Ok(());
        }
        if self.store.is_a(notify, destroy_effect) {
            let tag = self.store.read_or(notify, classes::AnimNotify_DestroyEffect::DestroyTag, NameId::NONE);
            if tag == NameId::NONE {
                return Ok(());
            }
            let owned: Vec<ObjectId> = self
                .actors()
                .filter(|&a| !self.store.is_deleted(a) && self.store.read_or(a, classes::Actor::Owner, None) == Some(owner) && self.store.get(a, classes::Actor::Tag) == Some(Value::Name(tag)))
                .collect();
            let expire = self.store.read_or(notify, classes::AnimNotify_DestroyEffect::bExpireParticles, false);
            for actor in owned.into_iter().rev() {
                if expire && self.store.is_a(actor, Kind::Emitter) {
                    self.kill_emitter(actor);
                } else {
                    self.destroy(actor)?;
                }
            }
            return Ok(());
        }
        if self.store.is_a(notify, effect) {
            let Some(class) = self.store.read_or(notify, classes::AnimNotify_Effect::EffectClass, None) else { return Ok(()) };
            let Some(class) = self.class_of_object(class)? else { return Ok(()) };
            let (location, rotation) = (self.store.vector(owner, classes::Actor::Location), self.store.rotator_of(owner, classes::Actor::Rotation));
            let (offset, turn) = (self.store.vector(notify, classes::AnimNotify_Effect::OffsetLocation), self.store.rotator_of(notify, classes::AnimNotify_Effect::OffsetRotation));
            let bone = self.store.read_or(notify, classes::AnimNotify_Effect::Bone, NameId::NONE);
            let skeletal = self.skeletal_mesh(owner).is_some();
            let attach = skeletal && bone != NameId::NONE && self.store.read_or(notify, classes::AnimNotify_Effect::Attach, false);
            let (at, facing) = match bone {
                NameId::NONE => effect_placement(location, &rotation.axes(), offset, turn),
                _ if skeletal && !attach => {
                    let frame = self.bone_frame(owner, bone).flatten().unwrap_or(Frame::IDENTITY);
                    effect_placement(frame.origin.into(), &frame.axes.map(|axis| Vector::from(axis).normalize()), offset, turn)
                }
                _ => (location, rotation),
            };
            let Some(effect) = self.spawn(class, Some(owner), [Some(Value::Vector(at)), Some(Value::Rotator(facing))])? else { return Ok(()) };
            let tag = self.store.read_or(notify, classes::AnimNotify_Effect::Tag, NameId::NONE);
            if tag != NameId::NONE {
                self.store.set(effect, classes::Actor::Tag, Value::Name(tag));
            }
            let scales = [
                (classes::AnimNotify_Effect::DrawScale.erase(), classes::Actor::DrawScale.erase()),
                (classes::AnimNotify_Effect::DrawScale3D.erase(), classes::Actor::DrawScale3D.erase()),
            ];
            for (from, to) in scales {
                if let Some(value) = self.store.get(notify, from) {
                    self.store.set(effect, to, value);
                }
            }
            if attach {
                self.call_native("AttachToBone", Some(owner), &mut [Value::Object(Some(effect)), Value::Name(bone)])?;
                self.store.set(effect, classes::Actor::RelativeLocation, Value::Vector(offset));
                self.store.set(effect, classes::Actor::RelativeRotation, Value::Rotator(turn));
            }
        }
        Ok(())
    }
}

fn sub_action_window(now: f32, duration: f32, total: f32) -> (f32, f32) {
    (now / total, (duration + now) / total)
}

fn effect_placement(origin: Vector, axes: &[Vector; 3], offset: Vector, turn: Rotator) -> (Vector, Rotator) {
    let [x, y, z] = turn.axes().map(|axis| rotate_by(axes, axis));
    (origin + rotate_by(axes, offset), orthogonal_rotation(x, y, z))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vector, b: Vector) -> bool {
        (a - b).size() < 1e-3
    }

    #[test]
    fn sub_action_window_starts_now_and_lasts_its_duration() {
        assert_eq!(sub_action_window(2.0, 1.0, 8.0), (0.25, 0.375));
    }

    #[test]
    fn an_effect_at_a_bone_offsets_along_the_bone_axes() {
        let axes = [Vector::new(0.0, 1.0, 0.0), Vector::new(-1.0, 0.0, 0.0), Vector::new(0.0, 0.0, 1.0)];
        let (at, facing) = effect_placement(Vector::new(5.0, 0.0, 0.0), &axes, Vector::new(1.0, 2.0, 3.0), Rotator::ZERO);
        assert!(near(at, Vector::new(3.0, 1.0, 3.0)));
        assert!(facing.axes().iter().zip(&axes).all(|(&got, &want)| near(got, want)));
    }

    #[test]
    fn an_effect_turn_is_composed_in_the_owner_frame_not_added() {
        let (owner, turn) = (Rotator::new(0, 0, 16384), Rotator::new(0, 8192, 0));
        let (_, facing) = effect_placement(Vector::ZERO, &owner.axes(), Vector::ZERO, turn);
        let [x, y, _] = owner.axes();
        assert!(near(facing.axes()[0], (x + y) * std::f32::consts::FRAC_1_SQRT_2));
        assert!(!near(facing.axes()[0], Rotator::new(0, 8192, 16384).axes()[0]));
    }
}
