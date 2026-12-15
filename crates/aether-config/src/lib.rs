//! TOML configuration. Every field has a default, so an empty file is valid.

mod themes;

pub use themes::{THEMES, Theme as NamedTheme};

use aether_core::{CursorShape, Limits, Palette, parse_color};
use aether_security::{Permission, Policy};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not read {file}: {reason}")]
    Read { file: String, reason: String },
    #[error("{file}: {reason}")]
    Parse { file: String, reason: String },
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub font: Font,
    pub window: Window,
    pub cursor: CursorConfig,
    pub theme: Theme,
    pub scrollback: Scrollback,
    pub shell: Shell,
    pub security: Security,
    pub git: Git,
    pub autocomplete: Autocomplete,
    pub ai: Ai,
    pub plugins: Plugins,
    /// Shortcut to action name, for example `"cmd+t" = "new_tab"`.
    pub keys: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Font {
    /// Empty uses JetBrains Mono, which is part of AetherTerm.
    pub family: String,
    /// Draw combinations such as `->` and `!=` as one symbol, if the font can.
    pub ligatures: bool,
    /// Points.
    pub size: f32,
    pub line_height: f32,
}

impl Default for Font {
    fn default() -> Self {
        Self { family: String::new(), ligatures: true, size: 13.0, line_height: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    /// GPU, falling back to the CPU if no GPU is usable.
    #[default]
    Auto,
    Gpu,
    Cpu,
}

/// Which Option keys act as Alt on macOS instead of typing symbols.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OptionAsAlt {
    None,
    #[default]
    Left,
    Right,
    Both,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TabBar {
    #[default]
    Always,
    /// Only with two or more tabs.
    Auto,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Window {
    pub columns: usize,
    pub rows: usize,
    /// Points around each pane.
    pub padding: f32,
    pub renderer: Renderer,
    pub option_as_alt: OptionAsAlt,
    /// macOS: show the application menu. Turning it off saves about 2 MB.
    pub menu_bar: bool,
    pub tab_bar: TabBar,
    /// Ask before closing something that still has a program running.
    pub confirm_close: bool,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            columns: 120,
            rows: 36,
            padding: 6.0,
            renderer: Renderer::Auto,
            option_as_alt: OptionAsAlt::Left,
            menu_bar: true,
            tab_bar: TabBar::Always,
            confirm_close: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CursorConfig {
    pub shape: Shape,
    pub blink: bool,
}

impl CursorConfig {
    pub fn shape(&self) -> CursorShape {
        match self.shape {
            Shape::Block => CursorShape::Block,
            Shape::Underline => CursorShape::Underline,
            Shape::Bar => CursorShape::Bar,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    /// A built-in theme. The other settings change single colours of it.
    pub name: Option<String>,
    pub foreground: Option<String>,
    pub background: Option<String>,
    pub cursor: Option<String>,
    pub selection: Option<String>,
    /// Up to 16 colours: the 8 normal ones, then the 8 bright ones.
    pub ansi: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scrollback {
    pub rows: usize,
    pub max_megabytes: usize,
}

impl Default for Scrollback {
    fn default() -> Self {
        Self { rows: 10_000, max_megabytes: 16 }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shell {
    pub program: Option<PathBuf>,
    pub args: Vec<String>,
    /// Marks prompts and commands so AetherTerm can navigate them.
    pub integration: bool,
}

impl Default for Shell {
    fn default() -> Self {
        Self { program: None, args: Vec::new(), integration: true }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Allow,
    Ask,
    Deny,
}

impl From<Access> for Permission {
    fn from(a: Access) -> Self {
        match a {
            Access::Allow => Self::Allow,
            Access::Ask => Self::Ask,
            Access::Deny => Self::Deny,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Security {
    pub clipboard_write: Access,
    pub clipboard_read: Access,
    pub set_title: bool,
    pub hyperlinks: bool,
    pub images: bool,
    /// Ask before pasting control characters, or lines a shell would run at once.
    pub confirm_paste: bool,
}

impl Default for Security {
    fn default() -> Self {
        Self {
            clipboard_write: Access::Ask,
            clipboard_read: Access::Deny,
            set_title: true,
            hyperlinks: true,
            images: true,
            confirm_paste: true,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Git {
    pub enabled: bool,
}

impl Default for Git {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Autocomplete {
    pub enabled: bool,
}

impl Default for Autocomplete {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum AiProvider {
    #[default]
    Anthropic,
    /// Ollama, llama.cpp, LM Studio and anything else with `/chat/completions`.
    OpenaiCompatible,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ai {
    pub enabled: bool,
    pub provider: AiProvider,
    /// Base URL. Empty uses the provider's default.
    pub endpoint: String,
    /// Empty uses the provider's default, where it has one.
    pub model: String,
    /// Name of the environment variable that holds the key. Keys themselves do
    /// not belong in this file.
    pub api_key_env: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plugins {
    pub enabled: bool,
    /// Defaults to `plugins` next to the configuration file.
    pub directory: Option<PathBuf>,
    /// Plugin name to the capabilities it may use.
    pub grants: BTreeMap<String, Vec<String>>,
}

const MAX_FILE: u64 = 1 << 20;

impl Config {
    /// `$AETHERTERM_CONFIG`, or the platform's usual place.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("AETHERTERM_CONFIG") {
            return Some(path.into());
        }
        Some(config_dir()?.join("config.toml"))
    }

    /// A missing file is fine and gives the defaults.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        // The bare name keeps the reason visible in a short status bar.
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let read = |reason: String| ConfigError::Read { file: file.clone(), reason };
        match std::fs::metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(read(e.to_string())),
            Ok(m) if m.len() > MAX_FILE => return Err(read("larger than 1 MB".into())),
            Ok(_) => {}
        }
        let text = std::fs::read_to_string(path).map_err(|e| read(e.to_string()))?;
        Self::parse(&text).map_err(|reason| ConfigError::Parse { file, reason })
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|e| {
            let line =
                e.span().and_then(|s| text.get(..s.start)).map(|t| t.matches('\n').count() + 1);
            let place = line.map(|n| format!("line {n}: ")).unwrap_or_default();
            format!("{place}{}", e.message())
        })?;
        config.palette()?;
        config.font.size = config.font.size.clamp(6.0, 72.0);
        config.font.line_height = config.font.line_height.clamp(0.8, 3.0);
        config.window.padding = config.window.padding.clamp(0.0, 64.0);
        config.window.columns = config.window.columns.clamp(20, 500);
        config.window.rows = config.window.rows.clamp(5, 200);
        config.scrollback.rows = config.scrollback.rows.min(1_000_000);
        config.scrollback.max_megabytes = config.scrollback.max_megabytes.clamp(1, 1024);
        Ok(config)
    }

    pub fn palette(&self) -> Result<Palette, String> {
        let mut palette = match &self.theme.name {
            None => Palette::default(),
            Some(name) => NamedTheme::find(name)
                .ok_or_else(|| {
                    let names: Vec<_> = THEMES.iter().map(|t| t.name).collect();
                    format!("theme: no theme {name:?}; there are {}", names.join(", "))
                })?
                .palette(),
        };
        let parse = |text: &str| parse_color(text).ok_or(format!("theme: bad colour {text:?}"));
        for (slot, value) in [
            (&mut palette.foreground, &self.theme.foreground),
            (&mut palette.background, &self.theme.background),
            (&mut palette.cursor, &self.theme.cursor),
            (&mut palette.selection, &self.theme.selection),
        ] {
            if let Some(text) = value {
                *slot = parse(text)?;
            }
        }
        if self.theme.ansi.len() > 16 {
            return Err("theme: ansi holds at most 16 colours".into());
        }
        for (slot, text) in palette.indexed.iter_mut().zip(&self.theme.ansi) {
            *slot = parse(text)?;
        }
        Ok(palette)
    }

    pub fn limits(&self) -> Limits {
        Limits {
            scrollback_rows: self.scrollback.rows,
            scrollback_bytes: self.scrollback.max_megabytes << 20,
            ..Limits::default()
        }
    }

    pub fn policy(&self) -> Policy {
        Policy {
            clipboard_write: self.security.clipboard_write.into(),
            clipboard_read: self.security.clipboard_read.into(),
            set_title: self.security.set_title,
            hyperlinks: self.security.hyperlinks,
            images: self.security.images,
        }
    }
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

pub fn config_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        env_dir("APPDATA")
    } else {
        env_dir("XDG_CONFIG_HOME").or_else(|| Some(env_dir("HOME")?.join(".config")))
    };
    Some(base?.join("aetherterm"))
}

/// Where generated files such as shell integration scripts go.
pub fn data_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        env_dir("LOCALAPPDATA")
    } else {
        env_dir("XDG_DATA_HOME").or_else(|| Some(env_dir("HOME")?.join(".local/share")))
    };
    Some(base?.join("aetherterm"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe() {
        let c = Config::parse("").unwrap();
        assert!(!c.ai.enabled && !c.plugins.enabled);
        assert_eq!(c.policy(), Policy::default());
        assert_eq!(c.policy().clipboard_read, Permission::Deny);
    }

    #[test]
    fn parses_and_validates() {
        let c = Config::parse(
            "[font]\nsize = 500\n[theme]\nbackground = '#000'\nansi = ['#112233']\n\
             [security]\nclipboard_write = 'allow'\n[ai]\nenabled = true\nprovider = 'openai-compatible'\n\
             [keys]\n'cmd+t' = 'new_tab'\n[plugins.grants]\nclock = ['status']\n",
        )
        .unwrap();
        assert_eq!(c.font.size, 72.0);
        assert_eq!(c.palette().unwrap().background.packed(), 0xff00_0000);
        assert_eq!(c.ai.provider, AiProvider::OpenaiCompatible);
        assert_eq!(c.plugins.grants["clock"], ["status"]);
        for bad in [
            "[font]\nszie = 1",
            "[theme]\nforeground = 'red'",
            "x = 1",
            "[security]\nclipboard_read = 'yes'",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
        let error = Config::parse("[font]\nsize = 1\nszie = 1").unwrap_err();
        assert!(error.starts_with("line 3: ") && error.contains("szie"), "{error}");
    }

    #[test]
    fn themes() {
        let c = Config::parse("[theme]\nname = 'dracula'\ncursor = '#fff'").unwrap();
        let palette = c.palette().unwrap();
        assert_eq!(palette.background.packed(), 0xff36_2a28);
        assert_eq!(palette.cursor.packed(), 0xffff_ffff);
        let error = Config::parse("[theme]\nname = 'nope'").unwrap_err();
        assert!(error.contains("Nord"), "{error}");
        // The first theme is the default look, and names are unique.
        assert_eq!(THEMES[0].palette(), Palette::default());
        let mut names: Vec<_> = THEMES.iter().map(|t| t.name.to_lowercase()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), THEMES.len());
    }

    #[test]
    fn example_file_matches_the_code() {
        let text = include_str!("../../../docs/config.example.toml");
        Config::parse(text).unwrap();
        // Uncommenting every setting must also parse.
        let all: String =
            text.lines().map(|l| format!("{}\n", l.strip_prefix("#: ").unwrap_or(l))).collect();
        Config::parse(&all).unwrap();
    }
}
