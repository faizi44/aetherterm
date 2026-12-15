//! Real programs inside a session: SSH, editors, pagers and REPLs. Programs
//! that are not installed are skipped.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use aether_core::RFlags;
use aether_session::Size;
use aether_vt::Event;
use common::{Rig, Seen, start};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SMALL: Size = Size { cols: 60, rows: 15, cell_px: (8, 16) };

fn exists(program: &str) -> bool {
    let found = Path::new(program).exists();
    if !found {
        eprintln!("skipped: {program} is not installed");
    }
    found
}

fn exited(rig: &mut Rig) {
    rig.wait("exit", |_, e| e.iter().any(|e| matches!(e, Seen::Exited(_))));
}

/// A private SSH server: this machine only, temporary keys, one test.
struct Server {
    process: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Server {
    fn start(dir: &Path) -> Option<Self> {
        if !exists("/usr/sbin/sshd") || !exists("/usr/bin/ssh-keygen") {
            return None;
        }
        for key in ["host", "user"] {
            let ok = Command::new("/usr/bin/ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(dir.join(key))
                .status()
                .unwrap();
            assert!(ok.success());
        }
        std::fs::copy(dir.join("user.pub"), dir.join("authorized")).unwrap();
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let d = dir.display();
        // A plain shell that stays in the temporary directory. sshd itself
        // starts in the developer's real home.
        let shell = format!(
            "cd {d} && exec /usr/bin/env HOME={d} HISTFILE=/dev/null PS1='remote> ' ENV= /bin/sh -i"
        );
        let config = format!(
            "ListenAddress 127.0.0.1\nPort {port}\nHostKey {d}/host\nPidFile none\n\
             AuthorizedKeysFile {d}/authorized\nStrictModes no\nUsePAM no\n\
             PasswordAuthentication no\nKbdInteractiveAuthentication no\n\
             ForceCommand {shell}\n"
        );
        std::fs::write(dir.join("sshd_config"), config).unwrap();
        let process = Command::new("/usr/sbin/sshd")
            .args(["-D", "-e", "-f"])
            .arg(dir.join("sshd_config"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(dir.join("sshd.log")).unwrap())
            .spawn()
            .ok()?;
        let server = Self { process, port };
        let began = Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            if began.elapsed() > Duration::from_secs(5) {
                let log = std::fs::read_to_string(dir.join("sshd.log")).unwrap_or_default();
                eprintln!("skipped: sshd did not start: {log}");
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Some(server)
    }

    fn connect(&self, dir: &Path) -> Rig {
        let key = dir.join("user");
        let hosts = format!("UserKnownHostsFile={}", dir.join("known").display());
        let port = self.port.to_string();
        let args = [
            "-F",
            "none",
            "-tt",
            "-p",
            &port,
            "-i",
            key.to_str().unwrap(),
            "-o",
            &hosts,
            "-o",
            "StrictHostKeyChecking=accept-new",
            "-o",
            "IdentitiesOnly=yes",
            "127.0.0.1",
        ];
        let mut rig = start("/usr/bin/ssh", &args, dir, None);
        rig.wait("remote prompt", |f, _| f.text().ends_with("remote>"));
        rig
    }
}

#[test]
fn ssh() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let Some(server) = Server::start(&dir) else { return };
    let mut rig = server.connect(&dir);

    // The remote side knows the terminal type and sees every resize.
    rig.type_text("echo $TERM; stty size\r");
    rig.wait("terminal type", |f, _| f.text().contains("xterm-256color\n24 80"));
    rig.session.resize(SMALL);
    rig.wait("local resize", |f, _| f.cols == 60);
    rig.type_text("clear; stty size\r");
    rig.wait("remote resize", |f, _| f.text().starts_with("15 60\nremote>"));

    // Colour and text in other scripts arrive intact.
    rig.type_text("clear; printf '\\033[1;32mgreen\\033[0m \\346\\274\\242\\345\\255\\227 \\360\\237\\232\\200\\n'\r");
    rig.wait("colour", |f, _| {
        f.lines[0].text() == "green 漢字 🚀" && f.lines[0].cells[0].flags.contains(RFlags::BOLD)
    });

    // A directory report from another host must not be taken for a local one.
    rig.type_text("printf '\\033]7;file://some-other-host/etc\\007'\r");
    rig.wait("remote directory", |_, e| e.contains(&Seen::Terminal(Event::Cwd(None))));

    // Interrupting a remote flood.
    rig.type_text("yes flood\r");
    rig.wait("flood", |f, _| f.scroll_total > 2000);
    rig.type_text("\x03");
    rig.wait("prompt after interrupt", |f, _| f.text().ends_with("remote>"));

    if exists("/usr/bin/vim") {
        rig.type_text("vim -u NONE -N -n r.txt\r");
        rig.wait("remote vim", |f, _| f.modes.alt_screen && f.text().contains("~\n~"));
        rig.type_text("iover ssh\x1b:wq\r");
        rig.wait("back at the prompt", |f, _| !f.modes.alt_screen && f.text().ends_with("remote>"));
        assert_eq!(std::fs::read_to_string(dir.join("r.txt")).unwrap(), "over ssh\n");
    }
    rig.type_text("exit 5\r");
    rig.wait("remote exit status", |_, e| e.contains(&Seen::Exited(Some(5))));

    // Losing the connection ends the session instead of hanging it.
    let mut rig = server.connect(&dir);
    rig.type_text("kill -9 $PPID\r");
    rig.wait("lost connection", |_, e| e.contains(&Seen::Exited(Some(255))));
}

#[test]
fn screen_multiplexer() {
    if !exists("/usr/bin/screen") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let args = ["-c", "/dev/null", "-S", "aethertest", "/bin/sh"];
    let mut rig = start("/usr/bin/screen", &args, dir.path(), None);
    rig.wait("shell in screen", |f, _| f.text().trim_end().ends_with('$'));
    rig.type_text("echo in-$TERM\r");
    rig.wait("inner terminal", |f, _| f.text().contains("\nin-screen"));
    rig.session.resize(SMALL);
    rig.type_text("clear; stty size\r");
    rig.wait("size passed on", |f, _| f.text().contains("15 60"));
    // A second window inside screen, then close both.
    rig.type_text("\x01c");
    rig.wait("second window", |f, _| !f.text().contains("15 60"));
    rig.type_text("exit\r");
    rig.wait("first window again", |f, _| f.text().contains("15 60"));
    rig.type_text("exit\r");
    exited(&mut rig);
}

#[test]
fn pagers_editors_and_monitors() {
    let dir = tempfile::tempdir().unwrap();
    let text: String = (1..=500).map(|i| format!("line {i}\n")).collect();
    std::fs::write(dir.path().join("long.txt"), text).unwrap();

    if exists("/usr/bin/less") {
        let mut rig = start("/usr/bin/less", &["long.txt"], dir.path(), None);
        rig.wait("less", |f, _| f.modes.alt_screen && f.lines[0].text() == "line 1");
        rig.type_text("G");
        rig.wait("end of file", |f, _| f.text().contains("line 500\n"));
        rig.type_text("/line 25$\r");
        rig.type_text("g/line 25$\r");
        rig.wait("search", |f, _| f.lines[0].text() == "line 25");
        rig.type_text("q");
        exited(&mut rig);
    }
    if exists("/usr/bin/man") {
        let mut rig = start("/usr/bin/man", &["ls"], dir.path(), None);
        rig.wait("manual page", |f, _| f.text().contains("NAME") && f.text().contains("SYNOPSIS"));
        rig.type_text("q");
        exited(&mut rig);
    }
    if exists("/usr/bin/nano") {
        let mut rig = start("/usr/bin/nano", &["n.txt"], dir.path(), None);
        rig.wait("editor", |f, _| f.modes.alt_screen && f.text().contains("^X"));
        rig.type_text("typed text");
        rig.wait("text", |f, _| f.text().contains("typed text"));
        rig.type_text("\x18");
        rig.wait("question", |f, _| f.text().contains("Save modified"));
        rig.type_text("n");
        exited(&mut rig);
    }
    if exists("/usr/bin/top") {
        let mut rig = start("/usr/bin/top", &[], dir.path(), None);
        rig.wait("process list", |f, _| f.text().contains("PID") && f.text().contains("CPU"));
        rig.session.resize(SMALL);
        rig.wait("smaller list", |f, _| f.rows == 15 && f.text().contains("PID"));
        rig.type_text("q");
        exited(&mut rig);
    }
}

#[test]
fn interactive_interpreters() {
    let dir = tempfile::tempdir().unwrap();
    for python in ["/opt/homebrew/bin/python3", "/usr/bin/python3"] {
        if exists(python) {
            let mut rig = start(python, &["-q", "-I"], dir.path(), None);
            rig.wait("python prompt", |f, _| f.text().contains(">>>"));
            rig.type_text("print('sum', 40 + 2)\r");
            rig.wait("python answer", |f, _| f.text().contains("\nsum 42"));
            rig.type_text("exit()\r");
            exited(&mut rig);
            break;
        }
    }
    for node in ["/opt/homebrew/bin/node", "/usr/bin/node"] {
        if exists(node) {
            let mut rig = start(node, &[], dir.path(), None);
            rig.wait("node prompt", |f, _| f.text().trim_end().ends_with('>'));
            rig.type_text("'a'.repeat(5) + 'b'\r");
            rig.wait("node answer", |f, _| f.text().contains("\n'aaaaab'"));
            rig.type_text(".exit\r");
            exited(&mut rig);
            break;
        }
    }
}
