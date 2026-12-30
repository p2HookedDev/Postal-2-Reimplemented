use super::*;

#[test]
fn a_sound_id_splits_into_slot_and_no_override() {
    assert_eq!(sound_id_slot(5 * 16 + 3 * 2 + 1), (3, true));
    assert_eq!(sound_id_slot(7 * 16 + 6 * 2), (6, false));
}

#[test]
fn an_omitted_sound_slot_uses_one_and_an_explicit_zero_stays_zero() {
    let listeners = LocalListeners::new("omitted-sound-slot");
    let clip = Value::Object(Some(listeners.sound));
    let skipped = [clip.clone(), Value::Map, Value::Float(1.0), Value::Bool(true)];
    let explicit = [clip, Value::Byte(0)];
    for (args, expected) in [(&skipped[..1], (1, false)), (&skipped[..], (1, true)), (&explicit[..], (0, false))] {
        for native in [group::Sound::PlaySound, group::Sound::PlayOwnedSound] {
            let heard = heard_sound(&listeners.vm, native, listeners.input.gun, args).unwrap();
            assert_eq!(sound_id_slot(heard.id), expected);
        }
    }
}

#[test]
fn only_a_radius_of_exactly_zero_takes_the_default() {
    assert_eq!([0.0, -0.0, -5.0, 0.5, 300.0].map(sound_radius), [AUDIO_DEFAULT_RADIUS, AUDIO_DEFAULT_RADIUS, -5.0, 0.5, 300.0]);
}

const PITCHES: [f32; 2] = [1.0, 0.25];
const DILATION: f32 = 0.75;
const DILATED: [f32; 2] = [0.75, 0.5];

#[test]
fn a_played_sound_takes_the_dampening_dilation_and_id_of_retail() {
    let mut listeners = LocalListeners::new("played-sound-rules");
    let (gun, pawn) = (listeners.input.gun, listeners.input.pawn);
    listeners.set_dilation(0.25);
    assert!(listeners.vm.store.set(pawn, classes::Pawn::SoundDampening, Value::Float(0.5)));
    assert!(listeners.vm.store.set(gun, classes::Actor::Instigator, Value::Object(Some(pawn))));
    let played = listeners.play(group::Sound::PlaySound, 1.0);
    assert_eq!((played.parameters, played.radius, played.id, played.attenuate), (Vector::new(0.4, 0.0, 0.5), AUDIO_DEFAULT_RADIUS, gun.0 as i32 * 16 + 5, true));
    let owned = listeners.play(group::Sound::PlayOwnedSound, 1.0);
    assert_eq!((owned.parameters.z, owned.attenuate), (1.0, false));
}

#[test]
fn only_sounds_owned_by_a_viewports_player_ignore_time_dilation() {
    let mut listeners = LocalListeners::new("played-sound-owners");
    let Listener { controller, pawn, gun } = listeners.input;
    let (audio_viewport, other_viewport, connection) = (listeners.audio_viewport, listeners.other_viewport, listeners.connection);
    assert!(listeners.vm.store.set(pawn, classes::Pawn::Controller, Value::Object(Some(controller))));
    for (name, host, player, owned) in [
        ("no player", audio_viewport, None, DILATED),
        ("a connection", audio_viewport, Some(connection), DILATED),
        ("another viewport", audio_viewport, Some(other_viewport), PITCHES),
        ("a plain player as the host viewport", connection, Some(connection), PITCHES),
    ] {
        listeners.vm.host.client.viewport = Some(host);
        listeners.set_player_of(controller, player);
        for (owner, expected) in [(None, DILATED), (Some(pawn), owned), (Some(controller), owned)] {
            assert!(listeners.vm.store.set(gun, classes::Actor::Owner, Value::Object(owner)));
            for (dilation, expected) in [(1.0, PITCHES), (DILATION, expected)] {
                listeners.set_dilation(dilation);
                assert_eq!(listeners.pitches(group::Sound::PlaySound), expected, "{name}, owner {owner:?}, dilation {dilation}");
                assert_eq!(listeners.pitches(group::Sound::PlayOwnedSound), PITCHES, "owned: {name}, owner {owner:?}, dilation {dilation}");
            }
        }
    }
}

