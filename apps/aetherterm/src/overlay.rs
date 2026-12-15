//! Dialogs, prompts and lists shown above the panes.

use crate::app::CloseTarget;
use crate::chrome::{Colors, Style, blank_line, fit, put, wrap};
use crate::complete::Suggestion;
use crate::keymap::{Action, Keymap, shortcut_name};
use aether_core::{Line, Rgb};
use aether_input::{Key, Mods};
use aether_layout::PaneId;
use aether_vt::SearchStatus;
#[cfg(feature = "ai")]
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Keys typed this soon after a program opens a dialog, or after each other,
/// were meant for the terminal and must not answer it.
const TYPING_GUARD: Duration = Duration::from_millis(700);

#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    Paste { pane: PaneId, text: String },
    ClipboardWrite { pane: PaneId, text: String },
    ClipboardRead { pane: PaneId },
    OpenUrl(String),
    Close(CloseTarget),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    Preview,
    Rename,
    #[cfg(feature = "ai")]
    Ai,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Normal,
    Heading,
    Muted,
    Accent,
    Good,
    Bad,
    Warn,
}

impl Tone {
    pub fn style(self, c: &Colors, bg: Rgb) -> Style {
        match self {
            Self::Normal => Style::new(c.text, bg),
            Self::Heading => Style::new(c.accent, bg).bold(),
            Self::Muted => Style::new(c.muted, bg),
            Self::Accent => Style::new(c.accent, bg),
            Self::Good => Style::new(c.good, bg),
            Self::Bad => Style::new(c.bad, bg),
            Self::Warn => Style::new(c.warn, bg),
        }
    }
}

pub type Span = (String, Tone);

pub fn span(text: impl Into<String>, tone: Tone) -> Vec<Span> {
    vec![(text.into(), tone)]
}

#[cfg(feature = "ai")]
pub struct AiRequest {
    pub pane: PaneId,
    pub client: aether_ai::Client,
    pub question: String,
    pub context: aether_ai::Context,
    pub include_last: bool,
}

#[cfg(feature = "ai")]
impl AiRequest {
    pub fn prompt(&self) -> aether_ai::Prompt {
        let mut context = self.context.clone();
        if !self.include_last {
            context.last = None;
        }
        aether_ai::Prompt::new(&self.question, &context)
    }
}

/// A line in a pop-up menu. Without an action it is a separator.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub text: String,
    pub action: Option<Action>,
    shortcut: String,
    /// Foreground and background of a small colour sample.
    sample: Option<(Rgb, Rgb)>,
}

impl MenuItem {
    pub fn new(action: Action, keymap: &Keymap) -> Self {
        let shortcut = keymap.shortcut(action).map(|(mods, key)| shortcut_name(mods, key));
        Self {
            text: action.title().into(),
            action: Some(action),
            shortcut: shortcut.unwrap_or_default(),
            sample: None,
        }
    }

    pub fn line() -> Self {
        Self { text: String::new(), action: None, shortcut: String::new(), sample: None }
    }

    pub fn with_sample(mut self, fg: Rgb, bg: Rgb) -> Self {
        self.sample = Some((fg, bg));
        self
    }
}

pub enum Overlay {
    /// A pop-up menu with its corner at a pixel position.
    Menu {
        items: Vec<MenuItem>,
        selected: Option<usize>,
        at: (u32, u32),
    },
    Confirm {
        title: String,
        body: Vec<String>,
        action: Pending,
        /// A program opened this, so stray keystrokes must not accept it.
        from_program: bool,
        quiet_since: Instant,
    },
    Input {
        kind: InputKind,
        text: String,
    },
    Text {
        title: String,
        note: String,
        lines: Vec<Vec<Span>>,
        scroll: usize,
    },
    #[cfg(feature = "preview")]
    Image {
        title: String,
        note: String,
        data: std::sync::Arc<aether_core::ImageData>,
    },
    Complete {
        pane: PaneId,
        items: Vec<Suggestion>,
        selected: usize,
    },
    /// The search bar. Results are highlighted in the pane itself.
    Search {
        pane: PaneId,
        text: String,
        status: Option<SearchStatus>,
    },
    #[cfg(feature = "ai")]
    AiReview {
        request: Box<AiRequest>,
        scroll: usize,
        /// How far the text can be scrolled, known once it has been wrapped.
        last: Cell<usize>,
    },
    #[cfg(feature = "ai")]
    AiWaiting {
        id: u64,
        pane: PaneId,
    },
    #[cfg(feature = "ai")]
    AiAnswer {
        pane: PaneId,
        answer: aether_ai::Answer,
    },
}

