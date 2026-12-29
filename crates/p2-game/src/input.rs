use bevy::app::{App, Plugin, Update};
use bevy::ecs::prelude::{Local, MessageReader, Res, ResMut, Single};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::input::keyboard::{KeyCode, KeyboardInput};
use bevy::input::mouse::{AccumulatedMouseMotion, MouseButton, MouseButtonInput, MouseWheel};
use bevy::input::{ButtonInput, ButtonState};
use bevy::state::prelude::in_state;
use bevy::window::Window;
use p2_bevy_host::diagnostics::takes_key;
use p2_bevy_host::play::{PlayerInput, PlaySystems};

use crate::launcher::GameState;

pub(crate) struct PlayerInputPlugin;

impl Plugin for PlayerInputPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, read_player_input.in_set(PlaySystems::Input).run_if(in_state(GameState::Playing)));
    }
}

fn read_player_input(
    keys: Res<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    window: Single<&Window>,
    (mut keyboard, mut clicks, mut wheel): (MessageReader<KeyboardInput>, MessageReader<MouseButtonInput>, MessageReader<MouseWheel>),
    mut physical: Local<PhysicalKeys>,
    mut input: ResMut<PlayerInput>,
) {
    input.typed.clear();
    input.key_events.clear();
    input.playing = true;
    input.toggle_fullscreen = false;
    input.cursor = window.cursor_position().map(|position| position.to_array());
    if !window.focused {
        buttons.release_all();
        keyboard.clear();
        clicks.clear();
        wheel.clear();
        physical.down.clear();
        physical.fullscreen.clear();
        input.mouse = [0.0; 2];
        let PlayerInput { key_events, held, .. } = &mut *input;
        key_events.extend(held.drain(..).map(|name| (name, false)));
        return;
    }
    for key in keyboard.read() {
        if key.state == ButtonState::Pressed && let Some(text) = &key.text {
            input.typed.push_str(text);
        }
        physical.change(key.key_code, key.state, &mut input);
    }
    for click in clicks.read() {
        if let Some(name) = mouse_key(click.button) {
            input.key_events.push((name, click.state == ButtonState::Pressed));
        }
    }
    for notch in wheel.read().filter(|notch| notch.y != 0.0) {
        let name = if notch.y > 0.0 { "MouseWheelUp" } else { "MouseWheelDown" };
        input.key_events.extend([(name, true), (name, false)]);
    }
    input.held.clear();
    physical.fullscreen.retain(|&key| keys.pressed(key));
    physical.down.clear();
    for &key in keys.get_pressed() {
        let Some(name) = engine_key(key).filter(|_| !takes_key(key) && !physical.fullscreen.contains(&key)) else { continue };
        physical.down.push(key);
        if !input.held.contains(&name) {
            input.held.push(name);
        }
    }
    input.held.extend(buttons.get_pressed().filter_map(|&button| mouse_key(button)));
    input.mouse = [motion.delta.x, -motion.delta.y];
}

const ENTER: [KeyCode; 2] = [KeyCode::Enter, KeyCode::NumpadEnter];

#[derive(Default)]
struct PhysicalKeys {
    down: Vec<KeyCode>,
    fullscreen: Vec<KeyCode>,
}

impl PhysicalKeys {
    fn change(&mut self, key: KeyCode, state: ButtonState, input: &mut PlayerInput) {
        let Some(name) = engine_key(key).filter(|_| !takes_key(key)) else { return };
        let pressed = state == ButtonState::Pressed;
        if self.fullscreen.contains(&key) {
            if !pressed {
                self.fullscreen.retain(|&held| held != key);
            }
            return;
        }
        if pressed == self.down.contains(&key) {
            return;
        }
        if pressed && ENTER.contains(&key) && self.down.iter().any(|held| matches!(held, KeyCode::AltLeft | KeyCode::AltRight)) {
            self.fullscreen.push(key);
            input.toggle_fullscreen = true;
            return;
        }
        if !pressed {
            self.down.retain(|&held| held != key);
        }
        if !self.down.iter().any(|&held| engine_key(held) == Some(name)) {
            input.key_events.push((name, pressed));
        }
        if pressed {
            self.down.push(key);
        }
    }
}

fn mouse_key(button: MouseButton) -> Option<&'static str> {
    match button {
        MouseButton::Left => Some("LeftMouse"),
        MouseButton::Right => Some("RightMouse"),
        MouseButton::Middle => Some("MiddleMouse"),
        _ => None,
    }
}