#[test]
fn a_running_scene_marks_sounds_without_stopping_their_time_dilation() {
    let mut listeners = LocalListeners::new("played-sound-scene");
    let (gun, scene) = (listeners.input.gun, listeners.scene);
    listeners.set_dilation(DILATION);
    for running in [false, true, false] {
        assert!(listeners.vm.store.set(scene, classes::SceneManager::bIsRunning, Value::Bool(running)));
        assert_eq!(listeners.vm.sound_in_scene(Some(gun)), running);
        assert_eq!(listeners.pitches(group::Sound::PlaySound), DILATED, "scene running {running}");
        assert_eq!(listeners.pitches(group::Sound::PlayOwnedSound), PITCHES, "owned in scene {running}");
    }
}

#[test]
fn a_sound_from_what_the_pawn_owns_plays_unpositioned_while_the_view_target_is_empty() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "Owner", PropertyType::Object, 0);
    package.class("Pawn", Some(actor));
    let controller = package.class("PlayerController", Some(actor));
    package.property(controller, "Pawn", PropertyType::Object, 0);
    package.property(controller, "ViewTarget", PropertyType::Object, 0);
    package.class("Sound", None);
    let dir = package.write_to_temp("heard-sound-viewer").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [controller, pawn, gun, sound] = ["PlayerController", "Pawn", "Actor", "Sound"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    vm.store.set(controller, classes::Controller::Pawn, Value::Object(Some(pawn)));
    vm.store.set(gun, classes::Actor::Owner, Value::Object(Some(pawn)));
    vm.set_player(controller).unwrap();
    let args = [Value::Object(Some(gun)), Value::Int(0), Value::Object(Some(sound)), Value::Vector(Vector::ZERO), Value::Vector(Vector::new(1.0, 0.0, 1.0)), Value::Bool(false)];
    client_hear_sound(&mut vm, Some(controller), &args);
    assert_eq!(vm.store.read_or(controller, classes::PlayerController::ViewTarget, None), Some(pawn));
    let played: Vec<_> = vm.take_commands(|command| matches!(command, HostCommand::Sound(_))).collect();
    assert!(matches!(played.as_slice(), [HostCommand::Sound(played)] if !played.attenuate));
}

#[derive(Clone, Copy)]
enum Attenuation {
    UnlessOwned,
    Forced,
}

#[derive(Clone, Copy)]
struct Listener {
    controller: ObjectId,
    pawn: ObjectId,
    gun: ObjectId,
}

struct LocalListeners {
    vm: Vm<std::sync::Arc<p2_package::Loader>>,
    _dir: p2_test_package::TestDir,
    audio_viewport: ObjectId,
    other_viewport: ObjectId,
    connection: ObjectId,
    sound: ObjectId,
    level: ObjectId,
    scene: ObjectId,
    input: Listener,
    second: Listener,
}

