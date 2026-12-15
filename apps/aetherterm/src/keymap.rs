use aether_config::THEMES;
use aether_input::{Key, Mods};
use aether_layout::Direction;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    CloseTab,
    CloseOtherTabs,
    CloseWindow,
    RenameTab,
    MoveTabLeft,
    MoveTabRight,
    /// Index into [`TAB_COLORS`]; zero removes the colour.
    TabColor(u8),
    /// Opens the list of tab colours.
    PickTabColor,
    /// Index into the built-in themes.
    NewTabWithTheme(u8),
    /// Opens the list of themes for a new tab.
    PickNewTabTheme,
    /// Changes the theme of the focused pane.
    Theme(u8),
    PickTheme,
    SelectAll,
    NewWindow,
    NextWindow,
    Search,
    NewTab,
    ClosePane,
    NextTab,
    PreviousTab,
    Tab(u8),
    SplitRight,
    SplitDown,
    Focus(Direction),
    Resize(Direction),
    ZoomPane,
    Copy,
    Paste,
    ClearScrollback,
    FontBigger,
    FontSmaller,
    FontReset,
    PageUp,
    PageDown,
    ScrollToBottom,
    PreviousPrompt,
    NextPrompt,
    CopyLastOutput,
    Complete,
    AskAi,
    Preview,
    GitStatus,
    ReloadConfig,
    Settings,
    Help,
    Minimize,
    /// Hides the application. Does nothing outside macOS.
    Hide,
    Quit,
}

/// Names and colours for tabs. The first entry is no colour.
pub const TAB_COLORS: &[(&str, u32)] = &[
    ("None", 0),
    ("Red", 0xff6b6b),
    ("Orange", 0xff9f43),
    ("Yellow", 0xfeca57),
    ("Green", 0x54c77a),
    ("Blue", 0x4d9de0),
    ("Purple", 0xa06cd5),
    ("Gray", 0x8395a7),
];

const ACTIONS: &[(&str, Action, &str)] = &[
    ("new_window", Action::NewWindow, "New window"),
    ("next_window", Action::NextWindow, "Next window"),
    ("new_tab", Action::NewTab, "New tab"),
    ("new_tab_with_theme", Action::PickNewTabTheme, "New tab with theme…"),
    ("close_pane", Action::ClosePane, "Close pane"),
    ("close_tab", Action::CloseTab, "Close tab"),
    ("close_other_tabs", Action::CloseOtherTabs, "Close other tabs"),
    ("close_window", Action::CloseWindow, "Close window"),
    ("rename_tab", Action::RenameTab, "Rename tab…"),
    ("tab_color", Action::PickTabColor, "Tab color…"),
    ("move_tab_left", Action::MoveTabLeft, "Move tab left"),
    ("move_tab_right", Action::MoveTabRight, "Move tab right"),
    ("theme", Action::PickTheme, "Change theme…"),
    ("select_all", Action::SelectAll, "Select all"),
    ("next_tab", Action::NextTab, "Next tab"),
    ("previous_tab", Action::PreviousTab, "Previous tab"),
    ("split_right", Action::SplitRight, "Split to the right"),
    ("split_down", Action::SplitDown, "Split downwards"),
    ("focus_left", Action::Focus(Direction::Left), "Focus pane on the left"),
    ("focus_right", Action::Focus(Direction::Right), "Focus pane on the right"),
    ("focus_up", Action::Focus(Direction::Up), "Focus pane above"),
    ("focus_down", Action::Focus(Direction::Down), "Focus pane below"),
    ("resize_left", Action::Resize(Direction::Left), "Move divider left"),
    ("resize_right", Action::Resize(Direction::Right), "Move divider right"),
    ("resize_up", Action::Resize(Direction::Up), "Move divider up"),
    ("resize_down", Action::Resize(Direction::Down), "Move divider down"),
    ("zoom_pane", Action::ZoomPane, "Zoom pane"),
    ("search", Action::Search, "Search the scrollback"),
    ("copy", Action::Copy, "Copy selection"),
    ("paste", Action::Paste, "Paste"),
    ("clear_scrollback", Action::ClearScrollback, "Clear scrollback"),
    ("font_bigger", Action::FontBigger, "Bigger text"),
    ("font_smaller", Action::FontSmaller, "Smaller text"),
    ("font_reset", Action::FontReset, "Default text size"),
    ("page_up", Action::PageUp, "Scroll up a page"),
    ("page_down", Action::PageDown, "Scroll down a page"),
    ("scroll_to_bottom", Action::ScrollToBottom, "Scroll to the bottom"),
    ("previous_prompt", Action::PreviousPrompt, "Jump to previous prompt"),
    ("next_prompt", Action::NextPrompt, "Jump to next prompt"),
    ("copy_last_output", Action::CopyLastOutput, "Copy output of last command"),
    ("complete", Action::Complete, "Complete from history and files"),
    ("ask_ai", Action::AskAi, "Ask AI for a command"),
    ("preview", Action::Preview, "Preview a file"),
    ("git_status", Action::GitStatus, "Show repository status"),
    ("settings", Action::Settings, "Settings"),
    ("reload_config", Action::ReloadConfig, "Reload configuration"),
    ("help", Action::Help, "Show shortcuts"),
    ("minimize", Action::Minimize, "Minimize window"),
    ("hide", Action::Hide, "Hide AetherTerm"),
    ("quit", Action::Quit, "Quit"),
];

