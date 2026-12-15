//! `cargo bench -p aether-tests`: engine throughput and memory.
use aether_core::Frame;
use std::time::Instant;

fn run(name: &str, chunk: &[u8]) {
    let Some(mut terminal) = aether_tests::terminal(120, 40) else { return };
    let mut frame = Frame::default();
    let total = 64 << 20;
    let start = Instant::now();
    let mut sent = 0;
    while sent < total {
        terminal.advance(chunk);
        terminal.draw(&mut frame);
        terminal.take_replies();
        terminal.take_events();
        sent += chunk.len();
    }
    let rate = sent as f64 / start.elapsed().as_secs_f64() / f64::from(1 << 20);
    let memory = terminal.cell_memory() as f64 / f64::from(1 << 20);
    println!(
        "{name:<12} {rate:>7.0} MiB/s   cells {memory:.2} MiB after {} rows",
        terminal.history_len()
    );
}

fn main() {
    let repeat = |s: &str| s.repeat((64 << 10) / s.len()).into_bytes();
    run("ascii", &repeat("The quick brown fox jumps over the lazy dog 0123456789\r\n"));
    run(
        "colour",
        &repeat("\x1b[32m+ added\x1b[0m \x1b[1;34mfile.rs\x1b[0m:\x1b[33m42\x1b[0m some text\r\n"),
    );
    run("truecolour", &repeat("\x1b[38;2;10;200;30mx\x1b[48;2;1;2;3my\x1b[0m"));
    run("unicode", &repeat("日本語のテキスト, naïve café, emoji 🚀\r\n"));
    run("boxes", &repeat("│ \u{1b}[32mcpu\u{1b}[0m ├──────────┤ ⣿⣿⣷⣄ 42% │\r\n"));
    run(
        "full-screen",
        &repeat("\x1b[H\x1b[2Jline one\x1b[5;10Hmoved\x1b[K\x1b[20;1H\x1b[7mstatus\x1b[0m"),
    );
}
