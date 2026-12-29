use super::*;

#[test]
fn next_skin_walks_the_names_with_the_prefix() {
    let next = |current: &str, dir: i32| next_skin(["Skin.A1", "Skin.B1", "Other.X", "Skin.C1"].into_iter(), "skin.", current, dir);
    assert_eq!(next("Skin.B1", 1), Some(3));
    assert_eq!(next("skin.b1", -1), Some(0));
    assert_eq!(next("Skin.B1", 0), Some(1));
    assert_eq!(next("Skin.C1", 1), Some(0), "past the end wraps to the first");
    assert_eq!(next("Skin.A1", -1), None, "nothing before the first");
    assert_eq!(next("Unknown", 1), Some(3), "an unknown current gives the last");
    assert_eq!(next_skin(["Other.X"].into_iter(), "skin.", "", 1), None);
}

fn pending_sound(sound: u32, actor: u32, time: f32) -> Value {
    Value::Struct(vec![Value::Object(Some(ObjectId(sound))), Value::Object(Some(ObjectId(actor))), Value::Float(time), Value::Int(0), Value::Int(-1)])
}

#[test]
fn take_expired_steps_over_the_entry_after_a_removal() {
    let mut entries = vec![pending_sound(1, 1, 1.0), pending_sound(2, 2, 1.0), pending_sound(3, 3, 9.0)];
    assert_eq!(take_expired(&mut entries, 2, 5.0), [pending_sound(1, 1, 1.0)]);
    assert_eq!(entries, [pending_sound(2, 2, 1.0), pending_sound(3, 3, 9.0)]);
    assert_eq!(take_expired(&mut entries, 2, 5.0), [pending_sound(2, 2, 1.0)]);
}

#[test]
fn a_time_equal_to_now_has_not_expired() {
    let mut entries = vec![pending_sound(1, 1, 5.0)];
    assert!(take_expired(&mut entries, 2, 5.0).is_empty());
}

#[test]
fn something_is_taken_exactly_when_an_entry_has_expired() {
    let entries = vec![pending_sound(1, 1, 9.0), pending_sound(2, 2, 1.0), pending_sound(3, 3, 1.0)];
    for now in [0.5, 1.0, 5.0, 10.0] {
        assert_eq!(entries.iter().any(|entry| has_expired(entry, 2, now)), !take_expired(&mut entries.clone(), 2, now).is_empty());
    }
}

#[test]
fn valid_sound_refuses_a_remembered_sound_until_it_expires() {
    let filter = |sound, time| Value::Struct(vec![Value::Object(Some(ObjectId(sound))), Value::Float(time)]);
    let mut invalid = vec![filter(1, 10.0)];
    assert!(!valid_sound(&mut invalid, Some(ObjectId(1)), 5.0));
    assert!(valid_sound(&mut invalid, Some(ObjectId(2)), 5.0));
    assert!(valid_sound(&mut invalid, None, 5.0));
    assert!(valid_sound(&mut invalid, Some(ObjectId(1)), 11.0));
    assert!(invalid.is_empty());
}

#[test]
fn an_actor_has_one_pending_subtitle() {
    let mut pending = vec![pending_sound(1, 7, 1.0)];
    insert_pending(&mut pending, Some(ObjectId(8)), pending_sound(2, 8, 2.0));
    insert_pending(&mut pending, Some(ObjectId(7)), pending_sound(3, 7, 3.0));
    assert_eq!(pending, [pending_sound(3, 7, 3.0), pending_sound(2, 8, 2.0)]);
}

#[test]
fn subtitle_index_finds_a_tag_in_any_case() {
    let tags = Value::Array(vec![Value::Str("Intro".into()), Value::Str("Outro".into())]);
    assert_eq!(subtitle_index(Some(&tags), "outro"), Some(1));
    assert_eq!(subtitle_index(Some(&tags), "Missing"), None);
    assert_eq!(subtitle_index(Some(&tags), ""), None);
    assert_eq!(subtitle_index(None, "Intro"), None);
}

