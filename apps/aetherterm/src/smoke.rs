//! `--smoke-test`: drives the real window, shell and renderer through every
//! feature and saves screenshots. `tests/smoke.rs` prepares the surroundings.

use crate::app::App;
use crate::keymap::Action;
use crate::overlay::Overlay;
use crate::window::TabHit;
use aether_config::THEMES;
use aether_core::BlockMark;
use aether_input::{Key, KeyAction, KeyInput, Mods, MouseButton};
use aether_layout::Direction;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::ModifiersState;

const STEP_TIMEOUT: Duration = Duration::from_secs(20);

type Start = Box<dyn FnOnce(&mut App, &ActiveEventLoop)>;
type Check = Box<dyn FnMut(&mut App, &ActiveEventLoop) -> bool>;

struct Step {
    name: &'static str,
    start: Option<Start>,
    done: Check,
    shot: bool,
}

pub struct Smoke {
    dir: PathBuf,
    steps: VecDeque<Step>,
    began: Instant,
    shots: usize,
}

fn press(app: &mut App, el: &ActiveEventLoop, key: Key, text: Option<&str>, mods: Mods) {
    app.key(KeyInput { key, text, mods, action: KeyAction::Press }, el);
}

fn type_text(app: &mut App, el: &ActiveEventLoop, text: &str) {
    for c in text.chars() {
        let key = if c == '\n' { Key::Enter } else { Key::Char(c.to_ascii_lowercase()) };
        let typed = c.to_string();
        press(app, el, key, (c != '\n').then_some(&typed), Mods::empty());
    }
}

fn screen(app: &App) -> String {
    app.win().focused().map(|p| p.frame.text()).unwrap_or_default()
}

/// The shell waits at an empty prompt.
fn at_prompt(app: &App) -> bool {
    screen(app).trim_end().ends_with("user>")
}

fn panes(app: &App) -> usize {
    app.win().panes.len()
}

/// Number of tabs and the selected one.
fn tabs(app: &App) -> (usize, usize) {
    app.win().layout.as_ref().map_or((0, 0), |l| (l.tabs().len(), l.active_index()))
}

/// The open menu or dialog has been drawn and contains `text`.
fn shows(app: &App, text: &str) -> bool {
    let w = app.win();
    let drawn = w.overlay.is_some() && w.panel_position(&app.shared, 0, 0).is_some();
    drawn && w.panel.text().contains(text)
}

/// Clicks the line of the open menu or dialog that contains `text`, on it.
fn choose_line(app: &mut App, el: &ActiveEventLoop, text: &str) {
    let shown = app.win().panel.text();
    let found = shown.lines().enumerate().find_map(|(i, line)| {
        let at = line.find(text)?;
        Some((i, line[..at].chars().count() + 1))
    });
    match found {
        Some((line, col)) => app.click_panel(line, col, el),
        None => println!("     no {text:?} in:\n{shown}"),
    }
}

/// Moves the pointer along some points with the left button down.
fn drag(app: &mut App, el: &ActiveEventLoop, points: &[PhysicalPosition<f64>]) {
    app.with(el, |w, cx| {
        for (i, at) in points.iter().enumerate() {
            w.mouse_moved(cx, *at);
            if i == 0 {
                w.mouse_button(cx, MouseButton::Left, true);
            }
        }
        w.mouse_button(cx, MouseButton::Left, false);
    });
}

impl Smoke {
    pub fn new(dir: PathBuf) -> Self {
        let mut smoke = Self { dir, steps: VecDeque::new(), began: Instant::now(), shots: 0 };
        smoke.script();
        smoke
    }

    fn step(
        &mut self,
        name: &'static str,
        start: impl FnOnce(&mut App, &ActiveEventLoop) + 'static,
        mut done: impl FnMut(&App) -> bool + 'static,
    ) {
        self.steps.push_back(Step {
            name,
            start: Some(Box::new(start)),
            done: Box::new(move |app, _| done(app)),
            shot: false,
        });
    }

    fn shot(&mut self) {
        if let Some(step) = self.steps.back_mut() {
            step.shot = true;
        }
    }

    /// Runs a command and waits for `expect` and the next prompt.
    fn command(&mut self, name: &'static str, line: &'static str, expect: &'static str) {
        self.step(
            name,
            move |app, el| type_text(app, el, &format!("{line}\n")),
            move |app| screen(app).contains(expect) && at_prompt(app),
        );
    }

    /// Empties the prompt line.
    fn clear_line(&mut self) {
        self.step(
            "clear the line",
            |app, el| press(app, el, Key::Char('u'), None, Mods::CTRL),
            at_prompt,
        );
    }

    fn action(
        &mut self,
        name: &'static str,
        action: Action,
        done: impl FnMut(&App) -> bool + 'static,
    ) {
        self.step(name, move |app, el| app.act(action, el), done);
    }

    fn escape(&mut self) {
        self.step(
            "close the dialog",
            |app, el| press(app, el, Key::Escape, None, Mods::empty()),
            |app| app.win().overlay.is_none(),
        );
    }

