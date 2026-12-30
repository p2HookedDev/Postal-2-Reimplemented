use std::sync::Arc;

use p2_math::{Rotator, Vector};
use p2_package::{Loader, NAME_CLASS, NAME_CORE};
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType as Ty, Script, token::Token};

use crate::classes::{Actor, GameEngine, PlayerController};
use crate::states::{EVENT_NAMES, Event};
use crate::{ENTRY_MAP, Kind, ObjectId, Vm};

const ENGINE: &str = "Engine";
const ARENA: &str = "Arena";
const LEVEL: &str = "LevelInfo";
const GAME_INFO: &str = "GameInfo";
const VIEW: &str = "LevelLoadingView";
const DERIVED_VIEW: &str = "DerivedLoadingView";
const CONTROLLER: &str = "PlayerController";
const COMPANION: &str = "Companion";
const SPAWN: u16 = 278;
const POSES: [([f32; 3], [i32; 3]); 2] = [([1535.5, -1206.25, 1086.5], [512, -16384, 64]), ([-8.0, 16.0, 24.0], [0, 8192, 0])];

enum Begin {
    Companion,
    Fail,
}

fn engine(action: Begin) -> PackageBuilder {
    let mut p = PackageBuilder::new(ENGINE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let rotator = p.struct_type("Rotator");
    for axis in ["Pitch", "Yaw", "Roll"] {
        p.int_property(rotator, axis, 0);
    }
    let actor = p.class("Actor", None);
    p.property(actor, Actor::Location.declared().name, Ty::Struct(vector), 0);
    p.property(actor, Actor::Rotation.declared().name, Ty::Struct(rotator), 0);
    p.property(actor, Actor::Owner.declared().name, Ty::Object, 0);
    let spawn = p.native_function(actor, "Spawn", SPAWN);
    p.property(spawn, "SpawnClass", Ty::Object, CPF_PARM);
    p.property(spawn, "ReturnValue", Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    let [_, _, view, companion, controller] = [LEVEL, GAME_INFO, VIEW, COMPANION, CONTROLLER].map(|name| p.class(name, Some(actor)));
    p.class(DERIVED_VIEW, Some(view));
    p.property(controller, PlayerController::Player.declared().name, Ty::Object, 0);
    let begin = p.function(controller, EVENT_NAMES[Event::PostBeginPlay as usize], FUNC_EVENT);
    let script = match action {
        Begin::Companion => Script::new().native(SPAWN).token(Token::ObjectConst).object(companion).token(Token::EndFunctionParms),
        Begin::Fail => Script::new().token(Token::Assert).word(42).token(Token::False),
    };
    p.script(begin, script.return_void());
    let game_engine = p.class("GameEngine", None);
    p.property(game_engine, GameEngine::ProgressBarController.declared().name, Ty::Object, 0);
    p
}

fn map(name: &str, views: &[&str]) -> PackageBuilder {
    let mut p = PackageBuilder::new(name);
    let level = p.import(ENGINE, (NAME_CORE, NAME_CLASS), LEVEL);
    p.object(level, "MapLevel");
    for (index, (class, (location, rotation))) in views.iter().zip(POSES).enumerate() {
        let class = p.import(ENGINE, (NAME_CORE, NAME_CLASS), class);
        let view = p.object(class, &format!("View{index}"));
        p.default_value(view, Actor::Location.declared().name, DefaultValue::Vector(location));
        p.default_value(view, Actor::Rotation.declared().name, DefaultValue::Rotator(rotation));
    }
    p
}

fn entry_vm(tag: &str, views: &[&str], action: Begin) -> Vm<Arc<Loader>> {
    let [dir, ..] = [engine(action), map(ENTRY_MAP, views), map(ARENA, &[])].map(|package| package.write_to_temp(tag).unwrap());
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

fn play_after_entry(tag: &str, views: &[&str]) -> Vm<Arc<Loader>> {
    let mut vm = entry_vm(tag, views, Begin::Companion);
    assert!(vm.load_entry().unwrap().is_empty());
    assert_eq!(vm.actors().count(), 0);

    let arena = vm.loader.loaded_id(ARENA).unwrap();
    vm.load_level(arena).unwrap();
    let class = vm.find_class(ENGINE, CONTROLLER).unwrap();
    vm.spawn(class, None, [None, None]).unwrap().unwrap();
    assert!(vm.load_entry().unwrap().is_empty());
    vm
}

fn players_and_companions(vm: &Vm<Arc<Loader>>) -> Vec<&str> {
    vm.actors()
        .filter(|&actor| [CONTROLLER, COMPANION].iter().any(|class| vm.store.is_a(actor, class)))
        .map(|actor| vm.store.name(vm.store.object(actor).name))
        .collect()
}

fn progress_controller(vm: &Vm<Arc<Loader>>) -> Option<ObjectId> {
    let engine = vm.host.client.engine?;
    vm.store.read_or(engine, GameEngine::ProgressBarController, None)
}

fn numbered(suffix: u32) -> [String; 2] {
    [CONTROLLER, COMPANION].map(|class| format!("{class}{suffix}"))
}

#[test]
fn the_first_loading_view_gets_one_controller_and_the_next_level_takes_the_next_names() {
    for (tag, views) in [("entry-view", [VIEW, DERIVED_VIEW]), ("entry-derived-view", [DERIVED_VIEW, VIEW])] {
        let mut vm = play_after_entry(tag, &views);
        assert_eq!(players_and_companions(&vm), numbered(1), "{tag}");

        vm.swap_entry();
        assert_eq!(players_and_companions(&vm), numbered(0), "{tag}");
        let controller = vm.actors().find(|&actor| vm.store.is_a(actor, Kind::PlayerController)).unwrap();
        let (location, rotation) = POSES[0];
        assert_eq!(vm.store.vector(controller, Actor::Location), Vector::from(location), "{tag}");
        assert_eq!(vm.store.rotator_of(controller, Actor::Rotation), Rotator::from(rotation), "{tag}");
        for link in [Actor::Owner, PlayerController::Player] {
            assert_eq!(vm.store.read_or(controller, link, None), None, "{tag} {}", link.declared().name);
        }
        assert_eq!(progress_controller(&vm), Some(controller), "{tag}");
        assert_eq!(vm.player(), None, "{tag}");
    }
}

#[test]
fn an_entry_level_without_a_loading_view_leaves_the_first_names_to_the_next_level() {
    let mut vm = play_after_entry("entry-no-view", &[]);
    assert_eq!(players_and_companions(&vm), numbered(0));
    vm.swap_entry();
    assert!(players_and_companions(&vm).is_empty());
    assert_eq!(progress_controller(&vm), None);
    assert_eq!(vm.player(), None);
}

#[test]
fn the_loading_controller_belongs_to_startup_even_when_entry_is_the_selected_map() {
    let mut vm = entry_vm("entry-direct", &[VIEW], Begin::Companion);
    let entry = vm.loader.loaded_id(ENTRY_MAP).unwrap();
    let game = vm.find_class(ENGINE, GAME_INFO).unwrap();
    assert!(vm.begin_play(entry, game, "").unwrap().is_empty());
    assert_eq!(progress_controller(&vm), None);
    assert!(vm.finish_load().is_empty());
    let first = progress_controller(&vm).unwrap();
    assert!(vm.actors().any(|id| id == first));
    assert_eq!(players_and_companions(&vm), numbered(0));
    assert_eq!(vm.player(), None);

    let mut later = Vm::new(vm.loader.clone());
    later.host.client.viewport = Some(later.stub("Transient.Viewport", "Player"));
    assert!(later.load_entry().unwrap().is_empty());
    assert_eq!(progress_controller(&later), None);
    later.swap_entry();
    assert!(players_and_companions(&later).is_empty());
}

#[test]
fn a_controller_error_reports_the_script_failure_and_leaves_the_main_level_current() {
    let mut vm = entry_vm("entry-controller-error", &[VIEW], Begin::Fail);
    let arena = vm.loader.loaded_id(ARENA).unwrap();
    vm.load_level(arena).unwrap();
    let level = vm.level().unwrap();
    let errors = vm.load_entry().unwrap();
    assert!(matches!(errors.as_slice(), [(_, _, crate::Error::AssertFailed { line: 42, .. })]), "{errors:?}");
    assert_eq!(vm.level(), Some(level));
    assert!(vm.entry_level().is_some_and(|id| id != level));
    assert_eq!(progress_controller(&vm), None);
    assert!(players_and_companions(&vm).is_empty());
    assert!(vm.load_entry().unwrap().is_empty());
}

#[test]
fn an_older_save_keeps_its_actor_links_when_entry_now_owns_the_first_names() {
    use crate::{HostCommand, SaveGame, Value};

    let mut before = entry_vm("entry-save", &[VIEW], Begin::Companion);
    let arena = before.loader.loaded_id(ARENA).unwrap();
    before.load_level(arena).unwrap();
    let class = before.find_class(ENGINE, CONTROLLER).unwrap();
    let player = before.spawn(class, None, [None, None]).unwrap().unwrap();
    let companion = before.actors().find(|&id| before.store.is_a(id, COMPANION)).unwrap();
    assert!(before.store.set(companion, Actor::Owner, Value::Object(Some(player))));
    assert_eq!(players_and_companions(&before), numbered(0));
    assert!(before.save_game(0).unwrap());
    let Some(HostCommand::SaveGame { save, .. }) = before.host.commands.pop() else { panic!() };
    let decoded = SaveGame::decode(&save.encode().unwrap()).unwrap();

    let mut after = Vm::new(before.loader.clone());
    assert!(after.load_entry().unwrap().is_empty());
    let loading = progress_controller(&after).unwrap();
    after.restore(arena, &decoded).unwrap();
    assert!(after.finish_load().is_empty());
    assert_eq!(players_and_companions(&after), numbered(1));
    let player = after.actors().find(|&id| after.store.is_a(id, Kind::PlayerController)).unwrap();
    let companion = after.actors().find(|&id| after.store.is_a(id, COMPANION)).unwrap();
    assert_ne!(player, loading);
    assert_eq!(after.store.read_or(companion, Actor::Owner, None), Some(player));
    after.swap_entry();
    assert_eq!(players_and_companions(&after), numbered(0));
    assert_eq!(progress_controller(&after), Some(loading));
    assert!(after.actors().any(|id| id == loading));
}
