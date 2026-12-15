//! Randomised checks: agreement with the `vte` crate, independence from how
//! input is split into reads, and no panics on hostile input.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use aether_core::Frame;
use aether_vt::{Handler, Parser, Sequence, Terminal};
use common::*;
use proptest::prelude::*;

#[derive(Debug, PartialEq)]
enum Op {
    Print(char),
    Execute(u8),
    Csi(Vec<Vec<u16>>, Vec<u8>, u8),
    Esc(Vec<u8>, u8),
}

#[derive(Default)]
struct Ours(Vec<Op>);

fn intermediates(list: [u8; 2]) -> Vec<u8> {
    list.into_iter().filter(|b| *b != 0).collect()
}

impl Handler for Ours {
    fn print(&mut self, c: char) {
        self.0.push(Op::Print(c));
    }
    fn execute(&mut self, byte: u8) {
        self.0.push(Op::Execute(byte));
    }
    fn csi(&mut self, s: &Sequence) {
        let mut params: Vec<_> = s.params.groups().map(<[u16]>::to_vec).collect();
        if params.is_empty() {
            params.push(vec![0]);
        }
        self.0.push(Op::Csi(params, intermediates([s.private, s.intermediate]), s.action));
    }
    fn esc(&mut self, intermediate: u8, action: u8) {
        self.0.push(Op::Esc(intermediates([intermediate, 0]), action));
    }
    fn osc(&mut self, _: &[u8], _: bool) {}
    fn dcs(&mut self, _: &Sequence, _: &[u8]) {}
    fn apc(&mut self, _: &[u8]) {}
}

#[derive(Default)]
struct Theirs(Vec<Op>);

impl vte::Perform for Theirs {
    fn print(&mut self, c: char) {
        if c != '\x7f' {
            self.0.push(Op::Print(c));
        }
    }
    fn execute(&mut self, byte: u8) {
        if byte < 0x80 {
            self.0.push(Op::Execute(byte));
        }
    }
    fn csi_dispatch(&mut self, p: &vte::Params, i: &[u8], ignore: bool, c: char) {
        if !ignore {
            let params = p.iter().map(<[u16]>::to_vec).collect();
            self.0.push(Op::Csi(params, i.to_vec(), c as u8));
        }
    }
    fn esc_dispatch(&mut self, i: &[u8], ignore: bool, byte: u8) {
        if !ignore {
            self.0.push(Op::Esc(i.to_vec(), byte));
        }
    }
}

fn compare(input: &[u8]) -> (Vec<Op>, Vec<Op>) {
    let (mut ours, mut theirs) = (Ours::default(), Theirs::default());
    Parser::new(1 << 16, 1 << 16).advance(input, &mut ours);
    vte::Parser::new().advance(&mut theirs, input);
    (ours.0, theirs.0)
}

/// Pieces that resemble real terminal output, valid and broken.
fn piece() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        3 => "[ -~]{1,12}".prop_map(String::into_bytes),
        2 => "[é界👩‍❤\u{fe0f}\u{301}🇩🇪]{1,4}".prop_map(String::into_bytes),
        2 => prop::sample::select(vec![&b"\r\n"[..], b"\t", b"\x08", b"\x07", b"\n"]).prop_map(<[u8]>::to_vec),
        6 => "\x1b\\[[?>]?([0-9]{0,4}[;:]){0,4}[0-9]{0,3}[ -/]?[@-~]".prop_map(String::into_bytes),
        2 => "\x1b[()#]?[0-9A-HM-Oc78=>]".prop_map(String::into_bytes),
        2 => "\x1b\\](0|4|7|8|10|52|133|104);[ -~]{0,20}(\x07|\x1b\\\\)".prop_map(String::into_bytes),
        1 => "\x1b_G(a=[tTpdq],|s=[0-9],|v=[0-9],|i=[0-9],|c=[0-9]{1,9},|r=[0-9]{1,9},|m=1,){0,6}q=0;[A-Za-z0-9+/]{0,16}\x1b\\\\".prop_map(String::into_bytes),
        1 => "\x1bP[$+]q[ -~]{0,10}\x1b\\\\".prop_map(String::into_bytes),
        1 => prop::collection::vec(any::<u8>(), 1..8),
    ]
}

