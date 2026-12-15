//! One window: its panes, dialogs, drawing and input.

use crate::app::{CloseTarget, Request, Shared, WinEvent, WinProxy};
use crate::chrome::{Style, TextGrid, blank_line, fit, put};
use crate::keymap::{Action, TAB_COLORS};
use crate::overlay::{InputKind, MenuItem, Outcome, Overlay, Pending, Span, Tone, span};
use crate::painter::{Painted, Painter};
use crate::pane::{Pane, palette};
use crate::workers::Job;
use aether_config::{OptionAsAlt, Renderer, THEMES, TabBar};
use aether_core::{BlockMark, CursorShape, ImagePlacement, Line, RFlags, Rgb};
use aether_input::{
    Key, KeyAction, KeyInput, Mods, MouseAction, MouseButton, encode_focus, encode_key,
    encode_mouse, encode_paste, mac_editing_key,
};
use aether_layout::{Axis, Divider, Layout, PaneId, Rect, Tab};
use aether_render::{BlockCursor, CellMetrics, Fonts, GridView, Item, RectFill, Scene};
use aether_security::{clean_text, review_paste, review_url};
use aether_session::{SessionEvent, Size};
use aether_vt::{Event, SelectionKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, ModifiersKeyState, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement as _;
use winit::window::{CursorIcon, UserAttentionType, Window, WindowId};

const BLINK: Duration = Duration::from_millis(530);
/// The cursor stops blinking when nothing is typed, so an idle window sleeps.
const BLINK_LIMIT: Duration = Duration::from_secs(10);
/// How long the window must be still before spare buffers are released.
const TRIM_AFTER: Duration = Duration::from_secs(1);
const MESSAGE_TIME: Duration = Duration::from_secs(6);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const CONCEAL_AFTER: Duration = Duration::from_secs(5);
/// When a tab in the background stops keeping a picture ready.
const SLEEP_AFTER: Duration = Duration::from_secs(10);
const DRAG_SCROLL: Duration = Duration::from_millis(40);

const TAB_BAR: u64 = 1;
const STATUS_BAR: u64 = 2;
const PANEL: u64 = 3;
const PREEDIT: u64 = 4;

pub struct View {
    pub window: Arc<Window>,
    pub painter: Painter,
    pub fonts: Fonts,
    scale: f64,
    /// Added to the configured font size by the zoom shortcuts.
    zoom: f32,
}

#[derive(Clone, Copy, Debug)]
struct Geometry {
    tab_bar: Option<Rect>,
    status: Rect,
    area: Rect,
    pad: u32,
    bar_pad: u32,
    gap: u32,
    cell: CellMetrics,
}

/// A part of the tab bar that reacts to the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabHit {
    Tab(usize),
    Close(usize),
    New,
    /// The arrow next to the plus, for a new tab with a theme.
    NewMenu,
}

/// What moves with the pointer while the button is down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    Tab(usize),
    Divider(Divider),
    /// The scroll bar of a pane.
    Scroll(PaneId),
}

#[derive(Default)]
struct Mouse {
    drag: Option<Drag>,
    position: PhysicalPosition<f64>,
    held: Option<MouseButton>,
    selecting: bool,
    /// When a selection past an edge scrolls on.
    scroll_at: Option<Instant>,
    last_click: Option<(Instant, usize, usize, u8)>,
    last_cell: Option<(PaneId, usize, usize)>,
    wheel: f64,
    /// The pane whose program got the button press. It gets the rest too, even
    /// if the pointer leaves the pane.
    captured: Option<PaneId>,
}

pub struct Win {
    pub view: View,
    pub panes: HashMap<PaneId, Pane>,
    pub layout: Option<Layout>,
    pub overlay: Option<Overlay>,
    pub tab_bar: TextGrid,
    tab_hits: Vec<(std::ops::Range<usize>, TabHit)>,
    bar_hover: Option<TabHit>,
    /// The first tab shown, if there are more than fit.
    first_tab: usize,
    /// Where the open dialog or menu was last drawn.
    panel_rect: Option<Rect>,
    pub status_bar: TextGrid,
    pub panel: TextGrid,
    preedit: String,
    preedit_grid: TextGrid,
    pub mods: ModifiersState,
    /// The Option key that is down types symbols instead of being Alt.
    option_types: bool,
    /// Value of `typed_at` when completions were asked for.
    completing: Option<Instant>,
    /// What the key for completions would send to a program.
    complete_key: Option<Vec<u8>>,
    /// The pane that was last told it has the focus.
    told_focus: Option<PaneId>,
    mouse: Mouse,
    pub focused: bool,
    occluded: bool,
    message: Option<(String, Tone, Instant)>,
    hover: Option<String>,
    blink_on: bool,
    blink_at: Instant,
    typed_at: Instant,
    pub painted: u64,
    /// When to give back memory that only drawing needs.
    trim_at: Option<Instant>,
    /// When to give back the picture of a window that cannot be seen.
    conceal_at: Option<Instant>,
}

