use super::*;
use bevy::ecs::system::RunSystemOnce;
use crate::play::tests::SILENT_WAV;

#[test]
fn a_near_loud_sound_outranks_a_far_one_and_an_unpositioned_one_outranks_both() {
    let near = sound_priority(1.0, Some(100.0), 80.0, false);
    let far = sound_priority(1.0, Some(7000.0), 80.0, false);
    assert!(near > far && far > 0.0);
    assert_eq!(sound_priority(1.0, Some(9000.0), 80.0, false), 0.01);
    assert_eq!(sound_priority(0.5, None, 80.0, true), 1.5);
}

#[test]
fn a_source_coming_closer_sounds_higher_and_one_too_fast_sounds_plain() {
    let ahead = p2_math::Vector::new(1000.0, 0.0, 0.0);
    let towards = doppler_shift(p2_math::Vector::new(300.0, 0.0, 0.0), ahead);
    assert!((towards - 343.3 / (343.3 - 3.81)).abs() < 1e-4);
    assert!(doppler_shift(p2_math::Vector::new(-300.0, 0.0, 0.0), ahead) < 1.0);
    assert_eq!(doppler_shift(p2_math::Vector::new(0.0, 300.0, 0.0), ahead), 1.0);
    assert_eq!(doppler_shift(p2_math::Vector::new(301.0, 0.0, 0.0), ahead), 1.0);
}

#[test]
fn a_sound_to_the_cameras_right_is_on_the_right_however_the_camera_turns() {
    let ahead = Transform::from_xyz(10.0, 0.0, 10.0);
    assert_eq!(side_of(&ahead, Vec3::new(20.0, 0.0, 10.0), Stereo::Normal), 1.0);
    assert_eq!(side_of(&ahead, Vec3::new(20.0, 0.0, 10.0), Stereo::Reversed), -1.0);
    assert_eq!(side_of(&ahead, Vec3::new(10.0, 0.0, 0.0), Stereo::Normal), 0.0);
    let turned = ahead.looking_to(Vec3::X, Vec3::Y);
    assert!((side_of(&turned, Vec3::new(10.0, 0.0, 20.0), Stereo::Normal) - 1.0).abs() < 1e-5);
    assert!((side_of(&turned, Vec3::new(10.0, 0.0, 0.0), Stereo::Normal) + 1.0).abs() < 1e-5);
}

#[test]
fn streamed_music_fades_out_linearly_to_a_hundred_times_its_radius() {
    assert_eq!(StreamFade::Legacy.factor(0.5, 50.0, 100.0), 1.0);
    assert!((StreamFade::Legacy.factor(0.5, 5050.0, 100.0) - 0.5).abs() < 1e-5);
    assert_eq!(StreamFade::Legacy.factor(0.5, 20000.0, 100.0), 0.0);
    assert_eq!(StreamFade::FromVolume.factor(0.5, 50.0, 100.0), 0.5);
    assert!(StreamFade::FromVolume.factor(0.5, 5050.0, 100.0).abs() < 1e-5);
    assert_eq!(StreamFade::No.factor(0.5, 20000.0, 100.0), 1.0);
}

#[test]
fn what_plays_is_forgotten_when_another_world_is_played() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<Play>();
    world.init_resource::<SoundBook>();
    world.init_resource::<Assets<PannedSound>>();
    world.init_resource::<Assets<AudioSource>>();
    let song = world.spawn_empty().id();
    world.resource_mut::<SoundBook>().songs.insert(1, song);
    world.run_system_once(start_sounds).expect("the sound system runs");
    assert_eq!(world.resource::<SoundBook>().songs.len(), 1);
    world.resource_mut::<Play>().set(None);
    world.run_system_once(start_sounds).expect("the sound system runs");
    assert!(world.resource::<SoundBook>().songs.is_empty());
}

