use super::*;
use std::sync::Arc;
use p2_package::Loader;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use Value::{Bool, Int, Str};

const TEXTURE: &str = "MovieTexture";
const HUD: &str = "HUD";
const INITIALIZE: &str = "InitializeMovie";
const PLAY: &str = "Play";
const PAUSE: &str = "Pause";
const END: &str = "StopAtEnd";
const STOP: &str = "StopNow";
const RETURN: &str = "ReturnValue";
const START: &str = "PlayMovieDirect";
const QUERIES: [(&str, Ty); 4] = [("IsPlaying", Ty::Bool), ("IsPaused", Ty::Bool), ("GetWidth", Ty::Int), ("GetHeight", Ty::Int)];
const FIRST: &str = "First.roq";
const SECOND: &str = "Second.roq";
const RUNNING: bool = true;
const ENDED: bool = false;

fn movie_fixture(tag: &str) -> (Vm<Arc<Loader>>, ObjectId, ObjectId) {
    let mut p = PackageBuilder::new(ENGINE);
    let movie = p.class(MOVIE_CLASS, None);
    let texture = p.class(TEXTURE, None);
    p.property(texture, MOVIE_PROPERTY, Ty::Object, 0);
    p.property(texture, "MovieFilename", Ty::Str, 0);
    p.property(texture, "FrameRate", Ty::Int, 0);
    let hud = p.class(HUD, None);
    let direct = p.property(hud, MOVIE_PROPERTY, Ty::Object, 0);
    p.property(hud, "TextureMovie", Ty::Object, 0);
    let play = p.native_function(movie, PLAY, 0);
    for (name, ty) in [("File", Ty::Str), ("UseSound", Ty::Bool), ("LoopMovie", Ty::Bool)] {
        p.property(play, name, ty, CPF_PARM);
    }
    let start = p.function(hud, START, 0);
    let input = p.property(start, "Filename", Ty::Str, CPF_PARM);
    p.script(start, Script::new().token(Token::Context).token(Token::InstanceVariable).object(direct)
        .word(13).byte(0).token(Token::FinalFunction).object(play).token(Token::LocalVariable).object(input)
        .token(Token::True).token(Token::True).token(Token::EndFunctionParms).return_void());
    for (name, ty) in QUERIES {
        let native = p.native_function(movie, name, 0);
        p.property(native, RETURN, ty, CPF_PARM | CPF_RETURN_PARM);
        let f = p.function(hud, &format!("Read{name}"), 0);
        p.property(f, RETURN, ty, CPF_PARM | CPF_RETURN_PARM);
        p.script(f, Script::new().token(Token::Return).token(Token::Context).token(Token::InstanceVariable).object(direct)
            .word(6).byte(4).token(Token::FinalFunction).object(native).token(Token::EndFunctionParms));
    }
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class(ENGINE, HUD).unwrap();
    let hud = vm.new_object(class, None);
    vm.construct_hud_movies(hud).unwrap();
    let movie = vm.store.read_or(hud, classes::HUD::Movie, None).unwrap();
    (vm, hud, movie)
}

