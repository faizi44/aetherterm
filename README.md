<p align="center">
  <img src="assets/banner.png" alt="AetherTerm. A fast terminal that leaves your memory alone." width="100%">
</p>

<p align="center">
  <a href="https://github.com/faizi44/aetherterm/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/faizi44/aetherterm?style=flat-square&color=5fd0cf&labelColor=151a27"></a>
  <a href="https://github.com/faizi44/aetherterm/actions/workflows/ci.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/faizi44/aetherterm/ci.yml?style=flat-square&label=tests&labelColor=151a27"></a>
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-5fd0cf?style=flat-square&labelColor=151a27">
  <img alt="MIT or Apache-2.0" src="https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-5fd0cf?style=flat-square&labelColor=151a27">
</p>

<h3 align="center">
  <a href="https://github.com/faizi44/aetherterm/releases/latest/download/AetherTerm-0.1.0.dmg">⬇&nbsp; Download for Mac</a>
</h3>
<p align="center">Apple silicon and Intel · macOS 11 or newer · 12 MB · <a href="#install">how to open it the first time</a></p>

Terminals have become heavy. Open twenty tabs and some take hundreds of megabytes,
just to show text. AetherTerm is a full terminal, drawn by the GPU, with tabs,
splits, themes, search and Git status, that starts at about 23 MB and stays near
50 MB with twenty full tabs.

It also takes one old problem seriously: **anything a program prints may be
hostile**. A log file, a web server's answer or a machine you are logged into
should never be able to run commands on yours.

<p align="center">
  <img src="assets/screenshot-splits.png" alt="Three coloured tabs. The first one shows a code change, a bar chart and a Git history side by side." width="900">
</p>

## Why AetherTerm

- **Light.** One window shares its buffers between all tabs, and old output is
  packed tightly. A window nobody can see gives its picture back.
- **Quick.** A key press reaches the GPU in about half a millisecond. Idle, it
  uses no processor time that we could measure.
- **Careful.** Pasted commands, clipboard access, look-alike links and closing a
  running program all ask first. [How it protects you](docs/SECURITY.md)
- **Ready to use.** Ligatures, emoji, themes, search and completion work without
  any configuration.

### Memory, measured

Twenty tabs, each holding the same 12,000 lines of source code:

| Window | AetherTerm | Ghostty 1.2.3 | Apple Terminal |
|---|---|---|---|
| 110 × 30 characters | **42 to 48 MB** | 658 to 679 MB | not measured |
| Nearly full screen, 3440 × 1440 | **82 to 87 MB** | 2,135 to 2,205 MB | 797 to 1,008 MB more than before |

<details>
<summary>How this was measured, and what it does not say</summary>

- On 15 December 2026, on one M1 Pro with macOS 26.1 and a normal (1x) display,
  with Apple's `footprint` tool and each program's default settings. AetherTerm was
  a build from earlier that day.
- Apple Terminal was already in use, so its number is what twenty tabs added. Its
  window was about 20% larger.
- Shells are separate programs and not included: about 2.3 MB per zsh.
- With a single tab the difference is small: 23 MB against 53 MB for Ghostty.
- On a Retina display a window has four times the pixels. AetherTerm then takes
  about 34 MB with one tab, and 50 to 53 MB with twenty full ones.
- This is about memory only. Both others are mature programs with features that
  AetherTerm does not have, such as tabs you can drag into a window of their own.

[More numbers, and how to repeat them](docs/PERFORMANCE.md)
</details>

## Install

