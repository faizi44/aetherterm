//! Runs real shells on real PTYs.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use aether_session::{SessionEvent, Size};
use aether_vt::Event;
use common::{Seen, start};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

#[test]
fn runs_commands_and_exits() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = start("/bin/sh", &["-c", "read x; echo \"got:$x\"; exit 7"], dir.path(), None);
    rig.type_text("hello\r");
    rig.wait("exit", |_, e| e.contains(&Seen::Exited(Some(7))));
    rig.session.collect(&mut rig.frame);
    assert!(rig.frame.text().contains("got:hello"));
}

/// The last words of a program matter most when it fails at once.
#[test]
fn final_output_survives_a_slow_window() {
    let dir = tempfile::tempdir().unwrap();
    let script = "echo first; sleep 0.1; printf '\\033[?2026h'; echo connection refused; exit 3";
    let mut rig = start("/bin/sh", &["-c", script], dir.path(), None);
    // Collect nothing until the program is gone.
    loop {
        match rig.events.recv_timeout(Duration::from_secs(20)).unwrap() {
            SessionEvent::Exited(code) => break assert_eq!(code, Some(3)),
            _ => continue,
        }
    }
    assert!(rig.session.collect(&mut rig.frame));
    assert_eq!(rig.frame.text(), "first\nconnection refused");
}

#[test]
fn resize_reaches_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let script = "trap 'stty size' WINCH; echo ready; while :; do sleep 0.05; done";
    let mut rig = start("/bin/sh", &["-c", script], dir.path(), None);
    rig.wait("ready", |f, _| f.text().contains("ready"));
    for cols in 60..100 {
        rig.session.resize(Size { cols, rows: 30, cell_px: (8, 16) });
    }
    rig.wait("new size", |f, _| f.cols == 99 && f.text().contains("30 99"));
}

#[test]
fn flood_stays_responsive_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = start("/bin/sh", &["-c", "yes 'spam spam spam spam'"], dir.path(), None);
    rig.wait("flood", |f, _| f.scroll_total >= 10_000);
    // The engine still answers quickly while output pours in.
    let (tx, rx) = channel();
    let sent = Instant::now();
    assert!(rig.session.run(move |t| tx.send((t.history_len(), t.cell_memory())).unwrap()));
    let (rows, bytes) = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(sent.elapsed() < Duration::from_millis(500), "{:?}", sent.elapsed());
    assert!(rows <= 10_000 && bytes < 4 << 20, "{rows} rows, {bytes} bytes");
    rig.type_text("\x03");
    rig.wait("exit", |_, e| e.iter().any(|e| matches!(e, Seen::Exited(_))));
}

#[test]
fn a_crash_is_contained() {
    let dir = tempfile::tempdir().unwrap();
    let mut bad = start("/bin/cat", &[], dir.path(), None);
    let mut good = start("/bin/cat", &[], dir.path(), None);
    bad.session.run(|_| panic!("deliberate test panic"));
    bad.wait("crash event", |_, e| e.contains(&Seen::Crashed));
    good.type_text("still here\r");
    good.wait("echo", |f, _| f.text().contains("still here"));
}

/// Waits until the session says that `want` is running.
fn wait_for_program(rig: &common::Rig, want: Option<&str>) {
    let began = Instant::now();
    loop {
        let (tx, rx) = channel();
        assert!(rig.session.foreground(move |name| tx.send(name).unwrap()));
        let name = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        if name.as_deref() == want {
            return;
        }
        assert!(began.elapsed() < Duration::from_secs(10), "{name:?}, not {want:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn running_programs_are_named() {
    let dir = tempfile::tempdir().unwrap();
    let (shell, args) = match Path::new("/bin/zsh").exists() {
        true => ("/bin/zsh", ["-f", "-i"]),
        false => ("/bin/bash", ["--norc", "-i"]),
    };
    let rig = start(shell, &args, dir.path(), None);
    wait_for_program(&rig, None);
    rig.type_text("sleep 100\r");
    wait_for_program(&rig, Some("sleep"));
    rig.type_text("\x03");
    wait_for_program(&rig, None);
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(15), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A program that asks "Continue?" must not get an answer from us.
#[test]
fn closing_types_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let answer = dir.path().join("answer");
    // Like sudo, it outlives the hang-up.
    let script =
        "trap '' HUP; echo asking; if read -r x; then echo \"<$x>\" >answer; fi; echo >done";
    let mut rig = start("/bin/sh", &["-c", script], dir.path(), None);
    rig.wait("question", |f, _| f.text().contains("asking"));
    rig.type_text("half an answer");
    rig.wait("typed text", |f, _| f.text().contains("half an answer"));
    drop(rig);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!answer.exists(), "{:?}", std::fs::read_to_string(&answer));
}

#[test]
fn a_shell_that_ignores_the_hang_up_is_ended() {
    let dir = tempfile::tempdir().unwrap();
    let script = "trap '' HUP; echo $$ >pid; echo up; while :; do sleep 0.1; done";
    let mut rig = start("/bin/sh", &["-c", script], dir.path(), None);
    rig.wait("shell", |f, _| f.text().contains("up"));
    let pid = std::fs::read_to_string(dir.path().join("pid")).unwrap();
    let alive = || {
        let ps = std::process::Command::new("/bin/ps").args(["-p", pid.trim()]).output().unwrap();
        ps.status.success()
    };
    assert!(alive());
    drop(rig);
    wait_until("the shell is gone", || !alive());
}

#[test]
fn a_flood_of_events_stays_small() {
    let dir = tempfile::tempdir().unwrap();
    let script = r"i=0; while [ $i -lt 20000 ]; do printf '\033]2;t%d\007\007' $i; i=$((i+1)); done; echo end";
    let mut rig = start("/bin/sh", &["-c", script], dir.path(), None);
    // Let it finish before looking even once.
    let mut told = 0;
    loop {
        match rig.events.recv_timeout(Duration::from_secs(20)).unwrap() {
            SessionEvent::Terminal => told += 1,
            SessionEvent::Exited(_) => break,
            _ => {}
        }
    }
    assert_eq!(told, 1);
    let events = rig.session.take_events();
    assert!(events.len() == 2 && events.contains(&Event::Title("t19999".into())), "{events:?}");
    rig.session.collect(&mut rig.frame);
}

/// Updates without a pause between them must still be shown.
#[test]
fn back_to_back_updates_are_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let script =
        r"printf '\033[?2026h'; while :; do printf '\033[Hframe\033[?2026l\033[?2026h'; done";
    let mut rig = start("/bin/sh", &["-c", script], dir.path(), None);
    rig.wait("frame", |f, _| f.text().contains("frame"));
}

