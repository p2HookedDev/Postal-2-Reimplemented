use std::path::PathBuf;

use super::{MENU_OVERLAYS, MapScoped, despawn_map_scoped, found_map, map_package, start_map};

#[test]
fn map_names_become_package_paths() {
    let expected = PathBuf::from("Maps").join("Startup.fuk").display().to_string();
    assert_eq!(map_package("Startup.fuk"), expected);
    assert_eq!(map_package("Startup"), expected);
}

#[test]
fn travel_takes_the_map_the_search_paths_find() {
    let base = std::env::temp_dir().join(format!("p2-found-map-{}", std::process::id()));
    let (root, shared) = (base.join("Game"), base.join("Shared"));
    for dir in [root.join("System"), root.join("Maps"), shared.join("Maps")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(root.join("Maps").join("Own.fuk"), b"").unwrap();
    std::fs::write(shared.join("Maps").join("Base.fuk"), b"").unwrap();
    let loader = p2_package::Loader::new(&root.join("System"), &[r"..\Maps\*.fuk".into(), r"..\..\Shared\Maps\*.fuk".into()]).unwrap();
    assert_eq!(found_map(&loader, &root, "Own"), map_package("Own"));
    assert_eq!(found_map(&loader, &root, "Own.fuk"), map_package("Own"));
    assert_eq!(found_map(&loader, &root, "Base"), shared.join("Maps").join("Base.fuk").display().to_string());
    assert_eq!(found_map(&loader, &root, "Missing"), map_package("Missing"));
}

#[test]
fn leaving_a_map_despawns_what_was_made_for_it() {
    let mut world = bevy::ecs::world::World::new();
    let root = world.spawn(MapScoped).id();
    let child = world.spawn(bevy::ecs::prelude::ChildOf(root)).id();
    let overlay = world.spawn(MapScoped).id();
    let kept = world.spawn_empty().id();
    despawn_map_scoped(&mut world);
    assert!([root, child, overlay].iter().all(|&entity| world.get_entity(entity).is_err()));
    assert!(world.get_entity(kept).is_ok());
}

#[test]
fn only_ordinary_travel_within_one_game_carries_the_live_music_handles() {
    use super::{LeftLevel, MusicFrom, Play, PlayWorld, travel_music};
    use p2_bevy_assets::library::{PARADISE_LOST_FOLDER, SYSTEM_FOLDER};

    let mut play = Play::default();
    let level = PlayWorld::with_actors([]);
    let origin = level.origin();
    play.set(Some(level));
    let generation = play.generation();
    let left = LeftLevel::leave(&mut play).expect("the VM leaves its level");
    let system = std::path::Path::new(SYSTEM_FOLDER);
    let other = PathBuf::from(PARADISE_LOST_FOLDER).join(SYSTEM_FOLDER);
    let travel = Some("Town?peer");
    assert_eq!(travel_music(Some(&left), Some(system), system, travel), MusicFrom::Travel { generation, origin });
    assert_eq!(travel_music(None, Some(system), system, travel), MusicFrom::Fresh);
    assert_eq!(travel_music(Some(&left), Some(system), system, None), MusicFrom::Fresh);
    assert_eq!(travel_music(Some(&left), Some(system), system, Some("Town?LOAD=2")), MusicFrom::Fresh);
    assert_eq!(travel_music(Some(&left), Some(system), &other, travel), MusicFrom::Fresh);
}

#[test]
fn a_level_handed_back_after_a_failed_travel_still_watches_its_actors() {
    use super::{FxHashSet, LeftLevel, LoadError, Loader, ObjectId, Play, PlayWorld, SceneTargets, Session, Vec3, Vm, particles};
    use bevy::ecs::prelude::Res;
    use bevy::ecs::system::RunSystemOnce;
    use p2_test_package::{PackageBuilder, PropertyType};

    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    let emitter = package.class("Emitter", Some(actor));
    package.array_property(emitter, "Emitters", PropertyType::Object, 0);
    package.class("Projector", Some(actor));
    let dir = package.write_to_temp("failed-travel-watches").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load("Fixture").unwrap();
    let loader = std::sync::Arc::new(loader);
    let mut vm = Vm::new(loader.clone());
    let [smoke, decal, detached] = ["Emitter", "Projector", "Projector"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    let born = crate::actors::emitter_actor(&vm, smoke).unwrap();
    let mut level = PlayWorld::new(vm, loader, Vec3::ZERO, None);
    level.watch(decal);
    level.watch(detached);
    level.unwatch(detached);

    let mut app = super::load::tests::host();
    let world = app.world_mut();
    world.resource_mut::<Play>().set(Some(level));
    let mut born = Some(born);
    world.run_system_once(move |mut t: SceneTargets| particles::add_particles(born.take().map(|born| (smoke, born)).into_iter().collect(), Vec3::ZERO, &mut t.spawn_targets())).unwrap();
    let watched = |play: &Play| play.world().unwrap().watched().collect::<FxHashSet<ObjectId>>();
    let expected = FxHashSet::from_iter([smoke, decal]);
    assert_eq!(watched(world.resource::<Play>()), expected);

    world
        .run_system_once(|session: Res<Session>, mut t: SceneTargets| {
            let generation = t.play.generation();
            let left = LeftLevel::leave(&mut t.play).unwrap();
            assert!(t.play.world().is_none());
            let source = std::io::ErrorKind::PermissionDenied.into();
            let error = LoadError::Resolve(p2_package::ResolveError::Io { path: "Broken.utx".into(), source });
            session.take_back(Box::new(left), &error, &mut t);
            assert_eq!(t.play.world().unwrap().music_from, super::MusicFrom::Returned { generation });
        })
        .unwrap();
    assert_eq!(world.resource::<super::Particles>().actors.len(), 1);
    assert_eq!(watched(world.resource::<Play>()), expected, "the level kept on screen must keep its watched actors");
}

#[test]
fn a_failed_travel_returns_to_the_game_folder_of_the_level_it_keeps() {
    use super::{LeftLevel, LoadError, Play, PlayWorld, SceneTargets, Session};
    use bevy::ecs::prelude::Res;
    use bevy::ecs::system::RunSystemOnce;
    use p2_bevy_assets::library::{PARADISE_LOST_FOLDER, SYSTEM_FOLDER, game_folder_of};
    use p2_host::game_dir::{enter_game, game_folder, user_data};

    if !crate::isolated::game_folder(module_path!(), "a_failed_travel_returns_to_the_game_folder_of_the_level_it_keeps") {
        return;
    }

    let mut app = super::load::tests::host();
    let world = app.world_mut();
    let root = world.resource::<Session>().root().to_path_buf();
    assert!(!root.exists(), "a real system folder would have its inis started");
    let [base, expansion] = [root.clone(), root.join(PARADISE_LOST_FOLDER)].map(|game| game.join(SYSTEM_FOLDER));
    let kept = game_folder_of(&user_data().unwrap(), &root, &expansion);
    world.resource_mut::<Session>().map_system = Some(expansion.clone());
    for target in [base, expansion] {
        world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
        enter_game(&root, &target);
        world
            .run_system_once(|session: Res<Session>, mut t: SceneTargets| {
                let left = LeftLevel::leave(&mut t.play).unwrap();
                session.take_back(Box::new(left), &LoadError::NotOnSearchPaths { name: "Broken".into() }, &mut t);
            })
            .unwrap();
        assert!(world.resource::<Play>().world().is_some());
        assert_eq!(game_folder().as_ref(), Some(&kept));
    }
}

#[test]
fn startup_resolves_game_options_and_expansion_ini_before_loading() {
    use super::{LoadMap, Loader, Vm};
    use p2_package::{Ini, LaunchOptions};
    use p2_test_package::PackageBuilder;

    let mut scripts = PackageBuilder::new("Modes");
    for name in ["Base", "Addon", "Custom"] {
        scripts.class(name, None);
    }
    let root = scripts.write_to_temp("startup-target").unwrap();
    let system = root.join("System");
    let copies = root.join("Copies");
    let maps = root.join("Maps");
    for dir in [&system, &maps, &copies.join("System")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    for map in ["Lobby", "Addon", "UserMap"] {
        std::fs::write(root.join(map_package(map)), []).unwrap();
    }
    let base = "[URL]\nLocalMap=Lobby.fuk\n[Engine.Engine]\nDefaultGame=Modes.Base";
    let addon = "[URL]\nLocalMap=Addon\n[Engine.Engine]\nDefaultGame=Modes.Addon";
    let name = "Expansion.ini";
    std::fs::write(system.join(name), base).unwrap();
    std::fs::write(copies.join("System").join(name), addon).unwrap();
    let launch = LaunchOptions { ini: Some(name.into()), ..Default::default() };
    let mut loader = Loader::new(&system, &[r"..\Maps\*.fuk".into(), r"..\*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let loader = std::sync::Arc::new(loader);
    let mut vm = Vm::new(loader.clone());
    let custom = "UserMap.fuk?Game=Modes.Custom?Mutator=Extras.One#Door";
    for (dir, map, mode) in [(None, "Lobby", "Base"), (Some(copies), "Addon", "Addon")] {
        let ini = p2_host::inis::GameInis::new(&system, dir, &launch).read(name);
        vm.add_config("System", ini.clone());
        let target = LoadMap::startup(&root, &loader, &ini, ["-log".into(), "Missing".into()]).unwrap();
        assert_eq!(target.package, map_package(map));
        assert!(target.url.is_none());
        assert_eq!(vm.default_game_class(), Some(vm.find_class("Modes", mode).unwrap()));
        let target = LoadMap::startup(&root, &loader, &ini, [custom.into(), map.into()]).unwrap();
        assert_eq!(target.package, map_package("UserMap"));
        assert_eq!(target.url.as_deref(), Some(custom));
        assert_eq!(vm.url_game_class(target.url.as_deref().unwrap()), Some(vm.find_class("Modes", "Custom").unwrap()));
    }
    for value in ["", "?Game=Modes.Custom"] {
        let ini = Ini::parse(&format!("[URL]\nLocalMap={value}"));
        assert_eq!(LoadMap::startup(&root, &loader, &ini, []).unwrap_err(), "no [URL] LocalMap in the system ini");
    }
    let missing = Ini::parse("[URL]\nLocalMap=Gone?Game=Modes.Base");
    assert_eq!(LoadMap::startup(&root, &loader, &missing, []).unwrap_err(), "Startup map Gone could not be found");
}

#[test]
fn start_map_skips_what_names_no_map() {
    let base = std::env::temp_dir().join(format!("p2-game-start-map-{}", std::process::id()));
    let (root, shared) = (base.join("Game"), base.join("Shared"));
    for dir in [root.join("System"), root.join("Maps"), shared.join("Maps")] {
        std::fs::create_dir_all(dir).expect("making the test folders");
    }
    let maps = root.join("Maps");
    std::fs::write(maps.join("Church.fuk"), b"").expect("writing the test map");
    std::fs::write(shared.join("Maps").join("Base.fuk"), b"").expect("writing the shared map");
    let root = p2_package::Loader::new(&root.join("System"), &[r"..\Maps\*.fuk".into(), r"..\..\Shared\Maps\*.fuk".into()]).expect("the folders are read");
    let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
    let file = maps.join("Church.fuk").display().to_string();
    let skipped = args(&["C:\\Games\\p2-game.exe", file.as_str(), "-windowed", "+connect", "Game=x", "Nope", "Church"]);
    assert_eq!(start_map(skipped, &root).as_deref(), Some("Church"));
    assert_eq!(start_map(args(&["Church.fuk"]), &root).as_deref(), Some("Church.fuk"));
    assert_eq!(start_map(args(&["Nope", "-log", "x=1"]), &root), None);
    assert_eq!(start_map(args(&[file.as_str()]), &root), None);
    assert_eq!(start_map(Vec::new(), &root), None);
    assert_eq!(start_map(args(&["Church?Mutator=Pkg.Extra"]), &root).as_deref(), Some("Church?Mutator=Pkg.Extra"));
    assert_eq!(start_map(args(&["-log", "Base"]), &root).as_deref(), Some("Base"));
    assert_eq!(super::url_map("Church?Mutator=Pkg.Extra"), "Church");
}

#[test]
fn the_compiled_image_page_and_host_agree_on_the_render_device_keys() {
    use p2_host::settings::{
        MODERN_AA_QUALITY, MODERN_ANTI_ALIASING, MODERN_BLOOM, MODERN_FILTERING, MODERN_PHOTO_FULL_SIZE, MODERN_PHOTO_SCALE, MODERN_RENDER_SCALE, MODERN_SHARPEN, QUERIES,
    };
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../script/P2Modern");
    let bytes = std::fs::read(folder.join("P2Modern.u")).expect("our P2Modern.u");
    let package = p2_package::Package::parse(&bytes).unwrap();
    use p2_script::{Callee, Expr, ScriptObject};
    let verify = |class: &str, method: &str, keys: &[&str], required: &[&str]| {
        let at = package.export_by_path(&format!("{class}.{method}")).expect("compiled menu function");
        let Some(ScriptObject::Function(function)) = p2_script::read_export(&package, &bytes, at).unwrap() else { panic!("missing {class}.{method}") };
        let statements = p2_script::decode_script(&package, &function.base.script, function.base.script_size).unwrap();
        let (mut calls, mut rows) = (Vec::new(), Vec::new());
        for statement in statements {
            statement.expr.visit(&mut |expr| {
                let Expr::Call { callee, args } = expr else { return };
                let name = match *callee {
                    Callee::Virtual(index) | Callee::Global(index) => package.name(index),
                    Callee::Final(index) => package.object_name(index).unwrap(),
                    _ => return,
                };
                calls.push(name);
                if matches!(name, "AddLevelSlider" | "AddLevelCombo" | "AddRow") {
                    let Expr::StringConst(key) = &args[1] else { panic!("expected a settings key in {class}.{method}") };
                    rows.push(key.clone());
                }
            });
        }
        let source = std::fs::read_to_string(folder.join(format!("Classes/{class}.uc"))).unwrap();
        let expected: Vec<_> = keys.iter().map(|key| {
            assert!(QUERIES.contains(key));
            let name = key.split_whitespace().last().unwrap();
            assert!(source.contains(&format!("\"{name}\"")));
            name
        }).collect();
        assert_eq!(rows, expected, "rebuild P2Modern.u for {class}.{method}");
        for call in required {
            assert!(source.contains(&format!("{call}();")) && calls.contains(call), "{class}.{method} should call {call}");
        }
    };
    let image = [MODERN_ANTI_ALIASING, MODERN_BLOOM, MODERN_SHARPEN, MODERN_AA_QUALITY, MODERN_RENDER_SCALE, MODERN_FILTERING];
    verify("ModernMenuImage", "CreateMenuContents", &image, &["AddPhotoOutputRows", "LoadRows"]);
    verify("ModernMenuPhotoPicture", "AddPageRows", &[], &["AddPhotoOutputRows"]);
    verify("ModernMenuPhotoPicture", "LoadSliders", &[], &["LoadRows"]);
    verify("ModernMenuPage", "AddPhotoOutputRows", &[MODERN_PHOTO_SCALE, MODERN_PHOTO_FULL_SIZE], &[]);
}

#[test]
fn a_menu_overlay_class_declares_only_the_function_it_answers() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../script/P2Modern/P2Modern.u");
    let package = p2_package::Package::parse(&std::fs::read(path).expect("our P2Modern.u")).expect("parsing P2Modern.u");
    for ((_, function), class) in MENU_OVERLAYS {
        let at = package.exports.iter().position(|export| export.package_index == 0 && package.name(export.object_name) == class).expect("the overlay class");
        let declared: Vec<&str> = package
            .exports
            .iter()
            .filter(|export| export.package_index == at as i32 + 1 && package.object_name(export.class_index) != Some("TextBuffer"))
            .map(|export| package.name(export.object_name))
            .collect();
        assert_eq!(declared, [function], "P2Modern.{class} runs on the retail page object, which has none of its other members");
    }
}
