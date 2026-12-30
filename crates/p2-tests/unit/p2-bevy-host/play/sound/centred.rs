use super::*;
use bevy::audio::Decodable;
use std::f32::consts::FRAC_1_SQRT_2;

fn on_a_stereo_device<S: Decodable + bevy::asset::Asset>(world: &bevy::ecs::world::World, player: &AudioPlayer<S>) -> Vec<f32> {
    let decoder = world.resource::<Assets<S>>().get(&player.0).expect("the voice has its sound").decoder();
    let channels = rodio::Source::channels(&decoder);
    let stereo = rodio::ChannelCount::new(2).expect("two is not zero");
    rodio::conversions::ChannelCountConverter::new(decoder, channels, stereo).take(4).collect()
}

fn first_outputs(world: &bevy::ecs::world::World, voice: Entity) -> Vec<f32> {
    if let Some(player) = world.get::<AudioPlayer<PannedSound>>(voice) {
        on_a_stereo_device(world, player)
    } else {
        on_a_stereo_device(world, world.get::<AudioPlayer>(voice).expect("the voice has a player"))
    }
}

#[track_caller]
fn assert_mono_is_centred_and_stereo_unchanged(start: fn(&mut MusicStage, &[u8]) -> Entity) {
    const SIDE: f32 = 0.5 * FRAC_1_SQRT_2;
    for (mut wav, expected) in [(SILENT_WAV.to_vec(), [SIDE, SIDE, -SIDE, -SIDE]), (stereo_silence(), [0.5, -0.5, -0.25, 0.25])] {
        let samples = wav.len() - 4;
        wav[samples..].copy_from_slice(&[192, 64, 96, 160]);
        let mut stage = MusicStage::with_vm_answer(None);
        let voice = start(&mut stage, &wav);
        let heard = first_outputs(&stage.world, voice);
        let matches = heard.len() == expected.len() && heard.iter().zip(expected).all(|(heard, expected)| (heard - expected).abs() < 1e-5);
        assert!(matches, "{} channels produced {heard:?}, expected {expected:?}", decoded(&wav).channels);
    }
}

fn start_in_zone(stage: &mut MusicStage, name: ZoneSoundName, sound: Option<String>, song: Option<p2_unreal::SongData>) -> Entity {
    let entry = ZoneSound { key: (singer(), 0), name, sound, song, entry_volume: 1.0, volume: 1.0, pitch: 1.0, fade_in: 0.0, fade_out: 0.0 };
    stage.played().frame.audio.zone_sounds = Some(vec![entry]);
    stage.world.run_system_once(start_sounds).expect("the sound system runs");
    stage.world.resource::<SoundBook>().zone_sounds[0].entity.expect("the zone entry plays")
}

#[test]
fn the_current_view_gives_a_new_and_an_existing_voice_their_pan_and_distance() {
    let mut stage = MusicStage::with_vm_answer(None);
    let mut pulse = SILENT_WAV.to_vec();
    let first = pulse.len() - 4;
    pulse[first] = 192;
    stage.played().frame.audio.sound_files.push(hit_file(pulse));
    stage.look_from_distance(SONG_RADIUS * 2.0);
    let source = stage.played().scene_position(SINGER_AT.into());
    stage.world.get_mut::<Transform>(stage.eye).unwrap().translation = source + Vec3::X;
    let effect = stage.start_effect(singer_effect());
    let start = (stage.started_volume(effect), first_outputs(&stage.world, effect));

    stage.open_sink(effect);
    stage.look_from_distance(SONG_RADIUS * 4.0);
    stage.world.get_mut::<SceneView>(stage.eye).unwrap().rotation = bevy::math::Quat::from_rotation_y(std::f32::consts::PI);
    stage.world.get_mut::<Transform>(stage.eye).unwrap().translation = source - Vec3::X;
    let mixed = (stage.mix(effect, 0.01)[0], first_outputs(&stage.world, effect));

    assert_eq!([start, mixed], [
        (0.5, vec![0.0, 0.5, 0.0, 0.0]),
        (0.25, vec![0.5, 0.0, 0.0, 0.0]),
    ]);
}

#[test]
fn a_script_song_without_a_place_is_centred_only_in_mono() {
    assert_mono_is_centred_and_stereo_unchanged(|stage, wav| {
        stage.song = decoded(wav);
        let song = MusicCommand::Play {
            handle: SONG_HANDLE, song: String::new(), actor: None, fade_in: 0.0, volume: 1.0, radius: SONG_RADIUS, pitch: 1.0,
            legacy: true, in_scene: false, allow_pause: true,
        };
        stage.start(song, None)
    });
}

#[test]
fn a_zone_song_is_centred_only_in_mono() {
    assert_mono_is_centred_and_stereo_unchanged(|stage, wav| {
        start_in_zone(stage, ZoneSoundName::Song("town".to_owned()), None, Some(decoded(wav)))
    });
}

#[test]
fn a_zone_effect_is_centred_only_in_mono() {
    assert_mono_is_centred_and_stereo_unchanged(|stage, wav| {
        stage.played().frame.audio.sound_files.push(hit_file(wav.to_vec()));
        start_in_zone(stage, ZoneSoundName::Sound(ObjectId::from_index(3)), Some(HIT.to_owned()), None)
    });
}