#[test]
fn a_flashbang_stops_plain_sounds_and_fades_the_others_in_again() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<Play>();
    world.init_resource::<SoundBook>();
    world.init_resource::<Assets<PannedSound>>();
    let source = world.resource_mut::<Assets<PannedSound>>().add(PannedSound { bytes: Arc::from([]), pan: Pan::default() });
    let player = || AudioPlayer(source.clone());
    let plain = world.spawn((player(), PlainSound)).id();
    let flagged = world.spawn((player(), BaseVolume(0.5))).id();
    let stopping = world.spawn((player(), Fade::new(1.0, 0.0, 1.0, FadeEnd::Despawn))).id();
    let flashbang = world.spawn((player(), FlashbangSound)).id();
    world.resource_mut::<SoundBook>().flashbang_fade_in = Some(4.0);
    world.run_system_once(sound_limits).expect("the sound system runs");
    assert!(world.get_entity(plain).is_err());
    let fade = world.get::<Fade>(flagged).expect("a flagged sound fades in again");
    assert_eq!((fade.from, fade.to, fade.seconds), (0.0, 1.0, 4.0));
    assert!(fade.end == FadeEnd::Keep);
    assert!(world.get::<Fade>(stopping).is_some_and(|fade| fade.end == FadeEnd::Despawn));
    assert!(world.get::<Fade>(flashbang).is_none());
    assert!(world.resource::<SoundBook>().flashbang_fade_in.is_none());
}

#[test]
fn a_fixed_sound_keeps_its_actor_and_is_not_one_a_flashbang_stops() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<Assets<PannedSound>>();
    world.init_resource::<Assets<AudioSource>>();
    let source = world.resource_mut::<Assets<AudioSource>>().add(AudioSource { bytes: Arc::from([]) });
    let sound = "Sounds.Hit";
    let mut book = SoundBook::default();
    book.sounds.insert(sound.to_owned(), Some(LoadedSound { source, bytes: Arc::from([]), duration: 1.0, looping: false }));
    let mut play = PlayWorld::with_actors([]);
    let emitter = ObjectId::from_index(1);
    for place in [SoundPlace::FollowsActor, SoundPlace::Fixed] {
        let location = Some(p2_math::Vector::new(100.0, 0.0, 0.0));
        let played = PlayedSound { actor: Some(emitter), sound: sound.to_owned(), slot: 0, volume: 1.0, radius: 100.0, pitch: 1.0, attenuate: true, no_override: false, allow_pause: true, occlusion: ESoundOcclusion::None, flashbang: None, location, max_priority: false, in_scene: false, place };
        play.frame.audio.sounds.push((played, location));
    }
    world
        .run_system_once(move |mut commands: Commands, mut panned: ResMut<Assets<PannedSound>>| {
            let mut hearing = Hearing { eye: None, level: None, generation: 0, panned: &mut panned, stereo: Stereo::Normal, rolloff: 1.0 };
            play_sounds(&mut commands, &mut play, &mut book, &mut hearing);
        })
        .expect("the sound system runs");
    let mut heard: Vec<_> = world.query::<(&HeardSound, Has<PlainSound>)>().iter(&world).map(|(heard, plain)| (heard.actor, heard.place, plain)).collect();
    heard.sort_by_key(|&(_, place, _)| place == SoundPlace::Fixed);
    assert_eq!(heard, [(Some(emitter), SoundPlace::FollowsActor, true), (Some(emitter), SoundPlace::Fixed, false)]);
}

const MONO_SONG: [u8; 0] = [];
const SONG_HANDLE: i32 = 1;
const SONG_VOLUME: f32 = 0.8;
const SONG_RADIUS: f32 = 200.0;
const HIDDEN_ZONE_SHARE: f32 = 0.5;
const SINGER_AT: [f32; 3] = [30.0, 20.0, 10.0];
const ZONE_FADE: f32 = 2.0;
const HIT: &str = "Sounds.Hit";
const HIT_AT: [f32; 3] = [130.0, 20.0, 10.0];

fn singer() -> ObjectId {
    ObjectId::from_index(1)
}

fn attenuated_song(stream: StreamFade, radius: f32, fade_in: f32) -> MusicCommand {
    MusicCommand::Play {
        handle: SONG_HANDLE, song: String::new(), actor: Some(singer()), fade_in, volume: SONG_VOLUME, radius, pitch: 1.0,
        legacy: stream == StreamFade::Legacy, in_scene: true, allow_pause: true,
    }
}

fn close(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() <= expected * 1e-4
}

struct MusicStage {
    world: bevy::ecs::world::World,
    eye: Entity,
}