/// What the application should do after a key.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The overlay used the key.
    Stay,
    Close,
    /// Close and let the key reach the terminal.
    PassThrough,
    Accept(Pending),
    /// The user said no to a program's request.
    Refuse(PaneId),
    Submit(InputKind, String),
    /// Close and carry out an action.
    Act(Action),
    Search(PaneId, String),
    SearchStep {
        pane: PaneId,
        older: bool,
    },
    /// Type text at the prompt without running it.
    Insert(PaneId, String),
    #[cfg(feature = "ai")]
    SendAi,
}

impl Overlay {
    pub fn confirm(title: &str, body: Vec<String>, action: Pending, from_program: bool) -> Self {
        Self::Confirm {
            title: title.into(),
            body,
            action,
            from_program,
            quiet_since: Instant::now(),
        }
    }

    pub fn text(title: impl Into<String>, note: impl Into<String>, lines: Vec<Vec<Span>>) -> Self {
        Self::Text { title: title.into(), note: note.into(), lines, scroll: 0 }
    }

    /// The pane this is about. It makes no sense without it.
    pub fn about(&self) -> Option<PaneId> {
        match self {
            Self::Confirm { action, .. } => match action {
                Pending::Paste { pane, .. }
                | Pending::ClipboardWrite { pane, .. }
                | Pending::ClipboardRead { pane }
                | Pending::Close(CloseTarget::Pane(pane) | CloseTarget::Tab(pane)) => Some(*pane),
                Pending::OpenUrl(_) | Pending::Close(_) => None,
            },
            Self::Complete { pane, .. } | Self::Search { pane, .. } => Some(*pane),
            #[cfg(feature = "ai")]
            Self::AiReview { request, .. } => Some(request.pane),
            #[cfg(feature = "ai")]
            Self::AiWaiting { pane, .. } | Self::AiAnswer { pane, .. } => Some(*pane),
            _ => None,
        }
    }

    /// Buttons in the last line of a dialog: columns and the key they stand for.
    pub fn buttons(&self) -> Vec<(std::ops::Range<usize>, &'static str, Key)> {
        let Self::Confirm { action, from_program, .. } = self else { return Vec::new() };
        let (yes, no, key) = match (action, from_program) {
            (_, true) => (" Allow (Y) ", " Deny (Esc) ", Key::Char('y')),
            (Pending::Paste { .. }, _) => (" Paste (Enter) ", " Cancel (Esc) ", Key::Enter),
            (Pending::OpenUrl(_), _) => (" Open (Enter) ", " Cancel (Esc) ", Key::Enter),
            (Pending::Close(_), _) => (" Close anyway (Enter) ", " Cancel (Esc) ", Key::Enter),
            _ => (" Continue (Enter) ", " Cancel (Esc) ", Key::Enter),
        };
        let second = 1 + yes.len() + 2;
        vec![(1..1 + yes.len(), yes, key), (second..second + no.len(), no, Key::Escape)]
    }

