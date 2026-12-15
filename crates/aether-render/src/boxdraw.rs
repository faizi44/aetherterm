//! Box-drawing and block characters drawn to fill the cell exactly, so lines
//! join up whatever the font and line height.

/// Arm weights for U+2500..U+2580, sixteen per row, as left, right, up, down.
/// 0 none, 1 light, 2 heavy, 3 double. `....` leaves the character to the font.
const ARMS: [&str; 8] = [
    "1100 2200 0011 0022 .... .... .... .... .... .... .... .... 0101 0201 0102 0202",
    "1001 2001 1002 2002 0110 0210 0120 0220 1010 2010 1020 2020 0111 0211 0121 0112",
    "0122 0221 0212 0222 1011 2011 1021 1012 1022 2021 2012 2022 1101 2101 1201 2201",
    "1102 2102 1202 2202 1110 2110 1210 2210 1120 2120 1220 2220 1111 2111 1211 2211",
    "1121 1112 1122 2121 1221 2112 1212 2221 2212 2122 1222 2222 .... .... .... ....",
    "3300 0033 0301 0103 0303 3001 1003 3003 0310 0130 0330 3010 1030 3030 0311 0133",
    "0333 3011 1033 3033 3301 1103 3303 3310 1130 3330 3311 1133 3333 .... .... ....",
    ".... .... .... .... 1000 0010 0100 0001 2000 0020 0200 0002 1200 0012 2100 0021",
];

struct Canvas {
    w: i32,
    h: i32,
    data: Vec<u8>,
}

impl Canvas {
    fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, alpha: u8) {
        for y in y0.max(0)..y1.min(self.h) {
            for x in x0.max(0)..x1.min(self.w) {
                self.data[(y * self.w + x) as usize] = alpha;
            }
        }
    }

    fn plot(&mut self, f: impl Fn(f32, f32) -> f32) {
        for y in 0..self.h {
            for x in 0..self.w {
                let alpha = f(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0);
                let cell = &mut self.data[(y * self.w + x) as usize];
                *cell = (*cell).max((alpha * 255.0) as u8);
            }
        }
    }
}

