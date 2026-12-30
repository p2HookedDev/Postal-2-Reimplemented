use super::*;

const SCRIPT_SONG: &str = "TownNight";
const PART_OF_IT: &str = "town";
const MORE_THAN_IT: &str = "townnight2";
const ENTRY_VOLUME: f32 = 0.4;
const STREET: ObjectId = ObjectId::from_index(5);
const CELLAR: ObjectId = ObjectId::from_index(6);

fn zone_song(zone: ObjectId, name: &str, volume: f32) -> ZoneSound {
    ZoneSound { key: (zone, 0), name: ZoneSoundName::Song(name.to_owned()), sound: None, song: Some(silent_song()), entry_volume: volume, volume, pitch: 1.0, fade_in: ZONE_FADE, fade_out: ZONE_FADE }
}

#[track_caller]
fn only(voices: &[Entity]) -> Entity {
    let &[voice] = voices else { panic!("one voice, not {voices:?}") };
    voice
}

#[track_caller]
fn assert_gains(stage: &mut MusicStage, song: Entity, steps: &[(f32, f32)]) {
    for &(seconds, expected) in steps {
        let [gain] = stage.faded_gains(song, [seconds]);
        assert!(gain.is_some_and(|gain| close(gain, expected)), "{seconds} s on: {gain:?}, not {expected}, in {steps:?}");
    }
}

impl MusicStage {
    fn cue_script_song(&mut self, actor: Option<ObjectId>) {
        let play = MusicCommand::Play {
            handle: SONG_HANDLE, song: SCRIPT_SONG.to_owned(), actor, fade_in: 0.0, volume: SONG_VOLUME,
            radius: if actor.is_some() { SONG_RADIUS } else { 0.0 }, pitch: 1.0,
            legacy: true, in_scene: false, allow_pause: true,
        };
        let song = self.song.clone();
        self.played().frame.audio.commands.push(AudioCommand::Music(play, actor.map(|_| SINGER_AT.into()), Some(song)));
    }

    fn cue_stop(&mut self, stop: MusicCommand) {
        self.played().frame.audio.commands.push(AudioCommand::Music(stop, None, None));
    }

    fn voices_after_start(&mut self) -> Vec<Entity> {
        self.world.run_system_once(start_sounds).expect("the sound system runs");
        self.world.query_filtered::<Entity, With<Channel>>().iter(&self.world).collect()
    }

    fn voices_in_zone(&mut self, entries: impl IntoIterator<Item = ZoneSound>) -> Vec<Entity> {
        self.played().frame.audio.zone_sounds = Some(entries.into_iter().collect());
        self.voices_after_start()
    }

    fn with_script_song(actor: Option<ObjectId>) -> (Self, Entity) {
        let mut stage = Self::with_vm_answer(None);
        stage.look_from_distance(400.0);
        stage.cue_script_song(actor);
        let song = only(&stage.voices_after_start());
        stage.open_at_start_volume(song);
        (stage, song)
    }

    fn open_at_start_volume(&mut self, voice: Entity) {
        self.open_sink(voice);
        let started = self.started_volume(voice);
        self.world.get_mut::<AudioSink>(voice).expect("the voice has a sink").set_volume(Volume::Linear(started));
    }

    fn mixed_and_faded(&mut self, voice: Entity, distance: f32, seconds: f32) -> f32 {
        self.look_from_distance(distance);
        self.mix(voice, seconds);
        self.world.run_system_once(fade_sounds).expect("the fade system runs");
        self.world.get::<AudioSink>(voice).expect("the voice has a sink").volume().to_linear()
    }
}

