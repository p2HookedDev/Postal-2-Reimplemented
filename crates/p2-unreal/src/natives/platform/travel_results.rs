use super::*;
use std::sync::Arc;
use p2_package::Loader;
use p2_script::flags::{CPF_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use crate::{ETravelType, FunctionProfiling};
use crate::classes::PlayerController;
use crate::client::VIEWPORT;
use Value::{Bool, Byte, Object, Str};

const PACKAGE: &str = "Fixture";
const MASTER: &str = "InteractionMaster";
const PLAYER: &str = "Player";
const CONTROLLER: &str = "PlayerController";
const REPLACEMENT: &str = "Replacement";
const SEEN: &str = "SeenPlayer";
const CLIENT: &str = "ClientTravel";
const TRAVEL: &str = "Travel";
const UPDATE: &str = "UpdateURL";
const URL: &str = "Next#Back?Team=2";
const KEEP: &str = "Keep=1";
const NEXT: &str = "Next";
const OTHER: &str = "Other";
const EXTERNAL: &str = "other://example.test/Map";
const EXPLICIT: &str = "Other?Name=Explicit";
const SAVED_NAME: &str = "Player=2";
const MIXED_NAME: &str = "NaMe";
const RESTART_URL: &str = "?RESTART";
const BASE: &str = "Name=Before";
const NAME: &str = "Name";
const SAVE_DEFAULT: &str = "SaveDefault";

fn url_fixture<const N: usize>(p: PackageBuilder, tag: &str, classes: [&str; N]) -> (Vm<Arc<Loader>>, [ObjectId; N]) {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let objects = classes.map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    (vm, objects)
}

#[test]
fn client_travel_checks_player_again_after_the_script_and_uses_updated_options() {
    let mut p = PackageBuilder::new(PACKAGE);
    let player = p.class(PLAYER, None);
    p.class(VIEWPORT, Some(player));
    let pc = p.class(CONTROLLER, None);
    let owner = p.property(pc, PLAYER, Ty::Object, 0);
    let seen = p.property(pc, SEEN, Ty::Object, 0);
    let replacement = p.property(pc, REPLACEMENT, Ty::Object, 0);
    let update = p.native_function(pc, UPDATE, 0);
    p.property(update, "Option", Ty::Str, CPF_PARM);
    p.property(update, "Value", Ty::Str, CPF_PARM);
    p.property(update, SAVE_DEFAULT, Ty::Bool, CPF_PARM);
    let pre = p.function(pc, "PreClientTravel", FUNC_EVENT);
    let body = Script::new().token(Token::Let).token(Token::InstanceVariable).object(seen)
        .token(Token::InstanceVariable).object(owner)
        .token(Token::Let).token(Token::InstanceVariable).object(owner)
        .token(Token::InstanceVariable).object(replacement)
        .token(Token::FinalFunction).object(update);
    p.script(pre, body.ascii(NAME).ascii("After").token(Token::False).token(Token::EndFunctionParms).return_void());
    let (mut vm, [pc, local, other, view]) = url_fixture(p, "client-travel-results", [CONTROLLER, PLAYER, PLAYER, VIEWPORT]);
    vm.host.client.viewport = Some(local);
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (start, end, queued) in [
            (None, Some(local), false),
            (Some(local), None, false),
            (Some(local), Some(other), false),
            (Some(other), Some(local), true),
            (Some(local), Some(view), true),
        ] {
            vm.last_url.options = vec![BASE.to_owned(), KEEP.to_owned()];
            vm.travel_items = TravelItems::Nothing;
            assert!(vm.store.set(pc, SEEN, Object(None)));
            assert!(vm.store.set(pc, PlayerController::Player, Object(start)));
            assert!(vm.store.set(pc, REPLACEMENT, Object(end)));
            let mut args = [Str(URL.into()), Byte(ETravelType::Relative as u8), Bool(true)];
            assert_eq!(vm.call_native(CLIENT, Some(pc), &mut args).unwrap(), None);
            assert_eq!(vm.store.get(pc, SEEN), Some(Object(start)));
            assert_eq!(vm.last_url.options[0], if start.is_some() { "Name=After" } else { BASE });
            let commands: Vec<_> = vm.take_commands(|_| true).collect();
            if queued {
                assert_eq!(commands, [HostCommand::Travel("Next?Name=After?Keep=1?Team=2#Back".to_owned())]);
                assert_eq!(vm.travel_items, TravelItems::Carried);
            } else {
                assert!(commands.is_empty());
                assert_eq!(vm.travel_items, TravelItems::Nothing);
            }
        }
    }
}

