use aether_core::InputModes;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// The character on the key without Shift, lower case.
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
}

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Mods: u8 {
        const SHIFT = 1;
        const ALT = 2;
        const CTRL = 4;
        const SUPER = 8;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyAction {
    #[default]
    Press,
    Repeat,
    Release,
}

#[derive(Clone, Copy, Debug)]
pub struct KeyInput<'a> {
    pub key: Key,
    /// What the key types with the current modifiers, if anything.
    pub text: Option<&'a str>,
    pub mods: Mods,
    pub action: KeyAction,
}

const DISAMBIGUATE: u8 = 1;
const EVENT_TYPES: u8 = 2;
const ALL_KEYS: u8 = 8;

/// Encodes a key for the shell, or returns `None` if it sends nothing.
pub fn encode_key(input: &KeyInput<'_>, modes: &InputModes) -> Option<Vec<u8>> {
    let kitty = modes.kitty_keys;
    if input.action == KeyAction::Release && kitty & EVENT_TYPES == 0 {
        return None;
    }
    if kitty & (DISAMBIGUATE | ALL_KEYS) != 0 {
        return encode_kitty(input, modes);
    }
    if input.mods.contains(Mods::SUPER) {
        return None;
    }
    encode_legacy(input, modes)
}

fn control_byte(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' => c as u8 - b'a' + 1,
        ' ' | '2' | '@' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '/' | '-' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

fn encode_legacy(input: &KeyInput<'_>, modes: &InputModes) -> Option<Vec<u8>> {
    let mods = input.mods;
    let mut out = Vec::new();
    if mods.contains(Mods::ALT) && !is_functional(input.key) {
        out.push(0x1b);
    }
    match input.key {
        Key::Char(c) => match control_byte(c).filter(|_| mods.contains(Mods::CTRL)) {
            Some(b) => out.push(b),
            None => out.extend(input.text.filter(|t| !t.is_empty())?.as_bytes()),
        },
        Key::Enter => out.push(b'\r'),
        Key::Tab if mods.contains(Mods::SHIFT) => out.extend(b"\x1b[Z"),
        Key::Tab => out.push(b'\t'),
        Key::Backspace => out.push(if mods.contains(Mods::CTRL) { 0x08 } else { 0x7f }),
        Key::Escape => out.push(0x1b),
        key => return functional(key, mods, None, modes.app_cursor),
    }
    Some(out)
}

fn is_functional(key: Key) -> bool {
    !matches!(key, Key::Char(_) | Key::Enter | Key::Tab | Key::Backspace | Key::Escape)
}

/// Arrow, navigation and function keys, shared by both encodings.
fn functional(key: Key, mods: Mods, event: Option<u8>, app_cursor: bool) -> Option<Vec<u8>> {
    let (number, last) = match key {
        Key::Up => (1, 'A'),
        Key::Down => (1, 'B'),
        Key::Right => (1, 'C'),
        Key::Left => (1, 'D'),
        Key::End => (1, 'F'),
        Key::Home => (1, 'H'),
        Key::F(1) => (1, 'P'),
        Key::F(2) => (1, 'Q'),
        Key::F(3) => {
            (if event.is_some() { 13 } else { 1 }, if event.is_some() { '~' } else { 'R' })
        }
        Key::F(4) => (1, 'S'),
        Key::Insert => (2, '~'),
        Key::Delete => (3, '~'),
        Key::PageUp => (5, '~'),
        Key::PageDown => (6, '~'),
        Key::F(n @ 5..=12) => ([15, 17, 18, 19, 20, 21, 23, 24][usize::from(n) - 5], '~'),
        _ => return None,
    };
    let mods = mods.bits() + 1;
    let event = event.filter(|e| *e > 1).map(|e| format!(":{e}")).unwrap_or_default();
    let text = if mods == 1 && event.is_empty() {
        match (last, key) {
            ('~', _) => format!("\x1b[{number}~"),
            (_, Key::F(_)) => format!("\x1bO{last}"),
            _ if app_cursor => format!("\x1bO{last}"),
            _ => format!("\x1b[{last}"),
        }
    } else {
        format!("\x1b[{number};{mods}{event}{last}")
    };
    Some(text.into_bytes())
}

fn encode_kitty(input: &KeyInput<'_>, modes: &InputModes) -> Option<Vec<u8>> {
    let flags = modes.kitty_keys;
    let all = flags & ALL_KEYS != 0;
    let event = match input.action {
        _ if flags & EVENT_TYPES == 0 => 1,
        KeyAction::Press => 1,
        KeyAction::Repeat => 2,
        KeyAction::Release => 3,
    };
    if is_functional(input.key) {
        return functional(input.key, input.mods, Some(event), modes.app_cursor);
    }
    let code = match input.key {
        Key::Char(c) => {
            let typed = (input.mods - Mods::SHIFT).is_empty();
            if typed && !all {
                return match (event, input.text) {
                    (3, _) | (_, None) => None,
                    (_, Some(text)) => Some(text.as_bytes().to_vec()),
                };
            }
            c as u32
        }
        Key::Escape => 27,
        key => {
            let (code, plain) = match key {
                Key::Enter => (13, b'\r'),
                Key::Tab => (9, b'\t'),
                _ => (127, 0x7f),
            };
            // These keep working in a shell even if a program forgot to reset.
            if input.mods.is_empty() && !all {
                return (event != 3).then(|| vec![plain]);
            }
            code
        }
    };
    let mods = input.mods.bits() + 1;
    Some(
        match (mods, event) {
            (1, 1) => format!("\x1b[{code}u"),
            (_, 1) => format!("\x1b[{code};{mods}u"),
            _ => format!("\x1b[{code};{mods}:{event}u"),
        }
        .into_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(key: Key, text: Option<&str>, mods: Mods, kitty: u8, app: bool) -> Option<String> {
        let modes = InputModes { kitty_keys: kitty, app_cursor: app, ..Default::default() };
        let input = KeyInput { key, text, mods, action: KeyAction::Press };
        encode_key(&input, &modes).map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn legacy() {
        let none = Mods::empty();
        let e = |k, t, m| enc(k, t, m, 0, false).unwrap();
        assert_eq!(e(Key::Char('a'), Some("A"), Mods::SHIFT), "A");
        assert_eq!(e(Key::Char('c'), None, Mods::CTRL), "\x03");
        assert_eq!(e(Key::Char(' '), Some(" "), Mods::CTRL), "\0");
        assert_eq!(e(Key::Char('b'), Some("b"), Mods::ALT), "\x1bb");
        assert_eq!(e(Key::Enter, None, none), "\r");
        assert_eq!(e(Key::Tab, None, Mods::SHIFT), "\x1b[Z");
        assert_eq!(e(Key::Backspace, None, Mods::ALT), "\x1b\x7f");
        assert_eq!(e(Key::Up, None, none), "\x1b[A");
        assert_eq!(e(Key::Left, None, Mods::CTRL), "\x1b[1;5D");
        assert_eq!(e(Key::Delete, None, none), "\x1b[3~");
        assert_eq!(e(Key::F(1), None, none), "\x1bOP");
        assert_eq!(e(Key::F(5), None, Mods::SHIFT), "\x1b[15;2~");
        assert_eq!(enc(Key::Up, None, none, 0, true).unwrap(), "\x1bOA");
        assert_eq!(enc(Key::Char('q'), Some("q"), Mods::SUPER, 0, false), None);
        assert_eq!(e(Key::Char('é'), Some("é"), none), "é");
    }

    #[test]
    fn kitty() {
        let none = Mods::empty();
        assert_eq!(enc(Key::Escape, None, none, 1, false).unwrap(), "\x1b[27u");
        assert_eq!(enc(Key::Char('a'), Some("a"), none, 1, false).unwrap(), "a");
        assert_eq!(enc(Key::Char('i'), None, Mods::CTRL, 1, false).unwrap(), "\x1b[105;5u");
        assert_eq!(enc(Key::Enter, None, none, 1, false).unwrap(), "\r");
        assert_eq!(enc(Key::Enter, None, Mods::SHIFT, 1, false).unwrap(), "\x1b[13;2u");
        assert_eq!(enc(Key::Char('a'), Some("a"), none, 8, false).unwrap(), "\x1b[97u");
        let modes = InputModes { kitty_keys: 3, ..Default::default() };
        let mut up = KeyInput { key: Key::Up, text: None, mods: none, action: KeyAction::Release };
        assert_eq!(encode_key(&up, &modes).unwrap(), b"\x1b[1;1:3A");
        up.key = Key::Enter;
        assert_eq!(encode_key(&up, &modes), None);
    }
}
