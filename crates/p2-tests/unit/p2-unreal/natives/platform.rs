use p2_package::Loader;

use crate::{HostCommand, Value, Vm};

#[test]
fn console_words_match_whole_with_arguments_as_a_word_or_as_a_prefix() {
    use super::{Command, console_word};
    assert_eq!(console_word("GetPing"), Some((Command::Zero, "")));
    assert_eq!(console_word("getping now"), None);
    assert_eq!(console_word("SetRes 800x600w"), Some((Command::SetRes, "800x600w")));
    assert_eq!(console_word("setresx"), None);
    assert_eq!(console_word("Cinematics"), Some((Command::Cinematics, "")));
    assert_eq!(console_word("cinematicsratio 1.5"), Some((Command::CinematicsRatio, " 1.5")));
    assert_eq!(console_word("ToggleIMEnow"), Some((Command::Ignored, "now")));
    assert_eq!(console_word("SOUND_REBOOT"), Some((Command::SoundReboot, "")));
    assert_eq!(console_word("set A B C"), Some((Command::Set, "A B C")));
    assert_eq!(console_word("STAT FPS"), Some((Command::Stat, "FPS")));
    assert_eq!(console_word("ShowActors"), Some((Command::ShowActors, "")));
    assert_eq!(console_word("show actors"), Some((Command::Show, "actors")));
    assert_eq!(console_word("showmouse"), Some((Command::ShowMouse, "")));
}

#[test]
fn picture_settings_step_wrap_reset_and_clamp_like_retail() {
    use super::{Command, Picture, console_word};
    assert_eq!(console_word("Brightness"), Some((Command::Picture(Picture::Brightness), "")));
    assert!((Picture::Brightness.value(" +", 0.5) - 0.6).abs() < 1e-6);
    assert_eq!(Picture::Brightness.value("+", 0.9), 0.0);
    assert_eq!(Picture::Brightness.value("", 0.2), 0.5);
    assert_eq!(Picture::Contrast.value(" 5", 0.0), 2.0);
    assert_eq!(Picture::Contrast.value(" 1.25x", 0.0), 1.25);
    assert_eq!(Picture::Gamma.value("+", 2.4), 0.5);
    assert_eq!(Picture::Gamma.value(" 0.1", 1.0), 0.5);
    assert_eq!(Picture::Gamma.value("", 0.0), 1.7);
    assert_eq!([Picture::Brightness.message(0.69), Picture::Contrast.message(2.0), Picture::Gamma.message(1.7)], ["Brightness 6", "Contrast 20", "Gamma 1.7"]);
}

#[test]
fn console_command_says_whether_it_ran() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    assert_eq!(super::console_command(&mut vm, "flush", super::ExecChain::Viewport).unwrap(), (String::new(), true));
    assert_eq!(super::console_command(&mut vm, "nosuchcommand", super::ExecChain::Viewport).unwrap(), (String::new(), false));
}

#[test]
fn a_masterless_interaction_runs_no_command_and_an_actor_asks_only_the_engine() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let interaction = package.class("Interaction", None);
    package.property(interaction, "Master", PropertyType::Object, 0);
    package.class("Actor", None);
    let dir = package.write_to_temp("console-callers").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [interaction, actor] = ["Interaction", "Actor"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    let ask = |vm: &mut Vm<std::sync::Arc<Loader>>, this: crate::ObjectId, text: &str| vm.call_native("ConsoleCommand", Some(this), &mut [Value::Str(text.into())]).unwrap();
    assert_eq!(ask(&mut vm, interaction, "CINEMATICS 1"), Some(Value::Bool(false)));
    assert_eq!(vm.cinematics(), None);
    assert_eq!(ask(&mut vm, actor, "ISKEYDOWN 18"), Some(Value::Str(String::new().into())));
    assert_eq!(super::console_command(&mut vm, "ISKEYDOWN 18", super::ExecChain::Viewport).unwrap(), ("0".to_owned(), true));
    assert_eq!(ask(&mut vm, actor, "CINEMATICS 1"), Some(Value::Str(String::new().into())));
    assert_eq!(vm.cinematics(), Some(1.66));
}

#[test]
fn a_log_with_a_timestamp_puts_the_engine_seconds_after_the_tag() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.call_native("Log", None, &mut [Value::Str("hello".to_owned().into()), Value::Name(crate::NameId::NONE), Value::Bool(true)]).unwrap();
    let line = vm.diagnostics.log.last().unwrap();
    let stamp = line.strip_prefix("ScriptLog: [").and_then(|rest| rest.strip_suffix("] hello")).unwrap();
    assert_eq!(stamp.split_once('.').map(|(_, decimals)| decimals.len()), Some(6));
}