impl LocalListeners {
    fn new(tag: &str) -> Self {
        use p2_test_package::{PackageBuilder, PropertyType};
        const PACKAGE: &str = "Fixture";
        const ACTOR: &str = "Actor";
        const PAWN: &str = "Pawn";
        const CONTROLLER: &str = "PlayerController";
        const PLAYER: &str = "Player";
        const VIEWPORT: &str = "Viewport";
        const SOUND: &str = "Sound";
        const LEVEL: &str = "LevelInfo";
        const SCENE: &str = "SceneManager";
        let mut package = PackageBuilder::new(PACKAGE);
        let actor = package.class(ACTOR, None);
        for name in ["Owner", "Instigator"] {
            package.property(actor, name, PropertyType::Object, 0);
        }
        let pawn = package.class(PAWN, Some(actor));
        package.property(pawn, "Controller", PropertyType::Object, 0);
        package.property(pawn, "SoundDampening", PropertyType::Float, 0);
        let level = package.class(LEVEL, Some(actor));
        package.property(level, "TimeDilation", PropertyType::Float, 0);
        let scene = package.class(SCENE, Some(actor));
        package.property(scene, "bIsRunning", PropertyType::Bool, 0);
        let controller = package.class(CONTROLLER, Some(actor));
        for name in [PAWN, PLAYER, "ViewTarget"] {
            package.property(controller, name, PropertyType::Object, 0);
        }
        let player = package.class(PLAYER, None);
        package.property(player, ACTOR, PropertyType::Object, 0);
        package.class(VIEWPORT, Some(player));
        package.class(SOUND, None);
        let dir = p2_test_package::TestDir::new(tag);
        std::fs::write(dir.join(format!("{PACKAGE}.u")), package.bytes()).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let mut spawn = |name: &str| {
            let class = vm.find_class(PACKAGE, name).unwrap();
            vm.new_object(class, None)
        };
        let [audio_viewport, other_viewport, connection, sound, level, scene] = [VIEWPORT, VIEWPORT, PLAYER, SOUND, LEVEL, SCENE].map(&mut spawn);
        let [input, second] = [(); 2].map(|()| Listener { controller: spawn(CONTROLLER), pawn: spawn(PAWN), gun: spawn(ACTOR) });
        for listener in [&input, &second] {
            assert!(vm.store.set(listener.controller, classes::Controller::Pawn, Value::Object(Some(listener.pawn))));
            assert!(vm.store.set(listener.gun, classes::Actor::Owner, Value::Object(Some(listener.pawn))));
        }
        vm.host.client.viewport = Some(audio_viewport);
        vm.set_player(input.controller).unwrap();
        Self { vm, _dir: dir, audio_viewport, other_viewport, connection, sound, level, scene, input, second }
    }

    fn set_dilation(&mut self, dilation: f32) {
        self.vm.level = Some(self.level);
        assert!(self.vm.store.set(self.level, classes::LevelInfo::TimeDilation, Value::Float(dilation)));
    }

    fn play(&self, native: group::Sound, pitch: f32) -> HeardSound {
        let args = [Value::Object(Some(self.sound)), Value::Byte(2), Value::Float(0.8), Value::Bool(true), Value::Float(0.0), Value::Float(pitch)];
        heard_sound(&self.vm, native, self.input.gun, &args).unwrap()
    }

    fn pitches(&self, native: group::Sound) -> [f32; 2] {
        PITCHES.map(|pitch| self.play(native, pitch).parameters.z)
    }

    fn set_player_of(&mut self, controller: ObjectId, player: Option<ObjectId>) {
        assert!(self.vm.store.set(controller, classes::PlayerController::Player, Value::Object(player)));
    }

    fn set_audio_actor(&mut self, controller: ObjectId) {
        assert!(self.vm.store.set(self.audio_viewport, classes::Player::Actor, Value::Object(Some(controller))));
    }

    fn hear(&mut self, receiver: ObjectId, maker: ObjectId, attenuation: Attenuation) -> Vec<bool> {
        let forced = matches!(attenuation, Attenuation::Forced);
        let parameters = Vector::new(1.0, 0.0, 1.0);
        let mut args = [Value::Object(Some(maker)), Value::Int(0), Value::Object(Some(self.sound)), Value::Vector(Vector::ZERO), Value::Vector(parameters), Value::Bool(forced), Value::Bool(true), Value::Bool(false)];
        assert_eq!(self.vm.call_native("ClientHearSound", Some(receiver), &mut args).unwrap(), None);
        self.vm.take_commands(|command| matches!(command, HostCommand::Sound(_))).filter_map(|command| match command {
            HostCommand::Sound(played) => Some(played.attenuate),
            _ => None,
        }).collect()
    }

