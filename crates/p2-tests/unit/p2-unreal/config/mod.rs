mod calls;
mod player;

use p2_package::{Ini, Loader, NAME_CLASS, NAME_CORE};
use p2_script::flags::CLASS_CONFIG;

use super::{CPF_EDIT, CPF_TRANSIENT, ConfigFile, ConfigFiles, EngineClass, FieldLayout, INPUT_SECTION, ObjectClass, Port, StructLayout, Type, TypeDetail, UNRECOGNIZED_CLASS, UNRECOGNIZED_PROPERTY, WindowRequest, split_top_level, tuple_fields};
use crate::{HostCommand, LoaderRef, NameId, Value, Vm};

fn system_written<L: LoaderRef>(vm: &mut Vm<L>) -> Ini {
    let written = vm.take_changed_configs().into_iter().find(|changed| changed.file == Some(ConfigFile::System));
    written.expect("the system ini is written").text
}

fn keep_copies(written: Vec<super::ChangedConfig>) {
    for changed in written {
        let copy = changed.copy.expect("a copies folder is set");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(copy, p2_package::file_bytes(&changed.text.to_text())).unwrap();
    }
}

fn temp_game(name: &str) -> (crate::test_dir::TestDir, std::path::PathBuf, std::path::PathBuf) {
    let root = crate::test_dir::TestDir::new(name);
    let (system, copies) = (root.join("System"), root.join("Copies"));
    for dir in [&system, &copies] {
        std::fs::create_dir_all(dir).unwrap();
    }
    (root, system, copies)
}

fn array_fixture(dir: &std::path::Path) {
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    let class = package.class("Thing", None);
    package.class_flags(class, CLASS_CONFIG);
    package.array_property(class, "Items", p2_test_package::PropertyType::Int, super::CPF_CONFIG);
    std::fs::write(dir.join("Engine.u"), package.bytes()).unwrap();
}

fn game_vm(system: &std::path::Path, copies: &std::path::Path) -> Vm<std::sync::Arc<Loader>> {
    let mut loader = Loader::open(system).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    vm.set_config_files(ConfigFiles { copies_dir: Some(copies.to_path_buf()), ..ConfigFiles::default() });
    vm
}

#[test]
fn a_saved_ini_is_read_back_from_its_copy_with_an_emptied_array_still_empty_and_the_install_untouched() {
    let (_root, system, copies) = temp_game("config-copy-on-write");
    array_fixture(&system);
    let install = "[Core.System]\nPaths=*.u\n[Engine.Thing]\nItems=1\nItems=2\n";
    std::fs::write(system.join("Postal2.ini"), install).unwrap();
    std::fs::write(system.join("Postal2.exe"), b"").unwrap();
    let mut vm = game_vm(&system, &copies);
    let class = vm.find_class("Engine", "Thing").unwrap();
    assert_eq!(vm.store.default_value(class, "Items"), Some(Value::Array(vec![Value::Int(1), Value::Int(2)])));
    let object = vm.new_object(class, None);
    vm.store.set(object, "Items", Value::Array(Vec::new()));
    vm.call_native("SaveConfig", Some(object), &mut []).unwrap();
    let written = vm.take_changed_configs();
    assert_eq!(written.iter().map(|changed| changed.copy.clone()).collect::<Vec<_>>(), [Some(copies.join("System").join("Postal2.ini"))]);
    keep_copies(written);
    assert_eq!(std::fs::read_to_string(system.join("Postal2.ini")).unwrap(), install);
    let mut restarted = game_vm(&system, &copies);
    let class = restarted.find_class("Engine", "Thing").unwrap();
    assert_eq!(restarted.store.default_value(class, "Items"), Some(Value::Array(Vec::new())));
}

#[test]
fn native_reads_take_each_key_from_its_own_ini_only() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.add_config("User", Ini::parse("[URL]\nPort=1\n[DefaultPlayer]\nName=User\n"));
    vm.add_config("Selectors", Ini::parse("[URL]\nPort=2\n[Engine.Engine]\nLanguage=det\n"));
    vm.add_config("System", Ini::parse("[DefaultPlayer]\nName=System\nTeam=1\n"));
    assert_eq!(vm.config_value(ConfigFile::System, "URL", "Port"), None);
    assert_eq!(vm.config_value(ConfigFile::User, "DefaultPlayer", "Name").as_deref(), Some("User"));
    assert_eq!(vm.resolve_name("usr:DefaultPlayer.Team"), None);
    assert_eq!(vm.host.configs.language, "");
    vm.add_config("System", Ini::parse("[Engine.Engine]\nLanguage=est\n"));
    vm.set_config_string("System", "Engine.Engine", "Language", "det");
    assert_eq!(vm.host.configs.language, "est");
}

#[test]
fn changing_the_user_ini_replaces_warm_path_keys_and_keeps_system_references_separate() {
    let (_root, system, copies) = temp_game("user-ini-keys");
    let loader = Loader::new(&system, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let reference = "usr:Viewer.Options.Target";
    let system_ref = "INI:Viewer.Options.Target";
    assert_eq!(vm.resolve_name(reference), None);
    for (file, value) in [("First.INI", "One"), ("sEcOnD.ini", "Two")] {
        vm.set_config_files(ConfigFiles { user_ini: Some(file.to_owned()), copies_dir: Some(copies.clone()), ..ConfigFiles::default() });
        vm.add_config("User", Ini::parse(&format!("[Viewer.Options]\nTarget={value}\n")));
        vm.add_config("System", Ini::parse("[Viewer.Options]\nTarget=Base\n"));
        assert_eq!(vm.resolve_name(reference).as_deref(), Some(value));
        assert_eq!(vm.resolve_name(system_ref).as_deref(), Some("Base"));
        vm.set_config_string("User", "Viewer.Options", "Target", "Edited");
        assert_eq!(vm.resolve_name(reference).as_deref(), Some("Edited"));
    }
}

#[test]
fn config_names_find_retail_files() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.host.configs.system_ini = Some("Postal2.ini".into());
    vm.host.configs.own_keys.take();
    let configs = &vm.host.configs;
    let names = ["System", "postal2", "User", "Settings", "Foo.int", "Pkg.html", "a.b", "Long.name"].map(|config| configs.file_name(config));
    assert_eq!(names, ["Postal2.ini", "postal2.ini", "User.ini", "Settings.ini", "Foo.int", "Pkg.html", "a.b.ini", "Long.name"]);
    vm.add_config("Postal2", Ini::parse("[Engine.Engine]\nLanguage=det\n"));
    assert_eq!(vm.config_value(ConfigFile::System, "Engine.Engine", "Language").as_deref(), Some("det"));
}

#[test]
fn a_config_name_reads_the_install_ini_of_its_own_system_folder_not_our_saved_settings() {
    let (_root, system, copies) = temp_game("config-own-folder");
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    package.class("Actor", None);
    std::fs::create_dir_all(system.join("../Scripts")).unwrap();
    std::fs::write(system.join("../Scripts/Engine.u"), package.bytes()).unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=..\\Scripts\\*.u\n").unwrap();
    std::fs::write(system.join("Settings.ini"), "[Engine.Thing]\nCount=1\n").unwrap();
    std::fs::write(copies.join("Settings.ini"), "[Engine.Thing]\nCount=2\n").unwrap();
    let mut loader = Loader::open(&system).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let files = ConfigFiles { copies_dir: Some(copies.clone()), legacy: Ini::parse("[Other]\nCount=4\n"), ..ConfigFiles::default() };
    vm.set_config_files(files.clone());
    assert_eq!(vm.config_file("Settings").ini.get("Engine.Thing", "Count"), Some("1"));
    std::fs::create_dir_all(copies.join("System")).unwrap();
    std::fs::write(copies.join("System/Settings.ini"), "[Engine.Thing]\nCount=5\n").unwrap();
    std::fs::write(copies.join("System/Footsteps.ini"), "[Engine.Thing]\nCount=3\n").unwrap();
    vm.set_config_files(files);
    assert_eq!(vm.config_file("Settings").ini.get("Engine.Thing", "Count"), Some("5"));
    assert_eq!(vm.config_file("Footsteps").ini.get("Engine.Thing", "Count"), Some("3"));
    let size = std::fs::metadata(system.join("Default.ini")).unwrap().len() as i32;
    assert_eq!(vm.call_native("FileSize", None, &mut [Value::Str("Default.ini".into())]).unwrap(), Some(Value::Int(size)));
}