const MAC: &[(&str, &str)] = &[
    ("cmd+n", "new_window"),
    ("cmd+`", "next_window"),
    ("cmd+f", "search"),
    ("cmd+t", "new_tab"),
    ("cmd+w", "close_pane"),
    ("cmd+alt+w", "close_tab"),
    ("cmd+shift+w", "close_window"),
    ("cmd+shift+t", "new_tab_with_theme"),
    ("cmd+shift+i", "rename_tab"),
    ("cmd+a", "select_all"),
    ("cmd+shift+left", "move_tab_left"),
    ("cmd+shift+right", "move_tab_right"),
    ("cmd+shift+]", "next_tab"),
    ("cmd+shift+[", "previous_tab"),
    ("ctrl+tab", "next_tab"),
    ("ctrl+shift+tab", "previous_tab"),
    ("cmd+d", "split_right"),
    ("cmd+shift+d", "split_down"),
    ("cmd+alt+left", "focus_left"),
    ("cmd+alt+right", "focus_right"),
    ("cmd+alt+up", "focus_up"),
    ("cmd+alt+down", "focus_down"),
    ("cmd+ctrl+left", "resize_left"),
    ("cmd+ctrl+right", "resize_right"),
    ("cmd+ctrl+up", "resize_up"),
    ("cmd+ctrl+down", "resize_down"),
    ("cmd+shift+enter", "zoom_pane"),
    ("cmd+c", "copy"),
    ("cmd+v", "paste"),
    ("cmd+k", "clear_scrollback"),
    ("cmd+=", "font_bigger"),
    ("cmd+shift+=", "font_bigger"),
    ("cmd+-", "font_smaller"),
    ("cmd+0", "font_reset"),
    ("shift+pageup", "page_up"),
    ("shift+pagedown", "page_down"),
    ("cmd+end", "scroll_to_bottom"),
    ("cmd+up", "previous_prompt"),
    ("cmd+down", "next_prompt"),
    ("cmd+shift+c", "copy_last_output"),
    ("ctrl+space", "complete"),
    ("cmd+i", "ask_ai"),
    ("cmd+o", "preview"),
    ("cmd+g", "git_status"),
    ("cmd+,", "settings"),
    ("cmd+shift+,", "reload_config"),
    ("cmd+/", "help"),
    ("cmd+m", "minimize"),
    ("cmd+h", "hide"),
    ("cmd+q", "quit"),
];

const OTHER: &[(&str, &str)] = &[
    ("ctrl+shift+n", "new_window"),
    ("ctrl+shift+`", "next_window"),
    ("ctrl+shift+f", "search"),
    ("ctrl+shift+t", "new_tab"),
    ("ctrl+shift+w", "close_pane"),
    ("ctrl+shift+a", "select_all"),
    ("ctrl+shift+pageup", "move_tab_left"),
    ("ctrl+shift+pagedown", "move_tab_right"),
    ("ctrl+tab", "next_tab"),
    ("ctrl+shift+tab", "previous_tab"),
    ("ctrl+shift+e", "split_right"),
    ("ctrl+shift+o", "split_down"),
    ("ctrl+alt+left", "focus_left"),
    ("ctrl+alt+right", "focus_right"),
    ("ctrl+alt+up", "focus_up"),
    ("ctrl+alt+down", "focus_down"),
    ("ctrl+alt+shift+left", "resize_left"),
    ("ctrl+alt+shift+right", "resize_right"),
    ("ctrl+alt+shift+up", "resize_up"),
    ("ctrl+alt+shift+down", "resize_down"),
    ("ctrl+shift+enter", "zoom_pane"),
    ("ctrl+shift+c", "copy"),
    ("ctrl+shift+v", "paste"),
    ("ctrl+shift+k", "clear_scrollback"),
    ("ctrl+=", "font_bigger"),
    ("ctrl+shift+=", "font_bigger"),
    ("ctrl+-", "font_smaller"),
    ("ctrl+0", "font_reset"),
    ("shift+pageup", "page_up"),
    ("shift+pagedown", "page_down"),
    ("ctrl+shift+end", "scroll_to_bottom"),
    ("ctrl+shift+up", "previous_prompt"),
    ("ctrl+shift+down", "next_prompt"),
    ("ctrl+shift+y", "copy_last_output"),
    ("ctrl+space", "complete"),
    ("ctrl+shift+i", "ask_ai"),
    ("ctrl+shift+p", "preview"),
    ("ctrl+shift+g", "git_status"),
    ("ctrl+,", "settings"),
    ("ctrl+shift+,", "reload_config"),
    ("ctrl+shift+/", "help"),
    ("ctrl+shift+m", "minimize"),
    ("ctrl+shift+q", "quit"),
];

