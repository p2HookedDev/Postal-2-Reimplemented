use super::*;

#[path = "travel.rs"]
mod travel;

const FIRST_SONG: f32 = 0.75;
const SECOND_SONG: f32 = 1.0;
const ZONE_LOOP: f32 = 1.25;
const EFFECT: f32 = 1.5;
const FLASHBANG: f32 = 1.0;
const OTHER_HANDLE: i32 = 2;

impl MusicStage {
    fn with_voice_limit(limit: usize) -> Self {
        let mut stage = Self::with_vm_answer(None);
        stage.load_silence(HIT);
        stage.look_from_distance(100.0);
        stage.played().frame.audio.channels = limit;
        stage
    }

    fn cue_song(&mut self, handle: i32, actor: Option<ObjectId>, pitch: f32) {
        let command = MusicCommand::Play {
            handle, song: String::new(), actor, fade_in: 0.0, volume: SONG_VOLUME, radius: SONG_RADIUS, pitch, legacy: true, in_scene: false, allow_pause: true,
        };
        let song = self.song.clone();
        self.played().frame.audio.commands.push(AudioCommand::Music(command, actor.map(|_| SINGER_AT.into()), Some(song)));
    }

    fn cue_effect(&mut self, effect: PlayedSound) {
        let at = effect.location;
        self.played().frame.audio.commands.push(AudioCommand::Sound(PlayedSound { pitch: EFFECT, ..effect }, at));
    }

    fn with_flashbang(clips_overridden: f32, sound: PlayedSound) -> (Self, f32) {
        let mut stage = Self::with_voice_limit(8);
        let clip = stage.cue_flashbang(clips_overridden, sound);
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG]);
        (stage, clip)
    }

    fn cue_flashbang(&mut self, clips_overridden: f32, sound: PlayedSound) -> f32 {
        let clip = self.world.resource::<SoundBook>().sound(HIT).expect("the clip is loaded").duration;
        assert!(clip > 0.0);
        let flashbang = PlayedSound { flashbang: Some(clip * clips_overridden), slot: 0, attenuate: false, location: None, pitch: FLASHBANG, ..sound };
        self.played().frame.audio.commands.push(AudioCommand::Sound(flashbang, None));
        clip
    }

    fn leave_zones(&mut self) {
        self.played().frame.audio.zone_sounds = Some(Vec::new());
    }

    fn channel_volume(&self, voice: Entity) -> f32 {
        self.world.get::<Channel>(voice).expect("the voice has a channel").volume
    }

    fn let_pass(&mut self, seconds: f32) {
        self.played().seconds += seconds;
        self.world.resource_mut::<Time>().advance_by(Duration::from_secs_f32(seconds));
    }

    fn cue_zone_loop(&mut self, name: &ZoneSoundName, volume: f32) {
        let (sound, song) = match name {
            ZoneSoundName::Sound(_) => (Some(HIT.to_owned()), None),
            ZoneSoundName::Song(_) => (None, Some(silent_song())),
        };
        let entry = ZoneSound { key: (singer(), 0), name: name.clone(), sound, song, volume, pitch: ZONE_LOOP, fade_in: 0.0, fade_out: 0.0 };
        self.played().frame.audio.zone_sounds = Some(vec![entry]);
    }

    fn pitches_after_a_frame(&mut self) -> Vec<f32> {
        self.world.run_system_once(start_sounds).expect("the sound system runs");
        self.world.run_system_once(heard_volume).expect("the mix system runs");
        self.world.run_system_once(sound_limits).expect("the limit system runs");
        self.world.run_system_once(fade_sounds).expect("the fade system runs");
        let mut pitches: Vec<_> = self.world.query::<&PlaybackSettings>().iter(&self.world).map(|settings| settings.speed).collect();
        pitches.sort_by(f32::total_cmp);
        pitches
    }
}

#[test]
fn at_the_voice_limit_a_song_outranks_a_plain_effect_and_an_equal_later_song() {
    for actor in [None, Some(singer())] {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.cue_effect(singer_effect());
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
        stage.cue_song(SONG_HANDLE, actor, FIRST_SONG);
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG], "the song of {actor:?} takes the effect's voice");
        stage.cue_effect(singer_effect());
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG], "the song of {actor:?} keeps its voice");
        let earlier = stage.world.query_filtered::<Entity, With<Channel>>().single(&stage.world).expect("only the song");
        stage.open_sink(earlier);
        stage.cue_song(OTHER_HANDLE, actor, SECOND_SONG);
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG], "the earlier song of {actor:?} keeps its voice");
    }
}