fn check_queries(vm: &mut Vm<Arc<Loader>>, hud: ObjectId, movie: ObjectId, expected: Option<[Value; 4]>) {
    let class = vm.store.object(hud).class.unwrap();
    let values = expected.clone().unwrap_or([Bool(false), Bool(false), Int(0), Int(0)]);
    for ((name, _), value) in QUERIES.into_iter().zip(values) {
        let result = vm.call_native(name, Some(movie), &mut []).unwrap();
        assert_eq!(result, expected.as_ref().map(|_| value.clone()), "{name}");
        let query = vm.find_function(class, &format!("Read{name}")).unwrap().unwrap();
        assert_eq!(vm.call(&query, Some(hud), class, []).unwrap(), Some(value), "{name}");
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn movie_queries_distinguish_an_unwritten_result_from_a_stopped_player() {
    let (mut vm, hud, movie) = movie_fixture("movie-query");
    let class = vm.store.object(hud).class.unwrap();
    let direct = vm.find_function(class, START).unwrap().unwrap();
    for mode in [crate::FunctionProfiling::Off, crate::FunctionProfiling::On] {
        vm.profile_functions(mode);
        assert_eq!(vm.call_native(PAUSE, Some(movie), &mut [Bool(true)]).unwrap(), None);
        for name in [END, STOP] {
            assert_eq!(vm.call_native(name, Some(movie), &mut []).unwrap(), None);
        }
        assert!(vm.movie(movie).is_none());
        check_queries(&mut vm, hud, movie, None);
        assert_eq!(vm.call(&direct, Some(hud), class, [Str(FIRST.into())]).unwrap(), None);
        let state = vm.movie(movie).unwrap();
        assert_eq!(state.file, FIRST);
        assert_eq!(state.frame_rate, 30);
        assert!(state.use_sound && state.looping && state.playing && !state.paused);
        vm.set_movie_status(movie, state.plays, 640, 360, RUNNING);
        assert_eq!(vm.call_native(PAUSE, Some(movie), &mut [Bool(true)]).unwrap(), None);
        check_queries(&mut vm, hud, movie, Some([Bool(true), Bool(true), Int(640), Int(360)]));
        assert_eq!(vm.call_native(END, Some(movie), &mut []).unwrap(), None);
        assert!(!vm.movie(movie).unwrap().looping);
        assert_eq!(vm.call_native(PAUSE, Some(movie), &mut [Bool(false)]).unwrap(), None);
        check_queries(&mut vm, hud, movie, Some([Bool(true), Bool(false), Int(640), Int(360)]));
        assert_eq!(vm.call_native(STOP, Some(movie), &mut []).unwrap(), None);
        check_queries(&mut vm, hud, movie, Some([Bool(false), Bool(false), Int(640), Int(360)]));
        vm.release_hud_movies(hud);
    }
}

#[test]
fn replay_discards_the_old_players_size_and_pause() {
    let (mut vm, hud, movie) = movie_fixture("movie-replay");
    let mut args = [Str(FIRST.into()), Bool(false), Bool(true)];
    assert_eq!(vm.call_native(PLAY, Some(movie), &mut args).unwrap(), None);
    vm.set_movie_status(movie, 1, 320, 240, RUNNING);
    vm.call_native(PAUSE, Some(movie), &mut [Bool(true)]).unwrap();
    let mut args = [Str(SECOND.into()), Bool(true), Bool(false), Int(24)];
    assert_eq!(vm.call_native(PLAY, Some(movie), &mut args).unwrap(), None);
    let state = vm.movie(movie).unwrap();
    assert_eq!((state.plays, state.frame_rate), (2, 24));
    assert_eq!(state.file, SECOND);
    assert!(state.use_sound && !state.looping);
    check_queries(&mut vm, hud, movie, Some([Bool(true), Bool(false), Int(0), Int(0)]));
    vm.set_movie_status(movie, 2, 0, 0, ENDED);
    check_queries(&mut vm, hud, movie, Some([Bool(false), Bool(false), Int(0), Int(0)]));
}

#[test]
fn a_status_belongs_to_the_play_request_even_when_the_movie_is_reused() {
    let (mut vm, hud, _) = movie_fixture("movie-late-report");
    let texture = vm.store.read_or(hud, classes::HUD::TextureMovie, None).unwrap();
    let movie = vm.store.read_or(texture, classes::MovieTexture::Movie, None).unwrap();
    assert!(vm.store.set(hud, classes::HUD::Movie, Value::Object(Some(movie))));
    assert!(vm.store.set(texture, classes::MovieTexture::MovieFilename, Str(FIRST.into())));
    for _ in 0..2 {
        vm.call_native(INITIALIZE, Some(texture), &mut []).unwrap();
    }
    vm.set_movie_status(movie, 1, 320, 256, ENDED);
    check_queries(&mut vm, hud, movie, Some([Bool(true), Bool(false), Int(0), Int(0)]));
    vm.set_movie_status(movie, 2, 512, 256, RUNNING);
    vm.set_movie_status(movie, 1, 640, 480, RUNNING);
    check_queries(&mut vm, hud, movie, Some([Bool(true), Bool(false), Int(512), Int(256)]));
    vm.call_native(STOP, Some(movie), &mut []).unwrap();
    vm.set_movie_status(movie, 2, 512, 256, RUNNING);
    check_queries(&mut vm, hud, movie, Some([Bool(false), Bool(false), Int(512), Int(256)]));
}

#[test]
fn texture_initialization_reuses_the_movie_and_direct_play_replaces_the_request() {
    let (mut vm, hud, direct) = movie_fixture("movie-texture");
    let texture = vm.store.read_or(hud, classes::HUD::TextureMovie, None).unwrap();
    let movie = vm.store.read_or(texture, classes::MovieTexture::Movie, None).unwrap();
    assert_ne!(direct, movie);
    assert!(vm.store.set(texture, classes::MovieTexture::MovieFilename, Str(FIRST.into())));
    assert!(vm.store.set(texture, classes::MovieTexture::FrameRate, Int(15)));
    assert_eq!(vm.call_native(INITIALIZE, Some(texture), &mut []).unwrap(), None);
    assert_eq!(vm.movie_textures().collect::<Vec<_>>(), [(texture, movie)]);
    let state = vm.movie(movie).unwrap();
    assert_eq!((state.frame_rate, state.plays), (15, 1));
    assert_eq!(state.file, FIRST);
    assert!(state.needs_power_of_two && !state.use_sound && state.looping && state.playing);
    vm.set_movie_status(movie, 1, 320, 240, ENDED);
    assert!(!vm.movie(movie).unwrap().playing);
    let mut args = [Str(SECOND.into()), Bool(false), Bool(false)];
    assert_eq!(vm.call_native(PLAY, Some(movie), &mut args).unwrap(), None);
    assert_eq!(vm.movie(movie).unwrap(), &MovieState { file: SECOND.into(), plays: 2, frame_rate: 30, playing: true, ..MovieState::default() });
    assert!(vm.movie(direct).is_none());
    vm.release_hud_movies(hud);
    vm.set_movie_status(movie, 2, 320, 240, RUNNING);
    assert!(vm.movie(movie).is_none());
    let class = vm.find_class(ENGINE, TEXTURE).unwrap();
    let other = vm.new_object(class, None);
    assert_eq!(vm.call_native(INITIALIZE, Some(other), &mut []).unwrap(), None);
    let created = vm.store.read_or(other, classes::MovieTexture::Movie, None).unwrap();
    assert_ne!(created, movie);
    assert!(vm.store.is_a(created, Kind::Movie));
    assert!(!vm.movie(created).unwrap().playing);
}