    fn script(&mut self) {
        if std::env::var("AETHER_SMOKE").is_ok_and(|s| s == "pictures") {
            return self.pictures();
        }
        self.step("prompt appears", |_, _| {}, at_prompt);
        // Memory of tabs alone, without what the other steps leave behind.
        match std::env::var("AETHER_SMOKE").as_deref() {
            Ok("tabs") => return self.many_tabs(),
            Ok("windows") => return self.windows(),
            Ok("hiding") => return self.hiding(),
            Ok("mouse") => {
                self.tabs_by_mouse();
                self.panes_by_mouse();
                return self.programs();
            }
            #[cfg(target_os = "macos")]
            Ok("menu") => return self.menu_bar(),
            _ => {}
        }
        self.command("command runs", "echo hello-$((40+2))", "hello-42\n");
        self.latency("typing latency", 60, Duration::from_millis(40));
        self.clear_line();
        // Long enough for the idle clean-up to run before every key.
        self.latency("first key after a pause", 5, Duration::from_millis(1300));
        self.clear_line();
        self.command("styles, Unicode and images", "clear; cat demo.txt", "end of demo");
        self.steps.push_back(Step {
            name: "image is placed",
            start: None,
            done: Box::new(|app, _| app.win().focused().is_some_and(|p| p.frame.images.len() == 2)),
            shot: true,
        });
        self.step(
            "git status in the bar",
            |_, _| {},
            |app| {
                let bar = app.win().status_bar.text();
                bar.contains("main") && bar.contains("~1") && bar.contains("?")
            },
        );
        self.command("failed command is marked", "clear; (exit 3)", "");
        self.step(
            "exit status is shown",
            |_, _| {},
            |app| {
                let marks = app
                    .win()
                    .focused()
                    .is_some_and(|p| p.frame.lines.iter().any(|l| l.mark == BlockMark::Failure));
                marks || app.win().status_bar.text().contains("exit 3")
            },
        );
        self.completion();
        self.previews();
        self.clipboard();
        self.links();
        self.full_screen_program();
        self.splits_and_tabs();
        self.tabs_by_mouse();
        self.panes_by_mouse();
        self.programs();
        #[cfg(target_os = "macos")]
        if std::env::var_os("AETHER_SMOKE").is_none() {
            self.menu_bar();
        }
        self.searching();
        self.hiding();
        self.windows();
        self.output_flood();
        self.many_tabs();
        self.resizing();
        #[cfg(feature = "ai")]
        self.ai();
        #[cfg(feature = "plugins")]
        self.step(
            "plugin reports",
            |_, _| {},
            |app| app.win().status_bar.text().contains("commands"),
        );
        self.crash();
        self.configuration();
        self.action("help", Action::Help, |app| {
            app.win().panel.text().contains("Split to the right")
        });
        self.shot();
        self.escape();
        self.idle();
    }

