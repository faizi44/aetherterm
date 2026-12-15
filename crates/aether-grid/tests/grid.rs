#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use aether_core::Limits;
use aether_grid::{Cell, CellFlags, Grid, GridError, Position, RowFlags};
use proptest::prelude::*;

fn grid(cols: usize, rows: usize, scrollback: usize) -> Grid {
    Grid::new(cols, rows, &Limits::default(), scrollback).unwrap()
}

/// Writes logical lines the way a terminal would: wrapping and scrolling.
fn write_lines(g: &mut Grid, lines: &[String]) -> Position {
    let (cols, rows) = (g.screen.cols(), g.screen.rows());
    let (mut x, mut y) = (0, 0);
    let newline = |g: &mut Grid, y: &mut usize| {
        if *y + 1 == rows {
            let Grid { screen, history, .. } = g;
            screen.scroll_up(0, rows, 1, Cell::default(), Some(history));
        } else {
            *y += 1;
        }
    };
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            newline(g, &mut y);
            x = 0;
        }
        for ch in line.chars() {
            let w = if ch == '界' { 2 } else { 1 };
            if x + w > cols {
                if x < cols {
                    g.screen.row_mut(y)[x] = Cell::default().with_flags(CellFlags::WIDE_PAD);
                }
                g.screen.set_wrapped(y, true);
                newline(g, &mut y);
                x = 0;
            }
            let row = g.screen.row_mut(y);
            if w == 2 {
                row[x] = Cell::new(ch, 0).with_flags(CellFlags::WIDE);
                row[x + 1] = Cell::blank(0).with_flags(CellFlags::SPACER);
            } else {
                row[x] = Cell::new(ch, 0);
            }
            x += w;
        }
    }
    Position { row: g.screen_start() + y as u64, col: x.min(cols - 1) }
}