1. [Download AetherTerm](https://github.com/faizi44/aetherterm/releases/latest/download/AetherTerm-0.1.0.dmg),
   open the file and drag AetherTerm into Applications.
2. Open it. macOS says that it could not verify the app. Choose **Done**.
3. Go to **System Settings → Privacy & Security**, scroll down, and choose **Open
   Anyway** next to AetherTerm. You only do this once.

   On macOS 14 or older, right-click AetherTerm in Applications and choose **Open**
   instead of steps 2 and 3.

macOS asks because the app is not signed with a paid Apple developer account yet.
If you would rather not trust a download, [build it yourself](#build-it-yourself): it is
one command. Each [release](https://github.com/faizi44/aetherterm/releases) lists a
checksum for the file.

## A tour

### Tabs you can tell apart

Right-click a tab to name it, colour it or change its theme. Drag tabs to reorder
them. The `▾` next to `+` opens a new tab in one of eleven themes, so production
can look different from your laptop.

<p align="center">
  <img src="assets/screenshot-themes.png" alt="The list of built-in themes, opened from the tab bar." width="800">
</p>

### Find anything you have seen

`Cmd+F` searches everything that scrolled by, marks every match and counts them.

<p align="center">
  <img src="assets/screenshot-search.png" alt="Searching for a word, with all seven matches marked." width="800">
</p>

### Aether Assist

**Stuck on a command? Ask without leaving the prompt.** Press `Cmd+I`, say what you
want or why something failed, and get an answer with a command that fits your shell.

- **You see it first.** The exact text is on screen before anything is sent, with
  likely passwords and keys masked.
- **You stay in charge.** A suggested command is typed at your prompt. It never runs
  by itself.
- **You pick the model.** A cloud service, or one on your own computer that keeps
  everything there.

It is off until you turn it on. [Set up Aether Assist](docs/ASSIST.md)

### And the rest

- **Splits** to the right and down, resized with the mouse.
- **Command blocks.** Jump from prompt to prompt, see which commands failed, and
  copy the output of the last one. Works by itself in zsh, and in bash 4.4 or newer.
- **Completion** from your history and files, without any service behind it.
- **Git status** of the current folder in the status bar, with details on `Cmd+G`.
- **Previews** of text, JSON, Markdown and images on `Cmd+O`.
- **Asks before it closes** a pane, tab or window in which a program is running.
- **Text as it should be:** ligatures, true colour, emoji, Chinese, Japanese and
  Korean, input methods, and box drawing without gaps.
- **Modern protocols:** Kitty graphics and keyboard, synchronized updates, curly
  underlines, hyperlinks. [All of them](docs/PROTOCOLS.md)
- **[Plugins](docs/plugin-example/plugin.wat)** that run in a sandbox. Off by default.

## Shortcuts

On a Mac everything is also in the menu bar. `Cmd+/` (`Ctrl+Shift+/` elsewhere) lists
all shortcuts.

| | macOS | Linux, Windows |
|---|---|---|
| New tab, new window | `Cmd+T`, `Cmd+N` | `Ctrl+Shift+T`, `Ctrl+Shift+N` |
| New tab with a theme | `Cmd+Shift+T` | the `▾` next to `+` |
| Close pane, tab, window | `Cmd+W`, `Cmd+Alt+W`, `Cmd+Shift+W` | `Ctrl+Shift+W`, `×`, window button |
| Split right, down | `Cmd+D`, `Cmd+Shift+D` | `Ctrl+Shift+E`, `Ctrl+Shift+O` |
| Move between panes | `Cmd+Alt+arrows` | `Ctrl+Alt+arrows` |
| Search | `Cmd+F` | `Ctrl+Shift+F` |
| Next, previous match | `Cmd+G` or `Enter`, `Shift+Enter` | `Enter`, `Shift+Enter` |
| Previous, next prompt | `Cmd+Up`, `Cmd+Down` | `Ctrl+Shift+Up`, `Ctrl+Shift+Down` |
| Select all | `Cmd+A` | `Ctrl+Shift+A` |
| Complete | `Ctrl+Space` | `Ctrl+Space` |
| Preview a file | `Cmd+O` | `Ctrl+Shift+P` |
| Git status | `Cmd+G` | `Ctrl+Shift+G` |
| Aether Assist | `Cmd+I` | `Ctrl+Shift+I` |
| Open a link | `Cmd+click` | `Ctrl+click` |
| Settings | `Cmd+,` | `Ctrl+,` |

With the mouse: middle-click closes a tab, double-click renames it. Right-click in a
pane opens a menu. Shift+click extends a selection, and Shift also selects in programs
that use the mouse themselves.

On a Mac, Option with the arrow keys moves by word, and Command moves to the start or
end of the line. The left Option key is Alt and the right one types symbols;
`option_as_alt` changes that. `open -a AetherTerm FOLDER` opens a window in a folder.

## Settings

`Cmd+,` opens the settings file, creating it first if needed. Save it, click back
into AetherTerm, and the changes apply.

```toml
[theme]
name = "Nord"        # or Dracula, Tokyo Night, Catppuccin Mocha, GitHub Light, …

[font]
family = "Menlo"     # any installed font; JetBrains Mono is built in
size = 14

[window]
confirm_close = true
```

[Every option, explained](docs/config.example.toml). The file is
`~/.config/aetherterm/config.toml`, or `%APPDATA%\aetherterm\config.toml` on Windows.

## Build it yourself

You need [Rust](https://rustup.rs). The right version installs itself.

```sh
git clone https://github.com/faizi44/aetherterm
cd aetherterm
cargo run --release         # try it
scripts/bundle-macos.sh     # build dist/AetherTerm.app
```

`cargo build --release --no-default-features --features gpu` leaves out Git,
previews, Aether Assist and plugins.

```sh
cargo test --workspace
cargo test -p aetherterm --test smoke -- --ignored   # opens real windows
cargo bench -p aether-tests
```

How it works inside: [architecture](docs/ARCHITECTURE.md),
[security](docs/SECURITY.md), [performance](docs/PERFORMANCE.md),
[protocols](docs/PROTOCOLS.md).

## Where it stands

This is version 0.1, and young. Keep your current terminal around while you try it.

- **macOS** is what it is developed and tested on. Intel Macs have only been tested
  through Rosetta.
- **Linux and Windows** build from source, but nobody has used them for real yet.
- **Not there yet:** reopening windows and tabs after quitting, tabs that can be
  dragged out of their window, rectangular selection, screen-reader support. The emoji
  picker and dictation probably do not work.
- **Aether Assist** has been tested against a stand-in server, not with a real model yet.

Found something? [Open an issue](https://github.com/faizi44/aetherterm/issues). For
security problems, please use
[a private report](https://github.com/faizi44/aetherterm/security/advisories/new).

## Licence

MIT or Apache-2.0, at your option. JetBrains Mono is included under the
[SIL Open Font License](crates/aether-render/fonts/OFL.txt).