    /// Moves the highlight to the line under the pointer. Returns `true` if
    /// something changed.
    pub fn hover(&mut self, line: Option<usize>) -> bool {
        match self {
            Self::Menu { items, selected, .. } => {
                let next = line.filter(|i| items.get(*i).is_some_and(|m| m.action.is_some()));
                std::mem::replace(selected, next) != next
            }
            Self::Complete { items, selected, .. } => match line.filter(|i| *i < items.len()) {
                Some(i) => std::mem::replace(selected, i) != i,
                None => false,
            },
            _ => false,
        }
    }

    /// Reacts to a click on a line and column of the panel.
    pub fn click(&mut self, line: usize, col: usize, last: usize) -> Outcome {
        self.hover(Some(line));
        let key = match self {
            Self::Menu { .. } | Self::Complete { .. } => Some(Key::Enter),
            _ if line == last => {
                self.buttons().into_iter().find(|(r, ..)| r.contains(&col)).map(|(.., key)| key)
            }
            _ => None,
        };
        key.map_or(Outcome::Stay, |key| self.key(key, None, Mods::empty()))
    }

    /// True if typing should continue to reach the terminal.
    pub fn is_passive(&self) -> bool {
        matches!(self, Self::Complete { .. })
    }

    /// True if clicks and scrolling must not reach the panes.
    pub fn blocks_mouse(&self) -> bool {
        !matches!(self, Self::Complete { .. } | Self::Search { .. })
    }

    pub fn has_text(&self) -> bool {
        matches!(self, Self::Input { .. } | Self::Search { .. })
    }

    /// Adds typed or pasted text to a text field.
    pub fn insert(&mut self, text: &str) -> Outcome {
        let value = match self {
            Self::Input { text, .. } | Self::Search { text, .. } => text,
            _ => return Outcome::Stay,
        };
        if value.len() + text.len() <= 2000 {
            value.extend(text.chars().filter(|c| !c.is_control()));
        }
        match self {
            Self::Search { pane, text, .. } => Outcome::Search(*pane, text.clone()),
            _ => Outcome::Stay,
        }
    }

    pub fn scroll(&mut self, delta: isize) {
        let (scroll, max) = match self {
            Self::Text { scroll, lines, .. } => (scroll, lines.len().saturating_sub(1)),
            #[cfg(feature = "ai")]
            Self::AiReview { scroll, last, .. } => (scroll, last.get()),
            _ => return,
        };
        *scroll = scroll.saturating_add_signed(delta).min(max);
    }