#[test]
fn curve_rejects_an_undefined_weight_and_skips_non_points() {
    use Value::{Array, Float, Struct};
    let curve = |points| Struct(vec![Array(points)]);
    let point = |x, y| Struct(vec![Float(x), Float(y)]);
    let duplicate = curve(vec![point(1.0, 3.0), point(1.0, 4.0)]);
    assert!(matches!(eval_curve(Some(&duplicate), 1.0), Err(Error::AssertFailed { line: 520, .. })));
    let gaps = curve(vec![Value::Map, point(0.0, 3.0), Value::Map, point(2.0, 5.0), Value::Map]);
    assert_eq!(eval_curve(Some(&gaps), 1.0).unwrap(), 4.0);
    assert_eq!(eval_curve(None, 1.0).unwrap(), 0.0);
}

#[test]
fn wildcards() {
    assert!(wildcard("*.fuk", "Foo.FUK"));
    assert!(wildcard("a?c*", "abcd"));
    assert!(wildcard("a*b*?d", "aBabcd"));
    assert!(!wildcard(&format!("{}z", "*a".repeat(32)), &"a".repeat(64)));
    assert!(!wildcard("*.fuk", "foo.u"));
    assert!(wildcard("*.*", "README"));
    assert!(wildcard("Foo.*", "foo"));
    assert!(!wildcard("Foo.*", "foobar"));
}

#[test]
fn registry_line() {
    let entry = registry_entry("(Name=Pkg.Cls,Class=Class,MetaClass=Engine.Pawn,Description=\"A, b\")");
    assert_eq!((entry.name.as_str(), entry.meta_class.as_str(), entry.description.as_str()), ("Pkg.Cls", "Engine.Pawn", "A, b"));
    let entry = registry_entry("(Name=Pkg.Cls,MetaClass=Engine.Pawn,Class=Class,Description=Two words)");
    assert_eq!((entry.class.as_str(), entry.description.as_str()), ("Engine.Pawn", "Two"));
}

#[test]
fn the_registry_reads_one_file_per_package_and_lists_core_languages() {
    let dir = std::env::temp_dir().join("p2-util-natives-registry");
    std::fs::create_dir_all(&dir).expect("making the test folder");
    for (file, text) in [
        ("A.int", "[Public]\nObject=(Name=A.Int,Class=Class,MetaClass=Engine.Pawn)\n"),
        ("A.det", "[Public]\nObject=(Name=A.Det,Class=Class,MetaClass=Engine.Pawn)\n"),
        ("B.int", "[Public]\nObject=(Name=B.Int,Class=Class,MetaClass=Engine.Pawn)\n"),
        ("B.det", "[Other]\nKey=1\n"),
        ("Core.int", ""),
        ("Core.u", ""),
    ] {
        std::fs::write(dir.join(file), text).expect("writing a test file");
    }
    let names = |language: &str| registry(&dir, &["*.u".into()], language).iter().map(|entry| (entry.name.clone(), entry.meta_class.clone())).collect::<Vec<_>>();
    let pawn = |name: &str| (name.to_owned(), "Engine.Pawn".to_owned());
    let language = ("int".to_owned(), LANGUAGE_CLASS.to_owned());
    assert_eq!(names("int"), [pawn("A.Int"), pawn("B.Int"), language.clone()]);
    assert_eq!(names("det"), [pawn("A.Det"), pawn("B.Int"), language]);
}

#[test]
fn the_registry_walks_every_paths_entry_in_order_and_keeps_repeats() {
    let root = crate::test_dir::TestDir::new("util-natives-registry-paths");
    let (system, extra) = (root.join("System"), root.join("Extra"));
    let object = |name: &str| format!("[Public]\nObject=(Name={name},Class=Class,MetaClass=Engine.Pawn)\n");
    for (file, text) in [
        (system.join("A.int"), object("A.Int")),
        (system.join("Core.int"), String::new()),
        (system.join("Core.det"), String::new()),
        (system.join("Core.u"), String::new()),
        (extra.join("B.int"), object("B.Int")),
        (extra.join("B.det"), "[Public]\n".to_owned()),
        (extra.join("C.int"), object("C.Int")),
        (extra.join("C.det"), "[Other]\nKey=1\n".to_owned()),
    ] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let paths = ["..\\Extra\\*.u", "*.u", "..\\Extra\\*.utx", "..\\Extra\\Loose.u", "..\\Extra\\B*.u"].map(str::to_owned);
    let names = |language: &str| registry(&system, &paths, language).iter().map(|entry| entry.name.clone()).collect::<Vec<_>>();
    assert_eq!(names("int"), ["B.Int", "C.Int", "A.Int", "B.Int", "C.Int", "det", "int"]);
    assert_eq!(names("det"), ["C.Int", "A.Int", "C.Int", "det", "int"], "a language file with the section wins even when empty");
}

