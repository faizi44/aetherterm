# Performance and memory

Measured on 15 December 2026: Apple M1 Pro, macOS 26.1, release build, 120 × 36
window, one 60 Hz display at 1x and the built-in display at 2x.

| | Result |
|---|---|
| Key press to frame handed to the GPU | 0.4 to 0.5 ms median |
| The first key after a pause | 1.1 to 1.5 ms median |
| Key press to frame, CPU renderer | 1.5 to 2 ms median |
| `seq 1 999999` including drawing | 0.9 s |
| Parsing plain text | about 250 MiB/s |
| Parsing coloured text, true colour or not | about 120 MiB/s |
| Parsing box drawing, as in htop or tmux | about 135 MiB/s |
| Processor use when idle | none measurable in 10 s |
| Painting when idle | none |

Latency ends when the frame is submitted. The display adds up to one refresh.

## Memory

Idle footprint, as macOS charges it to the process (`footprint PID`), with the
window visible:

| | Footprint |
|---|---|
| **Default, 1x display** | **23 to 25 MB** |
| 80 × 24 window | 21 to 22 MB |
| After a million lines (10,000 kept) | 24.4 MB |
| CPU renderer | 27 MB |
| **Default, 2x (Retina) display** | **about 34 MB** |
| Each further window, 110 × 30 at 2x | about 11 MB, returned when it closes |
| For comparison: an empty window, no terminal | 17 MB |

The 25 MB goal is just met at 1x and missed at 2x. At 2x the window has four times
the pixels, and the one buffer on screen takes 10 MB. That buffer cannot go
away while the window is visible.

### Many tabs

A fresh 110 × 30 window at 1x, three runs:

| | Footprint |
|---|---|
| 1 tab | 20 MB |
| 20 tabs | 29 to 32 MB, about 0.6 MB per tab |
| 20 tabs with 10,000 lines of plain text each | 45 to 46 MB, about 1.3 MB per tab |
| After closing 19 of them | 33 to 34 MB |

Each shell is a process of its own: an idle zsh takes 2.3 MB, so 20 of them add
about 46 MB outside AetherTerm. After closing tabs the allocator keeps some freed
memory and uses it for the next ones. Nothing leaks: live memory, threads and
shells return to where they were.

Lines in many colours take more. With a new colour for every character, 10,000
lines need about 7 MB.

RSS is about 80 MB, but it mostly counts system libraries that every app shares.

### What keeps it low

- **Metal instead of wgpu on macOS.** wgpu brings its own shader compiler,
  staging memory and a 512 KB buffer of zeros.
- **One window buffer when idle.** After a second without drawing, the spare
  buffer, working memory and finished GPU commands are released
  (`MetalRenderer::trim`). The next frame brings them back.
- **An sRGB window.** Otherwise AppKit keeps about 1 MB of conversion tables
  for each kind of colour it converts to the display's profile.
- **Packed history.** Screen cells take 8 bytes. Rows that scroll off are stored
  as text plus colour runs, so 10,000 rows of typical output take about 1 MB
  instead of 5. History lives in mappings of its own, which go back to the
  system when a tab closes. The default cap is 16 MB per pane.

- **Nothing kept for nobody.** A window that has been covered for 5 seconds gives
  back its picture, 2 MB at 1x here and more at 2x. A tab that has been in the
  background for 10 seconds keeps no frame.
- **Small previews.** Images are shrunk to the size they are shown in by the
  process that decodes them.

AetherTerm's own heap is well under 1 MB in an idle window. The rest belongs to
AppKit, the Metal driver and the window buffer.

## Repeat the measurements

```sh
cargo bench -p aether-tests
cargo test --release -p aetherterm --test smoke -- --ignored --nocapture
footprint $(pgrep aetherterm)
# Only the tab scenario; `windows` works too:
AETHER_SMOKE=tabs cargo test --release -p aetherterm --test smoke gpu -- --ignored --nocapture
```
