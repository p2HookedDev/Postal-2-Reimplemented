use super::*;

const SCRIPT_SONG: &str = "TownNight";
const PART_OF_IT: &str = "town";
const MORE_THAN_IT: &str = "townnight2";
const ENTRY_VOLUME: f32 = 0.4;
const STREET: ObjectId = ObjectId::from_index(5);
const CELLAR: ObjectId = ObjectId::from_index(6);

fn zone_song(zone: ObjectId, name: &str, volume: f32) -> ZoneSound {
    ZoneSound { key: (zone, 0), name: ZoneSoundName::Song(name.to_owned()), sound: None, song: Some(silent_song()), volume, pitch: 1.0, fade_in: ZONE_FADE, fade_out: ZONE_FADE }
}

#[track_caller]
fn only(voices: &[Entity]) -> Entity {
    let &[voice] = voices else { panic!("one voice, not {voices:?}") };
    voice
}

impl MusicStage {
    fn cue_script_song(&mut self, actor: Option<ObjectId>) {
        let play = MusicCommand::Play {
            handle: SONG_HANDLE, song: SCRIPT_SONG.to_owned(), actor, fade_in: 0.0, volume: SONG_VOLUME, radius: SONG_RADIUS, pitch: 1.0,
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
