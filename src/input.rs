//! Functions and types relating to handling the player's input.
//!
//! # Gamepads
//!
//! When accessing gamepad state, you specify which gamepad you're interested in via a 'gamepad ID'.
//! The first gamepad connected to the system has ID 0, the second has ID 1, and so on.
//!
//! If a controller is disconnected, the next controller to be connected will take its ID - otherwise,
//! a new one will be allocated. This means that if you unplug a controller and then plug it back in,
//! it should retain its existing ID. This behaviour might be made smarter in future versions.
//!
//! # Examples
//!
//! The [`keyboard`](https://github.com/17cupsofcoffee/tetra/blob/main/examples/keyboard.rs)
//! example demonstrates how to handle keyboard input.
//!
//! The [`mouse`](https://github.com/17cupsofcoffee/tetra/blob/main/examples/mouse.rs)
//! example demonstrates how to handle mouse input.
//!
//! The [`gamepad`](https://github.com/17cupsofcoffee/tetra/blob/main/examples/gamepad.rs)
//! example demonstrates how to handle gamepad input.
//!
//! The [`text_input`](https://github.com/17cupsofcoffee/tetra/blob/main/examples/text_input.rs)
//! example demonstrates how to handle text entry.

mod gamepad;
mod keyboard;
mod mouse;

use hashbrown::HashSet;

use crate::math::Vec2;
use crate::{Context, Result};

pub use gamepad::*;
pub use keyboard::*;
pub use mouse::*;

pub(crate) struct InputContext {
    keys_down: HashSet<Key>,
    keys_pressed: HashSet<Key>,
    keys_released: HashSet<Key>,

    key_modifier_state: KeyModifierState,

    mouse_buttons_down: HashSet<MouseButton>,
    mouse_buttons_pressed: HashSet<MouseButton>,
    mouse_buttons_released: HashSet<MouseButton>,
    mouse_position: Vec2<f32>,
    mouse_wheel_movement: Vec2<f32>,

    current_text_input: Option<String>,

    pads: Vec<Option<GamepadState>>,
}

impl InputContext {
    pub(crate) fn new() -> InputContext {
        InputContext {
            keys_down: HashSet::new(),
            keys_pressed: HashSet::new(),
            keys_released: HashSet::new(),

            key_modifier_state: KeyModifierState::default(),

            mouse_buttons_down: HashSet::new(),
            mouse_buttons_pressed: HashSet::new(),
            mouse_buttons_released: HashSet::new(),
            mouse_position: Vec2::zero(),
            mouse_wheel_movement: Vec2::zero(),

            current_text_input: None,

            pads: Vec::new(),
        }
    }

    /// Clears input state left behind by the session before a focus change.
    ///
    /// Held keys and buttons are cleared so that a release event from the old
    /// session cannot create a new released/click edge after focus returns.
    /// Cached axes are removed; readers treat a missing axis as neutral zero.
    ///
    /// Gamepad slots are retained so ordinary disconnect/reconnect handling
    /// keeps its existing IDs and platform mappings.
    pub(crate) fn reset_focus_session(&mut self) {
        self.keys_down.clear();
        self.keys_pressed.clear();
        self.keys_released.clear();
        self.key_modifier_state = KeyModifierState::default();

        self.mouse_buttons_down.clear();
        self.mouse_buttons_pressed.clear();
        self.mouse_buttons_released.clear();
        self.mouse_wheel_movement = Vec2::zero();

        self.current_text_input = None;

        for pad in self.pads.iter_mut().flatten() {
            pad.reset_focus_session();
        }
    }

    pub(crate) fn set_mouse_button_down(&mut self, button: MouseButton) -> bool {
        let was_up = self.mouse_buttons_down.insert(button);

        if was_up {
            self.mouse_buttons_pressed.insert(button);
        }

        was_up
    }

    pub(crate) fn set_mouse_button_up(&mut self, button: MouseButton) -> bool {
        let was_down = self.mouse_buttons_down.remove(&button);

        if was_down {
            self.mouse_buttons_released.insert(button);
        }

        was_down
    }