#[test]
fn interaction_travel_requires_a_client_viewport_and_uses_absolute_options() {
    let mut p = PackageBuilder::new(PACKAGE);
    p.class(MASTER, None);
    p.class(PLAYER, None);
    let (mut vm, [master, detached, viewport]) = url_fixture(p, "interaction-travel-results", [MASTER, MASTER, PLAYER]);
    vm.host.client.master = Some(master);
    vm.last_url.options = vec![BASE.to_owned(), "Other=1".to_owned()];
    vm.travel_items = TravelItems::Carried;
    for (receiver, first) in [(master, None), (detached, Some(viewport))] {
        vm.host.client.viewport = first;
        assert_eq!(vm.call_native(TRAVEL, Some(receiver), &mut [Str(URL.into())]).unwrap(), None);
        assert!(vm.host.commands.is_empty());
        assert_eq!(vm.travel_items, TravelItems::Carried);
    }
    assert_eq!(vm.call_native(TRAVEL, Some(master), &mut [Str(URL.into())]).unwrap(), None);
    assert_eq!(vm.take_commands(|_| true).collect::<Vec<_>>(), [HostCommand::Travel("Next?Team=2?Name=Before#Back".to_owned())]);
    assert_eq!(vm.travel_items, TravelItems::Nothing);
}

#[test]
fn travel_uses_late_script_options_only_when_the_host_consumes_the_request() {
    const REQUEST: &str = "Request";
    const PORTAL: &str = "Door";
    let mut p = PackageBuilder::new(PACKAGE);
    p.class(PLAYER, None);
    let pc = p.class(CONTROLLER, None);
    p.property(pc, PLAYER, Ty::Object, 0);
    let travel = p.native_function(pc, CLIENT, 0);
    let update = p.native_function(pc, UPDATE, 0);
    let request = p.function(pc, REQUEST, 0);
    let [url, kind, items] = [("URL", Ty::Str), ("TravelType", Ty::Byte), ("Items", Ty::Bool)].map(|(name, ty)| {
        p.property(travel, name, ty, CPF_PARM);
        p.property(request, name, ty, CPF_PARM)
    });
    let [key, value] = [NAME, "NewValue"].map(|name| {
        p.property(update, name, Ty::Str, CPF_PARM);
        p.property(request, name, Ty::Str, CPF_PARM)
    });
    p.property(update, SAVE_DEFAULT, Ty::Bool, CPF_PARM);
    p.script(request, Script::new().token(Token::FinalFunction).object(travel)
        .token(Token::LocalVariable).object(url).token(Token::LocalVariable).object(kind).token(Token::LocalVariable).object(items)
        .token(Token::EndFunctionParms).token(Token::FinalFunction).object(update)
        .token(Token::LocalVariable).object(key).token(Token::LocalVariable).object(value)
        .token(Token::False).token(Token::EndFunctionParms).return_void());
    let (mut vm, [pc, local]) = url_fixture(p, "deferred-travel", [CONTROLLER, PLAYER]);
    vm.host.client.viewport = Some(local);
    vm.store.set(pc, PlayerController::Player, Object(Some(local)));
    vm.last_url.map = "Main".to_owned();
    vm.last_url.portal = PORTAL.to_owned();
    let class = vm.store.object(pc).class.unwrap();
    let call = vm.find_function(class, REQUEST).unwrap().unwrap();
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (target, kind, expected) in [
            (NEXT, ETravelType::Relative, "Next?Name=Late?Keep=1#Door"),
            ("?Team=2", ETravelType::Relative, "Main?Name=Late?Keep=1?Team=2#Door"),
            ("Next#", ETravelType::Relative, "Next?Name=Late?Keep=1"),
            (OTHER, ETravelType::Partial, "Other?Name=Late?Keep=1"),
            (OTHER, ETravelType::Absolute, "Other?Name=Late"),
            ("?load=9", ETravelType::Absolute, "?load=9?Name=Late"),
            (EXTERNAL, ETravelType::Absolute, EXTERNAL),
            (EXPLICIT, ETravelType::Absolute, EXPLICIT),
            (RESTART_URL, ETravelType::Relative, "Main?Name=Late?Keep=1?peer#Door"),
        ] {
            vm.last_url.options = vec![BASE.to_owned(), KEEP.to_owned(), "peer".to_owned()];
            vm.call(&call, Some(pc), class, [Str(target.into()), Byte(kind as u8), Bool(true), Str(NAME.into()), Str("Script".into())]).unwrap();
            assert_eq!(vm.last_url.options[0], "Name=Script");
            assert_eq!(vm.take_commands(|command| matches!(command, HostCommand::Quit)).count(), 0);
            vm.call_native(UPDATE, Some(pc), &mut [Str(NAME.into()), Str("Late".into()), Bool(false)]).unwrap();
            let wanted = HostCommand::Travel(expected.to_owned());
            let actual = vm.take_commands(|command| *command == wanted).next();
            assert_eq!(actual, Some(wanted));
            assert_eq!(vm.travel_items, if target == RESTART_URL { TravelItems::ArrivedWith } else { TravelItems::Carried });
            assert_eq!(vm.take_commands(|_| true).count(), 0);
        }
    }
}