    pub fn key(&mut self, key: Key, text: Option<&str>, mods: Mods) -> Outcome {
        match key {
            Key::PageUp => self.scroll(-10),
            Key::PageDown => self.scroll(10),
            Key::Up => self.scroll(-1),
            Key::Down => self.scroll(1),
            _ => {}
        }
        match self {
            Self::Menu { items, selected, .. } => {
                let step = |from: Option<usize>, forward: bool| {
                    let n = items.len();
                    let start = from.unwrap_or(if forward { n - 1 } else { 0 });
                    (1..=n)
                        .map(|i| if forward { (start + i) % n } else { (start + n - i) % n })
                        .find(|i| items[*i].action.is_some())
                };
                match key {
                    Key::Escape => Outcome::Close,
                    Key::Enter => match selected.and_then(|i| items[i].action) {
                        Some(action) => Outcome::Act(action),
                        None => Outcome::Stay,
                    },
                    Key::Up | Key::Down => {
                        *selected = step(*selected, key == Key::Down);
                        Outcome::Stay
                    }
                    _ => Outcome::Stay,
                }
            }
            Self::Confirm { action, from_program, quiet_since, .. } => {
                if *from_program && quiet_since.elapsed() < TYPING_GUARD {
                    *quiet_since = Instant::now();
                    return Outcome::Stay;
                }
                let yes = key == Key::Char('y') || (key == Key::Enter && !*from_program);
                match key {
                    _ if yes && mods.is_empty() => Outcome::Accept(action.clone()),
                    Key::Escape | Key::Char('n') => match action {
                        Pending::ClipboardWrite { pane, .. } | Pending::ClipboardRead { pane } => {
                            Outcome::Refuse(*pane)
                        }
                        _ => Outcome::Close,
                    },
                    _ => Outcome::Stay,
                }
            }
            Self::Input { kind, text: value } => match key {
                Key::Escape => Outcome::Close,
                Key::Enter => Outcome::Submit(*kind, value.clone()),
                Key::Backspace if mods.intersects(Mods::ALT | Mods::SUPER | Mods::CTRL) => {
                    value.clear();
                    Outcome::Stay
                }
                Key::Backspace => {
                    value.pop();
                    Outcome::Stay
                }
                _ if mods.intersects(Mods::CTRL | Mods::SUPER) => Outcome::Stay,
                _ => self.insert(text.unwrap_or_default()),
            },
            Self::Search { pane, text: value, .. } => {
                let pane = *pane;
                match key {
                    Key::Escape => Outcome::Close,
                    // Terminals are read from the bottom, so Enter goes up.
                    Key::Enter => Outcome::SearchStep { pane, older: !mods.contains(Mods::SHIFT) },
                    Key::Up => Outcome::SearchStep { pane, older: true },
                    Key::Down => Outcome::SearchStep { pane, older: false },
                    Key::Backspace => {
                        if mods.intersects(Mods::ALT | Mods::SUPER | Mods::CTRL) {
                            value.clear();
                        } else {
                            value.pop();
                        }
                        Outcome::Search(pane, value.clone())
                    }
                    _ if mods.intersects(Mods::CTRL | Mods::SUPER) || text.is_none() => {
                        Outcome::Stay
                    }
                    _ => self.insert(text.unwrap_or_default()),
                }
            }
            Self::Text { .. } => match key {
                Key::Escape | Key::Enter | Key::Char('q') => Outcome::Close,
                _ => Outcome::Stay,
            },
            #[cfg(feature = "preview")]
            Self::Image { .. } => match key {
                Key::Escape | Key::Enter | Key::Char('q') => Outcome::Close,
                _ => Outcome::Stay,
            },
            Self::Complete { pane, items, selected } => match key {
                Key::Up => {
                    *selected = selected.checked_sub(1).unwrap_or(items.len() - 1);
                    Outcome::Stay
                }
                Key::Down => {
                    *selected = (*selected + 1) % items.len();
                    Outcome::Stay
                }
                Key::Tab | Key::Enter if mods.is_empty() => {
                    Outcome::Insert(*pane, items[*selected].insert.clone())
                }
                Key::Escape => Outcome::Close,
                _ => Outcome::PassThrough,
            },
            #[cfg(feature = "ai")]
            Self::AiReview { request, scroll, .. } => match key {
                Key::Enter => Outcome::SendAi,
                Key::Tab => {
                    request.include_last = !request.include_last && request.context.last.is_some();
                    *scroll = 0;
                    Outcome::Stay
                }
                Key::Escape => Outcome::Close,
                _ => Outcome::Stay,
            },
            #[cfg(feature = "ai")]
            Self::AiWaiting { .. } => {
                if key == Key::Escape {
                    Outcome::Close
                } else {
                    Outcome::Stay
                }
            }
            #[cfg(feature = "ai")]
            Self::AiAnswer { pane, answer } => match (key, &answer.command) {
                (Key::Enter, Some(Ok(review))) => Outcome::Insert(*pane, review.command.clone()),
                (Key::Enter | Key::Escape, _) => Outcome::Close,
                _ => Outcome::Stay,
            },
        }
    }

