use super::*;

#[test]
fn only_a_bare_restart_url_gives_back_what_the_level_arrived_with() {
    assert_eq!([TravelItems::Nothing.for_url("?Restart"), TravelItems::from(true).for_url("?RESTART")], [TravelItems::ArrivedWith; 2]);
    assert_eq!(TravelItems::from(true).for_url("suburbs-2?restart"), TravelItems::Carried);
    assert_eq!([TravelItems::Nothing.for_url("?restart?peer"), TravelItems::from(false).for_url("restart")], [TravelItems::Nothing; 2]);
}

#[test]
fn a_restart_or_a_carry_without_a_pawn_keeps_the_arrival_records() {
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let name = vm.intern("Carried");
    vm.travelling = vec![TravelActor { name, class: ClassId(0), properties: Vec::new() }];
    for items in [TravelItems::ArrivedWith, TravelItems::Carried] {
        vm.travel_items = items;
        vm.leave_level("Suburbs-1").unwrap();
        assert_eq!(vm.travelling.iter().map(|travel| travel.name).collect::<Vec<_>>(), [name]);
    }
    vm.leave_level("Suburbs-1").unwrap();
    assert!(vm.travelling.is_empty());
}

#[test]
fn a_failed_travel_fills_the_progress_lines_then_tells_the_player_and_a_disconnect_sends_its_command() {
    use p2_script::flags::CPF_PARM;
    use p2_test_package::token::Token;
    use p2_test_package::{PackageBuilder, PropertyType, Script};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("PlayerController", None);
    let last_line = package.int_property(class, "LastLine", 0);
    let time_out = package.property(class, "TimeOut", PropertyType::Float, 0);
    let (failed, commands) = (package.int_property(class, "Failed", 0), package.int_property(class, "Commands", 0));
    for (event, kept, ty) in [("SetProgressMessage", last_line, PropertyType::Int), ("SetProgressTime", time_out, PropertyType::Float)] {
        let function = package.function(class, event, 0);
        let parameter = package.property(function, "Value", ty, CPF_PARM);
        package.script(function, Script::new().token(Token::Let).token(Token::InstanceVariable).object(kept).token(Token::LocalVariable).object(parameter).token(Token::Return).token(Token::Nothing));
    }
    for (event, flag) in [("ClientTravelFailed", failed), ("ProgressCommand", commands)] {
        let function = package.function(class, event, 0);
        package.script(function, Script::new().token(Token::Let).token(Token::InstanceVariable).object(flag).token(Token::IntConst).int(1).token(Token::Return).token(Token::Nothing));
    }
    let dir = package.write_to_temp("travel-failed").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "PlayerController").unwrap();
    let player = vm.new_object(class, None);
    vm.store.set(player, "TimeOut", Value::Float(-1.0));
    vm.set_player(player).unwrap();
    vm.travel_failed("Nope.fuk not found").unwrap();
    let read = |vm: &Vm<Arc<p2_package::Loader>>, name: &str| vm.store.get(player, name);
    assert_eq!([read(&vm, "LastLine"), read(&vm, "TimeOut"), read(&vm, "Failed"), read(&vm, "Commands")], [Some(Value::Int(1)), Some(Value::Float(0.0)), Some(Value::Int(1)), Some(Value::Int(0))]);
    vm.disconnected().unwrap();
    assert_eq!(read(&vm, "Commands"), Some(Value::Int(1)));
}

#[test]
fn a_package_no_search_path_holds_reads_as_retails_error() {
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    package.class("Actor", None);
    let dir = package.write_to_temp("package-not-found").unwrap();
    std::fs::write(dir.join("Core.int"), "[Errors]\nPackageNotFound=Can't find file for package '%s'\n").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    assert_eq!(vm.package_not_found_text("Extras"), "Can't find file for package 'Extras'");
}

const SELECTED: &str = "Suburbs-1";
const STALE: &str = "Estates";
const FRESH: &str = "Suburbs-2";
const CLIENT: TravelSource = TravelSource::Client(ETravelType::Relative);

fn select_travel<L: LoaderRef>(vm: &mut Vm<L>, items: TravelItems) {
    vm.queue_travel(SELECTED, CLIENT, items);
    let taken: Vec<_> = vm.take_commands(|command| matches!(command, HostCommand::Travel(_))).collect();
    assert_eq!(taken, [HostCommand::Travel(SELECTED.to_owned())]);
}