#[derive(Debug, Default)]
pub struct Keymap {
    map: HashMap<(Mods, Key), Action>,
}

/// Finds an entry of a list by its name in lower case with underscores.
fn by_name<'a>(mut names: impl Iterator<Item = &'a str>, wanted: &str) -> Option<u8> {
    names.position(|n| n.to_lowercase().replace(' ', "_") == wanted).map(|i| i as u8)
}

fn parse_action(name: &str) -> Option<Action> {
    let themes = || THEMES.iter().map(|t| t.name);
    if let Some(theme) = name.strip_prefix("theme_") {
        return by_name(themes(), theme).map(Action::Theme);
    }
    if let Some(theme) = name.strip_prefix("new_tab_with_theme_") {
        return by_name(themes(), theme).map(Action::NewTabWithTheme);
    }
    if let Some(color) = name.strip_prefix("tab_color_") {
        return by_name(TAB_COLORS.iter().map(|(n, _)| *n), color).map(Action::TabColor);
    }
    if let Some(n) = name.strip_prefix("tab_") {
        return n.parse().ok().filter(|n| (1..=9).contains(n)).map(Action::Tab);
    }
    ACTIONS.iter().find(|(n, ..)| *n == name).map(|(_, a, _)| *a)
}

fn parse_shortcut(text: &str) -> Option<(Mods, Key)> {
    let text = text.to_ascii_lowercase();
    // A trailing "+" names the plus key itself.
    let (mods_text, key) = match text.strip_suffix("++") {
        Some(rest) => (rest, "+"),
        None => text.rsplit_once('+').unwrap_or(("", &text)),
    };
    let mut mods = Mods::empty();
    for name in mods_text.split('+').filter(|m| !m.is_empty()) {
        mods |= match name {
            "cmd" | "super" | "win" => Mods::SUPER,
            "ctrl" | "control" => Mods::CTRL,
            "alt" | "option" => Mods::ALT,
            "shift" => Mods::SHIFT,
            _ => return None,
        };
    }
    let mut chars = key.chars();
    let key = match (chars.next(), chars.next()) {
        (Some(c), None) => Key::Char(c),
        _ => match key {
            "enter" | "return" => Key::Enter,
            "tab" => Key::Tab,
            "backspace" => Key::Backspace,
            "escape" | "esc" => Key::Escape,
            "space" => Key::Char(' '),
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "insert" => Key::Insert,
            "delete" => Key::Delete,
            _ => Key::F(key.strip_prefix('f')?.parse().ok().filter(|n| (1..=12).contains(n))?),
        },
    };
    Some((mods, key))
}

impl Keymap {
    /// Platform defaults plus the user's changes. An action of `"none"`
    /// removes a shortcut.
    pub fn new(custom: &BTreeMap<String, String>) -> Result<Self, String> {
        let mut map = HashMap::new();
        for (keys, name) in if cfg!(target_os = "macos") { MAC } else { OTHER } {
            if let (Some(keys), Some(action)) = (parse_shortcut(keys), parse_action(name)) {
                map.insert(keys, action);
            }
        }
        let tab_mods = if cfg!(target_os = "macos") { Mods::SUPER } else { Mods::ALT };
        for n in 1..=9u8 {
            map.insert((tab_mods, Key::Char(char::from(b'0' + n))), Action::Tab(n));
        }
        for (keys, name) in custom {
            let keys = parse_shortcut(keys).ok_or(format!("keys: bad shortcut {keys:?}"))?;
            if name == "none" {
                map.remove(&keys);
            } else {
                let action = parse_action(name).ok_or(format!("keys: unknown action {name:?}"))?;
                map.insert(keys, action);
            }
        }
        Ok(Self { map })
    }

    pub fn get(&self, mods: Mods, key: Key) -> Option<Action> {
        self.map.get(&(mods, key)).copied()
    }

