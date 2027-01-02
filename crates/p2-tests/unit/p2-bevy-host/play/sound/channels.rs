use super::*;

#[path = "travel.rs"]
mod travel;

const FIRST_SONG: f32 = 0.75;
const SECOND_SONG: f32 = 1.0;
const ZONE_LOOP: f32 = 1.25;
const EFFECT: f32 = 1.5;
const FLASHBANG: f32 = 1.0;
const AMBIENT: f32 = 1.0;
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
        let entry = ZoneSound { entry_volume: volume, volume, ..zone_slot(singer(), 0, name, ZONE_LOOP) };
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

fn block_the_only_voice(stage: &mut MusicStage) {
    stage.cue_effect(PlayedSound { max_priority: true, ..singer_effect() });
    assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
}

fn only_voice(stage: &mut MusicStage) -> Entity {
    stage.world.query_filtered::<Entity, With<Channel>>().single(&stage.world).expect("one voice plays")
}

fn pitches_after_the_only_voice_ends(stage: &mut MusicStage) -> Vec<f32> {
    let voice = only_voice(stage);
    stage.world.despawn(voice);
    stage.pitches_after_a_frame()
}

#[test]
fn a_zone_loop_refused_a_voice_starts_once_when_one_is_free() {
    for name in zone_loop_names() {
        let mut stage = MusicStage::with_voice_limit(1);
        block_the_only_voice(&mut stage);
        stage.cue_zone_loop(&name, 1.0);
        for _ in 0..3 {
            assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "{name:?} waits");
        }
        assert_eq!(pitches_after_the_only_voice_ends(&mut stage), [ZONE_LOOP], "{name:?} starts without a new zone list");
        let started = only_voice(&mut stage);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        assert_eq!(only_voice(&mut stage), started, "{name:?} starts again");

        block_the_only_voice(&mut stage);
        assert!(pitches_after_the_only_voice_ends(&mut stage).is_empty(), "{name:?} comes back after losing its voice");
    }
}

#[test]
fn a_refused_one_shot_cannot_take_a_channel_freed_later_in_the_tick() {
    for stop_first in [false, true] {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG]);
        stage.cue_effect(singer_effect());
        let commands = &mut stage.played().frame.audio.commands;
        commands.push(AudioCommand::Music(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 }, None, None));
        if stop_first {
            commands.reverse();
        }
        let expected: &[f32] = if stop_first { &[EFFECT] } else { &[] };
        assert_eq!(stage.pitches_after_a_frame(), expected);
    }
}

#[test]
fn the_first_zone_request_also_counts_voices_started_in_the_same_frame() {
    for name in zone_loop_names() {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.cue_effect(PlayedSound { max_priority: true, ..singer_effect() });
        stage.cue_zone_loop(&name, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
        assert_eq!(pitches_after_the_only_voice_ends(&mut stage), [ZONE_LOOP]);
    }
}

#[test]
fn a_zone_loop_still_waiting_for_a_voice_is_dropped_when_its_zone_is_left() {
    const NEXT_LOOP: f32 = 0.75;
    let [song, effect] = zone_loop_names();
    for (left, entered) in [(&song, None), (&effect, None), (&song, Some(&effect)), (&effect, Some(&song))] {
        let mut stage = MusicStage::with_voice_limit(1);
        block_the_only_voice(&mut stage);
        stage.cue_zone_loop(left, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
        match entered {
            Some(name) => {
                stage.cue_zone_loop(name, 1.0);
                let entry = &mut stage.played().frame.audio.zone_sounds.as_mut().expect("next zone")[0];
                (entry.key.0, entry.pitch) = (ObjectId::from_index(8), NEXT_LOOP);
            }
            None => stage.leave_zones(),
        }
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
        let expected: &[f32] = if entered.is_some() { &[NEXT_LOOP] } else { &[] };
        assert_eq!(pitches_after_the_only_voice_ends(&mut stage), expected, "{left:?} left for {entered:?}");
    }
}

#[test]
fn a_zone_loop_entered_as_the_voice_limit_drops_waits_for_a_free_voice() {
    let [_, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(3);
    stage.played().frame.audio.sound_volume = 1.0;
    stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
    stage.cue_song(OTHER_HANDLE, None, SECOND_SONG);
    stage.cue_effect(singer_effect());
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, SECOND_SONG, EFFECT]);
    stage.played().frame.audio.channels = 2;
    stage.cue_zone_loop(&effect, 1.0);
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, SECOND_SONG]);
    stage.played().frame.audio.commands.push(AudioCommand::Music(MusicCommand::Stop { handle: OTHER_HANDLE, fade_out: 0.0 }, None, None));
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, ZONE_LOOP]);
}

#[test]
fn only_the_ambient_slot_of_a_gone_actor_gives_its_voice_to_an_equal_effect() {
    for (slot, freed) in [(SLOT_AMBIENT, true), (1, false)] {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.cue_effect(PlayedSound { slot, ..singer_effect() });
        if slot == SLOT_AMBIENT {
            stage.cue_ambient(1.0);
        }
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
        let orphan = only_voice(&mut stage);
        stage.played().actors.get_mut(&singer()).expect("the singer is placed").gone = true;
        stage.cue_effect(PlayedSound { actor: None, ..singer_effect() });
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "slot {slot}");
        assert_eq!(only_voice(&mut stage) != orphan, freed, "slot {slot}");
    }
}

