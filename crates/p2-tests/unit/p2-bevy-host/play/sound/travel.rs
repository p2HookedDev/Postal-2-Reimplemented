use super::*;

const FADING_HANDLE: i32 = 3;
const FADING_SONG: f32 = 0.5;
const SOFTER: f32 = 0.25;
const UPDATES_AWAY: [usize; 2] = [0, 2];
const LEFT_ORIGIN: Vec3 = Vec3::new(8.0, -4.0, 2.0);
const NEXT_ORIGIN: Vec3 = Vec3::new(-16.0, 32.0, 64.0);
const LAST_ORIGIN: Vec3 = Vec3::new(128.0, 0.0, -32.0);
const ELSEWHERE: [f32; 3] = [900.0, -300.0, 50.0];
const NEXT_ZONE: ObjectId = ObjectId::from_index(8);
const CARRIED: [fn(u64, Vec3) -> MusicFrom; 2] = [returned, travelled];

fn returned(generation: u64, _: Vec3) -> MusicFrom {
    MusicFrom::Returned { generation }
}

fn travelled(generation: u64, origin: Vec3) -> MusicFrom {
    MusicFrom::Travel { generation, origin }
}

fn level_at(origin: Vec3) -> PlayWorld {
    let mut level = PlayWorld::with_actors([(singer(), ActorSnapshot::kept_at(ELSEWHERE, None))]);
    level.fresh = true;
    level.frame.audio.rolloff = 1.0;
    level.origin = origin;
    level
}

impl MusicStage {
    fn depart(&mut self, updates_away: usize) -> (u64, Vec3) {
        let play = self.world.resource_mut::<Play>().into_inner();
        let left = (play.generation, play.world.as_ref().expect("a level is played").origin);
        assert!(play.take_vm().is_some());
        for _ in 0..updates_away {
            self.pitches_after_change();
        }
        left
    }

    fn arrive(&mut self, music_from: MusicFrom, level: PlayWorld) {
        let mut play = self.world.resource_mut::<Play>();
        if !matches!(music_from, MusicFrom::Returned { .. }) {
            play.set(None);
        }
        play.set(Some(PlayWorld { music_from, ..level }));
    }

    fn pitches_after_change(&mut self) -> Vec<f32> {
        self.world.resource_mut::<Time>().advance_by(Duration::ZERO);
        self.world.run_system_once(change_level).expect("the level change system runs");
        self.pitches_after_a_frame()
    }

    fn tell_music(&mut self, command: MusicCommand) {
        self.played().frame.audio.commands.push(AudioCommand::Music(command, None, None));
    }

    fn song_voice(&self, handle: i32) -> Entity {
        self.world.resource::<SoundBook>().songs[&handle].entity
    }

    fn sounding(&mut self) -> FxHashSet<Entity> {
        self.world.query_filtered::<Entity, With<Channel>>().iter(&self.world).collect()
    }

    fn assert_stops(&mut self, handle: i32, voice: Entity) {
        self.tell_music(MusicCommand::Stop { handle, fade_out: 0.0 });
        self.pitches_after_a_frame();
        assert!(self.world.get_entity(voice).is_err(), "handle {handle} no longer stops its song");
    }
}

