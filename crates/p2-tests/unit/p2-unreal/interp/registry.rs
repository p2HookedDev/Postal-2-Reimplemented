use super::*;
use crate::{config::{SYSTEM, USER}, test_dir::TestDir};
use p2_package::Ini;
use PropertyType as Ty;
use std::fs;

const PACKAGE: &str = "Fixture";
const CLASS: &str = "Actor";
const META: &str = "Fixture.Rule";
const ENTRY: &str = "Entry";
const DESC: &str = "Description";
const QUERY: &str = "Query";
const FIRST: &str = "Mods.Zed";
const SECOND: &str = "Mods.Alpha";
const LOCAL: &str = "Eins, zwei";
const UNQUOTED: &str = "Two";
const LANGUAGE: &str = "Core.Language";
const NATIVE: &str = "Native.Driver";
const SYSTEM_INI: &str = "[Engine.Engine]\nLanguage=det\n[Game.Menu]\nType=Fixture.Rule";

fn registry_loader(root: &TestDir) -> Loader {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(CLASS, None);
    p.class("Rule", None);
    let entry = p.property(actor, ENTRY, Ty::Str, 0);
    let description = p.property(actor, DESC, Ty::Str, 0);
    let name = p.native_function(actor, "GetNextInt", 0);
    let both = p.native_function(actor, "GetNextIntDesc", 0);
    let query = p.function(actor, QUERY, 0);
    let mut inputs = |function| (p.property(function, "ClassName", Ty::Str, CPF_PARM), p.int_property(function, "Num", CPF_PARM));
    inputs(name);
    inputs(both);
    let (meta, index) = inputs(query);
    for field in [ENTRY, DESC] {
        p.property(both, field, Ty::Str, CPF_PARM | CPF_OUT_PARM);
    }
    for function in [name, query] {
        p.property(function, "ReturnValue", Ty::Str, CPF_PARM | CPF_RETURN_PARM);
    }
    let call = |code: Script, function| {
        code.token(Token::FinalFunction).object(function)
            .token(Token::LocalVariable).object(meta)
            .token(Token::LocalVariable).object(index)
    };
    let code = call(Script::new(), both).token(Token::InstanceVariable).object(entry)
        .token(Token::InstanceVariable).object(description).token(Token::EndFunctionParms);
    p.script(query, call(code.token(Token::Return), name).token(Token::EndFunctionParms));

    let system = root.join(SYSTEM);
    let extra = root.join("Extra");
    fs::create_dir(&system).unwrap();
    fs::create_dir(&extra).unwrap();
    fs::write(system.join(format!("{PACKAGE}.u")), p.bytes()).unwrap();
    fs::write(extra.join("Mods.int"), format!("[Public]\nObject=(Name=Mods.Default,Class=Class,MetaClass={META})")).unwrap();
    let localized = format!("[Public]\n\
        Object=(Name=Wrong.Type,Class=Texture,MetaClass={META})\n\
        Object=(Name=Wrong.Meta,Class=Class,MetaClass=Other.Rule)\n\
        Object=(Name={FIRST},Class=cLAss,MetaClass=fixture.RULE,Description=\"{LOCAL}\")\n\
        Object=(Name={SECOND},Class=Class,MetaClass={META},Description={UNQUOTED} words)\n\
        Object=(Name=Mods.Driver,Class=Class,MetaClass={NATIVE})\n\
        Object=(Name=Wrong.Export,Class=Class,MetaClass=Fixture.Actor.Query)\n\
        Object=(Name=Wrong.Package,Class=Class,MetaClass=Absent.Rule)\n");
    fs::write(extra.join("Mods.det"), localized).unwrap();
    fs::write(system.join("Fallback.int"), format!("[Public]\nObject=(Name=Local.Last,Class=Class,MetaClass={META})")).unwrap();
    fs::write(system.join("Fallback.det"), "[Other]\nKey=1").unwrap();
    fs::write(system.join("Core.det"), "").unwrap();
    fs::write(system.join("Core.int"), format!("[Public]\nObject=(Name=extra,Class=Class,MetaClass={LANGUAGE})")).unwrap();
    let mut loader = Loader::new(&system, &["../Extra/*.u".into(), "*.u".into(), "../Extra/*.utx".into()]).unwrap();
    loader.load_scripts().unwrap();
    loader
}

fn check_registry(loader: &Loader, cases: &[(&str, i32, &str, &str)]) {
    let mut vm = Vm::new(loader);
    vm.add_config(SYSTEM, Ini::parse(SYSTEM_INI));
    vm.add_config(USER, Ini::parse("[Game.Menu]\nType=Rule"));
    vm.stub(NATIVE, p2_package::NAME_CLASS);
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let actor = vm.new_object(class, None);
    let query = vm.find_function(class, QUERY).unwrap().unwrap();
    for &(meta, index, name, desc) in cases {
        for field in [ENTRY, DESC] {
            assert!(vm.store.set(actor, field, text("old")));
        }
        let result = vm.call(&query, Some(actor), class, [text(meta), Int(index)]).unwrap();
        assert_eq!(result, Some(text(name)), "GetNextInt {meta} {index}");
        assert_eq!(vm.store.get(actor, ENTRY), result, "{meta} {index}");
        assert_eq!(vm.store.get(actor, DESC), Some(text(desc)), "{meta} {index}");
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn registry_calls_share_the_filtered_order_and_clear_both_outputs_on_misses() {
    let root = TestDir::new("registry-order");
    let loader = registry_loader(&root);
    check_registry(&loader, &[
        ("rule", 0, FIRST, LOCAL),
        (META, 1, SECOND, UNQUOTED),
        (META, 2, "Local.Last", ""),
        (META, 3, FIRST, LOCAL),
        (META, 4, SECOND, UNQUOTED),
        (META, 5, "", ""),
        (META, -1, "", ""),
        (META, i32::MAX, "", ""),
        (LANGUAGE, 0, "extra", ""),
        ("Language", 1, "det", ""),
        (LANGUAGE, 2, "int", ""),
    ]);
}

#[test]
fn registry_meta_class_resolves_settings_and_requires_a_class() {
    let root = TestDir::new("registry-class");
    let loader = registry_loader(&root);
    check_registry(&loader, &[
        ("Absent.Rule", 0, "", ""),
        ("Fixture.Actor.Query", 0, "", ""),
        ("Driver", 0, "Mods.Driver", ""),
        ("INI:Game.Menu.Type", 0, FIRST, LOCAL),
        ("usr:Game.Menu.Type", 1, SECOND, UNQUOTED),
        ("ini:Game.Menu.Missing", 0, "", ""),
    ]);
}
