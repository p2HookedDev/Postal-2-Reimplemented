mod common;

use common::game_dir;

use p2_package::Loader;
use p2_vm::{ObjectId, Value, Vm};

#[test]
fn our_menu_rows_load_and_answer_the_retail_page_functions() {
    let Some(dir) = game_dir() else { return };
    let Some(own) = p2_host::game_dir::config_folder().map(|dir| dir.join("Packages")) else { return };
    if !own.join("P2Modern.u").is_file() {
        eprintln!("P2Modern.u not built, skipping");
        return;
    }
    let pattern = own.join("*.u").to_string_lossy().into_owned();
    let mut loader = Loader::open_with(&dir.join("System"), &[pattern]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(&loader);
    for class in ["ModernMenuGraft", "ModernMenuRows", "ModernGraphicsChoice", "PhotoModeChoice", "ModernMenuGraphics"] {
        assert!(vm.find_class("P2Modern", class).is_ok(), "P2Modern.{class} did not load");
    }
    assert!(vm.overlay_function(("Shell", "ShellMenuCW", "AddHelpItem"), ("P2Modern", "ModernMenuGraft", "AddHelpItem")), "the page overlay did not take");
    assert!(vm.overlay_function(("Shell", "MenuMain", "AddSocialIcons"), ("P2Modern", "ModernMenuMain", "AddSocialIcons")), "the banner overlay did not take");
}

/// Opens Options from the main page of the shell `system` holds, on the ini's start map with the ini's game class unless
/// one is named, and checks the main page in a full-size window (our banner on it), then the options page: its own class
/// when one is named, our row above Back, our row opening our page.
fn options_page_gets_our_row(system: &std::path::Path, ini: &str, game: Option<(&str, &str)>, options_class: Option<&str>) {
    let Some(own) = p2_host::game_dir::config_folder().map(|dir| dir.join("Packages")) else { return };
    if !own.join("P2Modern.u").is_file() {
        eprintln!("P2Modern.u not built, skipping");
        return;
    }
    let mut loader = Loader::open_with(system, &[own.join("*.u").to_string_lossy().into_owned()]).unwrap();
    loader.load_scripts().unwrap();
    let settings = p2_package::Ini::read(system.join(ini)).unwrap();
    let start = settings.get("URL", "LocalMap").expect("a start map").trim_end_matches(".fuk").to_owned();
    let map = loader.load(&start).unwrap();
    let mut vm = Vm::new(&loader);
    vm.add_config("System", settings);
    vm.add_config("User", p2_package::Ini::read(system.join("User.ini")).unwrap());
    assert!(vm.overlay_function(("Shell", "ShellMenuCW", "AddHelpItem"), ("P2Modern", "ModernMenuGraft", "AddHelpItem")));
    assert!(vm.overlay_function(("Shell", "MenuMain", "AddSocialIcons"), ("P2Modern", "ModernMenuMain", "AddSocialIcons")));
    let game = match game {
        Some((package, class)) => vm.find_class(package, class).unwrap(),
        None => vm.default_game_class().expect("the ini's game class"),
    };
    vm.begin_play(map, game, "").unwrap();
    vm.init_client().unwrap();
    vm.login("").unwrap().expect("a player");
    let object = |vm: &Vm<&Loader>, owner: ObjectId, field: &str| match vm.store.get(owner, field) {
        Some(Value::Object(Some(found))) => found,
        other => panic!("no {field}: {other:?}"),
    };
    let master = object(&vm, vm.viewport().expect("a viewport"), "InteractionMaster");
    let root = object(&vm, master, "BaseMenu");
    for (property, size) in [("WinWidth", 2560.0), ("WinHeight", 1440.0)] {
        vm.store.set(root, property, Value::Float(size));
    }
    vm.event(root, "ShowMenu", Vec::new()).unwrap();
    let main = object(&vm, root, "MyMenu");
    object(&vm, main, "Postal4Icon");
    let options_choice = object(&vm, main, "OptionsChoice");
    vm.event(main, "Notify", vec![Value::Object(Some(options_choice)), Value::Byte(2)]).unwrap();
    let options = object(&vm, root, "MyMenu");
    let class_of = |vm: &Vm<&Loader>, o: ObjectId| vm.store.name(vm.store.object(o).class_name).to_owned();
    if let Some(options_class) = options_class {
        assert_eq!(class_of(&vm, options), options_class);
    }
    let Some(Value::Array(items)) = vm.store.get(options, "MenuItems") else { panic!("no MenuItems") };
    let rows: Vec<(ObjectId, f32)> = items
        .iter()
        .filter_map(|item| match item {
            Value::Struct(members) => match (members.first(), members.get(1)) {
                (Some(Value::Object(Some(window))), Some(Value::Float(y))) => Some((*window, *y)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let back = object(&vm, options, "BackChoice");
    let at = rows.iter().position(|&(window, _)| window == back).expect("Back is listed");
    assert!(at > 0 && class_of(&vm, rows[at - 1].0) == "ModernGraphicsChoice", "rows {:?}", rows.iter().map(|&(w, y)| (class_of(&vm, w), vm.store.get(w, "Text"), y)).collect::<Vec<_>>());
    assert!(rows.windows(2).all(|pair| pair[1].1 > pair[0].1), "rows go down the page in list order");
    vm.event(rows[at - 1].0, "Notify", vec![Value::Byte(2)]).unwrap();
    assert_eq!(class_of(&vm, object(&vm, root, "MyMenu")), "ModernMenuGraphics");
}

#[test]
fn retail_options_keeps_its_class_and_gets_our_row_above_back() {
    let Some(dir) = game_dir() else { return };
    options_page_gets_our_row(&dir.join("System"), "Postal2.ini", Some(("GameTypes", "AWPGameInfo")), Some("MenuOptions"));
}

#[test]
fn the_installs_own_shell_gets_our_row_above_back() {
    let Some(dir) = game_dir() else { return };
    options_page_gets_our_row(&dir.join("System"), "Postal2.ini", None, None);
}

#[test]
fn paradise_lost_options_page_gets_our_row_above_back() {
    let Some(dir) = game_dir() else { return };
    let system = dir.join("Paradise Lost").join("System");
    if !system.is_dir() {
        eprintln!("no Paradise Lost, skipping");
        return;
    }
    options_page_gets_our_row(&system, "ParadiseLost.ini", Some(("PLGame", "PLGameInfo")), Some("PLMenuOptions"));
}
