use std::sync::Arc;

use p2_package::Loader;
use p2_test_package::PackageBuilder;

use crate::{ObjectId, Value, Vm};

fn per_object_package(name: &str) -> (PackageBuilder, i32, i32) {
    use p2_script::flags::{CLASS_CONFIG, CLASS_PER_OBJECT_CONFIG, CPF_CONFIG};
    let mut package = PackageBuilder::new(name);
    let object = package.class("Object", None);
    package.property(object, "Outer", p2_test_package::PropertyType::Object, 0);
    let browser = package.class("Browser", Some(object));
    package.class_flags(browser, CLASS_CONFIG | CLASS_PER_OBJECT_CONFIG);
    for property in ["Count", "Extra"] {
        package.int_property(browser, property, CPF_CONFIG);
    }
    (package, object, browser)
}

fn per_object_vm(package: &PackageBuilder, dir: &str) -> Vm<Arc<Loader>> {
    let dir = package.write_to_temp(dir).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

#[test]
fn a_per_object_config_object_from_a_package_reads_its_outers_ini_before_its_saved_properties() {
    let (mut package, _, browser) = per_object_package("Menus");
    let saved = package.object(browser, "Saved");
    package.default_int(saved, "Count", 9);
    let mut vm = per_object_vm(&package, "per-object-package");
    vm.add_config("Menus", p2_package::Ini::parse("[Saved]\nCount=3\nExtra=4\n"));
    let id = vm.loader().loaded_id("Menus").unwrap();
    let saved = vm.load_object(id, saved as usize - 1).unwrap();
    assert_eq!(["Count", "Extra"].map(|name| vm.store.get(saved, name)), [9, 4].map(|n| Some(Value::Int(n))));
}

#[test]
fn new_sets_the_outer_before_a_per_object_config_picks_its_ini() {
    use p2_test_package::{Script, token::Token};
    let (mut package, object, browser) = per_object_package("Fixture");
    let maker = package.class("Maker", Some(object));
    let make = package.function(maker, "Make", 0);
    let name = package.name("Mine") as i32;
    let new = Script::new().token(Token::Return).token(Token::New).token(Token::SelfObject).token(Token::NameConst).object(name);
    package.script(make, new.token(Token::Nothing).token(Token::ObjectConst).object(browser));
    let mut vm = per_object_vm(&package, "per-object-new");
    vm.add_config("System", p2_package::Ini::parse("[Mine]\nCount=3\n"));
    vm.add_config("Menu", p2_package::Ini::parse("[Mine]\nCount=5\n"));
    let maker = vm.find_class("Fixture", "Maker").unwrap();
    let menu = vm.new_object(maker, Some("Menu"));
    let function = vm.find_function(maker, "Make").unwrap().unwrap();
    let Some(Value::Object(Some(made))) = vm.call(&function, Some(menu), maker, []).unwrap() else { panic!("new made nothing") };
    assert_eq!([vm.store.get(made, "Count"), vm.store.get(made, "Outer")], [Some(Value::Int(5)), Some(Value::Object(Some(menu)))]);
}

#[test]
fn export_class_distinguishes_misses_and_prefers_requested_types_at_one_path() {
    let mut p = PackageBuilder::new("Exports");
    let path = "Exports.Shared";
    let model = "Model";
    let mesh = "Mesh";
    let skeletal = "SkeletalMesh";
    for name in [model, skeletal, mesh] {
        let class = p.class(name, None);
        p.object(class, "Shared");
    }
    let dir = p.write_to_temp("export-priority").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load("Exports").unwrap();
    let vm = Vm::new(Arc::new(loader));
    assert_eq!(vm.export_class("Unloaded.Shared", mesh), None);
    assert_eq!(vm.export_class("Exports.Absent", mesh), Some(None));
    for (wanted, found) in [("", model), ("Unknown", model), ("mesh", mesh), ("LodMesh", skeletal), ("Primitive", skeletal)] {
        assert_eq!(vm.export_class(path, wanted), Some(Some(found.to_owned())), "{wanted}");
    }
}

#[test]
fn dynamic_load_object_loads_a_package_the_map_did_not() {
    let mut assets = PackageBuilder::new("LateAssets");
    assets.class("Thing", None);
    let dir = assets.write_to_temp("late-package").unwrap();
    PackageBuilder::new("EarlyScripts").write_to_temp("late-package").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load("EarlyScripts").unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    assert!(vm.loader().loaded_id("LateAssets").is_none());
    let class = vm.stub("Core.Class", "Class");
    let found = vm.call_native("DynamicLoadObject", None, &mut [Value::Str("LateAssets.Thing".into()), Value::Object(Some(class))]).unwrap();
    assert!(vm.loader().loaded_id("LateAssets").is_some());
    assert!(matches!(found, Some(Value::Object(Some(_)))), "{found:?}");
    assert!(vm.loader().loaded_id("EarlyScripts").is_some());
}

#[test]
fn dynamic_load_object_reads_a_package_a_borrowed_loader_cannot_take() {
    let mut assets = PackageBuilder::new("SideAssets");
    let thing = assets.class("Thing", None);
    assets.int_property(thing, "Count", 0);
    let dir = assets.write_to_temp("side-package").unwrap();
    let loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    let mut vm = Vm::new(&loader);
    let class = vm.stub("Core.IntProperty", "Class");
    let load = |vm: &mut Vm<&Loader>, path: &str| vm.call_native("DynamicLoadObject", None, &mut [Value::Str(path.into()), Value::Object(Some(class))]).unwrap();
    assert!(matches!(load(&mut vm, "SideAssets.Count"), Some(Value::Object(Some(_)))));
    assert_eq!(load(&mut vm, "SideAssets.Missing"), Some(Value::Object(None)));
    assert_eq!(load(&mut vm, "Nowhere.Count"), Some(Value::Object(None)));
}

#[test]
fn dynamic_load_object_finds_an_old_path_in_a_remap_target_and_skips_a_missing_one() {
    let (mut vm, _) = crate::class_load::tests::remap_vm("remap-dynamic-load", "Old=New
Old=Missing
Gone=New
");
    let class = vm.stub("Core.Class", "Class");
    let thing = vm.find_class("New", "Thing").unwrap();
    let thing = vm.class_object(thing);
    let call = |vm: &mut Vm<Arc<Loader>>, native: &str, path: &str, class: ObjectId| match vm.call_native(native, None, &mut [Value::Str(path.into()), Value::Object(Some(class))]).unwrap() {
        Some(Value::Object(found)) => found.map(|found| vm.store.object(found).path.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(call(&mut vm, "DynamicLoadObject", "Old.Thing", class).as_deref(), Some("New.Thing"));
    assert_eq!(call(&mut vm, "DynamicLoadObject", "Gone.Thing", class).as_deref(), Some("New.Thing"));
    assert_eq!(call(&mut vm, "DynamicLoadObject", "Old.Prop", thing).as_deref(), Some("New.Prop"));
    assert_eq!(call(&mut vm, "DynamicLoadObject", "Old.Nothing", thing), None);
    assert_eq!(call(&mut vm, "FindObject", "Old.Thing", class), None);
    assert_eq!(vm.static_load_object("Old.Thing", crate::class_load::CLASS, super::TargetFailure::Ends).unwrap(), None);
    let thing_class = vm.find_class("New", "Thing").unwrap();
    let made = vm.new_object(thing_class, Some("Made"));
    let made_path = vm.store.object(made).path.clone();
    assert_eq!(call(&mut vm, "DynamicLoadObject", &made_path, thing), Some(made_path));
}

#[test]
fn an_overlay_answers_every_subclass_lookup_and_needs_both_functions() {
    let mut package = PackageBuilder::new("Pages");
    let page = package.class("Page", None);
    package.function(page, "AddHelpItem", 0);
    package.class("Options", Some(page));
    let graft = package.class("Graft", Some(page));
    package.function(graft, "AddHelpItem", 0);
    let dir = package.write_to_temp("function-overlay").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let found = |vm: &mut Vm<Arc<Loader>>, class: &str| {
        let class = vm.find_class("Pages", class).unwrap();
        vm.find_function(class, "AddHelpItem").unwrap().map(|function| (function.package, function.export))
    };
    let (retail, ours) = (found(&mut vm, "Page"), found(&mut vm, "Graft"));
    assert_ne!(retail, ours);
    assert_eq!(found(&mut vm, "Options"), retail);
    assert!(!vm.overlay_function(("Pages", "Page", "Missing"), ("Pages", "Graft", "AddHelpItem")));
    assert!(vm.overlay_function(("Pages", "Page", "AddHelpItem"), ("Pages", "Graft", "AddHelpItem")));
    assert_eq!(found(&mut vm, "Options"), ours, "the cached retail lookup is dropped");
    assert_eq!(found(&mut vm, "Page"), ours);
}

#[test]
fn the_running_scene_is_the_actor_walks_through_spawns_removals_and_a_stub_loaded_late() {
    use p2_test_package::PropertyType;
    use crate::{Kind, classes, object::Stamp};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
    let scene = package.class("SceneManager", Some(actor));
    package.property(scene, "bIsRunning", PropertyType::Bool, 0);
    let dir = package.write_to_temp("running-scene").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let (actor, scene) = (vm.find_class("Fixture", "Actor").unwrap(), vm.find_class("Fixture", "SceneManager").unwrap());
    let walked = |vm: &Vm<Arc<Loader>>| vm.actors().find(|&a| vm.store.is_a(a, Kind::SceneManager) && !vm.store.is_deleted(a) && vm.store.read_or(a, classes::SceneManager::bIsRunning, false));
    let both = |vm: &mut Vm<Arc<Loader>>| (vm.running_scene(), walked(vm));
    let run = |vm: &mut Vm<Arc<Loader>>, scene| {
        vm.store.set(scene, classes::SceneManager::bIsRunning, Value::Bool(true));
    };
    let late = vm.stub("Fixture.LateScene", "SceneManager");
    vm.new_object(actor, None);
    let [first, second] = [(); 2].map(|()| vm.new_object(scene, None));
    assert_eq!(both(&mut vm), (None, None));
    run(&mut vm, second);
    assert_eq!(both(&mut vm), (Some(second), Some(second)));
    run(&mut vm, first);
    assert_eq!(both(&mut vm), (Some(first), Some(first)));
    vm.store.actor_ids.remove(&first);
    assert_eq!(both(&mut vm), (Some(second), Some(second)));

    let defaults = vm.store.class(scene).defaults.clone();
    vm.store.objects[late.0 as usize].class = Some(scene);
    if let Some((_, slot)) = vm.store.mem_mut(late, Stamp::Drawn) {
        *slot = defaults;
    }
    vm.set_header(late, scene);
    run(&mut vm, late);
    assert_eq!(both(&mut vm), (Some(late), Some(late)));
}

#[path = "objects/late_references.rs"]
mod late_references;
