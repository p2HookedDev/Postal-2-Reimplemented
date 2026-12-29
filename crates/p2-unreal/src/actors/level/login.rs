use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_OUT_PARM, CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use crate::classes::{Actor, GameInfo, LevelInfo, Player, PlayerController};
use crate::enums::ENetRole;
use crate::show::{PLAYER_REND_MAP, PLAYER_SHOW_FLAGS};
use crate::{FunctionProfiling, HostCommand, TravelUrl, Value, Vm};

const PACKAGE: &str = "Fixture";
const LEVEL: &str = "LevelInfo";
const GAME: &str = "GameInfo";
const CONTROLLER: &str = "PlayerController";
const PLAYER: &str = "Player";
const EXISTING: &str = "Existing";
const INPUT_FLAGS: &str = "InputFlags";
const INPUT_MODE: &str = "InputMode";
const POST_FLAGS: &str = "PostFlags";
const POST_MODE: &str = "PostMode";
const OPTIONS: &str = "Options";
const ACTOR: &str = "Actor";
const RETURN: &str = "ReturnValue";
const ERROR: &str = "Error";
const PHASE: &str = "Phase";
const NAME: &str = "Name";
const POST_LOAD: &str = "PostLoadGame";
const LOGIN_OPTIONS: &str = "LoginOptions";
const POST_OPTIONS: &str = "PostOptions";
const LOGIN_PORTAL: &str = "LoginPortal";
const LOGIN_MAPS: [&str; 2] = ["MapAtLogin", "MapAtPostLogin"];