#[test]
fn a_script_effect_on_the_ambient_slot_replaces_the_playing_ambient_unless_it_may_not_override() {
    let other_slot = singer_effect().slot;
    let cases: [(u8, bool, &[f32]); 4] = [
        (SLOT_AMBIENT, true, &[AMBIENT]),
        (SLOT_AMBIENT, false, &[EFFECT]),
        (other_slot, true, &[AMBIENT, EFFECT]),
        (other_slot, false, &[AMBIENT, EFFECT]),
    ];
    for (slot, no_override, heard) in cases {
        let mut stage = MusicStage::with_voice_limit(8);
        stage.cue_ambient(1.0);
        assert_eq!(stage.pitches_after_a_frame(), [AMBIENT]);
        let original = only_voice(&mut stage);
        stage.cue_effect(PlayedSound { slot, no_override, ..singer_effect() });
        for frame in ["first", "second"] {
            stage.cue_ambient(1.0);
            assert_eq!(stage.pitches_after_a_frame(), heard, "slot {slot}, no override {no_override}, {frame} frame");
        }
        assert_eq!(stage.world.get_entity(original).is_ok(), heard.contains(&AMBIENT), "slot {slot}, no override {no_override}");
    }
}

#[test]
fn an_ambient_waits_for_the_script_effect_that_took_its_slot_in_the_same_frame() {
    let mut stage = MusicStage::with_voice_limit(8);
    stage.cue_effect(PlayedSound { slot: SLOT_AMBIENT, ..singer_effect() });
    for frame in ["first", "second"] {
        stage.cue_ambient(1.0);
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "{frame} frame");
    }
    stage.cue_ambient(1.0);
    assert_eq!(pitches_after_the_only_voice_ends(&mut stage), [AMBIENT]);
}

#[test]
fn a_script_effect_on_the_ambient_slot_ends_in_the_first_frame_its_actor_has_no_ambient() {
    for frames_with_ambient in [0, 1] {
        let mut stage = MusicStage::with_voice_limit(8);
        stage.cue_effect(PlayedSound { slot: SLOT_AMBIENT, ..singer_effect() });
        for _ in 0..frames_with_ambient {
            stage.cue_ambient(1.0);
            assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
        }
        assert!(stage.pitches_after_a_frame().is_empty(), "{frames_with_ambient} frames with the ambient");
    }
    let mut stage = MusicStage::with_voice_limit(8);
    stage.cue_effect(singer_effect());
    assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "another slot needs no ambient");
}

#[test]
fn an_unopposed_no_override_start_still_allows_the_automatic_loop() {
    let mut stage = MusicStage::with_voice_limit(1);
    stage.cue_effect(PlayedSound { slot: SLOT_AMBIENT, no_override: true, ..singer_effect() });
    stage.cue_ambient(1.0);
    assert_eq!(stage.pitches_after_a_frame(), [AMBIENT]);
}

#[test]
fn the_ambient_slot_checks_the_clip_and_updates_gain_even_for_a_script_start() {
    const OTHER: &str = "Sounds.Hiss";
    let mut stage = MusicStage::with_voice_limit(2);
    stage.cue_effect(PlayedSound { slot: SLOT_AMBIENT, ..singer_effect() });
    stage.cue_ambient(0.25);
    assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
    let voice = only_voice(&mut stage);
    assert_eq!(stage.world.get::<HeardSound>(voice).unwrap().volume, 0.25);

    stage.load_silence(OTHER);
    stage.cue_effect(PlayedSound { slot: SLOT_AMBIENT, sound: OTHER.to_owned(), ..singer_effect() });
    stage.cue_ambient(1.0);
    assert!(stage.pitches_after_a_frame().is_empty(), "the slot was occupied at scan time, then the clip mismatch stopped it");
    stage.cue_ambient(1.0);
    assert_eq!(stage.pitches_after_a_frame(), [AMBIENT]);
}

#[test]
fn a_zone_effect_that_waited_for_a_voice_starts_at_the_current_sound_volume() {
    const ENTRY: f32 = 0.8;
    const LOWERED: f32 = 0.25;
    let [song, effect] = zone_loop_names();
    for (name, expected) in [(song, ENTRY), (effect, ENTRY * LOWERED)] {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.played().frame.audio.sound_volume = 1.0;
        block_the_only_voice(&mut stage);
        stage.cue_zone_loop(&name, ENTRY);
        assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
        stage.played().frame.audio.sound_volume = LOWERED;
        assert_eq!(pitches_after_the_only_voice_ends(&mut stage), [ZONE_LOOP]);
        let voice = only_voice(&mut stage);
        let base = stage.world.get::<BaseVolume>(voice).expect("the zone loop has a base volume").0;
        for volume in [stage.channel_volume(voice), base] {
            assert!(close(volume, expected), "{name:?} starts at {volume}, not {expected}");
        }
    }
}

