use crate::blocks::{Block, Blocks};
use crate::graphics::{Graphics, ImageDecoder};
use crate::modes::Modes;
use crate::parser::{Handler, Parser, Sequence};
use crate::search::Search;
use crate::selection::{Selection, SelectionKind};
use aether_core::{CursorShape, InputModes, Limits, Palette, Rgb, parse_color};
use aether_grid::{
    Attrs, BitSet, Cell, CellFlags, Grid, GridError, Interner, Position, Style, StyleId,
};
use aether_protocol::{ClipboardOp, DynamicColor, Osc, SemanticMark};
use aether_security::{Permission, Policy, clean_text, review_url};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Something the application may want to react to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Bell,
    Title(String),
    /// Local working directory, or `None` when it is on another host.
    Cwd(Option<PathBuf>),
    ClipboardWrite {
        text: String,
        ask: bool,
    },
    /// The program wants to read the clipboard. Answer with
    /// [`Terminal::send_clipboard`], and only if the user agrees.
    ClipboardRead {
        ask: bool,
    },
    /// The shell started a command. Only with shell integration.
    CommandStarted(String),
    CommandFinished {
        command: String,
        exit: Option<i32>,
        duration: Duration,
    },
}

pub struct TerminalOptions {
    pub cols: usize,
    pub rows: usize,
    pub limits: Limits,
    pub policy: Policy,
    pub palette: Palette,
    pub cursor_shape: CursorShape,
    pub cursor_blink: bool,
    /// This machine's name, to tell local from remote working directories.
    pub local_host: String,
    pub decoder: ImageDecoder,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Link {
    id: String,
    uri: Arc<str>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CursorState {
    pub row: usize,
    pub col: usize,
    /// The last column was just written; the next character wraps first.
    pub pending_wrap: bool,
    pub style: Style,
    style_id: StyleId,
    /// Background-only style used to fill erased cells, once it is needed.
    fill_id: Option<StyleId>,
    graphics_charset: [bool; 2],
    shifted: bool,
    origin: bool,
}

pub struct Terminal {
    parser: Parser,
    state: State,
}

/// Terminal state, separate from the parser so the parser can drive it.
pub(crate) struct State {
    pub limits: Limits,
    pub policy: Policy,
    pub palette: Palette,
    default_palette: Palette,
    local_host: String,
    primary: Grid,
    alt: Option<Grid>,
    pub alt_active: bool,
    pub styles: Interner<Style>,
    pub graphemes: Interner<Arc<str>>,
    links: Interner<Link>,
    /// Failed interns to wait for before collecting garbage again.
    gc_pause: usize,
    pub cursor: CursorState,
    saved: [CursorState; 2],
    /// Scroll region, `bottom` exclusive.
    pub top: usize,
    pub bottom: usize,
    tabs: Vec<bool>,
    pub modes: Modes,
    pub mouse: u16,
    pub kitty_keys: [Vec<u8>; 2],
    pub cursor_shape: CursorShape,
    default_shape: (CursorShape, bool),
    last_char: Option<char>,
    title: String,
    /// Titles saved by programs that change them for a while.
    title_stack: Vec<String>,
    replies: Vec<u8>,
    events: Vec<Event>,
    pub blocks: Blocks,
    pub graphics: Graphics,
    pub decoder: ImageDecoder,
    pub selection: Option<Selection>,
    pub search: Search,
    /// Absolute row at the top of a scrolled-back view; `None` follows output.
    pub view: Option<u64>,
    pub force_full: bool,
    /// Viewport top and screen start at the last draw.
    pub drawn: (u64, u64),
    sync_since: Option<Instant>,
    pub cell_px: (u16, u16),
}

const MAX_EVENTS: usize = 64;
const MAX_TITLES: usize = 8;
const MAX_PATH: usize = 4096;

impl Terminal {
    pub fn new(options: TerminalOptions) -> Result<Self, GridError> {
        let TerminalOptions { cols, rows, limits, policy, palette, .. } = options;
        let primary = Grid::new(cols, rows, &limits, limits.scrollback_rows)?;
        let mut styles = Interner::new(limits.max_styles.clamp(16, usize::from(u16::MAX)));
        styles.intern(&Style::default());
        let mut modes = Modes::default();
        modes.set(Modes::CURSOR_BLINK, options.cursor_blink);
        let state = State {
            primary,
            alt: None,
            alt_active: false,
            styles,
            graphemes: Interner::new(limits.max_graphemes.max(1)),
            links: Interner::new(limits.max_links.clamp(1, usize::from(u16::MAX) - 1)),
            gc_pause: 0,
            cursor: CursorState::default(),
            saved: Default::default(),
            top: 0,
            bottom: rows,
            tabs: default_tabs(cols),
            modes,
            mouse: 0,
            kitty_keys: Default::default(),
            cursor_shape: options.cursor_shape,
            default_shape: (options.cursor_shape, options.cursor_blink),
            last_char: None,
            title: String::new(),
            title_stack: Vec::new(),
            replies: Vec::new(),
            events: Vec::new(),
            blocks: Blocks::default(),
            graphics: Graphics::default(),
            decoder: options.decoder,
            selection: None,
            search: Search::default(),
            view: None,
            force_full: true,
            drawn: (0, 0),
            sync_since: None,
            cell_px: (8, 16),
            default_palette: palette.clone(),
            palette,
            local_host: options.local_host,
            limits,
            policy,
        };
        let parser = Parser::new(state.limits.max_osc_bytes, state.limits.max_apc_bytes);
        Ok(Self { parser, state })
    }

    /// Processes output from the shell.
    pub fn advance(&mut self, bytes: &[u8]) {
        self.parser.advance(bytes, &mut self.state);
    }

    /// Takes bytes that must be written back to the shell.
    pub fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.state.replies)
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.state.events)
    }

    pub fn size(&self) -> (usize, usize) {
        (self.state.grid().screen.cols(), self.state.grid().screen.rows())
    }

    /// Resizes to the nearest allowed size. On failure the old size stays.
    pub fn resize(
        &mut self,
        cols: usize,
        rows: usize,
        cell_px: (u16, u16),
    ) -> Result<(), GridError> {
        let cols = cols.clamp(2, self.state.limits.max_cols);
        let rows = rows.clamp(1, self.state.limits.max_rows);
        self.state.cell_px = cell_px;
        if self.size() == (cols, rows) {
            return Ok(());
        }
        self.state.resize(cols, rows)
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.state.default_palette = palette.clone();
        self.state.palette = palette;
        self.state.force_full = true;
    }

    /// Changes the cursor that programs get unless they ask for another.
    pub fn set_default_cursor(&mut self, shape: CursorShape, blink: bool) {
        let now = (self.state.cursor_shape, self.state.modes.contains(Modes::CURSOR_BLINK));
        let untouched = now == self.state.default_shape;
        self.state.default_shape = (shape, blink);
        if untouched {
            self.state.set_cursor_shape(0);
        }
    }

    pub fn set_policy(&mut self, policy: Policy) {
        self.state.policy = policy;
    }

    /// Answers an OSC 52 query. Call only after the user agreed.
    pub fn send_clipboard(&mut self, text: &str) {
        use base64::Engine as _;
        let data = base64::engine::general_purpose::STANDARD.encode(text);
        if data.len() <= self.state.limits.max_clipboard_bytes {
            self.state.replies.extend(format!("\x1b]52;c;{data}\x1b\\").into_bytes());
        }
    }

    pub fn input_modes(&self) -> InputModes {
        let s = &self.state;
        InputModes {
            app_cursor: s.modes.contains(Modes::APP_CURSOR),
            app_keypad: s.modes.contains(Modes::APP_KEYPAD),
            bracketed_paste: s.modes.contains(Modes::BRACKETED_PASTE),
            focus_events: s.modes.contains(Modes::FOCUS),
            alternate_scroll: s.modes.contains(Modes::ALT_SCROLL),
            alt_screen: s.alt_active,
            mouse: s.mouse,
            mouse_sgr: s.modes.contains(Modes::MOUSE_SGR),
            kitty_keys: s.kitty_keys[usize::from(s.alt_active)].last().copied().unwrap_or(0),
        }
    }

    /// When a synchronized update began, if one is open.
    pub fn sync_since(&self) -> Option<Instant> {
        self.state.sync_since
    }

    /// Ends a synchronized update that took too long.
    pub fn end_sync(&mut self) {
        self.state.modes.remove(Modes::SYNC);
        self.state.sync_since = None;
    }

    /// Scrolls the view; positive moves towards older output.
    pub fn scroll_view(&mut self, lines: isize) {
        let (start, base) = {
            let g = self.state.grid();
            (g.screen_start(), g.history.base())
        };
        let top = self.state.view.unwrap_or(start);
        let next = if lines >= 0 {
            top.saturating_sub(lines as u64)
        } else {
            top.saturating_add(lines.unsigned_abs() as u64)
        };
        let next = next.clamp(base, start);
        self.state.view = (next < start).then_some(next);
    }

    /// Shows the part that ends `offset` rows above the bottom.
    pub fn scroll_to(&mut self, offset: usize) {
        self.state.view = None;
        self.scroll_view(isize::try_from(offset).unwrap_or(isize::MAX));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.state.view = None;
    }

    /// Moves the view to the previous (`true`) or next prompt.
    pub fn scroll_to_prompt(&mut self, previous: bool) {
        let s = &mut self.state;
        if s.alt_active {
            return;
        }
        let start = s.primary.screen_start();
        let top = s.view.unwrap_or(start);
        let mut rows = s.blocks.list.iter().map(|b| b.prompt.row);
        let target = if previous { rows.rfind(|r| *r < top) } else { rows.find(|r| *r > top) };
        match target {
            Some(row) => s.view = (row < start).then_some(row),
            None if !previous => s.view = None,
            None => {}
        }
    }

    /// Converts a viewport cell to a buffer position.
    fn at(&self, col: usize, row: usize) -> Position {
        let grid = self.state.grid();
        let top = self.state.view.unwrap_or(grid.screen_start()).max(grid.history.base());
        let row = row.min(grid.screen.rows() - 1) as u64;
        Position { row: top + row, col: col.min(grid.screen.cols() - 1) }
    }

    pub fn select_start(&mut self, col: usize, row: usize, kind: SelectionKind) {
        let pos = self.at(col, row);
        self.state.selection = Some(Selection { anchor: pos, head: pos, kind });
        self.state.force_full = true;
    }

    pub fn select_to(&mut self, col: usize, row: usize) {
        let pos = self.at(col, row);
        if let Some(sel) = &mut self.state.selection
            && sel.head != pos
        {
            sel.head = pos;
            self.state.force_full = true;
        }
    }

    /// Selects the whole buffer, scrollback included.
    pub fn select_all(&mut self) {
        let grid = self.state.grid();
        let anchor = Position { row: grid.history.base(), col: 0 };
        let head = Position { row: grid.end() - 1, col: grid.screen.cols() - 1 };
        self.state.selection = Some(Selection { anchor, head, kind: SelectionKind::Char });
        self.state.force_full = true;
    }

    /// Extends the selection to a cell, or starts one there.
    pub fn select_extend(&mut self, col: usize, row: usize) {
        if self.state.selection.is_none() {
            self.select_start(col, row, SelectionKind::Char);
        }
        self.select_to(col, row);
    }

    /// The command that is running, if the shell reports commands.
    pub fn running_command(&self) -> Option<&str> {
        let block = self.state.blocks.list.back()?;
        (block.output.is_some() && block.end.is_none()).then_some(block.text.as_str())
    }

    pub fn clear_selection(&mut self) {
        self.state.force_full |= self.state.selection.take().is_some();
    }

    pub fn selection_text(&self) -> Option<String> {
        let (start, end) = self.state.selection_range()?;
        let text = self.state.text_between(start, end, self.state.limits.max_clipboard_bytes);
        (!text.is_empty()).then_some(text)
    }

    /// The link under a viewport cell: an OSC 8 target, or a plain web address.
    pub fn link_at(&self, col: usize, row: usize) -> Option<String> {
        let pos = self.at(col, row);
        let s = &self.state;
        let cell = *s.grid().row(pos.row)?.cells.get(pos.col)?;
        let style = s.styles.get(u32::from(cell.style))?;
        if style.link != 0 {
            return s.links.get(u32::from(style.link) - 1).map(|l| l.uri.to_string());
        }
        s.plain_url_at(pos)
    }

    pub fn blocks(&self) -> impl DoubleEndedIterator<Item = &Block> {
        self.state.blocks.list.iter()
    }

    /// Text typed at the current prompt, up to the cursor.
    pub fn current_input(&self) -> Option<String> {
        let s = &self.state;
        if s.alt_active {
            return None;
        }
        let block = s.blocks.list.back().filter(|b| b.output.is_none())?;
        let start = block.command?;
        let cursor = s.cursor_position();
        if cursor <= start {
            return (cursor == start).then(String::new);
        }
        let mut end = cursor;
        if !s.cursor.pending_wrap {
            if end.col == 0 {
                return None;
            }
            end.col -= 1;
        }
        let mut text = s.text_between(start, end, 4096);
        // `text_between` trims, but a space just typed still matters.
        let typed = (end.row - start.row) as usize * s.primary.screen.cols() + end.col + 1;
        let have = start.col + text.width();
        if !text.contains('\n') && typed > have {
            text.extend(std::iter::repeat_n(' ', typed - have));
        }
        Some(text)
    }

    /// The most recent finished command and its output, up to `max` bytes.
    pub fn last_command(&self, max: usize) -> Option<(String, Option<i32>, String)> {
        let s = &self.state;
        if s.alt_active {
            return None;
        }
        let block = s.blocks.list.iter().rev().find(|b| b.end.is_some())?;
        Some((block.text.clone(), block.exit, s.block_output(block, max)))
    }

    pub fn screen_text(&self) -> String {
        let g = self.state.grid();
        let last = Position { row: g.end() - 1, col: g.screen.cols() - 1 };
        let start = Position { row: g.screen_start(), col: 0 };
        self.state.text_between(start, last, 1 << 20)
    }

    pub fn history_len(&self) -> usize {
        self.state.primary.history.len()
    }

    /// Bytes reserved for cells in screens and scrollback.
    pub fn cell_memory(&self) -> usize {
        let grids = std::iter::once(&self.state.primary).chain(&self.state.alt);
        grids.map(|g| g.screen.cell_bytes() + g.history.allocated_bytes()).sum()
    }

    pub(crate) fn state_mut(&mut self) -> &mut State {
        &mut self.state
    }
}