impl MusicStage {
    fn with_vm_answer(muffle: Option<f32>) -> Self {
        const WRONG_ZONE_SHARE: f32 = 0.9;
        let level_line_disagrees = muffle.is_some();
        let model = p2_assets::Model { root_outside: level_line_disagrees, ..Default::default() };
        let level = p2_collision::StaticWorld::new(Some(model), Vec::new(), None);
        let mut stage = PlayWorld::with_actors([(singer(), ActorSnapshot::kept_at(SINGER_AT, None))]);
        stage.fresh = true;
        stage.frame.audio.rolloff = 1.0;
        stage.frame.audio.muffling = vec![(singer(), muffle)];
        stage.frame.audio.zone_multipliers = vec![WRONG_ZONE_SHARE];
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<Play>();
        world.resource_mut::<Play>().world = Some(stage);
        world.init_resource::<Time>();
        world.init_resource::<SoundBook>();
        world.init_resource::<SoundSources>();
        world.init_resource::<Assets<PannedSound>>();
        world.init_resource::<Assets<AudioSource>>();
        world.insert_resource(LevelStatics::new(Arc::new(level), Vec::new()));
        let eye = world.spawn((Transform::default(), SceneView::default())).id();
        Self { world, eye }
    }

    fn played(&mut self) -> &mut PlayWorld {
        self.world.resource_mut::<Play>().into_inner().world.as_mut().expect("the stage is played")
    }

    fn look_from(&mut self, listener: p2_math::Vector) {
        let stage = self.played();
        stage.frame.view = Some(p2_unreal::PlayerView { actor: None, location: listener, rotation: Default::default(), behind: false, interpolating: false, cutscene: false, bob_time: 0.0 });
        let seen_from = stage.scene_position(listener);
        self.world.get_mut::<Transform>(self.eye).expect("the eye is placed").translation = seen_from;
    }

    fn look_from_distance(&mut self, distance: f32) {
        self.look_from(p2_math::Vector::from(SINGER_AT) - p2_math::Vector::new(distance, 0.0, 0.0));
    }

    fn start(&mut self, command: MusicCommand, at: Option<p2_math::Vector>) -> Entity {
        self.played().frame.music.commands.push((command, at, Some(Arc::from(MONO_SONG))));
        self.world.run_system_once(start_sounds).expect("the sound system runs");
        self.world.resource::<SoundBook>().songs[&SONG_HANDLE]
    }

    fn start_at_distance(&mut self, command: MusicCommand, distance: f32) -> Entity {
        self.look_from_distance(distance);
        self.start(command, Some(SINGER_AT.into()))
    }

    fn mixed_volume(&mut self, song: Entity, distance: f32, seconds: f32) -> f32 {
        self.look_from_distance(distance);
        self.world.resource_mut::<Time>().advance_by(Duration::from_secs_f32(seconds));
        self.world.run_system_once(heard_volume).expect("the mix system runs");
        self.world.get::<AudioSink>(song).expect("the song has a sink").volume().to_linear()
    }

    fn started_volume(&self, song: Entity) -> f32 {
        self.world.get::<PlaybackSettings>(song).expect("the song has settings").volume.to_linear()
    }

    fn load_silence(&mut self, path: &str) {
        let source = self.world.resource_mut::<Assets<AudioSource>>().add(AudioSource { bytes: Arc::from([]) });
        let silence = LoadedSound { source, bytes: Arc::from([]), duration: 1.0, looping: false };
        self.world.resource_mut::<SoundBook>().sounds.insert(path.to_owned(), Some(silence));
    }

    fn strike(&mut self, emitter: ObjectId, volume: f32, radius: f32) {
        let hit = p2_particles::HitSound { emitter: 0, sound: 0, location: HIT_AT.into(), volume, radius, pitch: 1.0 };
        self.played().play_particle_hit(emitter, HIT.to_owned(), &hit);
    }

    fn update(&mut self, ready: Option<AudioFrame>) {
        let stage = self.played();
        stage.ready = ready.map(|audio| VmFrame { audio, ..Default::default() });
        stage.fresh = stage.present(0);
        self.world.run_system_once(start_sounds).expect("the sound system runs");
    }

    fn heard_emitters(&mut self) -> Vec<ObjectId> {
        let mut emitters: Vec<_> = self.world.query::<&HeardSound>().iter(&self.world).filter_map(|heard| heard.actor).collect();
        emitters.sort_unstable();
        emitters
    }