    /// Builds the panel contents for a window of `max_cols` by `max_rows`.
    pub fn render(&self, c: &Colors, max_cols: usize, max_rows: usize) -> (usize, Vec<Line>) {
        let width = match self {
            Self::Complete { items, .. } => {
                let longest = items.iter().map(|i| i.label.chars().count()).max().unwrap_or(0);
                (longest + 4).clamp(20, 70)
            }
            Self::Text { .. } => 100,
            Self::Menu { items, .. } => {
                let room = |i: &MenuItem| {
                    let sample = if i.sample.is_some() { 5 } else { 0 };
                    i.text.chars().count() + i.shortcut.len() + sample + 7
                };
                items.iter().map(room).max().unwrap_or(0)
            }
            Self::Search { .. } => 52,
            _ => 72,
        }
        .min(max_cols.max(4));
        let inner = width - 2;
        let bg = c.panel;
        let mut out = Panel { width, bg, colors: *c, lines: Vec::new() };
        let rows = max_rows.max(4);
        match self {
            Self::Menu { items, selected, .. } => {
                for (i, item) in items.iter().enumerate().take(rows) {
                    let marked = *selected == Some(i);
                    let bg = if marked { c.raised } else { bg };
                    let mut line = blank_line(width, bg);
                    if item.action.is_none() {
                        put(&mut line, 1, &"─".repeat(width - 2), Style::new(c.line, bg));
                    } else {
                        let mut at = 2;
                        if let Some((fg, sample)) = item.sample {
                            at = put(&mut line, at, " Aa ", Style::new(fg, sample)) + 1;
                        }
                        put(&mut line, at, &item.text, Style::new(c.text, bg));
                        let right = width.saturating_sub(item.shortcut.len() + 2);
                        put(&mut line, right, &item.shortcut, Style::new(c.muted, bg));
                    }
                    out.lines.push(line);
                }
            }
            Self::Confirm { title, body, .. } => {
                out.title(title);
                for line in body.iter().flat_map(|l| wrap(l, inner)).take(rows - 4) {
                    out.row(&span(line, Tone::Normal));
                }
                out.row(&[]);
                let mut line = blank_line(width, bg);
                for (i, (cols, label, _)) in self.buttons().into_iter().enumerate() {
                    let style = if i == 0 {
                        Style::new(c.panel, c.accent).bold()
                    } else {
                        Style::new(c.text, c.raised)
                    };
                    put(&mut line, cols.start, label, style);
                }
                out.lines.push(line);
            }
            Self::Input { kind, text } => {
                let (title, hint) = match kind {
                    InputKind::Preview => ("Preview a file", "Enter open · Esc cancel"),
                    InputKind::Rename => {
                        ("Rename tab", "Enter save (empty: automatic title) · Esc cancel")
                    }
                    #[cfg(feature = "ai")]
                    InputKind::Ai => (
                        "Ask about the terminal",
                        "Enter review what is sent (empty: explain the last command) · Esc cancel",
                    ),
                };
                out.title(title);
                // Keep the end visible: that is where typing happens.
                let skip = text.chars().count().saturating_sub(inner - 1);
                let shown: String = text.chars().skip(skip).collect();
                let mut line = blank_line(width, c.raised);
                let at = put(&mut line, 1, &shown, Style::new(c.text, c.raised));
                put(&mut line, at, "▏", Style::new(c.accent, c.raised));
                out.lines.push(line);
                out.footer(hint);
            }
            Self::Search { text, status, .. } => {
                let (result, tone) = match status {
                    Some(s) if !text.is_empty() && s.total == 0 => ("not found".into(), Tone::Bad),
                    Some(s) if s.total > 0 => {
                        let more = if s.capped { "+" } else { "" };
                        (format!("{} of {}{more}", s.current, s.total), Tone::Accent)
                    }
                    _ => (String::new(), Tone::Muted),
                };
                let room = inner.saturating_sub(result.len() + 2);
                let skip = text.chars().count().saturating_sub(room);
                let shown: String = text.chars().skip(skip).collect();
                let mut line = blank_line(width, c.raised);
                let at = put(&mut line, 1, &shown, Style::new(c.text, c.raised));
                put(&mut line, at, "▏", Style::new(c.accent, c.raised));
                let right = width.saturating_sub(result.len() + 1);
                put(&mut line, right, &result, tone.style(c, c.raised));
                out.lines.push(line);
                out.row(&span("Enter older · Shift+Enter newer · Esc close", Tone::Muted));
            }
            Self::Text { title, note, lines, scroll } => {
                out.title(title);
                lines.iter().skip(*scroll).take(rows - 4).for_each(|l| out.row(l));
                let more = if lines.len() > rows - 4 { "↑↓ scroll · " } else { "" };
                let gap = if note.is_empty() { "" } else { " · " };
                out.footer(&format!("{note}{gap}{more}Esc close"));
            }
            #[cfg(feature = "preview")]
            Self::Image { title, note, .. } => {
                out.title(title);
                let (_, image_rows) = self.image_cells(width, max_rows);
                (0..image_rows).for_each(|_| out.row(&[]));
                out.footer(&format!("{note} · Esc close"));
            }
            Self::Complete { items, selected, .. } => {
                for (i, item) in items.iter().enumerate().take(rows) {
                    let bg = if i == *selected { c.raised } else { bg };
                    let mut line = blank_line(width, bg);
                    let icon = if item.from_history { "↺" } else { "▸" };
                    put(&mut line, 1, icon, Style::new(c.accent, bg));
                    put(&mut line, 3, &fit(&item.label, width - 4), Style::new(c.text, bg));
                    out.lines.push(line);
                }
            }
            #[cfg(feature = "ai")]
            Self::AiReview { request, scroll, last } => {
                let prompt = request.prompt();
                out.title("This will be sent");
                out.row(&span(format!("To {}", request.client.destination()), Tone::Muted));
                if prompt.redacted > 0 {
                    let text = format!("{} likely secrets masked", prompt.redacted);
                    out.row(&span(text, Tone::Warn));
                }
                out.row(&[]);
                let text: Vec<_> =
                    prompt.text.lines().flat_map(|l| wrap_or_blank(l, inner)).collect();
                let shown = rows.saturating_sub(9).max(1);
                last.set(text.len().saturating_sub(shown));
                let first = (*scroll).min(last.get());
                for line in text.iter().skip(first).take(shown) {
                    out.row(&span(line, Tone::Normal));
                }
                // Nothing may be sent that the user could not know about.
                let below = text.len().saturating_sub(first + shown);
                if below > 0 {
                    out.row(&span(format!("↓ {below} more lines, scroll to read"), Tone::Warn));
                }
                let toggle = match (&request.context.last, request.include_last) {
                    (None, _) => "",
                    (_, true) => "Tab leave out last command · ",
                    (_, false) => "Tab include last command · ",
                };
                out.footer(&format!("Enter send · {toggle}Esc cancel"));
            }
            #[cfg(feature = "ai")]
            Self::AiWaiting { .. } => {
                out.title("Waiting for an answer");
                out.footer("Esc cancel");
            }
            #[cfg(feature = "ai")]
            Self::AiAnswer { answer, .. } => {
                out.title("Answer");
                let text = answer.explanation.lines().flat_map(|l| wrap_or_blank(l, inner));
                for line in text.take(rows.saturating_sub(10)) {
                    out.row(&span(line, Tone::Normal));
                }
                let mut hint = "Esc close";
                match &answer.command {
                    None => {}
                    Some(Ok(review)) => {
                        out.row(&[]);
                        for part in wrap(&review.command, inner - 2) {
                            let mut line = blank_line(width, c.raised);
                            put(&mut line, 2, &part, Style::new(c.text, c.raised).bold());
                            out.lines.push(line);
                        }
                        for warning in &review.warnings {
                            out.row(&span(format!("! {warning}"), Tone::Warn));
                        }
                        hint = "Enter type it at the prompt (does not run it) · Esc close";
                    }
                    Some(Err(_)) => {
                        out.row(&[]);
                        let text = "The suggested command was unsafe to show and was dropped.";
                        out.row(&span(text, Tone::Bad));
                    }
                }
                out.footer(hint);
            }
        }
        out.lines.truncate(max_rows.max(1));
        (width, out.lines)
    }