#[test]
fn a_max_priority_effect_can_evict_a_song_and_its_old_handle_stops_safely() {
    for actor in [None, Some(singer())] {
        for stop in [MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 }, MusicCommand::StopAll { fade_out: 1.0 }] {
            let mut stage = MusicStage::with_voice_limit(1);
            stage.cue_song(SONG_HANDLE, actor, FIRST_SONG);
            assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG]);
            stage.cue_effect(PlayedSound { max_priority: true, ..singer_effect() });
            assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "the song of {actor:?} loses its voice");
            stage.played().frame.audio.commands.push(AudioCommand::Music(stop, None, None));
            assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
        }
    }
}

#[test]
fn zone_loops_hold_voices_and_an_evicted_one_can_still_change_volume_and_be_left() {
    for name in zone_loop_names() {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.cue_zone_loop(&name, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        stage.cue_effect(singer_effect());
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP], "{name:?} keeps its voice");
        stage.cue_effect(PlayedSound { max_priority: true, ..singer_effect() });
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "{name:?} loses its voice");
        stage.cue_zone_loop(&name, 0.5);
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "{name:?} changes volume");
        stage.played().frame.audio.zone_sounds = Some(Vec::new());
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "{name:?} is left");
    }
}

#[test]
fn replacing_a_song_with_zero_fade_frees_its_channel_before_the_next_start() {
    for (new_handle, sinks_open) in [(SONG_HANDLE, false), (SONG_HANDLE, true), (OTHER_HANDLE, false), (OTHER_HANDLE, true)] {
        let mut stage = MusicStage::with_voice_limit(2);
        stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
        stage.cue_effect(singer_effect());
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, EFFECT]);
        if sinks_open {
            let voices: Vec<_> = stage.world.query_filtered::<Entity, With<PlaybackSettings>>().iter(&stage.world).collect();
            for voice in voices {
                stage.open_sink(voice);
            }
        }
        if new_handle != SONG_HANDLE {
            stage.played().frame.audio.commands.push(AudioCommand::Music(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 }, None, None));
        }
        stage.cue_song(new_handle, None, SECOND_SONG);
        let pitches = stage.pitches_after_a_frame();
        assert_eq!(pitches, [SECOND_SONG, EFFECT], "handle {new_handle}, sinks open {sinks_open}");
    }
}

#[test]
fn a_new_game_clears_the_previous_games_loops_and_short_effects() {
    let mut stage = MusicStage::with_voice_limit(8);
    stage.cue_song(SONG_HANDLE, Some(singer()), FIRST_SONG);
    stage.cue_song(OTHER_HANDLE, None, SECOND_SONG);
    stage.cue_zone_loop(&ZoneSoundName::Sound(ObjectId::from_index(3)), 1.0);
    stage.cue_effect(singer_effect());
    let ambient = stage.hear_ambient(1.0);
    assert_eq!(stage.world.query::<&Channel>().iter(&stage.world).count(), 5);
    stage.world.resource_mut::<Play>().generation += 1;
    stage.world.run_system_once(change_level).expect("the level change system runs");
    assert!(stage.world.get_entity(ambient).is_err());
    assert!(stage.pitches_after_a_frame().is_empty());
}

#[test]
fn an_actor_song_ranks_by_its_live_stream_volume_even_during_a_fade() {
    let mut stage = MusicStage::with_vm_answer(Some(HIDDEN_ZONE_SHARE));
    stage.view_actor_at_distance(2800.0, 5000.0);
    let voice = stage.start(attenuated_song(StreamFade::FromVolume, SONG_RADIUS, 1.0), Some(SINGER_AT.into()));
    stage.assert_priority(voice, 3.0 + SONG_VOLUME * 0.36);
    stage.open_sink(voice);
    let [heard, _] = stage.mix(voice, 0.0);
    assert_eq!(heard, 0.0);
    stage.assert_priority(voice, 3.0 + 0.28 * 0.9216);
}