    /// The shortcut to show for an action: the shortest, if it has several.
    pub fn shortcut(&self, action: Action) -> Option<(Mods, Key)> {
        let keys = self.map.iter().filter(|(_, a)| **a == action).map(|(keys, _)| *keys);
        keys.min_by_key(|(mods, key)| {
            let name = shortcut_name(*mods, *key);
            (name.len(), name)
        })
    }

    /// Shortcut and description of every bound action, for the help screen.
    pub fn describe(&self) -> Vec<(String, &'static str)> {
        ACTIONS
            .iter()
            .filter_map(|(_, action, text)| {
                let (mods, key) = self.shortcut(*action)?;
                Some((shortcut_name(mods, key), *text))
            })
            .collect()
    }
}

impl Action {
    pub fn title(self) -> &'static str {
        let theme = |i: u8| THEMES.get(usize::from(i)).map_or("", |t| t.name);
        match self {
            Self::TabColor(i) => TAB_COLORS.get(usize::from(i)).map_or("", |(name, _)| name),
            Self::Theme(i) | Self::NewTabWithTheme(i) => theme(i),
            _ => ACTIONS.iter().find(|(_, a, _)| *a == self).map_or("", |(_, _, text)| text),
        }
    }
}

/// Numbers for menu items. Actions with a choice get a range of their own.
#[cfg(target_os = "macos")]
impl Action {
    pub fn index(self) -> usize {
        match self {
            Self::TabColor(i) => 1000 + usize::from(i),
            Self::NewTabWithTheme(i) => 2000 + usize::from(i),
            Self::Theme(i) => 3000 + usize::from(i),
            _ => ACTIONS.iter().position(|(_, a, _)| *a == self).unwrap_or(usize::MAX),
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        let choice = (index % 1000) as u8;
        match index / 1000 {
            0 => ACTIONS.get(index).map(|(_, a, _)| *a),
            1 => Some(Self::TabColor(choice)),
            2 => Some(Self::NewTabWithTheme(choice)),
            3 => Some(Self::Theme(choice)),
            _ => None,
        }
    }
}

pub fn shortcut_name(mods: Mods, key: Key) -> String {
    let mut out = String::new();
    let cmd = if cfg!(target_os = "macos") { "Cmd+" } else { "Super+" };
    for (flag, name) in
        [(Mods::CTRL, "Ctrl+"), (Mods::ALT, "Alt+"), (Mods::SHIFT, "Shift+"), (Mods::SUPER, cmd)]
    {
        if mods.contains(flag) {
            out.push_str(name);
        }
    }
    match key {
        Key::Char(' ') => out.push_str("Space"),
        Key::Char(c) => out.extend(c.to_uppercase()),
        Key::F(n) => out.push_str(&format!("F{n}")),
        key => out.push_str(&format!("{key:?}")),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_is_valid() {
        for table in [MAC, OTHER] {
            for (keys, action) in table {
                assert!(parse_shortcut(keys).is_some(), "{keys}");
                assert!(parse_action(action).is_some(), "{action}");
            }
        }
        let map = Keymap::new(&BTreeMap::new()).unwrap();
        // Some actions have no shortcut, but the everyday ones must.
        let described = map.describe();
        for text in ["New tab", "New window", "Close pane", "Search the scrollback", "Select all"] {
            assert!(described.iter().any(|(_, t)| *t == text), "{text}");
        }
    }

    #[test]
    fn custom_bindings() {
        let custom = |k: &str, v: &str| Keymap::new(&BTreeMap::from([(k.into(), v.into())]));
        let map = custom("ctrl++", "help").unwrap();
        assert_eq!(map.get(Mods::CTRL, Key::Char('+')), Some(Action::Help));
        assert_eq!(custom("ctrl+space", "none").unwrap().get(Mods::CTRL, Key::Char(' ')), None);
        assert_eq!(
            custom("f5", "tab_3").unwrap().get(Mods::empty(), Key::F(5)),
            Some(Action::Tab(3))
        );
        let map = custom("f6", "new_tab_with_theme_tokyo_night").unwrap();
        let action = map.get(Mods::empty(), Key::F(6)).unwrap();
        assert_eq!(action.title(), "Tokyo Night");
        assert!(custom("f6", "tab_color_red").is_ok() && custom("f6", "theme_nope").is_err());
        assert!(custom("hyper+x", "copy").is_err() && custom("ctrl+x", "explode").is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn menu_numbers_lead_back_to_their_actions() {
        let colors = (0..TAB_COLORS.len() as u8).map(Action::TabColor);
        let themes =
            (0..THEMES.len() as u8).flat_map(|i| [Action::Theme(i), Action::NewTabWithTheme(i)]);
        for action in ACTIONS.iter().map(|(_, a, _)| *a).chain(colors).chain(themes) {
            assert_eq!(Action::from_index(action.index()), Some(action));
            assert!(!action.title().is_empty());
        }
    }
}