impl Win {
    /// Opens a window with one shell in `cwd`. `at` is its position, if it
    /// should not be left to the system.
    pub fn new(
        cx: &mut Shared,
        event_loop: &ActiveEventLoop,
        cwd: Option<PathBuf>,
        at: Option<PhysicalPosition<i32>>,
    ) -> Result<Self, String> {
        let now = Instant::now();
        let mut message = None;
        let mut attributes = Window::default_attributes()
            .with_title("AetherTerm")
            .with_min_inner_size(LogicalSize::new(240.0, 120.0))
            .with_visible(false);
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowAttributesExtMacOS as _;
            attributes =
                attributes.with_option_as_alt(winit_option(cx.config.window.option_as_alt));
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = OptionAsAlt::None;
            // On macOS the icon comes from the application bundle.
            attributes = attributes.with_window_icon(icon());
        }
        if let Some(at) = at {
            attributes = attributes.with_position(at);
        }
        let window = event_loop.create_window(attributes).map_err(|e| e.to_string())?;
        #[cfg(target_os = "macos")]
        crate::macos::save_memory(&window);
        let window = Arc::new(window);
        let scale = window.scale_factor();
        let font = &cx.config.font;
        let (fonts, found) = Fonts::new(&font.family, ppem(font.size, scale), font.line_height)
            .map_err(|e| e.to_string())?;
        if !found {
            let text = format!("Font {:?} is not installed; using the default", font.family);
            message = Some((one_line(&text), Tone::Warn, now));
        }
        let mut fonts = fonts;
        fonts.set_ligatures(cx.config.font.ligatures);
        let m = fonts.metrics();
        let px = |points: f64| (points * scale).round() as u32;
        let pad = px(f64::from(cx.config.window.padding));
        let bars = if cx.config.window.tab_bar == TabBar::Always { 2 } else { 1 };
        let size = PhysicalSize::new(
            cx.config.window.columns as u32 * m.width + 2 * pad,
            cx.config.window.rows as u32 * m.height + pad + bars * (m.height + 2 * px(3.0)),
        );
        // Stay on the screen even with a big font.
        let limit = window.current_monitor().map(|m| m.size()).filter(|s| s.width > 0);
        let size = limit.map_or(size, |l| {
            PhysicalSize::new(
                size.width.min(l.width * 95 / 100),
                size.height.min(l.height * 85 / 100),
            )
        });
        let _ = window.request_inner_size(size);
        window.set_ime_allowed(true);
        window.set_cursor(CursorIcon::Text);
        let wanted = if cx.options.cpu { Renderer::Cpu } else { cx.config.window.renderer };
        let (painter, problem) = Painter::new(&window, wanted)?;
        if let Some(problem) = problem {
            let text = format!("Drawing without the GPU: {problem}");
            message = Some((one_line(&text), Tone::Warn, now));
        }
        window.set_visible(true);
        let mut win = Self {
            view: View { window, painter, fonts, scale, zoom: 0.0 },
            panes: HashMap::new(),
            layout: None,
            overlay: None,
            tab_bar: TextGrid::default(),
            tab_hits: Vec::new(),
            bar_hover: None,
            first_tab: 0,
            panel_rect: None,
            status_bar: TextGrid::default(),
            panel: TextGrid::default(),
            preedit: String::new(),
            preedit_grid: TextGrid::default(),
            mods: ModifiersState::empty(),
            option_types: false,
            completing: None,
            complete_key: None,
            told_focus: None,
            mouse: Mouse::default(),
            focused: true,
            occluded: false,
            message,
            hover: None,
            blink_on: true,
            blink_at: now,
            typed_at: now,
            painted: 0,
            trim_at: None,
            conceal_at: None,
        };
        let pane = win.spawn_pane(cx, cwd, None)?;
        win.layout = Some(Layout::new(pane));
        win.update_title();
        win.relayout(cx);
        Ok(win)
    }

    pub fn id(&self) -> WindowId {
        self.view.window.id()
    }

    /// Sends events from other threads back to this window.
    fn proxy(&self, cx: &Shared) -> WinProxy {
        WinProxy { proxy: cx.proxy.clone(), window: self.id() }
    }

    // ---- geometry ----

    fn geometry(&self, cx: &Shared) -> Geometry {
        let view = &self.view;
        let size = view.window.inner_size();
        let cell = view.fonts.metrics();
        let px = |points: f64| (points * view.scale).round() as u32;
        let bar_pad = px(3.0);
        let bar = cell.height + 2 * bar_pad;
        let tabs = self.layout.as_ref().map_or(0, |l| l.tabs().len());
        let shown = tabs > 1 || cx.config.window.tab_bar == TabBar::Always;
        let top = if shown { bar } else { 0 };
        let bottom = bar.min(size.height.saturating_sub(top));
        Geometry {
            tab_bar: shown.then_some(Rect { x: 0, y: 0, w: size.width, h: bar }),
            status: Rect { x: 0, y: size.height - bottom, w: size.width, h: bottom },
            area: Rect { x: 0, y: top, w: size.width, h: size.height.saturating_sub(top + bottom) },
            pad: px(f64::from(cx.config.window.padding)),
            bar_pad,
            gap: px(1.0).max(1),
            cell,
        }
    }

    fn visible(&self, cx: &Shared) -> Vec<(PaneId, Rect)> {
        let g = self.geometry(cx);
        let tab = self.layout.as_ref().and_then(|l| l.active());
        tab.map_or(Vec::new(), |tab| tab.layout(g.area, g.gap))
    }

    pub fn focused_pane(&self) -> Option<PaneId> {
        self.layout.as_ref()?.focus()
    }

    fn pane_size(g: &Geometry, rect: Rect) -> Size {
        let cells = |px: u32, pad: u32, cell: u32| (px.saturating_sub(pad) / cell.max(1)) as usize;
        Size {
            cols: cells(rect.w, 2 * g.pad, g.cell.width).max(2),
            rows: cells(rect.h, g.pad, g.cell.height).max(1),
            cell_px: (g.cell.width as u16, g.cell.height as u16),
        }
    }

    /// Gives visible panes their size. Hidden tabs are resized when shown.
    pub fn relayout(&mut self, cx: &mut Shared) {
        let g = self.geometry(cx);
        let visible = self.visible(cx);
        for (id, pane) in &mut self.panes {
            let place = visible.iter().find(|(p, _)| p == id);
            pane.seen(place.is_some());
            if let Some((_, rect)) = place {
                pane.session.resize(Self::pane_size(&g, *rect));
            }
        }
        self.redraw();
    }

    /// Takes over a changed setting.
    pub fn set_option_key(&mut self, setting: OptionAsAlt) {
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowExtMacOS as _;
            self.view.window.set_option_as_alt(winit_option(setting));
        }
        let _ = setting;
    }

    /// Brings the window to the front, even if it is minimised.
    pub fn raise(&self, cx: &Shared) {
        if cx.sandbox.is_none() {
            self.view.window.set_minimized(false);
            self.view.window.focus_window();
        }
    }

    pub fn redraw(&self) {
        // Drawing starts again when the window can be seen.
        if self.occluded {
            return;
        }
        self.view.window.request_redraw();
    }

    pub fn say(&mut self, text: impl Into<String>, tone: Tone) {
        self.message = Some((one_line(&text.into()), tone, Instant::now()));
        self.redraw();
    }

    // ---- panes ----

    fn spawn_pane(
        &mut self,
        cx: &mut Shared,
        cwd: Option<PathBuf>,
        theme: Option<u8>,
    ) -> Result<PaneId, String> {
        let g = self.geometry(cx);
        let id = cx.next_pane;
        // The final size is set by the next layout; start close to it.
        let size = Self::pane_size(&g, g.area);
        let pane = Pane::spawn(id, cx, cwd, theme, size).map_err(|e| e.to_string())?;
        cx.next_pane += 1;
        #[cfg(target_os = "macos")]
        crate::macos::watch(&pane.session);
        self.panes.insert(id, pane);
        self.refresh_git(cx, id);
        Ok(id)
    }

    /// Opens a shell in the focused pane's directory.
    fn spawn_beside(&mut self, cx: &mut Shared, theme: Option<u8>) -> Option<PaneId> {
        let cwd = self.focused().and_then(|p| p.cwd.clone());
        self.spawn_pane(cx, cwd, theme).map_err(|e| self.say(e, Tone::Bad)).ok()
    }

    /// Takes a pane away. The window is closed by the caller once it is empty.
    pub fn remove_pane(&mut self, cx: &mut Shared, id: PaneId) {
        let before = self.focused_pane();
        self.panes.remove(&id);
        // What is being dragged may have moved or gone.
        self.mouse.drag = None;
        if self.overlay.as_ref().is_some_and(|o| o.about() == Some(id)) {
            self.overlay = None;
        }
        if !self.layout.as_mut().is_some_and(|l| l.close(id)) {
            return;
        }
        if self.focused_pane() == before {
            // Something closed elsewhere: leave an open dialog alone.
            self.relayout(cx);
            self.redraw();
        } else {
            self.focus_changed(cx);
        }
    }

    pub fn focused(&self) -> Option<&Pane> {
        self.panes.get(&self.focused_pane()?)
    }

    fn send(&mut self, id: PaneId, bytes: &[u8]) {
        let Some(pane) = self.panes.get(&id).filter(|p| p.ended.is_none()) else { return };
        if pane.session.write(bytes).is_err() {
            self.say("The program is not reading input; nothing was sent", Tone::Warn);
        }
    }

    fn refresh_git(&mut self, cx: &mut Shared, id: PaneId) {
        #[cfg(feature = "git")]
        if cx.config.git.enabled
            && let Some(dir) = self.panes.get(&id).and_then(|p| p.cwd.clone())
        {
            cx.workers.send(Job::Git { pane: id, dir }, self.proxy(cx));
        }
        #[cfg(not(feature = "git"))]
        let _ = (cx, id);
    }

    // ---- configuration ----

    pub fn apply_font_size(&mut self, cx: &mut Shared) {
        let font = &cx.config.font;
        let view = &mut self.view;
        let size = (font.size + view.zoom).clamp(6.0, 72.0);
        view.fonts.resize(ppem(size, view.scale), font.line_height);
        self.relayout(cx);
    }

    // ---- actions ----

    pub fn act(&mut self, cx: &mut Shared, action: Action) {
        let g = self.geometry(cx);
        self.hover = None;
        let focus = self.focused_pane();
        let rows = self.focused().map_or(1, |p| p.frame.rows.max(2) as isize - 1);
        let on_terminal = |app: &Self, task: Box<dyn FnOnce(&mut aether_vt::Terminal) + Send>| {
            if let Some(pane) = app.focused() {
                pane.session.run(task);
            }
        };
        match action {
            Action::NewTab => self.new_tab(cx, None),
            Action::NewTabWithTheme(theme) => self.new_tab(cx, Some(theme)),
            Action::PickNewTabTheme | Action::PickTheme | Action::PickTabColor => {
                let at = self.menu_place(cx);
                let items = self.choices(cx, action);
                self.open(Overlay::Menu { items, selected: None, at });
            }
            Action::Theme(theme) => {
                let palette = palette(&cx.config, Some(theme));
                if let Some(pane) = focus.and_then(|id| self.panes.get_mut(&id)) {
                    pane.theme = Some(theme);
                    pane.session.run(move |t| t.set_palette(palette));
                }
            }
            Action::TabColor(color) => {
                if let Some(tab) = self.active_tab() {
                    tab.color = color;
                }
                self.redraw();
            }
            Action::RenameTab => {
                let name = self.active_tab().and_then(|t| t.name.clone()).unwrap_or_default();
                self.open(Overlay::Input { kind: InputKind::Rename, text: name });
            }
            Action::MoveTabLeft | Action::MoveTabRight => {
                if let Some(layout) = &mut self.layout {
                    let from = layout.active_index();
                    let to = if action == Action::MoveTabLeft {
                        from.checked_sub(1)
                    } else {
                        Some(from + 1)
                    };
                    if let Some(to) = to {
                        layout.move_tab(from, to);
                    }
                }
                self.redraw();
            }
            Action::SelectAll => on_terminal(self, Box::new(|t| t.select_all())),
            Action::CloseTab | Action::CloseOtherTabs => {
                if let Some(id) = focus {
                    cx.requests.push(Request::Close(if action == Action::CloseTab {
                        CloseTarget::Tab(id)
                    } else {
                        CloseTarget::OtherTabs(id)
                    }));
                }
            }
            Action::CloseWindow => {
                cx.requests.push(Request::Close(CloseTarget::Window(self.id())));
            }
            Action::SplitRight | Action::SplitDown => {
                let theme = self.focused().and_then(|p| p.theme);
                if let Some(id) = self.spawn_beside(cx, theme)
                    && let Some(layout) = &mut self.layout
                {
                    let right = action == Action::SplitRight;
                    layout.split(if right { Axis::Horizontal } else { Axis::Vertical }, id);
                    self.relayout(cx);
                }
            }
            Action::ClosePane => {
                if let Some(id) = focus {
                    cx.requests.push(Request::Close(CloseTarget::Pane(id)));
                }
            }
            Action::NextTab | Action::PreviousTab | Action::Tab(_) => {
                if let Some(layout) = &mut self.layout {
                    match action {
                        Action::Tab(n) => layout.select(usize::from(n) - 1),
                        _ => layout.cycle(action == Action::NextTab),
                    }
                }
                self.focus_changed(cx);
            }
            Action::Focus(dir) => {
                if let Some(layout) = &mut self.layout {
                    layout.focus_towards(dir, g.area, g.gap);
                }
                self.focus_changed(cx);
            }
            Action::Resize(dir) => {
                if let Some(layout) = &mut self.layout {
                    layout.resize(dir, 0.05);
                }
                self.relayout(cx);
            }
            Action::ZoomPane => {
                if let Some(layout) = &mut self.layout {
                    layout.toggle_zoom();
                }
                self.relayout(cx);
            }
            Action::Copy => {
                let proxy = self.proxy(cx);
                on_terminal(
                    self,
                    Box::new(move |t| proxy.send(WinEvent::Copied(t.selection_text()))),
                );
            }
            Action::CopyLastOutput => {
                let proxy = self.proxy(cx);
                on_terminal(
                    self,
                    Box::new(move |t| {
                        proxy.send(WinEvent::Copied(t.last_command(1 << 20).map(|(.., out)| out)));
                    }),
                );
            }
            Action::Paste => match cx.read_clipboard() {
                Some(text) => self.paste(cx, text),
                None => self.say("The clipboard holds no text", Tone::Muted),
            },
            Action::ClearScrollback => {
                on_terminal(self, Box::new(|t| t.advance(b"\x1b[3J")));
                if let (Some(id), Some(pane)) = (focus, self.focused())
                    && !pane.frame.modes.alt_screen
                {
                    self.send(id, b"\x0c");
                }
            }
            Action::FontBigger | Action::FontSmaller | Action::FontReset => {
                let base = cx.config.font.size;
                let view = &mut self.view;
                view.zoom = match action {
                    Action::FontBigger => (view.zoom + 1.0).min(72.0 - base),
                    Action::FontSmaller => (view.zoom - 1.0).max(6.0 - base),
                    _ => 0.0,
                };
                self.apply_font_size(cx);
            }
            Action::PageUp => on_terminal(self, Box::new(move |t| t.scroll_view(rows))),
            Action::PageDown => on_terminal(self, Box::new(move |t| t.scroll_view(-rows))),
            Action::ScrollToBottom => on_terminal(self, Box::new(|t| t.scroll_to_bottom())),
            Action::PreviousPrompt => on_terminal(self, Box::new(|t| t.scroll_to_prompt(true))),
            Action::NextPrompt => on_terminal(self, Box::new(|t| t.scroll_to_prompt(false))),
            Action::Complete => {
                if let Some(pane) = focus
                    && cx.config.autocomplete.enabled
                {
                    self.completing = Some(self.typed_at);
                    let proxy = self.proxy(cx);
                    on_terminal(
                        self,
                        Box::new(move |t| {
                            proxy.send(WinEvent::Typed { pane, line: t.current_input() });
                        }),
                    );
                }
            }
            Action::Preview => {
                if cfg!(feature = "preview") {
                    let proxy = self.proxy(cx);
                    on_terminal(
                        self,
                        Box::new(move |t| {
                            proxy.send(WinEvent::PreviewPath(t.selection_text()));
                        }),
                    );
                } else {
                    self.say("This build has no file previews", Tone::Muted);
                }
            }
            Action::AskAi => self.open_ai(cx),
            Action::GitStatus => self.open_git(cx),
            Action::ReloadConfig => cx.requests.push(Request::Reload),
            Action::Settings => {
                if let Err(e) = cx.edit_config() {
                    self.say(e, Tone::Bad);
                }
            }
            Action::Help => {
                let lines = cx
                    .keymap
                    .describe()
                    .into_iter()
                    .map(|(keys, text)| {
                        vec![(format!("{keys:<24}"), Tone::Accent), (text.into(), Tone::Normal)]
                    })
                    .collect();
                self.open(Overlay::text("Shortcuts", "", lines));
            }
            Action::Minimize => {
                self.view.window.set_minimized(true);
            }
            Action::Hide => cx.requests.push(Request::Hide),
            Action::NewWindow => {
                let cwd = self.focused().and_then(|p| p.cwd.clone());
                cx.requests.push(Request::NewWindow { cwd });
            }
            Action::NextWindow => cx.requests.push(Request::NextWindow(self.id())),
            Action::Search => {
                if let Some(pane) = focus {
                    self.open(Overlay::Search { pane, text: String::new(), status: None });
                }
            }
            Action::Quit => cx.requests.push(Request::Close(CloseTarget::Everything)),
        }
    }

    fn new_tab(&mut self, cx: &mut Shared, theme: Option<u8>) {
        if let Some(id) = self.spawn_beside(cx, theme) {
            match &mut self.layout {
                Some(layout) => layout.add_tab(id),
                None => self.layout = Some(Layout::new(id)),
            }
            self.focus_changed(cx);
        }
    }

    fn active_tab(&mut self) -> Option<&mut Tab> {
        self.layout.as_mut()?.active_mut()
    }

    /// Where to open a menu that was not asked for with the mouse.
    fn menu_place(&self, cx: &Shared) -> (u32, u32) {
        match &self.overlay {
            // Replacing a menu: stay where it was.
            Some(Overlay::Menu { at, .. }) => *at,
            _ => {
                let g = self.geometry(cx);
                (g.area.x + g.pad + g.cell.width, g.area.y + g.pad)
            }
        }
    }

    /// The entries of a list of colours or themes.
    fn choices(&self, cx: &Shared, action: Action) -> Vec<MenuItem> {
        let colors = cx.colors;
        if action == Action::PickTabColor {
            let item = |(i, (_, hex)): (usize, &(&str, u32))| {
                let color = if i == 0 { colors.bar } else { Rgb::hex(*hex) };
                MenuItem::new(Action::TabColor(i as u8), &cx.keymap).with_sample(color, color)
            };
            return TAB_COLORS.iter().enumerate().map(item).collect();
        }
        let make =
            if action == Action::PickTheme { Action::Theme } else { Action::NewTabWithTheme };
        let item = |(i, theme): (usize, &aether_config::NamedTheme)| {
            let (fg, bg) = (Rgb::hex(theme.foreground), Rgb::hex(theme.background));
            MenuItem::new(make(i as u8), &cx.keymap).with_sample(fg, bg)
        };
        THEMES.iter().enumerate().map(item).collect()
    }

    /// Opens the menu for a tab or for a pane at the pointer.
    fn context_menu(&mut self, cx: &Shared, for_tab: bool) {
        let line = None;
        let entries: &[Option<Action>] = if for_tab {
            &[
                Some(Action::NewTab),
                Some(Action::PickNewTabTheme),
                line,
                Some(Action::RenameTab),
                Some(Action::PickTabColor),
                Some(Action::PickTheme),
                line,
                Some(Action::MoveTabLeft),
                Some(Action::MoveTabRight),
                line,
                Some(Action::CloseTab),
                Some(Action::CloseOtherTabs),
            ]
        } else {
            &[
                Some(Action::Copy),
                Some(Action::Paste),
                Some(Action::SelectAll),
                line,
                Some(Action::Search),
                Some(Action::CopyLastOutput),
                Some(Action::ClearScrollback),
                line,
                Some(Action::SplitRight),
                Some(Action::SplitDown),
                Some(Action::PickTheme),
                line,
                Some(Action::ClosePane),
            ]
        };
        let item =
            |a: &Option<Action>| a.map_or(MenuItem::line(), |a| MenuItem::new(a, &cx.keymap));
        let items = entries.iter().map(item).collect();
        let PhysicalPosition { x, y } = self.mouse.position;
        self.open(Overlay::Menu { items, selected: None, at: (x as u32, y as u32) });
    }

    /// Runs a search on the terminal and shows the result in the search bar.
    fn ask_search(
        &mut self,
        cx: &Shared,
        pane: PaneId,
        run: impl FnOnce(&mut aether_vt::Terminal) -> aether_vt::SearchStatus + Send + 'static,
    ) {
        if let Some(p) = self.panes.get(&pane) {
            let proxy = self.proxy(cx);
            p.session.run(move |t| proxy.send(WinEvent::Found { pane, status: run(t) }));
        }
    }

    /// Closes the dialog, if any, and cleans up after it.
    fn dismiss(&mut self) {
        if let Some(Overlay::Search { pane, .. }) = self.overlay.take()
            && let Some(pane) = self.panes.get(&pane)
        {
            pane.session.run(|t| t.clear_search());
        }
    }

    pub fn open(&mut self, overlay: Overlay) {
        self.dismiss();
        self.panel_rect = None;
        self.overlay = Some(overlay);
        self.redraw();
    }

    /// Tells programs that asked for it when their pane gets or loses the focus.
    fn tell_focus(&mut self, window_focused: bool) {
        let now = self.focused_pane().filter(|_| window_focused);
        if now == self.told_focus {
            return;
        }
        for (id, focused) in [(self.told_focus, false), (now, true)] {
            if let Some(id) = id
                && let Some(pane) = self.panes.get(&id)
                && let Some(bytes) = encode_focus(focused, &pane.frame.modes)
            {
                self.send(id, bytes);
            }
        }
        self.told_focus = now;
    }

    fn focus_changed(&mut self, cx: &mut Shared) {
        if let Some(pane) = self.focused_pane().and_then(|id| self.panes.get_mut(&id)) {
            pane.bell = false;
        }
        self.dismiss();
        self.hover = None;
        self.mouse.selecting = false;
        self.tell_focus(self.focused);
        self.update_title();
        self.relayout(cx);
    }

    fn open_ai(&mut self, cx: &mut Shared) {
        #[cfg(feature = "ai")]
        {
            if !cx.config.ai.enabled {
                return self.say(
                    "AI assistance is off. Set enabled = true under [ai] in the configuration",
                    Tone::Muted,
                );
            }
            self.open(Overlay::Input { kind: InputKind::Ai, text: String::new() });
        }
        #[cfg(not(feature = "ai"))]
        {
            let _ = cx;
            self.say("This build has no AI assistance", Tone::Muted);
        }
    }

    fn open_git(&mut self, cx: &mut Shared) {
        #[cfg(feature = "git")]
        {
            if let Some(id) = self.focused_pane() {
                self.refresh_git(cx, id);
            }
            let Some(status) = self.focused().and_then(|p| p.git.clone()) else {
                return self.say("Not inside a Git repository", Tone::Muted);
            };
            let title = format!(
                "{} on {}",
                short_path(&status.root),
                status.branch.as_deref().map_or("a detached commit".into(), |b| clean_text(b, 100))
            );
            let mut lines: Vec<Vec<Span>> = Vec::new();
            if status.is_clean() {
                lines.push(span("Nothing to commit", Tone::Good));
            }
            for change in &status.changes {
                let [index, tree] = change.state;
                let state = |c: char| if c == '.' { ' ' } else { c }.to_string();
                lines.push(vec![
                    (state(index), Tone::Good),
                    (state(tree) + "  ", Tone::Bad),
                    (clean_text(&change.path, 400), Tone::Normal),
                ]);
            }
            let total = status.staged + status.modified + status.untracked + status.conflicts;
            if total > status.changes.len() && status.changes.len() == aether_git::MAX_CHANGES {
                lines.push(span("More changes are not listed", Tone::Muted));
            }
            lines.push(Vec::new());
            lines.push(span("Recent commits", Tone::Heading));
            lines.extend(status.log.iter().map(|l| span(clean_text(l, 400), Tone::Muted)));
            self.open(Overlay::text(title, "", lines));
        }
        #[cfg(not(feature = "git"))]
        {
            let _ = cx;
            self.say("This build has no Git support", Tone::Muted);
        }
    }

    // ---- clipboard and links ----

    pub fn paste(&mut self, cx: &mut Shared, text: String) {
        let Some(id) = self.focused_pane() else { return };
        let Some(pane) = self.panes.get(&id) else { return };
        let review = review_paste(&text, pane.frame.modes.bracketed_paste);
        if !cx.config.security.confirm_paste || !review.needs_confirmation() {
            return self.paste_now(id, &text);
        }
        let mut body = Vec::new();
        if review.runs_immediately {
            body.push(format!("{} lines. The shell will run them as they arrive.", review.lines));
        }
        if review.control_chars > 0 {
            body.push(format!(
                "{} hidden control characters will be removed.",
                review.control_chars
            ));
        }
        body.push(String::new());
        body.extend(excerpt(&text));
        let action = Pending::Paste { pane: id, text };
        self.open(Overlay::confirm("Paste this?", body, action, false));
    }

    fn paste_now(&mut self, id: PaneId, text: &str) {
        let Some(pane) = self.panes.get(&id) else { return };
        let bytes = encode_paste(text, pane.frame.modes.bracketed_paste);
        pane.session.run(|t| t.scroll_to_bottom());
        self.send(id, &bytes);
    }

    fn open_link(&mut self, cx: &mut Shared, url: &str) {
        match review_url(url, cx.config.limits().max_link_bytes) {
            Err(_) => self.say("This link cannot be opened safely", Tone::Warn),
            Ok(review) => match review.warning {
                Some(warning) => {
                    let body = vec![warning.into(), String::new(), review.url.clone()];
                    let action = Pending::OpenUrl(review.url);
                    self.open(Overlay::confirm("Open this link?", body, action, false));
                }
                None => self.launch(cx, &review.url),
            },
        }
    }

    fn launch(&mut self, cx: &mut Shared, url: &str) {
        if let Err(e) = cx.launch(url) {
            self.say(format!("could not open the link: {e}"), Tone::Bad);
        }
    }

    fn accept(&mut self, cx: &mut Shared, pending: Pending) {
        match pending {
            Pending::Paste { pane, text } => self.paste_now(pane, &text),
            Pending::ClipboardWrite { text, .. } => {
                if cx.write_clipboard(text) {
                    self.say("Clipboard updated", Tone::Good);
                }
            }
            Pending::ClipboardRead { pane } => {
                if let Some(text) = cx.read_clipboard()
                    && let Some(pane) = self.panes.get(&pane)
                {
                    pane.session.run(move |t| t.send_clipboard(&text));
                }
            }
            Pending::OpenUrl(url) => self.launch(cx, &url),
            Pending::Close(target) => cx.requests.push(Request::CloseNow(target)),
        }
    }

    // ---- keyboard ----

    pub fn key(&mut self, cx: &mut Shared, input: KeyInput<'_>) {
        let pressed = input.action != KeyAction::Release;
        if pressed {
            self.typed_at = Instant::now();
            self.blink_on = true;
            self.blink_at = self.typed_at + BLINK;
        }
        if let Some(overlay) = &mut self.overlay {
            if !pressed {
                return;
            }
            // Shortcuts are off in dialogs, but pasting into a field works.
            let paste = cx.keymap.get(input.mods, input.key) == Some(Action::Paste);
            if paste && overlay.has_text() {
                return self.paste_into_dialog(cx);
            }
            let outcome = overlay.key(input.key, input.text, input.mods);
            self.redraw();
            if outcome != Outcome::PassThrough {
                return self.overlay_outcome(cx, outcome);
            }
            self.dismiss();
        }
        let action = cx.keymap.get(input.mods, input.key);
        // Without completion its key belongs to the program.
        let action = action.filter(|a| *a != Action::Complete || cx.config.autocomplete.enabled);
        if pressed && let Some(action) = action {
            self.complete_key = self.focused().and_then(|p| encode_key(&input, &p.frame.modes));
            return self.act(cx, action);
        }
        let Some(id) = self.focused_pane() else { return };
        let Some(pane) = self.panes.get(&id) else { return };
        if pane.ended.is_some() {
            if pressed && input.key == Key::Enter {
                cx.requests.push(Request::CloseNow(CloseTarget::Pane(id)));
            }
            return;
        }
        let editing =
            mac_editing_key(&input, &pane.frame.modes).filter(|_| cfg!(target_os = "macos"));
        if let Some(bytes) =
            editing.map(<[u8]>::to_vec).or_else(|| encode_key(&input, &pane.frame.modes))
        {
            if pressed {
                pane.session.run(|t| {
                    t.scroll_to_bottom();
                    t.clear_selection();
                });
            }
            self.send(id, &bytes);
        }
    }

    fn paste_into_dialog(&mut self, cx: &mut Shared) {
        let text = cx.read_clipboard().unwrap_or_default();
        if let Some(overlay) = &mut self.overlay {
            let outcome = overlay.insert(text.lines().next().unwrap_or_default());
            self.redraw();
            self.overlay_outcome(cx, outcome);
        }
    }

    /// Carries out a choice from the menu bar, which works with dialogs open.
    #[cfg(target_os = "macos")]
    pub fn command(&mut self, cx: &mut Shared, action: Action) {
        self.complete_key = None;
        // Cmd+G means "next match" while searching.
        if let (Action::GitStatus, Some(Overlay::Search { pane, .. })) = (action, &self.overlay) {
            let pane = *pane;
            return self.overlay_outcome(cx, Outcome::SearchStep { pane, older: true });
        }
        match action {
            Action::Paste if self.overlay.as_ref().is_some_and(Overlay::has_text) => {
                return self.paste_into_dialog(cx);
            }
            Action::NewTab | Action::SplitRight | Action::SplitDown | Action::ClosePane => {
                self.dismiss();
            }
            _ => {}
        }
        self.act(cx, action);
    }

    fn overlay_outcome(&mut self, cx: &mut Shared, outcome: Outcome) {
        match outcome {
            Outcome::Stay | Outcome::PassThrough => {}
            Outcome::Close => self.dismiss(),
            Outcome::Act(action) => {
                // Lists that follow a menu open in its place.
                let next = matches!(
                    action,
                    Action::PickTabColor | Action::PickTheme | Action::PickNewTabTheme
                );
                if !next {
                    self.dismiss();
                }
                self.act(cx, action);
            }
            Outcome::Search(pane, text) => {
                self.ask_search(cx, pane, move |t| t.search(&text));
            }
            Outcome::SearchStep { pane, older } => {
                self.ask_search(cx, pane, move |t| t.search_step(older));
            }
            Outcome::Accept(pending) => {
                self.dismiss();
                self.accept(cx, pending);
            }
            Outcome::Refuse(pane) => {
                self.dismiss();
                if let Some(pane) = self.panes.get_mut(&pane) {
                    pane.clipboard_refused = true;
                }
                self.say("Denied. This pane will not ask again", Tone::Muted);
            }
            Outcome::Insert(pane, text) => {
                self.dismiss();
                // Cleaned like a paste, and never with a newline: the user runs it.
                let bytes = encode_paste(&text.replace(['\n', '\r'], " "), false);
                self.send(pane, &bytes);
            }
            Outcome::Submit(InputKind::Rename, text) => {
                self.dismiss();
                if let Some(tab) = self.active_tab() {
                    tab.name = Some(clean_text(text.trim(), 80)).filter(|t| !t.is_empty());
                }
                self.update_title();
            }
            Outcome::Submit(InputKind::Preview, text) => {
                self.dismiss();
                self.preview(cx, &text);
            }
            #[cfg(feature = "ai")]
            Outcome::Submit(InputKind::Ai, question) => {
                self.dismiss();
                if let Some(id) = self.focused_pane()
                    && let Some(pane) = self.panes.get(&id)
                {
                    let proxy = self.proxy(cx);
                    pane.session.run(move |t| {
                        let last = t.last_command(32 << 10);
                        proxy.send(WinEvent::AiContext { pane: id, question, last });
                    });
                }
            }
            #[cfg(feature = "ai")]
            Outcome::SendAi => {
                if let Some(Overlay::AiReview { request, .. }) = self.overlay.take() {
                    cx.ai_requests += 1;
                    let (id, pane) = (cx.ai_requests, request.pane);
                    let prompt = request.prompt();
                    crate::workers::ask_ai(request.client, prompt, id, self.proxy(cx));
                    self.open(Overlay::AiWaiting { id, pane });
                }
            }
        }
    }

    fn preview(&mut self, cx: &mut Shared, text: &str) {
        #[cfg(feature = "preview")]
        {
            let text = text.trim();
            if text.is_empty() {
                return;
            }
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let path = match (text.strip_prefix("~/"), home) {
                (Some(rest), Some(home)) => home.join(rest),
                _ => {
                    let cwd = self.focused().and_then(|p| p.cwd.clone()).unwrap_or_default();
                    cwd.join(text)
                }
            };
            cx.workers.send(Job::Preview { path, limits: cx.config.limits() }, self.proxy(cx));
        }
        #[cfg(not(feature = "preview"))]
        let _ = (cx, text);
    }

    /// Text that did not come from a single key: input methods and dead keys.
    fn text_typed(&mut self, cx: &mut Shared, text: &str) {
        self.typed_at = Instant::now();
        if let Some(overlay) = &mut self.overlay {
            if overlay.has_text() {
                let outcome = overlay.insert(text);
                self.redraw();
                return self.overlay_outcome(cx, outcome);
            }
            if !overlay.is_passive() {
                return;
            }
            self.dismiss();
        }
        let Some(id) = self.focused_pane() else { return };
        let Some(pane) = self.panes.get(&id).filter(|p| p.ended.is_none()) else { return };
        pane.session.run(|t| {
            t.scroll_to_bottom();
            t.clear_selection();
        });
        self.send(id, text.as_bytes());
        self.redraw();
    }

    fn key_event(&mut self, cx: &mut Shared, event: &KeyEvent) {
        if !self.preedit.is_empty() {
            return;
        }
        let mut mods = Mods::empty();
        for (on, flag) in [
            (self.mods.shift_key(), Mods::SHIFT),
            (self.mods.alt_key(), Mods::ALT),
            (self.mods.control_key(), Mods::CTRL),
            (self.mods.super_key(), Mods::SUPER),
        ] {
            mods.set(flag, on);
        }
        let Some(mut key) = translate(event, mods) else {
            // Keys such as dead-key results that only produce text.
            if event.state == ElementState::Pressed
                && let Some(text) = &event.text
            {
                self.text_typed(cx, text);
            }
            return;
        };
        // Some layouts type digits with Shift; shortcuts go by position there.
        if cx.keymap.get(mods, key).is_none()
            && let Some(digit) = digit_key(event.physical_key).map(Key::Char)
            && cx.keymap.get(mods, digit).is_some()
        {
            key = digit;
        }
        // An Option key that is not Alt types symbols, some of them ASCII: "@"
        // is Option+L on a German keyboard.
        if self.option_types
            && matches!(key, Key::Char(_))
            && !mods.intersects(Mods::CTRL | Mods::SUPER)
            && cx.keymap.get(mods, key).is_none()
        {
            mods.remove(Mods::ALT);
        }
        let action = match (event.state, event.repeat) {
            (ElementState::Released, _) => KeyAction::Release,
            (_, true) => KeyAction::Repeat,
            _ => KeyAction::Press,
        };
        self.key(cx, KeyInput { key, text: event.text.as_deref(), mods, action });
    }

    // ---- mouse ----

    /// The pane under the pointer and the cell inside it.
    fn cell_at(
        &self,
        cx: &Shared,
        position: PhysicalPosition<f64>,
    ) -> Option<(PaneId, usize, usize)> {
        let g = self.geometry(cx);
        let (id, rect) =
            self.visible(cx).into_iter().find(|(_, r)| r.contains(position.x, position.y))?;
        Some((id, self.column(&g, rect, position.x), self.row(&g, rect, position.y)))
    }

    /// The middle of a cell in the focused pane, for the self-test.
    pub fn cell_position(
        &self,
        cx: &Shared,
        col: usize,
        row: usize,
    ) -> Option<PhysicalPosition<f64>> {
        let (g, focus) = (self.geometry(cx), self.focused_pane()?);
        let (_, rect) = self.visible(cx).into_iter().find(|(id, _)| *id == focus)?;
        let x = f64::from(rect.x + g.pad) + (col as f64 + 0.5) * f64::from(g.cell.width);
        let y = f64::from(rect.y + g.pad / 2) + (row as f64 + 0.5) * f64::from(g.cell.height);
        Some(PhysicalPosition::new(x, y))
    }

    fn column(&self, g: &Geometry, rect: Rect, x: f64) -> usize {
        ((x - f64::from(rect.x + g.pad)) / f64::from(g.cell.width)).max(0.0) as usize
    }

    fn row(&self, g: &Geometry, rect: Rect, y: f64) -> usize {
        ((y - f64::from(rect.y + g.pad / 2)) / f64::from(g.cell.height)).max(0.0) as usize
    }

    fn input_mods(&self) -> Mods {
        let mut mods = Mods::empty();
        mods.set(Mods::SHIFT, self.mods.shift_key());
        mods.set(Mods::ALT, self.mods.alt_key());
        mods.set(Mods::CTRL, self.mods.control_key());
        mods
    }

    fn link_modifier(&self) -> bool {
        if cfg!(target_os = "macos") { self.mods.super_key() } else { self.mods.control_key() }
    }

    pub fn mouse_moved(&mut self, cx: &mut Shared, position: PhysicalPosition<f64>) {
        self.mouse.position = position;
        if let Some(drag) = self.mouse.drag {
            return self.drag(cx, drag, position);
        }
        if let Some(id) = self.mouse.captured {
            return self.report_mouse(cx, id, self.mouse.held, MouseAction::Move);
        }
        let line = self.panel_cell(cx, position).map(|(line, _)| line);
        if self.overlay.as_mut().is_some_and(|o| o.hover(line)) {
            self.redraw();
        }
        if self.overlay.as_ref().is_some_and(Overlay::blocks_mouse) {
            return self.set_pointer(CursorIcon::Default);
        }
        if self.mouse.selecting {
            return self.extend_selection(cx, position);
        }
        let hit = self.bar_hit(cx, position);
        if hit != self.bar_hover {
            self.bar_hover = hit;
            self.redraw();
        }
        let divider = self.divider_at(cx, position);
        let cell = self.cell_at(cx, position).filter(|_| divider.is_none());
        self.set_pointer(match (divider, cell, &self.hover) {
            (Some(d), ..) if d.axis == Axis::Horizontal => CursorIcon::ColResize,
            (Some(_), ..) => CursorIcon::RowResize,
            (_, Some(_), Some(_)) => CursorIcon::Pointer,
            (_, Some(_), None) => CursorIcon::Text,
            _ => CursorIcon::Default,
        });
        if cell == self.mouse.last_cell {
            return;
        }
        self.mouse.last_cell = cell;
        if self.hover.take().is_some() {
            self.set_pointer(CursorIcon::Text);
            self.redraw();
        }
        let Some((id, col, row)) = cell else { return };
        let Some(pane) = self.panes.get(&id) else { return };
        if self.link_modifier() {
            let proxy = self.proxy(cx);
            pane.session.run(move |t| {
                proxy.send(WinEvent::Hover { pane: id, url: t.link_at(col, row) });
            });
        }
        let (held, mods) = (self.mouse.held, self.input_mods());
        if !mods.contains(Mods::SHIFT)
            && let Some(bytes) =
                encode_mouse(held, MouseAction::Move, mods, col, row, &pane.frame.modes)
        {
            self.send(id, &bytes);
        }
    }

    /// Reports the pointer to the program in a pane, at the nearest cell if it
    /// is outside.
    fn report_mouse(
        &mut self,
        cx: &Shared,
        id: PaneId,
        button: Option<MouseButton>,
        action: MouseAction,
    ) {
        let at = self.mouse.position;
        let g = self.geometry(cx);
        let Some((_, rect)) = self.visible(cx).into_iter().find(|(p, _)| *p == id) else { return };
        let Some(pane) = self.panes.get(&id) else { return };
        let col = self.column(&g, rect, at.x).min(pane.frame.cols.saturating_sub(1));
        let row = self.row(&g, rect, at.y).min(pane.frame.rows.saturating_sub(1));
        let cell = Some((id, col, row));
        if action == MouseAction::Move && cell == self.mouse.last_cell {
            return;
        }
        self.mouse.last_cell = cell;
        let mods = self.input_mods();
        if let Some(bytes) = encode_mouse(button, action, mods, col, row, &pane.frame.modes) {
            self.send(id, &bytes);
        }
    }

    fn bar_hit(&self, cx: &Shared, position: PhysicalPosition<f64>) -> Option<TabHit> {
        let g = self.geometry(cx);
        let bar = g.tab_bar.filter(|b| b.contains(position.x, position.y))?;
        let col = ((position.x - f64::from(bar.x)) / f64::from(g.cell.width)) as usize;
        self.tab_hits.iter().find(|(r, _)| r.contains(&col)).map(|(_, hit)| *hit)
    }

    fn divider_at(&self, cx: &Shared, position: PhysicalPosition<f64>) -> Option<Divider> {
        let g = self.geometry(cx);
        let tab = self.layout.as_ref()?.active()?;
        let reach = f64::from(g.gap) + 3.0 * self.view.scale;
        tab.divider_at(g.area, g.gap, position.x, position.y, reach)
    }

    /// The pane whose scroll bar is under a point. It only shows while the
    /// pane is scrolled back.
    fn scroll_bar_at(&self, cx: &Shared, position: PhysicalPosition<f64>) -> Option<PaneId> {
        let at = (position.x, position.y);
        let (id, r) = self.visible(cx).into_iter().find(|(_, r)| r.contains(at.0, at.1))?;
        let reach = 8.0 * self.view.scale;
        let scrolled = self.panes.get(&id)?.frame.scroll_offset > 0;
        (scrolled && at.0 >= f64::from(r.x + r.w) - reach).then_some(id)
    }

    /// Line and column of the open dialog under a point.
    fn panel_cell(&self, cx: &Shared, position: PhysicalPosition<f64>) -> Option<(usize, usize)> {
        self.overlay.as_ref()?;
        let r = self.panel_rect.filter(|r| r.contains(position.x, position.y))?;
        let cell = self.geometry(cx).cell;
        let at =
            |v: f64, start: u32, size: u32| ((v - f64::from(start)) / f64::from(size)) as usize;
        Some((at(position.y, r.y, cell.height), at(position.x, r.x, cell.width)))
    }

    /// The middle of a part of the tab bar, for the self-test.
    pub fn bar_position(&self, cx: &Shared, hit: TabHit) -> Option<PhysicalPosition<f64>> {
        let g = self.geometry(cx);
        let bar = g.tab_bar?;
        let (range, _) = self.tab_hits.iter().find(|(_, h)| *h == hit)?;
        let col = (range.start + range.end) as f64 / 2.0;
        let y = f64::from(bar.y) + f64::from(bar.h) / 2.0;
        Some(PhysicalPosition::new(f64::from(bar.x) + col * f64::from(g.cell.width), y))
    }

    /// The middle of a cell in the open dialog, for the self-test.
    pub fn panel_position(
        &self,
        cx: &Shared,
        line: usize,
        col: usize,
    ) -> Option<PhysicalPosition<f64>> {
        let (r, cell) = (self.panel_rect?, self.geometry(cx).cell);
        let x = f64::from(r.x) + (col as f64 + 0.5) * f64::from(cell.width);
        let y = f64::from(r.y) + (line as f64 + 0.5) * f64::from(cell.height);
        Some(PhysicalPosition::new(x, y))
    }

    fn drag(&mut self, cx: &mut Shared, drag: Drag, position: PhysicalPosition<f64>) {
        match drag {
            Drag::Divider(divider) => {
                if let Some(tab) = self.active_tab() {
                    tab.drag_divider(divider, position.x, position.y);
                }
                self.relayout(cx);
            }
            Drag::Scroll(id) => {
                let found = self.visible(cx).into_iter().find(|(p, _)| *p == id);
                if let (Some((_, r)), Some(pane)) = (found, self.panes.get(&id)) {
                    let share = (position.y - f64::from(r.y)) / f64::from(r.h.max(1));
                    let up = (1.0 - share.clamp(0.0, 1.0)) * pane.frame.scroll_total as f64;
                    pane.session.run(move |t| t.scroll_to(up.round() as usize));
                }
            }
            Drag::Tab(from) => {
                if let Some(TabHit::Tab(to) | TabHit::Close(to)) = self.bar_hit(cx, position)
                    && to != from
                    && let Some(layout) = &mut self.layout
                {
                    layout.move_tab(from, to);
                    self.mouse.drag = Some(Drag::Tab(to));
                    self.redraw();
                }
            }
        }
    }

    /// Handles a press in the tab bar.
    fn click_bar(&mut self, cx: &mut Shared, button: MouseButton) {
        let hit = self.bar_hit(cx, self.mouse.position);
        let place = match hit {
            Some(TabHit::Tab(i)) => i,
            None => usize::MAX,
            Some(_) => usize::MAX - 1,
        };
        let double = self.is_repeat(place, usize::MAX) == 2;
        let pane_of = |win: &Self, i: usize| Some(win.layout.as_ref()?.tabs().get(i)?.focus);
        match (button, hit) {
            (MouseButton::Left, Some(TabHit::Close(i)))
            | (MouseButton::Middle, Some(TabHit::Tab(i) | TabHit::Close(i))) => {
                if let Some(pane) = pane_of(self, i) {
                    cx.requests.push(Request::Close(CloseTarget::Tab(pane)));
                }
            }
            (_, Some(TabHit::Tab(i) | TabHit::Close(i))) => {
                let changed = self.layout.as_mut().is_some_and(|l| {
                    let changed = l.active_index() != i;
                    l.select(i);
                    changed
                });
                if changed {
                    self.focus_changed(cx);
                }
                if button == MouseButton::Right {
                    self.context_menu(cx, true);
                } else if double {
                    self.act(cx, Action::RenameTab);
                } else {
                    self.mouse.drag = Some(Drag::Tab(i));
                }
            }
            (MouseButton::Left, Some(TabHit::New)) => self.act(cx, Action::NewTab),
            (_, Some(TabHit::New | TabHit::NewMenu)) => {
                let at = self.mouse.position;
                let items = self.choices(cx, Action::PickNewTabTheme);
                let at = (at.x as u32, at.y as u32);
                self.open(Overlay::Menu { items, selected: None, at });
            }
            (MouseButton::Left, None) if double => self.act(cx, Action::NewTab),
            _ => {}
        }
    }

    /// Counts clicks in quick succession at the same place: one to three.
    fn is_repeat(&mut self, col: usize, row: usize) -> u8 {
        let now = Instant::now();
        let count = match self.mouse.last_click {
            Some((at, c, r, n)) if now - at < DOUBLE_CLICK && (c, r) == (col, row) => n % 3 + 1,
            _ => 1,
        };
        self.mouse.last_click = Some((now, col, row, count));
        count
    }

    fn extend_selection(&mut self, cx: &mut Shared, position: PhysicalPosition<f64>) {
        let g = self.geometry(cx);
        let Some(id) = self.focused_pane() else { return };
        let Some((_, rect)) = self.visible(cx).into_iter().find(|(p, _)| *p == id) else { return };
        let Some(pane) = self.panes.get(&id) else { return };
        let (col, row) = (self.column(&g, rect, position.x), self.row(&g, rect, position.y));
        // Dragging past an edge scrolls.
        let scroll = if position.y < f64::from(rect.y) {
            1
        } else if position.y > f64::from(rect.y + rect.h) {
            -1
        } else {
            0
        };
        pane.session.run(move |t| {
            t.scroll_view(scroll);
            t.select_to(col, row);
        });
    }

    pub fn mouse_button(&mut self, cx: &mut Shared, button: MouseButton, pressed: bool) {
        self.mouse.held = pressed.then_some(button);
        let dragged = !pressed && self.mouse.drag.take().is_some();
        if dragged || (!pressed && std::mem::take(&mut self.mouse.selecting)) {
            return;
        }
        if !pressed && let Some(id) = self.mouse.captured.take() {
            return self.report_mouse(cx, id, Some(button), MouseAction::Release);
        }
        if pressed
            && let Some((line, col)) = self.panel_cell(cx, self.mouse.position)
            && let Some(overlay) = &mut self.overlay
            && let Some(rect) = self.panel_rect
        {
            let last = (rect.h / self.view.fonts.metrics().height.max(1)).saturating_sub(1);
            let outcome = overlay.click(line, col, last as usize);
            self.redraw();
            return self.overlay_outcome(cx, outcome);
        }
        match &self.overlay {
            Some(Overlay::Search { .. }) | None => {}
            Some(overlay) => {
                // A click elsewhere closes menus and lists, but not questions.
                if pressed && (overlay.is_passive() || matches!(overlay, Overlay::Menu { .. })) {
                    self.dismiss();
                    self.redraw();
                }
                return;
            }
        }
        let position = self.mouse.position;
        let g = self.geometry(cx);
        if pressed && g.tab_bar.is_some_and(|b| b.contains(position.x, position.y)) {
            return self.click_bar(cx, button);
        }
        if pressed
            && button == MouseButton::Left
            && let Some(divider) = self.divider_at(cx, position)
        {
            self.mouse.drag = Some(Drag::Divider(divider));
            return;
        }
        if pressed
            && button == MouseButton::Left
            && let Some(id) = self.scroll_bar_at(cx, position)
        {
            self.mouse.drag = Some(Drag::Scroll(id));
            return self.drag(cx, Drag::Scroll(id), position);
        }
        let Some((id, col, row)) = self.cell_at(cx, position) else { return };
        if pressed && self.focused_pane() != Some(id) {
            if let Some(layout) = &mut self.layout {
                layout.set_focus(id);
            }
            self.focus_changed(cx);
            // A right click goes on to open the menu of the pane it hit.
            if button != MouseButton::Right {
                return;
            }
        }
        let mods = self.input_mods();
        let link = self.link_modifier();
        let Some(pane) = self.panes.get(&id) else { return };
        if pressed && button == MouseButton::Left && link {
            let proxy = self.proxy(cx);
            pane.session.run(move |t| {
                if let Some(url) = t.link_at(col, row) {
                    proxy.send(WinEvent::OpenLink(url));
                }
            });
            return;
        }
        let action = if pressed { MouseAction::Press } else { MouseAction::Release };
        // Shift selects text even in programs that use the mouse.
        if pane.frame.modes.mouse != 0 && !mods.contains(Mods::SHIFT) {
            if let Some(bytes) =
                encode_mouse(Some(button), action, mods, col, row, &pane.frame.modes)
            {
                self.send(id, &bytes);
            }
            self.mouse.captured = pressed.then_some(id);
            return;
        }
        if pressed && button == MouseButton::Right {
            return self.context_menu(cx, false);
        }
        if pressed && button == MouseButton::Left {
            if mods.contains(Mods::SHIFT) {
                self.mouse.selecting = true;
                pane.session.run(move |t| t.select_extend(col, row));
                return;
            }
            let count = self.is_repeat(col, row);
            let Some(pane) = self.panes.get(&id) else { return };
            self.mouse.selecting = true;
            let kind = match count {
                1 => SelectionKind::Char,
                2 => SelectionKind::Word,
                _ => SelectionKind::Line,
            };
            pane.session.run(move |t| {
                t.clear_selection();
                if kind != SelectionKind::Char {
                    t.select_start(col, row, kind);
                }
            });
            if kind == SelectionKind::Char {
                // Selecting starts with the first movement, so a click selects nothing.
                pane.session.run(move |t| t.select_start(col, row, kind));
            }
        }
    }

    pub fn wheel(&mut self, cx: &mut Shared, lines: f64) {
        self.mouse.wheel += lines;
        let whole = self.mouse.wheel.trunc();
        self.mouse.wheel -= whole;
        let lines = whole as isize;
        if lines == 0 {
            return;
        }
        if let Some(overlay) = self.overlay.as_mut().filter(|o| o.blocks_mouse()) {
            overlay.scroll(-lines);
            return self.redraw();
        }
        let Some((id, col, row)) = self.cell_at(cx, self.mouse.position) else { return };
        let Some(pane) = self.panes.get(&id) else { return };
        let (modes, mods) = (pane.frame.modes, self.input_mods());
        let count = lines.unsigned_abs().min(100);
        if modes.mouse != 0 && !mods.contains(Mods::SHIFT) {
            let button = if lines > 0 { MouseButton::WheelUp } else { MouseButton::WheelDown };
            if let Some(bytes) =
                encode_mouse(Some(button), MouseAction::Press, mods, col, row, &modes)
            {
                self.send(id, &bytes.repeat(count));
            }
        } else if modes.alt_screen && modes.alternate_scroll {
            let key = if lines > 0 { Key::Up } else { Key::Down };
            let input = KeyInput { key, text: None, mods: Mods::empty(), action: KeyAction::Press };
            if let Some(bytes) = encode_key(&input, &modes) {
                self.send(id, &bytes.repeat(count));
            }
        } else {
            pane.session.run(move |t| t.scroll_view(lines));
        }
    }

    fn set_pointer(&self, icon: CursorIcon) {
        self.view.window.set_cursor(icon);
    }

    // ---- events from threads ----

    pub fn session_event(&mut self, cx: &mut Shared, id: PaneId, event: SessionEvent) {
        let Some(pane) = self.panes.get_mut(&id) else { return };
        match event {
            SessionEvent::Frame => {
                if self.visible(cx).iter().any(|(p, _)| *p == id) {
                    self.redraw();
                }
            }
            SessionEvent::Exited(code) => {
                // It may have said something just before.
                self.terminal_events(cx, id);
                let Some(pane) = self.panes.get_mut(&id) else { return };
                // A shell that fails at once should leave its error on screen.
                if pane.started.elapsed() < Duration::from_secs(2) && code != Some(0) {
                    let status = code.map_or("an unknown status".into(), |c| format!("status {c}"));
                    pane.ended =
                        Some(format!("The shell ended with {status}. Enter closes the pane"));
                    self.redraw();
                } else {
                    cx.requests.push(Request::CloseNow(CloseTarget::Pane(id)));
                }
            }
            SessionEvent::Crashed => {
                pane.ended =
                    Some("This session hit an internal error. Enter closes the pane".into());
                self.redraw();
            }
            SessionEvent::Terminal => self.terminal_events(cx, id),
        }
    }

    /// Collects and handles what programs in a pane have reported.
    pub fn terminal_events(&mut self, cx: &mut Shared, id: PaneId) {
        let events = self.panes.get(&id).map(|p| p.session.take_events());
        for event in events.into_iter().flatten() {
            self.terminal_event(cx, id, event);
        }
    }

    fn terminal_event(&mut self, cx: &mut Shared, id: PaneId, event: Event) {
        let focused = self.focused_pane() == Some(id) && self.focused;
        let Some(pane) = self.panes.get_mut(&id) else { return };
        match event {
            Event::Bell if !focused => {
                pane.bell = true;
                if !self.focused {
                    let attention = Some(UserAttentionType::Informational);
                    self.view.window.request_user_attention(attention);
                }
                self.redraw();
            }
            Event::Bell => {}
            Event::Title(title) => {
                pane.title = Some(title).filter(|t| !t.is_empty());
                pane.titled = Instant::now();
                self.update_title();
                self.redraw();
            }
            Event::Cwd(cwd) => {
                if pane.cwd == cwd {
                    return;
                }
                #[cfg(feature = "git")]
                {
                    pane.git = None;
                }
                pane.cwd = cwd;
                #[cfg(feature = "plugins")]
                if let (Some(host), Some(dir)) = (&cx.plugins, &pane.cwd) {
                    let path = dir.display().to_string();
                    host.send(aether_plugin::PluginEvent::Directory(path));
                }
                self.refresh_git(cx, id);
                self.update_title();
                self.redraw();
            }
            Event::CommandStarted(command) => {
                pane.running = Some(command);
                // What the last program called itself is history now.
                pane.title = None;
                self.update_title();
                self.redraw();
            }
            Event::CommandFinished { command, exit, duration } => {
                pane.last_exit = exit;
                pane.running = None;
                // A title set well before the end belonged to the program.
                // One set just now is the shell's own, for its prompt.
                if pane.titled.elapsed() > Duration::from_millis(200) {
                    pane.title = None;
                }
                #[cfg(feature = "plugins")]
                if let Some(host) = &cx.plugins {
                    host.send(aether_plugin::PluginEvent::CommandFinished {
                        command,
                        exit,
                        ms: duration.as_millis() as u64,
                    });
                }
                #[cfg(not(feature = "plugins"))]
                let _ = (command, duration);
                self.refresh_git(cx, id);
                self.update_title();
                self.redraw();
            }
            Event::ClipboardWrite { text, ask: false } => {
                cx.write_clipboard(text);
            }
            Event::ClipboardWrite { text, ask: true } => {
                if focused && !pane.clipboard_refused && self.overlay.is_none() {
                    let mut body = vec![
                        "A program wants to replace the clipboard with:".into(),
                        String::new(),
                    ];
                    body.extend(excerpt(&text));
                    let action = Pending::ClipboardWrite { pane: id, text };
                    self.open(Overlay::confirm("Change the clipboard?", body, action, true));
                }
            }
            Event::ClipboardRead { ask } => {
                if !ask {
                    self.accept(cx, Pending::ClipboardRead { pane: id });
                } else if focused && !pane.clipboard_refused && self.overlay.is_none() {
                    let body = vec!["A program wants to read the clipboard.".into()];
                    let action = Pending::ClipboardRead { pane: id };
                    self.open(Overlay::confirm("Share the clipboard?", body, action, true));
                }
            }
        }
    }

    /// A tab's title: the name it was given, or what its focused pane shows.
    fn tab_title(&self, tab: &Tab) -> String {
        let automatic = || self.panes.get(&tab.focus).map_or(String::new(), Pane::label);
        tab.name.clone().unwrap_or_else(automatic)
    }

    fn update_title(&self) {
        let tab = self.layout.as_ref().and_then(|l| l.active());
        let title = tab.map(|t| self.tab_title(t)).filter(|t| !t.is_empty());
        self.view.window.set_title(title.as_deref().unwrap_or("AetherTerm"));
    }

    pub fn handle(&mut self, cx: &mut Shared, event: WinEvent) {
        match event {
            WinEvent::Copied(text) => match text {
                Some(text) => {
                    if cx.write_clipboard(text) {
                        self.say("Copied", Tone::Good);
                    } else {
                        self.say("The clipboard is not available", Tone::Bad);
                    }
                }
                None => self.say("Nothing to copy", Tone::Muted),
            },
            WinEvent::Typed { pane, line } => match line {
                Some(line) => {
                    let cwd = self.panes.get(&pane).and_then(|p| p.cwd.clone());
                    let cwd = cwd.unwrap_or_default();
                    cx.workers.send(Job::Complete { pane, line, cwd }, self.proxy(cx));
                }
                // A program is running: it may want the key.
                None => match self.complete_key.take() {
                    Some(bytes) => self.send(pane, &bytes),
                    None => {
                        self.say("Completion needs a prompt with shell integration", Tone::Muted);
                    }
                },
            },
            WinEvent::Completions { pane, items } => {
                if self.completing.take() != Some(self.typed_at) {
                    // More was typed meanwhile, so they no longer fit.
                } else if items.is_empty() {
                    self.say("No suggestions", Tone::Muted);
                } else if self.focused_pane() == Some(pane) && self.overlay.is_none() {
                    self.open(Overlay::Complete { pane, items, selected: 0 });
                }
            }
            WinEvent::PreviewPath(selected) => {
                let text = selected.filter(|s| !s.contains('\n')).unwrap_or_default();
                let text = text.trim().to_owned();
                self.open(Overlay::Input { kind: InputKind::Preview, text });
            }
            WinEvent::Hover { pane, url } => {
                if self.mouse.last_cell.is_some_and(|(p, ..)| p == pane) && url != self.hover {
                    let icon = if url.is_some() { CursorIcon::Pointer } else { CursorIcon::Text };
                    self.set_pointer(icon);
                    self.hover = url;
                    self.redraw();
                }
            }
            WinEvent::OpenLink(url) => self.open_link(cx, &url),
            WinEvent::Found { pane: found, status: result } => {
                if let Some(Overlay::Search { pane, status, .. }) = &mut self.overlay
                    && *pane == found
                {
                    *status = Some(result);
                    self.redraw();
                }
            }
            #[cfg(feature = "git")]
            WinEvent::Git { pane, dir, status } => {
                if let Some(pane) =
                    self.panes.get_mut(&pane).filter(|p| p.cwd.as_ref() == Some(&dir))
                {
                    // Errors just hide the segment; the shell can tell more.
                    pane.git = status.unwrap_or(None);
                    self.redraw();
                }
            }
            #[cfg(feature = "preview")]
            WinEvent::Preview(result) => match result {
                Ok(preview) => self.show_preview(preview),
                Err(e) => self.say(format!("Preview: {e}"), Tone::Bad),
            },
            #[cfg(feature = "ai")]
            WinEvent::AiContext { pane, question, last } => match cx.ai_client() {
                Ok(client) => {
                    let shell = cx.config.shell.program.clone();
                    let shell = shell.unwrap_or_else(aether_pty::default_shell);
                    let shell =
                        shell.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let include_last = last.is_some();
                    let context = aether_ai::Context { shell, last };
                    let request =
                        crate::overlay::AiRequest { pane, client, question, context, include_last };
                    self.open(Overlay::AiReview {
                        request: Box::new(request),
                        scroll: 0,
                        last: Default::default(),
                    });
                }
                Err(e) => self.say(format!("AI: {e}"), Tone::Bad),
            },
            #[cfg(feature = "ai")]
            WinEvent::Ai { request, answer } => {
                // Ignore answers to requests the user has cancelled.
                let Some(Overlay::AiWaiting { id, pane }) = self.overlay else { return };
                if id != request {
                    return;
                }
                self.dismiss();
                match answer {
                    Ok(answer) => self.open(Overlay::AiAnswer { pane, answer }),
                    Err(e) => self.say(format!("AI: {e}"), Tone::Bad),
                }
            }
        }
    }

    #[cfg(feature = "preview")]
    fn show_preview(&mut self, preview: aether_preview::Preview) {
        use aether_preview::{Content, Tone as T};
        let note = preview.note.unwrap_or_default();
        let overlay = match preview.content {
            Content::Image(data) => Overlay::Image { title: preview.title, note, data },
            Content::Text(lines) => {
                let tone = |t| match t {
                    T::Normal => Tone::Normal,
                    T::Heading | T::Strong => Tone::Heading,
                    T::Muted => Tone::Muted,
                    T::Key => Tone::Accent,
                    T::Text => Tone::Good,
                    T::Number | T::Code => Tone::Warn,
                };
                let lines = lines
                    .into_iter()
                    .map(|l| l.into_iter().map(|s| (s.text, tone(s.tone))).collect())
                    .collect();
                Overlay::text(preview.title, note, lines)
            }
        };
        self.open(overlay);
    }

    // ---- drawing ----

    /// Lays out the tab bar and remembers what is where. Returns the stripes
    /// of coloured tabs as first column, width and colour.
    fn build_tab_bar(&mut self, cx: &mut Shared, g: &Geometry) -> Vec<(usize, usize, Rgb)> {
        let c = cx.colors;
        let mut stripes = Vec::new();
        let (Some(bar), Some(layout)) = (g.tab_bar, &self.layout) else { return stripes };
        let cols = (bar.w / g.cell.width.max(1)) as usize;
        let mut line = blank_line(cols, c.bar);
        let mut hits = Vec::new();
        let (count, active) = (layout.tabs().len(), layout.active_index());

        // Room for the plus, its arrow and the marks for hidden tabs.
        let room = cols.saturating_sub(14);
        let width = (room / count.max(1)).clamp(10, 30).min(room.max(1));
        let shown = (room / width).clamp(1, count.max(1));
        // Scroll only as far as needed to show the active tab.
        let first = self.first_tab.clamp((active + 1).saturating_sub(shown), active);
        let first = first.min(count.saturating_sub(shown));
        self.first_tab = first;

        let mut at = 0;
        if first > 0 {
            at = put(&mut line, 0, &format!("‹{first} "), Style::new(c.muted, c.bar));
            hits.push((0..at, TabHit::Tab(first - 1)));
        }
        for (i, tab) in layout.tabs().iter().enumerate().skip(first).take(shown) {
            let end = (at + width).min(cols);
            if end <= at + 4 {
                break;
            }
            let hover = matches!(self.bar_hover, Some(TabHit::Tab(h) | TabHit::Close(h)) if h == i);
            let color = TAB_COLORS.get(usize::from(tab.color)).filter(|_| tab.color != 0);
            let color = color.map(|(_, hex)| Rgb::hex(*hex));
            let base = if i == active { c.raised } else { c.bar };
            let bg = color.map_or(base, |color| base.mix(color, if i == active { 70 } else { 35 }));
            for cell in &mut line.cells[at..end] {
                cell.bg = bg.packed();
            }
            let bell = tab.panes().iter().any(|p| self.panes.get(p).is_some_and(|p| p.bell));
            let mark = if bell { "• " } else { "" };
            let fg = if i == active { c.text } else { c.muted };
            let title =
                fit(&format!("{mark}{}", self.tab_title(tab)), (end - at).saturating_sub(5));
            put(&mut line, at + 1, &title, Style::new(fg, bg));
            if i == active || hover {
                let on = self.bar_hover == Some(TabHit::Close(i));
                let (fg, bg) = if on { (c.panel, c.bad) } else { (c.muted, bg) };
                put(&mut line, end - 3, " × ", Style::new(fg, bg));
            }
            // The cross reacts where it would appear, shown or not.
            hits.push((end - 3..end, TabHit::Close(i)));
            hits.push((at..end - 3, TabHit::Tab(i)));
            stripes.extend(color.map(|color| (at, end - at, color)));
            at = end;
        }
        let hidden = count - (first + shown).min(count);
        if hidden > 0 {
            let start = at;
            at = put(&mut line, at, &format!(" {hidden}›"), Style::new(c.muted, c.bar));
            hits.push((start..at, TabHit::Tab(first + shown)));
        }
        for (text, hit) in [(" + ", TabHit::New), (" ▾ ", TabHit::NewMenu)] {
            let bg = if self.bar_hover == Some(hit) { c.raised } else { c.bar };
            let end = put(&mut line, at, text, Style::new(c.text, bg));
            hits.push((at..end, hit));
            at = end;
        }
        self.tab_hits = hits;
        self.tab_bar.set(cols, vec![line]);
        stripes
    }

    fn build_status_bar(&mut self, cx: &mut Shared, g: &Geometry) {
        let c = cx.colors;
        let cols = (g.status.w / g.cell.width.max(1)) as usize;
        let mut line = blank_line(cols, c.bar);
        let mut left: Vec<Span> = Vec::new();
        let mut right: Vec<Span> = Vec::new();
        let pane = self.focused_pane().and_then(|id| self.panes.get(&id));
        if let Some(pane) = pane {
            match &pane.cwd {
                Some(cwd) => left.push((short_path(cwd), Tone::Normal)),
                None => left.push(("remote".into(), Tone::Muted)),
            }
            #[cfg(feature = "git")]
            if let Some(git) = &pane.git {
                let branch = git.branch.clone().or(git.commit.clone()).unwrap_or_default();
                let tone = if git.is_clean() { Tone::Good } else { Tone::Warn };
                left.push((format!("  {}", clean_text(&branch, 60)), tone));
                for (count, sign) in [
                    (git.ahead as usize, '↑'),
                    (git.behind as usize, '↓'),
                    (git.staged, '+'),
                    (git.modified, '~'),
                    (git.untracked, '?'),
                    (git.conflicts, '!'),
                ] {
                    if count > 0 {
                        left.push((format!(" {sign}{count}"), tone));
                    }
                }
            }
            if let Some(code) = pane.last_exit.filter(|c| *c != 0) {
                left.push((format!("  exit {code}"), Tone::Bad));
            }
            if pane.frame.scroll_offset > 0 {
                right.push((format!("{} lines up  ", pane.frame.scroll_offset), Tone::Accent));
            }
        }
        for (name, text) in &cx.plugin_status {
            right.push((format!("{name}: {text}  "), Tone::Muted));
        }
        let ended = pane.and_then(|p| p.ended.clone());
        if let Some(text) = ended {
            right = span(text, Tone::Warn);
        } else if let Some(url) = &self.hover {
            right = span(clean_text(url, 2000), Tone::Accent);
        } else if let Some((text, tone, _)) = &self.message {
            right = span(text.clone(), *tone);
        }
        let mut at = 1;
        for (text, tone) in left {
            at = put(&mut line, at, &fit(&text, (cols / 2).max(8)), tone.style(&c, c.bar));
        }
        use unicode_width::UnicodeWidthStr as _;
        let mut room = cols.saturating_sub(at + 3);
        let text: String = right.iter().map(|(t, _)| t.as_str()).collect();
        if text.trim_end().width() > room && right.len() == 1 {
            // A long message matters more than the directory; use the whole bar.
            line = blank_line(cols, c.bar);
            room = cols.saturating_sub(2);
        }
        let text = fit(text.trim_end(), room);
        let mut start = cols.saturating_sub(text.width() + 1);
        // Colours follow the spans as far as the shortened text goes.
        let mut rest = text.as_str();
        for (part, tone) in &right {
            let n = part.len().min(rest.len());
            let n = (0..=n).rev().find(|i| rest.is_char_boundary(*i)).unwrap_or(0);
            start = put(&mut line, start, &rest[..n], tone.style(&c, c.bar));
            rest = &rest[n..];
        }
        if let Some((_, tone)) = right.last() {
            put(&mut line, start, rest, tone.style(&c, c.bar));
        }
        self.status_bar.set(cols, vec![line]);
    }

    /// Collects new frames and paints the window. With `capture`, also returns
    /// the size and pixels.
    pub fn draw(&mut self, cx: &mut Shared, capture: bool) -> Option<(u32, u32, Vec<u8>)> {
        let mut off_screen = capture;
        if !capture {
            match self.view.painter.begin(&self.view.window) {
                Ok(Painted::Yes) => {}
                // The self-test goes on even if its window is covered.
                Ok(Painted::Hidden) if cx.sandbox.is_some() => off_screen = true,
                other => {
                    self.drawn(other);
                    return None;
                }
            }
        }
        let g = self.geometry(cx);
        let visible = self.visible(cx);
        let mut waking = false;
        for (id, _) in &visible {
            if let Some(pane) = self.panes.get_mut(id) {
                pane.session.collect(&mut pane.frame);
                waking |= pane.is_waking();
            }
        }
        if waking && !capture {
            // Better the old picture for a moment than an empty pane.
            self.redraw();
            return None;
        }
        if self.message.as_ref().is_some_and(|(.., at)| at.elapsed() >= MESSAGE_TIME) {
            self.message = None;
        }
        let stripes = self.build_tab_bar(cx, &g);
        self.build_status_bar(cx, &g);
        let focus = self.focused_pane();
        let c = cx.colors;
        let mut cursor_cell = focus.and_then(|id| {
            let (_, rect) = visible.iter().find(|(p, _)| *p == id)?;
            let cursor = self.panes.get(&id)?.frame.cursor;
            Some((
                rect.x + g.pad + cursor.col as u32 * g.cell.width,
                rect.y + g.pad / 2 + cursor.row as u32 * g.cell.height,
            ))
        });

        let overlay_active = self.overlay.as_ref().is_some_and(|o| !o.is_passive());
        let view = &mut self.view;
        let size = view.window.inner_size();
        let (cw, ch) = (g.cell.width, g.cell.height);

        // The panel is laid out first: it decides its own size.
        let mut panel_at = None;
        #[cfg_attr(not(feature = "preview"), allow(unused_mut))]
        let mut panel_images = Vec::new();
        if let Some(overlay) = &self.overlay {
            let max_cols = (g.area.w / cw.max(1)).saturating_sub(4) as usize;
            let max_rows = (g.area.h / ch.max(1)).saturating_sub(2) as usize;
            let (cols, lines) = overlay.render(&c, max_cols, max_rows);
            let (w, h) = (cols as u32 * cw, lines.len() as u32 * ch);
            let focused_rect = visible.iter().find(|(id, _)| focus == Some(*id)).map(|(_, r)| *r);
            let at = match (overlay.is_passive(), cursor_cell) {
                _ if let Overlay::Menu { at, .. } = overlay => {
                    // At the pointer, moved so that all of it is visible.
                    let edge = g.bar_pad + g.gap;
                    let right = size.width.saturating_sub(w + edge);
                    let bottom = size.height.saturating_sub(h + edge);
                    ((at.0 + edge).min(right), (at.1 + edge).min(bottom))
                }
                _ if matches!(overlay, Overlay::Search { .. }) => {
                    // Top right of its pane, out of the way of new output.
                    let r = focused_rect.unwrap_or(g.area);
                    let inset = 2 * (g.bar_pad + g.gap);
                    ((r.x + r.w).saturating_sub(w + inset).max(r.x + inset), r.y + inset)
                }
                (true, Some((x, y))) => {
                    let x = x.min((g.area.x + g.area.w).saturating_sub(w + g.pad));
                    let below = y + ch + g.gap;
                    let fits = below + h <= g.area.y + g.area.h;
                    (x, if fits { below } else { y.saturating_sub(h + g.gap) })
                }
                _ => (
                    g.area.x + g.area.w.saturating_sub(w) / 2,
                    g.area.y + g.area.h.saturating_sub(h) / 3,
                ),
            };
            #[cfg(feature = "preview")]
            if let Overlay::Image { data, .. } = overlay {
                let (image_cols, image_rows) = overlay.image_cells(cols, max_rows);
                panel_images.push(ImagePlacement {
                    // Session images count up from one, so this cannot collide.
                    key: Arc::as_ptr(data) as usize as u64 | 1 << 63,
                    data: data.clone(),
                    col: ((cols - image_cols) / 2) as i32,
                    row: 2,
                    cols: image_cols as u32,
                    rows: image_rows as u32,
                    z: 0,
                });
            }
            if overlay.has_text() {
                // Composed text belongs where the dialog's cursor is.
                let caret = |line: &Line| line.cells.iter().position(|c| c.ch == u32::from('▏'));
                let found = lines.iter().enumerate().find_map(|(row, l)| Some((caret(l)?, row)));
                cursor_cell =
                    found.map(|(col, row)| (at.0 + col as u32 * cw, at.1 + row as u32 * ch));
            }
            self.panel.set(cols, lines);
            panel_at = Some((at.0, at.1, w, h));
        }
        self.panel_rect = panel_at.map(|(x, y, w, h)| Rect { x, y, w, h });
        if !self.preedit.is_empty() {
            let cols = unicode_width::UnicodeWidthStr::width(self.preedit.as_str()).max(1);
            let mut line = blank_line(cols, c.raised);
            let mut style = Style::new(c.text, c.raised);
            style.flags |= RFlags::UNDERLINE;
            put(&mut line, 0, &self.preedit, style);
            self.preedit_grid.set(cols, vec![line]);
        }

        let mut items: Vec<Item<'_>> = Vec::new();
        let rect = |x: u32, y: u32, w: u32, h: u32, color: u32| {
            let [x, y, w, h] = [x, y, w, h].map(|v| v as f32);
            Item::Rect(RectFill { x, y, w, h, color })
        };
        let many = visible.len() > 1;
        if many {
            items.push(rect(g.area.x, g.area.y, g.area.w, g.area.h, c.line.packed()));
        }
        let blink_on = self.blink_on;
        let window_focused = self.focused;
        let mut background = None;
        let mut panes: HashMap<PaneId, &mut Pane> =
            self.panes.iter_mut().map(|(id, p)| (*id, p)).collect();
        for (id, r) in &visible {
            let Some(pane) = panes.remove(id) else { continue };
            let frame = &mut pane.frame;
            let focused = focus == Some(*id);
            if frame.cols == 0 {
                // Nothing has arrived yet.
                items.push(rect(r.x, r.y, r.w, r.h, c.bar.packed()));
                continue;
            }
            let (x, y) = (r.x + g.pad, r.y + g.pad / 2);
            if !many {
                background = Some(frame.background);
            }
            items.push(rect(r.x, r.y, r.w, r.h, frame.background));
            let rows = frame.lines.len().min(((r.h.saturating_sub(g.pad / 2)) / ch) as usize);
            let cols = frame.cols.min(((r.w.saturating_sub(g.pad)) / cw) as usize);

            let cursor = frame.cursor;
            let cell = frame.lines.get(cursor.row).and_then(|l| l.cells.get(cursor.col));
            let wide = cell.is_some_and(|c| c.flags.contains(RFlags::WIDE));
            let shown = cursor.visible && pane.ended.is_none() && cursor.row < rows;
            let active = focused && window_focused && !overlay_active;
            let solid = active && (blink_on || !cursor.blink);
            let block =
                (shown && solid && cursor.shape == CursorShape::Block).then_some(BlockCursor {
                    col: cursor.col,
                    row: cursor.row,
                    wide,
                    color: cursor.color,
                    text: frame.background,
                });
            let mut marks: Vec<(usize, Rgb)> = Vec::new();
            for (row, line) in frame.lines.iter().enumerate().take(rows) {
                match line.mark {
                    BlockMark::None => {}
                    BlockMark::Running => marks.push((row, c.accent)),
                    BlockMark::Success => marks.push((row, c.good)),
                    BlockMark::Failure => marks.push((row, c.bad)),
                }
            }
            let (offset, total) = (frame.scroll_offset, frame.scroll_total);
            let frame_background = frame.background;
            items.push(Item::Grid(GridView {
                id: *id,
                x: x as i32,
                y: y as i32,
                cols,
                lines: &mut frame.lines[..rows],
                cursor: block,
                images: &frame.images,
            }));
            let bar = (g.pad / 3).clamp(1, 4);
            for (row, color) in marks {
                let top = y + row as u32 * ch;
                items.push(rect(r.x + bar / 2, top, bar, ch, color.packed()));
            }
            if shown && block.is_none() {
                let (cx, cy) = (x + cursor.col as u32 * cw, y + cursor.row as u32 * ch);
                let w = if wide { 2 * cw } else { cw };
                let t = g.cell.line.max(1);
                if !active {
                    // A hollow box marks the cursor of a pane without focus.
                    for (x, y, w, h) in [
                        (cx, cy, w, t),
                        (cx, cy + ch - t, w, t),
                        (cx, cy, t, ch),
                        (cx + w - t, cy, t, ch),
                    ] {
                        items.push(rect(x, y, w, h, cursor.color));
                    }
                } else if solid {
                    let thick = (cw / 6).max(1);
                    items.push(match cursor.shape {
                        CursorShape::Bar => rect(cx, cy, thick, ch, cursor.color),
                        _ => rect(cx, cy + ch - thick, w, thick, cursor.color),
                    });
                }
            }
            if offset > 0 {
                let track = r.h as f32;
                let visible_part = rows as f32 / (total + rows) as f32;
                let height = (track * visible_part).max(24.0).min(track);
                let top = (track - height) * (1.0 - offset as f32 / total.max(1) as f32);
                items.push(Item::Rect(RectFill {
                    x: (r.x + r.w - bar) as f32,
                    y: r.y as f32 + top,
                    w: bar as f32,
                    h: height,
                    color: c.muted.packed(),
                }));
            }
            if many && !focused {
                // Fade panes without focus a little.
                items.push(rect(r.x, r.y, r.w, r.h, frame_background & 0x00ff_ffff | 0x4000_0000));
            }
        }
        if let Some(bar) = g.tab_bar {
            items.push(rect(bar.x, bar.y, bar.w, bar.h, c.bar.packed()));
            items.push(text_grid(TAB_BAR, &mut self.tab_bar, bar.x, bar.y + g.bar_pad, &[]));
            for (col, width, color) in stripes {
                let x = bar.x + col as u32 * cw;
                items.push(rect(x, bar.y, width as u32 * cw, g.bar_pad, color.packed()));
            }
        }
        items.push(rect(g.status.x, g.status.y, g.status.w, g.status.h, c.bar.packed()));
        let status_y = g.status.y + g.bar_pad;
        items.push(text_grid(STATUS_BAR, &mut self.status_bar, g.status.x, status_y, &[]));
        if let Some((x, y, w, h)) = panel_at {
            let edge = g.gap;
            let pad = if overlay_active { g.bar_pad } else { 0 };
            let (bx, by) = (x.saturating_sub(edge + pad), y.saturating_sub(edge + pad));
            let grow = 2 * (edge + pad);
            items.push(rect(bx, by, w + grow, h + grow, c.line.packed()));
            items.push(rect(bx + edge, by + edge, w + 2 * pad, h + 2 * pad, c.panel.packed()));
            items.push(text_grid(PANEL, &mut self.panel, x, y, &panel_images));
        }
        if let (false, Some((x, y))) = (self.preedit.is_empty(), cursor_cell) {
            items.push(text_grid(PREEDIT, &mut self.preedit_grid, x, y, &[]));
        }

        let background = background.unwrap_or(c.bar.packed());
        let mut scene =
            Scene { width: size.width.max(1), height: size.height.max(1), background, items };
        let mut captured = None;
        let result = if off_screen {
            let pixels = view.painter.capture(&mut scene, &mut view.fonts);
            captured = pixels.map(|p| (scene.width, scene.height, p)).filter(|_| capture);
            Ok(if capture { Painted::Hidden } else { Painted::Yes })
        } else {
            view.painter.paint(&view.window, &mut scene, &mut view.fonts)
        };
        drop(scene);
        if let Some((x, y)) = cursor_cell {
            let position = PhysicalPosition::new(x, y);
            view.window.set_ime_cursor_area(position, PhysicalSize::new(cw, ch));
        }
        self.drawn(result);
        captured
    }

    /// Deals with what came of drawing.
    fn drawn(&mut self, result: Result<Painted, String>) {
        match result {
            Ok(Painted::Yes) => {
                self.painted += 1;
                self.trim_at = Some(Instant::now() + TRIM_AFTER);
            }
            Ok(Painted::Hidden) => {}
            Ok(Painted::Retry) => self.redraw(),
            Ok(Painted::LostGpu) => {
                self.say("The GPU stopped working; drawing without it", Tone::Warn)
            }
            Err(e) => eprintln!("aetherterm: drawing failed: {e}"),
        }
    }

    // ---- window events ----

    /// Handles one event from the window system.
    pub fn window_event(&mut self, cx: &mut Shared, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                cx.requests.push(Request::Close(CloseTarget::Window(self.id())));
            }
            WindowEvent::Resized(size) => {
                self.view.painter.resize(size.width, size.height);
                self.relayout(cx);
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.view.scale = scale_factor;
                self.apply_font_size(cx);
            }
            WindowEvent::RedrawRequested if !self.occluded => {
                self.draw(cx, false);
            }
            // The self-test must pass even if the window is covered or loses focus.
            // Someone using the computer must not take part in the self-test.
            WindowEvent::Occluded(_)
            | WindowEvent::Focused(_)
            | WindowEvent::ModifiersChanged(_)
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::Ime(_)
            | WindowEvent::CursorMoved { .. }
            | WindowEvent::CursorLeft { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::DroppedFile(_)
                if cx.sandbox.is_some() => {}
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                self.conceal_at = occluded.then(|| Instant::now() + CONCEAL_AFTER);
                if !occluded {
                    self.redraw();
                }
            }
            WindowEvent::Focused(focused) => {
                self.focused = focused;
                self.typed_at = Instant::now();
                self.blink_on = true;
                self.tell_focus(focused);
                if focused && let Some(id) = self.focused_pane() {
                    // Seen now.
                    self.panes.entry(id).and_modify(|p| p.bell = false);
                }
                // Pick up configuration edits made in another program.
                if focused && cx.config_changed() {
                    cx.requests.push(Request::Reload);
                }
                self.redraw();
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.mods = mods.state();
                let down = |state| state == ModifiersKeyState::Pressed;
                self.option_types = option_types(
                    cx.config.window.option_as_alt,
                    down(mods.lalt_state()),
                    down(mods.ralt_state()),
                );
                // Look again for links under a resting pointer.
                self.mouse.last_cell = None;
                if self.mouse.held.is_none() {
                    self.mouse_moved(cx, self.mouse.position);
                }
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                self.key_event(cx, &event);
            }
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                self.preedit = text;
                self.redraw();
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.preedit.clear();
                self.text_typed(cx, &text);
                self.redraw();
            }
            WindowEvent::CursorMoved { position, .. } => self.mouse_moved(cx, position),
            WindowEvent::CursorLeft { .. } => {
                if self.bar_hover.take().is_some() {
                    self.redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    winit::event::MouseButton::Left => MouseButton::Left,
                    winit::event::MouseButton::Middle => MouseButton::Middle,
                    winit::event::MouseButton::Right => MouseButton::Right,
                    _ => return,
                };
                self.mouse_button(cx, button, state == ElementState::Pressed);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let cell = f64::from(self.geometry(cx).cell.height);
                self.wheel(
                    cx,
                    match delta {
                        MouseScrollDelta::LineDelta(_, y) => f64::from(y) * 3.0,
                        MouseScrollDelta::PixelDelta(p) => p.y / cell,
                    },
                );
            }
            WindowEvent::DroppedFile(path) => {
                let shell = cx.config.shell.program.clone();
                let shell = shell.unwrap_or_else(aether_pty::default_shell);
                self.paste(cx, quote_path(&path, &shell));
            }
            _ => {}
        }
    }

    /// The pointer is above or below the focused pane.
    fn outside_focus(&self, cx: &Shared) -> bool {
        let Some(id) = self.focused_pane() else { return false };
        let y = self.mouse.position.y;
        let found = self.visible(cx).into_iter().find(|(p, _)| *p == id);
        found.is_some_and(|(_, r)| y < f64::from(r.y) || y > f64::from(r.y + r.h))
    }

    /// Does what is due and returns when to look again, if ever.
    pub fn tick(&mut self, cx: &mut Shared) -> Option<Instant> {
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        let mut wake = |at: Instant| next = Some(next.map_or(at, |n| n.min(at)));
        if let Some(at) = self.trim_at {
            if now >= at {
                self.trim_at = None;
                self.view.painter.trim();
            } else {
                wake(at);
            }
        }
        if let Some(at) = self.conceal_at {
            if now >= at {
                self.conceal_at = None;
                self.trim_at = None;
                self.view.painter.conceal(cx.colors.bar.packed());
            } else {
                wake(at);
            }
        }
        for pane in self.panes.values_mut().filter(|p| !p.asleep && p.ended.is_none()) {
            if let Some(at) = pane.unseen.map(|at| at + SLEEP_AFTER) {
                if now >= at { pane.sleep() } else { wake(at) }
            }
        }
        if let Some((.., at)) = &self.message {
            if now >= *at + MESSAGE_TIME {
                self.message = None;
                self.redraw();
            } else {
                wake(*at + MESSAGE_TIME);
            }
        }
        // A selection dragged past an edge scrolls on while the mouse rests.
        if self.mouse.selecting && self.outside_focus(cx) {
            let due = match self.mouse.scroll_at {
                Some(at) if now < at => at,
                _ => {
                    self.extend_selection(cx, self.mouse.position);
                    now + DRAG_SCROLL
                }
            };
            self.mouse.scroll_at = Some(due);
            wake(due);
        }
        let blinking = self.focused
            && !self.occluded
            && self.focused().is_some_and(|p| p.frame.cursor.blink && p.frame.cursor.visible);
        if blinking {
            if now >= self.typed_at + BLINK_LIMIT {
                if !self.blink_on {
                    self.blink_on = true;
                    self.redraw();
                }
            } else {
                if now >= self.blink_at {
                    self.blink_on = !self.blink_on;
                    self.blink_at = now + BLINK;
                    self.redraw();
                }
                wake(self.blink_at);
            }
        }
        next
    }
}