    fn view_targets(&self) -> [Option<ObjectId>; 2] {
        [&self.input, &self.second].map(|listener| self.vm.store.read_or(listener.controller, classes::PlayerController::ViewTarget, None))
    }
}

#[test]
fn a_second_local_controller_plays_its_sounds_from_the_audio_viewports_view() {
    let mut listeners = LocalListeners::new("heard-sound-second-local");
    let second = listeners.second.controller;
    listeners.set_player_of(second, Some(listeners.other_viewport));
    assert_eq!(listeners.hear(second, listeners.input.gun, Attenuation::UnlessOwned), [false], "the audio viewport's pawn owns the maker");
    assert_eq!(listeners.hear(second, listeners.second.gun, Attenuation::UnlessOwned), [true], "only the receiver's pawn owns the maker");
    assert_eq!(listeners.view_targets(), [Some(listeners.input.pawn), None]);
}

#[test]
fn an_input_controller_plays_sounds_only_while_its_player_is_a_viewport() {
    let mut listeners = LocalListeners::new("heard-sound-stale-input");
    let input = listeners.input.controller;
    listeners.set_audio_actor(listeners.second.controller);
    assert_eq!(listeners.vm.player(), Some(input));
    for (name, player) in [("no player", None), ("a connection", Some(listeners.connection))] {
        listeners.set_player_of(input, player);
        assert!(listeners.hear(input, listeners.input.gun, Attenuation::UnlessOwned).is_empty(), "{name}");
        assert_eq!(listeners.view_targets(), [None, None], "{name}");
    }
    for (name, player) in [("another viewport", listeners.other_viewport), ("the audio viewport", listeners.audio_viewport)] {
        listeners.set_player_of(input, Some(player));
        assert_eq!(listeners.hear(input, listeners.input.gun, Attenuation::UnlessOwned).len(), 1, "{name}");
    }
}

#[test]
fn a_changed_audio_viewport_actor_decides_which_sounds_are_unpositioned() {
    let mut listeners = LocalListeners::new("heard-sound-audio-actor");
    let [input, second] = [listeners.input.controller, listeners.second.controller];
    listeners.set_player_of(second, Some(listeners.audio_viewport));
    listeners.set_audio_actor(second);
    assert_eq!(listeners.vm.player(), Some(input));
    for (name, receiver) in [("input controller", input), ("audio viewport actor", second)] {
        assert_eq!(listeners.hear(receiver, listeners.second.gun, Attenuation::UnlessOwned), [false], "{name}");
        assert_eq!(listeners.hear(receiver, listeners.input.gun, Attenuation::UnlessOwned), [true], "{name}");
        assert_eq!(listeners.view_targets(), [None, Some(listeners.second.pawn)], "{name}");
    }
}

#[test]
fn a_forced_attenuation_leaves_an_empty_view_target_empty() {
    let mut listeners = LocalListeners::new("heard-sound-forced");
    let input = listeners.input.controller;
    assert_eq!(listeners.hear(input, listeners.input.gun, Attenuation::Forced), [true]);
    assert_eq!(listeners.view_targets(), [None, None]);
    assert_eq!(listeners.hear(input, listeners.input.gun, Attenuation::UnlessOwned), [false]);
    assert_eq!(listeners.view_targets(), [Some(listeners.input.pawn), None]);
}

const REGULAR: &str = "PlayMusic";
const ATTENUATED: &str = "PlayMusicAttenuate";
const MUTED: &str = "Muted";
const MUSIC_OFF: &str = "[Engine.Engine]\nAudioDevice=ALAudio.ALAudioSubsystem\n[ALAudio.ALAudioSubsystem]\nMusicVolume=0\n";

