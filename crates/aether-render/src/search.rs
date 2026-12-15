//! Finds fonts for characters that neither the chosen font nor the usual
//! fallbacks have, by looking into every installed font. That takes long
//! enough to notice, so it happens on a thread of its own, for all waiting
//! characters at once. Until then they show as a box.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use swash::FontRef;

/// Keeps output full of unassigned characters from searching forever.
const MAX_SCANS: usize = 64;
const MAX_CHARS: usize = 4096;

type Place = Option<(PathBuf, usize)>;

#[derive(Default)]
struct State {
    wanted: Vec<char>,
    known: Option<HashMap<char, Place>>,
    running: bool,
    scans: usize,
    /// Counts finished scans.
    finished: u64,
}

static STATE: Mutex<State> =
    Mutex::new(State { wanted: Vec::new(), known: None, running: false, scans: 0, finished: 0 });

static NOTIFY: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub enum Answer {
    Found(PathBuf, usize),
    /// No font has it, or too much was asked already.
    Nowhere,
    /// Ask again once [`finished`] has changed.
    Pending,
}

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sets what to do when fonts for missing characters have been found: draw
/// again. Only the first call counts.
pub fn on_found_fonts(notify: impl Fn() + Send + Sync + 'static) {
    let _ = NOTIFY.set(Box::new(notify));
}

pub fn finished() -> u64 {
    state().finished
}

pub fn find(c: char) -> Answer {
    let mut s = state();
    match s.known.as_ref().and_then(|k| k.get(&c)) {
        Some(Some((path, index))) => return Answer::Found(path.clone(), *index),
        Some(None) => return Answer::Nowhere,
        None => {}
    }
    if s.wanted.contains(&c) {
        return Answer::Pending;
    }
    let asked = s.wanted.len() + s.known.as_ref().map_or(0, HashMap::len);
    if s.scans >= MAX_SCANS || asked >= MAX_CHARS {
        return Answer::Nowhere;
    }
    s.wanted.push(c);
    if !s.running {
        let thread = std::thread::Builder::new().name("font-search".into());
        s.running = thread.spawn(work).is_ok();
        if !s.running {
            s.wanted.clear();
            return Answer::Nowhere;
        }
    }
    Answer::Pending
}

fn work() {
    // Big, so it goes away again with this thread.
    let db = installed();
    loop {
        let mut left = {
            let mut s = state();
            if s.wanted.is_empty() {
                s.running = false;
                return;
            }
            s.scans += 1;
            s.wanted.clone()
        };
        let mut found: HashMap<char, Place> = left.iter().map(|c| (*c, None)).collect();
        for face in db.faces().filter(|f| f.style == fontdb::Style::Normal) {
            if left.is_empty() {
                break;
            }
            let Some(path) = file(face) else { continue };
            db.with_face_data(face.id, |data, index| {
                let Some(font) = FontRef::from_index(data, index as usize) else { return };
                let charmap = font.charmap();
                left.retain(|c| {
                    let has = charmap.map(*c) != 0;
                    if has {
                        found.insert(*c, Some((path.clone(), index as usize)));
                    }
                    !has
                });
            });
        }
        let mut s = state();
        s.wanted.retain(|c| !found.contains_key(c));
        s.known.get_or_insert_default().extend(found);
        s.finished += 1;
        drop(s);
        if let Some(notify) = NOTIFY.get() {
            notify();
        }
    }
}

/// Reads the list of installed fonts.
pub fn installed() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    db
}

pub fn file(face: &fontdb::FaceInfo) -> Option<&PathBuf> {
    match &face.source {
        fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => Some(path),
        fontdb::Source::Binary(_) => None,
    }
}
