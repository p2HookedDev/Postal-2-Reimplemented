use std::fs;

use p2_package::{Ini, Loader};
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use crate::{Value, Vm, config::SYSTEM, test_dir::TestDir};
use Value::{Bool, Int, Str};

const PACKAGE: &str = "Fixture";
const CLASS: &str = "Actor";
const EXISTS: &str = "Exists";
const NEXT: &str = "NextMap";
const FIRST: &str = "dm-Z.FUK";
const SECOND: &str = "DM-A.fuk";
const LAST: &str = "DM-B.fuk";
const ALT: &str = "CTF-X.alt";
const CUSTOM: &str = "[URL]\nMapExt=alt";
const COLLISION: &str = "Fixture.fuk";

fn map_loader(root: &TestDir) -> Loader {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(CLASS, None);
    for (name, index, probe, inputs, result) in [
        ("DoesMapExist", 0, EXISTS, &[Ty::Str][..], Ty::Bool),
        ("GetMapName", 539, NEXT, &[Ty::Str, Ty::Str, Ty::Int], Ty::Str),
    ] {
        let native = p.native_function(actor, name, index);
        let caller = p.function(actor, probe, 0);
        let mut code = Script::new().token(Token::Return);
        code = if index == 0 { code.token(Token::FinalFunction).object(native) } else { code.native(index) };
        for (i, &ty) in inputs.iter().enumerate() {
            let arg = format!("Arg{i}");
            p.property(native, &arg, ty, CPF_PARM);
            code = code.token(Token::LocalVariable).object(p.property(caller, &arg, ty, CPF_PARM));
        }
        for function in [native, caller] {
            p.property(function, "ReturnValue", result, CPF_PARM | CPF_RETURN_PARM);
        }
        p.script(caller, code.token(Token::EndFunctionParms));
    }
    let system = root.join(SYSTEM);
    let early = root.join("Z");
    let late = root.join("A");
    for dir in [&system, &early, &late] {
        fs::create_dir(dir).unwrap();
    }
    fs::write(system.join(format!("{PACKAGE}.u")), p.bytes()).unwrap();
    fs::create_dir(early.join("DM-Dir.fuk")).unwrap();
    for file in [system.join("Night.fuk"), early.join(FIRST), late.join("DM-z.fuk"), late.join(SECOND),
        late.join(LAST), late.join("DM.fuk"), late.join(COLLISION), late.join(ALT)] {
        fs::write(file, []).unwrap();
    }
    let paths = ["*.u", "*.FUK", r"..\Z\*.fuk", "../A/*.fuk", "../A/*.alt"].map(str::to_owned);
    let mut loader = Loader::new(&system, &paths).unwrap();
    loader.load_scripts().unwrap();
    loader
}

#[test]
fn existence_checks_every_folder_for_fuk_files_even_with_a_custom_map_extension() {
    let root = TestDir::new("map-exists");
    let loader = map_loader(&root);
    let mut vm = Vm::new(&loader);
    vm.add_config(SYSTEM, Ini::parse(CUSTOM));
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let actor = vm.new_object(class, None);
    let probe = vm.find_function(class, EXISTS).unwrap().unwrap();
    let mut exists = |name: &str| vm.call(&probe, Some(actor), class, [Str(name.into())]).unwrap().unwrap();
    for name in ["night", "Night.FuK", PACKAGE, "dm-?", SECOND] {
        assert_eq!(exists(name), Bool(true), "{name}");
    }
    for name in ["Night.fuk.fuk", "CTF-X", ALT, "DM-Dir", "Missing"] {
        assert_eq!(exists(name), Bool(false), "{name}");
    }
    let added = root.join("Z/new.fuk");
    fs::write(&added, []).unwrap();
    assert_eq!(exists("new"), Bool(true));
    fs::remove_file(added).unwrap();
    assert_eq!(exists("new"), Bool(false));
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn indexed_map_search_walks_unique_filenames_in_path_order() {
    let root = TestDir::new("map-cycle");
    let loader = map_loader(&root);
    let mut vm = Vm::new(&loader);
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let actor = vm.new_object(class, None);
    let probe = vm.find_function(class, NEXT).unwrap().unwrap();
    let mut check = |prefix: &str, current: &str, dir, expected: &str| {
        let args = [Str(prefix.into()), Str(current.into()), Int(dir)];
        assert_eq!(vm.call(&probe, Some(actor), class, args).unwrap(), Some(Str(expected.into())), "{prefix} {current} {dir}");
    };
    for (current, dir, expected) in [
        ("", 0, FIRST), (FIRST, 1, SECOND), (SECOND, 0, SECOND), (SECOND, 1, LAST), (LAST, -1, SECOND),
        (LAST, 1, FIRST), (FIRST, -1, LAST), (SECOND, -8, LAST), (SECOND, 8, FIRST),
        ("dm-a.fuk", 1, FIRST), ("DM-A", -1, FIRST), ("absent", -1, FIRST), (SECOND, i32::MAX, LAST),
    ] {
        check("DM-", current, dir, expected);
    }
    check("", "", 0, FIRST);
    check("DM.", "", 0, "");
    check("D?-A", "", 0, SECOND);
    check(PACKAGE, "", 0, COLLISION);
    check("Night", "", 0, "");
    fs::remove_file(root.join("Z").join(FIRST)).unwrap();
    check("", "", 0, SECOND);
    vm.add_config(SYSTEM, Ini::parse(CUSTOM));
    let args = [Str("ctf".into()), Str("".into()), Int(1)];
    assert_eq!(vm.call(&probe, Some(actor), class, args).unwrap(), Some(Str(ALT.into())));
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn configured_map_folders_include_writable_copies_and_keep_script_input_in_the_filename() {
    let root = TestDir::new("map-folders");
    let loader = map_loader(&root);
    let mut vm = Vm::new(&loader);
    let data = root.join("Data");
    let copies = data.join("A");
    fs::create_dir_all(&copies).unwrap();
    let saved = "DM-Saved.fuk";
    fs::write(copies.join(saved), []).unwrap();
    fs::write(copies.join(SECOND.to_lowercase()), []).unwrap();
    vm.options.data_dir = Some(data);
    vm.add_config(SYSTEM, Ini::parse("[Core.System]\nPaths=../A/*.fuk"));
    let prefix = "DM-";
    assert!(vm.map_exists(saved));
    assert!(!vm.map_exists("Night"));
    assert_eq!(vm.get_map_name(prefix, "", 0), SECOND.to_lowercase());
    assert_eq!(vm.get_map_name(prefix, saved, 1), LAST);
    assert!(!vm.map_exists("../System/Night"));
    assert_eq!(vm.get_map_name(r"..\System\", "", 0), "");
}