fn default_tabs(cols: usize) -> Vec<bool> {
    (0..cols).map(|c| c > 0 && c % 8 == 0).collect()
}

/// Common characters that never join the one before them: East Asian text,
/// Greek, Cyrillic, box drawing, Braille, and the icons of prompt fonts.
fn stands_alone(c: char) -> bool {
    matches!(c, '\u{370}'..='\u{482}' | '\u{48a}'..='\u{52f}' | '\u{1e00}'..='\u{1fff}'
        | '\u{2500}'..='\u{25a9}' | '\u{2800}'..='\u{28ff}'
        | '\u{2e80}'..='\u{3029}' | '\u{3041}'..='\u{3098}' | '\u{309b}'..='\u{a4cf}'
        | '\u{ac00}'..='\u{d7a3}' | '\u{e000}'..='\u{f8ff}' | '\u{20000}'..='\u{3fffd}')
}

impl State {
    pub fn grid(&self) -> &Grid {
        match &self.alt {
            Some(alt) if self.alt_active => alt,
            _ => &self.primary,
        }
    }

    pub fn grid_mut(&mut self) -> &mut Grid {
        match &mut self.alt {
            Some(alt) if self.alt_active => alt,
            _ => &mut self.primary,
        }
    }

    pub fn cursor_position(&self) -> Position {
        Position { row: self.grid().screen_start() + self.cursor.row as u64, col: self.cursor.col }
    }