#[test]
fn a_muted_zone_effect_waits_without_taking_a_channel() {
    let [_, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(1);
    stage.cue_effect(singer_effect());
    stage.cue_zone_loop(&effect, 0.8);
    let frame = &mut stage.played().frame.audio;
    frame.sound_volume = 0.0;
    frame.zone_sounds.as_mut().unwrap()[0].volume = 0.0;
    assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
    stage.played().frame.audio.sound_volume = 0.25;
    assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
    let voice = only_voice(&mut stage);
    assert!(close(stage.channel_volume(voice), 0.2));
}

#[test]
fn a_zone_loop_evicted_by_a_later_entry_of_its_own_list_stays_silent() {
    let [song, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(1);
    stage.played().frame.audio.sound_volume = 1.0;
    stage.cue_zone_loop(&song, 1.0);
    let mut stronger = stage.played().frame.audio.zone_sounds.take().expect("a zone list").remove(0);
    (stronger.key.1, stronger.pitch) = (1, SECOND_SONG);
    stage.cue_zone_loop(&effect, 1.0);
    stage.played().frame.audio.zone_sounds.as_mut().expect("a zone list").push(stronger);
    assert_eq!(stage.pitches_after_a_frame(), [SECOND_SONG]);
    stage.cue_zone_loop(&effect, 1.0);
    for frame in ["the song's entry is gone", "a voice is free"] {
        assert!(stage.pitches_after_a_frame().is_empty(), "{frame}");
    }
}

#[test]
fn skipping_a_scene_stops_its_zone_effect_but_keeps_background_music_and_older_loops() {
    let [song, effect] = zone_loop_names();
    for (name, started_in_scene, stopped) in [(&effect, true, true), (&song, true, false), (&effect, false, false)] {
        let mut stage = MusicStage::with_voice_limit(2);
        stage.played().frame.audio.scene_running = started_in_scene;
        stage.cue_zone_loop(name, 1.0);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        let original = only_voice(&mut stage);

        stage.played().frame.audio.scene_running = true;
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        let frame = &mut stage.played().frame.audio;
        frame.scene_running = false;
        frame.sound_stop = Some(p2_unreal::SoundStop::Scene);
        let remaining = stage.pitches_after_a_frame();
        if stopped {
            assert!(remaining.is_empty());
            stage.leave_zones();
            assert!(stage.pitches_after_a_frame().is_empty());
            stage.cue_zone_loop(name, 1.0);
            assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
            assert_ne!(only_voice(&mut stage), original);
        } else {
            assert_eq!(remaining, [ZONE_LOOP]);
            assert_eq!(only_voice(&mut stage), original);
        }
    }
}

#[test]
fn skipping_a_scene_restarts_only_ambients_that_started_in_it_and_are_still_audible() {
    for started_in_scene in [true, false] {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.played().frame.audio.scene_running = started_in_scene;
        let original = stage.hear_ambient(1.0);
        stage.played().frame.audio.scene_running = true;
        assert_eq!(stage.hear_ambient(1.0), original);
        let frame = &mut stage.played().frame.audio;
        frame.scene_running = false;
        frame.sound_stop = Some(p2_unreal::SoundStop::Scene);
        let current = stage.hear_ambient(1.0);
        assert_eq!(current != original, started_in_scene);
        assert_eq!(only_voice(&mut stage), current);
        assert!(stage.world.get::<SceneSound>(current).is_none());
    }
}

#[test]
fn a_deleted_ambient_actor_frees_its_voice_before_the_next_effect() {
    let mut stage = MusicStage::with_voice_limit(1);
    let voice = stage.hear_ambient(1.0);
    stage.played().actors.get_mut(&singer()).expect("the singer is placed").gone = true;
    stage.cue_effect(PlayedSound { actor: None, ..singer_effect() });
    assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
    assert_ne!(only_voice(&mut stage), voice);
}

#[test]
fn an_out_of_range_ambient_releases_its_channel_before_quieter_loops_start() {
    let mut stage = MusicStage::with_voice_limit(1);
    let voice = stage.hear_ambient(1.0);
    let quieter = crate::actors::AmbientActor {
        sound: ObjectId::from_index(7), candidate_volume: 0.25, priority_volume: 0.25, location: SINGER_AT.into(), radius: SONG_RADIUS, volume: 0.25, pitch: FIRST_SONG, attached: false,
    };
    stage.played().frame.audio.ambients.push((ObjectId::from_index(9), quieter, HIT.into()));
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG]);
    assert_ne!(only_voice(&mut stage), voice);
}

#[test]
fn ambient_candidates_rank_before_wall_loss_and_the_first_refusal_ends_new_starts() {
    const PLAYING: f32 = 1.0;
    const BLOCKED: f32 = 0.75;
    const CLEAR: f32 = 1.5;
    let [blocked, clear] = [8, 9].map(ObjectId::from_index);
    let ambient = |priority_volume, volume, pitch| crate::actors::AmbientActor {
        sound: ObjectId::from_index(7), candidate_volume: priority_volume, priority_volume, location: SINGER_AT.into(), radius: SONG_RADIUS, volume, pitch, attached: false,
    };
    let mut stage = MusicStage::with_voice_limit(1);
    stage.look_from_distance(2800.0);
    stage.played().frame.audio.muffling = vec![(singer(), None), (blocked, Some(HIDDEN_ZONE_SHARE)), (clear, None)];

    stage.played().frame.audio.ambients.push((singer(), ambient(0.45, 1.0, PLAYING), HIT.into()));
    assert_eq!(stage.pitches_after_a_frame(), [PLAYING]);
    let playing = only_voice(&mut stage);
    stage.assert_priority(playing, 0.44118);

    stage.played().frame.audio.ambients.extend([
        (clear, ambient(0.5, 1.0, CLEAR), HIT.into()),
        (blocked, ambient(1.0, 1.0, BLOCKED), HIT.into()),
        (singer(), ambient(0.45, 0.25, PLAYING), HIT.into()),
    ]);
    assert_eq!(stage.pitches_after_a_frame(), [PLAYING], "the refused ambient ends the launches");
    assert_eq!(only_voice(&mut stage), playing);
    assert_eq!(stage.world.get::<HeardSound>(playing).map(|heard| heard.volume), Some(0.25), "the playing ambient updates");

    stage.played().frame.audio.ambients.extend([
        (clear, ambient(0.5, 1.0, CLEAR), HIT.into()),
        (singer(), ambient(0.45, 0.25, PLAYING), HIT.into()),
    ]);
    assert_eq!(stage.pitches_after_a_frame(), [CLEAR], "without the refused ambient the clear one starts");
    let started = only_voice(&mut stage);
    stage.assert_priority(started, 0.4902);
}

const BROKEN: &str = "Sounds.Broken";