#[test]
fn a_zone_takes_over_the_script_song_whose_name_holds_its_own() {
    let (mut stage, song) = MusicStage::with_script_song(None);
    assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME))), [song]);
    assert_eq!(stage.faded_gains(song, [ZONE_FADE]), [Some(ENTRY_VOLUME)]);

    let mut stage = MusicStage::with_vm_answer(None);
    let mut entry = zone_song(STREET, PART_OF_IT, ENTRY_VOLUME);
    entry.song = None;
    assert!(stage.voices_in_zone(Some(entry)).is_empty());
    let mut entry = zone_song(CELLAR, PART_OF_IT, ENTRY_VOLUME);
    entry.song = None;
    stage.cue_script_song(None);
    let voices = stage.voices_in_zone(Some(entry));
    assert_eq!(voices.len(), 1);
    assert_eq!(stage.world.resource::<SoundBook>().zone_sounds[0].entity, Some(voices[0]));
}

#[test]
fn a_zone_does_not_take_a_script_song_whose_name_is_only_part_of_its_own() {
    let (mut stage, song) = MusicStage::with_script_song(None);
    let voices = stage.voices_in_zone(Some(zone_song(STREET, MORE_THAN_IT, ENTRY_VOLUME)));
    assert!(voices.len() == 2 && voices.contains(&song), "{song} plays beside the zone's own: {voices:?}");
    stage.cue_stop(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 });
    let left = stage.voices_after_start();
    assert!(left.len() == 1 && !left.contains(&song), "the handle stops only {song}: {left:?}");
}

#[test]
fn a_script_stop_ends_a_shared_song_until_another_zone_entry_asks_for_it() {
    for fade_out in [0.0, ZONE_FADE] {
        for stop in [MusicCommand::Stop { handle: SONG_HANDLE, fade_out }, MusicCommand::StopAll { fade_out }] {
            let case = format!("{stop:?}");
            let (mut stage, song) = MusicStage::with_script_song(None);
            stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME)));
            stage.cue_stop(stop);
            stage.voices_after_start();
            assert!(stage.world.resource::<SoundBook>().zone_sounds.iter().all(|playing| playing.entity.is_none()), "{case}: the zone still holds a voice");

            stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, 1.0)));
            assert_eq!(stage.faded_gains(song, [ZONE_FADE]), [None], "{case}: a volume change keeps the song");
            assert!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME))).is_empty(), "{case}: the same entry restarts it");
            let restarted = stage.voices_in_zone(Some(zone_song(CELLAR, PART_OF_IT, ENTRY_VOLUME)));
            assert!(restarted.len() == 1 && restarted != [song], "{case}: {restarted:?} in the next zone");
        }
    }
}

#[test]
fn leaving_the_zone_fades_out_the_script_song_it_took_and_forgets_its_handle() {
    let (mut stage, song) = MusicStage::with_script_song(None);
    stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, SONG_VOLUME)));
    assert!(stage.voices_in_zone(None).contains(&song), "the song fades before it stops");
    let [halfway, done] = stage.faded_gains(song, [ZONE_FADE / 2.0; 2]);
    assert!(halfway.is_some() && done.is_none(), "{halfway:?} halfway, {done:?} after the fade");
    stage.voices_after_start();
    assert!(!stage.world.resource::<SoundBook>().songs.contains_key(&SONG_HANDLE), "the handle outlives its song");
    stage.cue_stop(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: ZONE_FADE });
    assert!(stage.voices_after_start().is_empty());
}

#[test]
fn an_instant_exit_and_an_audio_restart_both_release_the_shared_handle() {
    for restart in [true, false] {
        let (mut stage, song) = MusicStage::with_script_song(None);
        let mut entry = zone_song(STREET, PART_OF_IT, ENTRY_VOLUME);
        entry.fade_out = 0.0;
        assert_eq!(stage.voices_in_zone(Some(entry)), [song]);
        if restart {
            stage.played().frame.audio.sound_stop = Some(p2_unreal::SoundStop::All);
            assert!(stage.voices_after_start().is_empty());
        } else {
            assert!(stage.voices_in_zone(None).is_empty());
        }
        let book = stage.world.resource::<SoundBook>();
        assert!(book.songs.is_empty());
        assert!(book.zone_sounds.iter().all(|zone| zone.entity.is_none()));
        stage.cue_stop(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: ZONE_FADE });
        assert!(stage.voices_after_start().is_empty());
    }
}

