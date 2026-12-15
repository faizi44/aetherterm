#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use aether_core::{BlockMark, CursorShape, Frame, RFlags, Rgb};
use aether_security::Permission;
use aether_vt::{Event, SearchStatus, SelectionKind, Terminal};
use common::*;
use std::path::PathBuf;

fn cursor(t: &mut Terminal) -> (usize, usize) {
    let c = frame(t).cursor;
    (c.row, c.col)
}

fn replies(t: &mut Terminal, input: &str) -> String {
    t.advance(input.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

#[test]
fn wraps_and_scrolls() {
    let mut t = term(5, 3);
    assert_eq!(show(&mut t, "abcdefg\r\nx"), ["abcde", "fg", "x"]);
    assert_eq!(show(&mut t, "\r\ny\r\nz"), ["x", "y", "z"]);
    assert_eq!(t.history_len(), 2);
    t.scroll_view(100);
    assert_eq!(rows(&mut t), ["abcde", "fg", "x"]);
    // New output does not move a scrolled-back view.
    assert_eq!(show(&mut t, "\r\nw"), ["abcde", "fg", "x"]);
    t.scroll_to_bottom();
    assert_eq!(rows(&mut t), ["y", "z", "w"]);
}

#[test]
fn deferred_wrap() {
    let mut t = term(5, 2);
    t.advance(b"abcde");
    assert_eq!(cursor(&mut t), (0, 4));
    assert_eq!(show(&mut t, "\rX"), ["Xbcde", ""]);
    assert_eq!(show(&mut t, "\x1b[?7l\x1b[1;1Habcdefgh"), ["abcdh", ""]);
}

#[test]
fn wide_characters() {
    let mut t = term(5, 2);
    assert_eq!(show(&mut t, "abcd界"), ["abcd", "界"]);
    assert_eq!(cursor(&mut t), (1, 2));
    // Overwriting half of a wide character clears the other half.
    assert_eq!(show(&mut t, "\x1b[2;2Hx"), ["abcd", " x"]);
    assert_eq!(show(&mut t, "\x1b[2J\x1b[H界界\x1b[2G\x1b[P"), [" 界", ""]);
}

#[test]
fn graphemes() {
    let mut t = term(20, 2);
    t.advance("e\u{301}|👨‍👩‍👧|🇩🇪|❤\u{fe0f}|".as_bytes());
    let f = frame(&mut t);
    assert_eq!(f.lines[0].text(), "e\u{301}|👨‍👩‍👧|🇩🇪|❤\u{fe0f}|");
    assert_eq!(f.cursor.col, 1 + 1 + 2 + 1 + 2 + 1 + 2 + 1);
    assert!(f.lines[0].cells[2].flags.contains(RFlags::WIDE | RFlags::CLUSTER));
    // Unbounded combining marks stay bounded.
    let mut t = term(20, 2);
    t.advance(("a".to_owned() + &"\u{301}".repeat(10_000)).as_bytes());
    assert!(frame(&mut t).lines[0].text().len() <= 64);
}

#[test]
fn erase_insert_delete() {
    let mut t = term(6, 3);
    assert_eq!(show(&mut t, "abcdef\x1b[1;3H\x1b[2P"), ["abef", "", ""]);
    assert_eq!(show(&mut t, "\x1b[2@"), ["ab  ef", "", ""]);
    assert_eq!(show(&mut t, "\x1b[1K"), ["    ef".trim_end(), "", ""]);
    assert_eq!(show(&mut t, "\x1b[2J\x1b[H1\r\n2\r\n3\x1b[2;1H\x1b[L"), ["1", "", "2"]);
    assert_eq!(show(&mut t, "\x1b[2M"), ["1", "", ""]);
    assert_eq!(show(&mut t, "\x1b[H\x1b[M\x1b[Jabc\x1b[2D\x1b[X"), ["a c", "", ""]);
}

#[test]
fn scroll_region_and_origin() {
    let mut t = term(4, 4);
    t.advance(b"1\r\n2\r\n3\r\n4\x1b[2;3r\x1b[3;1H\n");
    assert_eq!(rows(&mut t), ["1", "3", "", "4"]);
    assert_eq!(t.history_len(), 0);
    assert_eq!(show(&mut t, "\x1b[?6h\x1b[1;1Hx\x1b[9;1Hy"), ["1", "x", "y", "4"]);
    assert_eq!(replies(&mut t, "\x1b[6n"), "\x1b[2;2R");
    assert_eq!(show(&mut t, "\x1b[?6l\x1b[2;1H\x1bM"), ["1", "", "x", "4"]);
}

#[test]
fn alternate_screen_is_separate_and_freed() {
    let mut t = term(10, 3);
    t.advance(b"main\x1b[?1049h");
    let with_alt = t.cell_memory();
    assert_eq!(show(&mut t, "\x1b[Halt\r\n1\r\n2\r\n3"), ["1", "2", "3"]);
    assert_eq!(show(&mut t, "\x1b[?1049l"), ["main", "", ""]);
    assert!(t.cell_memory() < with_alt);
    assert_eq!(cursor(&mut t), (0, 4));
    assert_eq!(t.history_len(), 0);
}

#[test]
fn styles_resolve() {
    let mut t = term(10, 1);
    t.advance(b"\x1b[38;2;1;2;3;48;5;1;1mA\x1b[7mB\x1b[0mC\x1b[4:3;58:2::9:8:7mD\x1b[0;8mE");
    let f = frame(&mut t);
    let c = &f.lines[0].cells;
    assert_eq!(c[0].fg, Rgb::new(1, 2, 3).packed());
    assert!(c[0].flags.contains(RFlags::BOLD));
    assert_eq!((c[1].fg, c[1].bg), (c[0].bg, c[0].fg));
    assert!(c[2].flags.is_empty() && c[2].bg == f.background);
    assert!(c[3].flags.contains(RFlags::CURLY_UNDERLINE));
    assert_eq!(c[3].ul, Rgb::new(9, 8, 7).packed());
    assert_eq!(c[4].ch, 0);
}

#[test]
fn device_reports() {
    let mut t = term(80, 24);
    assert_eq!(replies(&mut t, "\x1b[5n\x1b[3;7H\x1b[6n"), "\x1b[0n\x1b[3;7R");
    assert_eq!(replies(&mut t, "\x1b[?2026$p\x1b[?9999$p"), "\x1b[?2026;2$y\x1b[?9999;0$y");
    assert_eq!(replies(&mut t, "\x1b]11;?\x07"), "\x1b]11;rgb:1111/1414/1c1c\x07");
    assert_eq!(replies(&mut t, "\x1b[>5u\x1b[?u\x1b[<u\x1b[?u"), "\x1b[?1u\x1b[?0u");
    assert_eq!(replies(&mut t, "\x1b[1m\x1bP$qm\x1b\\"), "\x1bP1$r0;1m\x1b\\");
    assert!(replies(&mut t, "\x1b[>q").contains("AetherTerm"));
}

#[test]
fn replies_never_echo_program_text() {
    let mut t = term(80, 24);
    let evil = "\x1b]2;`touch /tmp/x`\x07\x1b[21t\x1b[20t\x1bP$q`id`\x1b\\\x1bP+q6576696c\x1b\\\x05\
                \x1b_Gi=1,s=1,v=1;evil`id`\x1b\\\x1b]52;c;?\x07";
    let out = replies(&mut t, evil);
    assert!(!out.contains("touch") && !out.contains("id`") && !out.contains("6576"), "{out:?}");
    // A flood of queries cannot grow the reply buffer without limit.
    t.advance("\x1b[6n".repeat(100_000).as_bytes());
    assert!(t.take_replies().len() <= 64 << 10);
}

#[test]
fn clipboard_follows_policy() {
    let write = b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07";
    let mut o = options(10, 2);
    o.policy.clipboard_write = Permission::Deny;
    let mut t = Terminal::new(o).unwrap();
    t.advance(write);
    assert!(t.take_events().is_empty());
    let mut t = term(10, 2);
    t.advance(write);
    assert_eq!(t.take_events(), [Event::ClipboardWrite { text: "hello".into(), ask: true }]);
}

#[test]
fn links() {
    let mut t = term(60, 2);
    t.advance(b"\x1b]8;;https://example.com/a\x07text\x1b]8;;\x07 \x1b]8;;file:///etc/passwd\x07bad\x1b]8;;\x07");
    t.advance(b"\r\n(see https://example.com/x_(y)).");
    assert_eq!(t.link_at(1, 0).as_deref(), Some("https://example.com/a"));
    assert_eq!(t.link_at(6, 0), None);
    assert_eq!(t.link_at(10, 1).as_deref(), Some("https://example.com/x_(y)"));
    assert_eq!(t.link_at(1, 1), None);
}

#[test]
fn working_directory_must_be_local() {
    let mut t = term(10, 2);
    t.advance(b"\x1b]7;file://myhost/tmp/a%20b\x07\x1b]7;file://elsewhere/tmp\x07");
    assert_eq!(t.take_events(), [Event::Cwd(Some(PathBuf::from("/tmp/a b"))), Event::Cwd(None)]);
    // No name, or a network path: ignored, even under our own name.
    t.advance(b"\x1b]7;file:////server.example/share\x07\x1b]7;file:///etc\x07");
    t.advance(b"\x1b]7;file://myhost//server.example/share\x07");
    t.advance(format!("\x1b]7;file://myhost/{}\x07", "a".repeat(5000)).as_bytes());
    assert!(t.take_events().is_empty());
}

#[test]
fn command_blocks() {
    let mut t = term(20, 6);
    t.advance(b"\x1b]133;A\x07$ \x1b]133;B\x07echo hi");
    assert_eq!(t.current_input().as_deref(), Some("echo hi"));
    t.advance(b" ");
    assert_eq!(t.current_input().as_deref(), Some("echo hi "));
    t.advance(b"\r\n\x1b]133;C\x07hi\r\nthere\r\n\x1b]133;D;3\x07\x1b]133;A\x07$ ");
    let events = t.take_events();
    assert!(
        matches!(&events[..], [Event::CommandStarted(_), Event::CommandFinished { command, exit: Some(3), .. }] if command == "echo hi"),
        "{events:?}"
    );
    assert_eq!(t.last_command(1000), Some(("echo hi".into(), Some(3), "hi\nthere".into())));
    assert_eq!(frame(&mut t).lines[0].mark, BlockMark::Failure);
    // Blocks follow their text when the window is resized.
    t.resize(4, 6, (8, 16)).unwrap();
    assert_eq!(t.last_command(1000).unwrap().2, "hi\nthere");
}

#[test]
fn cleared_blocks_leave_no_marks() {
    let run = "\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07out\r\n\x1b]133;D;1\x07";
    let clear = "\x1b]133;A\x07$ \x1b]133;B\x07clear\r\n\x1b]133;C\x07\x1b[H\x1b[2Jnew\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ";
    for erase in ["\x1b[H\x1b[2J", "\x1b[H\x1b[J"] {
        let mut t = term(20, 12);
        t.advance(run.repeat(3).as_bytes());
        assert_eq!(frame(&mut t).lines[4].mark, BlockMark::Failure);
        t.advance(clear.replace("\x1b[H\x1b[2J", erase).as_bytes());
        assert!(frame(&mut t).lines.iter().all(|l| l.mark == BlockMark::None), "{erase:?}");
        assert_eq!(t.blocks().count(), 2);
        assert_eq!(t.last_command(100), Some(("clear".into(), Some(0), "new".into())));
    }
    // Erasing below the prompt while editing keeps earlier blocks.
    let mut t = term(20, 12);
    t.advance((run.to_owned() + "\x1b]133;A\x07$ \x1b]133;B\x07\x1b[J").as_bytes());
    assert_eq!(frame(&mut t).lines[0].mark, BlockMark::Failure);
}

#[test]
fn selection() {
    let mut t = term(11, 4);
    t.advance("one two界 x\r\nlong line that wraps\r\nend".as_bytes());
    t.select_start(5, 0, SelectionKind::Word);
    assert_eq!(t.selection_text().as_deref(), Some("two界"));
    t.select_start(2, 2, SelectionKind::Line);
    assert_eq!(t.selection_text().as_deref(), Some("long line that wraps"));
    t.select_start(2, 3, SelectionKind::Char);
    t.select_to(4, 0);
    assert_eq!(t.selection_text().as_deref(), Some("two界 x\nlong line that wraps\nend"));
    t.clear_selection();
    assert_eq!(t.selection_text(), None);
}

#[test]
fn kitty_graphics() {
    let mut t = term(20, 10);
    t.resize(20, 10, (10, 20)).unwrap();
    // 2x1 RGB in two chunks, then placed across 2x1 cells.
    assert_eq!(
        replies(&mut t, "\x1b_Ga=T,f=24,s=2,v=1,i=5,c=2,r=1,m=1;/wAA\x1b\\\x1b_Gm=0;AP8A\x1b\\"),
        "\x1b_Gi=5;OK\x1b\\"
    );
    let f = frame(&mut t);
    assert_eq!((f.images.len(), f.images[0].cols, f.cursor.col), (1, 2, 2));
    assert_eq!(f.images[0].data.rgba, [255, 0, 0, 255, 0, 255, 0, 255]);
    assert_eq!(replies(&mut t, "\x1b_Ga=T,f=100,i=6;UE5H\x1b\\"), "\x1b_Gi=6;OK\x1b\\");
    assert!(replies(&mut t, "\x1b_Gi=7,f=100;AAAA\x1b\\").contains("EBADPNG"));
    // Reading local objects by name is refused.
    for medium in ["f", "t", "s"] {
        let out = replies(&mut t, &format!("\x1b_Gi=8,t={medium},f=100;L2V0Yy9wYXNzd2Q=\x1b\\"));
        assert!(out.contains("EPERM"), "{out:?}");
    }
    t.advance(b"\x1b_Ga=d,d=I,i=5\x1b\\");
    assert_eq!(frame(&mut t).images.len(), 1);
    t.advance(b"\x1b[2J");
    assert!(frame(&mut t).images.is_empty());
}

#[test]
fn graphics_limits() {
    let mut o = options(20, 10);
    o.limits.max_image_bytes = 4096;
    o.limits.max_images = 4;
    let mut t = Terminal::new(o).unwrap();
    assert!(replies(&mut t, "\x1b_Gi=1,s=4294967295,v=4294967295;AAAA\x1b\\").contains("EINVAL"));
    assert!(replies(&mut t, "\x1b_Gi=1,s=64,v=64;AAAA\x1b\\").contains("ENODATA"));
    let chunk = "A".repeat(4096);
    for _ in 0..10 {
        t.advance(format!("\x1b_Gi=1,s=64,v=64,m=1;{chunk}\x1b\\").as_bytes());
    }
    assert!(String::from_utf8(t.take_replies()).unwrap().contains("EFBIG"));
    // Extreme placement sizes must not overflow.
    t.advance(b"\x1b_Ga=T,i=2,s=1,v=1,c=4294967295,r=4294967295;AAAAAA==\x1b\\");
    t.advance(b"\x1b_Ga=p,i=2,c=4294967295\x1b\\\x1b_Ga=p,i=2,r=4294967295\x1b\\");
    frame(&mut t);
}

#[test]
fn synchronized_update_and_damage() {
    let mut t = term(10, 3);
    let mut f = Frame::default();
    t.draw(&mut f);
    f.lines.iter_mut().for_each(|l| l.dirty = false);
    t.advance(b"\x1b[2;1Hx");
    t.draw(&mut f);
    assert_eq!(f.lines.iter().map(|l| l.dirty).collect::<Vec<_>>(), [false, true, false]);
    assert!(t.sync_since().is_none());
    t.advance(b"\x1b[?2026h");
    assert!(t.sync_since().is_some());
    t.end_sync();
    assert!(t.sync_since().is_none());
}

#[test]
fn full_reset_and_charset() {
    let mut t = term(10, 2);
    assert_eq!(show(&mut t, "\x1b(0lqk\x1b(B"), ["┌─┐", ""]);
    assert_eq!(show(&mut t, "\x1b[31m\x1b[?1000h\x1bcok"), ["ok", ""]);
    assert_eq!(t.input_modes().mouse, 0);
}

#[test]
fn style_table_survives_exhaustion() {
    let mut o = options(80, 24);
    o.limits.max_styles = 64;
    let mut t = Terminal::new(o).unwrap();
    for i in 0..200_000u32 {
        t.advance(format!("\x1b[38;2;{};{};{}mx", i >> 16 & 255, i >> 8 & 255, i & 255).as_bytes());
    }
    t.advance(b"\x1b[0m\x1b[2J\x1b[3J\x1b[H");
    for i in 0..2000 {
        t.advance(format!("\x1b[38;5;{}mx\x1b[2J", i % 40).as_bytes());
    }
    t.advance(b"\x1b[H\x1b[38;2;9;9;9mZ");
    assert_eq!(frame(&mut t).lines[0].cells[0].fg, Rgb::new(9, 9, 9).packed());
}

fn status(current: usize, total: usize) -> SearchStatus {
    SearchStatus { current, total, capped: false }
}

#[test]
fn search_steps_through_history() {
    let mut t = term(20, 4);
    for i in 0..30 {
        t.advance(
            format!("line {i} {}\r\n", if i % 10 == 0 { "Needle" } else { "hay" }).as_bytes(),
        );
    }
    // Newest first, and the view follows.
    assert_eq!(t.search("needle"), status(3, 3));
    assert!(rows(&mut t).iter().any(|r| r == "line 20 Needle"));
    assert_eq!(t.search_step(true), status(2, 3));
    assert!(rows(&mut t).iter().any(|r| r == "line 10 Needle"));
    assert_eq!(t.search_step(true), status(1, 3));
    assert_eq!(t.search_step(true), status(3, 3));
    assert_eq!(t.search_step(false), status(1, 3));
    // Capitals make it exact.
    assert_eq!(t.search("Needle").total, 3);
    assert_eq!(t.search("NEEDLE"), status(0, 0));
    assert_eq!(t.search_step(true), status(0, 0));
    // New output is found without starting over.
    t.advance(b"fresh needle\r\n");
    assert_eq!(t.search("needle").total, 4);
    t.clear_search();
    assert_eq!(t.search(""), status(0, 0));
}

#[test]
fn search_highlights_and_wraps() {
    let mut t = term(10, 4);
    // The match crosses a soft wrap, and wide characters count as one.
    t.advance("abcdefg漢字xyz\r\nend".as_bytes());
    assert_eq!(t.search("漢字x"), status(1, 1));
    let f = frame(&mut t);
    let marked = |row: usize| -> Vec<usize> {
        let cells = &f.lines[row].cells;
        (0..cells.len()).filter(|x| cells[*x].bg != f.background).collect()
    };
    // Column 9 is the gap left because the next character did not fit.
    assert_eq!((marked(0), marked(1)), (vec![7, 8, 9], vec![0, 1, 2]));
    // Rewrapping moves the text, so the next step looks again.
    t.resize(30, 4, (8, 16)).unwrap();
    assert_eq!(t.search_step(true), status(1, 1));
    let f = frame(&mut t);
    assert_ne!(f.lines[0].cells[7].bg, f.background);
    t.clear_search();
    let f = frame(&mut t);
    assert!(f.lines.iter().all(|l| l.cells.iter().all(|c| c.bg == f.background)));
}

#[test]
fn search_is_bounded() {
    let mut t = term(100, 10);
    t.advance("a".repeat(100 * 300).as_bytes());
    let found = t.search("a");
    assert_eq!((found.total, found.capped, found.current), (10_000, true, 10_000));
}

#[test]
fn default_cursor_can_change() {
    let mut t = term(10, 2);
    let shape = |t: &mut Terminal| {
        let mut frame = Frame::default();
        t.draw(&mut frame);
        (frame.cursor.shape, frame.cursor.blink)
    };
    t.set_default_cursor(CursorShape::Bar, false);
    assert_eq!(shape(&mut t), (CursorShape::Bar, false));
    // A program's own choice stays until it gives it up.
    t.advance(b"\x1b[4 q");
    t.set_default_cursor(CursorShape::Block, true);
    assert_eq!(shape(&mut t), (CursorShape::Underline, false));
    t.advance(b"\x1b[0 q");
    assert_eq!(shape(&mut t), (CursorShape::Block, true));
}

#[test]
fn select_everything_and_extend() {
    let mut t = term(10, 2);
    t.advance(b"one\r\ntwo\r\nthree\r\nfour");
    t.select_all();
    assert_eq!(t.selection_text().as_deref(), Some("one\ntwo\nthree\nfour"));
    t.select_start(0, 0, SelectionKind::Char);
    t.select_extend(1, 1);
    assert_eq!(t.selection_text().as_deref(), Some("three\nfo"));
}

#[test]
fn titles_are_saved_and_restored() {
    let mut t = term(10, 2);
    t.advance(b"\x1b]2;shell\x07\x1b[22;0t\x1b]2;editor\x07\x1b[23;0t\x1b[23;0t");
    let titles = ["shell", "editor", "shell"].map(|s| Event::Title(s.into()));
    assert_eq!(t.take_events(), titles);
    assert!(t.take_replies().is_empty());
    // Saving without end stays bounded.
    t.advance("\x1b[22t".repeat(10_000).as_bytes());
}

#[test]
fn many_colours_stay_right() {
    let mut t = term(64, 40);
    let mut frame = Frame::default();
    // Far more colours than fit at once, each used for text and background.
    for picture in 0..12u32 {
        for row in 0..40u32 {
            let mut line = String::new();
            for col in 0..64u32 {
                let n = picture * 2560 + row * 64 + col;
                let (r, g, b) = (n >> 16 & 255, n >> 8 & 255, n & 255);
                line += &format!("\x1b[38;2;{r};{g};{b};48;2;{b};{r};{g}m\u{2580}");
            }
            t.advance(line.as_bytes());
        }
        t.draw(&mut frame);
        let n = picture * 2560 + 39 * 64 + 63;
        let want = Rgb { r: (n >> 16) as u8, g: (n >> 8) as u8, b: n as u8 };
        assert_eq!(frame.lines[39].cells[63].fg, want.packed(), "picture {picture}");
    }
}

/// The same with a small table that the history fills: old rows make room.
#[test]
fn colours_in_the_history_make_room() {
    let mut o = options(32, 4);
    o.limits.max_styles = 256;
    let mut t = Terminal::new(o).unwrap();
    let mut frame = Frame::default();
    for n in 0..2000u32 {
        t.advance(format!("\x1b[38;2;1;{};{}mx\r\n", n >> 8, n & 255).as_bytes());
        t.draw(&mut frame);
        let want = Rgb { r: 1, g: (n >> 8) as u8, b: n as u8 };
        let row = frame.lines.iter().rposition(|l| !l.text().is_empty()).unwrap();
        assert_eq!(frame.lines[row].cells[0].fg, want.packed(), "line {n}");
    }
}

#[test]
fn reports_for_vim_and_neovim() {
    let mut t = term(10, 2);
    assert_eq!(replies(&mut t, "\x1b[>c"), "\x1b[>1;277;0c");
    // Vim asks for many key codes at once; only known names are answered.
    let codes = "\x1bP+q6B75\x1b\\\x1bP+q436F\x1b\\\x1bP+q2531\x1b\\";
    assert_eq!(replies(&mut t, codes), "\x1bP1+r436F=323536\x1b\\");
    let style = "\x1b[0m\x1b[4:3m\x1bP$qm\x1b\\";
    assert_eq!(replies(&mut t, style), "\x1bP1$r0;4:3m\x1b\\");
    let colours = "\x1b[0;1;38;5;9;48;2;1;2;3m\x1bP$qm\x1b\\";
    assert_eq!(replies(&mut t, colours), "\x1bP1$r0;1;38:5:9;48:2::1:2:3m\x1b\\");
}

#[test]
fn a_prompt_starts_clean() {
    let mut t = term(10, 2);
    t.advance(b"\x1b[?2004h\x1b[?1002h");
    assert!(t.input_modes().bracketed_paste && t.input_modes().mouse == 1002);
    t.advance(b"\x1b]133;A\x07");
    assert!(!t.input_modes().bracketed_paste && t.input_modes().mouse == 0);
}

#[test]
fn normal_cursor_keeps_the_configured_blinking() {
    for blink in [true, false] {
        let mut t = term(10, 2);
        t.set_default_cursor(CursorShape::Block, blink);
        t.advance(b"\x1b[?12h\x1b[?12l\x1b[?25h");
        let mut frame = Frame::default();
        t.draw(&mut frame);
        assert_eq!(frame.cursor.blink, blink);
    }
}

#[test]
fn soft_reset_ends_the_reversed_screen_everywhere() {
    let mut t = term(4, 2);
    let mut live = Frame::default();
    t.advance(b"\x1b[?5h");
    t.draw(&mut live);
    t.advance(b"\x1b[!p");
    t.draw(&mut live);
    let mut fresh = Frame::default();
    term(4, 2).draw(&mut fresh);
    assert_eq!(live.lines[1].cells, fresh.lines[1].cells);
}
