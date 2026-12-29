use p2_script::flags::{CLASS_CONFIG, CLASS_PER_OBJECT_CONFIG, CPF_CONFIG, CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use crate::FunctionProfiling::{Off, On};
use crate::Value::{Array, Int, Object, Str};
use super::{fixture_vm, game_vm, keep_copies, system_value, temp_game};

const PACKAGE: &str = "Fixture";
const BASE: &str = "Options";
const PROFILE: &str = "Profile";
const COUNT: &str = "Count";
const ITEMS: &str = "Items";
const SELECTED: &str = "SelectedClass";
const SAVE: &str = "SaveInstance";
const STATIC: &str = "SaveDefaults";
const RESET: &str = "ResetDefaults";
const MINE: &str = "Mine";

fn config_calls() -> PackageBuilder {
    const STATIC_NATIVE: u32 = 0x22401;
    let mut p = PackageBuilder::new(PACKAGE);
    let object = p.class("Object", None);
    p.native_function(object, "SaveConfig", 536);
    let options = p.class(BASE, Some(object));
    p.class_flags(options, CLASS_CONFIG);
    let count = p.int_property(options, COUNT, CPF_CONFIG);
    p.array_property(options, ITEMS, Ty::Int, CPF_CONFIG);
    let profile = p.class(PROFILE, Some(options));
    p.class_flags(profile, CLASS_CONFIG | CLASS_PER_OBJECT_CONFIG);
    let selected = p.property(options, SELECTED, Ty::Object, 0);
    let save = p.function(options, SAVE, 0);
    p.script(save, Script::new().byte(0x62).byte(24).token(Token::EndFunctionParms).return_void());
    for (caller, target) in [(STATIC, "StaticSaveConfig"), (RESET, "ResetConfig")] {
        let native = p.function(object, target, STATIC_NATIVE);
        let f = p.function(options, caller, 0);
        let class = |s: Script, size, width| s.token(Token::ClassContext)
            .token(Token::InstanceVariable).object(selected).word(size).byte(width);
        let mut code = Script::new();
        if caller == STATIC {
            code = class(code.token(Token::Let), 5, 4).token(Token::DefaultVariable).object(count)
                .token(Token::IntConst).int(31);
        }
        p.script(f, class(code, 6, 0).token(Token::FinalFunction).object(native).token(Token::EndFunctionParms).return_void());
    }
    p
}

#[test]
fn script_saves_instance_arrays_and_class_defaults_to_distinct_sections() {
    const PATH: &str = "Fixture.Profile";
    const INI: &str = "Postal2.ini";
    for mode in [Off, On] {
        let (_root, system, copies) = temp_game("script-save");
        let install = "[Core.System]\nPaths=*.u\n[Fixture.Profile]\nCount=9\n[Mine]\nCount=12\nItems=2\nItems=3\n";
        std::fs::write(system.join(INI), install).unwrap();
        std::fs::write(system.join("Postal2.exe"), []).unwrap();
        std::fs::write(system.join("Fixture.u"), config_calls().bytes()).unwrap();
        let mut vm = game_vm(&system, &copies);
        vm.profile_functions(mode);
        let base = vm.find_class(PACKAGE, BASE).unwrap();
        let profile = vm.find_class(PACKAGE, PROFILE).unwrap();
        let mine = vm.new_object(profile, Some(MINE));
        let caller = vm.new_object(base, None);
        let target = vm.class_object(profile);
        assert_eq!(vm.store.get(mine, COUNT), Some(Int(12)));
        assert_eq!(vm.store.get(mine, ITEMS), Some(Array(vec![Int(2), Int(3)])));
        assert!(vm.store.set(mine, COUNT, Int(17)));
        assert!(vm.store.set(mine, ITEMS, Array(vec![Int(8)])));
        let save = vm.find_function(base, SAVE).unwrap().unwrap();
        vm.call(&save, Some(mine), profile, []).unwrap();
        assert_eq!(system_value(&vm, MINE, COUNT).as_deref(), Some("17"));
        assert_eq!(vm.store.default_value(profile, COUNT), Some(Int(9)));
        assert!(vm.store.set(caller, SELECTED, Object(Some(target))));
        let save = vm.find_function(base, STATIC).unwrap().unwrap();
        vm.call(&save, Some(caller), base, []).unwrap();
        assert_eq!(vm.store.default_value(profile, COUNT), Some(Int(31)));
        assert_eq!(system_value(&vm, PATH, COUNT).as_deref(), Some("31"));
        assert_eq!(vm.store.get(mine, COUNT), Some(Int(17)));
        assert_eq!(vm.store.get(caller, COUNT), Some(Int(0)));
        keep_copies(vm.take_changed_configs());
        assert_eq!(std::fs::read_to_string(system.join(INI)).unwrap(), install);
        let mut vm = game_vm(&system, &copies);
        let profile = vm.find_class(PACKAGE, PROFILE).unwrap();
        let mine = vm.new_object(profile, Some(MINE));
        assert_eq!(vm.store.get(mine, ITEMS), Some(Array(vec![Int(8)])));
        assert_eq!(vm.store.get(mine, COUNT), Some(Int(17)));
        assert_eq!(vm.store.default_value(profile, COUNT), Some(Int(31)));
    }
}

#[test]
fn script_reset_uses_the_selected_class_and_reloads_live_objects() {
    let mut vm = fixture_vm(&config_calls(), "script-reset");
    std::fs::write(vm.loader.system_dir().join(p2_package::DEFAULT_INI), "[Fixture.Options]\nCount=4\n").unwrap();
    vm.add_config(crate::config::SYSTEM, p2_package::Ini::parse("[Fixture.Options]\nCount=19\n[Mine]\nCount=7\n"));
    let base = vm.find_class(PACKAGE, BASE).unwrap();
    let profile = vm.find_class(PACKAGE, PROFILE).unwrap();
    let mine = vm.new_object(profile, Some(MINE));
    let regular = vm.new_object(base, None);
    let target = vm.class_object(base);
    assert_eq!(vm.store.get(regular, COUNT), Some(Int(19)));
    let reset = vm.find_function(base, RESET).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(regular, COUNT, Int(21)));
        assert!(vm.store.set(mine, COUNT, Int(22)));
        assert!(vm.store.set(mine, SELECTED, Object(Some(target))));
        vm.call(&reset, Some(mine), profile, []).unwrap();
        assert_eq!(vm.store.default_value(base, COUNT), Some(Int(4)));
        assert_eq!(vm.store.get(regular, COUNT), Some(Int(4)));
        assert_eq!(vm.store.get(mine, COUNT), Some(Int(7)));
    }
}

