//! All renderers must agree on the same scene.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use aether_core::Frame;
use aether_render::{BlockCursor, CpuRenderer, Fonts, GridView, Item, RectFill, Scene};

const TEXT: &str = "\x1b[1mBold\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munder\x1b[0m \x1b[4:3;58;5;9mcurly\x1b[0m \x1b[4:4mdots\x1b[0m \x1b[4:5mdash\x1b[0m \x1b[21mdouble\x1b[0m \x1b[9mstrike\x1b[0m \x1b[53mover\x1b[0m\r\n\
\x1b[31mred \x1b[32mgreen \x1b[38;2;255;128;0morange\x1b[0m \x1b[44;97m blue bg \x1b[0m \x1b[7minverse\x1b[0m \x1b[2mdim\x1b[0m\r\n\
┌──────┬──╮ ╔══╦══╗ ┏━┳━┓ ░▒▓█ ▁▂▃▄▅▆▇█ ▘▝▖▗▚▞\r\n\
│ box  │  │ ║  ║  ║ ┃ ┃ ┃ ╒═╕ ╓─╖ ╟╢ ╪╫\r\n\
├──────┼──┤ ╠══╬══╣ ┣━╋━┫ ╘═╛ ╙─╜ ╭╮╰╯\r\n\
└──────┴──╯ ╚══╩══╝ ┗━┻━┛ \u{e0b0} \u{e0b2} ▌▐▀▄\r\n\
CJK 漢字かな 한국어 emoji 🚀👩‍💻🇩🇪❤️ e\u{301} ñ → λ ✓ ⚡\r\n\
fn main() { println!(\"0O1lI|\"); } // != -> >= => === ~`\x1b_Ga=T,f=32,s=2,v=2,c=4,r=2,C=1,i=1;/wAA//8A/4AA/wD///8A/w==\x1b\\";

fn scene<'a>(frame: &'a mut Frame, m: aether_render::CellMetrics) -> Scene<'a> {
    let width = frame.cols as u32 * m.width + 20;
    let height = frame.rows as u32 * m.height + 20;
    Scene {
        width,
        height,
        background: frame.background,
        items: vec![
            Item::Rect(RectFill { x: 0.0, y: 0.0, w: 4.0, h: height as f32, color: 0xff80_ff00 }),
            Item::Grid(GridView {
                id: 1,
                x: 10,
                y: 10,
                cols: frame.cols,
                lines: &mut frame.lines,
                cursor: Some(BlockCursor {
                    col: 0,
                    row: 0,
                    wide: false,
                    color: 0xffff_ffff,
                    text: 0xff00_0000,
                }),
                images: &frame.images,
            }),
            Item::Rect(RectFill { x: 30.0, y: 5.0, w: 60.0, h: 10.0, color: 0x8000_00ff }),
        ],
    }
}

type Capture = Box<dyn FnMut(&mut Scene<'_>, &mut Fonts) -> Option<Vec<u8>>>;

/// Every GPU renderer that works on this machine.
fn gpus() -> Vec<(&'static str, Capture)> {
    let mut list: Vec<(&'static str, Capture)> = Vec::new();
    #[cfg(target_os = "macos")]
    if let Ok(mut gpu) = aether_render::MetalRenderer::new(None, 1, 1) {
        list.push(("metal", Box::new(move |s, f| gpu.capture(s, f))));
    }
    if let Ok(mut gpu) = aether_wgpu::WgpuRenderer::new(None, 1, 1) {
        list.push(("wgpu", Box::new(move |s, f| gpu.capture(s, f))));
    }
    list
}

fn save(name: &str, pixels: &[u8], w: u32, h: u32) {
    if let Some(dir) = std::env::var_os("AETHER_SAVE") {
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        image::save_buffer(path, pixels, w, h, image::ColorType::Rgba8).unwrap();
    }
}

#[test]
fn renderers_agree() {
    let Ok((mut fonts, _)) = Fonts::new("", 26.0, 1.15) else { return };
    let mut terminal = aether_tests::terminal(64, 10).unwrap();
    let m = fonts.metrics();
    terminal.resize(64, 10, (m.width as u16, m.height as u16)).unwrap();
    terminal.advance(TEXT.as_bytes());
    let mut frame = Frame::default();
    terminal.draw(&mut frame);

    let mut s = scene(&mut frame, m);
    let (w, h) = (s.width, s.height);
    let mut pixels = vec![0u32; (w * h) as usize];
    CpuRenderer::default().render(&mut s, &mut fonts, &mut pixels);
    let cpu: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
    save("cpu", &cpu, w, h);
    for (name, mut capture) in gpus() {
        frame.lines.iter_mut().for_each(|l| l.dirty = true);
        let out = capture(&mut scene(&mut frame, m), &mut fonts).unwrap();
        save(name, &out, w, h);
        let different = cpu.iter().zip(&out).filter(|(a, b)| a.abs_diff(**b) > 24).count();
        let share = different as f64 / cpu.len() as f64;
        assert!(share < 0.01, "{name}: {:.2}% of channels differ", share * 100.0);

        // Clean lines are not uploaded again, yet the picture stays the same.
        let again = capture(&mut scene(&mut frame, m), &mut fonts).unwrap();
        assert!(out == again, "{name}");

        // Many rectangles take a different path than a few.
        let mut s = scene(&mut frame, m);
        for i in 0..400 {
            let (x, y) = ((i % 20) as f32 * 8.0, (i / 20) as f32 * 8.0);
            s.items.push(Item::Rect(RectFill { x, y, w: 4.0, h: 4.0, color: 0xff00_00ff }));
        }
        let many = capture(&mut s, &mut fonts).unwrap();
        let last = ((19 * 8 + 1) * w as usize + 19 * 8 + 1) * 4;
        assert_eq!(many[last..last + 4], [255, 0, 0, 255], "{name}");
    }
}

#[test]
fn atlas_overflow_recovers() {
    let Ok((mut fonts, _)) = Fonts::new("", 40.0, 1.15) else { return };
    let m = fonts.metrics();
    for (name, mut capture) in gpus() {
        let mut terminal = aether_tests::terminal(100, 30).unwrap();
        // More distinct glyphs than the first atlas holds.
        let text: String = (0x4e00..0x4e00 + 1400).filter_map(char::from_u32).collect();
        terminal.advance(text.as_bytes());
        let mut frame = Frame::default();
        terminal.draw(&mut frame);
        let first = capture(&mut scene(&mut frame, m), &mut fonts).unwrap();
        let second = capture(&mut scene(&mut frame, m), &mut fonts).unwrap();
        assert!(first == second, "{name}");
        // Later, smaller screens still draw correctly.
        terminal.advance(b"\x1b[2J\x1b[Hhello");
        terminal.draw(&mut frame);
        let out = capture(&mut scene(&mut frame, m), &mut fonts).unwrap();
        assert!(out.as_chunks::<4>().0.iter().any(|p| p[0] > 180 && p[1] > 180), "{name}");
    }
}