#[test]
fn a_request_from_the_level_being_left_neither_follows_nor_changes_the_selected_travel() {
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    for (selected, stale, kept) in [(TravelItems::Carried, TravelItems::Nothing, 1), (TravelItems::Nothing, TravelItems::Carried, 0)] {
        let mut vm = Vm::new(&loader);
        let name = vm.intern("Carried");
        vm.travelling = vec![TravelActor { name, class: ClassId(0), properties: Vec::new() }];
        select_travel(&mut vm, selected);
        vm.host.commands.push(HostCommand::Screenshot);
        vm.queue_travel(STALE, CLIENT, stale);
        assert_eq!(vm.travel_items, selected);
        vm.leave_level(SELECTED).unwrap();
        assert_eq!(vm.travelling.len(), kept);
        assert_eq!(vm.take_commands(|_| true).collect::<Vec<_>>(), [HostCommand::Screenshot]);
        assert!(vm.host.pending_travel.is_none());
    }
}

fn requesting_vm(tag: &str, event: &str, url: &str, finish: fn(p2_test_package::Script) -> p2_test_package::Script) -> (Vm<Arc<p2_package::Loader>>, ObjectId, ObjectId) {
    use p2_script::flags::CPF_PARM;
    use p2_test_package::token::Token;
    use p2_test_package::{PackageBuilder, PropertyType, Script};
    let mut package = PackageBuilder::new("Fixture");
    package.class("Player", None);
    let controller = package.class(PLAYER_CONTROLLER, None);
    package.property(controller, "Player", PropertyType::Object, 0);
    let travel = package.native_function(controller, "ClientTravel", 0);
    for (name, ty) in [("URL", PropertyType::Str), ("TravelType", PropertyType::Byte), ("bItems", PropertyType::Bool)] {
        package.property(travel, name, ty, CPF_PARM);
    }
    let function = package.function(controller, event, 0);
    package.script(function, finish(Script::new().token(Token::FinalFunction).object(travel).ascii(url).token(Token::ByteConst).byte(ETravelType::Relative as u8).token(Token::False).token(Token::EndFunctionParms)));
    let dir = package.write_to_temp(tag).unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [player, viewport] = [PLAYER_CONTROLLER, "Player"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    vm.host.client.viewport = Some(viewport);
    vm.set_player(player).unwrap();
    (vm, player, viewport)
}

#[test]
fn a_failed_travel_drops_an_older_request_but_delivers_one_made_by_its_failure_event() {
    let (mut vm, player, viewport) = requesting_vm("travel-failed-requests", "ClientTravelFailed", FRESH, p2_test_package::Script::return_void);
    let name = vm.intern("Carried");
    vm.travelling = vec![TravelActor { name, class: ClassId(0), properties: Vec::new() }];
    for (viewport, stale, expected) in [
        (None, CLIENT, vec![HostCommand::Screenshot]),
        (None, TravelSource::Verbatim, vec![HostCommand::Screenshot]),
        (Some(viewport), CLIENT, vec![HostCommand::Screenshot, HostCommand::Travel(FRESH.to_owned())]),
    ] {
        assert!(vm.store.set(player, classes::PlayerController::Player, Value::Object(viewport)));
        select_travel(&mut vm, TravelItems::Carried);
        vm.host.commands.push(HostCommand::Screenshot);
        vm.queue_travel(STALE, stale, TravelItems::Carried);
        vm.travel_failed("Suburbs-1 not found").unwrap();
        assert_eq!(vm.take_commands(|_| true).collect::<Vec<_>>(), expected);
        assert!(vm.host.pending_travel.is_none());
        assert_eq!(vm.travelling.iter().map(|travel| travel.name).collect::<Vec<_>>(), [name]);
    }
    assert_eq!(vm.travel_items, TravelItems::Nothing);
}

#[test]
fn a_failed_travel_drops_a_request_made_by_progress_that_then_fails() {
    use p2_test_package::token::Token;
    let (mut vm, ..) = requesting_vm("travel-failed-progress", "SetProgressTime", STALE, |script| script.token(Token::Assert).word(1).token(Token::False).return_void());
    assert!(matches!(vm.travel_failed("Suburbs-1 not found"), Err(Error::AssertFailed { .. })));
    assert_eq!(vm.take_commands(|_| true).count(), 0);
    assert!(vm.host.pending_travel.is_none());
}

#[test]
fn a_failed_travel_keeps_a_server_request_of_the_level_that_stays() {
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    select_travel(&mut vm, TravelItems::Nothing);
    vm.queue_travel(FRESH, TravelSource::Server, TravelItems::Carried);
    vm.travel_failed("Suburbs-1 not found").unwrap();
    assert_eq!(vm.take_commands(|_| true).collect::<Vec<_>>(), [HostCommand::Travel(FRESH.to_owned())]);
    assert_eq!(vm.travel_items, TravelItems::Carried);
}
