# Supported protocols

`TERM` is `xterm-256color`, so remote hosts need no extra terminfo entry.

| Area | Support |
|---|---|
| Text | UTF-8, grapheme clusters, wide characters, DEC line drawing |
| SGR | All common attributes, curly, dotted, dashed and coloured underlines, 256 and true colour in `;` and `:` forms |
| Screen | Alternate screen, scroll regions, origin, insert, autowrap, reverse video, synchronized updates (2026) |
| Keyboard | xterm encoding; Kitty protocol flags 1, 2 and 8 |
| Mouse | Modes 9, 1000, 1002, 1003; SGR (1006) and original encoding; alternate scroll (1007) |
| Input | Bracketed paste (2004), focus reports (1004) |
| OSC | 0, 2 title · 4, 10, 11, 12, 104, 110, 111, 112 colours · 7 directory · 8 links · 52 clipboard · 133 command blocks |
| Reports | DA1, DA2, DSR 5 and 6, DECRQM, DECRQSS (`m`, `r`, `SP q`), XTVERSION, XTGETTCAP (TN, Co, RGB), window size in cells and pixels |
| Kitty graphics | RGB, RGBA and PNG, zlib, chunks, placements, cropping, z-order, deletion |

Not supported: Kitty animation and Unicode placeholders, Sixel, left and right
margins, right-to-left layout.

Command blocks need shell integration. AetherTerm adds it to zsh and to bash 4.4
or newer by itself. Shells that send OSC 133 on their own work as well.