    /// The pictures in the README. `scripts/make-pictures.sh` prepares the
    /// project they show.
    fn pictures(&mut self) {
        let ready = |app: &App| screen(app).trim_end().ends_with('❯');
        self.step(
            "use the sharpest screen",
            |app, _| {
                let window = &app.win().view.window;
                let sharp = |m: &winit::monitor::MonitorHandle| (m.scale_factor() * 100.0) as u32;
                if let Some(monitor) = window.available_monitors().max_by_key(sharp) {
                    let PhysicalPosition { x, y } = monitor.position();
                    window.set_outer_position(PhysicalPosition::new(x + 80, y + 120));
                }
            },
            ready,
        );
        let run = |smoke: &mut Self, line: &'static str, expect: &'static str| {
            smoke.step("clear", |app, el| type_text(app, el, "clear\n"), {
                move |app| screen(app).trim() == "❯"
            });
            smoke.step(
                "run a command",
                move |app, el| type_text(app, el, &format!("{line}\n")),
                move |app| screen(app).contains(expect) && ready(app),
            );
        };
        let name = |smoke: &mut Self, name: &'static str, color: u8| {
            smoke.step(
                "name the tab",
                move |app, el| {
                    app.act(Action::TabColor(color), el);
                    app.act(Action::RenameTab, el);
                    press(app, el, Key::Backspace, None, Mods::CTRL);
                    type_text(app, el, &format!("{name}\n"));
                },
                move |app| app.win().tab_bar.text().contains(name),
            );
        };
        let no_dialog = |app: &App| app.win().overlay.is_none();
        // Three tabs, the first one split.
        name(self, "orbit", 5);
        self.action("second tab", Action::NewTabWithTheme(3), move |app| {
            tabs(app) == (2, 1) && ready(app)
        });
        name(self, "server", 2);
        run(self, "git log --graph --oneline --all", "First light");
        self.action("third tab", Action::NewTab, move |app| tabs(app) == (3, 2) && ready(app));
        name(self, "notes", 4);
        self.action("first tab", Action::Tab(1), ready);
        run(self, "git diff", "fuel");
        self.action("split right", Action::SplitRight, move |app| panes(app) == 4 && ready(app));
        for _ in 0..3 {
            self.action("make it smaller", Action::Resize(Direction::Right), |_| true);
        }
        run(self, "sizes", "vt");
        self.action("split down", Action::SplitDown, move |app| panes(app) == 5 && ready(app));
        run(self, "git log --graph --oneline --all", "First light");
        self.shot();
        self.action("search", Action::Focus(Direction::Left), |_| true);
        self.action("zoom", Action::ZoomPane, |app| {
            app.win().focused().is_some_and(|p| p.frame.cols > 100)
        });
        self.step(
            "search bar",
            |app, el| {
                app.act(Action::Search, el);
                type_text(app, el, "fuel");
            },
            |app| shows(app, " of "),
        );
        self.shot();
        self.step(
            "close the search bar",
            |app, el| press(app, el, Key::Escape, None, Mods::empty()),
            no_dialog,
        );
        self.action("leave zoom", Action::ZoomPane, ready);
        self.action("themed tab", Action::Tab(2), ready);
        self.step(
            "theme list",
            |app, el| app.click_bar(TabHit::NewMenu, MouseButton::Left, el),
            |app| shows(app, "Dracula"),
        );
        self.shot();
    }

    /// Types characters one at a time and times each until it is on screen.
    fn latency(&mut self, name: &'static str, count: usize, pause: Duration) {
        let mut samples: Vec<Duration> = Vec::new();
        let mut sent: Option<(Instant, u64)> = None;
        let mut next: Option<Instant> = None;
        self.steps.push_back(Step {
            name,
            start: None,
            done: Box::new(move |app, el| {
                if let Some((at, painted)) = sent {
                    let want = format!("user> {}", "x".repeat(samples.len() + 1));
                    if !screen(app).trim_end().ends_with(&want) || app.win().painted == painted {
                        return false;
                    }
                    samples.push(at.elapsed());
                    sent = None;
                    // A fast typist; back-to-back keys would only measure vsync.
                    next = Some(Instant::now() + pause);
                }
                if samples.len() == count {
                    samples.sort();
                    println!(
                        "     key to painted frame: median {:.1?}, p95 {:.1?}, max {:.1?}",
                        samples[count / 2],
                        samples[(count * 95 / 100).min(count - 1)],
                        samples[count - 1]
                    );
                    return true;
                }
                if Instant::now() >= *next.get_or_insert_with(|| Instant::now() + pause) {
                    sent = Some((Instant::now(), app.win().painted));
                    press(app, el, Key::Char('x'), Some("x"), Mods::empty());
                }
                false
            }),
            shot: false,
        });
    }

    fn completion(&mut self) {
        self.step(
            "type a prefix",
            |app, el| type_text(app, el, "cat REA"),
            |app| screen(app).trim_end().ends_with("cat REA"),
        );
        self.action("completion list", Action::Complete, |app| {
            matches!(&app.win().overlay, Some(Overlay::Complete { items, .. })
                if items.iter().any(|i| i.label == "README.md"))
        });
        self.shot();
        self.step(
            "completion is typed",
            |app, el| press(app, el, Key::Tab, None, Mods::empty()),
            |app| app.win().overlay.is_none() && screen(app).trim_end().ends_with("cat README.md"),
        );
        self.clear_line();
    }

    fn previews(&mut self) {
        if !cfg!(feature = "preview") {
            return;
        }
        for (name, file, expect) in [
            ("Markdown preview", "README.md", "Sample project"),
            ("JSON preview", "data.json", "\"name\": \"demo\""),
            ("image preview", "photo.png", "64 × 48"),
        ] {
            self.action("preview prompt", Action::Preview, |app| {
                matches!(app.win().overlay, Some(Overlay::Input { .. }))
            });
            self.step(
                name,
                move |app, el| {
                    press(app, el, Key::Backspace, None, Mods::CTRL);
                    type_text(app, el, &format!("{file}\n"));
                },
                move |app| app.win().overlay.is_some() && app.win().panel.text().contains(expect),
            );
            self.shot();
            self.escape();
        }
    }

    fn clipboard(&mut self) {
        self.step(
            "hostile paste asks first",
            |app, el| {
                let text = "echo one\necho two\u{1b}[201~; echo three";
                app.with(el, |w, cx| w.paste(cx, text.into()));
            },
            |app| app.win().panel.text().contains("control character"),
        );
        self.shot();
        self.step(
            "paste stays at the prompt",
            |app, el| press(app, el, Key::Enter, None, Mods::empty()),
            |app| {
                let text = screen(app);
                text.contains("echo two[201~; echo three") && !text.contains("\none\n")
            },
        );
        self.step(
            "interrupt",
            |app, el| press(app, el, Key::Char('c'), None, Mods::CTRL),
            at_prompt,
        );
        self.command("something to select", "clear; echo select-me now", "select-me now");
        self.step(
            "mouse selects and copies",
            |app, el| {
                let row = app
                    .win()
                    .focused()
                    .and_then(|p| p.frame.lines.iter().position(|l| l.text() == "select-me now"));
                for (col, pressed) in [(0, true), (8, false)] {
                    app.click(col, row.unwrap_or(0), pressed, el);
                }
                app.act(Action::Copy, el);
            },
            |app| app.shared.sandbox.as_ref().is_some_and(|s| s.clipboard == "select-me"),
        );
        self.step(
            "program asks for the clipboard",
            |app, el| type_text(app, el, "printf '\\e]52;c;c3RvbGVu\\a'\n"),
            |app| app.win().panel.text().contains("replace the clipboard"),
        );
        self.shot();
        self.step(
            "stray typing does not answer it",
            |app, el| type_text(app, el, "yyy"),
            |app| app.win().overlay.is_some(),
        );
        // The dialog listens once the keyboard has been quiet for a moment.
        let since = Instant::now;
        let mut began: Option<Instant> = None;
        self.steps.push_back(Step {
            name: "the request is refused",
            start: None,
            done: Box::new(move |app, el| {
                if began.get_or_insert_with(since).elapsed() > Duration::from_secs(1) {
                    press(app, el, Key::Escape, None, Mods::empty());
                }
                app.win().overlay.is_none()
            }),
            shot: false,
        });
        self.command(
            "refusal is remembered",
            "printf '\\e]52;c;c3RvbGVu\\a'; echo quiet",
            "\nquiet",
        );
        self.step(
            "clipboard is unchanged",
            |_, _| {},
            |app| {
                app.win().overlay.is_none()
                    && app.shared.sandbox.as_ref().is_some_and(|s| s.clipboard == "select-me")
            },
        );
    }

    fn links(&mut self) {
        self.command(
            "link is printed",
            "clear; printf '\\e]8;;https://example.com/docs\\aLINK\\e]8;;\\a\\n'",
            "LINK\nuser>",
        );
        self.step(
            "link opens with a modifier click",
            |app, el| {
                let row = app
                    .win()
                    .focused()
                    .and_then(|p| p.frame.lines.iter().position(|l| l.text() == "LINK"));
                app.win_mut().mods = if cfg!(target_os = "macos") {
                    ModifiersState::SUPER
                } else {
                    ModifiersState::CONTROL
                };
                app.click(1, row.unwrap_or(0), true, el);
                app.click(1, row.unwrap_or(0), false, el);
            },
            |app| {
                app.shared.sandbox.as_ref().and_then(|s| s.opened.as_deref())
                    == Some("https://example.com/docs")
            },
        );
        self.step(
            "release the modifier",
            |app, _| app.win_mut().mods = ModifiersState::empty(),
            |_| true,
        );
    }

    /// Uses the real menu bar: items by title, and shortcuts the way AppKit
    /// finds them when a key is pressed.
    #[cfg(target_os = "macos")]
    fn menu_bar(&mut self) {
        use crate::menu::{choose, press as press_key};
        use objc2_app_kit::NSEventModifierFlags as Flags;
        // One of the two test configurations has no menu bar.
        let on = |app: &App| app.shared.config.window.menu_bar;
        type Case = (&'static str, Start, fn(&App) -> bool);
        let mut steps: Vec<Case> = Vec::new();
        steps.push((
            "menu: Shell, New tab",
            Box::new(|_, _| assert!(choose("Shell", "New tab"))),
            |app| tabs(app) == (2, 1) && at_prompt(app),
        ));
        steps.push((
            "menu: Shell, Split to the right",
            Box::new(|_, _| assert!(choose("Shell", "Split to the right"))),
            |app| panes(app) == 3 && at_prompt(app),
        ));
        steps.push((
            "Cmd+W through AppKit",
            Box::new(|_, _| assert!(press_key("w", Flags::Command))),
            |app| panes(app) == 2,
        ));
        steps.push((
            "Cmd+T through AppKit",
            Box::new(|_, _| assert!(press_key("t", Flags::Command))),
            |app| tabs(app) == (3, 2) && at_prompt(app),
        ));
        steps.push((
            "menu: Window, Previous tab",
            Box::new(|_, _| assert!(choose("Window", "Previous tab"))),
            |app| tabs(app) == (3, 1),
        ));
        steps.push((
            "Cmd+F through AppKit",
            Box::new(|_, _| assert!(press_key("f", Flags::Command))),
            |app| matches!(app.win().overlay, Some(Overlay::Search { .. })),
        ));
        steps.push((
            "Cmd+V goes into the search bar",
            Box::new(|app, _| {
                if let Some(s) = &mut app.shared.sandbox {
                    s.clipboard = "from-the-menu".into();
                }
                assert!(press_key("v", Flags::Command));
            }),
            |app| app.win().panel.text().contains("from-the-menu"),
        ));
        for left in [2, 1] {
            let done: fn(&App) -> bool =
                if left == 2 { |app| panes(app) == 2 } else { |app| panes(app) == 1 };
            steps.push((
                "menu: Shell, Close pane",
                Box::new(|_, _| assert!(choose("Shell", "Close pane"))),
                done,
            ));
        }
        steps.push((
            "menu: Settings",
            Box::new(|_, _| assert!(choose("AetherTerm", "Settings"))),
            |app| {
                app.shared
                    .sandbox
                    .as_ref()
                    .and_then(|s| s.opened.as_deref())
                    .is_some_and(|p| p.ends_with("config.toml"))
            },
        ));
        for (name, start, done) in steps {
            self.step(
                name,
                move |app, el| {
                    if on(app) {
                        start(app, el)
                    }
                },
                move |app| !on(app) || done(app),
            );
        }
    }

    /// Everything the tab bar does with the mouse.
    fn tabs_by_mouse(&mut self) {
        let bar = |hit: TabHit, button: MouseButton| {
            move |app: &mut App, el: &ActiveEventLoop| app.click_bar(hit, button, el)
        };
        let (left, right) = (MouseButton::Left, MouseButton::Right);
        let no_dialog = |app: &App| app.win().overlay.is_none();
        fn color(app: &App, tab: usize) -> u8 {
            app.win().layout.as_ref().and_then(|l| l.tabs().get(tab)).map_or(0, |t| t.color)
        }
        self.step(
            "one tab still shows the tab bar",
            |_, _| {},
            |app| app.win().tab_bar.text().contains('×') && app.win().tab_bar.text().contains('+'),
        );
        self.step("plus opens a tab", bar(TabHit::New, left), |app| {
            tabs(app) == (2, 1) && at_prompt(app)
        });
        self.step("right click on a tab", bar(TabHit::Tab(1), right), |app| {
            shows(app, "Rename tab")
        });
        self.shot();
        self.step(
            "tab colors",
            |app, el| choose_line(app, el, "Tab color"),
            |app| shows(app, "Orange"),
        );
        self.shot();
        self.step(
            "tab gets a color",
            |app, el| choose_line(app, el, "Orange"),
            move |app| color(app, 1) == 2 && no_dialog(app),
        );
        self.step(
            "double click renames a tab",
            |app, el| {
                app.click_bar(TabHit::Tab(1), MouseButton::Left, el);
                app.click_bar(TabHit::Tab(1), MouseButton::Left, el);
            },
            |app| matches!(app.win().overlay, Some(Overlay::Input { .. })),
        );
        self.step(
            "tab has its new name",
            |app, el| type_text(app, el, "build\n"),
            move |app| no_dialog(app) && app.win().tab_bar.text().contains("build"),
        );
        self.step(
            "a program does not change the name",
            |app, el| type_text(app, el, "clear; printf '\\e]2;other\\a'; echo titled\n"),
            |app| {
                let bar = app.win().tab_bar.text();
                screen(app).contains("titled\nuser>")
                    && bar.contains("build")
                    && !bar.contains("other")
            },
        );
        self.step(
            "tab is dragged to the front",
            |app, el| {
                let (w, cx) = (app.win(), &app.shared);
                let points = [TabHit::Tab(1), TabHit::Tab(0)].map(|hit| w.bar_position(cx, hit));
                let points: Vec<_> = points.into_iter().flatten().collect();
                drag(app, el, &points);
            },
            |app| tabs(app) == (2, 0) && color(app, 0) == 2,
        );
        self.step("arrow lists the themes", bar(TabHit::NewMenu, left), |app| {
            shows(app, "Dracula")
        });
        self.shot();
        self.step(
            "new tab with a theme",
            |app, el| choose_line(app, el, "Dracula"),
            |app| {
                let want = THEMES[1].palette().background.packed();
                let shown = app.win().focused().is_some_and(|p| p.frame.background == want);
                tabs(app) == (3, 1) && shown && at_prompt(app)
            },
        );
        self.shot();
        self.step(
            "tab is named after its program",
            |app, el| type_text(app, el, "sleep 300\n"),
            |app| app.win().tab_bar.text().contains("sleep 300"),
        );
        self.step("closing a busy tab asks", bar(TabHit::Close(1), left), |app| {
            shows(app, "Still running: sleep")
        });
        self.shot();
        self.step(
            "Cancel keeps the tab",
            |app, el| choose_line(app, el, "Cancel"),
            move |app| no_dialog(app) && tabs(app).0 == 3,
        );
        self.action("quitting asks too", Action::Quit, |app| shows(app, "Quit AetherTerm?"));
        self.escape();
        self.step("cross asks again", bar(TabHit::Close(1), left), |app| {
            shows(app, "Still running")
        });
        self.step(
            "Close anyway closes the tab",
            |app, el| choose_line(app, el, "Close anyway"),
            |app| tabs(app).0 == 2,
        );
        self.step("cross closes an idle tab at once", bar(TabHit::Close(0), left), move |app| {
            tabs(app) == (1, 0) && no_dialog(app) && color(app, 0) == 0
        });
        for n in [2, 3] {
            self.action("more tabs", Action::NewTab, move |app| tabs(app).0 == n && at_prompt(app));
        }
        self.step("middle click closes a tab", bar(TabHit::Tab(0), MouseButton::Middle), |app| {
            tabs(app).0 == 2
        });
        self.action("close other tabs", Action::CloseOtherTabs, |app| tabs(app).0 == 1);
    }

    /// The context menu, selecting, and things that can be dragged.
    fn panes_by_mouse(&mut self) {
        let no_dialog = |app: &App| app.win().overlay.is_none();
        self.command("text to select", "clear; seq 1 300", "\n300\n");
        self.step(
            "right click in a pane",
            |app, el| {
                app.with(el, |w, cx| {
                    if let Some(at) = w.cell_position(cx, 20, 5) {
                        w.mouse_moved(cx, at);
                        w.mouse_button(cx, MouseButton::Right, true);
                        w.mouse_button(cx, MouseButton::Right, false);
                    }
                });
            },
            |app| shows(app, "Select all"),
        );
        self.shot();
        self.step(
            "select all",
            |app, el| {
                choose_line(app, el, "Select all");
                app.act(Action::Copy, el);
            },
            move |app| {
                let copied = app.shared.sandbox.as_ref().map_or("", |s| s.clipboard.as_str());
                no_dialog(app) && copied.contains("1\n2\n3\n") && copied.contains("\n299\n300\n")
            },
        );
        self.step(
            "Shift and click extends the selection",
            |app, el| {
                let first = app
                    .win()
                    .focused()
                    .and_then(|p| p.frame.lines.iter().position(|l| l.text() == "290"));
                let row = first.unwrap_or(0);
                app.click(0, row, true, el);
                app.click(0, row, false, el);
                app.win_mut().mods = ModifiersState::SHIFT;
                app.click(2, row + 1, true, el);
                app.click(2, row + 1, false, el);
                app.win_mut().mods = ModifiersState::empty();
                app.act(Action::Copy, el);
            },
            |app| app.shared.sandbox.as_ref().is_some_and(|s| s.clipboard == "290\n291"),
        );
        self.action("scroll back", Action::PageUp, |app| {
            app.win().focused().is_some_and(|p| p.frame.scroll_offset > 0)
        });
        self.step(
            "scroll bar is dragged to the top",
            |app, el| {
                let size = app.win().view.window.inner_size();
                let x = f64::from(size.width) - 2.0;
                let at = |share: f64| PhysicalPosition::new(x, f64::from(size.height) * share);
                drag(app, el, &[at(0.8), at(0.4), at(0.0)]);
            },
            |app| {
                app.win().focused().is_some_and(|p| {
                    p.frame.scroll_total > 0 && p.frame.scroll_offset == p.frame.scroll_total
                })
            },
        );
        self.action("back down", Action::ScrollToBottom, at_prompt);
        self.step(
            "selection scrolls on while the mouse rests",
            |app, el| {
                app.click(0, 3, true, el);
                let at = PhysicalPosition::new(50.0, -5.0);
                app.with(el, |w, cx| w.mouse_moved(cx, at));
            },
            |app| app.win().focused().is_some_and(|p| p.frame.scroll_offset > 8),
        );
        self.step(
            "release",
            |app, el| {
                app.with(el, |w, cx| w.mouse_button(cx, MouseButton::Left, false));
                app.act(Action::ScrollToBottom, el);
            },
            at_prompt,
        );
        self.action("split", Action::SplitRight, |app| panes(app) == 2 && at_prompt(app));
        self.step(
            "divider is dragged",
            |app, el| {
                let (w, cx) = (app.win(), &app.shared);
                let points = [0, 1].map(|col| w.cell_position(cx, col, 5));
                if let [Some(a), Some(b)] = points {
                    let pad = f64::from(cx.config.window.padding) * w.view.window.scale_factor();
                    let edge = a.x - (b.x - a.x) / 2.0 - pad - 1.0;
                    let at = |x: f64| PhysicalPosition::new(x, a.y);
                    drag(app, el, &[at(edge), at(edge * 0.8), at(edge * 0.5)]);
                }
            },
            |app| {
                let cols = |wide: bool| {
                    let sizes = app.win().panes.values().map(|p| p.frame.cols);
                    if wide { sizes.max() } else { sizes.min() }
                };
                cols(true) > cols(false).map(|c| 2 * c)
            },
        );
        self.shot();
        self.action("close the split", Action::ClosePane, |app| panes(app) == 1 && at_prompt(app));
    }

    /// What can go wrong between the window and a running program.
    fn programs(&mut self) {
        #[cfg(target_os = "macos")]
        self.step(
            "the Dock may quit an idle terminal",
            |_, _| assert_eq!(crate::macos::may_quit(), Some(true)),
            |app| app.win().overlay.is_none(),
        );
        self.step(
            "a program that shows its input",
            |app, el| type_text(app, el, "clear; printf '\\e[?1002h\\e[?1006h'; cat -v\n"),
            |app| app.win().focused().is_some_and(|p| p.frame.modes.mouse == 1002),
        );
        self.step(
            "the key for completions reaches it",
            |app, el| {
                press(app, el, Key::Char(' '), Some(" "), Mods::CTRL);
                press(app, el, Key::Enter, None, Mods::empty());
            },
            |app| screen(app).contains("^@"),
        );
        self.step(
            "it hears of a button released elsewhere",
            |app, el| {
                app.click(4, 4, true, el);
                app.with(el, |w, cx| {
                    w.mouse_moved(cx, PhysicalPosition::new(60.0, -40.0));
                    w.mouse_button(cx, MouseButton::Left, false);
                });
                press(app, el, Key::Enter, None, Mods::empty());
            },
            |app| {
                let text = screen(app);
                text.contains("^[[<0;5;5M") && text.contains(";1m")
            },
        );
        #[cfg(target_os = "macos")]
        {
            self.step(
                "the Dock must ask while it runs",
                |_, _| assert_eq!(crate::macos::may_quit(), Some(false)),
                |app| shows(app, "Quit AetherTerm?") && shows(app, "cat"),
            );
            self.escape();
        }
        self.step("it ends", |app, el| press(app, el, Key::Char('c'), None, Mods::CTRL), at_prompt);
        self.command("mouse off", "printf '\\e[?1002l\\e[?1006l'; clear", "");
        // A tab that closes by itself must not take an open dialog with it.
        self.action("second tab", Action::NewTab, |app| tabs(app) == (2, 1) && at_prompt(app));
        self.step(
            "it will close soon",
            |app, el| {
                type_text(app, el, "sleep 0.7; exit\n");
                app.act(Action::PreviousTab, el);
                app.act(Action::Search, el);
                type_text(app, el, "kept");
            },
            |app| tabs(app) == (2, 0) && shows(app, "kept"),
        );
        self.step(
            "the search bar stays",
            |_, _| {},
            |app| tabs(app) == (1, 0) && shows(app, "kept"),
        );
        self.escape();
        // Typing on makes completions on their way useless.
        let mut since: Option<Instant> = None;
        self.steps.push_back(Step {
            name: "late completions are dropped",
            start: Some(Box::new(|app, el| {
                type_text(app, el, "cat REA");
                app.act(Action::Complete, el);
                type_text(app, el, "D");
            })),
            done: Box::new(move |app, _| {
                assert!(app.win().overlay.is_none());
                let typed = screen(app).trim_end().ends_with("cat READ");
                typed && since.get_or_insert_with(Instant::now).elapsed().as_millis() > 400
            }),
            shot: false,
        });
        self.clear_line();
    }

    /// What is given back when nobody looks, and that it comes back.
    fn hiding(&mut self) {
        self.command("text in a tab", "clear; echo still-here", "still-here\n");
        self.action("look at another tab", Action::NewTab, |app| {
            tabs(app) == (2, 1) && at_prompt(app)
        });
        self.step(
            "a tab in the background gives up its picture",
            |app, _| {
                let long_ago = Instant::now().checked_sub(Duration::from_secs(60));
                let panes = app.win_mut().panes.values_mut();
                panes.filter(|p| p.unseen.is_some()).for_each(|p| p.unseen = long_ago);
            },
            |app| {
                let asleep = |p: &&crate::pane::Pane| p.asleep && p.frame.lines.is_empty();
                app.win().panes.values().filter(asleep).count() == 1
            },
        );
        self.action("and has it again when shown", Action::PreviousTab, |app| {
            screen(app).contains("still-here\n") && at_prompt(app)
        });
        self.action("back to the other tab", Action::NextTab, at_prompt);
        self.action("close it", Action::ClosePane, |app| tabs(app) == (1, 0));
        self.memory("memory before hiding the window");
        self.step(
            "a window that cannot be seen gives up its picture",
            |app, _| app.win_mut().view.painter.conceal(0xff00_0000),
            |_| true,
        );
        self.memory("memory of a hidden window");
        for (name, fails) in [("it draws again", false), ("a GPU failure is survived", true)] {
            let painted = std::rc::Rc::new(std::cell::Cell::new(u64::MAX));
            let before = painted.clone();
            self.step(
                name,
                move |app, el| {
                    before.set(app.win().painted);
                    if fails {
                        let _ = app.win_mut().view.painter.fail();
                    }
                    type_text(app, el, "clear; echo drawn-again\n");
                },
                move |app| {
                    let drawn = app.win().painted > painted.get();
                    drawn && screen(app).contains("drawn-again\n") && at_prompt(app)
                },
            );
        }
        self.step(
            "without a word about it",
            |_, _| {},
            |app| !app.win().status_bar.text().contains("GPU"),
        );
        self.shot();
    }

    fn searching(&mut self) {
        self.command(
            "text to search",
            "clear; seq 1 400 | sed 's/^/row /'; echo 'if a != b && c -> d { e => f }'",
            "e => f }",
        );
        self.action("search bar", Action::Search, |app| {
            matches!(app.win().overlay, Some(Overlay::Search { .. }))
        });
        self.step(
            "search finds the newest match",
            |app, el| type_text(app, el, "ROW 1"),
            // Capitals make the search exact.
            |app| app.win().panel.text().contains("not found"),
        );
        self.step(
            "search ignores case",
            |app, el| {
                press(app, el, Key::Backspace, None, Mods::CTRL);
                type_text(app, el, "row 12");
            },
            |app| {
                // 12 and 120 to 129, the newest selected and scrolled to.
                app.win().panel.text().contains("11 of 11") && screen(app).contains("row 129")
            },
        );
        self.shot();
        for _ in 0..10 {
            self.step(
                "older match",
                |app, el| press(app, el, Key::Enter, None, Mods::empty()),
                |_| true,
            );
        }
        self.step(
            "oldest match is shown",
            |_, _| {},
            |app| app.win().panel.text().contains("1 of 11") && screen(app).contains("\nrow 12\n"),
        );
        self.step(
            "paste into the search bar",
            |app, el| {
                if let Some(s) = &mut app.shared.sandbox {
                    s.clipboard = "3".into();
                }
                let mods =
                    if cfg!(target_os = "macos") { Mods::SUPER } else { Mods::CTRL | Mods::SHIFT };
                press(app, el, Key::Char('v'), None, mods);
            },
            |app| app.win().panel.text().contains("1 of 1\n") && screen(app).contains("row 123"),
        );
        self.escape();
        self.step(
            "typing returns to the prompt",
            |app, el| press(app, el, Key::Char('u'), None, Mods::CTRL),
            at_prompt,
        );
        self.shot();
    }

    fn windows(&mut self) {
        let count = |app: &App| app.windows.len();
        self.command("mark the first window", "clear; echo window-one", "window-one");
        self.memory("memory with one window");
        self.action("new window", Action::NewWindow, move |app| count(app) == 2 && at_prompt(app));
        self.command("second window works", "pwd; echo window-two", "project\nwindow-two");
        self.shot();
        self.memory("memory with two windows");
        self.action("tab in the second window", Action::NewTab, |app| {
            panes(app) == 2 && at_prompt(app)
        });
        self.action("back to the first window", Action::NextWindow, |app| {
            screen(app).contains("window-one") && panes(app) == 1
        });
        self.action("second window again", Action::NextWindow, |app| panes(app) == 2);
        for left in [1, 0] {
            self.step(
                "exit closes tab, then window",
                |app, el| type_text(app, el, "exit\n"),
                move |app| if left == 1 { panes(app) == 1 } else { count(app) == 1 },
            );
        }
        self.step(
            "first window is still there",
            |_, _| {},
            |app| screen(app).contains("window-one") && at_prompt(app),
        );
        self.memory("memory after closing it");
        for _ in 0..5 {
            self.action("open a window", Action::NewWindow, move |app| {
                count(app) == 2 && at_prompt(app)
            });
            self.action("close it", Action::ClosePane, move |app| count(app) == 1);
        }
        self.memory("memory after five more");
    }

    fn full_screen_program(&mut self) {
        self.step(
            "full-screen program",
            |app, el| type_text(app, el, "less README.md\n"),
            |app| {
                app.win().focused().is_some_and(|p| p.frame.modes.alt_screen)
                    && screen(app).contains("Sample project")
            },
        );
        self.step(
            "screen is restored",
            |app, el| type_text(app, el, "q"),
            |app| {
                app.win().focused().is_some_and(|p| !p.frame.modes.alt_screen)
                    && screen(app).contains("LINK")
                    && at_prompt(app)
            },
        );
    }

    fn splits_and_tabs(&mut self) {
        self.action("split right", Action::SplitRight, |app| panes(app) == 2 && at_prompt(app));
        self.command("second pane works", "pwd; echo pane-two", "pane-two\n");
        self.action("split down", Action::SplitDown, |app| panes(app) == 3 && at_prompt(app));
        self.command("third pane works", "echo pane-three", "pane-three\n");
        self.shot();
        self.action("focus moves left", Action::Focus(Direction::Left), |app| {
            screen(app).contains("LINK")
        });
        self.action("zoom", Action::ZoomPane, |app| {
            let full = app.win().focused().is_some_and(|p| p.frame.cols > 80);
            full && app.win().layout.as_ref().and_then(|l| l.active()).is_some_and(|t| t.zoomed)
        });
        self.action("leave zoom", Action::ZoomPane, |app| {
            app.win().focused().is_some_and(|p| p.frame.cols < 80)
        });
        for left in [2, 1] {
            self.action("focus moves right", Action::Focus(Direction::Right), |_| true);
            self.step(
                "exit closes the pane",
                |app, el| type_text(app, el, "exit\n"),
                move |app| panes(app) == left,
            );
        }
        self.action("new tab", Action::NewTab, |app| {
            app.win().tab_bar.text().matches("project").count() == 2
                && panes(app) == 2
                && at_prompt(app)
        });
        self.shot();
        self.action("first tab again", Action::Tab(1), |app| screen(app).contains("LINK"));
        self.action("second tab", Action::NextTab, |app| !screen(app).contains("LINK"));
        self.action("close tab", Action::ClosePane, |app| {
            panes(app) == 1 && screen(app).contains("LINK")
        });
    }

    fn output_flood(&mut self) {
        let mut began = None;
        self.steps.push_back(Step {
            name: "output flood",
            start: Some(Box::new(|app, el| {
                type_text(app, el, "clear; seq 1 999999; echo flood-done\n");
            })),
            done: Box::new(move |app, _| {
                let began = began.get_or_insert_with(Instant::now);
                let done = screen(app).contains("999999\nflood-done") && at_prompt(app);
                if done {
                    println!("     one million lines in {:.2?}", began.elapsed());
                }
                done && app.win().focused().is_some_and(|p| p.frame.scroll_total == 10_000)
            }),
            shot: false,
        });
        self.action("scroll back", Action::PageUp, |app| {
            app.win().focused().is_some_and(|p| p.frame.scroll_offset > 0)
        });
        self.action("jump to the prompt", Action::PreviousPrompt, |app| {
            app.win().focused().is_some_and(|p| p.frame.scroll_offset > 0)
        });
        self.action("back to the bottom", Action::ScrollToBottom, |app| {
            app.win().focused().is_some_and(|p| p.frame.scroll_offset == 0)
        });
        self.action("clear scrollback", Action::ClearScrollback, |app| {
            app.win().focused().is_some_and(|p| p.frame.scroll_total == 0)
        });
    }

    /// Memory with many tabs: fresh, full of scrollback, and closed again.
    fn many_tabs(&mut self) {
        const TABS: usize = 20;
        self.memory("memory with one tab");
        for n in 2..=TABS {
            self.action("one more tab", Action::NewTab, move |app| {
                panes(app) == n && at_prompt(app)
            });
        }
        self.memory("memory with twenty tabs");
        for _ in 0..TABS {
            self.action("switch tabs", Action::NextTab, at_prompt);
            self.command(
                "fill the scrollback",
                "clear; yes 'a fairly typical line of program output, sixty characters.' | head -12000; echo filled",
                "\nfilled",
            );
        }
        self.step(
            "every tab is full",
            |_, _| {},
            |app| app.win().panes.values().all(|p| p.frame.scroll_total == 10_000),
        );
        self.memory("memory with twenty full tabs");
        for n in (1..TABS).rev() {
            self.action("close a tab", Action::ClosePane, move |app| panes(app) == n);
        }
        self.action("clear scrollback", Action::ClearScrollback, |app| {
            app.win().focused().is_some_and(|p| p.frame.scroll_total == 0)
        });
        self.memory("memory after closing them");
    }

    /// Reports the footprint once the window has been still for a moment.
    fn memory(&mut self, name: &'static str) {
        let mut began: Option<Instant> = None;
        self.steps.push_back(Step {
            name,
            start: None,
            done: Box::new(move |_, _| {
                if began.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(3) {
                    return false;
                }
                let id = std::process::id().to_string();
                if cfg!(target_os = "macos")
                    && let Ok(out) =
                        std::process::Command::new("/usr/bin/footprint").arg(id).output()
                    && let Some(line) = String::from_utf8_lossy(&out.stdout)
                        .lines()
                        .find_map(|l| l.split_once("Footprint: ").map(|(_, v)| v.to_owned()))
                {
                    println!("     {}", line.split(" (").next().unwrap_or_default());
                }
                true
            }),
            shot: false,
        });
    }

    fn resizing(&mut self) {
        self.step(
            "window resize reaches the shell",
            |app, _| {
                let window = &app.win().view.window;
                let size = window.inner_size();
                let smaller = PhysicalSize::new(size.width * 3 / 4, size.height * 3 / 4);
                let _ = window.request_inner_size(smaller);
            },
            |app| app.win().focused().is_some_and(|p| p.frame.cols < 100),
        );
        let mut asked = false;
        self.steps.push_back(Step {
            name: "stty agrees",
            start: None,
            done: Box::new(move |app, el| {
                if !asked && at_prompt(app) {
                    asked = true;
                    type_text(app, el, "clear; stty size\n");
                }
                let size =
                    app.win().focused().map(|p| format!("{} {}", p.frame.rows, p.frame.cols));
                asked && size.is_some_and(|s| screen(app).contains(&s))
            }),
            shot: false,
        });
        self.action("bigger font", Action::FontBigger, |app| {
            app.win().focused().is_some_and(|p| p.frame.rows < 21)
        });
        self.action("normal font", Action::FontReset, |app| {
            app.win().focused().is_some_and(|p| p.frame.rows == 21)
        });
    }

    #[cfg(feature = "ai")]
    fn ai(&mut self) {
        self.command(
            "a failure to ask about",
            "clear; export API_TOKEN=abc123; ls missing",
            "No such file",
        );
        self.action("AI question", Action::AskAi, |app| {
            matches!(app.win().overlay, Some(Overlay::Input { .. }))
        });
        self.step(
            "AI request is shown first",
            |app, el| type_text(app, el, "why did this fail?\n"),
            |app| {
                let panel = app.win().panel.text();
                matches!(app.win().overlay, Some(Overlay::AiReview { .. }))
                    && panel.contains("why did this fail?")
                    && panel.contains("secrets masked")
                    && !panel.contains("abc123")
            },
        );
        self.shot();
        self.step(
            "AI answer",
            |app, el| press(app, el, Key::Enter, None, Mods::empty()),
            |app| app.win().panel.text().contains("echo from-the-model"),
        );
        self.shot();
        self.step(
            "AI command is typed, not run",
            |app, el| press(app, el, Key::Enter, None, Mods::empty()),
            |app| screen(app).trim_end().ends_with("user> echo from-the-model"),
        );
        self.clear_line();
    }

    fn crash(&mut self) {
        self.action("tab for the crash test", Action::NewTab, |app| {
            panes(app) == 2 && at_prompt(app)
        });
        self.step(
            "a crashed session is contained",
            |app, _| {
                if let Some(pane) = app.win().focused() {
                    // Slicing past the end stands in for an engine bug.
                    pane.session.run(|t| {
                        let empty: &[u8] = &[];
                        let at = t.size().0;
                        std::hint::black_box(empty[at]);
                    });
                }
            },
            |app| app.win().focused().is_some_and(|p| p.ended.is_some()),
        );
        self.step(
            "other sessions survive",
            |app, el| press(app, el, Key::Enter, None, Mods::empty()),
            |app| panes(app) == 1,
        );
        self.command("shell still answers", "clear; echo alive", "alive\n");
    }

    fn configuration(&mut self) {
        let write = |app: &App, text: &str| {
            if let Some(path) = &app.shared.options.config {
                let old = std::fs::read_to_string(path).unwrap_or_default();
                let _ = std::fs::write(path, old + text);
            }
        };
        self.step(
            "configuration reload",
            move |app, el| {
                write(app, "\n[theme]\nbackground = \"#301030\"\n");
                app.act(Action::ReloadConfig, el);
            },
            |app| app.win().focused().is_some_and(|p| p.frame.background == 0xff30_1030),
        );
        self.step(
            "broken configuration is reported",
            move |app, el| {
                write(app, "\nnonsense = [\n");
                app.act(Action::ReloadConfig, el);
            },
            |app| {
                app.win().status_bar.text().contains("config.toml: line ")
                    && app.win().focused().is_some_and(|p| p.frame.background == 0xff30_1030)
            },
        );
    }

    /// Nothing may be painted while nothing happens.
    fn idle(&mut self) {
        let mut window: Option<(Instant, u64)> = None;
        let settle = Instant::now;
        let mut began: Option<Instant> = None;
        self.steps.push_back(Step {
            name: "no painting while idle",
            start: None,
            done: Box::new(move |app, _| {
                // Let the last status message expire first.
                if began.get_or_insert_with(settle).elapsed() < Duration::from_secs(8) {
                    return false;
                }
                let (at, painted) = *window.get_or_insert((Instant::now(), app.win().painted));
                if app.win().painted != painted {
                    window = None;
                    return false;
                }
                at.elapsed() >= Duration::from_secs(2)
            }),
            shot: false,
        });
    }

    pub fn tick(&mut self, app: &mut App, el: &ActiveEventLoop) {
        if app.windows.is_empty() {
            return;
        }
        let Some(step) = self.steps.front_mut() else {
            println!("all smoke test steps passed");
            return app.finish(ExitCode::SUCCESS, el);
        };
        if let Some(start) = step.start.take() {
            start(app, el);
        }
        if (step.done)(app, el) {
            println!("ok   {} ({:.0?})", step.name, self.began.elapsed());
            let (name, shot) = (step.name, step.shot);
            self.steps.pop_front();
            // Taking pictures would show up in the memory figures.
            if shot && std::env::var("AETHER_SMOKE").map_or(true, |s| s == "pictures") {
                self.save(app, name);
            }
            self.began = Instant::now();
        } else if self.began.elapsed() > STEP_TIMEOUT {
            println!("FAIL {}", step.name);
            println!("--- screen\n{}", screen(app));
            println!("--- panel\n{}", app.win().panel.text());
            println!("--- status bar\n{}", app.win().status_bar.text());
            self.save(app, "failure");
            app.finish(ExitCode::FAILURE, el);
        }
    }

    fn save(&mut self, app: &mut App, name: &str) {
        self.shots += 1;
        let file =
            format!("{:02}-{}.png", self.shots, name.to_lowercase().replace([' ', ','], "-"));
        let path = self.dir.join(file);
        let drawn = {
            let i = app.current_index();
            app.windows[i].draw(&mut app.shared, true)
        };
        let Some((w, h, pixels)) = drawn else {
            println!("     no screenshot of {name:?}");
            return;
        };
        if let Err(e) = image::save_buffer(&path, &pixels, w, h, image::ColorType::Rgba8) {
            println!("     could not save {}: {e}", path.display());
        }
    }
}