#[test]
fn songs_play_on_through_two_levels_and_still_answer_to_their_handles() {
    for updates_away in UPDATES_AWAY {
        let mut stage = MusicStage::with_voice_limit(8);
        stage.played().origin = LEFT_ORIGIN;
        stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
        stage.cue_song(OTHER_HANDLE, Some(singer()), SECOND_SONG);
        stage.cue_song(FADING_HANDLE, None, FADING_SONG);
        stage.pitches_after_a_frame();
        let songs = [SONG_HANDLE, OTHER_HANDLE, FADING_HANDLE].map(|handle| stage.song_voice(handle));
        for song in songs {
            stage.open_sink(song);
        }
        let [plain, positioned, fading] = songs;
        stage.tell_music(MusicCommand::Stop { handle: FADING_HANDLE, fade_out: ZONE_FADE });
        stage.pitches_after_a_frame();
        assert!(stage.faded_gains(fading, [ZONE_FADE / 2.0])[0].is_some());

        for origin in [NEXT_ORIGIN, LAST_ORIGIN] {
            let (generation, left_origin) = stage.depart(updates_away);
            assert_eq!(stage.sounding(), FxHashSet::from_iter(songs), "{updates_away} updates away");
            stage.arrive(travelled(generation, left_origin), level_at(origin));
            assert_eq!(stage.pitches_after_change(), [FADING_SONG, FIRST_SONG, SECOND_SONG]);
            assert_eq!(stage.sounding(), FxHashSet::from_iter(songs), "{updates_away} updates away");
            let expected = stage.played().scene_position(SINGER_AT.into());
            let heard = stage.world.get::<HeardSound>(positioned).expect("the song is positioned");
            assert_eq!(heard.actor, None);
            assert!(heard.position.distance(expected) < 1e-3, "{}, not {expected}", heard.position);
        }

        assert_eq!(stage.faded_gains(fading, [ZONE_FADE / 2.0]), [None], "the fade out ends in the new level");
        stage.tell_music(MusicCommand::SetVolume { volume: SOFTER });
        stage.pitches_after_a_frame();
        assert_eq!([plain, positioned].map(|song| stage.channel_volume(song)), [SOFTER; 2]);
        stage.assert_stops(SONG_HANDLE, plain);
        stage.assert_stops(OTHER_HANDLE, positioned);
        assert!(stage.sounding().is_empty());
    }
}

#[test]
fn a_song_follows_its_actor_again_when_travel_fails() {
    for updates_away in UPDATES_AWAY {
        let mut stage = MusicStage::with_voice_limit(8);
        stage.played().origin = LEFT_ORIGIN;
        stage.cue_song(SONG_HANDLE, Some(singer()), FIRST_SONG);
        stage.pitches_after_a_frame();
        let song = stage.song_voice(SONG_HANDLE);
        stage.open_sink(song);
        let (generation, origin) = stage.depart(updates_away);
        stage.arrive(returned(generation, origin), level_at(origin));
        assert_eq!(stage.pitches_after_change(), [FIRST_SONG]);
        let expected = stage.played().scene_position(ELSEWHERE.into());
        let heard = stage.world.get::<HeardSound>(song).expect("the same song plays");
        assert_eq!((heard.actor, heard.position), (Some(singer()), expected), "{updates_away} updates away");
        stage.assert_stops(SONG_HANDLE, song);
    }
}

#[test]
fn only_music_survives_a_level_change() {
    let zone_effect = ZoneSoundName::Sound(ObjectId::from_index(3));
    for music_from in CARRIED {
        for updates_away in UPDATES_AWAY {
            let mut stage = MusicStage::with_voice_limit(8);
            stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
            stage.cue_zone_loop(&zone_effect, 1.0);
            stage.cue_effect(singer_effect());
            stage.hear_ambient(1.0);
            assert_eq!(stage.sounding().len(), 4);
            let song = stage.song_voice(SONG_HANDLE);
            let (generation, origin) = stage.depart(updates_away);
            if updates_away > 0 {
                assert_eq!(stage.sounding(), FxHashSet::from_iter([song]), "the others stop at departure");
            }
            stage.arrive(music_from(generation, origin), level_at(origin));
            assert_eq!(stage.pitches_after_change(), [FIRST_SONG]);
            assert_eq!(stage.sounding(), FxHashSet::from_iter([song]));

            stage.load_silence(HIT);
            stage.cue_zone_loop(&zone_effect, 1.0);
            assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, ZONE_LOOP], "the zone starts its effect again");
        }
    }
}