fn logical_text(g: &Grid) -> Vec<String> {
    let mut out = vec![String::new()];
    for abs in g.history.base()..g.end() {
        let row = g.row(abs).unwrap();
        for c in row.cells.iter() {
            if !c.flags.intersects(CellFlags::SPACER | CellFlags::WIDE_PAD) {
                out.last_mut().unwrap().push(c.ch().unwrap_or(' '));
            }
        }
        if !row.wrapped {
            let line = out.last_mut().unwrap();
            line.truncate(line.trim_end().len());
            out.push(String::new());
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out
}

#[test]
fn storage_size_and_dimension_checks() {
    assert_eq!(grid(120, 40, 0).screen.cell_bytes(), 120 * 40 * 8);
    let l = Limits::default();
    for (c, r) in [(0, 1), (1, 1), (2, 0)] {
        assert_eq!(Grid::new(c, r, &l, 0).err(), Some(GridError::InvalidDimensions));
    }
    for (c, r) in [(l.max_cols + 1, 1), (2, l.max_rows + 1), (usize::MAX, usize::MAX)] {
        assert_eq!(Grid::new(c, r, &l, 0).err(), Some(GridError::CapacityExceeded));
    }
}

#[test]
fn failed_resize_leaves_grid_usable() {
    let mut g = grid(10, 3, 10);
    let mut cur = write_lines(&mut g, &["hello".into()]);
    assert!(g.resize(0, 0, &mut cur, &mut []).is_err());
    assert_eq!(logical_text(&g), ["hello"]);
    assert_eq!(cur, Position { row: 0, col: 5 });
}

#[test]
fn region_scroll_keeps_outside_rows() {
    let mut g = grid(4, 4, 10);
    write_lines(&mut g, &["a".into(), "b".into(), "c".into(), "d".into()]);
    g.screen.scroll_up(1, 3, 1, Cell::default(), Some(&mut g.history));
    assert_eq!(logical_text(&g), ["a", "c", "", "d"]);
    g.screen.scroll_down(0, 3, 1, Cell::default());
    assert_eq!(logical_text(&g), ["", "a", "c", "d"]);
    assert!(g.history.is_empty());
}

#[test]
fn cleared_screen_stays_clear_after_resize() {
    let mut g = grid(10, 4, 100);
    write_lines(&mut g, &(0..20).map(|i| i.to_string()).collect::<Vec<_>>());
    for y in 0..4 {
        g.screen.erase(y, 0, 10, Cell::default());
    }
    let mut cur = Position { row: g.screen_start(), col: 0 };
    g.resize(12, 4, &mut cur, &mut []).unwrap();
    assert_eq!(cur.row, g.screen_start());
    assert!((0..4).all(|y| g.screen.row(y).iter().all(|c| c.is_blank())));
}

#[test]
fn growing_taller_pulls_history_back() {
    let mut g = grid(10, 3, 100);
    let mut cur = write_lines(&mut g, &(0..10).map(|i| i.to_string()).collect::<Vec<_>>());
    g.resize(10, 5, &mut cur, &mut []).unwrap();
    assert_eq!(g.history.len(), 5);
    assert_eq!(g.screen.row(0)[0].ch(), Some('5'));
    assert_eq!(cur.row, g.screen_start() + 4);
    assert_eq!(g.screen.flags(0), RowFlags::empty());
}

/// Any cell a terminal can produce, and some it cannot.
fn cell() -> impl Strategy<Value = Cell> {
    let text = prop_oneof![
        4 => prop::char::range(' ', '~').prop_map(|c| Cell::new(c, 0)),
        2 => any::<char>().prop_map(|c| Cell::new(c, 0)),
        1 => Just(Cell::blank(0)),
        1 => (0u32..1 << 20).prop_map(|i| {
            let mut c = Cell::blank(0);
            c.set_cluster(i);
            c
        }),
    ];
    let style = prop_oneof![3 => Just(0), 2 => 1u16..4, 1 => any::<u16>()];
    let flags = prop_oneof![
        4 => Just(CellFlags::empty()),
        1 => Just(CellFlags::WIDE),
        1 => Just(CellFlags::SPACER),
        1 => Just(CellFlags::WIDE_PAD),
    ];
    (text, style, flags).prop_map(|(mut c, style, flags)| {
        c.style = style;
        c.with_flags(flags)
    })
}

proptest! {
    #[test]
    fn packed_rows_come_back_unchanged(
        rows in prop::collection::vec(prop::collection::vec(cell(), 0..200), 1..60),
    ) {
        let mut history = aether_grid::Scrollback::new(1000, 64 << 20);
        // Marked as wrapped, so trailing blanks are kept as well.
        rows.iter().for_each(|r| history.push(r, RowFlags::WRAPPED));
        let mut out = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            out.clear();
            prop_assert_eq!(history.read(i as u64, &mut out), Some(RowFlags::WRAPPED));
            prop_assert_eq!(&out, row);
        }
        let mut all = Vec::new();
        history.for_each_cell(|c| all.push(c));
        prop_assert_eq!(all, rows.concat());
        for row in rows.iter().rev() {
            out.clear();
            prop_assert!(history.pop(&mut out).is_some());
            prop_assert_eq!(&out, row);
        }
        prop_assert!(history.is_empty());
    }

    #[test]
    fn reflow_preserves_text_and_cursor(
        lines in prop::collection::vec("[a-z界]{0,40}", 1..20),
        sizes in prop::collection::vec((2usize..50, 1usize..12), 1..6),
    ) {
        let mut g = grid(20, 5, 10_000);
        let mut cur = write_lines(&mut g, &lines);
        let before = logical_text(&g);
        // Track the first character of the last line as well.
        let mut mark = Position { row: cur.row, col: 0 };
        while mark.row > 0 && g.row(mark.row - 1).unwrap().wrapped {
            mark.row -= 1;
        }
        let first_char =
            |g: &Grid, row| g.row(row).and_then(|r| r.cells.first().and_then(|c| c.ch()));
        let first = first_char(&g, mark.row);
        for (cols, rows) in sizes {
            g.resize(cols, rows, &mut cur, &mut [&mut mark]).unwrap();
            prop_assert_eq!(logical_text(&g), before.clone());
            prop_assert!(cur.row >= g.screen_start() && cur.row < g.end());
            prop_assert!(cur.col < cols);
            prop_assert_eq!(first_char(&g, mark.row), first);
        }
    }

    #[test]
    fn cursor_stays_on_screen(
        lines in prop::collection::vec("[a-z界]{0,40}", 1..20),
        limit in 0usize..30,
        start in (0usize..5, 0usize..20),
        sizes in prop::collection::vec((2usize..50, 1usize..12), 1..6),
    ) {
        let mut g = grid(20, 5, limit);
        write_lines(&mut g, &lines);
        let mut cur = Position { row: g.screen_start() + start.0 as u64, col: start.1 };
        for (cols, rows) in sizes {
            g.resize(cols, rows, &mut cur, &mut []).unwrap();
            prop_assert!(cur.row >= g.screen_start() && cur.row < g.end());
            prop_assert!(cur.col < cols);
            prop_assert!(g.history.len() <= limit);
        }
    }

    #[test]
    fn scrollback_limit_holds(
        limit in 0usize..50,
        lines in prop::collection::vec("[a-z]{0,30}", 1..200),
        cols in 2usize..40,
    ) {
        let mut g = grid(10, 4, limit);
        let mut cur = write_lines(&mut g, &lines);
        prop_assert!(g.history.len() <= limit);
        g.resize(cols, 3, &mut cur, &mut []).unwrap();
        prop_assert!(g.history.len() <= limit);
        prop_assert!(cur.row >= g.screen_start() && cur.row < g.end());
    }
}
