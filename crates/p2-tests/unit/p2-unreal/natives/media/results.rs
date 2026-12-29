use super::*;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use Value::{Bool, Float, Int, Object, Str};

const PACKAGE: &str = "Fixture";
const ACTOR: &str = "Actor";
const MUSIC: &str = "PlayMusic";
const POSITIONAL: &str = "PlayMusicAttenuate";
const SONG: &str = "TestSong";

fn audio_fixture(p: PackageBuilder, tag: &str, name: &str) -> (Vm<std::sync::Arc<p2_package::Loader>>, crate::ClassId, ObjectId) {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class(PACKAGE, name).unwrap();
    let receiver = vm.new_object(class, None);
    (vm, class, receiver)
}

#[test]
fn music_wrappers_forward_handles_and_keep_a_skipped_pause_before_legacy() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    for property in ["TransientSoundVolume", "TransientSoundRadius"] {
        p.property(actor, property, Ty::Float, 0);
    }
    for name in [MUSIC, POSITIONAL] {
        let native = p.native_function(actor, name, 0);
        let mut params = vec![Ty::Str, Ty::Float];
        if name == POSITIONAL {
            params.extend([Ty::Float; 3]);
        }
        params.extend([Ty::Float, Ty::Bool]);
        if name == POSITIONAL {
            params.push(Ty::Bool);
        }
        for (i, ty) in params.into_iter().enumerate() {
            let flags = if i < 2 { CPF_PARM } else { CPF_PARM | CPF_OPTIONAL_PARM };
            p.property(native, &format!("Arg{i}"), ty, flags);
        }
        p.property(native, "ReturnValue", Ty::Int, CPF_PARM | CPF_RETURN_PARM);
        let wrapper = p.function(actor, &format!("{name}Ext"), 0);
        let song = p.property(wrapper, "Song", Ty::Str, CPF_PARM);
        let mut code = Script::new().token(Token::Return).token(Token::FinalFunction).object(native)
            .token(Token::LocalVariable).object(song).token(Token::FloatConst).int(0.25_f32.to_bits() as i32);
        if name == POSITIONAL {
            for value in [0.5_f32, 240.0, 1.25] {
                code = code.token(Token::FloatConst).int(value.to_bits() as i32);
            }
        }
        code = code.token(Token::FloatConst).int(0.5_f32.to_bits() as i32);
        if name == POSITIONAL {
            code = code.token(Token::Nothing);
        }
        p.script(wrapper, code.token(Token::False).token(Token::EndFunctionParms));
    }
    let (mut vm, class, maker) = audio_fixture(p, "music-results", ACTOR);
    for name in [MUSIC, POSITIONAL] {
        let f = vm.find_function(class, &format!("{name}Ext")).unwrap().unwrap();
        assert_eq!(vm.call(&f, Some(maker), class, [Str("".into())]).unwrap(), Some(Int(0)));
        assert!(vm.host.commands.is_empty());
        let Some(Int(handle)) = vm.call(&f, Some(maker), class, [Str(SONG.into())]).unwrap() else { panic!() };
        assert!(handle > 0);
        let spatial = name == POSITIONAL;
        let play = MusicCommand::Play {
            handle, song: SONG.into(), actor: spatial.then_some(maker), fade_in: 0.25,
            volume: if spatial { 0.25 } else { 0.5 }, radius: if spatial { 240.0 } else { 0.0 },
            pitch: if spatial { 1.25 } else { 1.0 }, legacy: !spatial, in_scene: false, allow_pause: spatial,
        };
        assert_eq!(vm.call_native("StopMusic", Some(maker), &mut [Int(handle), Float(0.75)]).unwrap(), None);
        let stop = MusicCommand::Stop { handle, fade_out: 0.75 };
        assert_eq!(std::mem::take(&mut vm.host.commands), [HostCommand::Music(play), HostCommand::Music(stop)]);
    }
    vm.store.set(maker, classes::Actor::TransientSoundVolume, Float(0.75));
    vm.store.set(maker, classes::Actor::TransientSoundRadius, Float(320.0));
    for name in [MUSIC, POSITIONAL] {
        let mut args = [Str(SONG.into()), Float(0.0)];
        let Some(Int(handle)) = vm.call_native(name, Some(maker), &mut args).unwrap() else { panic!() };
        let Some(HostCommand::Music(MusicCommand::Play { handle: queued, volume, radius, pitch, legacy, allow_pause, .. })) = vm.host.commands.pop() else { panic!() };
        assert_eq!(handle, queued);
        assert!(handle > 0 && legacy && allow_pause);
        let expected = if name == POSITIONAL { (0.75, 320.0) } else { (1.0, 0.0) };
        assert_eq!((volume, radius), expected);
        assert_eq!(pitch, 1.0);
    }
    assert_eq!(vm.call_native("StopAllMusic", Some(maker), &mut [Float(0.5)]).unwrap(), None);
    assert_eq!(vm.host.commands, [HostCommand::Music(MusicCommand::StopAll { fade_out: 0.5 })]);
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn absent_sounds_have_zero_duration_and_queue_no_playback() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let player = "PlayerController";
    p.class(player, Some(actor));
    let (mut vm, _, listener) = audio_fixture(p, "sound-results", player);
    vm.set_player(listener).unwrap();
    for name in ["PlaySound", "PlayOwnedSound", "PlayFlashbangSound"] {
        assert_eq!(vm.call_native(name, Some(listener), &mut [Object(None)]).unwrap(), None, "{name}");
    }
    let zero = Value::Vector(Vector::ZERO);
    let mut args = [Object(None), Int(0), Object(None), zero.clone(), zero, Bool(false), Bool(true), Bool(false)];
    assert_eq!(vm.call_native("ClientHearSound", Some(listener), &mut args).unwrap(), None);
    assert_eq!(vm.call_native("GetSoundDuration", Some(listener), &mut [Object(None)]).unwrap(), Some(Float(0.0)));
    assert!(vm.host.commands.is_empty());
    assert!(vm.diagnostics.missing_natives.is_empty());
}