#[test]
fn the_next_zone_can_restart_an_evicted_loop_but_the_same_entry_stays_stopped() {
    for name in zone_loop_names() {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.cue_zone_loop(&name, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        stage.cue_effect(PlayedSound { max_priority: true, ..singer_effect() });
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
        let effect = stage.world.query_filtered::<Entity, With<Channel>>().single(&stage.world).expect("only the effect");
        stage.world.despawn(effect);
        stage.cue_zone_loop(&name, 0.5);
        assert!(stage.pitches_after_a_frame().is_empty());
        stage.cue_zone_loop(&name, 0.5);
        stage.played().frame.audio.zone_sounds.as_mut().expect("next zone")[0].key.0 = ObjectId::from_index(8);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP], "{name:?} restarts in a new zone");
    }
}

#[test]
fn a_flashbang_replaces_plain_voices_and_shares_the_remaining_limit_with_music() {
    for limit in [1, 2] {
        let mut stage = MusicStage::with_voice_limit(limit);
        stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
        stage.cue_effect(singer_effect());
        assert_eq!(stage.pitches_after_a_frame().len(), limit);
        stage.cue_effect(PlayedSound { flashbang: Some(1.0), slot: 0, attenuate: false, ..singer_effect() });
        let pitches = stage.pitches_after_a_frame();
        assert_eq!(pitches.len(), limit);
        assert_eq!(pitches.contains(&FIRST_SONG), limit > 1);
        assert_eq!(stage.world.query_filtered::<Entity, With<FlashbangSound>>().iter(&stage.world).count(), 1);
    }
}

#[test]
fn a_playing_background_voice_tracks_the_view_target_and_volume_changes() {
    for (name, bonus, start_factor, final_factor) in [
        (ZoneSoundName::Song("town".to_owned()), 4.0, 0.75, 0.9375),
        (ZoneSoundName::Sound(ObjectId::from_index(3)), 1.0, 0.01, 1.0),
    ] {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.look_from([50_000.0, 0.0, 0.0].into());
        stage.cue_zone_loop(&name, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        let voice = stage.world.query_filtered::<Entity, With<Channel>>().single(&stage.world).expect("one background voice");
        stage.assert_priority(voice, bonus + start_factor);
        stage.open_sink(voice);
        let point = [25_000.0, 0.0, 0.0];
        stage.look_from(point.into());
        stage.played().actors.insert(singer(), ActorSnapshot::kept_at(point, None));
        stage.cue_zone_loop(&name, 0.5);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        stage.assert_priority(voice, bonus + 0.5 * final_factor);
    }
}

#[test]
fn a_flashbang_clip_that_outlasts_its_override_plays_on_beside_new_effects() {
    let (mut stage, clip) = MusicStage::with_flashbang(0.25, singer_effect());
    stage.let_pass(clip * 0.125);
    stage.cue_effect(singer_effect());
    assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "the override still runs");
    stage.let_pass(clip * 0.25);
    stage.cue_effect(singer_effect());
    assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG, EFFECT], "the override is over, the clip is not");
}

#[test]
fn a_flashbang_clip_that_ends_before_its_override_lets_new_effects_play() {
    let (mut stage, clip) = MusicStage::with_flashbang(4.0, singer_effect());
    stage.let_pass(clip * 0.5);
    stage.cue_effect(singer_effect());
    assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "the clip still plays");
    stage.let_pass(clip);
    let voice = stage.world.query_filtered::<Entity, With<FlashbangSound>>().single(&stage.world).expect("one flashbang voice");
    let mode = stage.world.get::<PlaybackSettings>(voice).expect("the voice has settings").mode;
    assert!(matches!(mode, bevy::audio::PlaybackMode::Despawn));
    stage.world.despawn(voice);
    stage.cue_effect(singer_effect());
    assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "the clip is over, the override is not");
}

#[test]
fn a_stop_that_ends_the_flashbang_lets_effects_play_from_the_same_frame_on() {
    use p2_unreal::SoundStop::{All, Scene};
    for (stop, in_scene, ends) in [(All, false, true), (All, true, true), (Scene, true, true), (Scene, false, false)] {
        let (mut stage, _) = MusicStage::with_flashbang(4.0, PlayedSound { in_scene, ..singer_effect() });
        stage.cue_effect(singer_effect());
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "{stop:?}, in scene {in_scene}: before the stop");
        let [with_the_stop, after_it]: [&[f32]; 2] = if ends { [&[EFFECT], &[EFFECT, EFFECT]] } else { [&[FLASHBANG], &[FLASHBANG]] };
        stage.played().frame.audio.sound_stop = Some(stop);
        stage.cue_effect(singer_effect());
        assert_eq!(stage.pitches_after_a_frame(), with_the_stop, "{stop:?}, in scene {in_scene}: with the stop");
        stage.cue_effect(PlayedSound { slot: 2, ..singer_effect() });
        assert_eq!(stage.pitches_after_a_frame(), after_it, "{stop:?}, in scene {in_scene}: after the stop");
    }
}