#[test]
fn a_new_zone_takes_back_the_song_still_fading_out_of_the_last_one() {
    for volume in [SONG_VOLUME, ENTRY_VOLUME] {
        let (mut stage, song) = MusicStage::with_script_song(None);
        stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, SONG_VOLUME)));
        stage.voices_in_zone(None);
        assert!(stage.faded_gains(song, [ZONE_FADE / 2.0])[0].is_some());
        assert_eq!(stage.voices_in_zone(Some(zone_song(CELLAR, PART_OF_IT, volume))), [song], "volume {volume}");
        let [old_deadline, settled] = stage.faded_gains(song, [ZONE_FADE / 2.0; 2]);
        assert!(old_deadline.is_some(), "volume {volume}: the old fade still stops the song");
        assert!(settled.is_some_and(|gain| close(gain, volume)), "volume {volume}: settled at {settled:?}");
        assert_eq!(stage.voices_after_start(), [song]);
        stage.cue_stop(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 });
        assert!(stage.voices_after_start().is_empty(), "volume {volume}: the handle no longer stops the song");
    }
}

#[test]
fn a_quieter_zone_ramps_the_song_down_on_its_own_scale_then_uses_the_live_volume() {
    for setting in [None, Some(0.25)] {
        let (mut stage, song) = MusicStage::with_script_song(None);
        assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME))), [song]);
        assert_gains(&mut stage, song, &[(0.0, 1.0), (1.0, 0.8)]);
        if let Some(volume) = setting {
            stage.set_music_volume(volume);
        }
        let settled = setting.unwrap_or(ENTRY_VOLUME);
        assert_gains(&mut stage, song, &[(0.0, 0.8), (0.5, 0.6), (0.5, settled), (0.0, settled), (1.0, settled)]);
        assert_eq!(stage.voices_after_start(), [song]);
    }
}

#[test]
fn a_louder_zone_starts_its_fade_at_the_old_volume_and_scales_the_live_one() {
    for setting in [None, Some(0.25)] {
        let (mut stage, song) = MusicStage::with_script_song(None);
        stage.set_music_volume(ENTRY_VOLUME);
        assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, SONG_VOLUME))), [song]);
        assert_gains(&mut stage, song, &[(0.0, SONG_VOLUME * 0.4), (0.5, SONG_VOLUME * 0.65)]);
        if let Some(volume) = setting {
            stage.set_music_volume(volume);
        }
        let live = setting.unwrap_or(SONG_VOLUME);
        assert_gains(&mut stage, song, &[(0.0, live * 0.65), (0.5, live * 0.9), (0.5, live), (1.0, live)]);
        assert_eq!(stage.voices_after_start(), [song]);
    }
}

#[test]
fn a_placed_song_uses_the_zone_ramp_before_rolloff_then_resumes_its_stream_fade() {
    let (mut stage, song) = MusicStage::with_script_song(Some(singer()));
    assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME))), [song]);
    let halfway = stage.mixed_and_faded(song, 400.0, 1.0);
    assert!(close(halfway, 0.8 * 0.5), "halfway {halfway}");
    stage.set_music_volume(0.25);
    let late = stage.mixed_and_faded(song, 400.0, 0.5);
    assert!(close(late, 0.6 * 0.5), "late {late}");
    let settled = stage.mixed_and_faded(song, 400.0, 0.5);
    assert!(close(settled, 0.25 * (1.0 - 200.0 / 19_800.0) * 0.5), "settled {settled}");
}

#[test]
fn leaving_one_of_two_overlapping_entries_does_not_retarget_the_other() {
    let (mut stage, song) = MusicStage::with_script_song(None);
    let outside = || zone_song(STREET, PART_OF_IT, ENTRY_VOLUME);
    let inside = zone_song(CELLAR, PART_OF_IT, 0.5);
    assert_eq!(stage.voices_in_zone([outside(), inside]), [song]);
    assert_gains(&mut stage, song, &[(ZONE_FADE, 0.5)]);
    stage.set_music_volume(0.25);
    assert_eq!(stage.voices_in_zone(Some(outside())), [song]);
    assert_gains(&mut stage, song, &[(0.0, 0.25), (ZONE_FADE, 0.25)]);
}