    /// Columns and rows an image preview occupies in a panel.
    #[cfg(feature = "preview")]
    pub fn image_cells(&self, width: usize, max_rows: usize) -> (usize, usize) {
        let Self::Image { data, .. } = self else { return (0, 0) };
        let (max_w, max_h) = (width.saturating_sub(2).max(1), max_rows.saturating_sub(4).max(1));
        // Cells are about twice as tall as they are wide.
        let aspect = f64::from(data.width) / f64::from(data.height) * 2.0;
        let cols = (max_h as f64 * aspect).min(max_w as f64).max(1.0);
        ((cols.round() as usize).max(1), ((cols / aspect).round() as usize).clamp(1, max_h))
    }
}

#[cfg(feature = "ai")]
fn wrap_or_blank(line: &str, width: usize) -> Vec<String> {
    let lines = wrap(line, width);
    if lines.is_empty() { vec![String::new()] } else { lines }
}

struct Panel {
    width: usize,
    bg: Rgb,
    colors: Colors,
    lines: Vec<Line>,
}

impl Panel {
    fn title(&mut self, text: &str) {
        self.row(&span(text, Tone::Heading));
        self.row(&[]);
    }

    fn footer(&mut self, text: &str) {
        self.row(&[]);
        self.row(&span(text, Tone::Muted));
    }