#[test]
fn a_fresh_or_unrelated_level_stops_every_voice_and_forgets_the_handles() {
    let unrelated: [fn(u64, Vec3) -> MusicFrom; 3] =
        [|_, _| MusicFrom::Fresh, |generation, origin| returned(generation + 1, origin), |generation, origin| travelled(generation + 1, origin)];
    for (case, music_from) in unrelated.into_iter().enumerate() {
        for updates_away in UPDATES_AWAY {
            let mut stage = MusicStage::with_voice_limit(8);
            stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
            stage.cue_song(OTHER_HANDLE, Some(singer()), SECOND_SONG);
            stage.cue_zone_loop(&ZoneSoundName::Song("town".to_owned()), 1.0);
            stage.cue_effect(singer_effect());
            assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG, SECOND_SONG, ZONE_LOOP, EFFECT]);
            let (generation, origin) = stage.depart(updates_away);
            stage.arrive(music_from(generation, origin), level_at(origin));
            assert!(stage.pitches_after_change().is_empty(), "case {case}, {updates_away} updates away");
            let book = stage.world.resource::<SoundBook>();
            assert!(book.songs.is_empty() && book.zone_sounds.is_empty(), "case {case}, {updates_away} updates away");

            stage.cue_song(OTHER_HANDLE, None, SECOND_SONG);
            stage.tell_music(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: 0.0 });
            assert_eq!(stage.pitches_after_a_frame(), [SECOND_SONG]);
        }
    }
}

#[test]
fn a_paused_song_does_not_resume_during_loading() {
    let mut stage = MusicStage::with_voice_limit(8);
    stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
    stage.pitches_after_a_frame();
    let song = stage.song_voice(SONG_HANDLE);
    stage.open_sink(song);
    let mut mix = bevy::ecs::schedule::Schedule::default();
    mix.add_systems(pause_with_game);
    stage.played().frame.paused = true;
    mix.run(&mut stage.world);
    assert_eq!(stage.are_paused([song]), [true]);
    let (generation, origin) = stage.depart(1);
    mix.run(&mut stage.world);
    assert_eq!(stage.are_paused([song]), [true]);
    stage.arrive(returned(generation, origin), level_at(origin));
    stage.pitches_after_change();
    mix.run(&mut stage.world);
    assert_eq!(stage.are_paused([song]), [false]);
}

#[test]
fn clearing_the_level_while_away_stops_the_songs_held_for_it() {
    let mut stage = MusicStage::with_voice_limit(8);
    stage.cue_song(SONG_HANDLE, None, FIRST_SONG);
    assert_eq!(stage.pitches_after_a_frame(), [FIRST_SONG]);
    stage.depart(1);
    assert_eq!(stage.sounding().len(), 1);
    stage.world.resource_mut::<Play>().set(None);
    assert!(stage.pitches_after_change().is_empty());
    assert!(stage.world.resource::<SoundBook>().songs.is_empty());
}

#[test]
fn a_zone_song_plays_until_the_next_zone_list_takes_it_over_or_drops_it() {
    let town = ZoneSoundName::Song("town".to_owned());
    for (music_from, zone) in CARRIED.into_iter().zip([singer(), NEXT_ZONE]) {
        for updates_away in UPDATES_AWAY {
            for wanted in [Some(SOFTER), None] {
                let mut stage = MusicStage::with_voice_limit(8);
                stage.cue_zone_loop(&town, 1.0);
                assert_eq!(stage.pitches_after_a_frame(), [ZONE_LOOP]);
                let song = stage.sounding();
                let (generation, origin) = stage.depart(updates_away);
                stage.arrive(music_from(generation, origin), level_at(origin));
                assert_eq!(stage.pitches_after_change(), [ZONE_LOOP]);
                assert_eq!(stage.sounding(), song, "no zone list has arrived yet");

                if let Some(volume) = wanted {
                    stage.cue_zone_loop(&town, volume);
                    stage.played().frame.audio.zone_sounds.as_mut().expect("a zone list")[0].key.0 = zone;
                    stage.pitches_after_a_frame();
                    assert_eq!(stage.sounding(), song, "zone {zone:?} keeps the song");
                    assert!(song.iter().all(|&voice| stage.channel_volume(voice) == volume));
                }
                stage.leave_zones();
                assert!(stage.pitches_after_a_frame().is_empty(), "zone {zone:?}, {updates_away} updates away, wanted {wanted:?}");
                assert!(stage.world.resource::<SoundBook>().zone_sounds.is_empty());
            }
        }
    }
}