fn unplayable_files() -> [(&'static str, Option<p2_assets::Sound>); 2] {
    [("missing", None), ("undecodable", hit_file(b"not a sound".to_vec()).1)]
}

#[test]
fn an_unplayable_clip_does_not_block_the_next_ambient() {
    for (case, file) in unplayable_files() {
        let mut stage = MusicStage::with_voice_limit(1);
        let cue_broken_before_valid = |stage: &mut MusicStage| {
            stage.cue_ambient(1.0);
            let ambients = &mut stage.played().frame.audio.ambients;
            let broken = crate::actors::AmbientActor { sound: ObjectId::from_index(8), candidate_volume: 2.0, pitch: EFFECT, ..ambients[0].1 };
            ambients.push((ObjectId::from_index(9), broken, BROKEN.into()));
        };
        cue_broken_before_valid(&mut stage);
        assert!(stage.pitches_after_a_frame().is_empty(), "{case}: the clip may still arrive");

        stage.played().frame.audio.sound_files.push((BROKEN.to_owned(), file));
        cue_broken_before_valid(&mut stage);
        assert_eq!(stage.pitches_after_a_frame(), [AMBIENT], "{case}");
        let voice = only_voice(&mut stage);
        cue_broken_before_valid(&mut stage);
        assert_eq!(stage.pitches_after_a_frame(), [AMBIENT], "{case}: next frame");
        assert_eq!(only_voice(&mut stage), voice, "{case}: the valid ambient must keep its voice");
    }
}

#[test]
fn a_voice_limit_prefers_the_louder_candidate_when_both_final_gains_are_clamped() {
    let mut stage = MusicStage::with_voice_limit(1);
    let [quiet, louder] = [singer(), ObjectId::from_index(9)];
    stage.played().frame.audio.muffling.push((louder, None));
    let ambient = |pitch, candidate_volume| crate::actors::AmbientActor {
        sound: ObjectId::from_index(7), candidate_volume, priority_volume: 1.0, location: SINGER_AT.into(), radius: SONG_RADIUS, volume: 1.0, pitch, attached: false,
    };
    stage.played().frame.audio.ambients.extend([
        (quiet, ambient(FIRST_SONG, 1.2), HIT.into()),
        (louder, ambient(SECOND_SONG, 1.8), HIT.into()),
    ]);
    assert_eq!(stage.pitches_after_a_frame(), [SECOND_SONG]);
}

#[test]
fn a_boosted_ambient_starts_at_a_capped_priority_and_gains_its_boost_once_mixed() {
    const BOOSTED: f32 = 1.6;
    let between = PlayedSound { attenuate: false, volume: (BOOSTED - 1.0) / 2.0, ..singer_effect() };
    for (priority_volume, winner) in [(1.0, EFFECT), (BOOSTED, AMBIENT)] {
        for next_volume in [1.0, 0.5] {
            let case = format!("priority volume {priority_volume}, next volume {next_volume}");
            let cue = |stage: &mut MusicStage, volume| {
                stage.cue_ambient(volume);
                stage.played().frame.audio.ambients[0].1.priority_volume = priority_volume;
            };
            let mut stage = MusicStage::with_voice_limit(1);
            stage.cue_effect(singer_effect());
            assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
            cue(&mut stage, 1.0);
            assert_eq!(stage.pitches_after_a_frame(), [EFFECT], "{case}: an equal capped priority takes no voice");
            cue(&mut stage, 1.0);
            assert_eq!(pitches_after_the_only_voice_ends(&mut stage), [AMBIENT], "{case}");
            let voice = only_voice(&mut stage);
            stage.assert_priority(voice, 1.0);

            stage.open_sink(voice);
            cue(&mut stage, next_volume);
            assert_eq!(stage.pitches_after_a_frame(), [AMBIENT], "{case}");
            assert_eq!(only_voice(&mut stage), voice, "{case}: the ambient must keep its voice");
            stage.assert_priority(voice, priority_volume);
            stage.cue_effect(between.clone());
            cue(&mut stage, next_volume);
            assert_eq!(stage.pitches_after_a_frame(), [winner], "{case}: against an effect between the two priorities");
        }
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
                sound: ObjectId::from_index(7), candidate_volume: priority_volume, priority_volume, location: SINGER_AT.into(), radius: SONG_RADIUS, volume: 0.0, pitch: 1.0, attached,
            };
            stage.played().frame.audio.ambients.push((singer(), dark, HIT.into()));
            assert_eq!(stage.pitches_after_a_frame().len(), started, "attached {attached}, priority volume {priority_volume}");
        }
    }
}

fn song_named(name: &str) -> ZoneSoundName {
    ZoneSoundName::Song(name.to_owned())
}

fn zone_slot(zone: ObjectId, slot: usize, name: &ZoneSoundName, pitch: f32) -> ZoneSound {
    let (sound, song) = match name {
        ZoneSoundName::Sound(_) => (Some(HIT.to_owned()), None),
        ZoneSoundName::Song(_) => (None, Some(silent_song())),
    };
    ZoneSound { key: (zone, slot), name: name.clone(), sound, song, entry_volume: 1.0, volume: 1.0, pitch, fade_in: 0.0, fade_out: 0.0 }
}

impl MusicStage {
    fn cue_zone_slots(&mut self, slots: impl IntoIterator<Item = ZoneSound>) {
        let audio = &mut self.played().frame.audio;
        let mut slots: Vec<_> = slots.into_iter().collect();
        for slot in slots.iter_mut().filter(|slot| matches!(slot.name, ZoneSoundName::Sound(_))) {
            slot.volume = (slot.entry_volume * audio.sound_volume).clamp(0.0, 1.0);
        }
        audio.zone_sounds = Some(slots);
    }
}