    fn open_sink(&mut self, voice: Entity) {
        let (player, _queue) = rodio::Player::new();
        let sink = AudioSink::new(player);
        if self.world.get::<PlaybackSettings>(voice).expect("the voice has settings").paused {
            sink.pause();
        }
        self.world.entity_mut(voice).insert(sink);
    }

    fn are_paused<const N: usize>(&self, voices: [Entity; N]) -> [bool; N] {
        voices.map(|voice| self.world.get::<AudioSink>(voice).expect("the voice has a sink").is_paused())
    }

    fn hear_zone_song(&mut self, volume: Option<f32>) {
        let entry = volume.map(|volume| ZoneSound { key: (singer(), 0), name: ZoneSoundName::Song("town".to_owned()), sound: None, song: Some(Arc::from(MONO_SONG)), volume, pitch: 1.0, fade_in: ZONE_FADE, fade_out: ZONE_FADE });
        self.played().frame.audio.zone_sounds = Some(entry.into_iter().collect());
        self.world.run_system_once(start_sounds).expect("the sound system runs");
    }

    fn with_full_zone_song() -> (Self, Entity) {
        let mut stage = Self::with_vm_answer(None);
        stage.hear_zone_song(Some(1.0));
        let song = stage.world.resource::<SoundBook>().zone_sounds[0].entity.expect("the zone song plays");
        stage.open_sink(song);
        assert_eq!(stage.faded_gains(song, [0.0, ZONE_FADE]), [Some(0.0), Some(1.0)]);
        (stage, song)
    }

    fn faded_gains<const N: usize>(&mut self, song: Entity, steps: [f32; N]) -> [Option<f32>; N] {
        steps.map(|seconds| {
            self.world.resource_mut::<Time>().advance_by(Duration::from_secs_f32(seconds));
            self.world.run_system_once(fade_sounds).expect("the fade system runs");
            self.world.get::<AudioSink>(song).map(|sink| sink.volume().to_linear())
        })
    }

    fn assert_starts(&mut self, radius: f32, cases: &[(StreamFade, f32, f32)]) {
        for &(stream, distance, expected) in cases {
            let song = self.start_at_distance(attenuated_song(stream, radius, 0.0), distance);
            let started = self.started_volume(song);
            let legacy = stream == StreamFade::Legacy;
            assert!(close(started, expected), "legacy {legacy}, radius {radius}, distance {distance}: {started}, not {expected}");
        }
    }
}

#[test]
fn a_song_without_an_actor_starts_at_full_volume_behind_a_wall() {
    let mut stage = MusicStage::with_vm_answer(None);
    let command = MusicCommand::Play {
        handle: SONG_HANDLE, song: String::new(), actor: None, fade_in: 0.0, volume: SONG_VOLUME, radius: SONG_RADIUS, pitch: 1.0,
        legacy: true, in_scene: false, allow_pause: true,
    };
    stage.look_from_distance(5000.0);
    let song = stage.start(command, None);
    assert_eq!(stage.started_volume(song), SONG_VOLUME);
    let song = stage.world.entity(song);
    assert!(song.contains::<AudioPlayer>() && !song.contains::<AudioPlayer<PannedSound>>());
    assert!(!song.contains::<HeardSound>() && !song.contains::<Muffling>() && !song.contains::<SceneSound>());
}

#[test]
fn a_clear_song_starts_with_its_distance_fade() {
    use StreamFade::{FromVolume, Legacy};
    MusicStage::with_vm_answer(None).assert_starts(SONG_RADIUS, &[
        (Legacy, 100.0, 0.8),
        (Legacy, 10_000.0, 0.8 * (1.0 - 9800.0 / 19_800.0) * (200.0 / 10_000.0)),
        (Legacy, 20_200.0, 0.0),
        (FromVolume, 100.0, 0.8 * 0.8),
        (FromVolume, 400.0, 0.8 * (0.8 - 200.0 / 19_800.0) * (200.0 / 400.0)),
        (FromVolume, 20_200.0, 0.0),
    ]);
}

