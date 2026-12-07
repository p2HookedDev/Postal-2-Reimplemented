use p2_math::Vector;
use crate::native_id::group;
use crate::{Error, HostCommand, Kind, LoaderRef, MusicCommand, ObjectId, PlayedSound, ProjectorEvent, SilentSong, SoundPlace, Value, Vm};
use super::{AUDIO_DEFAULT_RADIUS, bool_arg, float_arg, given, int_arg, object_arg, optional_bool, optional_float, sound_radius, str_arg, text_arg, vec3};
use crate::classes;
use crate::hearing::HeardSound;

const MIN_DILATED_PITCH: f32 = 0.5;

pub(super) fn sound_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Sound, this: Option<ObjectId>, args: &[Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        group::Sound::PlaySound | group::Sound::PlayOwnedSound => {
            if let Some(this) = this
                && let Some(heard) = heard_sound(vm, native, this, args)
            {
                vm.hear_sound(this, &heard)?;
            }
            return Ok(None);
        }
        group::Sound::ClientHearSound => {
            client_hear_sound(vm, this, args);
            return Ok(None);
        }
        group::Sound::PlayMusicAttenuate | group::Sound::PlayMusic => {
            play_music(vm, native, this, args)
        }
        group::Sound::StopAllMusic => {
            if let Some(silent) = vm.host.silent_song.as_mut() {
                silent.playing = false;
            }
            vm.host.commands.push(HostCommand::Music(MusicCommand::StopAll { fade_out: float_arg(args, 0) }));
            return Ok(None);
        }
        group::Sound::StopMusic => {
            vm.host.commands.push(HostCommand::Music(MusicCommand::Stop { handle: int_arg(args, 0), fade_out: float_arg(args, 1) }));
            return Ok(None);
        }
        group::Sound::GetSoundDuration => {
            let duration = object_arg(args, 0).and_then(|sound| vm.sound_duration(sound)).unwrap_or(0.0);
            Value::Float(duration)
        }
    };
    Ok(Some(value))
}

pub(super) fn presentation_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Presentation, this: Option<ObjectId>, args: &[Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        group::Presentation::AbandonProjector => {
            if let Some(this) = this {
                let lifetime = optional_float(args, 0, 0.0);
                vm.abandon_projected_actors(this, lifetime);
                vm.host.commands.push(HostCommand::Projector(ProjectorEvent::Abandon(this, lifetime)));
            }
            return Ok(None);
        }
        group::Presentation::AttachProjector | group::Presentation::DetachProjector => {
            if let Some(this) = this {
                if native == group::Presentation::AttachProjector {
                    vm.attach_projector(this);
                } else {
                    vm.detach_projector(this);
                }
            }
            return Ok(None);
        }
        group::Presentation::SetViewTarget => {
            if let Some(this) = this {
                let target = object_arg(args, 0).unwrap_or_else(|| vm.pawn_or_controller(this));
                vm.store.set(this, classes::PlayerController::ViewTarget, Value::Object(Some(target)));
            }
            return Ok(None);
        }
        group::Presentation::ShowSubtitle => {
            if let Some(this) = this
                && let Some(index) = crate::util_natives::subtitle_index(vm.store.get(this, classes::SubtitleManager::SubTag).as_ref(), str_arg(args, 0))
                && let Some(player) = vm.player()
            {
                vm.event(player, crate::states::Event::CallSubtitle, vec![Value::Object(None), Value::Int(index), Value::Int(-1), Value::Object(None)])?;
            }
            return Ok(None);
        }
        group::Presentation::GetTotalSceneTime => Value::Float(this.map_or(0.0, |this| vm.total_scene_time(this))),
    };
    Ok(Some(value))
}