    pub fn reply(&mut self, bytes: &[u8]) {
        if self.replies.len() + bytes.len() <= self.limits.max_reply_bytes {
            self.replies.extend_from_slice(bytes);
        }
    }

    fn event(&mut self, event: Event) {
        let repeat = event == Event::Bell && self.events.contains(&Event::Bell);
        if self.events.len() < MAX_EVENTS && !repeat {
            self.events.push(event);
        }
    }

    // ---- interning ----

    fn collect_garbage(&mut self) {
        let mut styles = BitSet::new(self.styles.slots());
        let mut graphemes = BitSet::new(self.graphemes.slots());
        let mut mark = |c: Cell| {
            styles.insert(usize::from(c.style));
            if let Some(id) = c.cluster() {
                graphemes.insert(id as usize);
            }
        };
        self.primary.for_each_cell(&mut mark);
        if let Some(alt) = &self.alt {
            alt.for_each_cell(&mut mark);
        }
        for id in [0, self.cursor.style_id].into_iter().chain(self.cursor.fill_id) {
            styles.insert(usize::from(id));
        }
        self.styles.retain(&styles);
        self.graphemes.retain(&graphemes);

        let mut links = BitSet::new(self.links.slots());
        let held = self.saved.iter().map(|c| c.style.link).chain([self.cursor.style.link]);
        let used =
            (0..self.styles.slots()).filter_map(|i| self.styles.get(i as u32)).map(|s| s.link);
        for link in held.chain(used).filter(|l| *l != 0) {
            links.insert(usize::from(link) - 1);
        }
        self.links.retain(&links);
    }

    /// Runs `intern`, collecting garbage if the table is full. If the history
    /// holds most entries, its older half goes: new output should look right.
    /// If even that frees little, later failures skip the scan for a while so
    /// hostile output cannot force one per cell.
    fn intern_or_collect<T>(&mut self, intern: impl Fn(&mut Self) -> Option<T>) -> Option<T> {
        if let Some(v) = intern(self) {
            return Some(v);
        }
        if self.gc_pause > 0 {
            self.gc_pause -= 1;
            return None;
        }
        self.collect_garbage();
        let crowded =
            |s: &Self| s.styles.is_crowded() || s.graphemes.is_crowded() || s.links.is_crowded();
        if crowded(self) && !self.primary.history.is_empty() {
            self.primary.history.drop_older_half();
            self.history_dropped();
            self.collect_garbage();
        }
        if crowded(self) {
            self.gc_pause = 1024;
        }
        intern(self)
    }