fn engine_key(key: KeyCode) -> Option<&'static str> {
    Some(match key {
        KeyCode::KeyA => "A",
        KeyCode::KeyB => "B",
        KeyCode::KeyC => "C",
        KeyCode::KeyD => "D",
        KeyCode::KeyE => "E",
        KeyCode::KeyF => "F",
        KeyCode::KeyG => "G",
        KeyCode::KeyH => "H",
        KeyCode::KeyI => "I",
        KeyCode::KeyJ => "J",
        KeyCode::KeyK => "K",
        KeyCode::KeyL => "L",
        KeyCode::KeyM => "M",
        KeyCode::KeyN => "N",
        KeyCode::KeyO => "O",
        KeyCode::KeyP => "P",
        KeyCode::KeyQ => "Q",
        KeyCode::KeyR => "R",
        KeyCode::KeyS => "S",
        KeyCode::KeyT => "T",
        KeyCode::KeyU => "U",
        KeyCode::KeyV => "V",
        KeyCode::KeyW => "W",
        KeyCode::KeyX => "X",
        KeyCode::KeyY => "Y",
        KeyCode::KeyZ => "Z",
        KeyCode::Digit0 => "0",
        KeyCode::Digit1 => "1",
        KeyCode::Digit2 => "2",
        KeyCode::Digit3 => "3",
        KeyCode::Digit4 => "4",
        KeyCode::Digit5 => "5",
        KeyCode::Digit6 => "6",
        KeyCode::Digit7 => "7",
        KeyCode::Digit8 => "8",
        KeyCode::Digit9 => "9",
        KeyCode::F1 => "F1",
        KeyCode::F2 => "F2",
        KeyCode::F3 => "F3",
        KeyCode::F4 => "F4",
        KeyCode::F5 => "F5",
        KeyCode::F6 => "F6",
        KeyCode::F7 => "F7",
        KeyCode::F8 => "F8",
        KeyCode::F9 => "F9",
        KeyCode::F10 => "F10",
        KeyCode::F11 => "F11",
        KeyCode::F12 => "F12",
        KeyCode::Numpad0 => "NumPad0",
        KeyCode::Numpad1 => "NumPad1",
        KeyCode::Numpad2 => "NumPad2",
        KeyCode::Numpad3 => "NumPad3",
        KeyCode::Numpad4 => "NumPad4",
        KeyCode::Numpad5 => "NumPad5",
        KeyCode::Numpad6 => "NumPad6",
        KeyCode::Numpad7 => "NumPad7",
        KeyCode::Numpad8 => "NumPad8",
        KeyCode::Numpad9 => "NumPad9",
        KeyCode::Space => "Space",
        KeyCode::ShiftLeft | KeyCode::ShiftRight => "Shift",
        KeyCode::ControlLeft | KeyCode::ControlRight => "Ctrl",
        KeyCode::AltLeft | KeyCode::AltRight => "Alt",
        KeyCode::Tab => "Tab",
        KeyCode::Enter | KeyCode::NumpadEnter => "Enter",
        KeyCode::Escape => "Escape",
        KeyCode::Backspace => "Backspace",
        KeyCode::ArrowUp => "Up",
        KeyCode::ArrowDown => "Down",
        KeyCode::ArrowLeft => "Left",
        KeyCode::ArrowRight => "Right",
        KeyCode::PageUp => "PageUp",
        KeyCode::PageDown => "PageDown",
        KeyCode::Home => "Home",
        KeyCode::End => "End",
        KeyCode::Insert => "Insert",
        KeyCode::Delete => "Delete",
        KeyCode::Pause => "Pause",
        KeyCode::CapsLock => "CapsLock",
        KeyCode::NumLock => "NumLock",
        KeyCode::ScrollLock => "ScrollLock",
        KeyCode::PrintScreen => "PrintScrn",
        KeyCode::NumpadMultiply => "GreyStar",
        KeyCode::NumpadAdd => "GreyPlus",
        KeyCode::NumpadSubtract => "GreyMinus",
        KeyCode::NumpadDivide => "GreySlash",
        KeyCode::NumpadDecimal => "NumPadPeriod",
        KeyCode::Semicolon => "Semicolon",
        KeyCode::Equal => "Equals",
        KeyCode::Comma => "Comma",
        KeyCode::Minus => "Minus",
        KeyCode::Period => "Period",
        KeyCode::Slash => "Slash",
        KeyCode::Backquote => "Tilde",
        KeyCode::BracketLeft => "LeftBracket",
        KeyCode::Backslash => "Backslash",
        KeyCode::BracketRight => "RightBracket",
        KeyCode::Quote => "SingleQuote",
        _ => return None,
    })
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-game/input.rs"]
mod tests;