/// The owned form attenuates only when asked and never follows time dilation.
fn heard_sound<L: LoaderRef>(vm: &Vm<L>, native: group::Sound, this: ObjectId, args: &[Value]) -> Option<HeardSound> {
    let &Value::Object(Some(sound)) = args.first()? else { return None };
    let owned = native == group::Sound::PlayOwnedSound;
    let owner = vm.store.read_or(this, classes::Actor::Owner, None);
    let mut volume = optional_float(args, 2, actor_float(vm, Some(this), classes::Actor::TransientSoundVolume));
    if let Some(instigator) = vm.store.read_or(this, classes::Actor::Instigator, None).filter(|&instigator| instigator == this || owner == Some(instigator)) {
        volume *= vm.store.read_or(instigator, classes::Pawn::SoundDampening, 1.0);
    }
    let radius = optional_float(args, 4, actor_float(vm, Some(this), classes::Actor::TransientSoundRadius));
    let mut pitch = optional_float(args, 5, 1.0);
    let dilation = vm.level().map_or(1.0, |level| vm.store.read_or(level, classes::LevelInfo::TimeDilation, 1.0));
    let player_controlled = |actor: ObjectId| vm.is_player_pawn(actor) || (vm.store.is_a(actor, Kind::PlayerController) && vm.store.read_or(actor, classes::PlayerController::Player, None).is_some());
    if !owned && dilation != 1.0 && !owner.is_some_and(player_controlled) {
        pitch = (pitch * dilation).max(MIN_DILATED_PITCH);
    }
    let slot = if given(args, 1) { int_arg(args, 1) } else { 1 };
    Some(HeardSound {
        sound,
        id: this.0 as i32 * 16 + slot * 2 + i32::from(optional_bool(args, 3).unwrap_or(false)),
        parameters: Vector::new(volume, radius, pitch),
        radius: sound_radius(radius),
        attenuate: optional_bool(args, 6).unwrap_or(!owned),
        allow_pause: optional_bool(args, 7).unwrap_or(true),
        max_priority: optional_bool(args, 8).unwrap_or(false),
    })
}

fn client_hear_sound<L: LoaderRef>(vm: &mut Vm<L>, this: Option<ObjectId>, args: &[Value]) {
    let Some(this) = this.filter(|&this| vm.player() == Some(this)) else { return };
    let Some(&Value::Object(Some(sound))) = args.get(2) else { return };
    let actor = object_arg(args, 0).filter(|&actor| !vm.store.is_deleted(actor));
    let viewer = vm.view_target(this);
    let unpositioned = !bool_arg(args, 5) && actor.is_some_and(|actor| vm.is_owned_by(actor, viewer));
    let parameters = vec3(args.get(4));
    let (slot, no_override) = sound_id_slot(int_arg(args, 1));
    let sound = vm.store.object(sound).path.clone();
    if actor.is_some() {
        vm.subtitle_insert_sound(actor, &sound);
    }
    let played = PlayedSound {
        actor,
        sound,
        slot,
        volume: (parameters[0] * vm.audio().sound_volume).clamp(0.0, 1.0),
        radius: sound_radius(parameters[1]),
        pitch: parameters[2],
        attenuate: !unpositioned,
        no_override,
        allow_pause: optional_bool(args, 6).unwrap_or(true),
        occlusion: crate::ESoundOcclusion::of(vm, actor),
        flashbang: None,
        location: Some(vec3(args.get(3))),
        max_priority: optional_bool(args, 7).unwrap_or(false),
        in_scene: vm.sound_in_scene(actor),
        place: SoundPlace::FollowsActor,
    };
    vm.host.commands.push(HostCommand::Sound(played));
}

fn sound_id_slot(id: i32) -> (u8, bool) {
    (((id >> 1) & 7) as u8, id & 1 != 0)
}

