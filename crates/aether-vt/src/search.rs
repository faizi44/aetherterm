use crate::terminal::{State, Terminal};
use aether_grid::{CellFlags, Position};

/// Matches kept at once, newest first. Enough to step through, and a bound on
/// what a one-letter search in a huge scrollback can cost.
const MAX_MATCHES: usize = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchStatus {
    /// Position of the selected match counted from the oldest, starting at
    /// one. Zero means nothing was found.
    pub current: usize,
    pub total: usize,
    /// There are older matches that were not counted.
    pub capped: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Search {
    needle: Vec<char>,
    /// Ignore case: the needle has no capital letters.
    fold: bool,
    /// First and last cell of each match, oldest first.
    matches: Vec<(Position, Position)>,
    current: Option<usize>,
    capped: bool,
    /// Where the search began; typing more text looks again from here.
    origin: Position,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Highlight {
    Match,
    Current,
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Search {
    /// Matches that touch a row, as first column, last column and kind.
    pub fn on_row(&self, abs: u64) -> impl Iterator<Item = (usize, usize, Highlight)> {
        let first = self.matches.partition_point(|(_, end)| end.row < abs);
        self.matches[first..]
            .iter()
            .enumerate()
            .take_while(move |(_, (start, _))| start.row <= abs)
            .map(move |(i, (start, end))| {
                let from = if start.row == abs { start.col } else { 0 };
                let to = if end.row == abs { end.col } else { usize::MAX };
                let current = self.current == Some(first + i);
                (from, to, if current { Highlight::Current } else { Highlight::Match })
            })
    }

    /// Forgets positions, for example because the screen changed under them.
    pub fn invalidate(&mut self) {
        self.matches.clear();
        self.current = None;
    }

    fn status(&self) -> SearchStatus {
        SearchStatus {
            current: self.current.map_or(0, |i| i + 1),
            total: self.matches.len(),
            capped: self.capped,
        }
    }
}

impl State {
    /// Looks through the whole buffer, one logical line at a time from the
    /// newest, so text that wraps is found too.
    fn find_matches(&mut self) {
        let mut search = std::mem::take(&mut self.search);
        search.matches.clear();
        search.capped = false;
        let grid = self.grid();
        let (base, mut end) = (grid.history.base(), grid.end());
        let mut text: Vec<(char, Position)> = Vec::new();
        let mut starts = Vec::new();
        while end > base && !search.needle.is_empty() && !search.capped {
            let mut first = end - 1;
            while first > base && grid.row(first - 1).is_some_and(|r| r.wrapped) {
                first -= 1;
            }
            text.clear();
            for abs in first..end {
                let Some(row) = grid.row(abs) else { continue };
                for (col, cell) in row.cells.iter().enumerate() {
                    if cell.flags.intersects(CellFlags::SPACER | CellFlags::WIDE_PAD) {
                        continue;
                    }
                    let pos = Position { row: abs, col };
                    let mut add = |c| text.push((if search.fold { lower(c) } else { c }, pos));
                    match cell.cluster().and_then(|id| self.graphemes.get(id)) {
                        Some(cluster) => cluster.chars().for_each(&mut add),
                        None => add(cell.ch().unwrap_or(' ')),
                    }
                }
            }
            starts.clear();
            let n = search.needle.len();
            let mut at = 0;
            while at + n <= text.len() {
                if text[at..at + n].iter().zip(&search.needle).all(|((a, _), b)| a == b) {
                    starts.push(at);
                    at += n;
                } else {
                    at += 1;
                }
            }
            for at in starts.iter().rev() {
                if search.matches.len() == MAX_MATCHES {
                    search.capped = true;
                    break;
                }
                search.matches.push((text[*at].1, text[at + n - 1].1));
            }
            end = first;
        }
        search.matches.reverse();
        search.current = None;
        self.search = search;
        self.force_full = true;
    }

    fn select_match(&mut self, index: Option<usize>) -> SearchStatus {
        self.search.current = index;
        self.force_full = true;
        if let Some((start, _)) = index.and_then(|i| self.search.matches.get(i)) {
            let row = start.row;
            let grid = self.grid();
            let (bottom, rows) = (grid.screen_start(), grid.screen.rows() as u64);
            let top = self.view.unwrap_or(bottom);
            if row < top || row >= top + rows {
                let centred = row.saturating_sub(rows / 2).max(grid.history.base());
                self.view = (centred < bottom).then_some(centred);
            }
        }
        self.search.status()
    }
}

impl Terminal {
    /// Searches the scrollback and screen, and shows the newest match at or
    /// above where the view was when the search began. Text without capitals
    /// matches either case. Empty text finds nothing.
    pub fn search(&mut self, text: &str) -> SearchStatus {
        let s = self.state_mut();
        if s.search.needle.is_empty() {
            let grid = s.grid();
            let top = s.view.unwrap_or(grid.screen_start());
            let row = top + grid.screen.rows() as u64 - 1;
            s.search.origin = Position { row, col: usize::MAX };
        }
        s.search.fold = !text.chars().any(char::is_uppercase);
        s.search.needle = text.chars().map(|c| if s.search.fold { lower(c) } else { c }).collect();
        if s.search.needle.is_empty() {
            self.clear_search();
            return SearchStatus::default();
        }
        s.find_matches();
        let before = s.search.matches.partition_point(|(start, _)| *start <= s.search.origin);
        let index = before.checked_sub(1).or((!s.search.matches.is_empty()).then_some(0));
        s.select_match(index)
    }

    /// Moves to the next older or newer match, going round at the ends.
    pub fn search_step(&mut self, older: bool) -> SearchStatus {
        let s = self.state_mut();
        let here = s
            .search
            .current
            .and_then(|i| s.search.matches.get(i))
            .map_or(s.search.origin, |(start, _)| *start);
        // The buffer may have changed since the last look.
        s.find_matches();
        let matches = &s.search.matches;
        if matches.is_empty() {
            return s.select_match(None);
        }
        let last = matches.len() - 1;
        let index = if older {
            matches.partition_point(|(start, _)| *start < here).checked_sub(1).unwrap_or(last)
        } else {
            let after = matches.partition_point(|(start, _)| *start <= here);
            if after > last { 0 } else { after }
        };
        s.select_match(Some(index))
    }

    /// Ends the search and removes the highlights. The view stays.
    pub fn clear_search(&mut self) {
        let s = self.state_mut();
        s.search = Search::default();
        s.force_full = true;
    }
}