#[test]
fn a_hidden_song_starts_quieter_but_fades_over_its_zone_reach() {
    use StreamFade::{FromVolume, Legacy};
    MusicStage::with_vm_answer(Some(HIDDEN_ZONE_SHARE)).assert_starts(SONG_RADIUS, &[
        (Legacy, 20.0, 0.8),
        (Legacy, 50.0, 0.8 * (35.0 / 50.0)),
        (Legacy, 5000.0, 0.8 * (1.0 - 4900.0 / 9900.0) * (35.0 / 5000.0)),
        (Legacy, 10_100.0, 0.0),
        (FromVolume, 20.0, 0.28 * 0.28),
        (FromVolume, 50.0, 0.28 * 0.28 * (35.0 / 50.0)),
        (FromVolume, 200.0, 0.28 * (0.28 - 100.0 / 9900.0) * (35.0 / 200.0)),
        (FromVolume, 10_100.0, 0.0),
    ]);
}

#[test]
fn a_small_hidden_song_keeps_a_reference_radius_of_one_unit() {
    use StreamFade::{FromVolume, Legacy};
    MusicStage::with_vm_answer(Some(HIDDEN_ZONE_SHARE)).assert_starts(2.0, &[
        (Legacy, 50.0, 0.8 * (1.0 - 49.0 / 99.0) * (1.0 / 50.0)),
        (FromVolume, 2.0, 0.8 * (0.8 - 1.0 / 99.0) * (1.0 / 2.0)),
    ]);
}

#[test]
fn a_song_hidden_in_a_zone_no_portal_joins_starts_silent() {
    let unjoined = p2_collision::radius_multiplier(u8::MAX);
    assert_eq!(unjoined, 0.0);
    MusicStage::with_vm_answer(Some(unjoined)).assert_starts(SONG_RADIUS, &[(StreamFade::Legacy, 100.0, 0.0), (StreamFade::FromVolume, 100.0, 0.0)]);
}

#[test]
fn a_hidden_song_follows_its_actor_and_glides_from_its_hidden_radius() {
    let mut stage = MusicStage::with_vm_answer(Some(HIDDEN_ZONE_SHARE));
    let song = stage.start_at_distance(attenuated_song(StreamFade::Legacy, SONG_RADIUS, 0.0), 50.0);
    let parts = stage.world.entity(song);
    assert!(parts.contains::<AudioPlayer<PannedSound>>() && parts.contains::<SceneSound>() && parts.contains::<Pausable>());
    let heard = parts.get::<HeardSound>().expect("the song is positioned");
    assert_eq!((heard.actor, heard.place, heard.centred, heard.fade), (Some(singer()), SoundPlace::FollowsActor, false, 1.0));
    let mut muffling = stage.world.get_mut::<Muffling>(song).expect("the song can be muffled");
    let halfway = muffling.heard_radius(None, SONG_RADIUS, 0.5);
    assert!((halfway - (35.0 + SONG_RADIUS) / 2.0).abs() < 1e-3, "{halfway}");
}

#[test]
fn a_hidden_song_that_fades_in_starts_silent_and_still_muffled() {
    let mut stage = MusicStage::with_vm_answer(Some(HIDDEN_ZONE_SHARE));
    let song = stage.start_at_distance(attenuated_song(StreamFade::FromVolume, SONG_RADIUS, 2.0), 50.0);
    assert_eq!(stage.started_volume(song), 0.0);
    let parts = stage.world.entity(song);
    assert_eq!(parts.get::<HeardSound>().map(|heard| heard.fade), Some(0.0));
    assert_eq!(parts.get::<Fade>().map(|fade| (fade.from, fade.to, fade.seconds)), Some((0.0, 1.0, 2.0)));
    assert!(parts.contains::<Muffling>());
}