fn play_music<L: LoaderRef>(vm: &mut Vm<L>, native: group::Sound, this: Option<ObjectId>, args: &[Value]) -> Value {
    let attenuate = native == group::Sound::PlayMusicAttenuate;
    let override_volume = float_arg(args, if attenuate { 5 } else { 2 });
    let music_volume = if override_volume > 0.0 { override_volume } else { vm.audio().music_volume };
    let volume = if attenuate { optional_float(args, 2, actor_float(vm, this, classes::Actor::TransientSoundVolume)) * music_volume } else { music_volume };
    let volume = volume.clamp(0.0, 1.0);
    let song = text_arg(args, 0);
    if !attenuate {
        vm.host.silent_song = (volume == 0.0 && !song.is_empty()).then(|| SilentSong { song: song.clone(), fade_in: float_arg(args, 1), playing: false });
    }
    if volume == 0.0 || song.is_empty() {
        return Value::Int(0);
    }
    vm.host.music_handle += 1;
    let radius = if attenuate { optional_float(args, 3, actor_float(vm, this, classes::Actor::TransientSoundRadius)) } else { 0.0 };
    let play = MusicCommand::Play {
        handle: vm.host.music_handle,
        song,
        actor: this.filter(|_| attenuate),
        fade_in: float_arg(args, 1),
        volume,
        // Unlike a sound's exactly-0 rule, the audio device gives attenuated music the default radius at 0 or below.
        radius: if attenuate && radius <= 0.0 { AUDIO_DEFAULT_RADIUS } else { radius },
        pitch: if attenuate && given(args, 4) { float_arg(args, 4) } else { 1.0 },
        legacy: optional_bool(args, 7).unwrap_or(true),
        in_scene: vm.sound_in_scene(this),
        allow_pause: optional_bool(args, if attenuate { 6 } else { 3 }).unwrap_or(true),
    };
    vm.host.commands.push(HostCommand::Music(play));
    Value::Int(vm.host.music_handle)
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn play_silent_song(&mut self) {
        let volume = self.audio().music_volume.clamp(0.0, 1.0);
        let Some(silent) = self.host.silent_song.as_mut().filter(|silent| !silent.playing && volume > 0.0) else { return };
        silent.playing = true;
        let (song, fade_in) = (silent.song.clone(), silent.fade_in);
        self.host.music_handle += 1;
        let play = MusicCommand::Play { handle: self.host.music_handle, song, actor: None, fade_in, volume, radius: 0.0, pitch: 1.0, legacy: true, in_scene: false, allow_pause: false };
        self.host.commands.push(HostCommand::Music(play));
    }
}