#[test]
fn only_an_ordinary_song_that_does_not_start_changes_the_deferred_one() {
    const GOOD: &str = "Good";
    const MISSING: &str = "Missing";
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.add_config("System", p2_package::Ini::parse(MUSIC_OFF));
    vm.options.songs = Some(Box::new(|_, song| {
        assert_ne!(song, MUTED, "a muted song stays unopened");
        (song == GOOD).then(silence)
    }));
    let mut ask = |native: &str, song: &str, override_volume: f32| {
        let mut args = vec![Value::Str(song.into()), Value::Float(0.0)];
        if native == ATTENUATED {
            args.extend([1.0, 0.0, 1.0].map(Value::Float));
        }
        args.push(Value::Float(override_volume));
        let handle = vm.call_native(native, None, &mut args).unwrap();
        let queued: Vec<_> = vm.take_commands(|command| matches!(command, HostCommand::Music(_))).collect();
        (handle, queued)
    };
    for (song, volume, deferred) in [(MUTED, 0.0, Some(MUTED)), ("", 0.0, None), ("", 0.5, None), (MISSING, 0.5, None)] {
        let deferred = HostCommand::Music(MusicCommand::Defer { song: deferred.map(str::to_owned) });
        assert_eq!(ask(REGULAR, song, volume), (Some(Value::Int(0)), vec![deferred]), "{song:?} at {volume}");
        assert_eq!(ask(ATTENUATED, song, volume), (Some(Value::Int(0)), vec![]), "attenuated {song:?} at {volume}");
    }
    for (native, expected_radius) in [(REGULAR, 0.0), (ATTENUATED, AUDIO_DEFAULT_RADIUS)] {
        let (handle, queued) = ask(native, GOOD, 0.5);
        let [HostCommand::Music(MusicCommand::Play { handle: started, radius, .. })] = queued.as_slice() else { panic!("{native}: {queued:?}") };
        assert_eq!((handle, *radius), (Some(Value::Int(*started)), expected_radius), "{native}");
    }
}

fn silence() -> crate::SongData {
    crate::SongData { bytes: std::sync::Arc::from([]), channels: std::num::NonZeroU16::MIN }
}

fn songs_started(vm: &mut Vm<&p2_package::Loader>) -> usize {
    vm.take_commands(|command| matches!(command, HostCommand::Music(MusicCommand::Play { .. }))).count()
}

fn ask_for_song(vm: &mut Vm<&p2_package::Loader>, native: &str, song: &str, volume: f32) -> (i32, usize) {
    let answer = vm.call_native(native, None, &mut [Value::Str(song.into()), Value::Float(0.0), Value::Float(volume)]).unwrap();
    let Some(Value::Int(handle)) = answer else { panic!("{native} {song}: {answer:?}") };
    (handle, songs_started(vm))
}

#[test]
fn a_song_that_does_not_open_starts_nothing_and_takes_no_handle() {
    const GOOD: &str = "Good";
    const MISSING: &str = "Missing";
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    for native in [REGULAR, ATTENUATED] {
        let mut vm = Vm::new(&loader);
        vm.options.songs = Some(Box::new(|_, song| (song == GOOD).then(silence)));
        let (first, started) = ask_for_song(&mut vm, native, GOOD, 0.5);
        assert!(first > 0 && started == 1, "{native}: handle {first}, {started} started");
        assert_eq!(ask_for_song(&mut vm, native, MISSING, 0.5), (0, 0), "{native}");
        assert_eq!(ask_for_song(&mut vm, native, GOOD, 0.5), (first + 1, 1), "{native}");

        vm.options.songs = Some(Box::new(|_, _| None));
        assert_eq!(ask_for_song(&mut vm, native, GOOD, 0.5), (0, 0), "{native} with sound disabled");
        vm.options.songs = Some(Box::new(|_, _| Some(silence())));
        assert_eq!(ask_for_song(&mut vm, native, GOOD, 0.5), (first + 2, 1), "{native}");
    }
}
