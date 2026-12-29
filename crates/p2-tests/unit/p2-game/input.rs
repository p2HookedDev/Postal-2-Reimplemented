use super::*;
use bevy::ecs::entity::Entity;
use bevy::input::keyboard::Key;
use ButtonState::{Pressed, Released};

fn input_app() -> (App, Entity) {
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseMotion>()
        .init_resource::<PlayerInput>()
        .add_message::<KeyboardInput>()
        .add_message::<MouseButtonInput>()
        .add_message::<MouseWheel>()
        .add_systems(Update, read_player_input);
    let window = app.world_mut().spawn(Window { focused: true, ..Default::default() }).id();
    (app, window)
}

fn keys<'a>(app: &'a mut App, window: Entity, events: &[(KeyCode, ButtonState)]) -> &'a PlayerInput {
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
    for &(key_code, state) in events {
        let mut held = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        let repeat = held.pressed(key_code) && state == Pressed;
        match state {
            Pressed => held.press(key_code),
            Released => held.release(key_code),
        }
        let text = (key_code == KeyCode::KeyA && state == Pressed).then(|| "a".into());
        app.world_mut().write_message(KeyboardInput { key_code, logical_key: Key::Character("a".into()), state, text, repeat, window });
    }
    app.update();
    app.world().resource::<PlayerInput>()
}

#[test]
fn a_release_and_second_press_in_one_frame_keep_both_edges() {
    let (mut app, window) = input_app();
    let a = KeyCode::KeyA;
    let input = keys(&mut app, window, &[(a, Pressed), (a, Released), (a, Pressed)]);
    assert_eq!(input.key_events, [("A", true), ("A", false), ("A", true)]);
    assert_eq!(input.held, ["A"]);
    assert_eq!(input.typed, "aa");
    let repeat = keys(&mut app, window, &[(a, Pressed)]);
    assert!(repeat.key_events.is_empty());
    assert_eq!(repeat.typed, "a");
    assert_eq!(keys(&mut app, window, &[(a, Released)]).key_events, [("A", false)]);
}

#[test]
fn overlapping_modifiers_share_a_binding_but_separate_taps_do_not() {
    let (mut app, window) = input_app();
    let (left, right) = (KeyCode::ShiftLeft, KeyCode::ShiftRight);
    let input = keys(&mut app, window, &[(left, Pressed), (right, Pressed)]);
    assert_eq!(input.key_events, [("Shift", true)]);
    assert_eq!(input.held, ["Shift"]);
    assert!(keys(&mut app, window, &[(left, Released)]).key_events.is_empty());
    let input = keys(&mut app, window, &[(right, Released), (left, Pressed)]);
    assert_eq!(input.key_events, [("Shift", false), ("Shift", true)]);
}

#[test]
fn losing_focus_drops_text_keys_buttons_and_mouse_motion() {
    let (mut app, window) = input_app();
    app.world_mut().get_mut::<Window>(window).unwrap().focused = false;
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
    app.world_mut().resource_mut::<AccumulatedMouseMotion>().delta.x = 5.0;
    let input = keys(&mut app, window, &[(KeyCode::KeyA, Pressed)]);
    assert!(input.key_events.is_empty() && input.held.is_empty() && input.typed.is_empty());
    assert_eq!(input.mouse, [0.0; 2]);
}

#[test]
fn fullscreen_enter_is_not_replayed_as_a_held_game_key() {
    let (mut app, window) = input_app();
    let input = keys(&mut app, window, &[(KeyCode::AltLeft, Pressed), (KeyCode::Enter, Pressed)]);
    assert!(input.toggle_fullscreen);
    assert!(!input.held.contains(&"Enter"));
    assert!(!input.key_events.iter().any(|&(key, _)| key == "Enter"));
    let input = keys(&mut app, window, &[(KeyCode::AltLeft, Released)]);
    assert!(!input.toggle_fullscreen);
    assert!(input.held.is_empty());
    assert_eq!(input.key_events, [("Alt", false)]);
    assert!(keys(&mut app, window, &[(KeyCode::Enter, Released)]).key_events.is_empty());
    assert_eq!(keys(&mut app, window, &[(KeyCode::Enter, Pressed)]).key_events, [("Enter", true)]);
}

#[test]
fn losing_focus_releases_each_active_binding_once() {
    let (mut app, window) = input_app();
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
    let input = keys(&mut app, window, &[(KeyCode::KeyA, Pressed)]);
    assert_eq!(input.held, ["A", "LeftMouse"]);
    app.world_mut().get_mut::<Window>(window).unwrap().focused = false;
    let input = keys(&mut app, window, &[]);
    assert_eq!(input.key_events, [("A", false), ("LeftMouse", false)]);
    assert!(input.held.is_empty());
    app.world_mut().get_mut::<Window>(window).unwrap().focused = true;
    let input = keys(&mut app, window, &[(KeyCode::KeyA, Released)]);
    assert!(input.key_events.is_empty() && input.held.is_empty());
}

#[test]
fn quick_fire_and_wheel_edges_keep_their_order_for_one_frame() {
    use bevy::input::{mouse::MouseScrollUnit, touch::TouchPhase};
    let (mut app, window) = input_app();
    for state in [Pressed, Released, Pressed, Released] {
        app.world_mut().write_message(MouseButtonInput { button: MouseButton::Left, state, window });
    }
    for y in [1.0, -1.0] {
        app.world_mut().write_message(MouseWheel { unit: MouseScrollUnit::Line, x: 0.0, y, window, phase: TouchPhase::Moved });
    }
    let input = keys(&mut app, window, &[]);
    assert_eq!(input.key_events, [
        ("LeftMouse", true), ("LeftMouse", false), ("LeftMouse", true), ("LeftMouse", false),
        ("MouseWheelUp", true), ("MouseWheelUp", false), ("MouseWheelDown", true), ("MouseWheelDown", false),
    ]);
    assert!(input.held.is_empty());
    assert!(keys(&mut app, window, &[]).key_events.is_empty());
}