fn actor_float<L: LoaderRef>(vm: &Vm<L>, this: Option<ObjectId>, property: crate::native::Field<f32>) -> f32 {
    this.map_or(0.0, |this| vm.store.read_or(this, property, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_id_splits_into_slot_and_no_override() {
        assert_eq!(sound_id_slot(5 * 16 + 3 * 2 + 1), (3, true));
        assert_eq!(sound_id_slot(7 * 16 + 6 * 2), (6, false));
    }

    #[test]
    fn only_a_radius_of_exactly_zero_takes_the_default() {
        assert_eq!([0.0, -0.0, -5.0, 0.5, 300.0].map(sound_radius), [AUDIO_DEFAULT_RADIUS, AUDIO_DEFAULT_RADIUS, -5.0, 0.5, 300.0]);
    }

    #[test]
    fn a_played_sound_takes_the_dampening_dilation_and_id_of_retail() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        for (name, ty) in [("Owner", PropertyType::Object), ("Instigator", PropertyType::Object), ("TransientSoundVolume", PropertyType::Float), ("TransientSoundRadius", PropertyType::Float)] {
            package.property(actor, name, ty, 0);
        }
        let pawn = package.class("Pawn", Some(actor));
        package.property(pawn, "SoundDampening", PropertyType::Float, 0);
        package.property(pawn, "Controller", PropertyType::Object, 0);
        let controller = package.class("PlayerController", Some(actor));
        package.property(controller, "Player", PropertyType::Object, 0);
        let level = package.class("LevelInfo", Some(actor));
        package.property(level, "TimeDilation", PropertyType::Float, 0);
        package.class("Sound", None);
        let dir = package.write_to_temp("played-sound-rules").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let [maker, pawn, controller, level, sound] = ["Actor", "Pawn", "PlayerController", "LevelInfo", "Sound"].map(|name| {
            let class = vm.find_class("Fixture", name).unwrap();
            vm.new_object(class, None)
        });
        vm.level = Some(level);
        vm.store.set(level, classes::LevelInfo::TimeDilation, Value::Float(0.25));
        vm.store.set(pawn, classes::Pawn::SoundDampening, Value::Float(0.5));
        vm.store.set(maker, classes::Actor::Instigator, Value::Object(Some(pawn)));
        vm.store.set(maker, classes::Actor::Owner, Value::Object(Some(pawn)));
        let args = [Value::Object(Some(sound)), Value::Byte(2), Value::Float(0.8), Value::Bool(true), Value::Float(0.0), Value::Float(1.0)];
        let heard = |vm: &Vm<std::sync::Arc<p2_package::Loader>>, native: group::Sound| heard_sound(vm, native, maker, &args).unwrap();
        let played = heard(&vm, group::Sound::PlaySound);
        assert_eq!((played.parameters, played.radius, played.id, played.attenuate), (Vector::new(0.4, 0.0, 0.5), AUDIO_DEFAULT_RADIUS, maker.0 as i32 * 16 + 5, true));
        let owned = heard(&vm, group::Sound::PlayOwnedSound);
        assert_eq!((owned.parameters.z, owned.attenuate), (1.0, false));
        vm.store.set(pawn, classes::Pawn::Controller, Value::Object(Some(controller)));
        vm.store.set(controller, classes::PlayerController::Player, Value::Object(Some(controller)));
        assert_eq!(heard(&vm, group::Sound::PlaySound).parameters.z, 1.0);
    }

    #[test]
    fn a_sound_from_what_the_pawn_owns_plays_unpositioned_while_the_view_target_is_empty() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.property(actor, "Owner", PropertyType::Object, 0);
        package.class("Pawn", Some(actor));
        let controller = package.class("PlayerController", Some(actor));
        package.property(controller, "Pawn", PropertyType::Object, 0);
        package.property(controller, "ViewTarget", PropertyType::Object, 0);
        package.class("Sound", None);
        let dir = package.write_to_temp("heard-sound-viewer").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let [controller, pawn, gun, sound] = ["PlayerController", "Pawn", "Actor", "Sound"].map(|name| {
            let class = vm.find_class("Fixture", name).unwrap();
            vm.new_object(class, None)
        });
        vm.store.set(controller, classes::Controller::Pawn, Value::Object(Some(pawn)));
        vm.store.set(gun, classes::Actor::Owner, Value::Object(Some(pawn)));
        vm.set_player(controller).unwrap();
        let args = [Value::Object(Some(gun)), Value::Int(0), Value::Object(Some(sound)), Value::Vector(Vector::ZERO), Value::Vector(Vector::new(1.0, 0.0, 1.0)), Value::Bool(false)];
        client_hear_sound(&mut vm, Some(controller), &args);
        assert_eq!(vm.store.read_or(controller, classes::PlayerController::ViewTarget, None), Some(pawn));
        let played: Vec<_> = vm.take_commands(|command| matches!(command, HostCommand::Sound(_))).collect();
        assert!(matches!(played.as_slice(), [HostCommand::Sound(played)] if !played.attenuate));
    }

    #[test]
    fn an_empty_song_plays_nothing_and_stopping_all_music_keeps_the_silent_song() {
        let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        assert_eq!(vm.call_native("PlayMusic", None, &mut [Value::Str("".into()), Value::Float(0.0), Value::Float(0.5)]).unwrap(), Some(Value::Int(0)));
        vm.host.silent_song = Some(SilentSong { song: "song".to_owned(), fade_in: 0.0, playing: true });
        vm.call_native("StopAllMusic", None, &mut [Value::Float(0.0)]).unwrap();
        assert!(vm.host.silent_song.as_ref().is_some_and(|silent| !silent.playing));
    }
}
