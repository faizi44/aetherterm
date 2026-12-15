use crate::Options;
use crate::chrome::Colors;
use crate::complete::Suggestion;
use crate::keymap::{Action, Keymap};
use crate::overlay::{Overlay, Pending, Tone};
use crate::pane::{local_host, palette};
use crate::smoke::Smoke;
use crate::window::{TabHit, Win};
use crate::workers::Workers;
use aether_config::Config;
use aether_input::{KeyInput, MouseButton};
use aether_layout::PaneId;
use aether_render::Fonts;
use aether_security::clean_text;
use aether_session::SessionEvent;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::WindowId;

const FIRST_PANE: PaneId = 100;
/// New windows open this far from the one they were opened from, in points.
const CASCADE: f64 = 28.0;
/// How long sessions get to say what they are running.
const ANSWER_TIME: Duration = Duration::from_secs(1);

pub enum UiEvent {
    /// Fonts for characters that showed as boxes are known now.
    FontsFound,
    Session(PaneId, SessionEvent),
    Window(WindowId, WinEvent),
    /// What runs in a pane that is about to be closed.
    Running {
        closing: u64,
        name: Option<String>,
    },
    /// An item was chosen in the menu bar.
    #[cfg(target_os = "macos")]
    Menu(Action),
    /// Folders are waiting in `macos::take_folders`.
    #[cfg(target_os = "macos")]
    OpenFolders,
    #[cfg(feature = "plugins")]
    Plugin(aether_plugin::PluginNotice),
}

/// Results for one window from its sessions and from worker threads.
pub enum WinEvent {
    Copied(Option<String>),
    /// Text typed at the prompt, to complete.
    Typed {
        pane: PaneId,
        line: Option<String>,
    },
    Completions {
        pane: PaneId,
        items: Vec<Suggestion>,
    },
    /// Selected text, as the starting point for a preview.
    PreviewPath(Option<String>),
    Hover {
        pane: PaneId,
        url: Option<String>,
    },
    OpenLink(String),
    Found {
        pane: PaneId,
        status: aether_vt::SearchStatus,
    },
    #[cfg(feature = "git")]
    Git {
        pane: PaneId,
        dir: PathBuf,
        status: Result<Option<aether_git::Status>, aether_git::GitError>,
    },
    #[cfg(feature = "preview")]
    Preview(Result<aether_preview::Preview, aether_preview::PreviewError>),
    #[cfg(feature = "ai")]
    AiContext {
        pane: PaneId,
        question: String,
        last: Option<(String, Option<i32>, String)>,
    },
    #[cfg(feature = "ai")]
    Ai {
        request: u64,
        answer: Result<aether_ai::Answer, aether_ai::AiError>,
    },
}

#[derive(Clone)]
pub struct Proxy(EventLoopProxy<UiEvent>);

impl Proxy {
    pub fn send(&self, event: UiEvent) {
        // Fails only while the application is shutting down.
        let _ = self.0.send_event(event);
    }
}

/// Sends events to one window. If it is gone by then, they are dropped.
#[derive(Clone)]
pub struct WinProxy {
    pub proxy: Proxy,
    pub window: WindowId,
}