#[test]
fn a_zero_entry_uses_the_music_setting_only_when_it_starts_a_voice() {
    let entry = || ZoneSound { volume: 0.6, ..zone_song(STREET, PART_OF_IT, 0.0) };
    let mut fresh = MusicStage::with_vm_answer(None);
    let voice = only(&fresh.voices_in_zone(Some(entry())));
    fresh.open_at_start_volume(voice);
    assert_gains(&mut fresh, voice, &[(ZONE_FADE, 0.6)]);
    assert_eq!(fresh.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, 0.8))), [voice]);
    assert_gains(&mut fresh, voice, &[(ZONE_FADE, 0.8)]);
    assert_eq!(fresh.voices_in_zone(Some(entry())), [voice]);
    assert_gains(&mut fresh, voice, &[(ZONE_FADE, 0.0)]);

    let (mut stage, song) = MusicStage::with_script_song(None);
    assert_eq!(stage.voices_in_zone(Some(entry())), [song]);
    assert_gains(&mut stage, song, &[(ZONE_FADE, 0.0), (1.0, 0.0)]);
}

#[test]
fn a_new_zone_at_the_same_volume_cancels_the_exit_fade_at_once() {
    let (mut stage, song) = MusicStage::with_script_song(None);
    stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, SONG_VOLUME)));
    assert_eq!(stage.voices_in_zone(None), [song]);
    let [leaving] = stage.faded_gains(song, [ZONE_FADE * 0.75]);
    assert!(leaving.is_some_and(|gain| gain < SONG_VOLUME), "the song fades out first: {leaving:?}");
    assert_eq!(stage.voices_in_zone(Some(zone_song(CELLAR, PART_OF_IT, SONG_VOLUME))), [song]);
    assert_gains(&mut stage, song, &[(0.0, SONG_VOLUME), (ZONE_FADE, SONG_VOLUME)]);
    assert_eq!(stage.voices_after_start(), [song]);
}

#[test]
fn a_scene_stop_ends_a_shared_song_only_if_the_scene_started_it() {
    for of_the_scene in [true, false] {
        let mut stage = MusicStage::with_vm_answer(None);
        stage.look_from_distance(400.0);
        stage.cue_script_song(Some(singer()));
        let Some(AudioCommand::Music(MusicCommand::Play { in_scene, .. }, ..)) = stage.played().frame.audio.commands.last_mut() else { panic!("the song is cued") };
        *in_scene = of_the_scene;
        let song = only(&stage.voices_after_start());
        assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME))), [song]);

        stage.played().frame.audio.sound_stop = Some(p2_unreal::SoundStop::Scene);
        let left: &[Entity] = if of_the_scene { &[] } else { &[song] };
        assert_eq!(stage.voices_after_start(), left, "of the scene: {of_the_scene}");
        assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, 1.0))), left, "of the scene: {of_the_scene}, after a volume change");
    }
}

#[test]
fn a_stopped_zone_entry_stays_silent_after_another_entry_plays_the_song_and_leaves() {
    for zones in [[STREET, CELLAR], [CELLAR, STREET]] {
        let (mut stage, _) = MusicStage::with_script_song(None);
        stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME)));
        stage.cue_stop(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 });
        assert!(stage.voices_after_start().is_empty(), "{zones:?}: the stop leaves a voice");

        let second = only(&stage.voices_in_zone(zones.map(|zone| zone_song(zone, PART_OF_IT, ENTRY_VOLUME))));
        stage.open_at_start_volume(second);
        assert_eq!(stage.voices_in_zone(zones.map(|zone| zone_song(zone, PART_OF_IT, 1.0))), [second], "{zones:?}");
        stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, 1.0)));
        assert_eq!(stage.faded_gains(second, [ZONE_FADE]), [None], "{zones:?}: the stopped entry keeps the second song");
        assert!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME))).is_empty(), "{zones:?}: the stopped entry plays again");
    }
}

