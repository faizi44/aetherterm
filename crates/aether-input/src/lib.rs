//! Turns keys, mouse events and focus changes into the bytes shells expect.

mod key;
mod mouse;

pub use aether_security::encode_paste;
pub use key::{Key, KeyAction, KeyInput, Mods, encode_key};
pub use mouse::{MouseAction, MouseButton, encode_mouse};

/// What the usual macOS editing keys send, as in other terminals there: move
/// and delete by word with Option, by line with Command. Programs that use the
/// Kitty protocol get the keys themselves instead.
pub fn mac_editing_key(
    input: &KeyInput<'_>,
    modes: &aether_core::InputModes,
) -> Option<&'static [u8]> {
    if modes.kitty_keys != 0 || input.action == KeyAction::Release {
        return None;
    }
    Some(match (input.mods, input.key) {
        (Mods::ALT, Key::Left) => b"\x1bb".as_slice(),
        (Mods::ALT, Key::Right) => b"\x1bf",
        (Mods::ALT, Key::Delete) => b"\x1bd",
        (Mods::SUPER, Key::Left) => b"\x01",
        (Mods::SUPER, Key::Right) => b"\x05",
        (Mods::SUPER, Key::Backspace) => b"\x15",
        (Mods::SUPER, Key::Delete) => b"\x0b",
        _ => return None,
    })
}

/// Focus report, if the program asked for them.
pub fn encode_focus(focused: bool, modes: &aether_core::InputModes) -> Option<&'static [u8]> {
    modes.focus_events.then_some(if focused { b"\x1b[I" } else { b"\x1b[O" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_editing_keys() {
        let press = |mods, key| KeyInput { key, text: None, mods, action: KeyAction::Press };
        let plain = aether_core::InputModes::default();
        assert_eq!(mac_editing_key(&press(Mods::ALT, Key::Left), &plain), Some(&b"\x1bb"[..]));
        assert_eq!(mac_editing_key(&press(Mods::SUPER, Key::Right), &plain), Some(&b"\x05"[..]));
        assert_eq!(mac_editing_key(&press(Mods::ALT | Mods::SHIFT, Key::Left), &plain), None);
        assert_eq!(mac_editing_key(&press(Mods::empty(), Key::Left), &plain), None);
        let kitty = aether_core::InputModes { kitty_keys: 1, ..plain };
        assert_eq!(mac_editing_key(&press(Mods::ALT, Key::Left), &kitty), None);
    }
}