#[test]
fn the_one_file_of_an_earlier_build_moves_into_the_file_each_section_belongs_to() {
    let (_root, system, copies) = temp_game("config-legacy-migrate");
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    let class = package.class("Steps", None);
    package.class_flags(class, CLASS_CONFIG);
    package.class_config(class, "Footsteps");
    package.int_property(class, "Count", super::CPF_CONFIG);
    std::fs::write(system.join("Engine.u"), package.bytes()).unwrap();
    std::fs::write(system.join("Postal2.exe"), b"").unwrap();
    std::fs::write(system.join("Postal2.ini"), "[Core.System]
Paths=*.u
[URL]
Port=7777
").unwrap();
    std::fs::write(system.join("User.ini"), "[DefaultPlayer]
Name=Dude
").unwrap();
    std::fs::write(system.join("SavedGameInfo.ini"), "[FPSGame.SlotInfoMgr]
Slots=(Name=\"Old\")
").unwrap();
    std::fs::write(system.join("Default.ini"), "[FPSGame.SlotInfoMgr]
Slots=
").unwrap();
    let install: Vec<Vec<u8>> = ["Postal2.ini", "User.ini", "SavedGameInfo.ini", "Default.ini"].map(|name| std::fs::read(system.join(name)).unwrap()).into();
    let legacy = Ini::parse("[FPSGame.SlotInfoMgr]
Slots=(Name=\"A\")
Slots=(Name=\"B\")
[Engine.Steps]
Count=3
[URL]
Port=1
[DefaultPlayer]
Name=Saved
[Nobody.Owns]
Key=V
");
    let mut loader = Loader::open(&system).unwrap();
    loader.load_scripts().unwrap();
    let loader = std::sync::Arc::new(loader);
    let mut vm = Vm::new(std::sync::Arc::clone(&loader));
    vm.set_config_files(ConfigFiles { copies_dir: Some(copies.clone()), legacy, ..ConfigFiles::default() });
    vm.migrate_legacy_settings();
    let written = vm.take_changed_configs();
    let copy = |name: &str| written.iter().find(|changed| changed.copy.as_ref().is_some_and(|copy| copy.ends_with(name))).map(|changed| changed.text.clone()).unwrap_or_default();
    assert_eq!(copy("SavedGameInfo.ini").get_all("FPSGame.SlotInfoMgr", "Slots").collect::<Vec<_>>(), ["(Name=\"A\")", "(Name=\"B\")"]);
    assert_eq!(copy("Footsteps.ini").get("Engine.Steps", "Count"), Some("3"));
    assert_eq!((copy("Postal2.ini").get("URL", "Port"), copy("Postal2.ini").get("Nobody.Owns", "Key")), (Some("1"), Some("V")));
    assert_eq!(copy("User.ini").get("DefaultPlayer", "Name"), Some("Saved"));
    assert!(!copy("Postal2.ini").has_section("FPSGame.SlotInfoMgr"));
    let steps = vm.find_class("Engine", "Steps").unwrap();
    assert_eq!(vm.store.default_value(steps, "Count"), Some(Value::Int(3)));
    keep_copies(written);
    let mut vm = Vm::new(loader);
    vm.set_config_files(ConfigFiles { copies_dir: Some(copies), ..ConfigFiles::default() });
    assert_eq!(vm.config_file("SavedGameInfo").ini.get_all("FPSGame.SlotInfoMgr", "Slots").count(), 2, "the save slots stay listed");
    let after: Vec<Vec<u8>> = ["Postal2.ini", "User.ini", "SavedGameInfo.ini", "Default.ini"].map(|name| std::fs::read(system.join(name)).unwrap()).into();
    assert_eq!(after, install, "the install's files are never written");
}

#[test]
fn the_migration_leaves_a_file_our_copy_already_holds() {
    let (_root, system, copies) = temp_game("config-legacy-newer-copy");
    std::fs::write(system.join("Postal2.exe"), b"").unwrap();
    std::fs::write(system.join("Postal2.ini"), "[URL]
Port=7777
").unwrap();
    std::fs::write(system.join("User.ini"), "[DefaultPlayer]
Name=Dude
").unwrap();
    std::fs::create_dir_all(copies.join("System")).unwrap();
    std::fs::write(copies.join("System").join("User.ini"), "[DefaultPlayer]
Name=Newer
").unwrap();
    let loader = Loader::open(&system).unwrap();
    let mut vm = Vm::new(&loader);
    let legacy = Ini::parse("[DefaultPlayer]
Name=Saved
[URL]
Port=1
");
    vm.set_config_files(ConfigFiles { copies_dir: Some(copies), legacy, ..ConfigFiles::default() });
    vm.migrate_legacy_settings();
    assert_eq!(vm.config_value(ConfigFile::User, "DefaultPlayer", "Name").as_deref(), Some("Newer"));
    assert_eq!(vm.config_value(ConfigFile::System, "URL", "Port").as_deref(), Some("1"));
}

#[test]
fn a_config_object_in_a_remapped_package_loads_from_the_target() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let (_root, system, _) = temp_game("config-remap");
    let mut engine = PackageBuilder::new("Engine");
    let class = engine.class("Thing", None);
    engine.class_flags(class, CLASS_CONFIG);
    engine.property(class, "Target", PropertyType::Object, super::CPF_CONFIG);
    let mut new = PackageBuilder::new("New");
    new.class("Prop", None);
    for (file, package) in [("Engine.u", &engine), ("New.u", &new)] {
        std::fs::write(system.join(file), package.bytes()).unwrap();
    }
    std::fs::write(system.join("Postal2.exe"), b"").unwrap();
    std::fs::write(system.join("Postal2.ini"), "[Core.System]
Paths=*.u
[PackageRemap]
Old=New
[Engine.Thing]
Target=Class'Old.Prop'
").unwrap();
    let mut loader = Loader::open(&system).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    vm.set_config_files(ConfigFiles::default());
    let (thing, prop) = (vm.find_class("Engine", "Thing").unwrap(), vm.find_class("New", "Prop").unwrap());
    assert_eq!(vm.store.default_value(thing, "Target"), Some(Value::Object(Some(vm.class_object(prop)))));
}

#[test]
fn modern_settings_keep_their_section_when_another_device_is_chosen_and_saved_games_follow_the_launch_option() {
    let (_root, system, copies) = temp_game("config-modern-section");
    std::fs::write(system.join("Postal2.exe"), b"").unwrap();
    std::fs::write(system.join("Postal2.ini"), "[Engine.Engine]
RenderDevice=D3DDrv.D3DRenderDevice
[D3DDrv.D3DRenderDevice]
ModernBloom=7
").unwrap();
    std::fs::write(system.join("Slots.ini"), "[FPSGame.SlotInfoMgr]
Slots=(Name=\"A\")
").unwrap();
    let loader = Loader::open(&system).unwrap();
    let mut vm = Vm::new(&loader);
    vm.set_config_files(ConfigFiles { copies_dir: Some(copies), saved_game_ini: Some("Slots.ini".into()), ..ConfigFiles::default() });
    assert_eq!(vm.get_command("ini:Engine.Engine.RenderDevice ModernBloom"), "7");
    vm.set_command("ini:Engine.Engine.RenderDevice ModernBloom 3").unwrap();
    vm.save_setting(super::SYSTEM, super::ENGINE_SECTION, "RenderDevice", "OpenGLDrv.OpenGLRenderDevice");
    assert_eq!(vm.get_command("ini:Engine.Engine.RenderDevice ModernBloom"), "3");
    assert_eq!(vm.config_value(ConfigFile::System, p2_handoff::MODERN_SETTINGS_SECTION, "ModernBloom").as_deref(), Some("3"));
    assert_eq!(vm.config_file("SavedGameInfo").ini.get("FPSGame.SlotInfoMgr", "Slots"), Some("(Name=\"A\")"));
}

#[test]
fn settings_an_earlier_build_saved_reach_the_file_each_class_reads() {
    let (_root, system, copies) = temp_game("config-legacy-files");
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    for (name, config) in [("Slots", "SavedGameInfo"), ("Pawn", "User"), ("Game", "System")] {
        let class = package.class(name, None);
        package.class_flags(class, CLASS_CONFIG);
        package.class_config(class, config);
        package.int_property(class, "Count", super::CPF_CONFIG);
    }
    std::fs::write(system.join("Engine.u"), package.bytes()).unwrap();
    std::fs::write(system.join("Postal2.exe"), b"").unwrap();
    std::fs::write(system.join("Postal2.ini"), "[Core.System]\nPaths=*.u\n[URL]\nPort=7777\n").unwrap();
    std::fs::write(system.join("User.ini"), "[DefaultPlayer]\nName=Dude\n").unwrap();
    std::fs::write(system.join("SavedGameInfo.ini"), "[Engine.Slots]\nCount=1\n").unwrap();
    let legacy = Ini::parse("[Engine.Slots]\nCount=7\n[Engine.Pawn]\nCount=8\n[Engine.Game]\nCount=9\n[URL]\nPort=1\n[DefaultPlayer]\nName=Saved\n");
    let mut loader = Loader::open(&system).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    vm.set_config_files(ConfigFiles { copies_dir: Some(copies), legacy, ..ConfigFiles::default() });
    vm.set_config_string(super::SYSTEM, "LevelLoadingData", "Map", "Town");
    let count = |vm: &mut Vm<_>, class: &str| {
        let class = vm.find_class("Engine", class).unwrap();
        vm.store.default_value(class, "Count")
    };
    assert_eq!([count(&mut vm, "Slots"), count(&mut vm, "Pawn"), count(&mut vm, "Game")], [Some(Value::Int(7)), Some(Value::Int(8)), Some(Value::Int(9))]);
    assert_eq!(vm.config_value(ConfigFile::System, "URL", "Port").as_deref(), Some("1"));
    assert_eq!(vm.config_value(ConfigFile::User, "DefaultPlayer", "Name").as_deref(), Some("Saved"));
    assert_eq!(vm.config_value(ConfigFile::System, "Engine.Pawn", "Count"), None);
    assert_eq!(vm.config_value(ConfigFile::User, "Engine.Pawn", "Count").as_deref(), Some("8"));
    let written = vm.take_changed_configs();
    let system_copy = written.iter().find(|changed| changed.file == Some(ConfigFile::System)).expect("the system ini is written");
    assert_eq!(system_copy.text.get("Engine.Game", "Count"), Some("9"), "a class loaded after the first write still reaches our copy");
    assert!(!system_copy.text.has_section("Engine.Slots") && !system_copy.text.has_section("Engine.Pawn"));
}

fn imported<L: LoaderRef>(vm: &mut Vm<L>, ty: &Type, detail: TypeDetail<'_>, text: &str, port: Port, start: Value) -> (Value, Option<String>) {
    let mut slot = start;
    let rest = vm.import_text(ty, detail, text, port, &mut slot).map(str::to_owned);
    (slot, rest)
}

#[test]
fn config_text_imports_each_type_as_retail() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let plain = TypeDetail::default();
    let mut import = |ty: &Type, text: &str, port: Port, start: Value| imported(&mut vm, ty, plain, text, port, start);
    assert_eq!(import(&Type::Int, "12abc", Port::Plain, Value::Int(7)), (Value::Int(12), Some("abc".into())));
    assert_eq!(import(&Type::Int, " 5", Port::Plain, Value::Int(7)), (Value::Int(7), Some(" 5".into())));
    assert_eq!(import(&Type::Int, "+5", Port::Plain, Value::Int(7)), (Value::Int(7), Some("+5".into())));
    assert_eq!(import(&Type::Int, "1e3", Port::Plain, Value::Int(7)), (Value::Int(1), Some("e3".into())));
    assert_eq!(import(&Type::Float, "", Port::Plain, Value::Float(2.0)), (Value::Float(0.0), Some("".into())));
    assert_eq!(import(&Type::Float, " 1.5f,x", Port::Plain, Value::Float(2.0)), (Value::Float(1.5), Some(",x".into())));
    assert_eq!(import(&Type::Bool, "True;x", Port::Plain, Value::Bool(false)), (Value::Bool(true), Some(";x".into())));
    assert_eq!(import(&Type::Bool, "yes", Port::Plain, Value::Bool(false)), (Value::Bool(false), None));
    assert_eq!(import(&Type::Bool, " True", Port::Plain, Value::Bool(false)), (Value::Bool(false), None));
    assert_eq!(import(&Type::Byte, "300", Port::Plain, Value::Byte(1)), (Value::Byte(44), Some("".into())));
    assert_eq!(import(&Type::Byte, "x", Port::Plain, Value::Byte(1)), (Value::Byte(1), None));
    assert_eq!(import(&Type::Str, "  padded  ", Port::Plain, Value::Str("".into())), (Value::Str("  padded  ".into()), Some("  padded  ".into())));
    assert_eq!(import(&Type::Str, "\"a,b\",x", Port::Delimited, Value::Str("".into())), (Value::Str("a,b".into()), Some(",x".into())));
    assert_eq!(import(&Type::Str, "a.b", Port::Delimited, Value::Str("".into())), (Value::Str("a".into()), Some(".b".into())));
    assert_eq!(import(&Type::Name, "", Port::Plain, Value::Name(NameId(3))), (Value::Name(NameId::NONE), Some("".into())));
    let long = "A".repeat(1100);
    assert_eq!(import(&Type::Name, &long, Port::Plain, Value::Name(NameId::NONE)), (Value::Name(NameId::NONE), None));
    let bandit = vm.intern("Bandit");
    assert_eq!(imported(&mut vm, &Type::Name, plain, "Bandit #2", Port::Plain, Value::Name(NameId::NONE)), (Value::Name(bandit), Some(" #2".into())));
    let pkg = vm.intern("Pkg");
    assert_eq!(imported(&mut vm, &Type::Name, plain, "Pkg.Thing", Port::Plain, Value::Name(NameId::NONE)), (Value::Name(pkg), Some(".Thing".into())));
    let names: Vec<String> = ["MRL_Low", "MRL_High"].map(str::to_owned).into();
    let levels = TypeDetail { enum_names: Some(names.as_slice()), class: None };
    let mut level = |text: &str| imported(&mut vm, &Type::Byte, levels, text, Port::Plain, Value::Byte(0));
    assert_eq!(level("MRL_High"), (Value::Byte(1), Some("".into())));
    assert_eq!(level("mrl_high,x"), (Value::Byte(1), Some(",x".into())));
    assert_eq!(level("1"), (Value::Byte(0), None));
}

fn item_layout() -> std::sync::Arc<StructLayout> {
    let field = |name: &str, ty: Type, array_dim: u32, flags: u32| FieldLayout { name: name.into(), array_dim, flags, ty };
    let fields = vec![
        field("R", Type::Byte, 1, 0),
        field("G", Type::Byte, 1, 0),
        field("Text", Type::Str, 3, 0),
        field("Hidden", Type::Int, 1, CPF_TRANSIENT),
        field("Shown", Type::Int, 1, CPF_TRANSIENT | CPF_EDIT),
    ];
    std::sync::Arc::new(StructLayout::new("Item".into(), fields, 0, None))
}

fn item(r: u8, g: u8, text: [&str; 3], hidden: i32, shown: i32) -> Value {
    let text = Value::Array(text.iter().map(|text| Value::Str((*text).into())).collect());
    Value::Struct(vec![Value::Byte(r), Value::Byte(g), text, Value::Int(hidden), Value::Int(shown)])
}

#[test]
fn a_struct_imports_into_its_current_members_and_keeps_what_it_read_before_a_break() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let ty = Type::Struct(item_layout());
    let start = item(1, 2, ["a", "b", "c"], 5, 6);
    let mut import = |text: &str| imported(&mut vm, &ty, TypeDetail::default(), text, Port::Plain, start.clone());
    assert_eq!(import("(R=255)"), (item(255, 2, ["a", "b", "c"], 5, 6), Some("".into())));
    assert_eq!(import("(R=9, G=8)"), (item(9, 2, ["a", "b", "c"], 5, 6), Some("".into())));
    assert_eq!(import("(Text[0]=\"eng\",Text[1]=\"rus\",Text[2]=\"cut"), (item(1, 2, ["eng", "rus", "c"], 5, 6), None));
    assert_eq!(import("(Hidden=1,Shown=2)"), (item(1, 2, ["a", "b", "c"], 5, 2), Some("".into())));
    assert_eq!(import("(Text[3]=\"x\",Odd=(1,2),R=3)tail"), (item(3, 2, ["a", "b", "c"], 5, 6), Some("tail".into())));
    assert_eq!(import("R=1"), (start.clone(), None));
    assert_eq!(import("(R=1"), (item(1, 2, ["a", "b", "c"], 5, 6), None));
    assert_eq!(import("(R=7,G=x)"), (item(7, 2, ["a", "b", "c"], 5, 6), None));
}

#[test]
fn export_writes_enum_names_ported_members_and_each_element() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let vm = Vm::new(&loader);
    let layout = item_layout();
    assert_eq!(vm.export_text(&layout, &item(1, 2, ["a", "b", "c"], 5, 6), None), "(R=1,G=2,Text[0]=\"a\",Text[1]=\"b\",Text[2]=\"c\",Shown=6)");
    let names: Vec<String> = ["MRL_Low", "MRL_High"].map(str::to_owned).into();
    assert_eq!(vm.item_text(&Type::Byte, Some(&names), &Value::Byte(1), Port::Plain, None), "MRL_High");
    assert_eq!(vm.item_text(&Type::Byte, Some(&names), &Value::Byte(5), Port::Plain, None), "(INVALID)");
    let list = Value::Array(vec![Value::Byte(0), Value::Byte(1)]);
    assert_eq!(vm.item_text(&Type::Array(Box::new(Type::Byte)), Some(&names), &list, Port::Plain, None), "(MRL_Low,MRL_High)");
    assert_eq!(vm.item_text(&Type::Str, None, &Value::Str("a b".into()), Port::Plain, None), "a b");
}

#[test]
fn a_class_value_must_name_a_class_under_the_required_parent() {
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.class("Pawn", Some(actor));
    package.class("Other", None);
    let mut vm = fixture_vm(&package, "config-class-import");
    let pawn = vm.find_class("Fixture", "Pawn").unwrap();
    let pawn = Value::Object(Some(vm.class_object(pawn)));
    let actors = ObjectClass { class: NAME_CLASS.into(), meta_class: Some("Actor".into()), travel_actor: false };
    let classes = TypeDetail { enum_names: None, class: Some(&actors) };
    let mut import = |text: &str, start: Value| imported(&mut vm, &Type::Class, classes, text, Port::Plain, start);
    assert_eq!(import("Class'Fixture.Pawn'", Value::Object(None)), (pawn.clone(), Some("".into())));
    assert_eq!(import("Fixture.Pawn)x", Value::Object(None)), (pawn.clone(), Some("x".into())));
    assert_eq!(import("Class'Fixture.Other'", pawn.clone()), (Value::Object(None), Some("".into())));
    assert_eq!(import("Nowhere'Fixture.Pawn'", pawn.clone()), (pawn.clone(), None));
    let textures = ObjectClass { class: "Texture".into(), meta_class: None, travel_actor: false };
    let detail = TypeDetail { enum_names: None, class: Some(&textures) };
    assert_eq!(imported(&mut vm, &Type::Object, detail, "Fixture.Pawn", Port::Plain, pawn.clone()), (Value::Object(None), None));
    let field = |name: &str, ty: Type| FieldLayout { name: name.into(), array_dim: 1, flags: 0, ty };
    let pair = std::sync::Arc::new(StructLayout::new("Pair".into(), vec![field("A", Type::Object), field("B", Type::Int)], 0, None));
    let start = Value::Struct(vec![Value::Object(None), Value::Int(7)]);
    let after_path = imported(&mut vm, &Type::Struct(pair), TypeDetail::default(), "(A=Fixture.Pawn,B=2)", Port::Plain, start);
    assert_eq!(after_path, (Value::Struct(vec![pawn.clone(), Value::Int(7)]), None));
    let list = imported(&mut vm, &Type::Array(Box::new(Type::Object)), TypeDetail::default(), "(Fixture.Pawn,Fixture.Pawn)", Port::Plain, Value::Array(Vec::new()));
    assert_eq!(list, (Value::Array(vec![pawn]), None));
}

#[test]
fn a_reference_to_a_class_only_native_code_declares_is_found_loaded_and_saved() {
    use p2_test_package::PropertyType;
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let sound = package.import("Engine", (NAME_CORE, NAME_CLASS), "Sound");
    package.object(sound, "Line");
    let class = package.class("Thing", None);
    package.class_flags(class, CLASS_CONFIG);
    package.property(class, "Song", PropertyType::ObjectOf(sound), super::CPF_CONFIG);
    let mut vm = fixture_vm(&package, "config-native-class");
    let mut import = |text: &str| imported(&mut vm, &Type::Object, TypeDetail::default(), text, Port::Plain, Value::Int(1));
    let (Value::Object(Some(line)), Some(rest)) = import("Sound'Fixture.Line'") else { panic!("no sound") };
    assert_eq!(rest, "");
    assert_eq!(import("Engine.Sound'Fixture.Line'"), (Value::Object(Some(line)), Some("".into())));
    assert_eq!(import("Core.Sound'Fixture.Line'"), (Value::Int(1), None));
    assert_eq!(vm.store.name(vm.store.object(line).class_name), "Sound");
    vm.add_config("System", Ini::parse("[Fixture.Thing]\nSong=Sound'Fixture.Line'\n"));
    let class = vm.find_class("Fixture", "Thing").unwrap();
    assert_eq!(vm.store.default_value(class, "Song"), Some(Value::Object(Some(line))));
    let object = vm.new_object(class, None);
    vm.call_native("StaticSaveConfig", Some(object), &mut []).unwrap();
    let saved = system_written(&mut vm);
    assert_eq!(saved.get("Fixture.Thing", "Song"), Some("Sound'Fixture.Line'"));
    let mut restarted = fixture_vm(&package, "config-native-class");
    restarted.add_config("System", saved);
    let class = restarted.find_class("Fixture", "Thing").unwrap();
    let Some(Value::Object(Some(song))) = restarted.store.default_value(class, "Song") else { panic!("no song") };
    assert_eq!(restarted.store.object(song).path, "Fixture.Line");
}

fn stat_fixture(package: &mut p2_test_package::PackageBuilder) -> i32 {
    use p2_test_package::PropertyType;
    let stat = package.enumeration("EStat", &["STAT_None", "STAT_Kills"]);
    let entry = package.struct_type("Entry");
    package.property(entry, "Kind", PropertyType::Enum(stat), 0);
    package.int_property(entry, "Value", 0);
    let class = package.class("Thing", None);
    package.class_flags(class, CLASS_CONFIG);
    package.property(class, "Level", PropertyType::Enum(stat), super::CPF_CONFIG);
    package.array_property(class, "Levels", PropertyType::Enum(stat), super::CPF_CONFIG);
    package.property(class, "Stat", PropertyType::Struct(entry), super::CPF_CONFIG);
    package.array_property(class, "Stats", PropertyType::Struct(entry), super::CPF_CONFIG);
    class
}

#[test]
fn enums_by_name_and_empty_static_elements_load_as_retail() {
    use p2_test_package::PropertyType;
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    let class = stat_fixture(&mut package);
    let names = package.property(class, "Names", PropertyType::Str, super::CPF_CONFIG);
    package.array_dim(names, 3);
    let speeds = package.property(class, "Speeds", PropertyType::Float, super::CPF_CONFIG);
    package.array_dim(speeds, 2);
    let counts = package.int_property(class, "Counts", super::CPF_CONFIG);
    package.array_dim(counts, 2);
    let mut vm = fixture_vm(&package, "config-enums-static");
    vm.add_config("System", Ini::parse("[Engine.Thing]\nLevel=stat_kills\nLevels=STAT_Kills\nLevels=1\nStat=(Kind=STAT_Kills,Value=2)\nNames[1]=b\nSpeeds[1]=2.5\nCounts[1]=4\n"));
    let class = vm.find_class("Engine", "Thing").unwrap();
    let get = |vm: &Vm<_>, name: &str| vm.store.default_value(class, name);
    let strings = |texts: [&str; 3]| Some(Value::Array(texts.iter().map(|text| Value::Str((*text).into())).collect()));
    assert_eq!(get(&vm, "Level"), Some(Value::Byte(1)));
    assert_eq!(get(&vm, "Levels"), Some(Value::Array(vec![Value::Byte(1), Value::Byte(0)])));
    assert_eq!(get(&vm, "Stat"), Some(Value::Struct(vec![Value::Byte(1), Value::Int(2)])));
    assert_eq!(get(&vm, "Names"), strings(["", "b", ""]));
    assert_eq!(get(&vm, "Speeds"), Some(Value::Array(vec![Value::Float(0.0), Value::Float(2.5)])));
    vm.add_config("System", Ini::parse("[Engine.Thing]\nLevel=STAT_None\n"));
    vm.reset_config(class).unwrap();
    assert_eq!([get(&vm, "Level"), get(&vm, "Levels")], [Some(Value::Byte(0)), Some(Value::Array(Vec::new()))]);
    vm.add_config("System", Ini::parse("[Engine.Thing]\nNames[1]=\nSpeeds[1]=\nCounts[1]=\n"));
    vm.reset_config(class).unwrap();
    assert_eq!(get(&vm, "Names"), strings(["", "", ""]));
    assert_eq!(get(&vm, "Speeds"), Some(Value::Array(vec![Value::Float(0.0), Value::Float(0.0)])));
    assert_eq!(get(&vm, "Counts"), Some(Value::Array(vec![Value::Int(0), Value::Int(4)])));
}

#[test]
fn enum_numbers_and_bare_paths_earlier_builds_saved_are_rewritten_as_retail_text() {
    use p2_test_package::PropertyType;
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    let class = stat_fixture(&mut package);
    package.property(class, "Target", PropertyType::Object, super::CPF_CONFIG);
    let mut vm = fixture_vm(&package, "config-saved-migration");
    std::fs::write(vm.loader.system_dir().join(super::SYSTEM_INI), "[Engine.Thing]\nStat=(Kind=1,Value=5)\nLevel=2\n").unwrap();
    let legacy = Ini::parse("[Engine.Thing]\nLevel=1\nLevels=1\nLevels=STAT_None\nStats=(Kind=1,Value=2)\nStats=(Kind=STAT_None,Value=3)\nTarget=Engine.Thing\n");
    vm.set_config_files(ConfigFiles { legacy, ..ConfigFiles::default() });
    let class = vm.find_class("Engine", "Thing").unwrap();
    let thing = Value::Object(Some(vm.class_object(class)));
    let get = |vm: &Vm<_>, name: &str| vm.store.default_value(class, name);
    let stat = |kind: u8, value: i32| Value::Struct(vec![Value::Byte(kind), Value::Int(value)]);
    assert_eq!(get(&vm, "Stat"), Some(stat(0, 0)));
    assert_eq!(get(&vm, "Level"), Some(Value::Byte(1)));
    assert_eq!(get(&vm, "Levels"), Some(Value::Array(vec![Value::Byte(1), Value::Byte(0)])));
    assert_eq!(get(&vm, "Stats"), Some(Value::Array(vec![stat(1, 2), stat(0, 3)])));
    assert_eq!(get(&vm, "Target"), Some(thing));
    let saved = system_written(&mut vm);
    let saved = |key: &str| saved.get_all("Engine.Thing", key).map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(saved("Level"), ["STAT_Kills"]);
    assert_eq!(saved("Levels"), ["STAT_Kills", "STAT_None"]);
    assert_eq!(saved("Stats"), ["(Kind=STAT_Kills,Value=2)", "(Kind=STAT_None,Value=3)"]);
    assert_eq!(saved("Target"), ["Class'Engine.Thing'"]);
    assert_eq!(vm.config_value(ConfigFile::System, "Engine.Thing", "Stat").as_deref(), Some("(Kind=1,Value=5)"));
}

#[test]
fn config_values_load_and_save_as_retail_text() {
    use super::CPF_CONFIG;
    use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Engine");
    let color = package.struct_type("Color");
    for member in ["R", "G"] {
        package.property(color, member, PropertyType::Byte, 0);
    }
    let class = package.class("Thing", None);
    package.class_flags(class, CLASS_CONFIG);
    package.int_property(class, "Count", CPF_CONFIG);
    for (name, ty) in [("Speed", PropertyType::Float), ("bOn", PropertyType::Bool), ("Tag", PropertyType::Name), ("Msg", PropertyType::Str), ("Long", PropertyType::Str), ("Target", PropertyType::Object), ("Tint", PropertyType::Struct(color))] {
        package.property(class, name, ty, CPF_CONFIG);
    }
    package.array_property(class, "Items", PropertyType::Int, CPF_CONFIG);
    package.default_int(class, "Count", 7);
    package.default_value(class, "Speed", DefaultValue::Float(1.5));
    package.default_value(class, "bOn", DefaultValue::Bool(true));
    let mut vm = fixture_vm(&package, "config-retail-text");
    let long = "x".repeat(1100);
    let system = format!("[Engine.Thing]\nCount= 5\nSpeed=\nbOn=yes\nTag=Bandit #2\nMsg=Say \"hi\"\nLong={long}\nTarget=Class'Engine.Thing'\nItems=1\nItems=x\nTint=(R=1,G=2)\n");
    vm.add_config("System", Ini::parse(&system));
    let class = vm.find_class("Engine", "Thing").unwrap();
    let thing = Value::Object(Some(vm.class_object(class)));
    let bandit = vm.intern("Bandit");
    let get = |vm: &Vm<_>, name: &str| vm.store.default_value(class, name);
    assert_eq!(get(&vm, "Count"), Some(Value::Int(7)));
    assert_eq!(get(&vm, "Speed"), Some(Value::Float(0.0)));
    assert_eq!(get(&vm, "bOn"), Some(Value::Bool(true)));
    assert_eq!(get(&vm, "Tag"), Some(Value::Name(bandit)));
    assert_eq!(get(&vm, "Msg"), Some(Value::Str("Say \"hi\"".into())));
    assert_eq!(get(&vm, "Long"), Some(Value::Str(long[..1023].into())));
    assert_eq!(get(&vm, "Target"), Some(thing));
    assert_eq!(get(&vm, "Items"), Some(Value::Array(vec![Value::Int(1), Value::Int(0)])));
    assert_eq!(get(&vm, "Tint"), Some(Value::Struct(vec![Value::Byte(1), Value::Byte(2)])));
    let object = vm.new_object(class, None);
    vm.call_native("StaticSaveConfig", Some(object), &mut []).unwrap();
    let saved = system_written(&mut vm);
    let saved = |key: &str| saved.get("Engine.Thing", key).map(str::to_owned);
    assert_eq!([saved("Target"), saved("Tint"), saved("Msg")], [Some("Class'Engine.Thing'".into()), Some("(R=1,G=2)".into()), Some("Say \"hi\"".into())]);
}

#[test]
fn a_bare_object_path_is_found_only_among_objects_of_the_property_class() {
    use p2_test_package::PropertyType;
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    let actor = package.class("Actor", None);
    let class = package.class("Thing", None);
    package.class_flags(class, CLASS_CONFIG);
    package.property(class, "Any", PropertyType::Object, super::CPF_CONFIG);
    package.property(class, "One", PropertyType::ObjectOf(actor), super::CPF_CONFIG);
    package.array_property(class, "Many", PropertyType::ObjectOf(actor), super::CPF_CONFIG);
    let mut vm = fixture_vm(&package, "config-object-class");
    vm.add_config("System", Ini::parse("[Engine.Thing]
Any=Engine.Thing
One=Engine.Thing
Many=Engine.Thing
"));
    let class = vm.find_class("Engine", "Thing").unwrap();
    let thing = Value::Object(Some(vm.class_object(class)));
    let values = ["Any", "One", "Many"].map(|name| vm.store.default_value(class, name));
    assert_eq!(values, [Some(thing), Some(Value::Object(None)), Some(Value::Array(vec![Value::Object(None)]))]);
}

#[test]
fn a_config_array_empties_when_its_section_lacks_the_key_and_stays_without_the_section() {
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    let class = package.class("Thing", None);
    package.class_flags(class, CLASS_CONFIG);
    package.array_property(class, "Items", p2_test_package::PropertyType::Int, super::CPF_CONFIG);
    package.int_property(class, "Count", super::CPF_CONFIG);
    let mut vm = fixture_vm(&package, "config-array-section");
    vm.add_config("System", Ini::parse("[Engine.Thing]\nItems=3\nCount=4\n"));
    let class = vm.find_class("Engine", "Thing").unwrap();
    let reload = |vm: &mut Vm<_>, text: &str| {
        vm.add_config("System", Ini::parse(text));
        vm.reset_config(class).unwrap();
        [vm.store.default_value(class, "Items"), vm.store.default_value(class, "Count")]
    };
    assert_eq!(reload(&mut vm, "[Other]\nItems=9\n"), [Some(Value::Array(vec![Value::Int(3)])), Some(Value::Int(4))]);
    assert_eq!(reload(&mut vm, "[Engine.Thing]\n"), [Some(Value::Array(Vec::new())), Some(Value::Int(4))]);
}

#[test]
fn a_config_name_reads_its_ini_from_the_system_folder() {
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    package.class("Actor", None);
    let dir = package.write_to_temp("config-named-ini").unwrap();
    std::fs::write(dir.join("SavedGameInfo.ini"), "[FPSGame.SlotInfoMgr]
Slots=(Name=\"A\")
").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    assert_eq!(vm.config_file("SavedGameInfo").ini.get("FPSGame.SlotInfoMgr", "Slots"), Some("(Name=\"A\")"));
    assert_eq!(vm.config_file("Missing").ini.to_text(), "");
}

#[test]
fn a_duplicated_key_binds_and_sets_its_last_line() {
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    let class = package.class("Thing", None);
    package.class_flags(class, CLASS_CONFIG);
    package.int_property(class, "Count", super::CPF_CONFIG);
    let dir = package.write_to_temp("config-last-line").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    vm.add_config("System", Ini::parse("[Engine.Thing]\nCount=1\nCount=2\n"));
    let class = vm.find_class("Engine", "Thing").unwrap();
    assert_eq!(vm.store.default_value(class, "Count"), Some(Value::Int(2)));
    vm.set_config_string("System", "Engine.Thing", "Count", "3");
    assert_eq!(vm.config_value(ConfigFile::System, "Engine.Thing", "Count").as_deref(), Some("3"));
    assert_eq!(vm.config_values(ConfigFile::System, "Engine.Thing", "Count").collect::<Vec<_>>(), ["1", "3"]);
}

#[test]
fn splits_outside_brackets_and_quotes() {
    assert_eq!(split_top_level("X=1,V=(A=2,B=3),S=\"p,q\""), ["X=1", "V=(A=2,B=3)", "S=\"p,q\""]);
    let fields: Vec<_> = tuple_fields(" (Name=A.B, Desc=\"p,q\",V=(C=1,D=2),bare)").collect();
    assert_eq!(fields, [("Name", "A.B"), ("Desc", "p,q"), ("V", "(C=1,D=2)")]);
}

#[test]
fn imports_lists_in_brackets() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let text = Type::Array(Box::new(Type::Str));
    let strings = |items: &[&str]| Value::Array(items.iter().map(|item| Value::Str((*item).into())).collect());
    assert_eq!(vm.import(&text, r#"("a,b","(c)")"#), Some(strings(&["a,b", "(c)"])));
    assert_eq!(vm.import(&text, "()"), Some(strings(&[])));
    let numbers = Type::Array(Box::new(Type::Int));
    assert_eq!(vm.import(&numbers, "(3,,)"), Some(Value::Array(vec![Value::Int(3), Value::Int(0)])));
    assert_eq!(vm.import(&numbers, "3"), None);
    let nested = Type::Array(Box::new(numbers));
    assert_eq!(vm.import(&nested, "((1),())"), Some(Value::Array(vec![Value::Array(vec![Value::Int(1)]), Value::Array(Vec::new())])));
}

#[test]
fn imports_an_object_with_the_class_written() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let Some(Value::Object(Some(sound))) = vm.import(&Type::Object, "Sound'Pack.Line'") else { panic!("no object") };
    assert_eq!(vm.store.object(sound).path, "Pack.Line");
    assert_eq!(vm.store.name(vm.store.object(sound).class_name), "Sound");
}

#[test]
fn default_player_options_fill_the_url() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.add_config("User", Ini::parse("[DefaultPlayer]\nName=Player\nClass=GameTypes.AWPostalDude\nteam=255\n"));
    let mut url = crate::TravelUrl::parse("?load=20?NAME=Bob#Telepad");
    vm.add_default_player_options(&mut url);
    assert_eq!(url.options, ["load=20", "NAME=Bob", "Class=GameTypes.AWPostalDude", "team=255"]);
    assert_eq!(url.portal, "Telepad");
}

#[test]
fn save_config_without_script_class_saves_nothing() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let stub = vm.stub("Engine.Thing", "Object");
    for name in ["SaveConfig", "StaticSaveConfig"] {
        assert_eq!(vm.call_native(name, Some(stub), &mut []).unwrap(), None);
    }
    assert!(vm.take_changed_configs().is_empty());
}

#[test]
fn rolloff_is_the_setting_and_one_when_not_above_zero() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    assert_eq!(vm.audio().rolloff, 1.0);
    vm.add_config("System", Ini::parse("[ALAudio.ALAudioSubsystem]
Rolloff=0.900000
"));
    assert_eq!(vm.audio().rolloff, 0.9);
    vm.add_config("System", Ini::parse("[ALAudio.ALAudioSubsystem]
Rolloff=0
"));
    assert_eq!(vm.audio().rolloff, 1.0);
}

#[test]
fn music_volume_is_the_setting_unless_overridden() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.add_config("System", Ini::parse("[ALAudio.ALAudioSubsystem]
MusicVolume=0.1
"));
    let play = |vm: &mut Vm<&Loader>, override_volume: f32| {
        let handle = vm.call_native("PlayMusic", None, &mut [Value::Str("song.ogg".into()), Value::Float(0.0), Value::Float(override_volume)]);
        let volumes: Vec<f32> = vm
            .take_commands(|command| matches!(command, HostCommand::Music(_)))
            .filter_map(|command| if let HostCommand::Music(crate::MusicCommand::Play { volume, .. }) = command { Some(volume) } else { None })
            .collect();
        (handle.unwrap(), volumes)
    };
    assert_eq!(play(&mut vm, 0.0).1, [0.1]);
    assert_eq!(play(&mut vm, 0.5).1, [0.5]);
    assert_eq!(play(&mut vm, 3.0).1, [1.0]);
    vm.add_config("System", Ini::parse("[ALAudio.ALAudioSubsystem]
MusicVolume=0
"));
    assert_eq!(play(&mut vm, 0.0), (Some(Value::Int(0)), vec![]));
}

const MUTED_SONG: &str = "TestSong";
const SET_MUSIC_VOLUME: &str = "set ini:Engine.Engine.AudioDevice MusicVolume";
const SOUND_REBOOT: &str = "SOUND_REBOOT";
const STOP_EVERY_SOUND: [HostCommand; 1] = [HostCommand::StopSounds(crate::SoundStop::All)];

fn audio_after(vm: &mut Vm<&Loader>, native: &str, args: &mut [Value]) -> (Option<Value>, Vec<HostCommand>) {
    let answer = vm.call_native(native, None, args).unwrap();
    (answer, vm.take_commands(|command| matches!(command, HostCommand::Music(_) | HostCommand::StopSounds(_))).collect())
}

fn audio_after_command(vm: &mut Vm<&Loader>, command: &str) -> Vec<HostCommand> {
    let (answer, queued) = audio_after(vm, "ConsoleCommand", &mut [Value::Str(command.into())]);
    assert_eq!(answer, Some(Value::Str("".into())), "{command}");
    queued
}

fn mute_and_ask_for_a_song(vm: &mut Vm<&Loader>) {
    assert_eq!(audio_after_command(vm, &format!("{SET_MUSIC_VOLUME} 0")), [HostCommand::Music(crate::MusicCommand::SetVolume { volume: 0.0 })]);
    let mut args = [Value::Str(MUTED_SONG.into()), Value::Float(2.5), Value::Float(0.0), Value::Bool(false)];
    assert_eq!(audio_after(vm, "PlayMusic", &mut args), (Some(Value::Int(0)), vec![]));
}

fn stop_all_music(vm: &mut Vm<&Loader>) {
    let stopped = HostCommand::Music(crate::MusicCommand::StopAll { fade_out: 0.0 });
    assert_eq!(audio_after(vm, "StopAllMusic", &mut [Value::Float(0.0)]), (None, vec![stopped]));
}

fn unmuting_starts_the_song(vm: &mut Vm<&Loader>) {
    let queued = audio_after_command(vm, &format!("{SET_MUSIC_VOLUME} 0.5"));
    let [HostCommand::Music(crate::MusicCommand::Play { song, volume, fade_in, allow_pause, .. }), HostCommand::Music(crate::MusicCommand::SetVolume { volume: 0.5 })] = queued.as_slice() else { panic!("{queued:?}") };
    assert_eq!((song.as_str(), *volume, *fade_in, *allow_pause), (MUTED_SONG, 0.5, 0.0, true));
}

fn vm_with_devices(loader: &Loader) -> Vm<&Loader> {
    let mut vm = Vm::new(loader);
    vm.add_config("System", Ini::parse("[Engine.Engine]\nAudioDevice=ALAudio.ALAudioSubsystem\nViewportManager=WinDrv.WindowsClient\n"));
    vm
}

#[test]
fn live_music_levels_keep_their_order_between_two_script_starts() {
    use crate::MusicCommand::{Play, SetVolume};
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = vm_with_devices(&loader);
    for (name, level) in [("First", 0.25), ("Second", 2.0)] {
        let handle = vm.call_native("PlayMusic", None, &mut [Value::Str(name.into()), Value::Float(1.0), Value::Float(0.75)]).unwrap();
        assert!(matches!(handle, Some(Value::Int(id)) if id > 0));
        vm.set_command(&format!("ini:Engine.Engine.AudioDevice MusicVolume {level}")).unwrap();
    }
    let changes: Vec<_> = vm.take_commands(|command| matches!(command, HostCommand::Music(_))).collect();
    assert!(matches!(changes.as_slice(), [
        HostCommand::Music(Play { volume: 0.75, .. }), HostCommand::Music(SetVolume { volume: 0.25 }),
        HostCommand::Music(Play { volume: 0.75, .. }), HostCommand::Music(SetVolume { volume: 1.0 }),
    ]), "{changes:?}");
}

#[test]
fn a_song_asked_for_while_muted_starts_only_once_when_music_is_turned_up() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = vm_with_devices(&loader);
    mute_and_ask_for_a_song(&mut vm);
    stop_all_music(&mut vm);
    unmuting_starts_the_song(&mut vm);

    stop_all_music(&mut vm);
    let music_volume = format!("{SET_MUSIC_VOLUME} 0.4");
    for (command, queued) in [
        ("set ini:Engine.Engine.ViewportManager Brightness 0.7", vec![]),
        (music_volume.as_str(), vec![HostCommand::Music(crate::MusicCommand::SetVolume { volume: 0.4 })]),
        ("set ini:Engine.Engine.AudioDevice SoundVolume 0.3", vec![]),
        (SOUND_REBOOT, STOP_EVERY_SOUND.to_vec()),
    ] {
        assert_eq!(audio_after_command(&mut vm, command), queued, "{command}");
    }

    mute_and_ask_for_a_song(&mut vm);
    unmuting_starts_the_song(&mut vm);
}

#[test]
fn a_sound_reboot_forgets_the_song_asked_for_while_muted() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = vm_with_devices(&loader);
    mute_and_ask_for_a_song(&mut vm);
    assert_eq!(audio_after_command(&mut vm, SOUND_REBOOT), STOP_EVERY_SOUND);
    assert_eq!(audio_after_command(&mut vm, &format!("{SET_MUSIC_VOLUME} 0.5")), [HostCommand::Music(crate::MusicCommand::SetVolume { volume: 0.5 })]);
}

#[test]
fn a_key_set_from_the_controls_menu_is_bound_at_once_and_after_a_restart() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let user = Ini::parse("[Engine.Input]\nW=MoveForward\nSpace=Jump\n");
    let mut vm = Vm::new(&loader);
    vm.host.configs.enums.insert(crate::client::INPUT_KEYS.to_owned(), ["IK_W", "IK_Space"].map(str::to_owned).into());
    vm.add_config("User", user);
    vm.set_command("Input W Jump").unwrap();
    vm.set_command("input Space ").unwrap();
    assert_eq!((vm.key_binding("w"), vm.key_binding("space")), (Some("Jump"), None));
    let [saved] = <[_; 1]>::try_from(vm.take_changed_configs()).ok().expect("only the user ini is saved");
    assert_eq!(saved.file, Some(ConfigFile::User));
    let saved = saved.text;
    let mut restarted = Vm::new(&loader);
    restarted.add_config("User", saved);
    assert_eq!((restarted.key_binding("w"), restarted.key_binding("space")), (Some("Jump"), None));
}

#[test]
fn screen_flashes_follow_the_client_section_and_are_off_without_the_key() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.add_config("System", Ini::parse("[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n"));
    assert!(!vm.host.configs.screen_flashes());
    vm.add_config("System", Ini::parse("[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n[WinDrv.WindowsClient]\nScreenFlashes=True\n"));
    assert!(vm.host.configs.screen_flashes());
}

#[test]
fn video_menu_commands() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let system = "[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n\
                      [WinDrv.WindowsClient]\nBrightness=0.5\nStartupFullscreen=False\nFullscreenWindowed=True\n";
    vm.add_config("System", Ini::parse(system));
    let run = |vm: &mut Vm<&Loader>, command: &str| match vm.call_native("ConsoleCommand", None, &mut [Value::Str(command.into())]) {
        Ok(Some(Value::Str(answer))) => answer,
        other => panic!("{command}: {other:?}"),
    };
    assert_eq!(run(&mut vm, "get ini:Engine.Engine.ViewportManager Brightness"), "0.5".into());
    run(&mut vm, "set ini:Engine.Engine.ViewportManager Brightness 0.7");
    run(&mut vm, "Gamma 1.2");
    assert_eq!(run(&mut vm, "get ini:Engine.Engine.ViewportManager Brightness"), "0.7".into());
    let saved = system_written(&mut vm);
    assert_eq!((saved.get("WinDrv.WindowsClient", "Brightness"), saved.get("WinDrv.WindowsClient", "Gamma")), (Some("0.7"), Some("1.2")));
    assert!(vm.take_changed_configs().is_empty());
    assert_eq!(run(&mut vm, "GetFullScreen"), "False".into());
    run(&mut vm, "SetRes 1280x720x32f");
    assert_eq!(vm.take_commands(|command| matches!(command, HostCommand::Window(_))).collect::<Vec<_>>(), [HostCommand::Window(WindowRequest { size: Some([1280, 720]), fullscreen: true, borderless: true })]);
    assert_eq!(run(&mut vm, "get ini:Engine.Engine.ViewportManager FullscreenViewportY"), "720".into());
    run(&mut vm, "SetRes 1920x1080 - 16:9xF");
    assert_eq!(vm.take_commands(|command| matches!(command, HostCommand::Window(_))).collect::<Vec<_>>(), [HostCommand::Window(WindowRequest { size: Some([1920, 1080]), fullscreen: true, borderless: true })]);
    run(&mut vm, "ToggleFullScreen");
    assert_eq!(vm.take_commands(|command| matches!(command, HostCommand::Window(_))).collect::<Vec<_>>(), [HostCommand::Window(WindowRequest { size: None, fullscreen: false, borderless: true })]);
    assert_eq!(run(&mut vm, "GetFullScreen"), "False".into());
}

#[test]
fn the_real_window_size_replaces_a_stale_one_in_the_ini() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let system = "[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n\
                      [WinDrv.WindowsClient]\nStartupFullscreen=True\nFullscreenViewportX=1024\nFullscreenViewportY=768\n";
    vm.add_config("System", Ini::parse(system));
    vm.note_viewport([2560, 1440]).expect("noted");
    assert_eq!([vm.viewport_setting("FullscreenViewportX"), vm.viewport_setting("FullscreenViewportY")], ["2560", "1440"]);
    assert_eq!(system_written(&mut vm).get("WinDrv.WindowsClient", "FullscreenViewportX"), Some("2560"));
    vm.note_viewport([2560, 1440]).expect("noted");
    assert!(vm.take_changed_configs().is_empty());
    vm.note_viewport([0, 0]).expect("noted");
    assert_eq!(vm.viewport_setting("FullscreenViewportY"), "1440");
}

fn fixture_vm(package: &p2_test_package::PackageBuilder, dir: &str) -> Vm<std::sync::Arc<Loader>> {
    let dir = package.write_to_temp(dir).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(std::sync::Arc::new(loader))
}

#[test]
fn set_tells_each_live_actor_and_puts_a_mover_back_on_its_key() {
    use crate::classes;
    use p2_test_package::token::Token;
    use p2_test_package::{PackageBuilder, PropertyType, Script};
    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let actor = package.class("Actor", None);
    package.property(actor, "Location", PropertyType::Struct(vector), 0);
    let edits = package.int_property(actor, "Edits", 0);
    let edited = package.function(actor, "PostEditChange", 0);
    package.script(edited, Script::new().token(Token::Let).token(Token::InstanceVariable).object(edits).token(Token::IntConst).int(1).token(Token::Return).token(Token::Nothing));
    let mover = package.class("Mover", Some(actor));
    package.property(mover, "KeyNum", PropertyType::Byte, 0);
    for name in ["BasePos", "OldPos"] {
        package.property(mover, name, PropertyType::Struct(vector), 0);
    }
    let mut vm = fixture_vm(&package, "set-post-edit-change");
    let (actor, mover) = (vm.find_class("Fixture", "Actor").unwrap(), vm.find_class("Fixture", "Mover").unwrap());
    let (plain, door) = (vm.new_object(actor, None), vm.new_object(mover, None));
    vm.store.set(door, classes::Actor::Location, Value::Vector([10.0, 0.0, 0.0].into()));
    vm.store.set(door, classes::Mover::OldPos, Value::Vector([4.0, 0.0, 0.0].into()));
    vm.set_command("Fixture.Mover KeyNum 9").unwrap();
    assert_eq!([plain, door].map(|object| vm.store.get(object, "Edits")), [Some(Value::Int(0)), Some(Value::Int(1))]);
    assert_eq!(vm.store.read_or(door, classes::Mover::KeyNum, 0_u8), 7);
    assert_eq!([classes::Mover::BasePos, classes::Actor::Location].map(|property| vm.store.vector(door, property)), [p2_math::Vector::new(6.0, 0.0, 0.0); 2]);
    assert_eq!(vm.store.default_value(mover, classes::Mover::KeyNum), Some(Value::Byte(9)));
}

#[test]
fn set_casts_an_edited_projector_again_and_rebuilds_an_edited_fluid_grid() {
    use crate::{ProjectorEvent, classes};
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    let projector = package.class("Projector", Some(actor));
    package.int_property(projector, "MaxTraceDistance", 0);
    let fluid = package.class("FluidSurfaceInfo", Some(actor));
    for name in ["FluidXSize", "FluidYSize"] {
        package.int_property(fluid, name, 0);
    }
    let mut vm = fixture_vm(&package, "set-class-edits");
    let [projector, fluid] = ["Projector", "FluidSurfaceInfo"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    vm.set_command("Fixture.Projector MaxTraceDistance 30").unwrap();
    let cast: Vec<ProjectorEvent> = vm.host.commands.iter().filter_map(|command| if let HostCommand::Projector(event) = command { Some(*event) } else { None }).collect();
    assert_eq!(cast, [ProjectorEvent::Detach(projector), ProjectorEvent::Attach(projector)]);
    vm.set_command("Fixture.FluidSurfaceInfo FluidXSize 300").unwrap();
    assert_eq!(vm.store.read_or(fluid, classes::FluidSurfaceInfo::FluidXSize, 0), 256);
    assert_eq!(vm.actor_fx.fluid_inits, [fluid]);
}

#[test]
fn every_mode_change_after_the_first_window_tells_the_player_even_at_the_saved_size() {
    use p2_script::flags::CPF_PARM;
    use p2_test_package::token::Token;
    use p2_test_package::{PackageBuilder, PropertyType, Script};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("PlayerController", None);
    let width = package.int_property(class, "Width", 0);
    let changed = package.function(class, "ChangedResolution", 0);
    let new_x = package.int_property(changed, "NewX", CPF_PARM);
    package.int_property(changed, "NewY", CPF_PARM);
    package.property(changed, "bFullscreen", PropertyType::Bool, CPF_PARM);
    package.script(changed, Script::new().token(Token::Let).token(Token::InstanceVariable).object(width).token(Token::LocalVariable).object(new_x).token(Token::Return).token(Token::Nothing));
    let mut vm = fixture_vm(&package, "changed-resolution");
    let system = "[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n\
                      [WinDrv.WindowsClient]\nStartupFullscreen=False\nWindowedViewportX=800\nWindowedViewportY=600\n";
    vm.add_config("System", Ini::parse(system));
    let class = vm.find_class("Fixture", "PlayerController").unwrap();
    let player = vm.new_object(class, None);
    vm.set_player(player).unwrap();
    vm.note_viewport([800, 600]).unwrap();
    assert_eq!(vm.store.get(player, "Width"), Some(Value::Int(0)));
    vm.note_viewport([1024, 768]).unwrap();
    assert_eq!(vm.store.get(player, "Width"), Some(Value::Int(1024)));
    vm.store.set(player, "Width", Value::Int(0));
    vm.set_res("1024x768w").unwrap();
    assert_eq!(vm.store.get(player, "Width"), Some(Value::Int(1024)));
}

fn system_value<L: LoaderRef>(vm: &Vm<L>, section: &str, key: &str) -> Option<String> {
    vm.config_value(ConfigFile::System, section, key)
}

#[test]
fn a_save_reloads_every_subclass_from_its_own_ini_with_the_ancestor_sections_first() {
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    let base = package.class("Base", None);
    package.int_property(base, "Count", super::CPF_CONFIG);
    package.default_int(base, "Count", 1);
    let child = package.class("Child", Some(base));
    package.default_int(child, "Count", 5);
    let steps = package.class("Steps", Some(base));
    package.class_config(steps, "Steps");
    let late = package.class("Late", Some(base));
    package.default_int(late, "Count", 6);
    for class in [base, child, steps, late] {
        package.class_flags(class, CLASS_CONFIG);
    }
    let mut vm = fixture_vm(&package, "config-save-propagates");
    vm.add_config("Steps", Ini::parse("[Engine.Base]\nCount=9\n"));
    let [base, child, steps] = ["Base", "Child", "Steps"].map(|name| vm.find_class("Engine", name).unwrap());
    let count = |vm: &Vm<_>, class| vm.store.default_value(class, "Count");
    assert_eq!([count(&vm, child), count(&vm, steps)], [Some(Value::Int(5)), Some(Value::Int(1))]);
    let object = vm.new_object(base, None);
    vm.store.set(object, "Count", Value::Int(3));
    vm.call_native("SaveConfig", Some(object), &mut []).unwrap();
    assert_eq!(system_value(&vm, "Engine.Base", "Count").as_deref(), Some("3"));
    let late = vm.find_class("Engine", "Late").unwrap();
    assert_eq!([base, child, steps, late].map(|class| count(&vm, class)), [3, 3, 9, 3].map(|n| Some(Value::Int(n))));
}

#[test]
fn reset_copies_the_default_ini_section_and_reloads_subclasses_and_each_object() {
    use p2_test_package::Script;
    use p2_test_package::token::Token;
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    let edits = package.int_property(actor, "Edits", 0);
    let edited = package.function(actor, "PostEditChange", 0);
    package.script(edited, Script::new().token(Token::Let).token(Token::InstanceVariable).object(edits).token(Token::IntConst).int(1).token(Token::Return).token(Token::Nothing));
    let base = package.class("Base", Some(actor));
    package.int_property(base, "Count", super::CPF_CONFIG);
    let child = package.class("Child", Some(base));
    package.default_int(child, "Count", 5);
    let saved = package.class("Saved", Some(actor));
    package.class_config(saved, "SavedGameInfo");
    package.int_property(saved, "Count", super::CPF_CONFIG);
    for class in [base, child, saved] {
        package.class_flags(class, CLASS_CONFIG);
    }
    let mut vm = fixture_vm(&package, "config-reset");
    std::fs::write(vm.loader.system_dir().join(p2_package::DEFAULT_INI), "[Fixture.Base]\nCount=2\n[Fixture.Saved]\nCount=4\n").unwrap();
    vm.add_config("System", Ini::parse("[Fixture.Base]\nCount=7\n"));
    let [base, child, saved] = ["Base", "Child", "Saved"].map(|name| vm.find_class("Fixture", name).unwrap());
    let objects = [base, child].map(|class| vm.new_object(class, None));
    vm.call_native("ResetConfig", Some(objects[0]), &mut []).unwrap();
    assert_eq!(system_value(&vm, "Fixture.Base", "Count").as_deref(), Some("2"));
    assert_eq!([base, child].map(|class| vm.store.default_value(class, "Count")), [2, 2].map(|n| Some(Value::Int(n))));
    let expected = [Some(Value::Int(2)), Some(Value::Int(1))];
    assert_eq!(objects.map(|object| [vm.store.get(object, "Count"), vm.store.get(object, "Edits")]), [expected.clone(), expected]);
    let other = vm.new_object(saved, None);
    vm.call_native("ResetConfig", Some(other), &mut []).unwrap();
    assert_eq!(vm.store.get(other, "Edits"), Some(Value::Int(0)));
}

#[test]
fn console_set_and_get_find_a_bare_class_import_and_export_as_retail_and_save_the_whole_class() {
    use p2_test_package::PropertyType;
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let level = package.enumeration("ELevel", &["LEVEL_Low", "LEVEL_High"]);
    let color = package.struct_type("Color");
    for member in ["R", "G"] {
        package.property(color, member, PropertyType::Byte, 0);
    }
    let holder = package.class("Holder", None);
    package.int_property(holder, "Shared", super::CPF_CONFIG | super::CPF_GLOBAL_CONFIG);
    let dude = package.class("Dude", Some(holder));
    package.int_property(dude, "Count", super::CPF_CONFIG);
    package.property(dude, "Level", PropertyType::Enum(level), super::CPF_CONFIG);
    package.property(dude, "Tint", PropertyType::Struct(color), super::CPF_CONFIG);
    let names = package.property(dude, "Names", PropertyType::Str, super::CPF_CONFIG);
    package.array_dim(names, 2);
    package.int_property(dude, "Plain", 0);
    package.default_int(dude, "Count", 2);
    for class in [holder, dude] {
        package.class_flags(class, CLASS_CONFIG);
    }
    let mut vm = fixture_vm(&package, "console-set-get");
    let [holder, dude] = ["Holder", "Dude"].map(|name| vm.find_class("Fixture", name).unwrap());
    assert_eq!(vm.set_command("Dude Shared 4").unwrap(), "");
    assert_eq!([system_value(&vm, "Fixture.Holder", "Shared"), system_value(&vm, "Fixture.Dude", "Shared")], [Some("4".into()), None]);
    assert_eq!(vm.store.default_value(holder, "Shared"), Some(Value::Int(4)));
    assert_eq!(system_value(&vm, "Fixture.Dude", "Count").as_deref(), Some("2"));
    vm.set_command("\"Fixture.Dude\" Level LEVEL_High").unwrap();
    vm.set_command("Dude Tint (G=7)").unwrap();
    vm.set_command("Dude Names  two words").unwrap();
    assert_eq!(vm.store.default_value(dude, "Names"), Some(Value::Array(vec![Value::Str("two words".into()), Value::Str("".into())])));
    let get = |vm: &mut Vm<_>, query: &str| vm.get_command(query);
    assert_eq!(["Dude Level", "Dude Tint", "dude names", "Dude Plain"].map(|query| get(&mut vm, query)), ["LEVEL_High", "(R=0,G=7)", "two words", "0"]);
    assert_eq!(system_value(&vm, "Fixture.Dude", "Names[0]").as_deref(), Some("two words"));
    vm.take_changed_configs();
    vm.set_command("Dude Plain 3").unwrap();
    assert_eq!(system_written(&mut vm).get("Fixture.Dude", "Level"), Some("LEVEL_High"), "a property without config still saves the class");
    assert_eq!(vm.set_command("Nowhere Count 1").unwrap(), "Unrecognized class Nowhere");
    assert_eq!(get(&mut vm, "Dude Missing"), "Unrecognized property Missing");
    assert!(vm.take_changed_configs().is_empty());
}

#[test]
fn a_per_object_config_lives_in_the_ini_of_its_outer_and_needs_the_class_config_flag() {
    use p2_test_package::PropertyType;
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let object = package.class("Object", None);
    package.property(object, "Outer", PropertyType::Object, 0);
    let browser = package.class("Browser", Some(object));
    package.class_flags(browser, CLASS_CONFIG | p2_script::flags::CLASS_PER_OBJECT_CONFIG);
    package.int_property(browser, "Count", super::CPF_CONFIG);
    package.default_int(browser, "Count", 1);
    let loose = package.class("Loose", Some(object));
    package.class_flags(loose, p2_script::flags::CLASS_PER_OBJECT_CONFIG);
    package.int_property(loose, "Count", super::CPF_CONFIG);
    package.default_int(loose, "Count", 1);
    let mut vm = fixture_vm(&package, "config-per-object-outer");
    vm.add_config("System", Ini::parse("[Mine]\nCount=3\n[Free]\nCount=4\n[Lone]\nCount=5\n"));
    vm.add_config("Menu", Ini::parse("[Mine]\nCount=5\n"));
    let [object, browser, loose] = ["Object", "Browser", "Loose"].map(|name| vm.find_class("Fixture", name).unwrap());
    let menu = vm.new_object(object, Some("Menu"));
    let mine = vm.allocate_object(browser, Some("Mine"));
    vm.store.set(mine, crate::classes::Object::Outer, Value::Object(Some(menu)));
    vm.load_made_object_config(mine, browser);
    let (free, lone) = (vm.new_object(browser, Some("Free")), vm.new_object(loose, Some("Lone")));
    assert_eq!([mine, free, lone].map(|object| vm.store.get(object, "Count")), [5, 4, 1].map(|n| Some(Value::Int(n))));
    vm.store.set(mine, "Count", Value::Int(8));
    vm.call_native("SaveConfig", Some(mine), &mut []).unwrap();
    let written = vm.take_changed_configs();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].text.get("Mine", "Count"), Some("8"));
    assert_eq!(written[0].file, None);
}

#[test]
fn the_engine_classes_and_the_key_bind_section_follow_the_system_ini() {
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    let [engine, canvas] = ["GameEngine", "Canvas"].map(|name| package.class(name, None));
    package.class("MyEngine", Some(engine));
    package.class("MyCanvas", Some(canvas));
    let native_input = package.import("Engine", (NAME_CORE, NAME_CLASS), "Input");
    let mine = package.class("MyInput", Some(native_input));
    package.class("TheirInput", Some(mine));
    package.class("Unrelated", None);
    let mut vm = fixture_vm(&package, "engine-classes");
    vm.host.configs.enums.insert(crate::client::INPUT_KEYS.to_owned(), ["IK_None", "IK_W", "IK_X"].map(str::to_owned).into());
    let chosen = |vm: &mut Vm<_>| [EngineClass::GameEngine, EngineClass::Canvas, EngineClass::Input].map(|which| vm.engine_class(which).ok().map(|class| vm.full_class_name(class)));
    assert_eq!(chosen(&mut vm), [Some("Engine.GameEngine".to_owned()), Some("Engine.Canvas".to_owned()), None]);
    let binds = |vm: &Vm<_>| ["w", "x"].map(|key| vm.key_binding(key).map(str::to_owned));
    let user = "[Engine.Input]\nW=Fire\nX=Walk\n[Engine.MyInput]\nW=Jump\n[Engine.TheirInput]\nX=Run\n";
    vm.add_config("User", Ini::parse(user));
    assert_eq!(binds(&vm), [Some("Fire".to_owned()), Some("Walk".to_owned())]);
    vm.add_config("System", Ini::parse("[Engine.Engine]\nGameEngine=Engine.MyEngine\nCanvas=Engine.MyEngine\nInput=Engine.TheirInput\n"));
    assert_eq!(chosen(&mut vm), [Some("Engine.MyEngine".to_owned()), Some("Engine.Canvas".to_owned()), Some("Engine.TheirInput".to_owned())]);
    vm.add_config("User", Ini::parse(user));
    assert_eq!(binds(&vm), [Some("Jump".to_owned()), Some("Run".to_owned())]);
    assert_eq!(vm.set_command("Input W Duck").unwrap(), "");
    assert_eq!([INPUT_SECTION, "Engine.MyInput"].map(|section| vm.config_value(ConfigFile::User, section, "W")), [Some("Duck".to_owned()), Some("Jump".to_owned())]);
    assert_eq!((vm.get_command("Engine.Input W"), vm.key_binding("w")), ("Duck".to_owned(), Some("Duck")));
    vm.set_command("MyInput X Crouch").unwrap();
    assert_eq!((vm.config_value(ConfigFile::User, "Engine.MyInput", "X").as_deref(), vm.key_binding("x")), (Some("Crouch"), Some("Crouch")));
    assert_eq!(vm.set_command("input Foo Bar").unwrap(), format!("{UNRECOGNIZED_PROPERTY}Foo"));
    assert_eq!(vm.get_command("Unrelated W"), format!("{UNRECOGNIZED_PROPERTY}W"));
    assert_eq!(vm.config_value(ConfigFile::User, INPUT_SECTION, "Foo"), None);
}

#[test]
fn a_class_only_native_code_declares_is_found_by_its_bare_name_and_needs_a_property() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.add_config("System", Ini::parse("[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\nLanguage=int\n[WinDrv.WindowsClient]\nBrightness=0.5\n"));
    assert_eq!(vm.get_command("WindowsClient Brightness"), "0.5");
    assert_eq!(vm.set_command("windowsclient Brightness 0.7").unwrap(), "");
    assert_eq!(system_value(&vm, "WinDrv.WindowsClient", "Brightness").as_deref(), Some("0.7"));
    assert_eq!(vm.set_command("ini:Engine.Engine.ViewportManager").unwrap(), UNRECOGNIZED_PROPERTY);
    assert_eq!(vm.get_command("int Brightness"), format!("{UNRECOGNIZED_CLASS}int"));
    assert_eq!(system_value(&vm, "WinDrv.WindowsClient", ""), None);
}

#[test]
fn the_opengl_box_and_the_first_run_reset_write_the_system_ini_as_retail() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.add_config("System", Ini::parse("[Engine.Engine]\nRenderDevice=D3DDrv.D3DRenderDevice\n[FirstRun]\nFirstRun=5100\nFirstRun=5100\n"));
    let mut run = |command: &str| match vm.call_native("ConsoleCommand", None, &mut [Value::Str(command.into())]) {
        Ok(Some(Value::Str(answer))) => answer,
        other => panic!("{command}: {other:?}"),
    };
    assert_eq!(run("GETRENDERDEVICEOGL"), "0".into());
    run("SETRENDERDEVICEOGL 1");
    assert_eq!(run("getrenderdeviceogl"), "1".into());
    run("SetRenderDeviceOgl");
    assert_eq!(run("GETRENDERDEVICEOGL"), "0".into());
    run("ResetFirstRun");
    let saved = system_written(&mut vm);
    assert_eq!(saved.get("Engine.Engine", "RenderDevice"), Some("D3DDrv.D3DRenderDevice"));
    assert_eq!(saved.get_all("FirstRun", "FirstRun").collect::<Vec<_>>(), ["5100", "0"]);
}

#[test]
fn localized_defaults_read_the_language_file_then_the_int_file() {
    use p2_test_package::PropertyType;
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let thing = package.class("Thing", None);
    package.class_flags(thing, crate::class_load::CLASS_LOCALIZED);
    for name in ["Title", "Hint"] {
        package.property(thing, name, PropertyType::Str, super::CPF_LOCALIZED);
    }
    let names = package.property(thing, "Names", PropertyType::Str, super::CPF_LOCALIZED);
    package.array_dim(names, 2);
    for name in ["Count", "Level"] {
        package.int_property(thing, name, super::CPF_LOCALIZED);
        package.default_int(thing, name, 2);
    }
    let plain = package.class("Plain", None);
    package.property(plain, "Title", PropertyType::Str, super::CPF_LOCALIZED);
    let dir = package.write_to_temp("localized-defaults").unwrap();
    std::fs::write(dir.join("Fixture.int"), "[Thing]\nTitle=Int title\nHint=Int hint\nNames[1]=Second\nCount=7\nLevel=7\n[Plain]\nTitle=Never\n").unwrap();
    std::fs::write(dir.join("Fixture.det"), "[Thing]\nTitle=Det title\nCount=\n").unwrap();
    let mut vm = fixture_vm(&package, "localized-defaults");
    vm.add_config("System", Ini::parse("[Engine.Engine]\nLanguage=det\n"));
    let [thing, plain] = ["Thing", "Plain"].map(|name| vm.find_class("Fixture", name).unwrap());
    let text = |text: &str| Some(Value::Str(text.into()));
    assert_eq!(["Title", "Hint"].map(|name| vm.store.default_value(thing, name)), [text("Det title"), text("Int hint")]);
    assert_eq!(vm.store.default_value(thing, "Names"), Some(Value::Array(vec![Value::Str("".into()), Value::Str("Second".into())])));
    assert_eq!(["Count", "Level"].map(|name| vm.store.default_value(thing, name)), [2, 7].map(|n| Some(Value::Int(n))), "an empty value keeps the default");
    assert_eq!(vm.store.default_value(plain, "Title"), text(""), "a class without the localized flag reads nothing");
}

#[test]
fn a_subclass_in_another_package_keeps_its_parents_localized_values_unless_its_own_section_has_them() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut base = PackageBuilder::new("Base");
    let parent = base.class("Parent", None);
    base.class_flags(parent, crate::class_load::CLASS_LOCALIZED);
    for name in ["Title", "Hint"] {
        base.property(parent, name, PropertyType::Str, super::CPF_LOCALIZED);
    }
    let dir = base.write_to_temp("localized-inherited").unwrap();
    let mut package = PackageBuilder::new("Fixture");
    let parent = package.import("Base", (NAME_CORE, NAME_CLASS), "Parent");
    let child = package.class("Child", Some(parent));
    package.class_flags(child, crate::class_load::CLASS_LOCALIZED);
    std::fs::write(dir.join("Base.int"), "[Parent]\nTitle=Parent title\nHint=Parent hint\n").unwrap();
    std::fs::write(dir.join("Fixture.int"), "[Child]\nHint=Child hint\n").unwrap();
    let mut vm = fixture_vm(&package, "localized-inherited");
    let [parent, child] = [("Base", "Parent"), ("Fixture", "Child")].map(|(package, name)| vm.find_class(package, name).unwrap());
    let values = |class| ["Title", "Hint"].map(|name| vm.store.default_value(class, name));
    let text = |text: &str| Some(Value::Str(text.into()));
    assert_eq!(values(child), [text("Parent title"), text("Child hint")]);
    assert_eq!(values(parent), [text("Parent title"), text("Parent hint")]);
}

#[test]
fn a_per_object_instance_reads_its_own_section_of_its_outers_file() {
    use p2_test_package::PropertyType;
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let object = package.class("Object", None);
    package.property(object, "Outer", PropertyType::Object, 0);
    let entry = package.class("Entry", Some(object));
    package.class_flags(entry, p2_script::flags::CLASS_PER_OBJECT_CONFIG | crate::class_load::CLASS_LOCALIZED);
    package.property(entry, "Caption", PropertyType::Str, super::CPF_LOCALIZED);
    let dir = package.write_to_temp("localized-per-object").unwrap();
    std::fs::write(dir.join("Fixture.int"), "[Entry]\nCaption=Class caption\n").unwrap();
    std::fs::write(dir.join("Menu.int"), "[Mine]\nCaption=Mine caption\n").unwrap();
    let mut vm = fixture_vm(&package, "localized-per-object");
    let [object, entry] = ["Object", "Entry"].map(|name| vm.find_class("Fixture", name).unwrap());
    let menu = vm.new_object(object, Some("Menu"));
    let mine = vm.allocate_object(entry, Some("Mine"));
    vm.store.set(mine, crate::classes::Object::Outer, Value::Object(Some(menu)));
    vm.load_made_object_config(mine, entry);
    assert_eq!([vm.store.get(mine, "Caption"), vm.store.default_value(entry, "Caption")], ["Mine caption", "Class caption"].map(|text| Some(Value::Str(text.into()))));
}

#[test]
fn a_per_object_instance_reads_its_config_then_its_localized_values() {
    use p2_test_package::PropertyType;
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let object = package.class("Object", None);
    package.property(object, "Outer", PropertyType::Object, 0);
    let both = package.class("Both", Some(object));
    package.class_flags(both, CLASS_CONFIG | p2_script::flags::CLASS_PER_OBJECT_CONFIG | crate::class_load::CLASS_LOCALIZED);
    package.int_property(both, "Count", super::CPF_CONFIG);
    package.property(both, "Caption", PropertyType::Str, super::CPF_CONFIG | super::CPF_LOCALIZED);
    let dir = package.write_to_temp("localized-after-config").unwrap();
    std::fs::write(dir.join("Menu.int"), "[Mine]\nCaption=Localized caption\n").unwrap();
    let mut vm = fixture_vm(&package, "localized-after-config");
    vm.add_config("Menu", Ini::parse("[Mine]\nCount=5\nCaption=Config caption\n"));
    let [object, both] = ["Object", "Both"].map(|name| vm.find_class("Fixture", name).unwrap());
    let menu = vm.new_object(object, Some("Menu"));
    let mine = vm.allocate_object(both, Some("Mine"));
    vm.store.set(mine, crate::classes::Object::Outer, Value::Object(Some(menu)));
    vm.load_made_object_config(mine, both);
    assert_eq!([vm.store.get(mine, "Count"), vm.store.get(mine, "Caption")], [Some(Value::Int(5)), Some(Value::Str("Localized caption".into()))]);
}
