//! Opens the real application and runs its self-test. Needs a desktop session:
//!
//! ```text
//! cargo test -p aetherterm --test smoke -- --ignored --nocapture
//! ```
//!
//! Set `AETHER_SHOTS` to a directory to keep the screenshots.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;

/// Stands in for a local model server.
fn model_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = Vec::new();
            let mut buf = [0; 4096];
            while !String::from_utf8_lossy(&request).contains("why did this fail?") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend(&buf[..n]),
                }
            }
            assert!(!String::from_utf8_lossy(&request).contains("abc123"), "a secret was sent");
            let answer = r#"{\"explanation\": \"The directory does not exist. Create it, or check the name for typing mistakes.\", \"command\": \"echo from-the-model\"}"#;
            let body = format!(r#"{{"choices":[{{"message":{{"content":"{answer}"}}}}]}}"#);
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all((head + &body).as_bytes());
        }
    });
    url
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success());
}

fn prepare(home: &Path) -> std::path::PathBuf {
    let project = home.join("project");
    fs::create_dir(&project).unwrap();
    for rc in [".zshrc", ".bashrc", ".bash_profile"] {
        fs::write(home.join(rc), "PS1='user> '\nunset HISTFILE\n").unwrap();
    }
    fs::write(
        project.join("README.md"),
        "# Sample project\n\nSome **bold** text and `code`.\n\n- one\n- two\n\n```\nlet x = 1;\n```\n",
    )
    .unwrap();
    fs::write(project.join("data.json"), r#"{"name":"demo","tags":["a","b"],"size":3.50}"#)
        .unwrap();
    let picture =
        image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([x as u8 * 4, y as u8 * 5, 160]));
    picture.save(project.join("photo.png")).unwrap();

    let png = fs::read(project.join("photo.png")).unwrap();
    let demo = format!(
        "\x1b[1mbold\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4:3;58;5;9mcurly\x1b[0m \x1b[38;2;255;128;0mtrue colour\x1b[0m \x1b[7minverse\x1b[0m\n\
         ┌────┬────┐ 漢字 한국어 🚀 👩‍💻 🇩🇪 e\u{301}\n│ ab │ cd │ λ → ✓ ░▒▓█\n└────┴────┘\n\
         \x1b_Ga=T,f=100,c=12,r=4,C=1;{}\x1b\\\x1b[14C\x1b_Ga=T,f=24,s=1,v=2,c=6,r=4,C=1;/wAAAAD/\x1b\\\n\n\n\n\nend of demo\n",
        base64(&png)
    );
    fs::write(project.join("demo.txt"), demo).unwrap();

    git(&project, &["init", "-q"]);
    git(&project, &["add", "README.md", "data.json"]);
    git(&project, &["commit", "-qm", "Add the sample project"]);
    fs::write(project.join("data.json"), r#"{"name":"demo","tags":["a","b"],"size":3.5}"#).unwrap();

    let plugin = home.join("plugins/counter");
    fs::create_dir_all(&plugin).unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/plugin-example");
    fs::copy(example.join("plugin.toml"), plugin.join("plugin.toml")).unwrap();
    fs::write(plugin.join("plugin.wasm"), wat::parse_file(example.join("plugin.wat")).unwrap())
        .unwrap();
    project
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    data.chunks(3)
        .flat_map(|c| {
            let n = u32::from(c[0]) << 16
                | u32::from(*c.get(1).unwrap_or(&0)) << 8
                | u32::from(*c.get(2).unwrap_or(&0));
            (0..4).map(move |i| {
                if i > c.len() {
                    '='
                } else {
                    char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize])
                }
            })
        })
        .collect()
}

fn smoke(renderer: &str) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let project = prepare(&home);
    let shots = match std::env::var_os("AETHER_SHOTS") {
        Some(dir) => Path::new(&dir).join(renderer),
        None => home.join("shots"),
    };
    fs::create_dir_all(&shots).unwrap();
    let config = home.join("config.toml");
    fs::write(
        &config,
        format!(
            "[window]\nrenderer = \"{renderer}\"\ncolumns = 110\nrows = 30\nmenu_bar = {}\n\
             [ai]\nenabled = true\nprovider = \"openai-compatible\"\nmodel = \"test\"\nendpoint = \"{}\"\n\
             [plugins]\nenabled = true\ndirectory = \"{}\"\n\
             [plugins.grants]\ncounter = [\"status\", \"commands\"]\n",
            renderer == "gpu",
            model_server(),
            home.join("plugins").display(),
        ),
    )
    .unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_aetherterm"))
        .arg("--config")
        .arg(&config)
        .arg("--directory")
        .arg(&project)
        .arg("--smoke-test")
        .arg(&shots)
        .env("HOME", &home)
        .env_remove("ZDOTDIR")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .status()
        .unwrap();
    assert!(status.success(), "the self-test failed: {status}");
}

#[test]
#[ignore = "opens a window"]
fn gpu() {
    smoke("gpu");
}

#[test]
#[ignore = "opens a window"]
fn cpu() {
    smoke("cpu");
}