#[test]
fn steam_apps_use_host_ownership_and_queue_store_requests() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let app = 707030;
    for native in ["SteamOwnsGame", "SteamOwnsDLC"] {
        vm.options.steam_apps.clear();
        assert_eq!(vm.call_native(native, None, &mut [Value::Int(app)]).unwrap(), Some(Value::Bool(false)));
        vm.options.steam_apps = vec![app as u32, u32::MAX];
        for (id, expected) in [(app, true), (360960, false), (-1, false)] {
            assert_eq!(vm.call_native(native, None, &mut [Value::Int(id)]).unwrap(), Some(Value::Bool(expected)));
        }
    }
    assert_eq!(vm.call_native("SteamViewStorePage", None, &mut [Value::Int(app)]).unwrap(), None);
    let requests: Vec<_> = vm.take_commands(|_| true).collect();
    assert_eq!(requests, [HostCommand::OpenUrl("steam://store/707030".to_owned())]);
}

#[test]
fn social_links_queue_only_known_destinations_and_dlc_needs_a_client() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    for id in [0, 1, 2, 3, 255] {
        let result = vm.call_native("LaunchSocialNetwork", None, &mut [Value::Byte(id)]).unwrap();
        assert_eq!(result, Some(Value::Str(String::new().into())));
    }
    let requests: Vec<_> = vm.take_commands(|_| true).collect();
    assert_eq!(requests, [
        HostCommand::OpenUrl("https://www.facebook.com/rwsstudiosllc".to_owned()),
        HostCommand::OpenUrl("https://twitter.com/RWSstudios".to_owned()),
        HostCommand::OpenUrl("http://www.runningwithscissors.com/".to_owned()),
    ]);
    vm.options.steam_apps = vec![360960];
    for shortcut in [None, Some(false), Some(true)] {
        let mut args = vec![Value::Int(360960)];
        args.extend(shortcut.map(Value::Bool));
        assert_eq!(vm.call_native("LaunchDLC", None, &mut args).unwrap(), Some(Value::Bool(false)));
    }
    assert!(vm.host.commands.is_empty());
}

#[test]
fn menu_platform_flags_stay_offline_even_with_host_app_ids() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    for apps in [vec![], vec![707030]] {
        vm.options.steam_apps = apps;
        for (name, value) in [("IsDemoBuild", false), ("IsSteamBuild", false), ("IsSteamDeck", false), ("IsWorkshopBuild", true)] {
            assert_eq!(vm.call_native(name, None, &mut []).unwrap(), Some(Value::Bool(value)), "{name}");
        }
        assert_eq!(vm.call_native("SteamGetWorkshopStatus", None, &mut []).unwrap(), Some(Value::Str(String::new().into())));
    }
    assert!(vm.host.commands.is_empty());
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn offline_stats_return_typed_defaults_and_leave_readiness_to_script() {
    use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};
    use crate::classes::LevelInfo;
    use Value::{Bool, Float, Int, Str};

    let dir = crate::test_dir::TestDir::new("offline-stats");
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("LevelInfo", None);
    let valid = package.property(class, "bStatsValid", PropertyType::Bool, 0);
    let ready = "SteamStatsReady";
    let callback = package.function(class, ready, p2_script::flags::FUNC_EVENT);
    package.script(callback, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(valid)
        .token(Token::True).token(Token::Return).token(Token::Nothing));
    std::fs::write(dir.join("Fixture.u"), package.bytes()).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(&loader);
    let class = vm.find_class("Fixture", "LevelInfo").unwrap();
    let level = vm.new_object(class, None);
    let key = Str("Sample".into());
    let mut call = |name: &str, args: &mut [Value]| vm.call_native(name, Some(level), args).unwrap();
    assert_eq!(call("SteamRequestStats", &mut []), None);
    assert_eq!(call("SteamSetStatInt", &mut [key.clone(), Int(30)]), None);
    assert_eq!(call("SteamSetStatFloat", &mut [key.clone(), Float(1.25)]), None);
    assert_eq!(call("SteamGetStatInt", &mut [key.clone()]), Some(Int(-1)));
    assert_eq!(call("SteamGetStatFloat", &mut [key.clone()]), Some(Float(-1.0)));
    for action in ["SteamUnlockAchievement", "SteamLockAchievement"] {
        assert_eq!(call(action, &mut [key.clone()]), None);
        assert_eq!(call("SteamGetAchievement", &mut [key.clone()]), Some(Bool(false)));
    }
    assert_eq!(call("SteamIndicateAchievementProgress", &mut [key, Int(3), Int(5)]), None);
    for reset_achievements in [false, true] {
        assert_eq!(call("SteamResetStats", &mut [Bool(reset_achievements)]), None);
    }
    assert_eq!(call("SteamPurgeWorkshop", &mut []), None);
    assert!(!vm.store.read_or(level, LevelInfo::bStatsValid, true));
    assert!(vm.host.commands.is_empty());
    assert!(vm.diagnostics.missing_natives.is_empty());
    vm.event(level, ready, []).unwrap();
    assert!(vm.store.read_or(level, LevelInfo::bStatsValid, false));
}