#[test]
fn an_unavailable_effect_delays_the_rest_of_the_zone_until_its_clip_arrives() {
    let [song, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(2);
    stage.world.resource_mut::<SoundBook>().sounds.remove(HIT);
    stage.cue_zone_slots([zone_slot(singer(), 0, &effect, ZONE_LOOP), zone_slot(singer(), 1, &song, FIRST_SONG)]);
    assert!(stage.pitches_after_a_frame().is_empty());
    stage.played().frame.audio.sound_files.push(hit_file(SILENT_WAV.to_vec()));
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, ZONE_LOOP]);
}

#[test]
fn an_unplayable_clip_does_not_block_later_zone_slots() {
    let [song, effect] = zone_loop_names();
    for (case, file) in unplayable_files() {
        let mut stage = MusicStage::with_voice_limit(2);
        let broken = ZoneSound { sound: Some(BROKEN.to_owned()), ..zone_slot(singer(), 0, &ZoneSoundName::Sound(ObjectId::from_index(4)), EFFECT) };
        stage.cue_zone_slots([broken, zone_slot(singer(), 1, &effect, ZONE_LOOP), zone_slot(singer(), 2, &song, FIRST_SONG)]);
        assert!(stage.pitches_after_a_frame().is_empty(), "{case}: the clip may still arrive");

        stage.played().frame.audio.sound_files.push((BROKEN.to_owned(), file));
        for frame in ["first", "second"] {
            assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, ZONE_LOOP], "{case}, {frame} frame");
            assert!(stage.world.resource::<SoundBook>().waiting_zones.is_none(), "{case}, {frame} frame: the zone still waits");
        }
    }
}

#[test]
fn a_zero_volume_entry_delays_the_next_song_until_the_effect_is_edited() {
    let [song, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(2);
    for level in [0.0, 1.0] {
        let first = ZoneSound { entry_volume: level, ..zone_slot(singer(), 0, &effect, ZONE_LOOP) };
        stage.cue_zone_slots([first, zone_slot(singer(), 1, &song, FIRST_SONG)]);
        let playing = stage.pitches_after_a_frame();
        if level == 0.0 {
            assert!(playing.is_empty());
        } else {
            assert_eq!(playing, [FIRST_SONG, ZONE_LOOP]);
        }
    }
}

#[test]
fn a_muted_zone_effect_holds_back_only_the_later_slots_of_its_zone_until_sound_returns() {
    const NEXT_ZONE: ObjectId = ObjectId::from_index(8);
    let [_, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(8);
    stage.played().frame.audio.sound_volume = 0.0;
    stage.cue_zone_slots([
        zone_slot(singer(), 0, &song_named("harbor"), FIRST_SONG),
        zone_slot(singer(), 1, &effect, ZONE_LOOP),
        zone_slot(singer(), 2, &song_named("town"), SECOND_SONG),
        zone_slot(NEXT_ZONE, 0, &song_named("market"), EFFECT),
    ]);
    for _ in 0..2 {
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, EFFECT]);
    }
    stage.played().frame.audio.sound_volume = 0.25;
    for _ in 0..2 {
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, SECOND_SONG, ZONE_LOOP, EFFECT]);
    }
}

#[test]
fn a_zone_effect_refused_a_voice_holds_back_the_song_after_it_until_voices_are_free() {
    let [song, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(2);
    stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
    stage.cue_song(OTHER_HANDLE, None, FIRST_SONG);
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG; 2]);
    stage.cue_zone_slots([zone_slot(singer(), 0, &effect, ZONE_LOOP), zone_slot(singer(), 1, &song, SECOND_SONG)]);
    for _ in 0..2 {
        assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG; 2], "the zone song outranks both, but its turn never comes");
    }
    stage.played().frame.audio.commands.push(AudioCommand::Music(MusicCommand::StopAll { fade_out: 0.0 }, None, None));
    assert_eq!(stage.pitches_after_a_frame(), [SECOND_SONG, ZONE_LOOP]);
}

#[test]
fn a_zone_song_after_a_muted_effect_takes_a_live_script_song_only_once_sound_returns() {
    let [song, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(8);
    stage.played().frame.audio.sound_volume = 0.0;
    stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
    let Some(AudioCommand::Music(MusicCommand::Play { song: name, .. }, ..)) = stage.played().frame.audio.commands.last_mut() else { panic!("the song is cued") };
    *name = "town".to_owned();
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG]);
    let live = only_voice(&mut stage);
    stage.cue_zone_slots([zone_slot(singer(), 0, &effect, ZONE_LOOP), zone_slot(singer(), 1, &song, SECOND_SONG)]);
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG]);
    assert_eq!(stage.channel_volume(live), SONG_VOLUME, "the zone sets its own level too early");
    stage.played().frame.audio.sound_volume = 1.0;
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, ZONE_LOOP]);
    assert_eq!(stage.channel_volume(live), 1.0);
}

#[test]
fn a_zone_song_that_cannot_start_leaves_the_next_slot_its_turn() {
    let [song, effect] = zone_loop_names();
    let missing = ZoneSound { song: None, ..zone_slot(singer(), 0, &song, FIRST_SONG) };
    let muted = ZoneSound { entry_volume: 0.0, volume: 0.0, ..zone_slot(singer(), 0, &song, FIRST_SONG) };
    for (case, failed) in [("missing", missing), ("muted", muted)] {
        let mut stage = MusicStage::with_voice_limit(8);
        stage.cue_zone_slots([failed, zone_slot(singer(), 1, &effect, ZONE_LOOP)]);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP], "{case}");
    }

    let mut stage = MusicStage::with_voice_limit(1);
    stage.cue_song(SONG_HANDLE, None, EFFECT);
    assert_eq!(stage.pitches_after_a_frame(), [EFFECT]);
    let quiet = SONG_VOLUME / 2.0;
    let refused = ZoneSound { entry_volume: quiet, volume: quiet, ..zone_slot(singer(), 0, &song, FIRST_SONG) };
    stage.cue_zone_slots([refused, zone_slot(singer(), 1, &song_named("harbor"), SECOND_SONG)]);
    assert_eq!(stage.pitches_after_a_frame(), [SECOND_SONG], "the louder song still takes the voice");
}

