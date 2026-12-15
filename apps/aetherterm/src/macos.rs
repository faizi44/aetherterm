//! What needs AppKit directly: memory tuning (see docs/PERFORMANCE.md), and
//! requests from outside the menus, such as Quit in the Dock.

use crate::app::{Proxy, UiEvent};
use crate::keymap::Action;
use aether_session::Session;
use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, ffi, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSURL};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use winit::window::Window;

/// Declares the window's colours to be sRGB, which is what they are.
///
/// By default a window uses the display's own colour profile, and AppKit then
/// keeps about 1 MB of conversion tables for every kind of colour it draws.
/// The window server converts to the display either way.
///
/// Also turns off the opening and closing animations, for which AppKit keeps
/// pictures of the whole window.
pub fn save_memory(window: &Window) {
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else { return };
    // SAFETY: winit guarantees that `ns_view` points to a live NSView for as
    // long as `window` exists, and `window_handle` only succeeds on the main
    // thread.
    #[allow(unsafe_code)]
    let view: &objc2_app_kit::NSView = unsafe { handle.ns_view.cast().as_ref() };
    if let Some(window) = view.window() {
        window.setColorSpace(Some(&objc2_app_kit::NSColorSpace::sRGBColorSpace()));
        window.setAnimationBehavior(objc2_app_kit::NSWindowAnimationBehavior::None);
    }
}

/// How long quitting waits for sessions to say what they are running.
const QUIT_WAIT: Duration = Duration::from_millis(500);

/// Used by the methods below, which AppKit calls on the main thread.
struct Outside {
    proxy: Proxy,
    sessions: Vec<Weak<Session>>,
    confirm: bool,
    folders: Vec<PathBuf>,
}

thread_local! {
    static OUTSIDE: RefCell<Option<Outside>> = const { RefCell::new(None) };
}

/// Teaches winit's application delegate two things it does not handle: to ask
/// before quitting from the Dock or on logout, and to open folders.
pub fn extend_delegate(proxy: Proxy, confirm: bool) {
    let Some(main) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(main);
    let Some(delegate) = app.delegate() else { return };
    let object: &AnyObject = (*delegate).as_ref();
    let class = std::ptr::from_ref(object.class()).cast_mut();
    type ShouldQuit = extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize;
    type OpenUrls = extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>);
    // SAFETY: both functions have the parameters and results that AppKit
    // documents for these methods and that the type strings describe. Adding a
    // method to a registered class is allowed, and fails harmlessly if winit
    // brings its own one day.
    #[allow(unsafe_code)]
    unsafe {
        let quit = std::mem::transmute::<ShouldQuit, Imp>(should_quit);
        ffi::class_addMethod(class, sel!(applicationShouldTerminate:), quit, c"Q@:@".as_ptr());
        let open = std::mem::transmute::<OpenUrls, Imp>(open_urls);
        ffi::class_addMethod(class, sel!(application:openURLs:), open, c"v@:@@".as_ptr());
    }
    // AppKit looks at what a delegate can do when it is set.
    app.setDelegate(Some(&delegate));
    let outside = Outside { proxy, sessions: Vec::new(), confirm, folders: Vec::new() };
    OUTSIDE.with_borrow_mut(|o| *o = Some(outside));
}

pub fn set_confirm(confirm: bool) {
    OUTSIDE.with_borrow_mut(|o| {
        if let Some(o) = o {
            o.confirm = confirm;
        }
    });
}

/// Includes a session in the question whether anything is still running.
pub fn watch(session: &Rc<Session>) {
    OUTSIDE.with_borrow_mut(|o| {
        if let Some(o) = o {
            o.sessions.retain(|s| s.strong_count() > 0);
            o.sessions.push(Rc::downgrade(session));
        }
    });
}

/// Folders that Finder or `open` asked for since the last call.
pub fn take_folders() -> Vec<PathBuf> {
    OUTSIDE
        .with_borrow_mut(|o| o.as_mut().map(|o| std::mem::take(&mut o.folders)))
        .unwrap_or_default()
}

extern "C-unwind" fn should_quit(_: &AnyObject, _: Sel, _: &AnyObject) -> usize {
    const CANCEL: usize = 0;
    const NOW: usize = 1;
    OUTSIDE.with_borrow(|o| {
        let Some(o) = o.as_ref().filter(|o| o.confirm) else { return NOW };
        let sessions: Vec<_> = o.sessions.iter().filter_map(Weak::upgrade).collect();
        let (tx, rx) = mpsc::channel();
        let ask = |s: &Rc<Session>| {
            let tx = tx.clone();
            s.foreground(move |name| {
                let _ = tx.send(name.is_some());
            })
        };
        let asked = sessions.iter().filter(|s| ask(s)).count();
        let deadline = Instant::now() + QUIT_WAIT;
        let idle = (0..asked).all(|_| {
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) == Ok(false)
        });
        if idle {
            return NOW;
        }
        // Shows the question in a window, like Quit in the menu.
        o.proxy.send(UiEvent::Menu(Action::Quit));
        CANCEL
    })
}

extern "C-unwind" fn open_urls(_: &AnyObject, _: Sel, _: &AnyObject, urls: &NSArray<NSURL>) {
    OUTSIDE.with_borrow_mut(|o| {
        let Some(o) = o else { return };
        for url in urls {
            let Some(path) = url.path().map(|p| PathBuf::from(p.to_string())) else { continue };
            let folder = if path.is_dir() { Some(path) } else { path.parent().map(Into::into) };
            o.folders.extend(folder);
        }
        o.proxy.send(UiEvent::OpenFolders);
    });
}

/// Closes the window in front if it is not one of ours, such as the About
/// panel.
pub fn close_front_window() {
    let Some(main) = MainThreadMarker::new() else { return };
    if let Some(window) = NSApplication::sharedApplication(main).keyWindow() {
        window.performClose(None);
    }
}

/// Asks the delegate whether the application may quit, like the Dock does.
/// Only the self-test uses this.
pub fn may_quit() -> Option<bool> {
    use objc2::msg_send;
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    let delegate = app.delegate()?;
    let object: &AnyObject = (*delegate).as_ref();
    // SAFETY: `extend_delegate` has added this method with this signature.
    #[allow(unsafe_code)]
    let answer: usize = unsafe { msg_send![object, applicationShouldTerminate: &*app] };
    Some(answer == 1)
}