#[test]
fn get_next_int_finds_a_short_meta_class_in_any_package() {
    let mut package = p2_test_package::PackageBuilder::new("Engine");
    package.class("Pawn", None);
    let dir = package.write_to_temp("registry-int-meta-class").unwrap();
    let lines = "[Public]\nObject=(Name=Extras.Hero,Class=Class,MetaClass=Engine.Pawn)\nObject=(Name=Extras.Skin,Class=Texture,MetaClass=Engine.Pawn)\n";
    std::fs::write(dir.join("Extras.int"), lines).unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let next = |vm: &mut Vm<_>, class: &str, index: i32| vm.call_native("GetNextInt", None, &mut [Value::Str(class.into()), Value::Int(index)]).unwrap();
    assert_eq!(next(&mut vm, "Pawn", 0), Some(Value::Str("Extras.Hero".into())));
    assert_eq!(next(&mut vm, "engine.pawn", 0), Some(Value::Str("Extras.Hero".into())));
    assert_eq!(next(&mut vm, "Pawn", 1), Some(Value::Str("".into())));
    assert_eq!(next(&mut vm, "Missing", 0), Some(Value::Str("".into())));
}

#[test]
fn localize_reads_the_configured_language_then_international_then_reports_a_miss() {
    let dir = crate::test_dir::TestDir::new("localize-fallback");
    std::fs::write(dir.join("Pkg.det"), "[Sec]\nBoth=Localized\n").unwrap();
    std::fs::write(dir.join("Pkg.int"), "[Sec]\nBoth=International\nQuoted=\"\"Word\"\"\n").unwrap();
    let loader = p2_package::Loader::new(&dir, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let mut system = Ini::default();
    system.set(ENGINE_SECTION, LANGUAGE_KEY, "det");
    vm.add_config("System", system);
    let before = vm.diagnostics.log.len();
    for (key, expected) in [("Both", "Localized"), ("Quoted", "\"Word\""), ("Unknown", "<?int?Pkg.Sec.Unknown?>")] {
        let input = ["Sec", key, "Pkg"].map(|s| Value::Str(s.into()));
        let mut args = input.clone();
        assert_eq!(vm.call_native("Localize", None, &mut args).unwrap(), Some(Value::Str(expected.into())));
        assert_eq!(args, input);
    }
    assert_eq!(vm.diagnostics.log[before..], ["No localization: Pkg.Sec.Unknown (int)"]);
}

#[test]
fn file_natives_measure_the_same_bytes_they_read() {
    use Value::{Array, Bool, Int, Str};
    let root = crate::test_dir::TestDir::new("native-files");
    let system = root.join("System");
    let folder = system.join("Notes");
    std::fs::create_dir_all(folder.join("Subdir")).unwrap();
    let note = "Journal.txt";
    let path = format!("Notes\\{note}");
    let other = "Other.txt";
    std::fs::write(folder.join(note), b"old").unwrap();
    std::fs::write(folder.join(other), [0xfe, 0xff, 0x03, 0x94]).unwrap();
    let loader = p2_package::Loader::new(&system, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.options.data_dir = Some(root.join("Data"));
    let text = |s: &str| Str(s.into());
    let size = |vm: &mut Vm<_>, file: &str| vm.call_native("FileSize", None, &mut [text(file)]).unwrap();
    let load = |vm: &mut Vm<_>, file: &str| {
        let mut args = [text("Previous"), text(file)];
        let loaded = vm.call_native("LoadFileToString", None, &mut args).unwrap();
        assert_eq!(args[1], text(file));
        (loaded, args[0].clone())
    };
    assert_eq!(size(&mut vm, &path), Some(Int(3)));
    assert_eq!(load(&mut vm, &format!("Notes/{other}")), (Some(Bool(true)), text("\u{394}")));
    let missing = "Notes/Missing.txt";
    assert_eq!(load(&mut vm, missing), (Some(Bool(false)), text("")));
    assert_eq!(size(&mut vm, missing), Some(Int(-1)));
    for (source, bytes) in [("caf\u{e9}", 4), ("\u{394}\u{1f9ed}", 8)] {
        let input = [text(source), text(&path)];
        let mut args = input.clone();
        assert_eq!(vm.call_native(SAVE_TEXT, None, &mut args).unwrap(), Some(Bool(true)));
        assert_eq!(args, input);
        assert_eq!(load(&mut vm, &path), (Some(Bool(true)), text(source)));
        assert_eq!(size(&mut vm, &path), Some(Int(bytes)));
        assert_eq!(std::fs::read(folder.join(note)).unwrap(), b"old");
    }
    assert_eq!(vm.call_native(SAVE_TEXT, None, &mut [text(""), text(&path)]).unwrap(), Some(Bool(false)));
    assert_eq!(size(&mut vm, &path), Some(Int(8)));
    for (mask, files, dirs, names) in [
        ("Notes\\*.TXT", true, false, vec![note, other]),
        ("Notes/*.*", false, true, vec!["Subdir"]),
        ("Notes/*", false, false, vec![]),
    ] {
        let mut args = [text(mask), Bool(files), Bool(dirs)];
        let result = vm.call_native("FindFiles", None, &mut args).unwrap();
        assert_eq!(result, Some(Array(names.into_iter().map(text).collect())));
    }
}

const SAVE_TEXT: &str = "SaveStringToFile";

#[test]
fn kill_message_replaces_one_killer_then_one_victim_in_the_intermediate_text() {
    let root = crate::test_dir::TestDir::new("kill-message");
    let loader = p2_package::Loader::new(&root, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    for (killer, victim, template, expected) in [
        ("A", "B", "%k beat %o", "A beat B"),
        ("A", "B", "%k and %k", "A and %k"),
        ("%o", "B", "%k died %o", "B died %o"),
        ("A", "%k", "%o and %o", "%k and %o"),
        ("A", "B", "%K and %O", ""),
        ("A", "B", "nobody", ""),
    ] {
        let mut args = [killer, victim, template].map(|s| Value::Str(s.into()));
        let result = vm.call_native("ParseKillMessage", None, &mut args).unwrap();
        assert_eq!(result, Some(Value::Str(expected.into())));
    }
}

#[test]
fn writes_stay_in_the_data_folder_and_never_reach_the_install() {
    let root = crate::test_dir::TestDir::new("util-natives-data");
    let (system, data) = (root.join("System"), root.join("Data"));
    std::fs::create_dir_all(&system).expect("making the test folder");
    let loader = p2_package::Loader::new(&system, &[]).expect("an empty loader");
    let mut vm = Vm::new(&loader);
    let saved = vm.call_native(SAVE_TEXT, None, &mut [Value::Str("hi".into()), Value::Str("Note.txt".into())]).expect("the native runs");
    assert_eq!(saved, Some(Value::Bool(false)));
    assert!(!system.join("Note.txt").exists());
    vm.options.data_dir = Some(data.clone());
    let written = vm.write_path("Sub\\Note.txt").expect("a relative path has a data path");
    assert_eq!(written, data.join("System").join("Sub").join("Note.txt"));
    assert!(written.parent().is_some_and(Path::is_dir));
    std::fs::write(&written, "hi").expect("writing the test file");
    assert_eq!(vm.read_path("Sub/Note.txt"), written);
    assert_eq!(vm.read_path("Sub/Other.txt"), system.join("Sub/Other.txt"));
    let absolute = std::env::temp_dir().join("x.txt").display().to_string();
    assert_eq!([vm.write_path(&absolute), vm.write_path("..\\..\\..\\Escape.txt")], [None, None]);
}