fn text_grid<'a>(
    id: u64,
    grid: &'a mut TextGrid,
    x: u32,
    y: u32,
    images: &'a [ImagePlacement],
) -> Item<'a> {
    let cols = grid.cols;
    let lines = &mut grid.lines;
    Item::Grid(GridView { id, x: x as i32, y: y as i32, cols, lines, cursor: None, images })
}

#[cfg(not(target_os = "macos"))]
fn icon() -> Option<winit::window::Icon> {
    let png = include_bytes!("../../../assets/icon.png");
    let image = image::load_from_memory(png).ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    winit::window::Icon::from_rgba(image.into_raw(), width, height).ok()
}

fn ppem(points: f32, scale: f64) -> f32 {
    // macOS counts 72 points to the inch, everyone else 96 pixels.
    let dpi = if cfg!(target_os = "macos") { 1.0 } else { 96.0 / 72.0 };
    (f64::from(points) * scale * dpi) as f32
}

fn translate(event: &KeyEvent, mods: Mods) -> Option<Key> {
    let key = match event.key_without_modifiers() {
        winit::keyboard::Key::Character(text) => {
            let mut c = text.chars().next()?.to_lowercase().next()?;
            // Shortcuts follow the key position on non-Latin layouts.
            if !c.is_ascii()
                && mods.intersects(Mods::CTRL | Mods::SUPER | Mods::ALT)
                && let Some(latin) = latin_letter(event.physical_key)
            {
                c = latin;
            }
            Key::Char(c)
        }
        winit::keyboard::Key::Named(named) => match named {
            NamedKey::Space => Key::Char(' '),
            NamedKey::Enter => Key::Enter,
            NamedKey::Tab => Key::Tab,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Escape => Key::Escape,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::Insert => Key::Insert,
            NamedKey::Delete => Key::Delete,
            NamedKey::F1 => Key::F(1),
            NamedKey::F2 => Key::F(2),
            NamedKey::F3 => Key::F(3),
            NamedKey::F4 => Key::F(4),
            NamedKey::F5 => Key::F(5),
            NamedKey::F6 => Key::F(6),
            NamedKey::F7 => Key::F(7),
            NamedKey::F8 => Key::F(8),
            NamedKey::F9 => Key::F(9),
            NamedKey::F10 => Key::F(10),
            NamedKey::F11 => Key::F(11),
            NamedKey::F12 => Key::F(12),
            _ => return None,
        },
        _ => return None,
    };
    Some(key)
}