/// Returns a `w * h` coverage mask, or `None` for characters left to the font.
pub fn draw(c: char, w: u32, h: u32) -> Option<Vec<u8>> {
    let (wi, hi) = (w as i32, h as i32);
    let mut canvas = Canvas { w: wi, h: hi, data: vec![0; (w * h) as usize] };
    let (wf, hf) = (w as f32, h as f32);
    match c as u32 {
        code @ 0x256d..=0x2570 => arc(&mut canvas, code - 0x256d),
        code @ 0x2500..=0x257f => {
            let i = (code - 0x2500) as usize;
            let arms = ARMS[i / 16].as_bytes().get(i % 16 * 5..i % 16 * 5 + 4)?;
            if arms[0] == b'.' {
                return None;
            }
            lines(&mut canvas, [arms[0] - b'0', arms[1] - b'0', arms[2] - b'0', arms[3] - b'0']);
        }
        0x2580 => canvas.fill(0, 0, wi, (hi + 1) / 2, 255),
        code @ 0x2581..=0x2588 => {
            let n = (code - 0x2580) as i32;
            canvas.fill(0, hi - (hi * n + 4) / 8, wi, hi, 255);
        }
        code @ 0x2589..=0x258f => {
            let n = 8 - (code - 0x2588) as i32;
            canvas.fill(0, 0, ((wi * n + 4) / 8).max(1), hi, 255);
        }
        0x2590 => canvas.fill(wi / 2, 0, wi, hi, 255),
        code @ 0x2591..=0x2593 => canvas.fill(0, 0, wi, hi, (64 * (code - 0x2590)) as u8),
        0x2594 => canvas.fill(0, 0, wi, (hi / 8).max(1), 255),
        0x2595 => canvas.fill(wi - (wi / 8).max(1), 0, wi, hi, 255),
        code @ 0x2596..=0x259f => {
            // Bits: upper left, upper right, lower left, lower right.
            const QUADRANTS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];
            let bits = QUADRANTS[(code - 0x2596) as usize];
            let (mx, my) = (wi / 2, hi / 2);
            for (bit, r) in [
                (1, (0, 0, mx, my)),
                (2, (mx, 0, wi, my)),
                (4, (0, my, mx, hi)),
                (8, (mx, my, wi, hi)),
            ] {
                if bits & bit != 0 {
                    canvas.fill(r.0, r.1, r.2, r.3, 255);
                }
            }
        }
        // Powerline separators: solid triangles pointing right and left.
        0xe0b0 => canvas.plot(|x, y| wf * (1.0 - (2.0 * y / hf - 1.0).abs()) - x + 0.5),
        0xe0b2 => canvas.plot(|x, y| wf * (1.0 - (2.0 * y / hf - 1.0).abs()) - (wf - x) + 0.5),
        // Round and slanted separators, solid and as lines.
        code @ 0xe0b4..=0xe0bf => {
            let t = light(wi) as f32;
            let round =
                |x: f32, y: f32| wf * (1.0 - (2.0 * y / hf - 1.0).powi(2)).max(0.0).sqrt() - x;
            // Distance below the diagonal from the top left or top right.
            let length = wf.hypot(hf);
            let falling = |x: f32, y: f32| (y * wf - x * hf) / length;
            let rising = |x: f32, y: f32| (y * wf - (wf - x) * hf) / length;
            let line = |distance: f32| t / 2.0 + 0.5 - distance.abs();
            canvas.plot(|x, y| match code {
                0xe0b4 => round(x, y) + 0.5,
                0xe0b5 => line(round(x, y) - t / 2.0),
                0xe0b6 => round(wf - x, y) + 0.5,
                0xe0b7 => line(round(wf - x, y) - t / 2.0),
                0xe0b8 => falling(x, y) + 0.5,
                0xe0ba => rising(x, y) + 0.5,
                0xe0bc => 0.5 - rising(x, y),
                0xe0be => 0.5 - falling(x, y),
                0xe0b9 | 0xe0bf => line(falling(x, y)),
                _ => line(rising(x, y)),
            });
        }
        // Braille: programs draw graphs with it, so the dots must be evenly
        // spaced across cells. Bits go down the left column, then the right
        // one, with the lowest row last.
        code @ 0x2800..=0x28ff => {
            const DOTS: [(f32, f32); 8] = [
                (0.25, 0.125),
                (0.25, 0.375),
                (0.25, 0.625),
                (0.75, 0.125),
                (0.75, 0.375),
                (0.75, 0.625),
                (0.25, 0.875),
                (0.75, 0.875),
            ];
            let radius = (wf / 2.0).min(hf / 4.0) * 0.32;
            for (bit, (cx, cy)) in DOTS.iter().enumerate() {
                if code >> bit & 1 == 1 {
                    canvas.plot(|x, y| radius + 0.5 - (x - cx * wf).hypot(y - cy * hf));
                }
            }
        }
        // Sextants: two by three blocks. The patterns that have characters of
        // their own already are left out of the range.
        code @ 0x1fb00..=0x1fb3b => {
            let n = code - 0x1fb00 + 1;
            let bits = n + u32::from(n >= 21) + u32::from(n >= 41);
            for bit in (0..6).filter(|b| bits >> b & 1 == 1) {
                let (col, row) = (bit % 2, bit / 2);
                let (x, y) = ([0, wi / 2, wi], [0, hi / 3, hi * 2 / 3, hi]);
                canvas.fill(x[col], y[row], x[col + 1], y[row + 1], 255);
            }
        }
        _ => return None,
    }
    Some(canvas.data)
}

fn light(w: i32) -> i32 {
    ((w + 4) / 8).max(1)
}

fn arc(canvas: &mut Canvas, kind: u32) {
    let t = light(canvas.w) as f32;
    let (w, h) = (canvas.w as f32, canvas.h as f32);
    // Match the pixel centre of the straight lines they connect to.
    let cx = ((canvas.w - light(canvas.w)) / 2) as f32 + t / 2.0;
    let cy = ((canvas.h - light(canvas.w)) / 2) as f32 + t / 2.0;
    // Down-right, down-left, up-left, up-right.
    let (right, down) = [(true, true), (false, true), (false, false), (true, false)][kind as usize];
    let r = (w / 2.0).min(h / 2.0);
    canvas.plot(|x, y| {
        let dx = if right { x - cx } else { cx - x };
        let dy = if down { y - cy } else { cy - y };
        let distance = if dx < r && dy < r {
            if dx < -t || dy < -t { f32::MAX } else { ((dx - r).hypot(dy - r) - r).abs() }
        } else if dx >= r {
            dy.abs()
        } else {
            dx.abs()
        };
        t / 2.0 + 0.5 - distance
    });
}

fn lines(canvas: &mut Canvas, [left, right, up, down]: [u8; 4]) {
    let (w, h) = (canvas.w, canvas.h);
    arm(canvas, w, h, false, false, [right, left, up, down]);
    arm(canvas, w, h, false, true, [left, right, up, down]);
    arm(canvas, h, w, true, false, [down, up, left, right]);
    arm(canvas, h, w, true, true, [up, down, left, right]);
}