#[test]
fn a_song_heard_in_the_open_gains_its_reach_before_its_radius() {
    let past = |distance: f32, reach: f32| (distance - reach) / (99.0 * reach);
    let (far, near) = (5000.0, 400.0);
    for (stream, distance, hidden, [opened, halfway, settled]) in [
        (StreamFade::Legacy, far, 0.8 * (35.0 / 50.0), [
            0.8 * (1.0 - past(far, 100.0)) * (76.25 / far),
            0.8 * (1.0 - past(far, 200.0)) * (117.5 / far),
            0.8 * (1.0 - past(far, 200.0)) * (200.0 / far),
        ]),
        (StreamFade::FromVolume, near, 0.28 * 0.28 * (35.0 / 50.0), [
            0.305 * (0.305 - past(near, 200.0)) * (76.25 / near),
            0.47 * (0.47 - past(near, 200.0)) * (117.5 / near),
            0.8 * (0.8 - past(near, 200.0)) * (200.0 / near),
        ]),
    ] {
        let mut stage = MusicStage::with_vm_answer(Some(HIDDEN_ZONE_SHARE));
        let song = stage.start_at_distance(attenuated_song(stream, SONG_RADIUS, 0.0), 50.0);
        let (player, _queue) = rodio::Player::new();
        stage.world.entity_mut(song).insert(AudioSink::new(player));
        let first = stage.mixed_volume(song, 50.0, 0.0);
        assert!(close(first, hidden) && close(first, stage.started_volume(song)), "{first}, not {hidden}");
        stage.played().frame.audio.muffling = vec![(singer(), None)];
        for (seconds, fade, expected) in [(0.25, 1.0, opened), (0.25, 1.0, halfway), (0.5, 1.0, settled), (0.0, 0.5, settled * 0.5)] {
            stage.world.get_mut::<HeardSound>(song).expect("the song is positioned").fade = fade;
            let mixed = stage.mixed_volume(song, distance, seconds);
            assert!(close(mixed, expected), "distance {distance}, fade {fade}: {mixed}, not {expected}");
        }
        assert_eq!(stage.world.resource::<Time>().elapsed_secs(), 1.0);
        let singer_seen_at = stage.played().scene_position(SINGER_AT.into());
        assert_eq!(stage.world.get::<HeardSound>(song).map(|heard| heard.position), Some(singer_seen_at));
    }
}

#[test]
fn voices_without_a_sink_yet_name_their_actors_unless_another_world_started_them() {
    let mut stage = MusicStage::with_vm_answer(Some(HIDDEN_ZONE_SHARE));
    stage.start_at_distance(attenuated_song(StreamFade::Legacy, SONG_RADIUS, 0.0), 50.0);
    let [shooter, left_behind] = [2, 3].map(ObjectId::from_index);
    let generation = stage.world.resource::<Play>().generation;
    for (actor, generation) in [(shooter, generation), (left_behind, generation + 1)] {
        let heard = HeardSound { actor: Some(actor), position: Vec3::ZERO, volume: 1.0, radius: 100.0, fade: 1.0, speed: 1.0, centred: false, stream: StreamFade::No, pan: Pan::default(), place: SoundPlace::FollowsActor };
        stage.world.spawn((heard, Muffling::new(), Channel { priority: 1.0, looping: false, generation, actor: None }));
    }
    stage.world.run_system_once(heard_volume).expect("the mix system runs");
    let mut named = stage.world.resource::<SoundSources>().0.clone();
    named.sort_unstable();
    assert_eq!(named, [singer(), shooter]);
}

#[test]
fn zone_songs_and_effects_are_both_pausable() {
    const HUM: &str = "Sounds.Hum";
    let mut stage = MusicStage::with_vm_answer(None);
    stage.load_silence(HUM);
    let zone = ObjectId::from_index(2);
    let entry = |index, name, sound, song| ZoneSound { key: (zone, index), name, sound, song, volume: 1.0, pitch: 1.0, fade_in: 0.0, fade_out: 0.0 };
    stage.played().frame.audio.zone_sounds = Some(vec![
        entry(0, ZoneSoundName::Song("town".to_owned()), None, Some(Arc::from(MONO_SONG))),
        entry(1, ZoneSoundName::Sound(ObjectId::from_index(3)), Some(HUM.to_owned()), None),
    ]);
    stage.world.run_system_once(start_sounds).expect("the sound system runs");
    let book = stage.world.resource::<SoundBook>();
    let pausable: Vec<_> = book.zone_sounds.iter().map(|playing| playing.entity.is_some_and(|entity| stage.world.entity(entity).contains::<Pausable>())).collect();
    assert_eq!(pausable, [true, true]);
}