/// Whether the Option keys that are down type symbols rather than act as Alt.
fn option_types(setting: OptionAsAlt, left: bool, right: bool) -> bool {
    let alt = match setting {
        OptionAsAlt::None => false,
        OptionAsAlt::Left => left,
        OptionAsAlt::Right => right,
        OptionAsAlt::Both => left || right,
    };
    cfg!(target_os = "macos") && (left || right) && !alt
}

#[cfg(target_os = "macos")]
fn winit_option(setting: OptionAsAlt) -> winit::platform::macos::OptionAsAlt {
    use winit::platform::macos::OptionAsAlt as Winit;
    match setting {
        OptionAsAlt::None => Winit::None,
        OptionAsAlt::Left => Winit::OnlyLeft,
        OptionAsAlt::Right => Winit::OnlyRight,
        OptionAsAlt::Both => Winit::Both,
    }
}

fn digit_key(key: PhysicalKey) -> Option<char> {
    use KeyCode::*;
    const DIGITS: [KeyCode; 10] =
        [Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9];
    let PhysicalKey::Code(code) = key else { return None };
    DIGITS.iter().position(|k| *k == code).map(|i| char::from(b'0' + i as u8))
}

fn latin_letter(key: PhysicalKey) -> Option<char> {
    use KeyCode::*;
    const LETTERS: [KeyCode; 26] = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    let PhysicalKey::Code(code) = key else { return None };
    LETTERS.iter().position(|k| *k == code).map(|i| char::from(b'a' + i as u8))
}

