use super::*;

#[test]
fn a_sound_id_splits_into_slot_and_no_override() {
    assert_eq!(sound_id_slot(5 * 16 + 3 * 2 + 1), (3, true));
    assert_eq!(sound_id_slot(7 * 16 + 6 * 2), (6, false));
}

#[test]
fn only_a_radius_of_exactly_zero_takes_the_default() {
    assert_eq!([0.0, -0.0, -5.0, 0.5, 300.0].map(sound_radius), [AUDIO_DEFAULT_RADIUS, AUDIO_DEFAULT_RADIUS, -5.0, 0.5, 300.0]);
}

#[test]
fn a_played_sound_takes_the_dampening_dilation_and_id_of_retail() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    for (name, ty) in [("Owner", PropertyType::Object), ("Instigator", PropertyType::Object), ("TransientSoundVolume", PropertyType::Float), ("TransientSoundRadius", PropertyType::Float)] {
        package.property(actor, name, ty, 0);
    }
    let pawn = package.class("Pawn", Some(actor));
    package.property(pawn, "SoundDampening", PropertyType::Float, 0);
    package.property(pawn, "Controller", PropertyType::Object, 0);
    let controller = package.class("PlayerController", Some(actor));
    package.property(controller, "Player", PropertyType::Object, 0);
    let level = package.class("LevelInfo", Some(actor));
    package.property(level, "TimeDilation", PropertyType::Float, 0);
    package.class("Sound", None);
    let dir = package.write_to_temp("played-sound-rules").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [maker, pawn, controller, level, sound] = ["Actor", "Pawn", "PlayerController", "LevelInfo", "Sound"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    vm.level = Some(level);
    vm.store.set(level, classes::LevelInfo::TimeDilation, Value::Float(0.25));
    vm.store.set(pawn, classes::Pawn::SoundDampening, Value::Float(0.5));
    vm.store.set(maker, classes::Actor::Instigator, Value::Object(Some(pawn)));
    vm.store.set(maker, classes::Actor::Owner, Value::Object(Some(pawn)));
    let args = [Value::Object(Some(sound)), Value::Byte(2), Value::Float(0.8), Value::Bool(true), Value::Float(0.0), Value::Float(1.0)];
    let heard = |vm: &Vm<std::sync::Arc<p2_package::Loader>>, native: group::Sound| heard_sound(vm, native, maker, &args).unwrap();
    let played = heard(&vm, group::Sound::PlaySound);
    assert_eq!((played.parameters, played.radius, played.id, played.attenuate), (Vector::new(0.4, 0.0, 0.5), AUDIO_DEFAULT_RADIUS, maker.0 as i32 * 16 + 5, true));
    let owned = heard(&vm, group::Sound::PlayOwnedSound);
    assert_eq!((owned.parameters.z, owned.attenuate), (1.0, false));
    vm.store.set(pawn, classes::Pawn::Controller, Value::Object(Some(controller)));
    vm.store.set(controller, classes::PlayerController::Player, Value::Object(Some(controller)));
    assert_eq!(heard(&vm, group::Sound::PlaySound).parameters.z, 1.0);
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
        let mut package = PackageBuilder::new(PACKAGE);
        let actor = package.class(ACTOR, None);
        package.property(actor, "Owner", PropertyType::Object, 0);
        package.class(PAWN, Some(actor));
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
        let [audio_viewport, other_viewport, connection, sound] = [VIEWPORT, VIEWPORT, PLAYER, SOUND].map(&mut spawn);
        let [input, second] = [(); 2].map(|()| Listener { controller: spawn(CONTROLLER), pawn: spawn(PAWN), gun: spawn(ACTOR) });
        for listener in [&input, &second] {
            assert!(vm.store.set(listener.controller, classes::Controller::Pawn, Value::Object(Some(listener.pawn))));
            assert!(vm.store.set(listener.gun, classes::Actor::Owner, Value::Object(Some(listener.pawn))));
        }
        vm.host.client.viewport = Some(audio_viewport);
        vm.set_player(input.controller).unwrap();
        Self { vm, _dir: dir, audio_viewport, other_viewport, connection, sound, input, second }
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
const SET_MUSIC_VOLUME: &str = "set ini:Engine.Engine.AudioDevice MusicVolume";

#[test]
fn an_empty_or_audible_song_forgets_the_muted_one_but_attenuated_music_does_not() {
    const OTHER: &str = "Other";
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    for (native, song, volume, kept) in [(REGULAR, "", 0.5, false), (REGULAR, OTHER, 0.5, false), (ATTENUATED, "", 1.0, true), (ATTENUATED, OTHER, 1.0, true)] {
        let mut vm = Vm::new(&loader);
        vm.add_config("System", p2_package::Ini::parse(MUSIC_OFF));
        let mut play = |native: &str, song: &str, volume: f32| {
            let handle = vm.call_native(native, None, &mut [Value::Str(song.into()), Value::Float(0.0), Value::Float(volume)]).unwrap();
            let played = vm.take_commands(|command| matches!(command, HostCommand::Music(_))).count();
            (handle != Some(Value::Int(0)), played)
        };
        assert_eq!(play(REGULAR, MUTED, 0.0), (false, 0));
        let audible = native == REGULAR && song == OTHER;
        assert_eq!(play(native, song, volume), (audible, usize::from(audible)), "{native} {song}");
        vm.call_native("ConsoleCommand", None, &mut [Value::Str(format!("{SET_MUSIC_VOLUME} 0.5").into())]).unwrap();
        let started: Vec<_> = vm.take_commands(|command| matches!(command, HostCommand::Music(_))).collect();
        let Some((HostCommand::Music(MusicCommand::SetVolume { volume: 0.5 }), started)) = started.split_last() else { panic!("{started:?}") };
        assert_eq!(started.len(), usize::from(kept), "{native} {song}");
        assert!(started.iter().all(|command| matches!(command, HostCommand::Music(MusicCommand::Play { song, .. }) if song == MUTED)));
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

#[test]
fn a_muted_song_is_opened_once_when_music_is_turned_up_even_if_it_fails() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    for found in [false, true] {
        let mut vm = Vm::new(&loader);
        vm.add_config("System", p2_package::Ini::parse(MUSIC_OFF));
        let opened = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&opened);
        vm.options.songs = Some(Box::new(move |_, song| {
            assert_eq!(song, MUTED);
            count.fetch_add(1, Ordering::Relaxed);
            found.then(silence)
        }));
        for native in [REGULAR, ATTENUATED] {
            assert_eq!(ask_for_song(&mut vm, native, MUTED, 0.0), (0, 0), "{native}");
        }
        assert_eq!(opened.load(Ordering::Relaxed), 0, "a muted song stays unopened");
        for (volume, started) in [(0.5, usize::from(found)), (0.7, 0)] {
            vm.call_native("ConsoleCommand", None, &mut [Value::Str(format!("{SET_MUSIC_VOLUME} {volume}").into())]).unwrap();
            assert_eq!((songs_started(&mut vm), opened.load(Ordering::Relaxed)), (started, 1), "found {found}, volume {volume}");
        }
    }
}
