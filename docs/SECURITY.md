# Security

Terminal output is untrusted: it may come from a remote host, a log file or a
hostile repository. Reading it must not run code, reveal data or wear out the
machine.

## What programs can ask for

| Request | Answer |
|---|---|
| Colours, cursor, modes, title | Allowed; titles are cleaned |
| Hyperlinks (OSC 8) | `http`, `https` and `mailto` only. The target shows on hover; opening takes a modifier click. Look-alike addresses ask first |
| Write the clipboard (OSC 52) | Asks, and says so if not all of the text is shown |
| Read the clipboard (OSC 52) | Denied; can be set to ask |
| Images (Kitty) | In-band data only. Requests to open local files or shared memory are refused |
| Report the window title, move the window | Never |
| Anything unknown | Ignored |

Replies contain only numbers, fixed text and colours. Text from a program is
never sent back as input.

Dialogs opened by a program ignore keys until the keyboard has been quiet for
0.7 seconds, and need `Y`, not Enter, so typing cannot accept them by accident.
One refusal silences that pane.

## Other boundaries

- **Paste.** Control characters are removed, including the sequence that would
  end bracketed paste early. Lines that would run at once need confirmation.
  With shell integration, every prompt starts with bracketed paste off until the
  shell turns it on, so output cannot fake it. Without, a program could, and
  several pasted lines might then run unasked.
- **Git.** A repository's own configuration can name programs to run, even for
  `git status`. File-system monitors, content filters, hooks, pagers, signature
  checks and all transports are overridden. If a filter cannot be overridden,
  there is no status. Submodules are skipped. The test
  first proves that each trap works with plain `git`.
- **Images.** PNG, JPEG and GIF are decoded by a child process with an empty
  environment, a pixel limit and a 5 second limit. Its output is checked.
- **Directories.** A program can report its directory (OSC 7), which is then used
  for Git, completion and new tabs. Only reports with this computer's name count
  as local, and network paths never do: on Windows, looking at one logs in there.
- **Previews.** Regular files only, 2 MB of text, control characters removed.
- **AI.** Off by default. Likely secrets are masked, invisible characters are
  removed, and the exact text is shown before sending, with a note if there is
  more to scroll to. Only HTTPS, or HTTP to this computer and then without any
  proxy; no redirects. Suggested
  commands with several lines or hidden characters are dropped. The rest are
  typed at the prompt, never run. Requests to Claude allow the API to retry a
  declined request on another Claude model.
- **Plugins.** Off by default. Wasm with no files, network, environment or
  clock. Each capability must be requested by the plugin and granted by you. A
  plugin's name must match its folder, so it cannot use another's grants.
  Memory stops at 4 MiB and runaway code is cut off.
- **Command blocks** are for navigation. Any program can forge the marks, so
  nothing relies on them.

## Limits

`aether_core::Limits` caps scrollback, escape sequence length, styles,
graphemes, links, image pixels and bytes, replies and queued input. Titles,
directories and other events wait in a short list per session, where only the
latest of a kind is kept. Tests feed the engine random and hostile input against
these limits.

## Known gaps

- The image helper is a separate process but not an operating-system sandbox.
- Secret masking is a best effort. Read what you send.
- `unsafe` is denied across the workspace, with a few exceptions that carry a
  `SAFETY` note per use: the memory-mapped font files
  (`aether-render/src/fonts.rs`), the Metal renderer
  (`aether-render/src/metal.rs`), duplicating the terminal's descriptor
  (`aether-pty/src/unix.rs`), and the AppKit calls for the window, the menu bar
  and quitting (`macos.rs` and `menu.rs` in `apps/aetherterm/src`).
  Dependencies contain their own.
- The macOS bundle uses the hardened runtime, but is signed for one computer
  only. Its entitlements let programs in the terminal ask for the microphone,
  camera and so on; macOS still asks you.
