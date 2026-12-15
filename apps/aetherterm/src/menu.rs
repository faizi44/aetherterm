//! The macOS menu bar.
//!
//! Every item carries an [`Action`], so choosing it does exactly what its
//! shortcut does. macOS looks for shortcuts here before the window sees the
//! key, and shows them next to the items.
#![allow(unsafe_code)] // AppKit calls; each has a SAFETY note.

use crate::app::{Proxy, UiEvent};
use crate::keymap::{Action, Keymap, TAB_COLORS};
use aether_config::THEMES;
use aether_input::{Key, Mods};
use aether_layout::Direction;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem, NSWindow};
use objc2_foundation::NSString;

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class does not
    // implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AetherTermMenuTarget"]
    #[ivars = Proxy]
    struct Target;

    // SAFETY: NSObjectProtocol has no safety requirements.
    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        // SAFETY: AppKit calls menu actions with the menu item as only argument.
        #[unsafe(method(choose:))]
        fn choose(&self, item: &NSMenuItem) {
            if let Some(action) = usize::try_from(item.tag()).ok().and_then(Action::from_index) {
                self.ivars().send(UiEvent::Menu(action));
            }
        }
    }
);

enum Entry {
    Do(Action),
    /// An action macOS itself provides, sent to whatever has the focus.
    System(&'static str, Sel, &'static str, NSEventModifierFlags),
    Line,
    Sub(&'static str, Vec<Action>),
    Services,
}

/// Keeps the object alive that menu items report to.
pub struct MenuBar {
    target: Retained<Target>,
}

impl MenuBar {
    /// Builds the menu bar. `None` away from the main thread.
    pub fn new(proxy: Proxy, keymap: &Keymap) -> Option<Self> {
        let main = MainThreadMarker::new()?;
        // Windows have AetherTerm's own tabs. Without this, macOS turns new
        // windows into its tabs in full screen.
        NSWindow::setAllowsAutomaticWindowTabbing(false, main);
        let target = Target::alloc(main).set_ivars(proxy);
        // SAFETY: plain `init` of NSObject.
        let target: Retained<Target> = unsafe { msg_send![super(target), init] };
        let bar = Self { target };
        bar.update(keymap);
        Some(bar)
    }

    /// Rebuilds the menus, for example after shortcuts have changed.
    pub fn update(&self, keymap: &Keymap) {
        use Entry::{Do, Line, Services, Sub, System};
        let main = self.target.mtm();
        let app = NSApplication::sharedApplication(main);
        let command = NSEventModifierFlags::Command;
        let option = command | NSEventModifierFlags::Option;
        let control = command | NSEventModifierFlags::Control;
        let none = NSEventModifierFlags::empty();
        let bar = NSMenu::new(main);
        let themes = || 0..THEMES.len() as u8;
        let menus: [(&str, Vec<Entry>); 6] = [
            (
                "AetherTerm",
                vec![
                    System("About AetherTerm", sel!(orderFrontStandardAboutPanel:), "", none),
                    Line,
                    Do(Action::Settings),
                    Do(Action::ReloadConfig),
                    Line,
                    Services,
                    Line,
                    Do(Action::Hide),
                    System("Hide Others", sel!(hideOtherApplications:), "h", option),
                    System("Show All", sel!(unhideAllApplications:), "", none),
                    Line,
                    Do(Action::Quit),
                ],
            ),
            (
                "Shell",
                vec![
                    Do(Action::NewWindow),
                    Do(Action::NewTab),
                    Sub("New tab with theme", themes().map(Action::NewTabWithTheme).collect()),
                    Line,
                    Do(Action::SplitRight),
                    Do(Action::SplitDown),
                    Line,
                    Do(Action::Preview),
                    Do(Action::GitStatus),
                    Do(Action::AskAi),
                    Line,
                    Do(Action::ClosePane),
                    Do(Action::CloseTab),
                    Do(Action::CloseOtherTabs),
                    Do(Action::CloseWindow),
                ],
            ),
            (
                "Edit",
                vec![
                    Do(Action::Copy),
                    Do(Action::Paste),
                    Do(Action::SelectAll),
                    Do(Action::CopyLastOutput),
                    Line,
                    Do(Action::Search),
                    Do(Action::Complete),
                    Line,
                    Do(Action::ClearScrollback),
                ],
            ),
            (
                "View",
                vec![
                    Sub("Theme", themes().map(Action::Theme).collect()),
                    Line,
                    Do(Action::FontBigger),
                    Do(Action::FontSmaller),
                    Do(Action::FontReset),
                    Line,
                    Do(Action::PreviousPrompt),
                    Do(Action::NextPrompt),
                    Do(Action::PageUp),
                    Do(Action::PageDown),
                    Do(Action::ScrollToBottom),
                    Line,
                    System("Enter Full Screen", sel!(toggleFullScreen:), "f", control),
                ],
            ),
            (
                "Window",
                vec![
                    Do(Action::Minimize),
                    System("Zoom", sel!(performZoom:), "", none),
                    Line,
                    Do(Action::RenameTab),
                    Sub("Tab color", (0..TAB_COLORS.len() as u8).map(Action::TabColor).collect()),
                    Do(Action::MoveTabLeft),
                    Do(Action::MoveTabRight),
                    Line,
                    Do(Action::NextTab),
                    Do(Action::PreviousTab),
                    Do(Action::NextWindow),
                    Line,
                    Do(Action::ZoomPane),
                    Sub(
                        "Go to Pane",
                        vec![
                            Action::Focus(Direction::Left),
                            Action::Focus(Direction::Right),
                            Action::Focus(Direction::Up),
                            Action::Focus(Direction::Down),
                        ],
                    ),
                    Sub(
                        "Move Divider",
                        vec![
                            Action::Resize(Direction::Left),
                            Action::Resize(Direction::Right),
                            Action::Resize(Direction::Up),
                            Action::Resize(Direction::Down),
                        ],
                    ),
                    Line,
                    System("Bring All to Front", sel!(arrangeInFront:), "", none),
                ],
            ),
            ("Help", vec![Do(Action::Help)]),
        ];
        for (title, entries) in menus {
            let menu = self.menu(title, main);
            for entry in &entries {
                match entry {
                    Do(action) => menu.addItem(&self.item(*action, keymap, main)),
                    System(title, action, key, mods) => {
                        let item = plain_item(title, Some(*action), key, main);
                        item.setKeyEquivalentModifierMask(*mods);
                        menu.addItem(&item);
                    }
                    Line => menu.addItem(&NSMenuItem::separatorItem(main)),
                    Sub(title, actions) => {
                        let sub = self.menu(title, main);
                        for action in actions {
                            sub.addItem(&self.item(*action, keymap, main));
                        }
                        menu.addItem(&holder(&sub, title, main));
                    }
                    Services => {
                        let sub = self.menu("Services", main);
                        menu.addItem(&holder(&sub, "Services", main));
                        app.setServicesMenu(Some(&sub));
                    }
                }
            }
            bar.addItem(&holder(&menu, title, main));
            match title {
                // macOS adds the list of open windows and the search field.
                "Window" => app.setWindowsMenu(Some(&menu)),
                "Help" => app.setHelpMenu(Some(&menu)),
                _ => {}
            }
        }
        app.setMainMenu(Some(&bar));
    }