/// Quotes a dropped file's path for the shell.
/// The beginning of a text for a question about it. Says so if there is more.
fn excerpt(text: &str) -> Vec<String> {
    const LINES: usize = 8;
    const WIDTH: usize = 200;
    let mut lines: Vec<_> = text.lines().take(LINES).map(|l| clean_text(l, WIDTH)).collect();
    let more = text.lines().count().saturating_sub(LINES);
    let cut = text.lines().take(LINES).any(|l| l.len() > WIDTH);
    if more > 0 || cut {
        let more = if more > 0 { format!("{more} more lines, ") } else { String::new() };
        lines.push(format!(
            "… not all is shown: {more}{} characters in total",
            text.chars().count()
        ));
    }
    lines
}

/// A dropped file's path, quoted so that the shell takes it as it is.
fn quote_path(path: &Path, shell: &Path) -> String {
    let text = path.display().to_string();
    let shell = shell.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    match shell.as_str() {
        // Both run commands inside double quotes.
        "powershell" | "pwsh" => format!("'{}' ", text.replace('\'', "''")),
        _ if cfg!(windows) => format!("\"{text}\" "),
        _ => format!("'{}' ", text.replace('\'', r"'\''")),
    }
}

pub fn one_line(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    clean_text(&words.join(" "), 400)
}