fn login_fixture() -> Arc<Loader> {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let level = p.class(LEVEL, Some(actor));
    p.object(level, "MapLevel");
    p.property(level, "bBegunPlay", Ty::Bool, 0);
    p.property(level, "Game", Ty::Object, 0);
    let player = p.class(PLAYER, None);
    p.property(player, ACTOR, Ty::Object, 0);
    let controller = p.class(CONTROLLER, Some(actor));
    p.property(controller, PLAYER, Ty::Object, 0);
    p.property(controller, "Role", Ty::Byte, 0);
    p.property(controller, "RemoteRole", Ty::Byte, 0);
    let flags = p.int_property(controller, "ShowFlags", 0);
    let mode = p.int_property(controller, "RendMap", 0);
    let init = p.function(controller, "InitInputSystem", FUNC_EVENT);
    let mut setup = Script::new();
    for (name, field, value) in [(INPUT_FLAGS, flags, 7), (INPUT_MODE, mode, 2)] {
        let seen = p.int_property(controller, name, 0);
        setup = setup.token(Token::Let).token(Token::InstanceVariable).object(seen)
            .token(Token::InstanceVariable).object(field)
            .token(Token::Let).token(Token::InstanceVariable).object(field).token(Token::IntConstByte).byte(value);
    }
    p.script(init, setup.return_void());

    let game = p.class(GAME, Some(actor));
    let get = p.native_function(actor, "GetURLMap", 547);
    p.property(get, RETURN, Ty::Str, CPF_PARM | CPF_RETURN_PARM);
    let update = p.native_function(controller, "UpdateURL", 0);
    p.property(update, "Option", Ty::Str, CPF_PARM);
    p.property(update, "NewValue", Ty::Str, CPF_PARM);
    p.property(update, "SaveDefault", Ty::Bool, CPF_PARM);
    let callback = |p: &mut PackageBuilder, stage: &str| {
        let seen = p.property(game, &format!("MapAt{stage}"), Ty::Str, 0);
        let body = Script::new().token(Token::Let).token(Token::InstanceVariable).object(seen)
            .byte(0x62).byte(35).token(Token::EndFunctionParms)
            .token(Token::FinalFunction).object(update).ascii(PHASE).ascii(stage)
            .token(if stage == POST_LOAD { Token::True } else { Token::False }).token(Token::EndFunctionParms);
        (p.function(game, stage, FUNC_EVENT), body)
    };
    for event in [POST_LOAD, "DetailChange"] {
        let (function, body) = callback(&mut p, event);
        p.script(function, body.return_void());
    }
    let (init, setup) = callback(&mut p, "InitGame");
    let out = p.property(init, OPTIONS, Ty::Str, CPF_PARM | CPF_OUT_PARM);
    p.property(init, ERROR, Ty::Str, CPF_PARM | CPF_OUT_PARM);
    p.script(init, setup.token(Token::Let).token(Token::LocalVariable).object(out).ascii("?Team=Blue").return_void());
    p.property(game, "bIsSingleplayer", Ty::Bool, 0);
    let existing = p.property(game, EXISTING, Ty::Object, 0);
    let record = |p: &mut PackageBuilder, body: Script, function, param: &str, field: &str| {
        let local = p.property(function, param, Ty::Str, CPF_PARM);
        let seen = p.property(game, field, Ty::Str, 0);
        body.token(Token::Let).token(Token::InstanceVariable).object(seen).token(Token::LocalVariable).object(local)
    };
    let (login, body) = callback(&mut p, "Login");
    let body = record(&mut p, body, login, "Portal", LOGIN_PORTAL);
    let body = record(&mut p, body, login, OPTIONS, LOGIN_OPTIONS);
    p.property(login, ERROR, Ty::Str, CPF_PARM | CPF_OUT_PARM);
    p.property(login, RETURN, Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    p.script(login, body.token(Token::Return).token(Token::InstanceVariable).object(existing));
    let (post, body) = callback(&mut p, "PostLogin");
    let new_player = p.property(post, "NewPlayer", Ty::Object, CPF_PARM);
    let mut inspect = record(&mut p, body, post, OPTIONS, POST_OPTIONS);
    for (name, field) in [(POST_FLAGS, flags), (POST_MODE, mode)] {
        let seen = p.int_property(game, name, 0);
        inspect = inspect.token(Token::Let).token(Token::InstanceVariable).object(seen)
            .token(Token::Context).token(Token::LocalVariable).object(new_player)
            .word(5).byte(4).token(Token::InstanceVariable).object(field);
    }
    p.script(post, inspect.return_void());

    let dir = p.write_to_temp("login-view-order").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Arc::new(loader)
}

#[test]
fn local_login_observes_the_load_boundary_and_initializes_the_view_before_post_login() {
    let loader = login_fixture();
    let map = loader.loaded_id(PACKAGE).unwrap();
    let section = crate::util_natives::DEFAULT_PLAYER_SECTION;
    let input = "Fixture?Name=Player?Team=Red?Class=Mod.Pawn?Voice=Voice1?Face=Face1?Skin=A?OverrideClass=Mod.Other?Menu=Mod?Extra=Ignored#Door";
    let mut target = TravelUrl::parse(input);
    target.options[1] = "Team=Blue".to_owned();
    for (fresh, single, profiling) in [(true, false, FunctionProfiling::Off), (false, false, FunctionProfiling::On), (false, true, FunctionProfiling::Off)] {
        let mut vm = Vm::new(Arc::clone(&loader));
        vm.profile_functions(profiling);
        vm.add_config(crate::config::USER, p2_package::Ini::default());
        let [controller, viewport] = [CONTROLLER, PLAYER].map(|name| {
            let class = vm.find_class(PACKAGE, name).unwrap();
            vm.new_object(class, None)
        });
        vm.host.client.viewport = (!fresh).then_some(viewport);
        vm.last_url = TravelUrl::parse("Entry?Name=Previous#Menu");
        let class = vm.find_class(PACKAGE, GAME).unwrap();
        let errors = vm.begin_play(map, class, input).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        let game = vm.store.read_or(vm.level().unwrap(), LevelInfo::Game, None).unwrap();
        assert_eq!(vm.store.get(game, "MapAtInitGame"), Some(Value::Str("Entry".into())));
        assert!(vm.last_url.has_option("Phase=InitGame"));
        assert_eq!(vm.level_url.text(), input);
        assert!(vm.store.set(game, EXISTING, Value::Object(Some(controller))));
        assert!(vm.store.set(controller, PlayerController::ShowFlags, Value::Int(123)));
        assert!(vm.store.set(controller, PlayerController::RendMap, Value::Int(4)));
        if fresh {
            assert!(vm.finish_load().is_empty());
            assert_eq!(vm.last_url, target);
            vm.host.client.viewport = Some(viewport);
        }
        assert_eq!(vm.login("").unwrap(), Some((controller, None)));
        let expected = if fresh { &vm.level_url } else { &target };
        for field in [LOGIN_OPTIONS, POST_OPTIONS] {
            assert_eq!(vm.store.get(game, field), Some(Value::Str(expected.options_text().into())));
        }
        assert_eq!(vm.store.get(game, LOGIN_PORTAL), Some(Value::Str("Door".into())));
        for event in LOGIN_MAPS {
            assert_eq!(vm.store.get(game, event), Some(Value::Str(if fresh { PACKAGE } else { "Entry" }.into())));
        }
        assert!(vm.last_url.has_option("Phase=PostLogin"));
        assert_eq!(vm.last_url.map, if fresh { PACKAGE } else { "Entry" });
        if !fresh {
            assert!(vm.take_changed_configs().is_empty());
            assert!(vm.finish_load().is_empty());
            assert_eq!(vm.last_url, target);
        }
        assert_eq!(vm.store.get(game, "MapAtDetailChange"), Some(Value::Str("Entry".into())));
        let changes = vm.take_changed_configs();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].written.section(section).len(), 7);
        for option in &target.options[..7] {
            let (key, value) = option.split_once('=').unwrap();
            assert_eq!(changes[0].written.get(section, key), Some(value));
        }
        assert_eq!(vm.store.read_or(viewport, Player::Actor, None), Some(controller));
        assert_eq!(vm.store.read_or(controller, PlayerController::Player, None), Some(viewport));
        assert_eq!(vm.store.read_or(controller, INPUT_FLAGS, -1), 123);
        assert_eq!(vm.store.read_or(controller, INPUT_MODE, -1), 4);
        assert_eq!(vm.store.get(controller, Actor::Role), Some(Value::Byte(ENetRole::Authority as u8)));
        assert_eq!(vm.store.get(controller, Actor::RemoteRole), Some(Value::Byte(ENetRole::SimulatedProxy as u8)));
        assert_eq!(vm.store.read_or(game, POST_FLAGS, -1), PLAYER_SHOW_FLAGS.cast_signed());
        assert_eq!(vm.store.read_or(game, POST_MODE, -1), PLAYER_REND_MAP);

        assert!(vm.store.set(game, GameInfo::bIsSingleplayer, Value::Bool(single)));
        assert!(vm.save_game(1).unwrap());
        let Some(HostCommand::SaveGame { save, .. }) = vm.host.commands.pop() else { panic!() };
        vm.leave_level("?load=1").unwrap();
        vm.last_url = TravelUrl::parse("Lobby?Name=Previous#Menu");
        vm.restore(map, &save).unwrap();
        let restored = vm.store.read_or(vm.level().unwrap(), LevelInfo::Game, None).unwrap();
        assert!(matches!(vm.store.get(restored, EXISTING), Some(Value::Object(Some(_)))));
        assert!(vm.login("?load=1").unwrap().is_some());
        for field in [LOGIN_OPTIONS, POST_OPTIONS] {
            assert_eq!(vm.store.get(restored, field), Some(Value::Str("?Name=Previous?load".into())));
        }
        assert_eq!(vm.store.get(restored, LOGIN_PORTAL), Some(Value::Str("".into())));
        assert!(vm.finish_load().is_empty());
        for event in LOGIN_MAPS.into_iter().chain(["MapAtPostLoadGame", "MapAtDetailChange"]) {
            assert_eq!(vm.store.get(restored, event), Some(Value::Str("Lobby".into())), "{event}");
        }
        assert_eq!(vm.last_url, vm.level_url);
        assert!(!vm.last_url.has_option("Phase=DetailChange"));
        let changes = vm.take_changed_configs();
        assert_eq!(changes[0].written.get(section, PHASE), Some(POST_LOAD));
        assert_eq!(changes[0].written.get(section, NAME), if single { None } else { Some("Previous") });
    }
}