#[test]
fn the_game_pause_holds_voices_without_a_sink_yet_and_frees_only_those_it_held() {
    let mut stage = MusicStage::with_vm_answer(None);
    let mut mix = bevy::ecs::schedule::Schedule::default();
    mix.add_systems(pause_with_game);
    let (playing, silenced) = (PlaybackSettings::LOOP, PlaybackSettings::LOOP.paused());
    let [open, queued, unopened, open_silenced, queued_silenced] =
        [playing, playing, playing, silenced, silenced].map(|settings| stage.world.spawn((settings, Pausable)).id());
    for voice in [open, open_silenced] {
        stage.open_sink(voice);
    }
    mix.run(&mut stage.world);
    assert_eq!(stage.are_paused([open, open_silenced]), [false, true]);

    stage.played().frame.paused = true;
    mix.run(&mut stage.world);
    let new_voice = stage.world.spawn((playing, Pausable)).id();
    let menu_sound = stage.world.spawn(playing).id();
    for voice in [queued, queued_silenced, new_voice, menu_sound] {
        stage.open_sink(voice);
    }
    mix.run(&mut stage.world);
    assert_eq!(stage.are_paused([open, queued, open_silenced, queued_silenced]), [true; 4]);
    assert_eq!(stage.are_paused([new_voice, menu_sound]), [false; 2]);

    stage.played().frame.paused = false;
    mix.run(&mut stage.world);
    stage.open_sink(unopened);
    assert_eq!(stage.are_paused([open, queued, unopened, new_voice, menu_sound]), [false; 5]);
    assert_eq!(stage.are_paused([open_silenced, queued_silenced]), [true; 2]);
}

#[test]
fn a_zone_song_faded_to_silence_rises_from_silence() {
    let (mut stage, song) = MusicStage::with_full_zone_song();
    stage.hear_zone_song(Some(0.0));
    assert_eq!(stage.faded_gains(song, [1.0, 1.0]), [Some(0.5), Some(0.0)]);
    stage.hear_zone_song(Some(0.5));
    assert_eq!(stage.faded_gains(song, [0.0, 1.0, 1.0]), [Some(0.0), Some(0.25), Some(0.5)]);
}

#[test]
fn a_zone_song_faded_to_silence_stays_silent_until_it_stops() {
    let (mut stage, song) = MusicStage::with_full_zone_song();
    stage.hear_zone_song(Some(0.0));
    assert_eq!(stage.faded_gains(song, [ZONE_FADE]), [Some(0.0)]);
    stage.hear_zone_song(None);
    assert_eq!(stage.faded_gains(song, [0.0, ZONE_FADE]), [Some(0.0), None]);
}

#[test]
fn a_zone_song_changes_volume_from_its_current_gain_and_stops_after_its_fade() {
    let (mut stage, song) = MusicStage::with_full_zone_song();
    stage.hear_zone_song(Some(0.0));
    assert_eq!(stage.faded_gains(song, [1.0]), [Some(0.5)]);
    stage.hear_zone_song(Some(0.25));
    assert_eq!(stage.faded_gains(song, [0.0, 1.0, 1.0]), [Some(0.5), Some(0.375), Some(0.25)]);
    stage.hear_zone_song(None);
    assert_eq!(stage.faded_gains(song, [1.0, 1.0]), [Some(0.125), None]);
}

#[test]
fn particle_hits_wait_for_the_next_tick_with_the_volume_and_place_they_struck_with() {
    let mut stage = MusicStage::with_vm_answer(Some(1.0));
    stage.load_silence(HIT);
    stage.look_from(p2_math::Vector::from(HIT_AT) - p2_math::Vector::new(160.0, 0.0, 0.0));
    stage.played().frame.audio.sound_volume = 0.5;
    let [quiet, loud, silent, negative] = [1, 2, 3, 4].map(ObjectId::from_index);
    stage.strike(quiet, 0.5, 0.0);
    stage.update(None);
    for (emitter, volume) in [(loud, 4.0), (silent, 0.0), (negative, -1.0)] {
        stage.strike(emitter, volume, 160.0);
    }
    stage.update(None);
    assert!(stage.heard_emitters().is_empty());

    stage.update(Some(AudioFrame { sound_volume: 0.0, rolloff: 1.0, ..Default::default() }));
    assert_eq!(stage.heard_emitters(), [quiet, loud]);
    let struck_at = stage.played().scene_position(HIT_AT.into());
    let mut hits = stage.world.query_filtered::<(&HeardSound, &PlaybackSettings), With<Pausable>>();
    assert_eq!(hits.iter(&stage.world).count(), 2);
    for (heard, settings) in hits.iter(&stage.world) {
        let (volume, radius, started) = if heard.actor == Some(quiet) { (0.25, 80.0, 0.125) } else { (1.0, 160.0, 1.0) };
        assert_eq!((heard.volume, heard.radius, settings.volume.to_linear()), (volume, radius, started));
        assert_eq!((heard.position, heard.place), (struck_at, SoundPlace::Fixed));
    }
}