#[test]
fn platform_answers_follow_retail_without_an_install() {
    let dir = crate::test_dir::TestDir::new("platform-answers");
    let loader = Loader::new(&dir, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let text = |value: &str| Some(Value::Str(value.to_owned().into()));
    assert_eq!(vm.call_native("GetBuildDate", None, &mut []).unwrap(), text("Apr 17 2023 17:33:07"));
    let country = "GetCountryCode";
    assert_eq!(vm.call_native(country, None, &mut []).unwrap(), text("None"));
    std::fs::write(dir.join(super::VERSION_INI), "[Shell.ShellRootWindow]\nInstalledCountry=LT\n").unwrap();
    assert_eq!(vm.call_native(country, None, &mut []).unwrap(), text("LT"));
    assert_eq!(vm.call_native("FileSize", None, &mut [Value::Str("NoSuchDir\\NoSuchFile.u".to_owned().into())]).unwrap(), Some(Value::Int(-1)));
    let local = "Suburbs-3?Name=Dude?load=2#FromHouse";
    vm.level_url = crate::TravelUrl::parse(local);
    assert_eq!(vm.call_native("GetLocalURL", None, &mut []).unwrap(), text(local));
    vm.last_url.options = vec!["Name=Dude".to_owned()];
    let mut args = [Value::Str("name".to_owned().into()), Value::Str("Bob".to_owned().into()), Value::Bool(false)];
    vm.call_native("UpdateURL", None, &mut args).unwrap();
    let mut args = [Value::Str("Team".to_owned().into()), Value::Str("1".to_owned().into()), Value::Bool(false)];
    vm.call_native("UpdateURL", None, &mut args).unwrap();
    assert_eq!(vm.last_url.options, ["name=Bob", "Team=1"]);
    assert_eq!(vm.level_url.options, ["Name=Dude", "load=2"]);
}

#[test]
fn timing_markers_become_retail_timing_text() {
    use super::{LogTiming, TIMING_BLOCKS};
    let mut timing = LogTiming { depth: -1, begun: [0.0; TIMING_BLOCKS], last: None };
    assert_eq!(timing.text("a !TimeBeg! b", 1.0), "a [Begin timing block #0] b");
    assert_eq!(timing.text("!TimeLog!", 1.5), "0.50000");
    assert_eq!(timing.text("done !TimeEnd!", 3.25), "done [End timing block #0: 2.25000 seconds]");
    assert_eq!(timing.text("!TimeEnd!", 4.0), "!TimeEnd!");
    assert_eq!(timing.text("at !TimeAbs!.", 5.0), "at 5.00000.");
    for _ in 0..TIMING_BLOCKS {
        timing.text("!TimeBeg!", 6.0);
    }
    assert_eq!(timing.text("!TimeBeg!", 7.0), "!TimeBeg!");
    assert_eq!(timing.depth, 49);
}

#[test]
fn client_travel_needs_a_player() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.call_native("ClientTravel", None, &mut [Value::Str("Suburbs-1".to_owned().into()), Value::Byte(0), Value::Bool(false)]).unwrap();
    assert_eq!(vm.take_commands(|command| matches!(command, HostCommand::Travel(_))).count(), 0);
}

#[test]
fn log_lines_carry_their_tag_like_retail() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.call_native("Log", None, &mut [Value::Str("hello".to_owned().into())]).unwrap();
    vm.call_native("Warn", None, &mut [Value::Str("careful".to_owned().into())]).unwrap();
    assert_eq!(vm.diagnostics.log[vm.diagnostics.log.len() - 2..], ["ScriptLog: hello".to_owned(), "ScriptWarning: careful".to_owned()]);
}
