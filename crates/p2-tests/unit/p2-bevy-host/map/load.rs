use super::*;
use bevy::asset::AssetApp;
use bevy::ecs::message::Messages;
use bevy::state::prelude::State;

#[test]
fn level_loading_steps_follow_the_ini_then_the_map_in_the_fixed_maps_folder() {
    let root = std::env::temp_dir().join(format!("p2-level-loading-{}", std::process::id()));
    let (system, maps, other) = (root.join("System"), root.join("Maps"), root.join("Other"));
    for dir in [&system, &maps, &other] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(maps.join("Town.fuk"), vec![0_u8; 6_000]).unwrap();
    std::fs::write(other.join("Far.fuk"), vec![0_u8; 6_000]).unwrap();
    std::fs::write(maps.join("Empty.fuk"), b"").unwrap();
    assert_eq!(level_loading_steps(Some(" 1954x"), &system, "Town"), 1954);
    assert_eq!(level_loading_steps(Some("x"), &system, "Town"), 0);
    assert_eq!(level_loading_steps(Some("-3"), &system, "Town"), -3);
    assert_eq!(level_loading_steps(None, &system, "Town"), 2);
    assert_eq!(level_loading_steps(None, &system, "Far"), DEFAULT_LEVEL_STEPS);
    assert_eq!(level_loading_steps(None, &system, "Empty"), 0);
    assert_eq!(size_steps(5_862_000), 1954);
}

#[test]
fn phase_fill_clamps_below_full() {
    assert!((phase_fill(977, 1954) - 0.5).abs() < 1e-6);
    assert!((phase_fill(5000, 1954) - PHASE_FILL_LIMIT).abs() < 1e-6);
    assert!(phase_fill(10, 0).abs() < f32::EPSILON);
}

pub(in crate::map) fn host() -> App {
    use bevy::app::PluginGroup;
    let root = std::env::temp_dir().join("p2-bevy-host-no-such-install");
    let mut app = App::new();
    app.add_plugins((
        bevy::MinimalPlugins,
        bevy::asset::AssetPlugin::default(),
        bevy::transform::TransformPlugin,
        bevy::state::app::StatesPlugin,
        p2_render::P2RenderPlugins.build().disable::<p2_render::post::gamma::GammaPlugin>().disable::<p2_render::modern::ModernGraphicsPlugin>().disable::<p2_render::effects::wounds::WoundsPlugin>(),
        crate::play::PlayPlugin,
        crate::animation::AnimationPlugin,
        MapLoadPlugin,
    ))
    .init_asset::<Mesh>()
    .init_asset::<Image>()
    .init_asset::<bevy::pbr::StandardMaterial>()
    .init_asset::<SkinnedMeshInverseBindposes>()
    .init_asset::<bevy::audio::AudioSource>()
    .init_resource::<Fluids>()
    .init_resource::<MaterialSwitches>()
    .init_resource::<Projectors>()
    .init_resource::<Particles>()
    .init_resource::<SpawnedActors>()
    .init_resource::<Hud>()
    .insert_resource(Session::new(root));
    app
}

#[test]
fn a_map_that_cannot_be_opened_fails_is_dropped_and_no_map_is_loading() {
    let mut app = host();
    app.world_mut().write_message(LoadMap { package: map_package("Nope"), url: None });
    let level = app.world().resource::<p2_render::effects::particle_frame::DrawnParticles>().level;
    app.world_mut().run_schedule(EguiPrimaryContextPass);
    assert_ne!(app.world().resource::<p2_render::effects::particle_frame::DrawnParticles>().level, level);
    let failures: Vec<String> = app.world_mut().resource_mut::<Messages<MapFailed>>().drain().map(|failed| failed.0).collect();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("Nope"), "{failures:?}");
    app.update();
    assert_eq!(*app.world().resource::<State<MapState>>().get(), MapState::Empty);
    assert!(app.world().resource::<Session>().loading().is_none());
}

const TRAVEL_FAILURE: &str = "Failure";