#[test]
fn zone_edits_scale_effects_by_sound_volume_and_keep_song_levels_independent() {
    const ENTRY: f32 = 0.8;
    const EDITED: f32 = 0.6;
    const LOWERED: f32 = 0.25;
    let [song, effect] = zone_loop_names();
    for (name, setting, started, edited) in [(&effect, LOWERED, 0.2, 0.15), (&effect, 0.0, 0.2, 0.0), (&song, LOWERED, ENTRY, EDITED), (&song, 0.0, ENTRY, EDITED)] {
        let case = format!("{name:?} edited at {setting}");
        let slot = |volume| ZoneSound { entry_volume: volume, volume, fade_in: ZONE_FADE, ..zone_slot(singer(), 0, name, ZONE_LOOP) };
        let mut stage = MusicStage::with_voice_limit(1);
        stage.played().frame.audio.sound_volume = LOWERED;
        stage.cue_zone_slots([slot(ENTRY)]);
        stage.world.run_system_once(start_sounds).expect("the sound system runs");
        let voice = only_voice(&mut stage);
        stage.open_sink(voice);
        let assert_level = |stage: &MusicStage, expected| {
            let base = stage.world.get::<BaseVolume>(voice).expect("the zone loop has a base volume").0;
            for volume in [stage.channel_volume(voice), base] {
                assert!(close(volume, expected), "{case}: {volume}, not {expected}");
            }
        };
        assert_level(&stage, started);
        assert!(stage.faded_gains(voice, [ZONE_FADE])[0].is_some_and(|gain| close(gain, started)), "{case}: the loop fades in first");

        stage.played().frame.audio.sound_volume = setting;
        stage.cue_zone_slots([slot(EDITED)]);
        stage.world.run_system_once(start_sounds).expect("the sound system runs");
        assert_eq!(only_voice(&mut stage), voice, "{case}: the loop starts again");
        assert_level(&stage, edited);
        let gains = stage.faded_gains(voice, [0.0, ZONE_FADE / 2.0, ZONE_FADE / 2.0]);
        for (gain, expected) in gains.into_iter().zip([started, (started + edited) / 2.0, edited]) {
            assert!(gain.is_some_and(|gain| close(gain, expected)), "{case}: {gain:?}, not {expected}");
        }
    }
}

#[test]
fn a_new_zone_takes_over_an_effect_at_the_declared_entry_level() {
    let [_, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(1);
    stage.played().frame.audio.sound_volume = 0.25;
    let slot = |zone| ZoneSound { entry_volume: 0.6, ..zone_slot(zone, 0, &effect, ZONE_LOOP) };
    stage.cue_zone_slots([slot(singer())]);
    assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
    let voice = only_voice(&mut stage);
    assert_eq!(stage.channel_volume(voice), 0.15);
    stage.cue_zone_slots([slot(ObjectId::from_index(8))]);
    assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
    assert_eq!(only_voice(&mut stage), voice);
    assert_eq!(stage.channel_volume(voice), 0.6);
}

#[test]
fn effect_edits_above_one_stay_distinct_before_the_sound_setting_applies() {
    let [_, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(1);
    stage.played().frame.audio.sound_volume = 0.25;
    for (entry_volume, expected) in [(2.0, 0.5), (1.5, 0.375)] {
        stage.cue_zone_slots([ZoneSound { entry_volume, ..zone_slot(singer(), 0, &effect, ZONE_LOOP) }]);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        let voice = only_voice(&mut stage);
        assert_eq!(stage.channel_volume(voice), expected);
    }
}

#[test]
fn a_playing_zone_slot_outlives_an_earlier_effect_that_cannot_start() {
    let refused = ZoneSoundName::Sound(ObjectId::from_index(4));
    for active in zone_loop_names() {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.cue_zone_slots([zone_slot(singer(), 1, &active, ZONE_LOOP)]);
        assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
        let voice = only_voice(&mut stage);
        stage.cue_zone_slots([zone_slot(singer(), 0, &refused, EFFECT), zone_slot(singer(), 1, &active, ZONE_LOOP)]);
        for _ in 0..2 {
            assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP], "{active:?}");
            assert_eq!(only_voice(&mut stage), voice, "{active:?} starts again");
        }
    }
}

impl MusicStage {
    fn set_sound_pitch(&mut self, owner: ObjectId, pitch: u8) {
        self.played().natives.put_word(owner, p2_unreal::classes::Actor::SoundPitch, u32::from(pitch));
    }

    fn open_zone_voice(&mut self, slot: ZoneSound) -> Entity {
        let started = slot.pitch;
        self.cue_zone_slots([slot]);
        assert_eq!(self.pitches_after_a_frame(), [started]);
        let voice = only_voice(self);
        self.open_sink(voice);
        self.world.get_mut::<AudioSink>(voice).expect("the voice has a sink").set_speed(started);
        voice
    }

    #[track_caller]
    fn assert_speed(&mut self, voice: Entity, dilation: f32, expected: f32) {
        self.played().frame.time_dilation = dilation;
        self.pitches_after_a_frame();
        assert_eq!(only_voice(self), voice, "the loop starts again");
        let speed = self.world.get::<AudioSink>(voice).expect("the voice has a sink").speed();
        assert!(close(speed, expected), "time at {dilation}: speed {speed}, not {expected}");
    }