    fn row(&mut self, spans: &[Span]) {
        let mut line = blank_line(self.width, self.bg);
        let mut at = 1;
        for (text, tone) in spans {
            let left = (self.width - 1).saturating_sub(at);
            at = put(&mut line, at, &fit(text, left), tone.style(&self.colors, self.bg));
        }
        self.lines.push(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paste() -> Pending {
        Pending::Paste { pane: 1, text: "x".into() }
    }

    #[test]
    fn stray_typing_cannot_accept_a_program_request() {
        let action = Pending::ClipboardWrite { pane: 1, text: "x".into() };
        let mut o = Overlay::confirm("t", vec![], action.clone(), true);
        assert_eq!(o.key(Key::Char('y'), Some("y"), Mods::empty()), Outcome::Stay);
        if let Overlay::Confirm { quiet_since, .. } = &mut o {
            *quiet_since = Instant::now() - TYPING_GUARD * 2;
        }
        assert_eq!(o.key(Key::Enter, None, Mods::empty()), Outcome::Stay);
        assert_eq!(o.key(Key::Char('y'), Some("y"), Mods::empty()), Outcome::Accept(action));
        assert_eq!(o.key(Key::Escape, None, Mods::empty()), Outcome::Refuse(1));
    }

    #[test]
    fn user_dialogs_accept_enter() {
        let mut o = Overlay::confirm("t", vec![], paste(), false);
        assert_eq!(o.key(Key::Char('x'), Some("x"), Mods::empty()), Outcome::Stay);
        assert_eq!(o.key(Key::Enter, None, Mods::empty()), Outcome::Accept(paste()));
        assert_eq!(o.key(Key::Escape, None, Mods::empty()), Outcome::Close);
    }

    #[test]
    fn panels_fit_tiny_windows() {
        let colors = Colors::new(&aether_core::Palette::default());
        let long = vec!["word ".repeat(200)];
        for o in [
            Overlay::confirm("title", long, paste(), false),
            Overlay::Input { kind: InputKind::Preview, text: "x".repeat(300) },
            Overlay::text("t", "n", vec![span("y".repeat(500), Tone::Bad); 50]),
        ] {
            for (cols, rows) in [(1, 1), (5, 3), (30, 10), (200, 60)] {
                let (w, lines) = o.render(&colors, cols, rows);
                assert!(w <= cols.max(4) && lines.len() <= rows);
            }
        }
    }
}