#[test]
fn script_property_text_checks_inherited_visibility_and_import_failures() {
    const FIXED: &str = "Fixed";
    const NUMBER: &str = "42";
    const TWO_ITEMS: &str = "(1,2)";
    const EMPTY: &str = "()";
    const PRIVATE: &str = "Hidden";
    const READ_ONLY: &str = "Locked";
    const EDIT: &str = "Edit";
    const CPF_CONST: u32 = 2;
    let mut p = PackageBuilder::new(PACKAGE);
    let base = p.class(BASE, None);
    let hidden = p.int_property(base, PRIVATE, 0);
    p.private(hidden);
    p.int_property(base, READ_ONLY, CPF_CONST);
    p.default_int(base, READ_ONLY, 10);
    let fixed = p.int_property(base, FIXED, 0);
    p.array_dim(fixed, 2);
    p.array_property(base, ITEMS, Ty::Int, 0);
    let child = p.class(PROFILE, Some(base));
    let set = p.native_function(base, "SetPropertyText", 0);
    let get = p.native_function(base, "GetPropertyText", 0);
    let edit = p.function(child, EDIT, 0);
    let key = |p: &mut PackageBuilder, f| p.property(f, "PropName", Ty::Str, CPF_PARM);
    let text = |p: &mut PackageBuilder, f| p.property(f, "PropValue", Ty::Str, CPF_PARM);
    key(&mut p, set);
    text(&mut p, set);
    key(&mut p, get);
    let (key, text) = (key(&mut p, edit), text(&mut p, edit));
    for function in [get, edit] {
        p.property(function, "ReturnValue", Ty::Str, CPF_PARM | CPF_RETURN_PARM);
    }
    p.script(edit, Script::new().token(Token::FinalFunction).object(set).token(Token::LocalVariable).object(key)
        .token(Token::LocalVariable).object(text).token(Token::EndFunctionParms)
        .token(Token::Return).token(Token::FinalFunction).object(get).token(Token::LocalVariable).object(key).token(Token::EndFunctionParms));
    let mut vm = fixture_vm(&p, "script-property-text");
    let class = vm.find_class(PACKAGE, PROFILE).unwrap();
    let instance = vm.new_object(class, None);
    let edit = vm.find_function(class, EDIT).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(instance, FIXED, Array(vec![Int(1), Int(5)])));
        for (name, value, expected) in [
            (PRIVATE, "8", ""), (READ_ONLY, "9", "10"), ("Absent", "1", ""),
            ("fIxEd", NUMBER, NUMBER), (FIXED, "invalid", NUMBER),
            (ITEMS, TWO_ITEMS, TWO_ITEMS), (ITEMS, "bad", TWO_ITEMS), (ITEMS, EMPTY, EMPTY),
        ] {
            let result = vm.call(&edit, Some(instance), class, [Str(name.into()), Str(value.into())]).unwrap();
            assert_eq!(result, Some(Str(expected.into())), "{name} {value}");
        }
        assert_eq!(vm.store.get(instance, PRIVATE), Some(Int(0)));
        assert_eq!(vm.store.get(instance, FIXED), Some(Array(vec![Int(42), Int(5)])));
    }
}