#[test]
fn a_placed_script_song_a_zone_takes_keeps_its_actor_and_distance_loss() {
    let (mut stage, song) = MusicStage::with_script_song(Some(singer()));
    assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME))), [song]);
    let heard = stage.world.get::<HeardSound>(song).expect("the song stays placed");
    assert_eq!((heard.actor, heard.place), (Some(singer()), SoundPlace::FollowsActor));
    stage.mixed_and_faded(song, 400.0, ZONE_FADE);
    for (distance, loss) in [(400.0, (1.0 - 200.0 / 19_800.0) * 0.5), (2000.0, (1.0 - 1800.0 / 19_800.0) * 0.1)] {
        let gain = stage.mixed_and_faded(song, distance, 0.0);
        assert!(close(gain, ENTRY_VOLUME * loss), "distance {distance}: {gain}, not {}", ENTRY_VOLUME * loss);
    }
}

const HARBOR: &str = "harbor";
const MARKET: &str = "market";
const AUDIBLE: f32 = 0.6;

fn muted_stage() -> MusicStage {
    let mut stage = MusicStage::with_vm_answer(None);
    stage.set_music_volume(0.0);
    stage
}

fn voices_after_unmuting(stage: &mut MusicStage) -> Vec<Entity> {
    stage.set_music_volume(AUDIBLE);
    stage.voices_after_start()
}

#[test]
fn the_last_zone_song_asked_for_while_muted_starts_once_when_music_is_turned_up() {
    let mut stage = muted_stage();
    assert!(stage.voices_in_zone([zone_song(STREET, HARBOR, 0.0), zone_song(CELLAR, MARKET, 0.0)]).is_empty(), "a silent entry takes a channel");
    assert!(stage.voices_in_zone(None).is_empty());

    let song = only(&voices_after_unmuting(&mut stage));
    assert_eq!(stage.started_volume(song), AUDIBLE);
    let parts = stage.world.entity(song);
    assert!(parts.contains::<Pausable>() && !parts.contains::<Fade>());
    for volume in [0.0, AUDIBLE] {
        stage.set_music_volume(volume);
        assert_eq!(stage.voices_after_start(), [song], "music at {volume}");
    }
    assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, MARKET, AUDIBLE))), [song], "the last entry is the one that plays");

    stage.cue_stop(MusicCommand::StopAll { fade_out: 0.0 });
    assert!(stage.voices_after_start().is_empty());
    stage.set_music_volume(0.0);
    assert!(voices_after_unmuting(&mut stage).is_empty(), "the stopped song comes back");
}

#[test]
fn an_audible_or_missing_zone_song_replaces_the_one_waiting_for_music() {
    for (volume, file, playing) in [(AUDIBLE, Some(silent_song()), 1), (AUDIBLE, None, 0), (0.0, None, 0)] {
        let case = format!("volume {volume}, {playing} playing");
        let mut stage = muted_stage();
        stage.voices_in_zone(Some(zone_song(STREET, HARBOR, 0.0)));
        let voices = stage.voices_in_zone(Some(ZoneSound { song: file, ..zone_song(CELLAR, MARKET, volume) }));
        assert_eq!(voices.len(), playing, "{case}");
        assert_eq!(voices_after_unmuting(&mut stage), voices, "{case}: the replaced song starts");
    }
}

