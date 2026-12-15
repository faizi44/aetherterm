use crate::terminal::State;
use aether_core::{ImageData, Limits};
use aether_grid::Position;
use aether_protocol::{Compression, GraphicsCommand, Medium, PixelFormat};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

/// Turns compressed image bytes into pixels. Supplied by the application,
/// which runs the decoder in a separate process.
pub type ImageDecoder = Box<dyn FnMut(&[u8], &Limits) -> Option<ImageData> + Send>;

#[derive(Debug)]
struct Image {
    data: Arc<ImageData>,
    /// Creation order, for eviction and as a renderer cache key.
    serial: u64,
}

#[derive(Debug)]
pub struct Placement {
    pub image: u32,
    pub id: u32,
    pub key: u64,
    pub data: Arc<ImageData>,
    pub pos: Position,
    pub cols: u32,
    pub rows: u32,
    pub z: i32,
}

#[derive(Default)]
pub struct Graphics {
    images: BTreeMap<u32, Image>,
    /// Placements on the primary and alternate screens.
    pub placements: [Vec<Placement>; 2],
    pending: Option<GraphicsCommand>,
    next_serial: u64,
    next_auto_id: u32,
}

impl Graphics {
    fn bytes(&self) -> usize {
        self.images.values().map(|i| i.data.rgba.len()).sum()
    }

    fn remove_image(&mut self, id: u32) {
        self.images.remove(&id);
        self.placements.iter_mut().for_each(|l| l.retain(|p| p.image != id));
    }

    /// Makes room for `incoming` bytes, dropping the oldest images first.
    fn evict(&mut self, incoming: usize, limits: &Limits) {
        while !self.images.is_empty()
            && (self.images.len() >= limits.max_images
                || self.bytes() + incoming > limits.max_image_bytes)
        {
            let oldest = self.images.iter().min_by_key(|(_, i)| i.serial).map(|(id, _)| *id);
            if let Some(id) = oldest {
                self.remove_image(id);
            }
        }
    }

    pub fn reset(&mut self) {
        *self = Self { next_serial: self.next_serial, ..Self::default() };
    }
}

const MAX_IMAGE_ROWS: u32 = 1000;

type Outcome = Result<(), &'static str>;

impl State {
    pub(crate) fn graphics_command(&mut self, data: &[u8]) {
        if !self.policy.images {
            return;
        }
        let Ok(mut cmd) = GraphicsCommand::parse(data) else {
            self.graphics.pending = None;
            return;
        };
        // Continuation chunks carry only `m` and data.
        if let Some(mut pending) = self.graphics.pending.take() {
            if pending.payload.len() + cmd.payload.len() > self.limits.max_image_bytes {
                return self.graphics_reply(&pending, Err("EFBIG:image too large"));
            }
            pending.payload.append(&mut cmd.payload);
            pending.more = cmd.more;
            cmd = pending;
        }
        if cmd.more && matches!(cmd.action, b't' | b'T' | b'q') {
            self.graphics.pending = Some(cmd);
            return;
        }
        let outcome = match cmd.action {
            b't' | b'T' | b'q' => self.transmit(&mut cmd),
            b'p' => self.place(&cmd),
            b'd' => {
                self.delete(&cmd);
                return;
            }
            _ => Err("EINVAL:unsupported action"),
        };
        self.graphics_reply(&cmd, outcome);
    }

    fn graphics_reply(&mut self, cmd: &GraphicsCommand, outcome: Outcome) {
        let silent = match outcome {
            Ok(()) => cmd.quiet >= 1,
            Err(_) => cmd.quiet >= 2,
        };
        if silent || (cmd.id == 0 && cmd.number == 0) {
            return;
        }
        // Only numbers and fixed text go back, never program-supplied strings.
        let mut text = format!("\x1b_Gi={}", cmd.id);
        if cmd.number != 0 {
            let _ = write!(text, ",I={}", cmd.number);
        }
        if cmd.placement != 0 {
            let _ = write!(text, ",p={}", cmd.placement);
        }
        let _ = write!(text, ";{}\x1b\\", outcome.err().unwrap_or("OK"));
        self.reply(text.as_bytes());
    }