    #[track_caller]
    fn assert_zone_owners(&self, expected: &[ObjectId]) {
        let sources = self.world.resource::<SoundSources>();
        assert_eq!(sources.generation, self.world.resource::<Play>().generation);
        assert_eq!(sources.zone_owners, expected);
        assert!(sources.actors.is_empty(), "a zone owner needs no line to the listener");
    }
}

#[test]
fn a_playing_zone_effect_follows_its_owners_pitch_and_slow_time_without_a_restart() {
    let [_, effect] = zone_loop_names();
    let mut stage = MusicStage::with_voice_limit(1);
    let voice = stage.open_zone_voice(zone_slot(singer(), 0, &effect, ZONE_LOOP));
    for (pitch, dilation, expected) in [
        (64, 1.0, 1.0),
        (96, 1.0, 1.5),
        (96, 0.5, 0.75),
        (255, 1.0, 2.0),
        (255, 0.5, 255.0 / 128.0),
        (64, 0.25, 0.5),
        (16, 1.0, 0.5),
        (16, 4.0, 1.0),
    ] {
        stage.set_sound_pitch(singer(), pitch);
        stage.assert_speed(voice, dilation, expected);
    }
}

#[test]
fn a_zone_effect_shared_with_another_zone_follows_its_first_owner_until_it_has_faded_out() {
    let [_, effect] = zone_loop_names();
    let next_zone = ObjectId::from_index(8);
    let slot = |zone| ZoneSound { fade_out: ZONE_FADE, ..zone_slot(zone, 0, &effect, ZONE_LOOP) };
    let mut stage = MusicStage::with_voice_limit(1);
    stage.set_sound_pitch(singer(), 96);
    stage.set_sound_pitch(next_zone, 32);
    let voice = stage.open_zone_voice(slot(singer()));
    stage.assert_zone_owners(&[singer()]);
    stage.assert_speed(voice, 1.0, 1.5);

    stage.cue_zone_slots([slot(next_zone)]);
    stage.assert_speed(voice, 1.0, 1.5);
    stage.assert_zone_owners(&[singer()]);
    stage.world.resource_mut::<Play>().generation += 1;
    stage.mix(voice, 0.0);
    stage.assert_zone_owners(&[]);
    stage.world.resource_mut::<Play>().generation -= 1;
    stage.set_sound_pitch(next_zone, 48);
    stage.assert_speed(voice, 1.0, 1.5);
    stage.set_sound_pitch(singer(), 112);
    stage.assert_speed(voice, 1.0, 1.75);

    stage.leave_zones();
    stage.assert_speed(voice, 0.5, 0.875);
    stage.assert_zone_owners(&[singer()]);
    stage.set_sound_pitch(singer(), 80);
    stage.assert_speed(voice, 1.0, 1.25);
    let [gain] = stage.faded_gains(voice, [ZONE_FADE / 2.0]);
    assert!(gain.is_some_and(|gain| close(gain, 0.5)), "the fade is at {gain:?}, not half way");
    assert!(stage.pitches_after_a_frame().is_empty());
    stage.assert_zone_owners(&[singer()]);
    stage.pitches_after_a_frame();
    stage.assert_zone_owners(&[]);
}

#[test]
fn two_effects_of_one_zone_name_their_owner_once_and_ignore_it_once_it_is_gone() {
    let effects = [3, 4].map(|sound| ZoneSoundName::Sound(ObjectId::from_index(sound)));
    let mut stage = MusicStage::with_voice_limit(2);
    stage.set_sound_pitch(singer(), 96);
    stage.cue_zone_slots(effects.iter().enumerate().map(|(slot, effect)| zone_slot(singer(), slot, effect, ZONE_LOOP)));
    assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP; 2]);
    stage.assert_zone_owners(&[singer()]);
    let voices: Vec<_> = stage.world.query_filtered::<Entity, With<Channel>>().iter(&stage.world).collect();
    for &voice in &voices {
        stage.open_sink(voice);
    }
    stage.played().frame.time_dilation = 1.0;
    let owners = [singer()];
    for gone in [false, true] {
        stage.played().actors.get_mut(&singer()).expect("the owner is placed").gone = gone;
        for &voice in &voices {
            assert_eq!(stage.mix(voice, 0.0)[1], 1.5, "gone: {gone}");
        }
        stage.assert_zone_owners(if gone { &[] } else { &owners });
        stage.set_sound_pitch(singer(), 128);
    }
}

#[test]
fn zone_songs_and_effects_with_an_unread_owner_keep_their_starting_speed() {
    let [song, effect] = zone_loop_names();
    for (name, owner_pitch) in [(song, Some(96)), (effect, None)] {
        let mut stage = MusicStage::with_voice_limit(1);
        if let Some(pitch) = owner_pitch {
            stage.set_sound_pitch(singer(), pitch);
        }
        let voice = stage.open_zone_voice(zone_slot(singer(), 0, &name, ZONE_LOOP));
        stage.assert_speed(voice, 0.5, ZONE_LOOP);
    }
}

const OWNER_PITCH: f32 = 1.75;
const AMBIENT_PITCH: f32 = 0.875;

impl MusicStage {
    fn cue_ambient_loop(&mut self, pitch: f32, volume: f32) {
        self.cue_ambient(volume);
        let stage = self.played();
        let location = stage.actors[&singer()].location;
        let (_, ambient, _) = stage.frame.audio.ambients.last_mut().expect("the ambient is cued");
        (ambient.pitch, ambient.location) = (pitch, location);
    }

