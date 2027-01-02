use super::*;

const SETTING: f32 = 0.25;
const PITCH: f32 = 1.25;
const OTHER_HANDLE: i32 = 2;

fn script_song(handle: i32, actor: Option<ObjectId>, volume: f32, fade_in: f32) -> MusicCommand {
    MusicCommand::Play {
        handle, song: String::new(), actor, fade_in, volume, radius: SONG_RADIUS, pitch: PITCH, legacy: true, in_scene: false, allow_pause: true,
    }
}

impl MusicStage {
    fn pass_frame(&mut self, command: Option<MusicCommand>, seconds: f32) {
        self.played().frame.audio.commands.extend(command.map(|command| AudioCommand::Music(command, None, None)));
        self.world.resource_mut::<Time>().advance_by(Duration::from_secs_f32(seconds));
        self.world.run_system_once(start_sounds).expect("the sound system runs");
        self.world.run_system_once(heard_volume).expect("the mix system runs");
        self.world.run_system_once(fade_sounds).expect("the fade system runs");
    }

    pub(super) fn set_music_volume(&mut self, volume: f32) {
        self.pass_frame(Some(MusicCommand::SetVolume { volume }), 0.0);
    }

    fn gain(&self, voice: Entity) -> f32 {
        self.world.get::<AudioSink>(voice).expect("the voice has a sink").volume().to_linear()
    }
}

#[test]
fn a_playing_song_takes_the_new_setting_on_its_own_channel_and_pitch() {
    let mut stage = MusicStage::with_vm_answer(None);
    let song = stage.start(script_song(SONG_HANDLE, None, SONG_VOLUME, 0.0), None);
    stage.open_sink(song);
    stage.world.get_mut::<AudioSink>(song).expect("the song has a sink").set_speed(PITCH);
    let started = stage.world.get::<Channel>(song).expect("the song has a channel").start;
    for volume in [0.0, SETTING] {
        stage.set_music_volume(volume);
        assert_eq!(stage.gain(song), volume);
    }
    let channels: Vec<_> = stage.world.query::<(Entity, &Channel)>().iter(&stage.world).map(|(voice, channel)| (voice, channel.start)).collect();
    assert_eq!(channels, [(song, started)]);
    assert_eq!(stage.world.get::<AudioSink>(song).map(AudioSinkPlayback::speed), Some(PITCH));
    stage.pass_frame(Some(MusicCommand::Stop { handle: SONG_HANDLE, fade_out: ZONE_FADE }), 0.0);
    assert_eq!(stage.gain(song), SETTING, "a fade out starts from the new setting");
}

#[test]
fn a_song_without_a_sink_yet_opens_at_the_new_setting_unless_it_fades_in() {
    for (fade_in, launched) in [(0.0, SETTING), (ZONE_FADE, 0.0)] {
        let mut stage = MusicStage::with_vm_answer(None);
        let song = stage.start(script_song(SONG_HANDLE, None, SONG_VOLUME, fade_in), None);
        stage.set_music_volume(SETTING);
        assert_eq!(stage.started_volume(song), launched, "fade in {fade_in}");
        assert_eq!(stage.world.get::<PlaybackSettings>(song).map(|settings| settings.speed), Some(PITCH));
        if fade_in > 0.0 {
            stage.open_sink(song);
            stage.pass_frame(None, fade_in);
            assert_eq!(stage.gain(song), SETTING, "the fade in ends at the new setting");
        }
    }
}

#[test]
fn a_setting_reaches_only_the_songs_asked_for_before_it_in_the_frame() {
    let mut stage = MusicStage::with_vm_answer(None);
    let song = || Some(silent_song());
    stage.played().frame.audio.commands.extend([
        AudioCommand::Music(script_song(SONG_HANDLE, None, SONG_VOLUME, 0.0), None, song()),
        AudioCommand::Music(MusicCommand::SetVolume { volume: SETTING }, None, None),
        AudioCommand::Music(script_song(OTHER_HANDLE, None, SONG_VOLUME, 0.0), None, song()),
    ]);
    stage.pass_frame(None, 0.0);
    let started = [SONG_HANDLE, OTHER_HANDLE].map(|handle| stage.started_volume(stage.world.resource::<SoundBook>().songs[&handle].entity));
    assert_eq!(started, [SETTING, SONG_VOLUME]);
}

#[test]
fn a_setting_changed_during_a_fade_in_keeps_the_time_already_faded() {
    for actor in [None, Some(singer())] {
        let [(mut changed, song), (mut reference, same_song)] = [SONG_VOLUME, SETTING].map(|volume| {
            let mut stage = MusicStage::with_vm_answer(None);
            stage.look_from_distance(400.0);
            let song = stage.start(script_song(SONG_HANDLE, actor, volume, ZONE_FADE), actor.map(|_| SINGER_AT.into()));
            stage.open_sink(song);
            stage.pass_frame(None, ZONE_FADE / 2.0);
            (stage, song)
        });
        changed.set_music_volume(SETTING);
        reference.pass_frame(None, 0.0);
        for seconds in [0.0, ZONE_FADE / 4.0, ZONE_FADE / 4.0, 0.0] {
            changed.pass_frame(None, seconds);
            reference.pass_frame(None, seconds);
            let (gain, expected) = (changed.gain(song), reference.gain(same_song));
            assert!(expected > 0.0 && close(gain, expected), "actor {actor:?}, {seconds} s on: {gain}, not {expected}");
        }
    }
}

