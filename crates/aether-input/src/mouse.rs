use crate::Mods;
use aether_core::InputModes;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Move,
}

/// Encodes a mouse event, or `None` if the program did not ask for it.
/// `button` is the held button for moves. `col` and `row` count from zero.
pub fn encode_mouse(
    button: Option<MouseButton>,
    action: MouseAction,
    mods: Mods,
    col: usize,
    row: usize,
    modes: &InputModes,
) -> Option<Vec<u8>> {
    let wanted = match (modes.mouse, action) {
        (9, MouseAction::Press) => true,
        (1000, MouseAction::Press | MouseAction::Release) => true,
        (1002, MouseAction::Move) => button.is_some(),
        (1002 | 1003, _) => true,
        _ => false,
    };
    if !wanted {
        return None;
    }
    let mut code = match button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        Some(MouseButton::WheelUp) => 64,
        Some(MouseButton::WheelDown) => 65,
        None => 3,
    };
    if action == MouseAction::Move {
        code += 32;
    }
    if modes.mouse != 9 {
        for (flag, bit) in [(Mods::SHIFT, 4), (Mods::ALT, 8), (Mods::CTRL, 16)] {
            if mods.contains(flag) {
                code += bit;
            }
        }
    }
    if modes.mouse_sgr {
        let last = if action == MouseAction::Release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{};{}{last}", col + 1, row + 1).into_bytes());
    }
    // The old form has one byte per coordinate and cannot name a released button.
    if action == MouseAction::Release {
        code |= 3;
    }
    let coord = |v: usize| u8::try_from(v + 33).ok();
    Some(vec![0x1b, b'[', b'M', 32 + code, coord(col)?, coord(row)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes() {
        let m = |mouse, mouse_sgr| InputModes { mouse, mouse_sgr, ..Default::default() };
        let left = Some(MouseButton::Left);
        let e = |b, a, modes| encode_mouse(b, a, Mods::CTRL, 4, 2, &modes);
        assert_eq!(e(left, MouseAction::Press, m(1000, true)).unwrap(), b"\x1b[<16;5;3M");
        assert_eq!(e(left, MouseAction::Release, m(1000, true)).unwrap(), b"\x1b[<16;5;3m");
        assert_eq!(e(left, MouseAction::Move, m(1000, true)), None);
        assert_eq!(e(left, MouseAction::Move, m(1002, true)).unwrap(), b"\x1b[<48;5;3M");
        assert_eq!(e(None, MouseAction::Move, m(1002, true)), None);
        assert_eq!(e(left, MouseAction::Press, m(9, false)).unwrap(), b"\x1b[M %#");
        assert_eq!(e(left, MouseAction::Press, m(0, true)), None);
        assert_eq!(
            encode_mouse(left, MouseAction::Press, Mods::empty(), 300, 0, &m(1000, false)),
            None
        );
    }
}