fn zone_loop_names() -> [ZoneSoundName; 2] {
    [ZoneSoundName::Song("town".to_owned()), ZoneSoundName::Sound(ObjectId::from_index(3))]
}

#[test]
fn a_flashbang_rejects_only_the_songs_requested_after_it_in_the_same_tick() {
    for actor in [None, Some(singer())] {
        let mut stage = MusicStage::with_voice_limit(8);
        stage.cue_song(SONG_HANDLE, actor, FIRST_SONG);
        let clip = stage.cue_flashbang(0.25, singer_effect());
        stage.cue_song(OTHER_HANDLE, actor, SECOND_SONG);
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, FLASHBANG]);
        assert!(!stage.world.resource::<SoundBook>().songs.contains_key(&OTHER_HANDLE));
        stage.let_pass(clip * 0.5);
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, FLASHBANG]);
    }
}

#[test]
fn an_unmixed_frame_keeps_music_controls_and_the_latest_zone_list() {
    let mut stage = MusicStage::with_voice_limit(8);
    stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG]);
    stage.played().frame.audio.commands.push(AudioCommand::Music(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 }, None, None));
    stage.cue_zone_loop(&ZoneSoundName::Sound(ObjectId::from_index(3)), 1.0);
    let mut old = std::mem::take(&mut stage.played().frame);
    stage.cue_song(OTHER_HANDLE, None, SECOND_SONG);
    stage.played().frame.carry_from(&mut old);
    assert_eq!(stage.pitches_after_a_frame(), [SECOND_SONG, ZONE_LOOP]);
    assert!(old.audio.zone_sounds.is_none());
    stage.cue_zone_loop(&ZoneSoundName::Song("other".to_owned()), 1.0);
    let mut old = std::mem::take(&mut stage.played().frame);
    stage.leave_zones();
    stage.played().frame.carry_from(&mut old);
    assert_eq!(stage.pitches_after_a_frame(), [SECOND_SONG]);
}

#[test]
fn the_first_unmixed_copy_of_a_clip_is_still_available_to_the_next_frame() {
    let mut stage = MusicStage::with_vm_answer(None);
    stage.played().frame.audio.sound_files.push(hit_file(SILENT_WAV.to_vec()));
    let mut old = std::mem::take(&mut stage.played().frame);
    stage.cue_effect(singer_effect());
    stage.played().frame.carry_from(&mut old);
    assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
    assert!(old.audio.sound_files.is_empty());
}

#[test]
fn a_song_asked_for_during_a_flashbang_override_never_starts() {
    for actor in [None, Some(singer())] {
        let (mut stage, clip) = MusicStage::with_flashbang(0.25, singer_effect());
        stage.cue_song(SONG_HANDLE, actor, FIRST_SONG);
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "the song of {actor:?} during the override");
        stage.let_pass(clip * 0.5);
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "the song of {actor:?} after the override");
        stage.cue_song(OTHER_HANDLE, actor, FIRST_SONG);
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, FLASHBANG], "a later song of {actor:?}");
    }
}

#[test]
fn a_song_from_before_a_flashbang_keeps_playing_and_obeys_the_script_during_the_override() {
    const LOWERED: f32 = SONG_VOLUME / 2.0;
    for actor in [None, Some(singer())] {
        let mut stage = MusicStage::with_voice_limit(8);
        stage.cue_song(SONG_HANDLE, actor, FIRST_SONG);
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG]);
        let song = stage.world.resource::<SoundBook>().songs[&SONG_HANDLE].entity;
        assert_eq!(stage.channel_volume(song), SONG_VOLUME);
        stage.cue_flashbang(4.0, singer_effect());
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, FLASHBANG], "the song of {actor:?} outlives the start");
        stage.played().frame.audio.commands.push(AudioCommand::Music(MusicCommand::SetVolume { volume: LOWERED }, None, None));
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, FLASHBANG], "the song of {actor:?} is turned down");
        assert_eq!(stage.channel_volume(song), LOWERED);
        stage.played().frame.audio.commands.push(AudioCommand::Music(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 }, None, None));
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "the song of {actor:?} is stopped");
    }
}