    fn menu(&self, title: &str, main: MainThreadMarker) -> Retained<NSMenu> {
        NSMenu::initWithTitle(NSMenu::alloc(main), &NSString::from_str(title))
    }

    fn item(
        &self,
        action: Action,
        keymap: &Keymap,
        main: MainThreadMarker,
    ) -> Retained<NSMenuItem> {
        let shortcut = keymap.shortcut(action);
        let key = shortcut.and_then(|(_, key)| key_text(key)).unwrap_or_default();
        let item = plain_item(action.title(), Some(sel!(choose:)), &key, main);
        let target: &AnyObject = &self.target;
        // SAFETY: the target understands `choose:` and outlives the menu:
        // `MenuBar` lives as long as the application.
        unsafe { item.setTarget(Some(target)) };
        item.setTag(action.index() as isize);
        let mut flags = NSEventModifierFlags::empty();
        for (wanted, flag) in [
            (Mods::SUPER, NSEventModifierFlags::Command),
            (Mods::SHIFT, NSEventModifierFlags::Shift),
            (Mods::ALT, NSEventModifierFlags::Option),
            (Mods::CTRL, NSEventModifierFlags::Control),
        ] {
            if shortcut.is_some_and(|(mods, _)| mods.contains(wanted)) {
                flags |= flag;
            }
        }
        item.setKeyEquivalentModifierMask(flags);
        item
    }
}

fn plain_item(
    title: &str,
    action: Option<Sel>,
    key: &str,
    main: MainThreadMarker,
) -> Retained<NSMenuItem> {
    let (title, key) = (NSString::from_str(title), NSString::from_str(key));
    // SAFETY: every selector used here takes the sender as its only argument.
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(main),
            &title,
            action,
            &key,
        )
    }
}

/// The item in a parent menu that opens `menu`.
fn holder(menu: &NSMenu, title: &str, main: MainThreadMarker) -> Retained<NSMenuItem> {
    let item = plain_item(title, None, "", main);
    item.setSubmenu(Some(menu));
    item
}

/// How AppKit spells a key. Special keys have code points of their own.
fn key_text(key: Key) -> Option<String> {
    let c = match key {
        Key::Char(c) => c,
        Key::Enter => '\r',
        Key::Tab => '\t',
        Key::Backspace => '\u{8}',
        Key::Escape => '\u{1b}',
        Key::Up => '\u{f700}',
        Key::Down => '\u{f701}',
        Key::Left => '\u{f702}',
        Key::Right => '\u{f703}',
        Key::F(n) => char::from_u32(0xf703 + u32::from(n))?,
        Key::Insert => '\u{f727}',
        Key::Delete => '\u{f728}',
        Key::Home => '\u{f729}',
        Key::End => '\u{f72b}',
        Key::PageUp => '\u{f72c}',
        Key::PageDown => '\u{f72d}',
    };
    Some(c.to_string())
}

/// Sends a key press through AppKit's own shortcut handling, as the keyboard
/// would. For the self-test.
pub fn press(characters: &str, flags: NSEventModifierFlags) -> bool {
    use objc2_app_kit::{NSEvent, NSEventType};
    use objc2_foundation::NSPoint;
    let Some(main) = MainThreadMarker::new() else { return false };
    let text = NSString::from_str(characters);
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::new(0.0, 0.0), flags, 0.0, 0, None, &text, &text, false, 0,
    );
    let menu = NSApplication::sharedApplication(main).mainMenu();
    event.zip(menu).is_some_and(|(event, menu)| menu.performKeyEquivalent(&event))
}

/// Chooses a menu item by its titles, as the mouse would. For the self-test.
pub fn choose(menu: &str, item: &str) -> bool {
    let find = || {
        let main = MainThreadMarker::new()?;
        let bar = NSApplication::sharedApplication(main).mainMenu()?;
        let menu = bar.itemWithTitle(&NSString::from_str(menu))?.submenu()?;
        let index = menu.indexOfItemWithTitle(&NSString::from_str(item));
        (index >= 0).then(|| menu.performActionForItemAtIndex(index))
    };
    find().is_some()
}