#[test]
fn a_silent_zone_that_takes_a_live_song_leaves_the_waiting_one_alone() {
    for exit_fades in [0, 1] {
        let (mut stage, song) = MusicStage::with_script_song(None);
        stage.set_music_volume(0.0);
        for _ in 0..exit_fades {
            assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, SONG_VOLUME))), [song]);
            assert_eq!(stage.voices_in_zone(None), [song]);
        }
        assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, HARBOR, 0.0))), [song]);
        assert_eq!(stage.voices_in_zone(Some(zone_song(CELLAR, PART_OF_IT, 0.0))), [song], "{exit_fades} exit fades");

        let voices = voices_after_unmuting(&mut stage);
        assert!(voices.len() == 2 && voices.contains(&song), "{exit_fades} exit fades: {voices:?}");
        let harbor = stage.voices_in_zone(Some(zone_song(STREET, HARBOR, AUDIBLE)));
        assert_eq!(harbor.len(), 2, "{exit_fades} exit fades: the waiting song was not {HARBOR}");
    }
}

#[test]
fn an_entry_without_a_file_can_take_a_matching_song_that_starts_later() {
    let mut stage = MusicStage::with_vm_answer(None);
    let entry = ZoneSound { song: None, ..zone_song(STREET, PART_OF_IT, ENTRY_VOLUME) };
    assert!(stage.voices_in_zone(Some(entry)).is_empty());
    stage.cue_script_song(None);
    let song = only(&stage.voices_after_start());
    stage.open_at_start_volume(song);
    assert_gains(&mut stage, song, &[(ZONE_FADE, ENTRY_VOLUME)]);
    stage.voices_in_zone(None);
    assert_eq!(stage.faded_gains(song, [ZONE_FADE]), [None]);
}

#[test]
fn an_audio_restart_forgets_the_zone_song_waiting_for_music() {
    let mut stage = muted_stage();
    stage.voices_in_zone(Some(zone_song(STREET, HARBOR, 0.0)));
    stage.voices_in_zone(None);
    stage.played().frame.audio.sound_stop = Some(p2_unreal::SoundStop::All);
    assert!(stage.voices_after_start().is_empty());
    assert!(voices_after_unmuting(&mut stage).is_empty());
}

#[test]
fn a_room_can_request_its_song_again_after_an_audio_restart() {
    let mut stage = muted_stage();
    stage.voices_in_zone(Some(zone_song(STREET, HARBOR, 0.0)));
    stage.played().frame.audio.sound_stop = Some(p2_unreal::SoundStop::All);
    assert!(stage.voices_after_start().is_empty());
    assert!(stage.voices_in_zone(None).is_empty());
    let voice = only(&voices_after_unmuting(&mut stage));
    assert_eq!(stage.started_volume(voice), AUDIBLE);
}

#[test]
fn the_latest_request_wins_when_the_script_and_zone_both_wait_for_music() {
    for expected in [MARKET, HARBOR] {
        let mut stage = muted_stage();
        let defer = MusicCommand::Defer { song: Some(MARKET.to_owned()) };
        let request = AudioCommand::Music(defer, None, None);
        if expected == MARKET {
            stage.voices_in_zone(Some(zone_song(STREET, HARBOR, 0.0)));
            stage.played().frame.audio.commands.push(request);
            stage.voices_in_zone(None);
        } else {
            stage.played().frame.audio.commands.push(request);
            stage.voices_in_zone(Some(zone_song(STREET, HARBOR, 0.0)));
            stage.voices_in_zone(None);
        }
        stage.cue_stop(MusicCommand::StopAll { fade_out: 0.0 });
        stage.played().frame.audio.sound_stop = Some(p2_unreal::SoundStop::Scene);
        let change = MusicCommand::SetVolume { volume: AUDIBLE };
        let prepared = (expected == MARKET).then(silent_song);
        stage.played().frame.audio.commands.push(AudioCommand::Music(change, None, prepared));
        let voice = only(&stage.voices_after_start());
        assert_eq!(stage.voices_in_zone(Some(zone_song(CELLAR, expected, AUDIBLE))), [voice], "{expected}");
    }
}