    fn transmit(&mut self, cmd: &mut GraphicsCommand) -> Outcome {
        if cmd.medium != Medium::Direct {
            return Err("EPERM:only direct transmission is allowed");
        }
        let image = self.decode(cmd)?;
        if cmd.action == b'q' {
            return Ok(());
        }
        if cmd.id == 0 {
            // Unnumbered images live in the upper ID range, away from programs' own.
            self.graphics.next_auto_id = self.graphics.next_auto_id.wrapping_add(1);
            let id = 0x8000_0000 | self.graphics.next_auto_id;
            if cmd.number != 0 {
                cmd.id = id;
            }
            self.store(id, image);
            return if cmd.action == b'T' { self.place_image(id, cmd) } else { Ok(()) };
        }
        self.store(cmd.id, image);
        if cmd.action == b'T' { self.place(cmd) } else { Ok(()) }
    }

    fn store(&mut self, id: u32, image: ImageData) {
        self.graphics.remove_image(id);
        self.graphics.evict(image.rgba.len(), &self.limits);
        self.graphics.next_serial += 1;
        let serial = self.graphics.next_serial;
        self.graphics.images.insert(id, Image { data: Arc::new(image), serial });
    }

    fn decode(&mut self, cmd: &mut GraphicsCommand) -> Result<ImageData, &'static str> {
        let mut data = std::mem::take(&mut cmd.payload);
        if cmd.compression == Compression::Zlib {
            data = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
                &data,
                self.limits.max_image_bytes,
            )
            .map_err(|_| "EINVAL:bad compressed data")?;
        }
        let image = if cmd.format == PixelFormat::Png {
            (self.decoder)(&data, &self.limits).ok_or("EBADPNG:could not decode")?
        } else {
            let bpp = if cmd.format == PixelFormat::Rgb { 3 } else { 4 };
            let pixels = (cmd.width as usize)
                .checked_mul(cmd.height as usize)
                .filter(|n| *n > 0 && *n <= self.limits.max_image_pixels)
                .ok_or("EINVAL:bad image size")?;
            if data.len() != pixels * bpp {
                return Err("ENODATA:pixel data does not match image size");
            }
            let rgba = if bpp == 4 {
                data
            } else {
                data.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect()
            };
            ImageData { width: cmd.width, height: cmd.height, rgba }
        };
        let pixels = image.width as usize * image.height as usize;
        if pixels == 0
            || pixels > self.limits.max_image_pixels
            || image.rgba.len() != pixels * 4
            || image.rgba.len() > self.limits.max_image_bytes
        {
            return Err("EFBIG:image too large");
        }
        Ok(image)
    }

    fn place(&mut self, cmd: &GraphicsCommand) -> Outcome {
        self.place_image(cmd.id, cmd)
    }

    fn place_image(&mut self, id: u32, cmd: &GraphicsCommand) -> Outcome {
        let image = self.graphics.images.get(&id).ok_or("ENOENT:no such image")?;
        let (mut data, mut key) = (image.data.clone(), image.serial);
        if cmd.crop != [0; 4] {
            let source = source_rect(&data, cmd.crop).ok_or("EINVAL:bad source rectangle")?;
            // Crops are separate pixel buffers, so they count against the limit too.
            let held: usize =
                self.graphics.placements.iter().flatten().map(|p| p.data.rgba.len()).sum();
            // Checked before copying: the command is tiny, the pixels may not be.
            if held + source.2 as usize * source.3 as usize * 4 > self.limits.max_image_bytes {
                return Err("EFBIG:too much placed image data");
            }
            data = Arc::new(crop(&data, source));
            self.graphics.next_serial += 1;
            key = self.graphics.next_serial;
        }
        let (cell_w, cell_h) = (u32::from(self.cell_px.0.max(1)), u32::from(self.cell_px.1.max(1)));
        let grid_cols = self.grid().screen.cols() as u32;
        // Clamped before any arithmetic: both values come from the program.
        let wanted = (cmd.cols.min(grid_cols), cmd.rows.min(MAX_IMAGE_ROWS));
        let (cols, rows) = match wanted {
            (0, 0) => (data.width.div_ceil(cell_w), data.height.div_ceil(cell_h)),
            (c, 0) => {
                let h = u64::from(c) * u64::from(cell_w) * u64::from(data.height)
                    / u64::from(data.width);
                (c, (h as u32).div_ceil(cell_h))
            }
            (0, r) => {
                let w = u64::from(r) * u64::from(cell_h) * u64::from(data.width)
                    / u64::from(data.height);
                ((w as u32).div_ceil(cell_w), r)
            }
            both => both,
        };
        let (cols, rows) = (cols.clamp(1, grid_cols.max(1)), rows.clamp(1, MAX_IMAGE_ROWS));
        let pos = self.cursor_position();
        let screen = usize::from(self.alt_active);
        let list = &mut self.graphics.placements[screen];
        if cmd.placement != 0 {
            list.retain(|p| (p.image, p.id) != (id, cmd.placement));
        }
        if list.len() >= self.limits.max_placements {
            list.remove(0);
        }
        list.push(Placement { image: id, id: cmd.placement, key, data, pos, cols, rows, z: cmd.z });
        self.force_full = true;
        if !cmd.keep_cursor {
            for _ in 1..rows {
                self.linefeed();
            }
            let last = self.grid().screen.cols() - 1;
            self.cursor.col = (self.cursor.col + cols as usize).min(last);
            self.cursor.pending_wrap = false;
        }
        Ok(())
    }

    fn delete(&mut self, cmd: &GraphicsCommand) {
        self.force_full = true;
        let screen = usize::from(self.alt_active);
        let cursor = self.cursor_position();
        let list = &mut self.graphics.placements[screen];
        match cmd.delete.to_ascii_lowercase() {
            b'a' => list.clear(),
            b'i' => {
                list.retain(|p| p.image != cmd.id || (cmd.placement != 0 && p.id != cmd.placement))
            }
            b'c' => list
                .retain(|p| cursor.row < p.pos.row || cursor.row >= p.pos.row + u64::from(p.rows)),
            b'z' => list.retain(|p| p.z != cmd.z),
            _ => return,
        }
        // Upper case also frees image data that is no longer shown.
        if cmd.delete.is_ascii_uppercase() {
            let Graphics { images, placements, .. } = &mut self.graphics;
            images.retain(|id, _| placements.iter().flatten().any(|p| p.image == *id));
        }
    }

    /// Drops placements that touch screen rows `from..to`.
    pub(crate) fn clear_placements(&mut self, from: usize, to: usize) {
        let start = self.grid().screen_start();
        let (from, to) = (start + from as u64, start + to as u64);
        let list = &mut self.graphics.placements[usize::from(self.alt_active)];
        let before = list.len();
        list.retain(|p| p.pos.row >= to || p.pos.row + u64::from(p.rows) <= from);
        self.force_full |= list.len() != before;
    }
}

/// The part of an image to show as x, y, width and height, if there is one.
fn source_rect(image: &ImageData, [x, y, w, h]: [u32; 4]) -> Option<(u32, u32, u32, u32)> {
    let (left, below) = (image.width.checked_sub(x)?, image.height.checked_sub(y)?);
    let w = if w == 0 { left } else { w.min(left) };
    let h = if h == 0 { below } else { h.min(below) };
    (w > 0 && h > 0).then_some((x, y, w, h))
}

fn crop(image: &ImageData, (x, y, w, h): (u32, u32, u32, u32)) -> ImageData {
    let (stride, len) = (image.width as usize * 4, w as usize * 4);
    let mut rgba = Vec::with_capacity(len * h as usize);
    for row in y as usize..(y + h) as usize {
        let start = row * stride + x as usize * 4;
        rgba.extend_from_slice(&image.rgba[start..start + len]);
    }
    ImageData { width: w, height: h, rgba }
}