fn short_path(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let text = match home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    };
    clean_text(&text, 400)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_key() {
        use OptionAsAlt::*;
        let mac = cfg!(target_os = "macos");
        assert_eq!(option_types(Left, false, true), mac);
        assert_eq!(option_types(None, true, false), mac);
        assert!(!option_types(Left, true, false));
        assert!(!option_types(Left, true, true));
        assert!(!option_types(Both, false, true));
        assert!(!option_types(None, false, false));
    }

    #[test]
    fn dropped_paths_are_quoted_for_the_shell() {
        let quote = |path: &str, shell: &str| quote_path(Path::new(path), Path::new(shell));
        assert_eq!(quote("it's $(x).txt", "pwsh.exe"), "'it''s $(x).txt' ");
        assert_eq!(quote("$(x)", "PowerShell"), "'$(x)' ");
        if !cfg!(windows) {
            assert_eq!(quote("/a b/it's", "/bin/zsh"), r"'/a b/it'\''s' ");
        }
    }

    #[test]
    fn excerpts_say_when_something_is_missing() {
        assert_eq!(excerpt("one\ntwo"), ["one", "two"]);
        let hidden = excerpt("harmless\n\n\n\n\n\n\n\n\nrm -rf x");
        assert!(hidden.last().is_some_and(|l| l.contains("2 more lines, ")), "{hidden:?}");
        let long = excerpt(&"x".repeat(5000));
        assert!(long.len() == 2 && long[1].contains("5000 characters"), "{long:?}");
    }
}