    fn start_pitched_voices(&mut self) -> [Entity; 4] {
        let [_, effect] = zone_loop_names();
        self.cue_effect(singer_effect());
        self.cue_song(SONG_HANDLE, Some(singer()), FIRST_SONG);
        self.cue_zone_slots([zone_slot(singer(), 0, &effect, ZONE_LOOP)]);
        self.cue_ambient_loop(AMBIENT_PITCH, 1.0);
        assert_eq!(self.pitches_after_a_frame().len(), 4);
        let book = self.world.resource::<SoundBook>();
        let zone_loop = book.zone_sounds[0].entity.expect("the zone loop plays");
        [book.voices[&(singer(), 1)], book.songs[&SONG_HANDLE].entity, zone_loop, book.ambients[&singer()].entity]
    }

    fn launch_speeds(&self, voices: [Entity; 4]) -> [f32; 4] {
        voices.map(|voice| self.world.get::<PlaybackSettings>(voice).expect("the voice has settings").speed)
    }

    fn mixed_speeds(&mut self, voices: [Entity; 4]) -> [f32; 4] {
        self.mix(voices[0], 0.0);
        voices.map(|voice| self.world.get::<AudioSink>(voice).expect("the voice still plays").speed())
    }
}

#[test]
fn script_effects_start_at_normal_speed_while_pitch_is_off() {
    for (kind, effect) in [
        ("placed", singer_effect()),
        ("centred", PlayedSound { attenuate: false, ..singer_effect() }),
        ("unplaced", PlayedSound { location: None, ..singer_effect() }),
        ("flashbang", PlayedSound { flashbang: Some(1.0), ..singer_effect() }),
    ] {
        let mut stage = MusicStage::with_voice_limit(1);
        stage.played().frame.audio.disable_pitch = true;
        stage.cue_effect(effect);
        assert_eq!(stage.pitches_after_a_frame(), [1.0], "{kind}");
    }
    let mut stage = MusicStage::with_voice_limit(1);
    stage.played().frame.audio.disable_pitch = true;
    stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
    assert_eq!(stage.pitches_after_a_frame(), [1.0], "background song");
}

#[test]
fn voices_hold_their_speed_while_pitch_is_off_and_only_live_pitch_updates_resume() {
    const MOVED: f32 = 50.0;
    const QUIETER: f32 = 0.5;
    const NEXT_AMBIENT_PITCH: f32 = 0.625;
    for (off_at_launch, launched, held) in [
        (true, [1.0; 4], [1.0; 4]),
        (false, [EFFECT, FIRST_SONG, ZONE_LOOP, AMBIENT_PITCH], [EFFECT, OWNER_PITCH, OWNER_PITCH, AMBIENT_PITCH]),
    ] {
        let mut stage = MusicStage::with_voice_limit(8);
        stage.set_sound_pitch(singer(), 112);
        let frame = &mut stage.played().frame;
        (frame.time_dilation, frame.audio.disable_pitch) = (1.0, off_at_launch);
        let voices = stage.start_pitched_voices();
        assert_eq!(stage.launch_speeds(voices), launched, "off at launch: {off_at_launch}");
        for (voice, speed) in voices.into_iter().zip(launched) {
            stage.open_sink(voice);
            stage.world.get_mut::<AudioSink>(voice).expect("the voice has a sink").set_speed(speed);
        }
        assert_eq!(stage.mixed_speeds(voices), held, "off at launch: {off_at_launch}");

        stage.set_sound_pitch(singer(), 64);
        let played = stage.played();
        played.frame.time_dilation = 0.5;
        played.actors.get_mut(&singer()).expect("the owner is placed").location.x += MOVED;
        let [effect, song, _, ambient] = voices;
        for (off, speeds) in [(true, held), (false, [held[0], 0.5, 0.5, NEXT_AMBIENT_PITCH])] {
            let case = format!("off at launch: {off_at_launch}, off now: {off}");
            stage.played().frame.audio.disable_pitch = off;
            stage.cue_ambient_loop(NEXT_AMBIENT_PITCH, QUIETER);
            assert_eq!(stage.pitches_after_a_frame().len(), voices.len(), "{case}");
            assert_eq!(stage.mixed_speeds(voices), speeds, "{case}");
            let volume = stage.world.get::<AudioSink>(ambient).expect("the ambient plays").volume().to_linear();
            assert!(close(volume, QUIETER), "{case}: ambient volume {volume}");
            let moved = stage.played().scene_position(p2_math::Vector::from(SINGER_AT) + p2_math::Vector::new(MOVED, 0.0, 0.0));
            for voice in [effect, song, ambient] {
                assert_eq!(stage.world.get::<HeardSound>(voice).expect("the voice has a place").position, moved, "{case}");
            }
        }
    }
}

#[test]
fn enabling_pitch_reaches_an_unchanged_ambient_loop() {
    let mut stage = MusicStage::with_voice_limit(1);
    stage.played().frame.audio.disable_pitch = true;
    stage.cue_ambient_loop(AMBIENT_PITCH, 1.0);
    assert_eq!(stage.pitches_after_a_frame(), [1.0]);
    let voice = only_voice(&mut stage);
    stage.open_sink(voice);
    for (disabled, speed) in [(true, 1.0), (false, AMBIENT_PITCH)] {
        stage.played().frame.audio.disable_pitch = disabled;
        stage.cue_ambient_loop(AMBIENT_PITCH, 1.0);
        stage.assert_speed(voice, 1.0, speed);
    }
}

#[test]
fn doppler_still_shifts_a_moving_effect_while_pitch_is_off() {
    let mut stage = MusicStage::with_voice_limit(1);
    stage.played().frame.audio.disable_pitch = true;
    let effect = stage.start_effect(PlayedSound { pitch: EFFECT, ..singer_effect() });
    stage.open_sink(effect);
    stage.approach_listener();
    for off in [true, false, true] {
        stage.played().frame.audio.disable_pitch = off;
        let [_, speed] = stage.mix(effect, 0.0);
        assert!(close(speed, APPROACH_PITCH), "pitch off: {off}, speed {speed}");
    }
}