fn level_that_keeps_its_travel_failure() -> p2_test_package::PackageBuilder {
    use p2_script::flags::{CPF_OUT_PARM, CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
    use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

    let mut p = PackageBuilder::new("Level");
    let actor = p.class("Actor", None);
    let info = p.class("LevelInfo", Some(actor));
    p.property(info, "Game", Ty::Object, 0);
    p.object(info, "MapLevel");
    let controller = p.class("PlayerController", Some(actor));
    let failure = p.property(controller, TRAVEL_FAILURE, Ty::Str, 0);
    let failed = p.function(controller, "ClientTravelFailed", FUNC_EVENT);
    let error = p.property(failed, "Error", Ty::Str, CPF_PARM);
    p.script(failed, Script::new().token(Token::Let).token(Token::InstanceVariable).object(failure).token(Token::LocalVariable).object(error).return_void());
    let player = p.object(controller, "TestPlayer");
    let game = p.class("GameInfo", Some(actor));
    let login = p.function(game, "Login", FUNC_EVENT);
    for param in ["Portal", "Options"] {
        p.property(login, param, Ty::Str, CPF_PARM);
    }
    p.property(login, "Error", Ty::Str, CPF_PARM | CPF_OUT_PARM);
    p.property(login, "ReturnValue", Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    p.script(login, Script::new().token(Token::Return).token(Token::ObjectConst).object(player));
    p
}

#[test]
fn the_map_reader_needs_an_audio_output_even_for_a_valid_file() {
    use bevy::ecs::system::RunSystemOnce;
    let root = p2_test_package::TestDir::new("level-audio");
    let music = root.join("Music");
    std::fs::create_dir(&music).unwrap();
    std::fs::write(music.join("Town.ogg"), crate::isolated::SILENT_WAV).unwrap();
    let loader = Loader::new(&root, &[]).unwrap();
    let mut app = host();
    let world = app.world_mut();
    world.insert_resource(Session::new(root.to_path_buf()));
    let open = |world: &mut bevy::ecs::world::World| {
        let mut setup = world.run_system_once(|session: Res<Session>, targets: SceneTargets| session.vm_setup(&targets)).unwrap();
        (setup.songs)(&loader, "Town").is_some()
    };
    assert!(open(world));
    world.remove_resource::<Assets<bevy::audio::AudioSource>>().unwrap();
    assert!(!open(world));
}

#[test]
fn only_a_live_slot_load_checks_for_a_missing_map_before_changing_games() {
    use bevy::ecs::system::RunSystemOnce;
    use p2_bevy_assets::library::{PARADISE_LOST_FOLDER, SYSTEM_FOLDER};

    let mut app = host();
    let world = app.world_mut();
    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    world.run_system_once(|mut session: ResMut<Session>, mut t: SceneTargets| {
        session.map_system = Some(session.root.join(PARADISE_LOST_FOLDER).join(SYSTEM_FOLDER));
        let package = map_package("Gone");
        let url = Some("?game=Mode.One?LOAD=3".to_owned());
        let error = session.begin_load(&package, url.clone(), &mut t).unwrap_err();
        assert!(matches!(error, LoadError::Resolve(ResolveError::PackageNotFound(name)) if name == "Gone"));

        let ordinary = session.begin_load(&package, Some("Gone?peer".to_owned()), &mut t).unwrap_err();
        assert!(matches!(ordinary, LoadError::Resolve(ResolveError::Io { .. })));
        t.play.set(None);
        let startup = session.begin_load(&package, url, &mut t).unwrap_err();
        assert!(matches!(startup, LoadError::Resolve(ResolveError::Io { .. })));
    }).unwrap();
}

#[test]
fn a_save_whose_map_opens_in_the_other_game_is_refused_and_the_level_plays_on() {
    use bevy::ecs::system::RunSystemOnce;
    use p2_bevy_assets::library::{PARADISE_LOST_FOLDER, SYSTEM_FOLDER, game_folder_of};
    use p2_host::game_dir::{enter_game, game_folder, user_data};
    use p2_unreal::Value;

    const SHOWN: &str = "Town";
    const BASE_ONLY: (i32, &str) = (4, "Field");
    const IN_BOTH: (i32, &str) = (3, "Shared");
    const INI: &str = "[ConfigVer]\nConfigVer=5100\n[Core.System]\nPaths=..\\Maps\\*.fuk\n";
    if !crate::isolated::game_folder(module_path!(), "a_save_whose_map_opens_in_the_other_game_is_refused_and_the_level_plays_on") {
        return;
    }

    let install = format!("p2-shared-map-{}", std::process::id());
    let root = std::env::temp_dir().join(&install);
    let own = user_data().unwrap().join(&install);
    assert!(!root.exists() && !own.exists());
    let [base, expansion] = [root.clone(), root.join(PARADISE_LOST_FOLDER)].map(|game| game.join(SYSTEM_FOLDER));
    let [base_folder, other_folder] = [&base, &expansion].map(|system| game_folder_of(&user_data().unwrap(), &root, system));
    let level = level_that_keeps_its_travel_failure().bytes();
    let expansion_ini = format!("{INI}Paths=..\\..\\Maps\\*.fuk\n");
    for (system, ini, maps) in [(&base, INI, [SHOWN, BASE_ONLY.1, IN_BOTH.1].as_slice()), (&expansion, expansion_ini.as_str(), [IN_BOTH.1, p2_unreal::ENTRY_MAP].as_slice())] {
        let game = system.parent().unwrap();
        for dir in [system.clone(), game.join("Maps")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(system.join(p2_package::DEFAULT_INI), ini).unwrap();
        for map in maps {
            std::fs::write(game.join(map_package(map)), &level).unwrap();
        }
    }
    let slots = [(&base_folder, IN_BOTH), (&base_folder, BASE_ONLY), (&other_folder, IN_BOTH)].map(|(folder, (slot, map))| {
        let saves = folder.join("Save");
        std::fs::create_dir_all(&saves).unwrap();
        let file = saves.join(p2_unreal::save_file_name(slot));
        let mut save = crate::isolated::empty_save(map);
        if folder == &other_folder {
            save.options.push("Other".to_owned());
        }
        let save = save.encode().unwrap();
        std::fs::write(&file, &save).unwrap();
        (file, save)
    });

    assert_ne!(slots[0].1, slots[2].1);
    enter_game(&root, &base);
    let mut loader = Game::script_loader(&expansion, user_data(), None).unwrap();
    let map = loader.load(SHOWN).unwrap();
    let loader = Arc::new(loader);
    let mut vm = Vm::new(Arc::clone(&loader));
    vm.set_save_dir(crate::saves::save_dir().unwrap());
    let game_class = vm.find_class(SHOWN, "GameInfo").unwrap();
    assert!(vm.begin_play(map, game_class, "").unwrap().is_empty());
    assert!(vm.finish_load().is_empty());
    let player = vm.login("").unwrap().unwrap();
    let actors: Vec<ObjectId> = vm.actors().collect();
    let mut app = host();
    app.insert_resource(Session { map: Some(map_package(SHOWN)), map_system: Some(base.clone()), ..Session::new(root.clone()) });
    let world = app.world_mut();
    world.resource_mut::<Play>().set(Some(PlayWorld::new(vm, Arc::clone(&loader), Vec3::ZERO, Some(player))));
    let generation = world.resource::<Play>().generation();
    let load = |world: &mut bevy::ecs::world::World, slot: i32| {
        world.resource_mut::<Play>().world_mut().unwrap().ask_to_travel(&format!("?load={slot}"));
        world.run_system_once(request_travel).unwrap();
        world.run_system_once(begin_loads).unwrap();
    };

    load(world, IN_BOTH.0);
    let session = world.resource::<Session>();
    assert!(session.pending.is_none());
    assert_eq!((session.map(), session.map_system.as_ref()), (Some(map_package(SHOWN).as_str()), Some(&base)));
    assert!(world.resource::<Messages<MapFailed>>().is_empty());
    assert_eq!(game_folder().as_ref(), Some(&base_folder));
    assert!(!other_folder.join(SYSTEM_FOLDER).exists(), "the other game's settings must not be started");
    for (file, save) in &slots {
        assert_eq!(&std::fs::read(file).unwrap(), save, "{}", file.display());
    }
    let mut play = world.resource_mut::<Play>();
    assert_eq!(play.generation(), generation);
    let kept = play.world_mut().unwrap();
    assert!(Arc::ptr_eq(kept.loader(), &loader));
    let refused = LoadError::SaveMapInOtherGame { slot: IN_BOTH.0, package: Path::new(PARADISE_LOST_FOLDER).join(map_package(IN_BOTH.1)).display().to_string() };
    kept.with_vm(|vm| {
        assert!(std::ptr::eq(vm.loader(), &*loader));
        assert_eq!((vm.player(), vm.actors().collect::<Vec<_>>()), (Some(player.0), actors));
        assert_eq!(vm.store.get(player.0, TRAVEL_FAILURE), Some(Value::Str(refused.to_string().into())));
    })
    .unwrap();

    load(world, BASE_ONLY.0);
    let pending = world.resource_mut::<Session>().pending.take().expect("a save of the shown game's folder still loads");
    assert_eq!(pending.package, map_package(BASE_ONLY.1));
    assert_eq!(game_folder().as_ref(), Some(&base_folder));
    let Err(LoadFailed { error, left }) = pending.task.join().expect("the load thread finishes") else { panic!("the fixture map has no geometry to show") };
    assert!(left.is_none() && matches!(error, LoadError::NoLevel { .. }), "{error}");

    drop((app, loader));
    std::fs::remove_dir_all(own).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn without_an_area_the_canvas_is_left_alone() {
    let mut app = host();
    app.init_resource::<CanvasArea>().init_resource::<bevy_egui::EguiUserTextures>().add_systems(EguiPrimaryContextPass, hud::canvas::paint_map_canvas);
    let canvas = app.world().resource::<Play>().canvas();
    app.world_mut().run_schedule(EguiPrimaryContextPass);
    assert_eq!(app.world().resource::<Play>().canvas(), canvas);
}