    fn intern_style(&mut self, style: Style) -> StyleId {
        if style == Style::default() {
            return 0;
        }
        self.intern_or_collect(|s| s.styles.intern(&style)).map_or(0, |id| id as StyleId)
    }

    /// Must run after every change to `cursor.style`.
    pub fn style_changed(&mut self) {
        let style = self.cursor.style;
        self.cursor.style_id = self.intern_style(style);
        self.cursor.fill_id = None;
    }

    pub fn fill(&mut self) -> Cell {
        let id = self.cursor.fill_id.unwrap_or_else(|| {
            let bg = self.cursor.style.bg;
            self.intern_style(Style { bg, ..Style::default() })
        });
        self.cursor.fill_id = Some(id);
        Cell::blank(id)
    }

    // ---- cursor and scrolling ----

    pub fn goto(&mut self, row: usize, col: usize) {
        let (cols, rows) = (self.grid().screen.cols(), self.grid().screen.rows());
        let (min, max) = if self.cursor.origin { (self.top, self.bottom) } else { (0, rows) };
        self.cursor.row = row.saturating_add(min).min(max - 1);
        self.cursor.col = col.min(cols - 1);
        self.cursor.pending_wrap = false;
    }

    pub fn scroll_up(&mut self, top: usize, n: usize) {
        let (bottom, fill) = (self.bottom, self.fill());
        let Grid { screen, history, .. } = self.grid_mut();
        screen.scroll_up(top, bottom, n, fill, (top == 0).then_some(history));
        let base = self.grid().history.base();
        if !self.alt_active {
            self.blocks.evict_before(base);
        }
        let list = &mut self.graphics.placements[usize::from(self.alt_active)];
        if !list.is_empty() {
            list.retain(|p| p.pos.row + u64::from(p.rows) > base);
            self.force_full = true;
        }
    }

    /// Forgets what was attached to rows that have left the history.
    fn history_dropped(&mut self) {
        let base = self.primary.history.base();
        self.blocks.evict_before(base);
        self.graphics.placements[0].retain(|p| p.pos.row + u64::from(p.rows) > base);
        self.selection = self.selection.filter(|s| s.anchor.row.min(s.head.row) >= base);
        self.view = self.view.map(|view| view.max(base));
        self.search.invalidate();
        self.force_full = true;
    }

    pub fn scroll_down(&mut self, top: usize, n: usize) {
        let (bottom, fill) = (self.bottom, self.fill());
        self.grid_mut().screen.scroll_down(top, bottom, n, fill);
    }

    pub fn linefeed(&mut self) {
        self.cursor.pending_wrap = false;
        if self.cursor.row + 1 == self.bottom {
            self.scroll_up(self.top, 1);
        } else if self.cursor.row + 1 < self.grid().screen.rows() {
            self.cursor.row += 1;
        }
    }

    pub fn reverse_linefeed(&mut self) {
        self.cursor.pending_wrap = false;
        if self.cursor.row == self.top {
            self.scroll_down(self.top, 1);
        } else {
            self.cursor.row = self.cursor.row.saturating_sub(1);
        }
    }

    fn wrap(&mut self) {
        let row = self.cursor.row;
        self.grid_mut().screen.set_wrapped(row, true);
        self.linefeed();
        self.cursor.col = 0;
    }

    pub fn tab(&mut self, count: usize, backwards: bool) {
        let last = self.grid().screen.cols() - 1;
        for _ in 0..count.min(last + 1) {
            let col = self.cursor.col;
            let next = if backwards {
                (0..col).rev().find(|c| self.tabs[*c]).unwrap_or(0)
            } else {
                (col + 1..=last).find(|c| self.tabs[*c]).unwrap_or(last)
            };
            self.cursor.col = next;
        }
        self.cursor.pending_wrap = false;
    }

    pub fn clear_tabs(&mut self, all: bool) {
        if all {
            self.tabs.fill(false);
        } else {
            self.tabs[self.cursor.col] = false;
        }
    }

    pub fn save_cursor(&mut self) {
        self.saved[usize::from(self.alt_active)] = self.cursor.clone();
    }

    pub fn restore_cursor(&mut self) {
        let (cols, rows) = (self.grid().screen.cols(), self.grid().screen.rows());
        self.cursor = self.saved[usize::from(self.alt_active)].clone();
        self.cursor.row = self.cursor.row.min(rows - 1);
        self.cursor.col = self.cursor.col.min(cols - 1);
        self.modes.set(Modes::ORIGIN, self.cursor.origin);
        self.style_changed();
    }

    pub fn set_origin(&mut self, on: bool) {
        self.cursor.origin = on;
        self.goto(0, 0);
    }

    pub fn set_alt_screen(&mut self, on: bool, save: bool) {
        if on == self.alt_active {
            return;
        }
        if on {
            let (cols, rows) = (self.grid().screen.cols(), self.grid().screen.rows());
            let Ok(alt) = Grid::new(cols, rows, &self.limits, 0) else { return };
            if save {
                self.save_cursor();
            }
            self.alt = Some(alt);
            self.alt_active = true;
            self.kitty_keys[1].clear();
        } else {
            // Freed rather than kept: an idle shell should not pay for it.
            self.alt = None;
            self.alt_active = false;
            self.graphics.placements[1].clear();
            if save {
                self.restore_cursor();
            }
        }
        self.selection = None;
        self.search.invalidate();
        self.view = None;
        self.force_full = true;
    }

    pub fn set_mode_flag(&mut self, flag: Modes, on: bool) {
        // "Normal cursor" in the terminal's description ends with this being
        // turned off, which should mean the cursor that the user chose.
        let on = on || (flag == Modes::CURSOR_BLINK && self.default_shape.1);
        self.modes.set(flag, on);
        if flag == Modes::SYNC {
            self.sync_since = on.then(Instant::now);
        }
        if flag == Modes::REVERSE_SCREEN {
            self.force_full = true;
        }
        if flag == Modes::ORIGIN {
            self.set_origin(on);
        }
    }