#[test]
fn a_zone_loop_from_before_a_flashbang_changes_volume_and_is_left_during_the_override() {
    for name in zone_loop_names() {
        let mut stage = MusicStage::with_voice_limit(8);
        stage.cue_zone_loop(&name, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        let zone_loop = stage.world.resource::<SoundBook>().zone_sounds[0].entity.expect("the zone loop plays");
        stage.cue_flashbang(4.0, singer_effect());
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG, ZONE_LOOP], "{name:?} outlives the start");
        stage.cue_zone_loop(&name, 0.5);
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG, ZONE_LOOP], "{name:?} changes volume");
        assert_eq!(stage.channel_volume(zone_loop), 0.5, "{name:?}");
        stage.leave_zones();
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "{name:?} is left");
    }
}

#[test]
fn a_zone_loop_entered_during_a_flashbang_override_starts_once_when_it_ends() {
    for name in zone_loop_names() {
        let (mut stage, clip) = MusicStage::with_flashbang(0.25, singer_effect());
        stage.cue_zone_loop(&name, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "{name:?} is entered");
        stage.let_pass(clip * 0.125);
        stage.cue_zone_loop(&name, 0.5);
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "{name:?} changes volume while it waits");
        stage.let_pass(clip * 0.25);
        for frame in ["first", "second"] {
            assert!(stage.played().frame.audio.zone_sounds.is_none(), "no new zone update");
            assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG, ZONE_LOOP], "{name:?}, {frame} frame after the override");
        }
        let zone_loop = stage.world.resource::<SoundBook>().zone_sounds[0].entity.expect("the zone loop plays");
        assert_eq!(stage.channel_volume(zone_loop), 0.5, "{name:?} starts at its latest volume");
        stage.leave_zones();
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "{name:?} is left");
    }
}

#[test]
fn leaving_a_zone_cancels_its_wait_for_the_flashbang_to_end() {
    for name in zone_loop_names() {
        let (mut stage, clip) = MusicStage::with_flashbang(0.25, singer_effect());
        stage.cue_zone_loop(&name, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "{name:?} is entered");
        stage.leave_zones();
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "{name:?} is left");
        stage.let_pass(clip * 0.5);
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG], "{name:?} after the override");
        stage.cue_zone_loop(&name, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [FLASHBANG, ZONE_LOOP], "{name:?} is entered again");
    }
}

#[test]
fn a_silent_effect_leaves_the_live_voice_of_its_actor_and_slot_alone() {
    for attenuate in [true, false] {
        let mut stage = MusicStage::with_voice_limit(8);
        let effect = |volume| PlayedSound { volume, attenuate, ..singer_effect() };
        let live = stage.start_effect(effect(1.0));
        assert_eq!(stage.start_effect(effect(0.0)), live, "attenuate {attenuate}: the silent request must leave the slot alone");
        let voices: Vec<_> = stage.world.query_filtered::<Entity, With<Channel>>().iter(&stage.world).collect();
        assert_eq!(voices, [live], "attenuate {attenuate}");
        assert_ne!(stage.start_effect(effect(0.5)), live, "attenuate {attenuate}: an audible effect takes the slot");
        assert!(stage.world.get_entity(live).is_err(), "attenuate {attenuate}");
    }
}

#[test]
fn a_muted_ambient_cannot_start_but_one_on_a_dark_light_can() {
    for attached in [false, true] {
        let mut stage = MusicStage::with_voice_limit(8);
        for (priority_volume, started) in [(0.0, 0), (0.5, 1)] {
            let dark = crate::actors::AmbientActor {
                sound: ObjectId::from_index(7), priority_volume, location: SINGER_AT.into(), radius: SONG_RADIUS, volume: 0.0, pitch: 1.0, attached,
            };
            stage.played().frame.audio.ambients.push((singer(), dark, HIT.into()));
            assert_eq!(stage.pitches_after_a_frame().len(), started, "attached {attached}, priority volume {priority_volume}");
        }
    }
}
