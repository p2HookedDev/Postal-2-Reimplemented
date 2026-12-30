use super::*;
use bevy::ecs::system::RunSystemOnce;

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
        play.play_sound(PlayedSound { actor: Some(emitter), sound: sound.to_owned(), slot: 0, volume: 1.0, radius: 100.0, pitch: 1.0, attenuate: true, no_override: false, allow_pause: true, occlusion: ESoundOcclusion::None, flashbang: None, location, max_priority: false, in_scene: false, place });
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