    fn resize(&mut self, cols: usize, rows: usize) -> Result<(), GridError> {
        let pending = self.cursor.pending_wrap;
        let mut alt_row = self.cursor.row;
        if let Some(alt) = &mut self.alt {
            alt.resize_plain(cols, rows, &mut alt_row)?;
        }
        let main = if self.alt_active { &self.saved[0] } else { &self.cursor };
        let mut cursor = Position {
            row: self.primary.screen_start() + main.row as u64,
            // A pending wrap means the cursor is logically past the last column.
            col: main.col + usize::from(main.pending_wrap),
        };
        let mut tracked: Vec<&mut Position> =
            self.blocks.list.iter_mut().flat_map(Block::positions).collect();
        tracked.extend(self.graphics.placements[0].iter_mut().map(|p| &mut p.pos));
        self.primary.resize(cols, rows, &mut cursor, &mut tracked)?;
        self.blocks.evict_before(self.primary.history.base());

        let row = (cursor.row - self.primary.screen_start()) as usize;
        if self.alt_active {
            self.saved[0].row = row;
            self.saved[0].col = cursor.col;
            self.saved[0].pending_wrap = false;
            self.cursor.row = alt_row.min(rows - 1);
            self.cursor.col = self.cursor.col.min(cols - 1);
            self.cursor.pending_wrap = false;
        } else {
            self.cursor.row = row;
            self.cursor.col = cursor.col;
            self.cursor.pending_wrap = pending && cursor.col == cols - 1;
        }
        self.top = 0;
        self.bottom = rows;
        self.tabs = default_tabs(cols);
        self.selection = None;
        self.search.invalidate();
        self.view = None;
        self.force_full = true;
        Ok(())
    }

    pub fn soft_reset(&mut self) {
        let keep = self.modes & (Modes::SYNC | Modes::FOCUS | Modes::BRACKETED_PASTE);
        self.force_full |= self.modes.contains(Modes::REVERSE_SCREEN);
        self.modes = Modes::default() | keep;
        self.top = 0;
        self.bottom = self.grid().screen.rows();
        self.cursor.origin = false;
        self.cursor.graphics_charset = [false; 2];
        self.cursor.shifted = false;
        self.cursor.style = Style::default();
        self.style_changed();
        self.set_cursor_shape(0);
    }

    fn full_reset(&mut self) {
        self.set_alt_screen(false, false);
        self.modes = Modes::default();
        self.soft_reset();
        self.sync_since = None;
        self.mouse = 0;
        self.kitty_keys = Default::default();
        self.cursor = CursorState::default();
        self.saved = Default::default();
        self.palette = self.default_palette.clone();
        self.tabs = default_tabs(self.primary.screen.cols());
        self.blocks.list.clear();
        self.graphics.reset();
        self.selection = None;
        self.search.invalidate();
        self.view = None;
        self.erase_screen(2);
        self.erase_screen(3);
        self.force_full = true;
    }

    /// DECSCUSR: 0 default, then block, underline and bar, odd ones blinking.
    pub fn set_cursor_shape(&mut self, code: u16) {
        let (shape, blink) = match code {
            0 => self.default_shape,
            1 | 2 => (CursorShape::Block, code == 1),
            3 | 4 => (CursorShape::Underline, code == 3),
            5 | 6 => (CursorShape::Bar, code == 5),
            _ => return,
        };
        self.cursor_shape = shape;
        self.modes.set(Modes::CURSOR_BLINK, blink);
    }

    pub fn erase_screen(&mut self, what: u16) {
        let fill = self.fill();
        let (row, col) = (self.cursor.row, self.cursor.col);
        let (cols, rows) = (self.grid().screen.cols(), self.grid().screen.rows());
        let screen = &mut self.grid_mut().screen;
        match what {
            0 => {
                screen.erase(row, col, cols, fill);
                (row + 1..rows).for_each(|y| screen.erase(y, 0, cols, fill));
                self.clear_placements(row, rows);
                if !self.alt_active && self.blocks.list.back().is_some_and(|b| b.output.is_some()) {
                    // Programs clear by going home and erasing downwards. Shells
                    // also erase below the prompt while editing; that is the
                    // case excluded above.
                    let start = self.primary.screen_start();
                    let cursor = self.cursor_position();
                    let from = start + row as u64 + u64::from(col > 0);
                    self.blocks.erase(from, start + rows as u64, cursor);
                }
            }
            1 => {
                (0..row).for_each(|y| screen.erase(y, 0, cols, fill));
                screen.erase(row, 0, col + 1, fill);
                self.clear_placements(0, row + 1);
            }
            2 => {
                (0..rows).for_each(|y| screen.erase(y, 0, cols, fill));
                self.clear_placements(0, rows);
                if !self.alt_active {
                    let start = self.primary.screen_start();
                    let cursor = self.cursor_position();
                    self.blocks.erase(start, start + rows as u64, cursor);
                }
            }
            3 => {
                self.grid_mut().history.clear();
                self.view = None;
                self.force_full = true;
                if !self.alt_active {
                    self.blocks.evict_before(self.primary.history.base());
                }
            }
            _ => {}
        }
    }

    /// XTWINOPS 22 and 23: programs save the title and put it back later. The
    /// title stays here; it is never sent to the program.
    pub fn save_title(&mut self) {
        if self.title_stack.len() < MAX_TITLES {
            self.title_stack.push(self.title.clone());
        }
    }

    pub fn restore_title(&mut self) {
        if let Some(title) = self.title_stack.pop() {
            self.title = title;
            self.event(Event::Title(self.title.clone()));
        }
    }

    /// Repeats the last printed character.
    pub fn repeat(&mut self, count: usize) {
        let cells = self.grid().screen.cols() * self.grid().screen.rows();
        if let Some(c) = self.last_char {
            (0..count.min(cells)).for_each(|_| self.print(c));
        }
    }