#[test]
fn viewport_travel_overwrites_and_cancels_without_consuming_other_commands() {
    let mut p = PackageBuilder::new(PACKAGE);
    p.class(PLAYER, None);
    let pc = p.class(CONTROLLER, None);
    p.property(pc, PLAYER, Ty::Object, 0);
    let (mut vm, [pc, view]) = url_fixture(p, "travel-overwrite", [CONTROLLER, PLAYER]);
    vm.host.client.viewport = Some(view);
    vm.store.set(pc, PlayerController::Player, Object(Some(view)));
    let request = |vm: &mut Vm<Arc<Loader>>, target: &str, items: Value| {
        vm.call_native(CLIENT, Some(pc), &mut [Str(target.into()), Byte(ETravelType::Relative as u8), items]).unwrap();
    };
    vm.host.commands.push(HostCommand::Screenshot);
    const FIRST: &str = "First";
    request(&mut vm, FIRST, Bool(true));
    request(&mut vm, "", Bool(false));
    assert_eq!(vm.take_commands(|_| true).collect::<Vec<_>>(), [HostCommand::Screenshot]);
    const SECOND: &str = "Second";
    request(&mut vm, FIRST, Bool(true));
    request(&mut vm, SECOND, Bool(false));
    assert_eq!(vm.take_commands(|_| true).collect::<Vec<_>>(), [HostCommand::Travel(SECOND.to_owned())]);
    assert_eq!(vm.travel_items, TravelItems::Nothing);
    request(&mut vm, FIRST, Bool(false));
    const AUTHORITY: &str = "Authority";
    vm.queue_travel(AUTHORITY, TravelSource::Server, TravelItems::Carried);
    request(&mut vm, SECOND, Bool(false));
    assert_eq!(vm.take_commands(|_| true).collect::<Vec<_>>(), [HostCommand::Travel(AUTHORITY.to_owned())]);
    assert_eq!(vm.travel_items, TravelItems::Carried);
}

#[test]
fn travel_flags_and_saved_defaults_use_distinct_option_matches() {
    const DEFAULT_URL: &str = "GetDefaultURL";
    let loader = Loader::default();
    let mut vm = Vm::new(&loader);
    vm.add_config(crate::config::USER, p2_package::Ini::parse("[DefaultPlayer]\nName=Old\n"));
    let url = crate::TravelUrl::parse("Main?Name?Name=A?nAmE=B?NaMe?Menu=Mod?restart=1?load=3");
    assert_eq!(url.options, [MIXED_NAME, "nAmE=B", "Menu=Mod", "restart=1", "load=3"]);
    assert!(!url.has_option(crate::travel::RESTART));
    assert_eq!(url.hub_stack_level(1, 7), 7);
    vm.last_url.options = url.options;
    for (save, value, expected) in [(false, "Temporary", "Old"), (true, SAVED_NAME, SAVED_NAME)] {
        vm.call_native(UPDATE, None, &mut [Str(NAME.into()), Str(value.into()), Bool(save)]).unwrap();
        assert_eq!(vm.call_native(DEFAULT_URL, None, &mut [Str(NAME.into())]).unwrap(), Some(Str(expected.into())));
        assert_eq!(vm.last_url.options[0], MIXED_NAME);
        assert_eq!(vm.last_url.options[1], format!("Name={value}"));
        assert_eq!(vm.take_changed_configs().len(), usize::from(save));
    }
    vm.queue_travel(NEXT, TravelSource::Client(ETravelType::Relative), TravelItems::Nothing);
    assert_eq!(vm.take_commands(|_| true).collect::<Vec<_>>(), [HostCommand::Travel("Next?NaMe?Name=Player=2?Menu=Mod?restart=1?load=3".to_owned())]);
}
