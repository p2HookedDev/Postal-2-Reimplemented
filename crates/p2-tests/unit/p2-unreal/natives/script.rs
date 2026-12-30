use p2_script::flags::CPF_EDIT;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType, Script};

use super::*;

fn s(text: &str) -> Value {
    Value::Str(text.into())
}

#[test]
fn mid_clamps_like_retail() {
    let mid = |start: i32, count: Option<i32>| {
        let mut args = vec![Value::Str("abcdef".into()), Value::Int(start)];
        args.extend(count.map(Value::Int));
        pure_text(group::PureText::Mid, &args)
    };
    assert_eq!(mid(2, Some(2)), s("cd"));
    assert_eq!(mid(2, None), s("cdef"));
    assert_eq!(mid(2, Some(0)), s(""));
    assert_eq!(mid(2, Some(-1)), s(""));
    assert_eq!(mid(2, Some(-5)), s("cdef"));
    assert_eq!(mid(-1, Some(3)), s(""));
    assert_eq!(mid(9, Some(3)), s(""));
    assert_eq!(mid(1, Some(i32::MAX)), s("bcdef"));
}

#[test]
fn chr_asc_and_case_follow_sixteen_bit_ascii_rules() {
    assert_eq!(pure_text(group::PureText::Chr, &[Value::Int(0)]), s(""));
    assert_eq!(pure_text(group::PureText::Chr, &[Value::Int(65)]), s("A"));
    assert_eq!(pure_text(group::PureText::Chr, &[Value::Int(65536 + 65)]), s("A"));
    assert_eq!(pure_text(group::PureText::Chr, &[Value::Int(233)]), s("\u{e9}"));
    assert_eq!(pure_text(group::PureText::Asc, &[Value::Str("".into())]), Value::Int(0));
    assert_eq!(pure_text(group::PureText::Asc, &[Value::Str("\u{e9}x".into())]), Value::Int(233));
    assert_eq!(pure_text(group::PureText::Caps, &[Value::Str("ab\u{e9}\u{df}z".into())]), s("AB\u{e9}\u{df}Z"));
}

#[test]
fn text_counts_sixteen_bit_units_and_copies_stop_at_nul() {
    let text = pure_text;
    let wide = "a\u{1F600}b";
    assert_eq!(text(group::PureText::Len, &[s(wide)]), Value::Int(4));
    assert_eq!(text(group::PureText::Len, &[s("ab\0c")]), Value::Int(4));
    assert_eq!(text(group::PureText::Left, &[s(wide), Value::Int(3)]), s("a\u{1F600}"));
    assert_eq!(text(group::PureText::Right, &[s(wide), Value::Int(1)]), s("b"));
    assert_eq!(text(group::PureText::Mid, &[s(wide), Value::Int(3), Value::Int(1)]), s("b"));
    assert_eq!(text(group::PureText::InStr, &[s(wide), s("b")]), Value::Int(3));
    assert_eq!(text(group::PureText::Left, &[s("ab\0cd"), Value::Int(4)]), s("ab\0\0"));
    assert_eq!(text(group::PureText::Mid, &[s("ab\0cd"), Value::Int(1), Value::Int(3)]), s("b\0\0"));
    assert_eq!(text(group::PureText::Right, &[s("ab\0cd"), Value::Int(4)]), s("b"));
    assert_eq!(text(group::PureText::InStr, &[s("ab\0cd"), s("c")]), Value::Int(-1));
    assert_eq!(text(group::PureText::InStr, &[s("abc"), s("c\0x")]), Value::Int(2));
    assert_eq!(text(group::PureText::InStr, &[s(""), s("")]), Value::Int(0));
    assert_eq!(text(group::PureText::Caps, &[s("ab\0cd")]), s("AB"));
    assert_eq!(text(group::PureText::Asc, &[s("\u{1F600}")]), Value::Int(0xD83D));
}

#[test]
fn search_matches_utf16_windows_until_the_first_nul() {
    let cases = ["", "a", "ab", "aba", "a\0b", "\0", "\u{e9}", "e\u{301}", "\u{1f9ed}", "a\u{1f9ed}a\u{e9}\0b"];
    for source in cases {
        let haystack: Vec<_> = units(source).collect();
        for pattern in cases {
            let needle: Vec<_> = units(pattern).collect();
            let expected = if needle.is_empty() { 0 } else {
                haystack.windows(needle.len()).position(|part| part == needle).map_or(-1, |at| at as i32)
            };
            assert_eq!(pure_text(group::PureText::InStr, &[s(source), s(pattern)]), Value::Int(expected), "{source:?} {pattern:?}");
        }
    }
}