#[test]
fn unchanged_state_sends_no_frames() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = start("/bin/cat", &[], dir.path(), None);
    rig.type_text("x\r");
    rig.wait("echo", |f, _| f.text().contains("x\nx"));
    std::thread::sleep(Duration::from_millis(50));
    rig.session.collect(&mut rig.frame);
    while rig.events.try_recv().is_ok() {}
    rig.session.run(|t| {
        t.link_at(0, 0);
    });
    assert!(rig.events.recv_timeout(Duration::from_millis(200)).is_err());
}

fn check_integration(program: &str) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap().join("a é");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(home.join(".zshrc"), "PS1='user> '\nexport FROM_RC=yes\n").unwrap();
    // Commands that end in a semicolon are common: "history -a; $PROMPT_COMMAND".
    let rc = "PS1='user> '\nexport FROM_RC=no\nPROMPT_COMMAND='export FROM_RC=yes; '\n";
    std::fs::write(home.join(".bash_profile"), rc).unwrap();
    std::fs::copy(home.join(".bash_profile"), home.join(".bashrc")).unwrap();
    let scripts = dir.path().join("scripts");
    aether_pty::install_integration(&scripts).unwrap();

    let mut rig = start(program, &[], &home, Some(&scripts));
    rig.wait("prompt", |f, _| f.text().contains("user>"));
    rig.wait("directory", |_, e| {
        e.contains(&Seen::Terminal(Event::Cwd(Some(PathBuf::from(&home)))))
    });
    rig.type_text("echo rc=$FROM_RC; (exit 3)\r");
    rig.wait("command block", |_, e| {
        e.iter().any(|e| {
            matches!(e, Seen::Terminal(Event::CommandFinished { command, exit: Some(3), .. })
                if command == "echo rc=$FROM_RC; (exit 3)")
        })
    });
    let (tx, rx) = channel();
    rig.session.run(move |t| tx.send(t.last_command(1000)).unwrap());
    assert_eq!(rx.recv().unwrap().unwrap().2, "rc=yes");
    rig.wait("second prompt", |f, _| f.text().trim_end().ends_with("\nuser>"));
    rig.type_text("echo part");
    rig.wait("typed text", |f, _| f.text().ends_with("echo part"));
    let (tx, rx) = channel();
    rig.session.run(move |t| tx.send(t.current_input()).unwrap());
    assert_eq!(rx.recv().unwrap().as_deref(), Some("echo part"));
    // A loop runs in the shell itself: no other process has the terminal.
    wait_for_program(&rig, None);
    rig.type_text("\x15while :; do :; done\r");
    wait_for_program(&rig, Some("while"));
    rig.type_text("\x03");
    wait_for_program(&rig, None);
}

#[test]
fn full_screen_editor() {
    if !Path::new("/usr/bin/vim").exists() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let args = ["-u", "NONE", "-N", "-n", "notes.txt"];
    let mut rig = start("/usr/bin/vim", &args, dir.path(), None);
    rig.wait("vim", |f, _| f.modes.alt_screen && f.text().contains("~\n~"));
    rig.type_text("ihello 漢字\rworld\x1b");
    rig.wait("typed text", |f, _| f.text().starts_with("hello 漢字\nworld\n~"));
    rig.session.resize(Size { cols: 40, rows: 10, cell_px: (8, 16) });
    rig.wait("smaller screen", |f, _| {
        f.rows == 10 && f.cols == 40 && f.text().starts_with("hello 漢字\nworld\n~")
    });
    rig.type_text(":wq\r");
    rig.wait("exit", |_, e| e.contains(&Seen::Exited(Some(0))));
    let saved = std::fs::read_to_string(dir.path().join("notes.txt")).unwrap();
    assert_eq!(saved, "hello 漢字\nworld\n");
}

#[test]
fn zsh_integration() {
    if Path::new("/bin/zsh").exists() {
        check_integration("/bin/zsh");
    }
}

#[test]
fn bash_integration() {
    // PS0 needs bash 4.4, which macOS does not ship.
    for bash in ["/opt/homebrew/bin/bash", "/usr/local/bin/bash", "/bin/bash"] {
        let modern = std::process::Command::new(bash)
            .args(["-c", "((BASH_VERSINFO[0] >= 5))"])
            .status()
            .is_ok_and(|s| s.success());
        if modern {
            return check_integration(bash);
        }
    }
}