impl WinProxy {
    pub fn send(&self, event: WinEvent) {
        self.proxy.send(UiEvent::Window(self.window, event));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseTarget {
    Pane(PaneId),
    /// The tab that holds a pane.
    Tab(PaneId),
    /// All tabs of a window but the one that holds a pane.
    OtherTabs(PaneId),
    Window(WindowId),
    Everything,
}

/// A request to close that waits to hear what is running.
struct Closing {
    id: u64,
    target: CloseTarget,
    waiting: usize,
    busy: Vec<String>,
    since: Instant,
}

/// Things a window cannot do itself. Carried out after the current event.
pub enum Request {
    NewWindow {
        cwd: Option<PathBuf>,
    },
    /// Close something, asking first if a program is still running in it.
    Close(CloseTarget),
    /// Close without asking.
    CloseNow(CloseTarget),
    NextWindow(WindowId),
    Reload,
    Hide,
}

/// Stands in for the desktop during the self-test.
#[derive(Default)]
pub struct Sandbox {
    pub clipboard: String,
    pub opened: Option<String>,
}

/// What all windows have in common.
pub struct Shared {
    pub options: Options,
    pub config: Config,
    config_path: Option<PathBuf>,
    config_time: Option<SystemTime>,
    pub keymap: Keymap,
    pub colors: Colors,
    pub proxy: Proxy,
    pub workers: Workers,
    pub host: String,
    pub integration: Option<PathBuf>,
    pub next_pane: PaneId,
    clipboard: Option<arboard::Clipboard>,
    /// The self-test uses this instead of the real clipboard and browser.
    pub sandbox: Option<Sandbox>,
    #[cfg(feature = "plugins")]
    pub plugins: Option<aether_plugin::PluginHost>,
    pub plugin_status: BTreeMap<String, String>,
    #[cfg(feature = "ai")]
    pub ai_requests: u64,
    pub requests: Vec<Request>,
}

pub struct App {
    pub shared: Shared,
    pub windows: Vec<Win>,
    /// The window that last had the keyboard.
    active: Option<WindowId>,
    closing: Option<Closing>,
    closings: u64,
    /// Panes with events to collect.
    reporting: Vec<PaneId>,
    /// A problem from start-up, shown in the first window.
    problem: Option<String>,
    #[cfg(target_os = "macos")]
    menu: Option<crate::menu::MenuBar>,
    smoke: Option<Smoke>,
    exit: ExitCode,
    failure: Option<String>,
}

pub fn run(options: Options) -> Result<ExitCode, String> {
    let config_path = options.config.clone().or_else(Config::default_path);
    // A broken file must not keep the terminal from opening.
    let loaded = config_path.as_deref().map_or(Ok(Config::default()), Config::load);
    let (config, mut problem) = match loaded {
        Ok(config) => (config, None),
        Err(e) => (Config::default(), Some(e.to_string())),
    };
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut builder = EventLoop::<UiEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS as _};
        // AetherTerm brings its own.
        builder.with_default_menu(false);
        if options.smoke.is_some() {
            // Leave the keyboard to whatever the user is doing meanwhile.
            builder.with_activation_policy(ActivationPolicy::Accessory);
            builder.with_activate_ignoring_other_apps(false);
        }
    }
    let event_loop = builder.build().map_err(|e| e.to_string())?;
    let proxy = Proxy(event_loop.create_proxy());
    let notify = proxy.clone();
    aether_render::on_found_fonts(move || notify.send(UiEvent::FontsFound));
    #[cfg(target_os = "macos")]
    crate::macos::extend_delegate(proxy.clone(), config.window.confirm_close);
    let keymap = Keymap::new(&config.keys).unwrap_or_else(|e| {
        problem.get_or_insert(e);
        Keymap::new(&BTreeMap::new()).unwrap_or_default()
    });
    let integration = aether_config::data_dir().map(|d| d.join("shell"));
    let integration = integration.filter(|dir| match aether_pty::install_integration(dir) {
        Ok(()) => true,
        Err(e) => {
            problem.get_or_insert(format!("shell integration is off: {e}"));
            false
        }
    });
    let mut shared = Shared {
        sandbox: options.smoke.is_some().then(Sandbox::default),
        colors: Colors::new(&config.palette().unwrap_or_default()),
        config_time: config_path.as_deref().and_then(modified),
        config,
        config_path,
        keymap,
        proxy,
        workers: Workers::default(),
        host: local_host(),
        integration,
        next_pane: FIRST_PANE,
        clipboard: None,
        #[cfg(feature = "plugins")]
        plugins: None,
        plugin_status: BTreeMap::new(),
        #[cfg(feature = "ai")]
        ai_requests: 0,
        requests: Vec::new(),
        options,
    };
    let problem = shared.start_plugins().err().or(problem);
    let mut app = App {
        smoke: shared.options.smoke.clone().map(Smoke::new),
        shared,
        windows: Vec::new(),
        active: None,
        closing: None,
        closings: 0,
        reporting: Vec::new(),
        #[cfg(target_os = "macos")]
        menu: None,
        problem,
        exit: ExitCode::SUCCESS,
        failure: None,
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    match app.failure {
        Some(e) => Err(e),
        None => Ok(app.exit),
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

impl Shared {
    /// True if the configuration file was edited since it was read.
    pub fn config_changed(&self) -> bool {
        self.config_path.as_deref().and_then(modified) != self.config_time
    }

    /// Opens the configuration file in a text editor. If there is none yet, it
    /// starts as the commented example, which changes nothing.
    pub fn edit_config(&mut self) -> Result<(), String> {
        let path = self.config_path.clone().ok_or("no place for a configuration file")?;
        let error = |e: std::io::Error| format!("{}: {e}", path.display());
        if !path.exists() {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(error)?;
            }
            std::fs::write(&path, include_str!("../../../docs/config.example.toml"))
                .map_err(error)?;
            self.config_time = modified(&path);
        }
        if let Some(sandbox) = &mut self.sandbox {
            sandbox.opened = Some(path.display().to_string());
            return Ok(());
        }
        let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
            ("/usr/bin/open", &["-t"])
        } else if cfg!(windows) {
            ("notepad.exe", &[])
        } else {
            ("xdg-open", &[])
        };
        let mut child =
            std::process::Command::new(program).args(args).arg(&path).spawn().map_err(error)?;
        std::thread::Builder::new().spawn(move || child.wait()).map_err(error)?;
        Ok(())
    }

    fn start_plugins(&mut self) -> Result<(), String> {
        #[cfg(feature = "plugins")]
        {
            self.plugins = None;
            self.plugin_status.clear();
            if !self.config.plugins.enabled {
                return Ok(());
            }
            let dir = self.config.plugins.directory.clone();
            let Some(dir) = dir.or_else(|| Some(aether_config::config_dir()?.join("plugins")))
            else {
                return Ok(());
            };
            let proxy = self.proxy.clone();
            let notify = move |notice| proxy.send(UiEvent::Plugin(notice));
            let grants = self.config.plugins.grants.clone();
            let host = aether_plugin::PluginHost::start(&dir, grants, notify)
                .map_err(|e| format!("plugins: {}: {e}", dir.display()))?;
            self.plugins = Some(host);
        }
        Ok(())
    }

    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        self.clipboard.as_mut()
    }