fn strs(texts: &[&str]) -> Vec<Value> {
    texts.iter().map(|text| Value::Str((*text).into())).collect()
}

#[test]
fn split_string_tokenizes_on_any_delimiter_and_appends() {
    let mut args = vec![Value::Str(",a;;b,".into()), Value::Str(",;".into()), Value::Array(strs(&["x"]))];
    assert_eq!(text_native(group::Text::SplitString, &mut args), Value::Int(3));
    assert_eq!(args[2], Value::Array(strs(&["x", "a", "b"])));
    let mut args = vec![Value::Str("".into()), Value::Str(",".into()), Value::Array(Vec::new())];
    assert_eq!(text_native(group::Text::SplitString, &mut args), Value::Int(0));
    let mut args = vec![Value::Str("ab".into()), Value::Str("".into()), Value::Array(Vec::new())];
    assert_eq!(text_native(group::Text::SplitString, &mut args), Value::Int(1));
}

#[test]
fn split_string_single_eats_up_to_the_delimiter() {
    let single = |text: &str, delim: &str| {
        let mut args = strs(&[text, delim, "old"]);
        let found = text_native(group::Text::SplitStringSingle, &mut args);
        (found, args[0].clone(), args[2].clone())
    };
    assert_eq!(single("a, b", ", "), (Value::Bool(true), Value::Str("b".into()), Value::Str("a".into())));
    assert_eq!(single("ab", ","), (Value::Bool(true), Value::Str("".into()), Value::Str("ab".into())));
    assert_eq!(single("ab", ""), (Value::Bool(true), Value::Str("ab".into()), Value::Str("".into())));
    assert_eq!(single("", ","), (Value::Bool(false), Value::Str("".into()), Value::Str("".into())));
}

#[test]
fn string_compares_use_sixteen_bit_units_up_to_nul() {
    let cmp = |native: group::PureText, a: &str, b: &str| pure_text(native, &strs(&[a, b]));
    assert_eq!(cmp(group::PureText::Less_StrStr, "\u{ffff}", "\u{10000}"), Value::Bool(false));
    assert_eq!(cmp(group::PureText::Greater_StrStr, "\u{ffff}", "\u{10000}"), Value::Bool(true));
    assert_eq!(cmp(group::PureText::EqualEqual_StrStr, "ab\0c", "ab"), Value::Bool(true));
    assert_eq!(cmp(group::PureText::LessEqual_StrStr, "B", "a"), Value::Bool(true));
    assert_eq!(cmp(group::PureText::ComplementEqual_StrStr, "\u{c9}A", "\u{c9}a"), Value::Bool(true));
    assert_eq!(cmp(group::PureText::ComplementEqual_StrStr, "\u{c9}", "\u{e9}"), Value::Bool(false));
}