    // ---- text ----

    fn put(&mut self, c: char, width: usize) {
        let cols = self.grid().screen.cols();
        let autowrap = self.modes.contains(Modes::AUTOWRAP);
        if self.cursor.pending_wrap {
            self.wrap();
        }
        if width == 2 && self.cursor.col + 1 >= cols {
            if autowrap {
                let (row, col, fill) = (self.cursor.row, self.cursor.col, self.fill());
                let screen = &mut self.grid_mut().screen;
                screen.split_wide(row, col);
                screen.row_mut(row)[col] = fill.with_flags(CellFlags::WIDE_PAD);
                self.wrap();
            } else {
                self.cursor.col = cols - 2;
            }
        }
        if self.modes.contains(Modes::INSERT) {
            self.insert_cells(width);
        }
        let (row, col, style) = (self.cursor.row, self.cursor.col, self.cursor.style_id);
        let screen = &mut self.grid_mut().screen;
        screen.split_wide(row, col);
        screen.split_wide(row, col + width);
        let cells = screen.row_mut(row);
        if width == 2 {
            cells[col] = Cell::new(c, style).with_flags(CellFlags::WIDE);
            cells[col + 1] = Cell::blank(style).with_flags(CellFlags::SPACER);
        } else {
            cells[col] = Cell::new(c, style);
        }
        self.advance_cursor(width);
    }

    fn advance_cursor(&mut self, width: usize) {
        let cols = self.grid().screen.cols();
        let next = self.cursor.col + width;
        if next >= cols {
            self.cursor.col = cols - 1;
            self.cursor.pending_wrap = self.modes.contains(Modes::AUTOWRAP);
            let row = self.cursor.row;
            self.grid_mut().screen.set_wrapped(row, false);
        } else {
            self.cursor.col = next;
        }
    }

    /// Joins `c` to the previous cell if together they form one grapheme.
    fn combine(&mut self, c: char) -> bool {
        let (row, cols) = (self.cursor.row, self.grid().screen.cols());
        let mut col = match (self.cursor.pending_wrap, self.cursor.col) {
            (true, col) => col,
            (false, 0) => return false,
            (false, col) => col - 1,
        };
        let cells = self.grid().screen.row(row);
        if cells[col].flags.contains(CellFlags::SPACER) && col > 0 {
            col -= 1;
        }
        let cell = cells[col];
        let mut text = match cell.cluster() {
            Some(id) => self.graphemes.get(id).map(|g| g.to_string()).unwrap_or_default(),
            None => cell.ch().map(String::from).unwrap_or_default(),
        };
        if text.is_empty() {
            return false;
        }
        text.push(c);
        if text.graphemes(true).nth(1).is_some() {
            return false;
        }
        if text.len() > self.limits.max_grapheme_bytes {
            return true;
        }
        let shared: Arc<str> = text.as_str().into();
        let Some(id) = self.intern_or_collect(|s| s.graphemes.intern(&shared)) else {
            return true;
        };
        let widen = text.width() >= 2
            && !cell.flags.contains(CellFlags::WIDE)
            && !self.cursor.pending_wrap
            && col + 1 < cols;
        let screen = &mut self.grid_mut().screen;
        if widen {
            screen.split_wide(row, col + 2);
        }
        let cells = screen.row_mut(row);
        cells[col].set_cluster(id);
        if widen {
            cells[col].flags |= CellFlags::WIDE;
            cells[col + 1] = Cell::blank(cell.style).with_flags(CellFlags::SPACER);
            self.advance_cursor(1);
        }
        true
    }

    pub fn insert_cells(&mut self, n: usize) {
        let (row, col, fill) = (self.cursor.row, self.cursor.col, self.fill());
        let screen = &mut self.grid_mut().screen;
        let cols = screen.cols();
        let n = n.min(cols - col);
        screen.split_wide(row, col);
        screen.split_wide(row, cols - n);
        let cells = screen.row_mut(row);
        cells.copy_within(col..cols - n, col + n);
        cells[col..col + n].fill(fill);
    }

    pub fn delete_cells(&mut self, n: usize) {
        let (row, col, fill) = (self.cursor.row, self.cursor.col, self.fill());
        let screen = &mut self.grid_mut().screen;
        let cols = screen.cols();
        let n = n.min(cols - col);
        screen.split_wide(row, col);
        screen.split_wide(row, col + n);
        let cells = screen.row_mut(row);
        cells.copy_within(col + n..cols, col);
        cells[cols - n..].fill(fill);
        screen.set_wrapped(row, false);
        self.cursor.pending_wrap = false;
    }

    // ---- links, blocks and OSC ----

    fn plain_url_at(&self, pos: Position) -> Option<String> {
        let grid = self.grid();
        let (mut first, mut last) = (pos.row, pos.row);
        let reach = 16;
        while pos.row - first < reach && first > 0 && grid.row(first - 1).is_some_and(|r| r.wrapped)
        {
            first -= 1;
        }
        while last - pos.row < reach && grid.row(last).is_some_and(|r| r.wrapped) {
            last += 1;
        }
        // One character per cell, so offsets and columns line up.
        let cols = grid.screen.cols();
        let mut text: Vec<char> = Vec::new();
        for abs in first..=last {
            let cells = grid.row(abs)?.cells;
            text.extend((0..cols).map(|x| cells.get(x).and_then(|c| c.ch()).unwrap_or(' ')));
        }
        let at = (pos.row - first) as usize * cols + pos.col;
        let stops = |c: char| c.is_whitespace() || c.is_control() || "\"'`<>│".contains(c);
        if text.get(at).is_none_or(|c| stops(*c)) {
            return None;
        }
        let start = text[..at].iter().rposition(|c| stops(*c)).map_or(0, |i| i + 1);
        let end = text[at..].iter().position(|c| stops(*c)).map_or(text.len(), |i| at + i);
        let word: String = text[start..end].iter().collect();
        let from = word.find("https://").or_else(|| word.find("http://"))?;
        let mut url = word[from..].trim_end_matches(['.', ',', ';', ':', '!', '?', ']', '}']);
        // Drop a closing parenthesis only if it was opened outside the address.
        while url.ends_with(')') && url.matches(')').count() > url.matches('(').count() {
            url = &url[..url.len() - 1];
        }
        let url_start = start + word[..from].chars().count();
        (url_start..url_start + url.chars().count()).contains(&at).then(|| url.to_owned())
    }

