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
