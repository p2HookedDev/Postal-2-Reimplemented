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

#[test]
fn an_empty_or_audible_song_forgets_the_muted_one_but_attenuated_music_does_not() {
    const REGULAR: &str = "PlayMusic";
    const ATTENUATED: &str = "PlayMusicAttenuate";
    const MUTED: &str = "Muted";
    const OTHER: &str = "Other";
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    for (native, song, volume, kept) in [(REGULAR, "", 0.5, false), (REGULAR, OTHER, 0.5, false), (ATTENUATED, "", 1.0, true), (ATTENUATED, OTHER, 1.0, true)] {
        let mut vm = Vm::new(&loader);
        vm.add_config("System", p2_package::Ini::parse("[Engine.Engine]\nAudioDevice=ALAudio.ALAudioSubsystem\n[ALAudio.ALAudioSubsystem]\nMusicVolume=0\n"));
        let mut play = |native: &str, song: &str, volume: f32| {
            let handle = vm.call_native(native, None, &mut [Value::Str(song.into()), Value::Float(0.0), Value::Float(volume)]).unwrap();
            let played = vm.take_commands(|command| matches!(command, HostCommand::Music(_))).count();
            (handle != Some(Value::Int(0)), played)
        };
        assert_eq!(play(REGULAR, MUTED, 0.0), (false, 0));
        let audible = native == REGULAR && song == OTHER;
        assert_eq!(play(native, song, volume), (audible, usize::from(audible)), "{native} {song}");
        vm.call_native("ConsoleCommand", None, &mut [Value::Str("set ini:Engine.Engine.AudioDevice MusicVolume 0.5".into())]).unwrap();
        let started: Vec<_> = vm.take_commands(|command| matches!(command, HostCommand::Music(_))).collect();
        assert_eq!(started.len(), usize::from(kept), "{native} {song}");
        assert!(started.iter().all(|command| matches!(command, HostCommand::Music(MusicCommand::Play { song, .. }) if song == MUTED)));
    }
}