    pub fn read_clipboard(&mut self) -> Option<String> {
        if let Some(sandbox) = &self.sandbox {
            return Some(sandbox.clipboard.clone()).filter(|t| !t.is_empty());
        }
        self.clipboard()?.get_text().ok().filter(|t| !t.is_empty())
    }

    pub fn write_clipboard(&mut self, text: String) -> bool {
        if let Some(sandbox) = &mut self.sandbox {
            sandbox.clipboard = text;
            return true;
        }
        self.clipboard().is_some_and(|c| c.set_text(text).is_ok())
    }

    /// Hands a reviewed address to the system. No shell is involved.
    pub fn launch(&mut self, url: &str) -> std::io::Result<()> {
        if let Some(sandbox) = &mut self.sandbox {
            sandbox.opened = Some(url.to_owned());
            return Ok(());
        }
        let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
            ("/usr/bin/open", &[])
        } else if cfg!(windows) {
            ("rundll32.exe", &["url.dll,FileProtocolHandler"])
        } else {
            ("xdg-open", &[])
        };
        let mut child = std::process::Command::new(program).args(args).arg(url).spawn()?;
        // Collect the exit status so no zombie stays behind.
        std::thread::Builder::new().spawn(move || child.wait())?;
        Ok(())
    }

    #[cfg(feature = "ai")]
    pub fn ai_client(&self) -> Result<aether_ai::Client, aether_ai::AiError> {
        let ai = &self.config.ai;
        let provider = match ai.provider {
            aether_config::AiProvider::Anthropic => aether_ai::Provider::Anthropic,
            aether_config::AiProvider::OpenaiCompatible => aether_ai::Provider::OpenAiCompatible,
        };
        let env = |name: &str| std::env::var(name).ok();
        aether_ai::Client::new(provider, &ai.endpoint, &ai.model, &ai.api_key_env, env)
    }
}