fn stream() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(piece(), 0..60).prop_map(|p| p.concat())
}

fn exercise(t: &mut Terminal, f: &mut Frame, input: &[u8], chunk: usize) {
    for part in input.chunks(chunk.max(1)) {
        t.advance(part);
        t.draw(f);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, failure_persistence: None, ..ProptestConfig::default() })]

    /// Same events as `vte` for text, controls, CSI and ESC sequences.
    #[test]
    fn agrees_with_vte(parts in prop::collection::vec(prop_oneof![
        4 => "[ -~é界]{1,10}".prop_map(String::into_bytes),
        2 => "[\x00-\x17\x19\x1c-\x1f]{1,2}".prop_map(String::into_bytes),
        6 => "\x1b\\[[<-?]?([0-9]{0,6}[;:]){0,8}[0-9]{0,3}[ -/]?[@-~]".prop_map(String::into_bytes),
        2 => "\x1b[ -/]?[0-7@-OQ-WYZ`-~]".prop_map(String::into_bytes),
        // `vte` treats raw 0x80..0xa0 as C1 controls; here they are invalid UTF-8.
        1 => prop::collection::vec(0xa0u8..=0xff, 1..5),
    ], 0..40)) {
        let (ours, theirs) = compare(&parts.concat());
        prop_assert_eq!(ours, theirs);
    }

    #[test]
    fn reads_may_split_anywhere(input in stream(), chunk in 1usize..9) {
        let (mut a, mut b) = (term(12, 5), term(12, 5));
        a.advance(&input);
        for part in input.chunks(chunk) {
            b.advance(part);
        }
        prop_assert_eq!(a.take_replies(), b.take_replies());
        prop_assert_eq!(rows(&mut a), rows(&mut b));
    }

    /// Incremental damage tracking shows the same screen as a full redraw.
    #[test]
    fn damage_matches_full_redraw(input in stream(), chunk in 1usize..40, scroll in 0isize..6) {
        let mut t = term(12, 5);
        let mut live = Frame::default();
        t.draw(&mut live);
        for (i, part) in input.chunks(chunk).enumerate() {
            t.advance(part);
            if i % 7 == 3 {
                t.scroll_view(scroll - 3);
            }
            t.draw(&mut live);
        }
        let full = frame(&mut t);
        for (a, b) in live.lines.iter().zip(&full.lines) {
            prop_assert_eq!(&a.cells, &b.cells);
            prop_assert_eq!(a.mark, b.mark);
        }
    }

    #[test]
    fn survives_hostile_input(
        steps in prop::collection::vec((stream(), 0usize..40, 0usize..20), 1..6),
        chunk in 1usize..64,
    ) {
        let mut t = term(10, 4);
        let mut f = Frame::default();
        for (input, cols, rows) in steps {
            exercise(&mut t, &mut f, &input, chunk);
            t.resize(cols, rows, (8, 16)).unwrap();
            t.scroll_view(3);
            t.select_start(cols / 2, rows, aether_vt::SelectionKind::Word);
            t.select_to(rows, cols);
            t.selection_text();
            t.link_at(cols / 2, rows / 2);
            t.current_input();
            t.last_command(100);
            t.scroll_to_prompt(true);
            t.search("1");
            t.search_step(true);
            t.take_events();
        }
    }
}

/// Long random streams, for coverage beyond what shrinkable cases reach.
#[test]
fn random_bytes_do_not_panic() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let interesting = b"\x1b\x1b\x1b[[[]P_G;:?0123456789mHJKhlrABCDLMPSTX@\x07\\\r\n \xe7\x95\x8c";
    let mut t = term(40, 12);
    let mut f = Frame::default();
    for round in 0..400 {
        let data: Vec<u8> = (0..4096)
            .map(|_| {
                let r = next();
                if r % 4 == 0 {
                    (r >> 8) as u8
                } else {
                    interesting[(r >> 8) as usize % interesting.len()]
                }
            })
            .collect();
        t.advance(&data);
        t.draw(&mut f);
        t.take_replies();
        t.take_events();
        if round % 10 == 0 {
            let _ = t.resize((next() % 100) as usize, (next() % 40) as usize, (8, 16));
        }
    }
}