fn load(packages: &[PackageBuilder], dir: &str) -> Vm<Arc<p2_package::Loader>> {
    let dirs: Vec<_> = packages.iter().map(|package| package.write_to_temp(dir).unwrap()).collect();
    let mut loader = p2_package::Loader::new(&dirs[0], &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

#[test]
fn a_script_made_object_has_no_state_frame_until_initialize() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Interaction", None);
    package.probe(class, 8);
    let state = package.state(class, "Open");
    let begin = package.name("Begin");
    package.script(state, Script::new().token(p2_test_package::token::Token::Stop).label_table(&[(begin, 0)]));
    let mut vm = load(&[package], "state-frame");
    let class = vm.find_class("Fixture", "Interaction").unwrap();
    let object = vm.new_object(class, None);
    let (open, touch, timer) = (vm.intern("Open"), vm.intern("Touch"), vm.intern("Timer"));
    let call = |vm: &mut Vm<_>, native: group::State, args: &[Value]| state_native(vm, native, Some(object), args, None).unwrap();
    call(&mut vm, group::State::GotoState, &[Value::Name(open), Value::Name(NameId::NONE)]);
    assert_eq!(vm.state_name(object), NameId::NONE);
    assert_eq!(call(&mut vm, group::State::GetStateName, &[]), Some(Value::Name(NameId::NONE)));
    call(&mut vm, group::State::Disable, &[Value::Name(touch)]);
    assert_eq!(vm.script.states.probes_disabled(object), 0);
    assert!(vm.is_probing(object, 13));

    call(&mut vm, group::State::Initialize, &[]);
    for name in [touch, timer] {
        call(&mut vm, group::State::Disable, &[Value::Name(name)]);
        call(&mut vm, group::State::Enable, &[Value::Name(name)]);
    }
    assert_eq!([13, 8, 36].map(|bit| vm.is_probing(object, bit)), [false, true, true]);
    call(&mut vm, group::State::GotoState, &[Value::Name(open), Value::Name(NameId::NONE)]);
    assert_eq!(call(&mut vm, group::State::GetStateName, &[]), Some(Value::Name(open)));
    call(&mut vm, group::State::Disable, &[Value::Name(touch)]);
    assert_ne!(vm.script.states.probes_disabled(object), 0);
    call(&mut vm, group::State::Initialize, &[]);
    assert_eq!(vm.state_name(object), NameId::NONE);
    assert_eq!(vm.script.states.probes_disabled(object), 0);
}

#[test]
fn set_property_text_imports_as_retail_and_lists_export_quoted() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    package.int_property(class, "Count", 0);
    package.property(class, "Speed", PropertyType::Float, 0);
    package.property(class, "bOn", PropertyType::Bool, 0);
    package.property(class, "Tag", PropertyType::Name, 0);
    package.array_property(class, "Items", PropertyType::Int, 0);
    package.property(class, "Other", PropertyType::Object, 0);
    let mut vm = load(&[package], "property-text");
    let class = vm.find_class("Fixture", "Thing").unwrap();
    let thing = vm.new_object(class, None);
    let set = |vm: &mut Vm<_>, name: &str, text: &str| {
        reflect_native(vm, group::Reflect::SetPropertyText, Some(thing), &[s(name), s(text)]).unwrap();
        vm.store.get(thing, name)
    };
    assert_eq!(set(&mut vm, "Count", "12abc"), Some(Value::Int(12)));
    assert_eq!(set(&mut vm, "Count", " 5"), Some(Value::Int(12)));
    assert_eq!(set(&mut vm, "Count", "-3"), Some(Value::Int(-3)));
    assert_eq!(set(&mut vm, "Speed", "1.5x"), Some(Value::Float(1.5)));
    assert_eq!(set(&mut vm, "Speed", "junk"), Some(Value::Float(0.0)));
    assert_eq!(set(&mut vm, "bOn", "True"), Some(Value::Bool(true)));
    assert_eq!(set(&mut vm, "bOn", "yes"), Some(Value::Bool(true)));
    assert_eq!(set(&mut vm, "bOn", "0"), Some(Value::Bool(false)));
    let foo = vm.intern("Foo");
    assert_eq!(set(&mut vm, "Tag", "Foo Bar"), Some(Value::Name(foo)));
    assert_eq!(set(&mut vm, "Tag", ""), Some(Value::Name(NameId::NONE)));
    let found = set(&mut vm, "Other", "Class'Fixture.Thing'");
    assert!(matches!(found, Some(Value::Object(Some(_)))));
    assert_eq!(set(&mut vm, "Other", "Nowhere'Fixture.Thing'"), found);
    assert_eq!(set(&mut vm, "Other", "None"), Some(Value::Object(None)));
    assert_eq!(set(&mut vm, "Items", "(1, 2)"), Some(Value::Array(vec![Value::Int(1), Value::Int(0)])));
    assert_eq!(set(&mut vm, "Items", "(4,5)"), Some(Value::Array(vec![Value::Int(4), Value::Int(5)])));
    assert_eq!(reflect_native(&mut vm, group::Reflect::GetPropertyText, Some(thing), &[s("Items")]).unwrap(), Some(s("(4,5)")));
}

const WEAPONS: &str = "Inventory";
const ITEMS: [&str; 2] = ["PistolWeapon", "BatonWeapon"];
const BASE_PACKAGE: &str = "Postal2Game";
const PAWN: &str = "P2Pawn";
const ACTORS: &str = "BasePeople";
const PERSON: &str = "PersonPawn";
const RANDOM: &str = "bAllowRandomGuns";
const FORCE: &str = "bForceRandomGuns";
const EQUIPMENT: &str = "BaseEquipment";