    /// The command line between the end of the prompt and the first output.
    fn command_text(&self, start: Position, mut end: Position) -> String {
        if end <= start {
            return String::new();
        }
        // Output starts at column 0 of the row after the command.
        if end.col == 0 {
            end = Position { row: end.row.saturating_sub(1), col: usize::MAX - 1 };
        } else {
            end.col -= 1;
        }
        clean_text(self.text_between(start, end, 4096).trim(), 4096)
    }

    fn block_output(&self, block: &Block, max: usize) -> String {
        let (Some(start), Some(end)) = (block.output, block.end) else { return String::new() };
        if end <= start {
            return String::new();
        }
        let end = match end.col {
            0 => Position { row: end.row.saturating_sub(1), col: usize::MAX - 1 },
            col => Position { row: end.row, col: col - 1 },
        };
        self.text_between(start, end, max)
    }

    fn semantic_mark(&mut self, mark: SemanticMark) {
        if self.alt_active {
            return;
        }
        let pos = self.cursor_position();
        match mark {
            SemanticMark::PromptStart => {
                // Left over from a program that crashed, a lost connection or
                // plain output. The shell turns on what it needs after this.
                self.modes.remove(Modes::BRACKETED_PASTE);
                self.mouse = 0;
                self.blocks.push(Block::new(pos), self.limits.max_blocks);
            }
            SemanticMark::CommandStart => {
                if let Some(b) = self.blocks.list.back_mut().filter(|b| b.output.is_none()) {
                    b.command = Some(pos);
                }
            }
            SemanticMark::OutputStart => {
                let start = self.blocks.list.back().and_then(|b| b.command);
                let text = start.map(|s| self.command_text(s, pos)).unwrap_or_default();
                if let Some(b) = self.blocks.list.back_mut().filter(|b| b.output.is_none()) {
                    b.text = text;
                    b.output = Some(pos);
                    b.started = Some(Instant::now());
                    let command = b.text.clone();
                    self.force_full = true;
                    self.event(Event::CommandStarted(command));
                }
            }
            SemanticMark::CommandEnd(exit) => {
                let Some(b) =
                    self.blocks.list.back_mut().filter(|b| b.output.is_some() && b.end.is_none())
                else {
                    return;
                };
                b.end = Some(pos);
                b.exit = exit;
                b.duration = b.started.map(|s| s.elapsed());
                let (command, duration) = (b.text.clone(), b.duration.unwrap_or_default());
                self.force_full = true;
                self.event(Event::CommandFinished { command, exit, duration });
            }
        }
    }

    fn set_link(&mut self, id: Option<&str>, uri: &str) {
        self.cursor.style.link = 0;
        if self.policy.hyperlinks && review_url(uri, self.limits.max_link_bytes).is_ok() {
            let id: String = id.unwrap_or_default().chars().take(64).collect();
            let link = Link { id, uri: uri.into() };
            if let Some(i) = self.intern_or_collect(|s| s.links.intern(&link)) {
                self.cursor.style.link = i as u16 + 1;
            }
        }
        self.style_changed();
    }

    fn color_slot(&mut self, which: DynamicColor) -> &mut Rgb {
        match which {
            DynamicColor::Foreground => &mut self.palette.foreground,
            DynamicColor::Background => &mut self.palette.background,
            DynamicColor::Cursor => &mut self.palette.cursor,
        }
    }

    fn handle_osc(&mut self, osc: Osc<'_>, bell: bool) {
        let end = if bell { "\x07" } else { "\x1b\\" };
        let spec =
            |c: Rgb| format!("rgb:{0:02x}{0:02x}/{1:02x}{1:02x}/{2:02x}{2:02x}", c.r, c.g, c.b);
        match osc {
            Osc::Title(text) if self.policy.set_title => {
                self.title = clean_text(text, self.limits.max_title_bytes);
                self.event(Event::Title(self.title.clone()));
            }
            Osc::Title(_) => {}
            Osc::Palette(list) => {
                for (i, value) in list {
                    match value {
                        Some(value) => {
                            if let Some(rgb) = parse_color(value) {
                                self.palette.indexed[usize::from(i)] = rgb;
                                self.force_full = true;
                            }
                        }
                        None => {
                            let color = spec(self.palette.indexed[usize::from(i)]);
                            self.reply(format!("\x1b]4;{i};{color}{end}").as_bytes());
                        }
                    }
                }
            }
            Osc::ResetPalette(list) => {
                if list.is_empty() {
                    self.palette.indexed = self.default_palette.indexed.clone();
                }
                for i in list {
                    self.palette.indexed[usize::from(i)] =
                        self.default_palette.indexed[usize::from(i)];
                }
                self.force_full = true;
            }
            Osc::Dynamic(list) => {
                for (which, value) in list {
                    match value {
                        Some(value) => {
                            if let Some(rgb) = parse_color(value) {
                                *self.color_slot(which) = rgb;
                                self.force_full = true;
                            }
                        }
                        None => {
                            let code = 10 + which as u8;
                            let color = spec(*self.color_slot(which));
                            self.reply(format!("\x1b]{code};{color}{end}").as_bytes());
                        }
                    }
                }
            }
            Osc::ResetDynamic(which) => {
                let defaults = &self.default_palette;
                let value = match which {
                    DynamicColor::Foreground => defaults.foreground,
                    DynamicColor::Background => defaults.background,
                    DynamicColor::Cursor => defaults.cursor,
                };
                *self.color_slot(which) = value;
                self.force_full = true;
            }
            Osc::Cwd { host, path } => {
                let short = |h: &str| h.split('.').next().unwrap_or("").to_ascii_lowercase();
                // Our shells always send a name. A path without one may come
                // from another host, and must not be taken for a local one.
                if host.is_empty() || path.len() > MAX_PATH {
                    return;
                }
                let local = short(&host) == short(&self.local_host);
                // `/C:/dir` is how Windows paths look in a file URL.
                let path = match path.as_bytes() {
                    [b'/', d, b':', ..] if d.is_ascii_alphabetic() => &path[1..],
                    _ => &path,
                };
                // Merely looking at a network path makes Windows log in there.
                if path.starts_with("//") || path.starts_with("\\\\") {
                    return;
                }
                self.event(Event::Cwd(local.then(|| PathBuf::from(path))));
            }
            Osc::LinkStart { id, uri } => self.set_link(id, uri),
            Osc::LinkEnd => {
                self.cursor.style.link = 0;
                self.style_changed();
            }
            Osc::Clipboard(ClipboardOp::Write(text)) => {
                let permission = self.policy.clipboard_write;
                if permission != Permission::Deny && text.len() <= self.limits.max_clipboard_bytes {
                    self.event(Event::ClipboardWrite { text, ask: permission == Permission::Ask });
                }
            }
            Osc::Clipboard(ClipboardOp::Query) => {
                let permission = self.policy.clipboard_read;
                if permission != Permission::Deny {
                    self.event(Event::ClipboardRead { ask: permission == Permission::Ask });
                }
            }
            Osc::Mark(mark) => self.semantic_mark(mark),
        }
    }
}

