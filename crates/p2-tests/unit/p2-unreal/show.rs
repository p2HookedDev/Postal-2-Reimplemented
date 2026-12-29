use p2_package::Loader;

use crate::{Value, Vm, classes};

#[test]
fn words_end_at_the_first_character_that_is_not_a_letter_or_digit() {
    assert_eq!(super::first_word("  Actors now"), "Actors");
    assert_eq!(super::first_word("fps;"), "fps");
    assert_eq!(super::first_word(""), "");
}

#[test]
fn a_cleared_bit_hides_its_things_and_no_viewer_hides_nothing() {
    assert!(super::show_bit_on(None, super::SHOW_SKY));
    assert!(super::show_bit_on(Some(super::PLAYER_SHOW_FLAGS), super::SHOW_FOG));
    assert!(!super::show_bit_on(Some(super::PLAYER_SHOW_FLAGS & !super::SHOW_CORONAS), super::SHOW_CORONAS));
    assert!(super::show_bit_on(Some(super::PLAYER_SHOW_FLAGS & !super::SHOW_CORONAS), super::SHOW_PARTICLES));
}

#[test]
fn the_frame_rate_is_red_under_30_yellow_under_60_else_green() {
    assert_eq!(super::frame_rate_text(1.0 / 16.0), ("16 FPS".to_owned(), [255, 0, 0, 255]));
    assert_eq!(super::frame_rate_text(1.0 / 32.0), ("32 FPS".to_owned(), [255, 255, 0, 255]));
    assert_eq!(super::frame_rate_text(1.0 / 128.0), ("128 FPS".to_owned(), [0, 255, 0, 255]));
    assert_eq!(super::frame_rate_text(0.0), ("0 FPS".to_owned(), [255, 0, 0, 255]));
}

fn fixture(name: &str) -> Vm<std::sync::Arc<Loader>> {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Engine");
    let engine = package.class("GameEngine", None);
    for field in ["bShowFrameRate", "bShowRenderStats", "bShowHardwareStats", "bShowGameStats", "bShowAnimStats", "bShowNetStats", "bShowHistograph", "bShowXboxMemStats", "bShowMatineeStats", "bShowAudioStats"] {
        package.property(engine, field, PropertyType::Int, 0);
    }
    let actor = package.class("Actor", None);
    package.property(actor, "Level", PropertyType::Object, 0);
    let controller = package.class("PlayerController", Some(actor));
    package.property(controller, "ShowFlags", PropertyType::Int, 0);
    let level = package.class("LevelInfo", None);
    package.property(level, "NetMode", PropertyType::Byte, 0);
    let dir = package.write_to_temp(name).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(std::sync::Arc::new(loader))
}

fn command<L: crate::LoaderRef>(vm: &mut Vm<L>, text: &str) {
    vm.call_native("ConsoleCommand", None, &mut [Value::Str(text.into())]).unwrap();
}

#[test]
fn stat_words_toggle_set_and_clear_the_engine_flags() {
    let mut vm = fixture("stat-words");
    let flag = |vm: &Vm<std::sync::Arc<Loader>>, field: crate::native::Field<i32>| vm.host.client.engine.map(|engine| vm.store.read_or(engine, field, 0));
    assert_eq!(vm.frame_rate_readout(0.5), None);
    command(&mut vm, "STAT FPS");
    assert_eq!(flag(&vm, classes::Engine::bShowFrameRate), Some(1));
    assert_eq!(vm.frame_rate_readout(0.5), Some(("2 FPS".to_owned(), [255, 0, 0, 255])));
    command(&mut vm, "stat net");
    assert_eq!(flag(&vm, classes::Engine::bShowAnimStats), Some(1));
    command(&mut vm, "STAT ALL");
    assert_eq!(flag(&vm, classes::Engine::bShowNetStats), Some(1));
    assert_eq!(flag(&vm, classes::Engine::bShowHistograph), Some(0));
    command(&mut vm, "STAT HISTOGRAPH");
    command(&mut vm, "STAT XBOXMEM");
    command(&mut vm, "STAT RESET");
    assert_eq!(flag(&vm, classes::Engine::bShowHistograph), Some(0));
    assert_eq!(flag(&vm, classes::Engine::bShowXboxMemStats), Some(1));
    assert_eq!(flag(&vm, classes::Engine::bShowFrameRate), Some(1));
    command(&mut vm, "STAT NONE");
    assert_eq!(flag(&vm, classes::Engine::bShowFrameRate), Some(0));
    assert!(!vm.stat_command(" nosuch").unwrap());
}

#[test]
fn show_words_flip_the_viewers_bits_in_a_standalone_game_only() {
    let mut vm = fixture("show-words");
    let class = vm.find_class("Engine", "PlayerController").unwrap();
    let viewer = vm.new_object(class, None);
    let level_class = vm.find_class("Engine", "LevelInfo").unwrap();
    let level = vm.new_object(level_class, None);
    vm.store.set(viewer, classes::Actor::Level, Value::Object(Some(level)));
    vm.set_player(viewer).unwrap();
    let flags = |vm: &Vm<std::sync::Arc<Loader>>| vm.store.read_or(viewer, classes::PlayerController::ShowFlags, 0i32).cast_unsigned();
    command(&mut vm, "SHOW Coronas");
    assert_eq!(flags(&vm), 0x0020_0000);
    command(&mut vm, "SHOWACTORS");
    assert!(vm.shows(viewer, super::SHOW_ACTORS));
    command(&mut vm, "show antiportals");
    assert_eq!(flags(&vm), 0x8020_0008);
    command(&mut vm, "HIDEACTORS");
    command(&mut vm, "SHOW CORONAS");
    assert_eq!(flags(&vm), 0x8000_0000);
    vm.store.set(level, classes::LevelInfo::NetMode, Value::Byte(3));
    command(&mut vm, "SHOW SKY");
    assert_eq!(flags(&vm), 0x8000_0000);
}