    pub(crate) fn set_key_down(&mut self, key: Key, key_repeat_enabled: bool) -> bool {
        let was_up = self.keys_down.insert(key);

        if was_up || key_repeat_enabled {
            self.keys_pressed.insert(key);
        }

        was_up
    }

    pub(crate) fn set_key_up(&mut self, key: Key) -> bool {
        let was_down = self.keys_down.remove(&key);

        if was_down {
            self.keys_released.insert(key);
        }

        was_down
    }

    pub(crate) fn set_key_modifier_state(&mut self, state: KeyModifierState) {
        self.key_modifier_state = state;
    }

    pub(crate) fn add_gamepad(&mut self, platform_id: u32) -> usize {
        for (id, slot) in self.pads.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(GamepadState::new(platform_id));
                return id;
            }
        }

        let id = self.pads.len();
        self.pads.push(Some(GamepadState::new(platform_id)));
        id
    }

    pub(crate) fn remove_gamepad(&mut self, gamepad_id: usize) {
        self.pads[gamepad_id] = None;
    }
}

pub(crate) fn clear(ctx: &mut Context) {
    ctx.input.keys_pressed.clear();
    ctx.input.keys_released.clear();
    ctx.input.mouse_buttons_pressed.clear();
    ctx.input.mouse_buttons_released.clear();
    ctx.input.mouse_wheel_movement = Vec2::zero();

    ctx.input.current_text_input = None;

    for pad in ctx.input.pads.iter_mut().flatten() {
        pad.buttons_pressed.clear();
        pad.buttons_released.clear();
    }
}

/// Returns the text that the user entered since the last update.
/// This will match the user's keyboard and OS settings.
pub fn get_text_input(ctx: &Context) -> Option<&str> {
    ctx.input.current_text_input.as_deref()
}

/// Gets the text currently stored in the system's clipboard.
///
/// # Errors
///
/// * [`TetraError::PlatformError`](crate::TetraError::PlatformError) will be
///   returned if the text could not be retrieved from the clipboard.
pub fn get_clipboard_text(ctx: &Context) -> Result<String> {
    ctx.window.get_clipboard_text()
}

/// Sets the contents of the system's clipboard.
///
/// # Errors
///
/// * [`TetraError::PlatformError`](crate::TetraError::PlatformError) will be
///   returned if the clipboard could not be modified.
pub fn set_clipboard_text(ctx: &Context, text: &str) -> Result {
    ctx.window.set_clipboard_text(text)
}

pub(crate) fn push_text_input(ctx: &mut Context, text: &str) {
    match &mut ctx.input.current_text_input {
        Some(existing) => existing.push_str(text),
        x @ None => *x = Some(text.to_string()),
    }
}

#[cfg(test)]
mod focus_session_tests {
    use super::*;

    fn old_session() -> InputContext {
        let mut input = InputContext::new();

        input.keys_down.insert(Key::W);
        input.keys_pressed.insert(Key::W);
        input.keys_released.insert(Key::W);
        input.key_modifier_state.ctrl = true;
        input.key_modifier_state.alt = true;
        input.key_modifier_state.shift = true;

        input.mouse_buttons_down.insert(MouseButton::Left);
        input.mouse_buttons_pressed.insert(MouseButton::Left);
        input.mouse_buttons_released.insert(MouseButton::Left);
        input.mouse_wheel_movement = Vec2::new(1.0, -2.0);
        input.current_text_input = Some("old text".to_owned());

        let mut pad = GamepadState::new(7);
        pad.set_axis_position(GamepadAxis::LeftStickX, 0.8);
        pad.set_axis_position(GamepadAxis::LeftStickY, -0.4);
        pad.set_button_down(GamepadButton::Right);
        pad.buttons_pressed.insert(GamepadButton::A);
        pad.buttons_released.insert(GamepadButton::B);
        input.pads.push(Some(pad));

        input
    }