#[test]
fn an_empty_or_audible_script_request_cancels_the_waiting_zone_song() {
    for song in [None, Some(SCRIPT_SONG)] {
        let mut stage = muted_stage();
        stage.voices_in_zone(Some(zone_song(STREET, HARBOR, 0.0)));
        if song.is_some() {
            stage.cue_script_song(None);
        } else {
            let cancel = MusicCommand::Defer { song: None };
            stage.played().frame.audio.commands.push(AudioCommand::Music(cancel, None, None));
        }
        let voices = stage.voices_in_zone(None);
        assert_eq!(voices.len(), usize::from(song.is_some()));
        assert_eq!(voices_after_unmuting(&mut stage), voices);
    }
}

#[test]
fn unmuting_inside_the_zone_lets_the_entry_take_the_new_song_once() {
    let mut stage = muted_stage();
    stage.voices_in_zone(Some(zone_song(STREET, HARBOR, 0.0)));
    let song = only(&voices_after_unmuting(&mut stage));
    stage.open_at_start_volume(song);
    assert_gains(&mut stage, song, &[(1.0, AUDIBLE), (1.0, 0.0)]);
    stage.set_music_volume(ENTRY_VOLUME);
    assert_gains(&mut stage, song, &[(ZONE_FADE, ENTRY_VOLUME)]);
}

fn script_stops(fade_out: f32) -> [MusicCommand; 2] {
    [MusicCommand::Stop { handle: SONG_HANDLE, fade_out }, MusicCommand::StopAll { fade_out }]
}

fn settled_zone_song() -> (MusicStage, Entity) {
    let mut stage = MusicStage::with_vm_answer(None);
    let song = only(&stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, SONG_VOLUME))));
    stage.open_at_start_volume(song);
    assert_gains(&mut stage, song, &[(ZONE_FADE, SONG_VOLUME)]);
    (stage, song)
}

#[track_caller]
fn assert_kept_until_left(stage: &mut MusicStage, song: Entity, zones: &[ObjectId], case: &str) {
    let entries = zones.iter().map(|&zone| zone_song(zone, PART_OF_IT, SONG_VOLUME));
    assert_eq!(stage.voices_in_zone(entries), [song], "{case}: the new zone takes the fading song");
    assert_gains(stage, song, &[(0.0, SONG_VOLUME), (ZONE_FADE, SONG_VOLUME)]);
    assert_eq!(stage.voices_after_start(), [song], "{case}: past the old deadline");

    assert_eq!(stage.voices_in_zone(None), [song], "{case}: the exit fades");
    assert_eq!(stage.faded_gains(song, [ZONE_FADE]), [None], "{case}: the song outlives its exit fade");
    assert!(stage.voices_after_start().is_empty(), "{case}");
    assert!(stage.world.resource::<SoundBook>().songs.is_empty(), "{case}: the handle outlives its song");
}

#[test]
fn an_instant_stop_ends_a_script_song_already_fading_out() {
    for first in script_stops(ZONE_FADE) {
        for second in script_stops(0.0) {
            let case = format!("{first:?}, then {second:?}");
            let (mut stage, song) = MusicStage::with_script_song(None);
            stage.cue_stop(first.clone());
            assert_eq!(stage.voices_after_start(), [song], "{case}");
            assert_gains(&mut stage, song, &[(ZONE_FADE / 2.0, SONG_VOLUME / 2.0)]);
            stage.cue_stop(second);
            assert!(stage.voices_after_start().is_empty(), "{case}: the song plays on");
            assert!(stage.world.resource::<SoundBook>().songs.is_empty(), "{case}: the handle outlives its song");
        }
    }
}

#[test]
fn an_instant_stop_ends_a_zone_song_already_fading_out() {
    let (mut stage, song) = settled_zone_song();
    stage.cue_stop(MusicCommand::StopAll { fade_out: ZONE_FADE });
    assert_eq!(stage.voices_after_start(), [song]);
    assert_gains(&mut stage, song, &[(ZONE_FADE / 2.0, SONG_VOLUME / 2.0)]);
    stage.cue_stop(MusicCommand::StopAll { fade_out: 0.0 });
    assert!(stage.voices_after_start().is_empty(), "the song plays on");
    assert!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, SONG_VOLUME))).is_empty(), "the same entry restarts it");
}