impl Handler for State {
    fn print(&mut self, c: char) {
        let mut c = c;
        if c.is_ascii() && self.cursor.graphics_charset[usize::from(self.cursor.shifted)] {
            c = line_drawing(c);
        }
        if c as u32 >= 0x300 && !stands_alone(c) && self.combine(c) {
            return;
        }
        match c.width() {
            None | Some(0) => {}
            Some(width) => {
                self.last_char = Some(c);
                self.put(c, width.min(2));
            }
        }
    }

    fn print_ascii(&mut self, mut text: &[u8]) {
        if self.cursor.graphics_charset[usize::from(self.cursor.shifted)]
            || self.modes.contains(Modes::INSERT)
        {
            text.iter().for_each(|b| self.print(char::from(*b)));
            return;
        }
        self.last_char = text.last().map(|b| char::from(*b)).or(self.last_char);
        while !text.is_empty() {
            if self.cursor.pending_wrap {
                self.wrap();
            }
            let (row, col, style) = (self.cursor.row, self.cursor.col, self.cursor.style_id);
            let screen = &mut self.grid_mut().screen;
            let n = text.len().min(screen.cols() - col);
            screen.split_wide(row, col);
            screen.split_wide(row, col + n);
            for (cell, b) in screen.row_mut(row)[col..col + n].iter_mut().zip(text) {
                *cell = Cell::new(char::from(*b), style);
            }
            self.advance_cursor(n);
            text = &text[n..];
        }
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => self.event(Event::Bell),
            0x08 => {
                self.cursor.col = self.cursor.col.saturating_sub(1);
                self.cursor.pending_wrap = false;
            }
            0x09 => self.tab(1, false),
            0x0a..=0x0c => {
                self.linefeed();
                if self.modes.contains(Modes::NEWLINE) {
                    self.cursor.col = 0;
                }
            }
            0x0d => {
                self.cursor.col = 0;
                self.cursor.pending_wrap = false;
            }
            0x0e => self.cursor.shifted = true,
            0x0f => self.cursor.shifted = false,
            _ => {}
        }
    }

    fn csi(&mut self, seq: &Sequence) {
        self.handle_csi(seq);
    }

    fn esc(&mut self, intermediate: u8, action: u8) {
        match (intermediate, action) {
            (0, b'7') => self.save_cursor(),
            (0, b'8') => self.restore_cursor(),
            (0, b'D') => self.linefeed(),
            (0, b'E') => {
                self.linefeed();
                self.cursor.col = 0;
            }
            (0, b'H') => {
                let col = self.cursor.col;
                self.tabs[col] = true;
            }
            (0, b'M') => self.reverse_linefeed(),
            (0, b'c') => self.full_reset(),
            (0, b'=') => self.modes.insert(Modes::APP_KEYPAD),
            (0, b'>') => self.modes.remove(Modes::APP_KEYPAD),
            (b'(' | b')', set) => {
                self.cursor.graphics_charset[usize::from(intermediate - b'(')] = set == b'0';
            }
            (b'#', b'8') => {
                let screen = &mut self.grid_mut().screen;
                (0..screen.rows()).for_each(|y| screen.row_mut(y).fill(Cell::new('E', 0)));
                self.top = 0;
                self.bottom = self.grid().screen.rows();
                self.goto(0, 0);
            }
            _ => {}
        }
    }

    fn osc(&mut self, data: &[u8], bell: bool) {
        if let Some(osc) = Osc::parse(data) {
            self.handle_osc(osc, bell);
        }
    }

    fn dcs(&mut self, seq: &Sequence, data: &[u8]) {
        match (seq.intermediate, seq.action) {
            (b'$', b'q') => self.report_setting(data),
            (b'+', b'q') => self.report_capabilities(data),
            _ => {}
        }
    }

    fn apc(&mut self, data: &[u8]) {
        if let Some(body) = data.strip_prefix(b"G") {
            self.graphics_command(body);
        }
    }
}

/// DEC Special Graphics.
fn line_drawing(c: char) -> char {
    const MAP: [char; 32] = [
        ' ', '◆', '▒', '␉', '␌', '␍', '␊', '°', '±', '␤', '␋', '┘', '┐', '┌', '└', '┼', '⎺', '⎻',
        '─', '⎼', '⎽', '├', '┤', '┴', '┬', '│', '≤', '≥', 'π', '≠', '£', '·',
    ];
    (c as usize).checked_sub(0x5f).and_then(|i| MAP.get(i)).copied().unwrap_or(c)
}

/// Underline attributes are mutually exclusive, so setting one clears the rest.
pub(crate) fn set_underline(style: &mut Style, kind: Attrs) {
    style.attrs.remove(Attrs::ANY_UNDERLINE);
    style.attrs.insert(kind);
}
