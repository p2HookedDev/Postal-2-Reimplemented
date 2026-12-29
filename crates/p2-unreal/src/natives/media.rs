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
            if let Some(this) = this {
                vm.show_subtitle(this, str_arg(args, 0))?;
            }
            return Ok(None);
        }
        group::Presentation::GetTotalSceneTime => Value::Float(this.map_or(0.0, |this| vm.total_scene_time(this))),
    };
    Ok(Some(value))
}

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
#[path = "../../../p2-tests/unit/p2-unreal/natives/media/results.rs"]
mod results;

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-unreal/natives/media/presentation.rs"]
mod presentation;

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-unreal/natives/media.rs"]
mod tests;