impl App {
    fn index(&self, id: WindowId) -> Option<usize> {
        self.windows.iter().position(|w| w.id() == id)
    }

    /// The window that has the keyboard, or else the newest.
    fn current(&self) -> Option<usize> {
        self.active.and_then(|id| self.index(id)).or(self.windows.len().checked_sub(1))
    }

    fn say(&mut self, text: impl Into<String>, tone: Tone) {
        if let Some(i) = self.current() {
            self.windows[i].say(text, tone);
        }
    }

    fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        cwd: Option<PathBuf>,
    ) -> Result<(), String> {
        let near = self.current().map(|i| &self.windows[i].view.window);
        let at = near.and_then(|w| {
            let p = w.outer_position().ok()?;
            let step = (CASCADE * w.scale_factor()) as i32;
            Some(PhysicalPosition::new(p.x + step, p.y + step))
        });
        let win = Win::new(&mut self.shared, event_loop, cwd, at)?;
        self.activate(win.id());
        self.windows.push(win);
        Ok(())
    }

    fn activate(&mut self, id: WindowId) {
        self.active = Some(id);
        if self.shared.sandbox.is_some() {
            // The self-test ignores the real keyboard focus.
            self.windows.iter_mut().for_each(|w| w.focused = w.id() == id);
        }
    }

    /// Carries out what windows asked for while handling the last event.
    fn run_requests(&mut self, event_loop: &ActiveEventLoop) {
        for request in std::mem::take(&mut self.shared.requests) {
            match request {
                Request::NewWindow { cwd } => {
                    if let Err(e) = self.open_window(event_loop, cwd) {
                        self.say(e, Tone::Bad);
                    }
                }
                Request::Close(target) => self.ask_close(target, event_loop),
                Request::CloseNow(target) => self.close(target, event_loop),
                Request::NextWindow(id) => {
                    if let Some(i) = self.index(id) {
                        let next = (i + 1) % self.windows.len();
                        self.windows[next].view.window.focus_window();
                        self.activate(self.windows[next].id());
                    }
                }
                Request::Reload => self.reload_config(),
                Request::Hide => {
                    #[cfg(target_os = "macos")]
                    {
                        use winit::platform::macos::ActiveEventLoopExtMacOS as _;
                        event_loop.hide_application();
                    }
                }
            }
        }
    }

    /// The window and panes a target covers.
    fn panes_of(&self, target: CloseTarget) -> Vec<(usize, PaneId)> {
        let in_tabs = |pane: PaneId, others: bool| {
            let found = self.windows.iter().enumerate().find_map(|(i, w)| {
                let layout = w.layout.as_ref()?;
                Some((i, layout, layout.tab_of(pane)?))
            });
            let Some((window, layout, tab)) = found else { return Vec::new() };
            let tabs = layout.tabs().iter().enumerate();
            let chosen = tabs.filter(|(i, _)| (*i == tab) != others);
            chosen.flat_map(|(_, t)| t.panes()).map(|p| (window, p)).collect()
        };
        let all = |keep: &dyn Fn(&Win) -> bool| {
            let windows = self.windows.iter().enumerate().filter(|(_, w)| keep(w));
            windows.flat_map(|(i, w)| w.panes.keys().map(move |p| (i, *p))).collect()
        };
        match target {
            CloseTarget::Pane(pane) => self
                .windows
                .iter()
                .position(|w| w.panes.contains_key(&pane))
                .map_or(Vec::new(), |i| vec![(i, pane)]),
            CloseTarget::Tab(pane) => in_tabs(pane, false),
            CloseTarget::OtherTabs(pane) => in_tabs(pane, true),
            CloseTarget::Window(id) => all(&|w| w.id() == id),
            CloseTarget::Everything => all(&|_| true),
        }
    }

    /// Asks every affected session what it is running. The answers arrive as
    /// events, so a busy session cannot block the window.
    fn ask_close(&mut self, target: CloseTarget, event_loop: &ActiveEventLoop) {
        if !self.shared.config.window.confirm_close {
            return self.close(target, event_loop);
        }
        self.closings += 1;
        let id = self.closings;
        let mut waiting = 0;
        for (window, pane) in self.panes_of(target) {
            let Some(pane) = self.windows[window].panes.get(&pane) else { continue };
            let proxy = self.shared.proxy.clone();
            let reply = move |name| proxy.send(UiEvent::Running { closing: id, name });
            waiting += usize::from(pane.ended.is_none() && pane.session.foreground(reply));
        }
        let since = Instant::now();
        self.closing = Some(Closing { id, target, waiting, busy: Vec::new(), since });
        self.finish_closing(event_loop);
    }

    /// Closes or asks the user, once all sessions have answered.
    fn finish_closing(&mut self, event_loop: &ActiveEventLoop) {
        let late = |c: &Closing| c.since.elapsed() >= ANSWER_TIME;
        let Some(closing) = self.closing.take_if(|c| c.waiting == 0 || late(c)) else { return };
        let Closing { target, waiting, mut busy, .. } = closing;
        if waiting > 0 {
            busy.push("something that does not respond".into());
        }
        if busy.is_empty() {
            return self.close(target, event_loop);
        }
        busy.sort();
        busy.dedup();
        let title = match target {
            CloseTarget::Pane(_) => "Close this pane?",
            CloseTarget::Tab(_) => "Close this tab?",
            CloseTarget::OtherTabs(_) => "Close the other tabs?",
            CloseTarget::Window(_) => "Close this window?",
            CloseTarget::Everything => "Quit AetherTerm?",
        };
        let body = vec![format!("Still running: {}", busy.join(", "))];
        let affected = self.panes_of(target).first().map(|(window, _)| *window);
        let window = match target {
            CloseTarget::Everything => self.current(),
            _ => affected,
        };
        if let Some(i) = window {
            let action = Pending::Close(target);
            self.windows[i].raise(&self.shared);
            self.windows[i].open(Overlay::confirm(title, body, action, false));
        }
    }

    fn close(&mut self, target: CloseTarget, event_loop: &ActiveEventLoop) {
        if target == CloseTarget::Everything {
            return event_loop.exit();
        }
        for (window, pane) in self.panes_of(target) {
            self.windows[window].remove_pane(&mut self.shared, pane);
        }
        // Dropping a window also hangs up whatever is left in it.
        self.windows.retain(|w| !w.panes.is_empty() && CloseTarget::Window(w.id()) != target);
        match self.current() {
            Some(i) => self.activate(self.windows[i].id()),
            None => event_loop.exit(),
        }
    }

    fn reload_config(&mut self) {
        let Some(path) = self.shared.config_path.clone() else { return };
        self.shared.config_time = modified(&path);
        let loaded = Config::load(&path).map_err(|e| e.to_string());
        let loaded = loaded.and_then(|c| Ok((Keymap::new(&c.keys)?, c)));
        let (keymap, config) = match loaded {
            Ok(new) => new,
            // Keep running with the old settings.
            Err(e) => return self.say(e, Tone::Bad),
        };
        let colors = Colors::new(&config.palette().unwrap_or_default());
        let old = std::mem::replace(&mut self.shared.config, config);
        self.shared.keymap = keymap;
        self.shared.colors = colors;
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.menu {
            menu.update(&self.shared.keymap);
        }
        let font = self.shared.config.font.clone();
        let new_font = (&font.family, font.ligatures) != (&old.font.family, old.font.ligatures);
        #[cfg(target_os = "macos")]
        crate::macos::set_confirm(self.shared.config.window.confirm_close);
        let mut missing_font = false;
        let cursor = (self.shared.config.cursor.shape(), self.shared.config.cursor.blink);
        for win in &mut self.windows {
            win.set_option_key(self.shared.config.window.option_as_alt);
            for pane in win.panes.values() {
                let config = &self.shared.config;
                let (palette, policy) = (palette(config, pane.theme), config.policy());
                pane.session.run(move |t| {
                    t.set_palette(palette);
                    t.set_policy(policy);
                    t.set_default_cursor(cursor.0, cursor.1);
                });
            }
            if new_font && let Ok((mut fonts, found)) = Fonts::new(&font.family, 16.0, 1.0) {
                missing_font = !found;
                fonts.set_ligatures(font.ligatures);
                win.view.fonts = fonts;
            }
            win.apply_font_size(&mut self.shared);
        }
        match self.shared.start_plugins() {
            Ok(()) if missing_font => {
                self.say(format!("There is no font called {:?}", font.family), Tone::Warn);
            }
            Ok(()) => self.say("Configuration reloaded", Tone::Good),
            Err(e) => self.say(e, Tone::Bad),
        }
    }

    pub fn finish(&mut self, code: ExitCode, event_loop: &ActiveEventLoop) {
        self.exit = code;
        event_loop.exit();
    }

    // ---- for the self-test, acting on the current window ----

    /// Panics if no window is open, which the self-test checks first.
    pub fn win(&self) -> &Win {
        &self.windows[self.current().unwrap_or(0)]
    }

    pub fn win_mut(&mut self) -> &mut Win {
        let i = self.current().unwrap_or(0);
        &mut self.windows[i]
    }

    pub fn current_index(&self) -> usize {
        self.current().unwrap_or(0)
    }

    /// Runs `f` on the current window and then whatever it asked for.
    pub fn with<R>(
        &mut self,
        event_loop: &ActiveEventLoop,
        f: impl FnOnce(&mut Win, &mut Shared) -> R,
    ) -> R {
        let i = self.current().unwrap_or(0);
        let result = f(&mut self.windows[i], &mut self.shared);
        self.run_requests(event_loop);
        result
    }

    pub fn act(&mut self, action: Action, event_loop: &ActiveEventLoop) {
        self.with(event_loop, |w, cx| w.act(cx, action));
    }

    pub fn key(&mut self, input: KeyInput<'_>, event_loop: &ActiveEventLoop) {
        self.with(event_loop, |w, cx| w.key(cx, input));
    }

    /// Clicks a part of the tab bar.
    pub fn click_bar(&mut self, hit: TabHit, button: MouseButton, event_loop: &ActiveEventLoop) {
        self.with(event_loop, |w, cx| {
            if let Some(at) = w.bar_position(cx, hit) {
                w.mouse_moved(cx, at);
                w.mouse_button(cx, button, true);
                w.mouse_button(cx, button, false);
            }
        });
    }

    /// Clicks a line and column of the open dialog or menu.
    pub fn click_panel(&mut self, line: usize, col: usize, event_loop: &ActiveEventLoop) {
        self.with(event_loop, |w, cx| {
            if let Some(at) = w.panel_position(cx, line, col) {
                w.mouse_moved(cx, at);
                w.mouse_button(cx, MouseButton::Left, true);
                w.mouse_button(cx, MouseButton::Left, false);
            }
        });
    }

    pub fn click(&mut self, col: usize, row: usize, pressed: bool, event_loop: &ActiveEventLoop) {
        self.with(event_loop, |w, cx| {
            if let Some(at) = w.cell_position(cx, col, row) {
                w.mouse_moved(cx, at);
                w.mouse_button(cx, MouseButton::Left, pressed);
            }
        });
    }
}