fn pawn_with_equipment(dir: &str) -> (Vm<Arc<p2_package::Loader>>, ObjectId) {
    let mut weapons = PackageBuilder::new(WEAPONS);
    for name in ITEMS {
        weapons.class(name, None);
    }
    let mut game = PackageBuilder::new(BASE_PACKAGE);
    let entry = game.struct_type("PawnWeaponClassStruct");
    game.property(entry, "weaponclass", PropertyType::Class, CPF_EDIT);
    let base = game.class(PAWN, None);
    game.array_property(base, EQUIPMENT, PropertyType::Struct(entry), CPF_EDIT);
    let mut people = PackageBuilder::new(ACTORS);
    let parent = people.import(BASE_PACKAGE, (p2_package::NAME_CORE, p2_package::NAME_CLASS), PAWN);
    let class = people.class(PERSON, Some(parent));
    for name in [RANDOM, FORCE] {
        people.property(class, name, PropertyType::Bool, CPF_EDIT);
    }
    people.default_value(class, RANDOM, DefaultValue::Bool(true));
    let mut vm = load(&[weapons, game, people], dir);
    let class = vm.find_class(ACTORS, PERSON).unwrap();
    let pawn = vm.new_object(class, None);
    (vm, pawn)
}

fn check_property(vm: &mut Vm<Arc<p2_package::Loader>>, object: ObjectId, name: &str, expected: &str) {
    let actual = vm.call_native("GetPropertyText", Some(object), &mut [s(name)]).unwrap();
    assert_eq!(actual, Some(s(expected)), "{name}");
}

#[test]
fn inherited_struct_arrays_export_every_class_reference_and_none() {
    let (mut vm, pawn) = pawn_with_equipment("equipment-text");
    let [pistol, baton] = ITEMS.map(|name| {
        let class = vm.find_class(WEAPONS, name).unwrap();
        Some(vm.class_object(class))
    });
    for (classes, expected) in [
        (vec![], "()"),
        (vec![None], "((weaponclass=None))"),
        (vec![pistol, None, baton], "((weaponclass=Class'Inventory.PistolWeapon'),(weaponclass=None),(weaponclass=Class'Inventory.BatonWeapon'))"),
        (vec![baton, None], "((weaponclass=Class'Inventory.BatonWeapon'),(weaponclass=None))"),
    ] {
        let entries = classes.into_iter().map(|class| Value::Struct(vec![Value::Object(class)])).collect();
        assert!(vm.store.set(pawn, EQUIPMENT, Value::Array(entries)));
        for name in [EQUIPMENT, "baseequipment"] {
            check_property(&mut vm, pawn, name, expected);
        }
    }
}

#[test]
fn unset_properties_export_their_defaults_and_missing_ones_export_nothing() {
    let (mut vm, pawn) = pawn_with_equipment("unset-text");
    for (name, expected) in [(EQUIPMENT, "()"), (RANDOM, "True"), (FORCE, "False"), ("bRandomGuns", "")] {
        check_property(&mut vm, pawn, name, expected);
    }
    assert!(vm.store.set(pawn, RANDOM, Value::Bool(false)));
    assert!(vm.store.set(pawn, FORCE, Value::Bool(true)));
    for (name, expected) in [(RANDOM, "False"), (FORCE, "True")] {
        check_property(&mut vm, pawn, name, expected);
    }
}

#[test]
fn find_object_observes_changed_paths_classes_and_config_values() {
    let package = "Lookup";
    let parent = "Parent";
    let child = "Child";
    let mut p = PackageBuilder::new(package);
    let base = p.class(parent, None);
    p.class(child, Some(base));
    let mut vm = load(&[p], "find-object-key");
    let base = vm.find_class(package, parent).unwrap();
    let sub = vm.find_class(package, child).unwrap();
    let a = vm.new_object(sub, Some("LongerName"));
    let b = vm.new_object(base, Some("B"));
    let [base, sub] = [base, sub].map(|class| Value::Object(Some(vm.class_object(class))));
    let find = |vm: &mut Vm<_>, path: &str, class: &Value| {
        reflect_native(vm, group::Reflect::FindObject, None, &[s(path), class.clone()]).unwrap()
    };
    let path_a = vm.store.object(a).path.to_ascii_uppercase();
    let path_b = vm.store.object(b).path.to_ascii_lowercase();
    assert_eq!(find(&mut vm, &path_a, &base), Some(Value::Object(Some(a))));
    assert_eq!(find(&mut vm, &path_b, &sub), Some(Value::Object(None)));
    assert_eq!(find(&mut vm, &path_b, &Value::Object(None)), Some(Value::Object(Some(b))));
    for (path, expected) in [(path_a, a), (path_b, b)] {
        let mut user = p2_package::Ini::default();
        user.set("Options", "Chosen", &path);
        vm.add_config("User", user);
        assert_eq!(find(&mut vm, "USR:Options.Chosen", &base), Some(Value::Object(Some(expected))));
    }
}