#[test]
fn a_scene_stop_ends_only_the_particle_hits_that_struck_during_the_scene() {
    let mut stage = MusicStage::with_vm_answer(None);
    stage.load_silence(HIT);
    stage.played().frame.audio.sound_volume = 1.0;
    let tick = || AudioFrame { sound_volume: 1.0, rolloff: 1.0, ..Default::default() };
    let in_scene = || Some(AudioFrame { scene_running: true, ..tick() });
    let [before, playing, queued, queued_later, after] = [1, 2, 3, 4, 5].map(ObjectId::from_index);
    stage.strike(before, 1.0, 80.0);
    stage.update(in_scene());
    stage.strike(playing, 1.0, 80.0);
    stage.update(in_scene());
    assert_eq!(stage.heard_emitters(), [before, playing]);

    for emitter in [queued, queued_later] {
        stage.strike(emitter, 1.0, 80.0);
        stage.update(None);
    }
    stage.update(Some(AudioFrame { sound_stop: Some(p2_unreal::SoundStop::Scene), ..tick() }));
    assert_eq!(stage.heard_emitters(), [before]);
    stage.strike(after, 1.0, 80.0);
    stage.update(Some(tick()));
    assert_eq!(stage.heard_emitters(), [before, after]);
}

fn app_without_an_audio_device() -> App {
    let mut app = App::new();
    app.init_resource::<Play>().init_resource::<Time>().init_resource::<Time<bevy::time::Real>>().add_plugins(SoundPlugin);
    app.finish();
    app.cleanup();
    app
}

#[test]
fn without_an_audio_device_nothing_watches_it_or_starts_the_reverb() {
    let app = app_without_an_audio_device();
    assert_eq!(app.get_schedule(Startup).map_or(0, bevy::ecs::schedule::Schedule::systems_len), 0);
}

#[test]
fn without_an_audio_device_each_fresh_frame_is_taken_and_nothing_plays() {
    assert!(opens(&Arc::from(SILENT_WAV)), "a device would play it");
    let mut app = app_without_an_audio_device();
    assert!(app.world().contains_resource::<SoundSources>(), "the tick hand-off reads it");
    app.world_mut().resource_mut::<Play>().world = Some(PlayWorld::with_actors([]));
    let at = Some(p2_math::Vector::from(SINGER_AT));
    for stop in [Some(p2_unreal::SoundStop::All), None] {
        let mut frame = VmFrame::default();
        frame.audio.sound_stop = stop;
        frame.audio.sound_files.push((HIT.to_owned(), Some(p2_assets::Sound { file_type: "WAV".to_owned(), data: SILENT_WAV.to_vec() })));
        for slot in [1, 2] {
            let hit = PlayedSound { actor: Some(singer()), sound: HIT.to_owned(), slot, volume: 1.0, radius: 100.0, pitch: 1.0, attenuate: true, no_override: false, allow_pause: true, occlusion: ESoundOcclusion::None, flashbang: None, location: at, max_priority: false, in_scene: false, place: SoundPlace::Fixed };
            frame.audio.sounds.push((hit, at));
        }
        frame.music.commands.push((MusicCommand::StopAll { fade_out: 0.0 }, None, None));
        frame.music.commands.push((attenuated_song(StreamFade::Legacy, SONG_RADIUS, 0.0), at, Some(Arc::from(MONO_SONG))));

        let mut play = app.world_mut().resource_mut::<Play>();
        let stage = play.world.as_mut().expect("the stage is played");
        stage.ready = Some(frame);
        stage.fresh = stage.present(0);
        assert!(stage.fresh);
        assert_eq!((stage.frame.audio.sounds.len(), stage.frame.audio.sound_stop), (2, stop), "nothing is left from the last frame");
        app.world_mut().run_schedule(Update);

        let stage = app.world().resource::<Play>().world().expect("the stage is played");
        assert!(stage.frame.audio.sounds.is_empty() && stage.frame.music.commands.is_empty() && stage.frame.audio.sound_stop.is_none());
        let players = app.world_mut().query_filtered::<Entity, Or<(With<AudioPlayer>, With<AudioPlayer<PannedSound>>, With<AudioPlayer<reverb::ReverbOutput>>)>>().iter(app.world()).count();
        assert_eq!(players, 0);
    }
}