#[test]
fn a_zone_song_takes_the_new_setting_but_a_zone_loop_and_an_effect_do_not() {
    const ENTRY_VOLUME: f32 = 0.5;
    let mut stage = MusicStage::with_vm_answer(None);
    stage.load_silence(HIT);
    stage.look_from_distance(100.0);
    let entry = |index, name, sound, song| ZoneSound { key: (singer(), index), name, sound, song, entry_volume: ENTRY_VOLUME, volume: ENTRY_VOLUME, pitch: 1.0, fade_in: ZONE_FADE, fade_out: ZONE_FADE };
    stage.played().frame.audio.zone_sounds = Some(vec![
        entry(0, ZoneSoundName::Song("town".to_owned()), None, Some(silent_song())),
        entry(1, ZoneSoundName::Sound(ObjectId::from_index(3)), Some(HIT.to_owned()), None),
    ]);
    let effect = stage.start_effect(singer_effect());
    let [song, zone_loop] = [0, 1].map(|index| stage.world.resource::<SoundBook>().zone_sounds[index].entity.expect("the zone entry plays"));
    let voices = [song, zone_loop, effect];
    for voice in voices {
        stage.open_sink(voice);
    }
    stage.pass_frame(None, ZONE_FADE);
    assert_eq!(voices.map(|voice| stage.gain(voice)), [ENTRY_VOLUME, ENTRY_VOLUME, 1.0]);
    stage.set_music_volume(SETTING);
    assert_eq!(voices.map(|voice| stage.gain(voice)), [SETTING, ENTRY_VOLUME, 1.0]);
}

#[test]
fn a_legacy_actor_song_takes_the_new_setting_before_its_wall_and_distance_loss() {
    for (answer, distance, loss) in [
        (None, 400.0, (1.0 - 200.0 / 19_800.0) * (200.0 / 400.0)),
        (Some(HIDDEN_ZONE_SHARE), 50.0, 35.0 / 50.0),
        (Some(HIDDEN_ZONE_SHARE), 5000.0, (1.0 - 4900.0 / 9900.0) * (35.0 / 5000.0)),
    ] {
        let mut stage = MusicStage::with_vm_answer(answer);
        let song = stage.start_at_distance(attenuated_song(StreamFade::Legacy, SONG_RADIUS, 0.0), distance);
        stage.set_music_volume(SETTING);
        assert!(close(stage.started_volume(song), SETTING * loss), "wall {answer:?}, distance {distance}, initial gain {}", stage.started_volume(song));
        stage.open_sink(song);
        stage.pass_frame(None, 0.0);
        assert!(close(stage.gain(song), SETTING * loss), "wall {answer:?}, distance {distance}, set before the sink: {}", stage.gain(song));
        stage.set_music_volume(1.0);
        assert!(close(stage.gain(song), loss), "wall {answer:?}, distance {distance}, set while playing: {}", stage.gain(song));
    }
}

#[test]
fn a_nonlegacy_actor_song_mixes_from_its_own_volume_after_the_setting_changes() {
    let mut stage = MusicStage::with_vm_answer(None);
    let song = stage.start_at_distance(attenuated_song(StreamFade::FromVolume, SONG_RADIUS, 0.0), 400.0);
    stage.open_sink(song);
    let own = 0.8 * (0.8 - 200.0 / 19_800.0) * (200.0 / 400.0);
    for volume in [SETTING, 1.0] {
        stage.set_music_volume(volume);
        assert!(close(stage.gain(song), own), "setting {volume}: {}, not {own}", stage.gain(song));
    }
}

#[test]
fn only_a_playing_actor_song_follows_its_owners_pitch_and_the_level_time() {
    fn tune(stage: &mut MusicStage, sound_pitch: u8, dilation: f32) {
        let played = stage.played();
        played.natives.put_word(singer(), p2_unreal::classes::Actor::SoundPitch, u32::from(sound_pitch));
        played.frame.time_dilation = dilation;
    }
    fn mixed_speeds(stage: &mut MusicStage, voices: [Entity; 3]) -> [f32; 3] {
        stage.mix(voices[0], 0.0);
        voices.map(|voice| stage.world.get::<AudioSink>(voice).expect("the voice has a sink").speed())
    }
    let mut stage = MusicStage::with_vm_answer(None);
    stage.load_silence(HIT);
    tune(&mut stage, 96, 1.0);
    let song = stage.start_at_distance(script_song(SONG_HANDLE, Some(singer()), SONG_VOLUME, 0.0), 100.0);
    stage.start(script_song(OTHER_HANDLE, None, SONG_VOLUME, 0.0), None);
    let background = stage.world.resource::<SoundBook>().songs[&OTHER_HANDLE].entity;
    let effect = stage.start_effect(PlayedSound { pitch: PITCH, ..singer_effect() });
    let voices = [song, background, effect];
    for voice in voices {
        let started = stage.world.get::<PlaybackSettings>(voice).expect("the voice has settings").speed;
        assert_eq!(started, PITCH);
        stage.open_sink(voice);
        stage.world.get_mut::<AudioSink>(voice).expect("the voice has a sink").set_speed(started);
    }
    for (sound_pitch, dilation, speed) in [
        (96, 1.0, 1.5), (64, 1.0, 1.0), (64, 0.75, 0.75), (255, 1.0, 2.0), (255, 0.25, 255.0 / 256.0), (16, 1.0, 0.5), (16, 4.0, 1.0), (96, 0.5, 0.75),
    ] {
        tune(&mut stage, sound_pitch, dilation);
        assert_eq!(mixed_speeds(&mut stage, voices), [speed, PITCH, PITCH], "sound pitch {sound_pitch}, level time {dilation}");
    }
    stage.played().actors.get_mut(&singer()).expect("the owner is placed").gone = true;
    tune(&mut stage, 128, 1.0);
    assert_eq!(mixed_speeds(&mut stage, voices), [0.75, PITCH, PITCH], "a song keeps its last pitch once its owner is gone");
}