#[test]
fn a_new_zone_takes_the_script_song_a_stop_is_fading_out() {
    for stop in script_stops(ZONE_FADE) {
        let case = format!("{stop:?}");
        let (mut stage, song) = MusicStage::with_script_song(None);
        stage.cue_stop(stop);
        assert_eq!(stage.voices_after_start(), [song], "{case}");
        assert_gains(&mut stage, song, &[(ZONE_FADE / 2.0, SONG_VOLUME / 2.0)]);
        assert_kept_until_left(&mut stage, song, &[CELLAR], &case);
    }
}

#[test]
fn a_new_zone_takes_the_zone_song_a_stop_is_fading_out() {
    for zones in [&[CELLAR][..], &[STREET, CELLAR], &[CELLAR, STREET]] {
        let (mut stage, song) = settled_zone_song();
        stage.cue_stop(MusicCommand::StopAll { fade_out: ZONE_FADE });
        assert_eq!(stage.voices_after_start(), [song], "{zones:?}");
        assert_gains(&mut stage, song, &[(ZONE_FADE / 2.0, SONG_VOLUME / 2.0)]);
        assert_kept_until_left(&mut stage, song, zones, &format!("{zones:?}"));
    }
}

#[test]
fn a_stopped_zone_song_stays_silent_until_its_zone_is_left_and_entered_again() {
    let (mut stage, song) = settled_zone_song();
    stage.cue_stop(MusicCommand::StopAll { fade_out: ZONE_FADE });
    assert_eq!(stage.voices_after_start(), [song]);
    assert_gains(&mut stage, song, &[(ZONE_FADE / 2.0, SONG_VOLUME / 2.0)]);
    assert_eq!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, ENTRY_VOLUME))), [song]);
    assert_eq!(stage.faded_gains(song, [ZONE_FADE / 2.0]), [None], "an edit of the stopped entry keeps the song");
    assert!(stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, SONG_VOLUME))).is_empty(), "the same entry restarts it");

    assert!(stage.voices_in_zone(None).is_empty());
    let again = only(&stage.voices_in_zone(Some(zone_song(STREET, PART_OF_IT, SONG_VOLUME))));
    assert_ne!(again, song);
}

#[test]
fn repeating_a_music_stop_starts_a_new_fade_at_the_live_level() {
    let (mut stage, song) = MusicStage::with_script_song(None);
    stage.cue_stop(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: ZONE_FADE });
    assert_eq!(stage.voices_after_start(), [song]);
    assert_gains(&mut stage, song, &[(ZONE_FADE * 0.75, SONG_VOLUME * 0.25)]);
    stage.cue_stop(MusicCommand::StopAll { fade_out: ZONE_FADE });
    assert_eq!(stage.voices_after_start(), [song]);
    assert_gains(&mut stage, song, &[(ZONE_FADE * 0.5, SONG_VOLUME * 0.5)]);
    assert_eq!(stage.faded_gains(song, [ZONE_FADE * 0.5]), [None]);
}

#[test]
fn a_finished_script_fade_releases_the_handle() {
    for stop in script_stops(ZONE_FADE) {
        let case = format!("{stop:?}");
        let (mut stage, song) = MusicStage::with_script_song(None);
        stage.cue_stop(stop);
        assert_eq!(stage.voices_after_start(), [song], "{case}");
        assert_eq!(stage.faded_gains(song, [ZONE_FADE]), [None], "{case}");
        assert!(stage.world.resource::<SoundBook>().songs.is_empty(), "{case}: the handle outlives its song");

        let next = only(&stage.voices_in_zone(Some(zone_song(CELLAR, PART_OF_IT, SONG_VOLUME))));
        assert_ne!(next, song, "{case}");
        stage.cue_stop(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 });
        assert_eq!(stage.voices_after_start(), [next], "{case}: the old handle stops the zone's song");
    }
}
