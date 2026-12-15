# Architecture

One process. The window thread owns the interface and the renderers. Every pane
has its own session with four small threads.

In the application, `App` holds what windows share (settings, clipboard, workers,
plugins) and one `Win` per window. A window never reaches into another one: it
leaves a `Request`, such as opening or closing a window, and `App` carries it out
after the current event.

```text
shell ──read──▶ reader ──4 buffers──▶ engine ──mailbox──▶ window thread ──▶ GPU/CPU
  ▲                                     │ ▲
  └──write── writer ◀──byte queue───────┘ └── commands ── window thread
```

## Rules

1. **One owner per terminal.** Only a session's engine thread touches its grid.
   Others send it closures (`Session::run`).
2. **The window thread never waits.** Input goes into a byte-bounded queue,
   commands into a bounded channel. Files, Git and AI run on worker threads.
3. **Slow readers merge, they do not queue.** The mailbox holds one frame, and
   none at all for a tab that has been in the background for 10 seconds.
   While the window has not collected it, the engine marks more lines in its own
   grid and draws once the frame is taken. A flood is painted at display speed.
4. **Full buffers push back.** When the engine falls behind, the reader stops
   reading and the program blocks on its terminal, as it would anywhere else.
5. **A panic ends one session.** Engines run under `catch_unwind`, so the
   release profile must keep unwinding. Image decoding runs in a child process.

## Crates

Dependencies point downwards only.

| Crate | Job |
|---|---|
| `apps/aetherterm` | Window, panes, shortcuts, dialogs, workers |
| `aether-session` | Threads, channels, mailbox |
| `aether-render` | Fonts, glyph atlas, Metal renderer, CPU fallback |
| `aether-wgpu` | The same GPU drawing for Linux and Windows |
| `aether-vt` | Parser and terminal state |
| `aether-pty` | Shell start-up, PTY, shell integration scripts |
| `aether-git`, `-preview`, `-ai`, `-plugin` | Optional features |
| `aether-input`, `-config`, `-layout` | Key and mouse encoding, settings, pane tree |
| `aether-grid` | Cells, styles, screen, scrollback, rewrapping |
| `aether-protocol`, `-security` | Pure parsers; pure policy decisions |
| `aether-core` | Shared types and limits |

## Decisions

**Own parser.** The `vte` crate drops APC strings, which Kitty graphics needs.
Ours also drops oversized strings whole. `vte` is still used in tests: both
parsers must report the same events for random input.

**8-byte cells.** A cell is a code point, a style number and width flags. Styles
and multi-code-point graphemes are interned in bounded tables. When a table
fills up, entries no cell uses are collected.

**Packed scrollback.** Rows that scroll off lose their trailing blanks and are
stored as text bytes plus colour runs, about an eighth of their screen size for
plain text. They go into 64 KiB chunks; at the limit the oldest chunk is reused,
so a full scrollback does not allocate. Reading history unpacks one row at a
time.

**Search on the engine thread.** It walks logical lines from the newest, so text
that wraps is found too, and keeps at most 10,000 matches. Stepping looks again,
because new output may have arrived.

**Ligatures by run.** Neighbouring symbols with the same style are shaped
together and cached. Fonts without ligatures skip all of it.

**One kind of drawing.** Tab bar, dialogs and lists are text grids like the
terminal itself. Every renderer gets the same scene, and a test compares them.

**Two GPU backends.** `aether_render::batch` decides what to upload and draw;
a backend only moves bytes. Linux and Windows use wgpu. macOS talks to Metal
directly, which saves several megabytes per window and half the drawing time.
Both backends run in tests on a Mac. Keep `shader.metal` and `shader.wgsl` in
step.

**Git through the `git` program.** It gives exact answers. SECURITY.md explains
how it is kept from running code out of a repository.