/// Draws one arm from the centre to an edge. `main` is the cell size along the
/// arm and `cross` the size across it. Weights are this arm, the opposite one,
/// and the side arms towards lower and higher cross coordinates.
fn arm(
    canvas: &mut Canvas,
    main: i32,
    cross: i32,
    vertical: bool,
    flipped: bool,
    [own, opposite, low, high]: [u8; 4],
) {
    if own == 0 {
        return;
    }
    let thin = light(canvas.w);
    let gap = thin + 1;
    let thickness = |weight: u8| if weight == 2 { thin * 2 } else { thin };
    let mut line = |cross_at: i32, t: i32, start: i32| {
        let (from, to) = if flipped { (0, main - start) } else { (start, main) };
        if vertical {
            canvas.fill(cross_at, from, cross_at + t, to, 255);
        } else {
            canvas.fill(from, cross_at, to, cross_at + t, 255);
        }
    };
    let double_side = low == 3 || high == 3;
    // Start of a line whose centre sits `offset` beyond the cell centre, seen
    // from this arm's direction. `t` is the thickness of the line it meets.
    let start = |offset: i32, t: i32| {
        let near = (main - t) / 2;
        let near = if flipped { main - near - t } else { near };
        near + offset
    };
    if own == 3 {
        let spread = if double_side { gap } else { 0 };
        let middle = (cross - thin) / 2;
        for (side, at) in [(low, middle - gap), (high, middle + gap)] {
            line(at, thin, start(if side != 0 { spread } else { -spread }, thin));
        }
        return;
    }
    let t = thickness(own);
    let offset = match (double_side, opposite != 0, low != 0 && high != 0) {
        (false, ..) | (true, true, _) => 0,
        (true, false, true) => gap,
        (true, false, false) => -gap,
    };
    let meets = thickness(low.max(high).min(2));
    line((cross - t) / 2, t, start(offset, meets));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(mask: &[u8], x: usize, y: usize) -> bool {
        mask[y * 9 + x] > 127
    }

    #[test]
    fn lines_reach_the_edges_they_should() {
        // For every line character, each edge midpoint is inked exactly when
        // the arm exists.
        for code in 0x2500..0x2580u32 {
            let i = (code - 0x2500) as usize;
            let arms = &ARMS[i / 16].as_bytes()[i % 16 * 5..i % 16 * 5 + 4];
            if arms[0] == b'.' {
                continue;
            }
            let c = char::from_u32(code).unwrap();
            let m = draw(c, 9, 19).unwrap();
            let ink = [
                (0..19).any(|y| at(&m, 0, y)),
                (0..19).any(|y| at(&m, 8, y)),
                (0..9).any(|x| at(&m, x, 0)),
                (0..9).any(|x| at(&m, x, 18)),
            ];
            assert_eq!(ink, [0, 1, 2, 3].map(|k| arms[k] != b'0'), "{c} U+{code:04X}");
        }
    }

    #[test]
    fn blocks_fill() {
        let full = draw('█', 9, 19).unwrap();
        assert!(full.iter().all(|a| *a == 255));
        // Upper and lower halves cover the cell without a gap.
        let (a, b) = (draw('▀', 9, 19).unwrap(), draw('▄', 9, 19).unwrap());
        assert!(a.iter().zip(&b).all(|(a, b)| *a == 255 || *b == 255));
        assert!(draw('a', 9, 19).is_none());
        // The left and the right slanted separators fill the cell together.
        let halves = [(0xe0b8, 0xe0be), (0xe0ba, 0xe0bc)].map(|(a, b)| {
            let half = |code| draw(char::from_u32(code).unwrap(), 9, 19).unwrap();
            half(a).iter().zip(&half(b)).map(|(a, b)| u32::from(*a) + u32::from(*b)).min().unwrap()
        });
        assert!(halves.iter().all(|least| *least > 250), "{halves:?}");
        for code in (0xe0b4..=0xe0bf).chain(0x1fb00..=0x1fb3b).chain(0x2801..=0x28ff) {
            let mask = draw(char::from_u32(code).unwrap(), 9, 19).unwrap();
            assert!(mask.iter().any(|a| *a > 200), "U+{code:04X}");
        }
        // First and last sextant: upper left block, and all but the upper left.
        let (first, last) = (draw('\u{1fb00}', 8, 18).unwrap(), draw('\u{1fb3b}', 8, 18).unwrap());
        assert!(first.iter().zip(&last).all(|(a, b)| a + b == 255));
        assert!(first[0] == 255 && first[4] == 0);
        for c in '╭'..='╰' {
            assert!(draw(c, 9, 19).unwrap().contains(&255));
        }
    }
}