    #[test]
    fn focus_reset_clears_all_state_from_old_session() {
        let mut input = old_session();

        input.reset_focus_session();

        assert!(input.keys_down.is_empty());
        assert!(input.keys_pressed.is_empty());
        assert!(input.keys_released.is_empty());
        assert!(!input.key_modifier_state.ctrl);
        assert!(!input.key_modifier_state.alt);
        assert!(!input.key_modifier_state.shift);

        assert!(input.mouse_buttons_down.is_empty());
        assert!(input.mouse_buttons_pressed.is_empty());
        assert!(input.mouse_buttons_released.is_empty());
        assert_eq!(input.mouse_wheel_movement, Vec2::zero());
        assert_eq!(input.current_text_input, None);

        let pad = input.pads[0].as_ref().unwrap();
        assert!(pad.buttons_down.is_empty());
        assert!(pad.buttons_pressed.is_empty());
        assert!(pad.buttons_released.is_empty());
        assert!(pad.current_axis_state.is_empty());
        assert_eq!(pad.platform_id, 7);
    }

    #[test]
    fn new_session_records_keys_axes_and_clicks() {
        let mut input = InputContext::new();
        input.reset_focus_session();

        assert!(input.set_key_down(Key::D, false));
        assert!(input.keys_down.contains(&Key::D));
        assert!(input.keys_pressed.contains(&Key::D));
        assert!(!input.set_key_down(Key::D, false));

        assert!(input.set_key_up(Key::D));
        assert!(!input.keys_down.contains(&Key::D));
        assert!(input.keys_released.contains(&Key::D));

        assert!(input.set_mouse_button_down(MouseButton::Left));
        assert!(input.mouse_buttons_down.contains(&MouseButton::Left));
        assert!(input.mouse_buttons_pressed.contains(&MouseButton::Left));
        assert!(!input.set_mouse_button_down(MouseButton::Left));

        assert!(input.set_mouse_button_up(MouseButton::Left));
        assert!(!input.mouse_buttons_down.contains(&MouseButton::Left));
        assert!(input.mouse_buttons_released.contains(&MouseButton::Left));

        let gamepad_id = input.add_gamepad(0x1234);
        assert_eq!(gamepad_id, 0);

        let pad = input.pads[gamepad_id].as_mut().unwrap();
        pad.set_axis_position(GamepadAxis::LeftStickX, 0.75);
        pad.set_axis_position(GamepadAxis::LeftStickY, -0.25);
        pad.set_button_down(GamepadButton::Up);

        assert_eq!(pad.current_axis_state[&GamepadAxis::LeftStickX], 0.75);
        assert_eq!(pad.current_axis_state[&GamepadAxis::LeftStickY], -0.25);
        assert!(pad.buttons_down.contains(&GamepadButton::Up));
        assert!(pad.buttons_pressed.contains(&GamepadButton::Up));
    }

    #[test]
    fn stale_mouse_release_after_focus_reset_does_not_trigger_click_edge() {
        let mut input = old_session();
        input.reset_focus_session();

        // The physical release belongs to the cleared old button session.
        assert!(!input.set_mouse_button_up(MouseButton::Left));
        assert!(input.mouse_buttons_released.is_empty());

        // A click in the new session still produces its normal press/release edges.
        assert!(input.set_mouse_button_down(MouseButton::Right));
        assert!(input.mouse_buttons_pressed.contains(&MouseButton::Right));
        assert!(input.set_mouse_button_up(MouseButton::Right));
        assert!(input.mouse_buttons_released.contains(&MouseButton::Right));
        assert!(!input.mouse_buttons_released.contains(&MouseButton::Left));
    }

    #[test]
    fn focus_reset_preserves_gamepad_slots_for_normal_reconnect() {
        let mut input = InputContext::new();
        let first_id = input.add_gamepad(7);
        assert_eq!(first_id, 0);

        input.pads[0]
            .as_mut()
            .unwrap()
            .set_axis_position(GamepadAxis::LeftStickX, 1.0);
        input.reset_focus_session();

        assert_eq!(input.pads.len(), 1);
        let pad = input.pads[0].as_ref().unwrap();
        assert_eq!(pad.platform_id, 7);
        assert!(pad.current_axis_state.is_empty());

        input.remove_gamepad(first_id);
        assert!(input.pads[first_id].is_none());

        let reconnected_id = input.add_gamepad(7);
        assert_eq!(reconnected_id, first_id);
        assert_eq!(input.pads.len(), 1);
        assert_eq!(input.pads[first_id].as_ref().unwrap().platform_id, 7);
    }
}