impl ApplicationHandler<UiEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.windows.is_empty() {
            return;
        }
        #[cfg(target_os = "macos")]
        let mut folders = crate::macos::take_folders().into_iter();
        #[cfg(not(target_os = "macos"))]
        let mut folders = std::iter::empty();
        let directory = folders.next().or_else(|| self.shared.options.directory.clone());
        let directory = directory.or_else(|| {
            // A Finder or Explorer launch starts in a system directory.
            std::env::current_dir().ok().filter(|d| d.parent().is_some())
        });
        #[cfg(target_os = "macos")]
        if self.shared.config.window.menu_bar {
            let proxy = self.shared.proxy.clone();
            self.menu = crate::menu::MenuBar::new(proxy, &self.shared.keymap);
        }
        match self.open_window(event_loop, directory) {
            Ok(()) => {
                if let Some(problem) = self.problem.take() {
                    self.say(problem, Tone::Bad);
                }
                for folder in folders {
                    let _ = self.open_window(event_loop, Some(folder));
                }
            }
            Err(e) => {
                self.failure = Some(e);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UiEvent) {
        match event {
            UiEvent::FontsFound => self.windows.iter().for_each(Win::redraw),
            // Collected once per turn of the event loop, so that a program
            // cannot keep the window busy with them.
            UiEvent::Session(pane, SessionEvent::Terminal) => self.reporting.push(pane),
            UiEvent::Session(pane, event) => {
                if let Some(win) = self.windows.iter_mut().find(|w| w.panes.contains_key(&pane)) {
                    win.session_event(&mut self.shared, pane, event);
                }
            }
            UiEvent::Window(id, event) => {
                if let Some(i) = self.index(id) {
                    self.windows[i].handle(&mut self.shared, event);
                }
            }
            UiEvent::Running { closing, name } => {
                if let Some(c) = self.closing.as_mut().filter(|c| c.id == closing) {
                    c.waiting = c.waiting.saturating_sub(1);
                    c.busy.extend(name.map(|n| clean_text(&n, 60)));
                    self.finish_closing(event_loop);
                }
            }
            #[cfg(target_os = "macos")]
            UiEvent::Menu(action) => {
                use crate::keymap::Action;
                if let Some(i) = self.current() {
                    let in_front = self.windows[i].focused;
                    match action {
                        // Another window is in front, such as the About panel.
                        Action::ClosePane
                        | Action::CloseTab
                        | Action::CloseOtherTabs
                        | Action::CloseWindow
                            if !in_front =>
                        {
                            crate::macos::close_front_window();
                        }
                        Action::Quit
                        | Action::Hide
                        | Action::NewWindow
                        | Action::Settings
                        | Action::ReloadConfig => {
                            self.windows[i].command(&mut self.shared, action);
                        }
                        _ => {
                            if !in_front {
                                self.windows[i].raise(&self.shared);
                            }
                            self.windows[i].command(&mut self.shared, action);
                        }
                    }
                }
            }
            #[cfg(target_os = "macos")]
            UiEvent::OpenFolders => {
                for folder in crate::macos::take_folders() {
                    if let Err(e) = self.open_window(event_loop, Some(folder)) {
                        self.say(e, Tone::Bad);
                    }
                }
            }
            #[cfg(feature = "plugins")]
            UiEvent::Plugin(notice) => match notice {
                aether_plugin::PluginNotice::Status { plugin, text } => {
                    self.shared.plugin_status.insert(plugin, text);
                    self.windows.iter().for_each(Win::redraw);
                }
                aether_plugin::PluginNotice::Failed { plugin, reason } => {
                    self.shared.plugin_status.remove(&plugin);
                    self.say(format!("Plugin {plugin}: {reason}"), Tone::Bad);
                }
            },
        }
        self.run_requests(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(i) = self.index(id) else { return };
        if matches!(event, WindowEvent::Focused(true)) && self.shared.sandbox.is_none() {
            self.active = Some(id);
        }
        self.windows[i].window_event(&mut self.shared, event);
        self.run_requests(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let mut next = None;
        for pane in std::mem::take(&mut self.reporting) {
            if let Some(win) = self.windows.iter_mut().find(|w| w.panes.contains_key(&pane)) {
                win.terminal_events(&mut self.shared, pane);
            }
        }
        self.run_requests(event_loop);
        if let Some(mut smoke) = self.smoke.take() {
            smoke.tick(self, event_loop);
            self.smoke = Some(smoke);
            next = Some(Instant::now() + Duration::from_millis(5));
        }
        if let Some(closing) = &self.closing {
            let due = closing.since + ANSWER_TIME;
            next = [next, Some(due)].into_iter().flatten().min();
            self.finish_closing(event_loop);
        }
        // Sleep until the next thing that changes by itself, if there is one.
        for win in &mut self.windows {
            next = [next, win.tick(&mut self.shared)].into_iter().flatten().min();
        }
        event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}