#[test]
fn may_fail_only_silences_a_missing_load_target() {
    let mut vm = Vm::new(Arc::new(p2_package::Loader::default()));
    let class = vm.stub("Core.Class", "Class");
    for (requested, quiet, warned) in [(Some(class), true, false), (Some(class), false, true), (None, true, true)] {
        let before = vm.diagnostics.log.len();
        let mut args = [s("MissingPackage.Absent"), Value::Object(requested), Value::Bool(quiet)];
        assert_eq!(vm.call_native("DynamicLoadObject", None, &mut args).unwrap(), Some(Value::Object(None)));
        assert_eq!(vm.diagnostics.log.len() - before, usize::from(warned));
    }
}

#[test]
fn find_and_load_give_none_for_another_class_or_no_package() {
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    package.int_property(class, "Count", 0);
    let mut vm = load(&[package], "find-and-load");
    let thing = vm.find_class("Fixture", "Thing").unwrap();
    let [thing_class, class_class] = [Value::Object(Some(vm.class_object(thing))), Value::Object(Some(vm.stub("Core.Class", "Class")))];
    let call = |vm: &mut Vm<_>, native: group::Reflect, args: &[Value]| reflect_native(vm, native, None, args).unwrap();
    let none = Some(Value::Object(None));
    assert_eq!(call(&mut vm, group::Reflect::FindObject, &[s("Fixture.Thing.Count"), thing_class.clone()]), none);
    assert_eq!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("Fixture.Thing.Count"), thing_class.clone()]), none);
    assert_eq!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("Nowhere.Thing"), thing_class]), none);
    assert_eq!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("Thing"), class_class.clone()]), none);
    assert!(matches!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("Fixture.Thing"), class_class.clone()]), Some(Value::Object(Some(_)))));
    let mut user = p2_package::Ini::default();
    user.set("Menu", "Root", "Fixture.Thing");
    vm.add_config("User", user);
    assert!(matches!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("usr:Menu.Root"), class_class.clone()]), Some(Value::Object(Some(_)))));
    assert_eq!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("usr:Menu.Missing"), class_class]), none);
}

#[test]
fn get_enum_checks_the_argument_type_before_reading_the_export() {
    let mut package = PackageBuilder::new("Reflection");
    for name in ["Mode", "Other"] {
        package.enumeration(name, &["Idle", "Busy"]);
    }
    let mut vm = load(&[package], "enum-query");
    let mode = vm.stub("Reflection.Mode", "Enum");
    let other = vm.stub("Reflection.Other", "Object");
    let busy = vm.intern("Busy");
    for (object, index, expected) in [
        (Some(mode), 1, busy),
        (Some(mode), -1, NameId::NONE),
        (Some(mode), 2, NameId::NONE),
        (Some(other), 1, NameId::NONE),
        (None, 0, NameId::NONE),
    ] {
        let result = vm.call_native("GetEnum", None, &mut [Value::Object(object), Value::Int(index)]).unwrap();
        assert_eq!(result, Some(Value::Name(expected)));
    }
}

#[test]
fn class_is_child_of_compares_classes_not_names() {
    let packages = ["Alpha", "Beta"].map(|name| {
        let mut package = PackageBuilder::new(name);
        let base = package.class("Base", None);
        package.class("Child", Some(base));
        package
    });
    let mut vm = load(&packages, "class-is-child-of");
    let [child, base, other] = [("Alpha", "Child"), ("Alpha", "Base"), ("Beta", "Base")].map(|(package, name)| {
        let class = vm.find_class(package, name).unwrap();
        Value::Object(Some(vm.class_object(class)))
    });
    let is_child = |vm: &mut Vm<_>, test: &Value, parent: &Value| reflect_native(vm, group::Reflect::ClassIsChildOf, None, &[test.clone(), parent.clone()]).unwrap();
    assert_eq!(is_child(&mut vm, &child, &base), Some(Value::Bool(true)));
    assert_eq!(is_child(&mut vm, &child, &child), Some(Value::Bool(true)));
    let none = Value::Object(None);
    for (test, parent) in [(&child, &other), (&none, &base), (&child, &none)] {
        assert_eq!(is_child(&mut vm, test, parent), Some(Value::Bool(false)));
    }
}
