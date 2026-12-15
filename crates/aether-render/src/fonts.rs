use crate::boxdraw;
use crate::search::{self, Answer};
use foldhash::fast::RandomState;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use swash::scale::image::{Content, Image};
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::shape::ShapeContext;
use swash::zeno::{Angle, Format, Transform};
use swash::{CacheKey, FontRef};

#[derive(Debug, thiserror::Error)]
pub enum FontError {
    #[error("no usable monospace font was found")]
    NotFound,
}

/// Cell geometry in whole pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellMetrics {
    pub width: u32,
    pub height: u32,
    /// Distance from the top of the cell to the baseline.
    pub baseline: i32,
    pub underline: i32,
    pub strike: i32,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GlyphText {
    Char(char),
    Cluster(Arc<str>),
    /// A glyph picked by shaping, shifted right by some pixels. Used for
    /// ligatures, where it may reach over neighbouring cells.
    Shaped {
        glyph: u16,
        shift: i16,
    },
}

/// What a cell shows inside a shaped run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunCell {
    /// Covered by a neighbour's glyph.
    Empty,
    Glyph {
        glyph: u16,
        shift: i16,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub text: GlyphText,
    pub bold: bool,
    pub italic: bool,
    pub wide: bool,
}

/// A rasterised glyph, positioned relative to the top left of its cell.
#[derive(Clone, Debug)]
pub struct Bitmap {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// RGBA with straight alpha if set, otherwise one coverage byte per pixel.
    pub color: bool,
    pub data: Vec<u8>,
}

/// Font file contents: part of the program, or mapped from disk.
#[derive(Clone)]
enum FontData {
    Bundled(&'static [u8]),
    Mapped(Arc<memmap2::Mmap>),
}

impl std::ops::Deref for FontData {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Bundled(data) => data,
            Self::Mapped(map) => map,
        }
    }
}

/// One entry per character, or `None` if the font draws the text as it is.
pub type ShapedRun = Option<Arc<[RunCell]>>;

struct Face {
    data: FontData,
    offset: u32,
    key: CacheKey,
    /// Styles the font file lacks and that must be imitated.
    embolden: bool,
    slant: bool,
}

impl Face {
    fn font(&self) -> FontRef<'_> {
        FontRef { data: &self.data, offset: self.offset, key: self.key }
    }

    fn has(&self, c: char) -> bool {
        self.font().charmap().map(c) != 0
    }
}

const STYLES: usize = 4;
const MAX_FALLBACK_FACES: usize = 24;
const MAX_RUNS: usize = 4096;

/// The default font. It looks the same everywhere and has ligatures.
const BUNDLED_NAME: &str = "JetBrains Mono";
const BUNDLED: [&[u8]; STYLES] = [
    include_bytes!("../fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../fonts/JetBrainsMono-BoldItalic.ttf"),
];

/// Finds fonts and rasterises glyphs. Fallback fonts load on first use.
pub struct Fonts {
    /// Regular, bold, italic, bold italic, then fallbacks.
    faces: Vec<Face>,
    fallback: HashMap<char, Option<usize>, RandomState>,
    probed: usize,
    /// Some characters are being searched for: the number of finished searches
    /// when this was last looked at.
    waiting: Option<u64>,
    revision: u64,
    scale: ScaleContext,
    shape: ShapeContext,
    ppem: f32,
    metrics: CellMetrics,
    ligatures: bool,
    /// Shaped runs by text and style; `None` if shaping changes nothing.
    runs: [HashMap<Box<str>, ShapedRun, RandomState>; STYLES],
}

/// Maps a font file. The system's own are mapped where they are. Others could
/// be overwritten while in use, so those are copied first, which takes neither
/// time nor space where the file system can share the data.
fn map_file(path: &Path) -> Option<Arc<memmap2::Mmap>> {
    let trusted = ["/System", "/usr", "/nix"].iter().any(|dir| path.starts_with(dir));
    #[cfg(unix)]
    if !trusted {
        let dir = tempfile::tempdir().ok()?;
        let copy = dir.path().join("font");
        std::fs::copy(path, &copy).ok()?;
        // The file loses its name with the directory, and lives on in memory.
        return map(&std::fs::File::open(copy).ok()?);
    }
    // Windows does not let anyone change a file that is mapped.
    let _ = trusted;
    map(&std::fs::File::open(path).ok()?)
}

fn map(file: &std::fs::File) -> Option<Arc<memmap2::Mmap>> {
    // SAFETY: the mapping is read-only, and undefined only if the file shrinks
    // meanwhile. `map_file` passes private copies that nobody else can open,
    // and system fonts, which updates replace instead of writing into them.
    #[allow(unsafe_code)]
    let map = unsafe { memmap2::Mmap::map(file) }.ok()?;
    Some(Arc::new(map))
}

fn face(data: FontData, index: usize) -> Option<Face> {
    let font = FontRef::from_index(&data, index)?;
    let (offset, key) = (font.offset, font.key);
    Some(Face { data, offset, key, embolden: false, slant: false })
}

fn load(path: &Path, index: usize) -> Option<Face> {
    face(FontData::Mapped(map_file(path)?), index)
}

/// Families that can be found without scanning every installed font, as
/// regular, bold, italic and bold italic files.
const KNOWN: &[(&str, [(&str, usize); STYLES])] = &[
    (
        "Menlo",
        [
            ("/System/Library/Fonts/Menlo.ttc", 0),
            ("/System/Library/Fonts/Menlo.ttc", 1),
            ("/System/Library/Fonts/Menlo.ttc", 2),
            ("/System/Library/Fonts/Menlo.ttc", 3),
        ],
    ),
    (
        "Consolas",
        [
            (r"C:\Windows\Fonts\consola.ttf", 0),
            (r"C:\Windows\Fonts\consolab.ttf", 0),
            (r"C:\Windows\Fonts\consolai.ttf", 0),
            (r"C:\Windows\Fonts\consolaz.ttf", 0),
        ],
    ),
    (
        "DejaVu Sans Mono",
        [
            ("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 0),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf", 0),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Oblique.ttf", 0),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-BoldOblique.ttf", 0),
        ],
    ),
];

fn known_family(name: &str) -> Option<[Option<Face>; STYLES]> {
    let (_, files) = KNOWN.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))?;
    let faces = files.map(|(path, index)| load(Path::new(path), index));
    faces[0].is_some().then_some(faces)
}

/// Likely fallbacks to try before scanning every installed font. The flag
/// marks fonts preferred for wide characters (emoji).
fn fallback_candidates() -> &'static [(&'static str, bool)] {
    if cfg!(target_os = "macos") {
        &[
            ("/System/Library/Fonts/Apple Color Emoji.ttc", true),
            ("/System/Library/Fonts/Hiragino Sans GB.ttc", false),
            ("/System/Library/Fonts/AppleSDGothicNeo.ttc", false),
            ("/System/Library/Fonts/Apple Symbols.ttf", false),
            ("/System/Library/Fonts/Supplemental/Arial Unicode.ttf", false),
        ]
    } else if cfg!(windows) {
        &[
            (r"C:\Windows\Fonts\seguiemj.ttf", true),
            (r"C:\Windows\Fonts\seguisym.ttf", false),
            (r"C:\Windows\Fonts\msyh.ttc", false),
            (r"C:\Windows\Fonts\malgun.ttf", false),
        ]
    } else {
        &[
            ("/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf", true),
            ("/usr/share/fonts/noto/NotoColorEmoji.ttf", true),
            ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", false),
            ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", false),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", false),
        ]
    }
}

/// File and face index of each style of a family.
type Files = [Option<(PathBuf, usize)>; STYLES];

/// Looks a family up by name among all installed fonts. The answer is kept:
/// every new window asks for the same one, and reading the list takes a while.
fn named_family(name: &str) -> Option<[Option<Face>; STYLES]> {
    static KNOWN: Mutex<Vec<(String, Option<Files>)>> = Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let files = match known.iter().find(|(n, _)| n == name) {
        Some((_, files)) => files.clone(),
        None => {
            let files = family_files(&search::installed(), name);
            known.push((name.to_owned(), files.clone()));
            files
        }
    }?;
    let faces = files.map(|f| f.and_then(|(path, index)| load(&path, index)));
    faces[0].is_some().then_some(faces)
}

fn family_files(db: &fontdb::Database, name: &str) -> Option<Files> {
    let family = [fontdb::Family::Name(name)];
    let place = |id| {
        let info = db.face(id)?;
        Some((search::file(info)?.clone(), info.index as usize))
    };
    let find = |bold: bool, italic: bool| {
        let query = fontdb::Query {
            families: &family,
            weight: if bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL },
            style: if italic { fontdb::Style::Italic } else { fontdb::Style::Normal },
            ..fontdb::Query::default()
        };
        let id = db.query(&query)?;
        let info = db.face(id)?;
        let is_bold = info.weight >= fontdb::Weight::SEMIBOLD;
        let is_italic = info.style != fontdb::Style::Normal;
        ((is_bold, is_italic) == (bold, italic)).then(|| place(id)).flatten()
    };
    let regular = find(false, false)
        .or_else(|| place(db.query(&fontdb::Query { families: &family, ..Default::default() })?))?;
    Some([Some(regular), find(true, false), find(false, true), find(true, true)])
}

/// Changes whenever bitmaps made before are no longer right.
fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Fonts {
    /// `family` may be empty for the default font. If the named family is not
    /// installed the default is used and the second value is `false`.
    pub fn new(family: &str, ppem: f32, line_height: f32) -> Result<(Self, bool), FontError> {
        let wanted = if family.is_empty() { BUNDLED_NAME } else { family };
        let mut set = None;
        if !wanted.eq_ignore_ascii_case(BUNDLED_NAME) {
            set = known_family(wanted).or_else(|| named_family(wanted));
        }
        let found = set.is_some() || wanted.eq_ignore_ascii_case(BUNDLED_NAME);
        let [regular, bold, italic, both] =
            set.unwrap_or_else(|| BUNDLED.map(|data| face(FontData::Bundled(data), 0)));
        let regular = regular.ok_or(FontError::NotFound)?;
        let imitate = |embolden, slant| Face {
            data: regular.data.clone(),
            offset: regular.offset,
            key: regular.key,
            embolden,
            slant,
        };
        let styled = [
            bold.unwrap_or_else(|| imitate(true, false)),
            italic.unwrap_or_else(|| imitate(false, true)),
            both.unwrap_or_else(|| imitate(true, true)),
        ];
        let mut faces = vec![regular];
        faces.extend(styled);
        let metrics = measure(&faces[0], ppem, line_height);
        let mut fonts = Self {
            faces,
            fallback: HashMap::default(),
            probed: 0,
            waiting: None,
            revision: next_revision(),
            scale: ScaleContext::with_max_entries(4),
            shape: ShapeContext::with_max_entries(4),
            ppem,
            metrics,
            ligatures: false,
            runs: Default::default(),
        };
        fonts.set_ligatures(true);
        Ok((fonts, found))
    }

    pub fn metrics(&self) -> CellMetrics {
        self.metrics
    }

    /// A number that changes whenever cached bitmaps are out of date: other
    /// fonts, another size, or a font was found for a missing character.
    pub fn revision(&mut self) -> u64 {
        if let Some(before) = self.waiting
            && before != search::finished()
        {
            self.waiting = None;
            self.revision = next_revision();
        }
        self.revision
    }

    /// Changes the size. Cached bitmaps from before no longer fit the cells.
    pub fn resize(&mut self, ppem: f32, line_height: f32) {
        let metrics = measure(&self.faces[0], ppem, line_height);
        if (ppem, metrics) != (self.ppem, self.metrics) {
            self.revision = next_revision();
        }
        self.ppem = ppem;
        self.metrics = metrics;
        self.runs.iter_mut().for_each(HashMap::clear);
    }

    /// Turns ligatures on if the font has any.
    pub fn set_ligatures(&mut self, on: bool) {
        self.runs.iter_mut().for_each(HashMap::clear);
        self.revision = next_revision();
        self.ligatures = on;
        let probes = ["->", "=>", "==", "!=", "<=", "::", "&&", "//", "|>", "..."];
        self.ligatures = on && probes.iter().any(|p| self.shape_run(p, false, false).is_some());
    }

    pub fn has_ligatures(&self) -> bool {
        self.ligatures
    }

    /// Shapes a run of ASCII characters that share a style. Returns one entry
    /// per character, or `None` if the font draws them as they are.
    pub fn shape_run(&mut self, text: &str, bold: bool, italic: bool) -> ShapedRun {
        if !self.ligatures || !text.is_ascii() {
            return None;
        }
        let style = usize::from(bold) + 2 * usize::from(italic);
        if let Some(known) = self.runs[style].get(text) {
            return known.clone();
        }
        let font = self.faces[style].font();
        let advance =
            font.glyph_metrics(&[]).scale(self.ppem).advance_width(font.charmap().map('0'));
        let mut cells = vec![RunCell::Empty; text.len()];
        let mut pen = 0.0;
        let mut shaper = self
            .shape
            .builder(font)
            .size(self.ppem)
            .features([("calt", 1u16), ("liga", 1), ("clig", 1)])
            .build();
        shaper.add_str(text);
        shaper.shape_with(|cluster| {
            let first = cluster.source.start as usize;
            for (i, g) in cluster.glyphs.iter().enumerate() {
                let at = (first + i).min(text.len() - 1);
                let shift = (pen + g.x - at as f32 * advance).round() as i16;
                cells[at] = RunCell::Glyph { glyph: g.id, shift };
                pen += g.advance;
            }
        });
        let plain = text
            .chars()
            .zip(&cells)
            .all(|(c, cell)| *cell == RunCell::Glyph { glyph: font.charmap().map(c), shift: 0 });
        let shaped = (!plain).then(|| Arc::from(cells));
        let runs = &mut self.runs[style];
        if runs.len() >= MAX_RUNS {
            runs.clear();
        }
        runs.insert(text.into(), shaped.clone());
        shaped
    }

    fn face_for(&mut self, c: char, style: usize, emoji: bool) -> Option<usize> {
        if !emoji && self.faces[style].has(c) {
            return Some(style);
        }
        if let Some(known) = self.fallback.get(&c) {
            return *known;
        }
        let waiting = self.waiting.take();
        let found = self.find_fallback(c, emoji);
        // Not an answer to keep if the search for this one is still going on.
        if self.waiting.is_none() && self.fallback.len() < 16_384 {
            self.fallback.insert(c, found);
        }
        self.waiting = waiting.or(self.waiting);
        found
    }

    fn find_fallback(&mut self, c: char, emoji: bool) -> Option<usize> {
        // Load the well-known candidates once, in order.
        let candidates = fallback_candidates();
        while self.probed < candidates.len() {
            let (path, _) = candidates[self.probed];
            self.probed += 1;
            self.faces.extend(load(Path::new(path), 0));
        }
        let mut loaded = STYLES..self.faces.len();
        let emoji_face = candidates.iter().any(|(p, e)| *e && Path::new(p).exists());
        let hit = if emoji || !emoji_face {
            loaded.find(|i| self.faces[*i].has(c))
        } else {
            // Text first: the colour font also covers digits and some symbols.
            loaded.clone().skip(1).chain(loaded.take(1)).find(|i| self.faces[*i].has(c))
        };
        if hit.is_some() {
            return hit;
        }
        if self.faces.len() >= STYLES + MAX_FALLBACK_FACES {
            return None;
        }
        match search::find(c) {
            Answer::Found(path, index) => {
                self.faces.push(load(&path, index)?);
                Some(self.faces.len() - 1)
            }
            Answer::Nowhere => None,
            Answer::Pending => {
                self.waiting.get_or_insert_with(search::finished);
                None
            }
        }
    }

    /// Rasterises a glyph. `None` means there is nothing to draw.
    pub fn rasterize(&mut self, key: &GlyphKey) -> Option<Bitmap> {
        let m = self.metrics;
        let span = if key.wide { m.width * 2 } else { m.width };
        let style = usize::from(key.bold) + 2 * usize::from(key.italic);
        let (first, emoji) = match &key.text {
            GlyphText::Shaped { .. } => (' ', false),
            GlyphText::Char(c) => {
                if let Some(data) = boxdraw::draw(*c, m.width, m.height) {
                    return Some(Bitmap {
                        x: 0,
                        y: 0,
                        width: m.width,
                        height: m.height,
                        color: false,
                        data,
                    });
                }
                (*c, false)
            }
            GlyphText::Cluster(text) => {
                let emoji = text.contains(['\u{fe0f}', '\u{200d}'])
                    || text.starts_with(|c| ('\u{1f000}'..'\u{20000}').contains(&c));
                (text.chars().next()?, emoji)
            }
        };
        let emoji = emoji || (key.wide && ('\u{1f000}'..'\u{20000}').contains(&first));
        let index = match &key.text {
            GlyphText::Shaped { .. } => style,
            _ => match self.face_for(first, style, emoji) {
                Some(index) => index,
                None => return Some(missing_glyph(span, &m)),
            },
        };
        let face = &self.faces[index];
        let font = face.font();
        // Glyph IDs with their horizontal and vertical offsets.
        let mut glyphs: Vec<(u16, f32, f32)> = Vec::new();
        let mut advance = 0.0;
        match &key.text {
            GlyphText::Shaped { glyph, shift } => glyphs.push((*glyph, f32::from(*shift), 0.0)),
            GlyphText::Char(c) => {
                let id = font.charmap().map(*c);
                advance = font.glyph_metrics(&[]).scale(self.ppem).advance_width(id);
                glyphs.push((id, 0.0, 0.0));
            }
            GlyphText::Cluster(text) => {
                let mut shaper = self.shape.builder(font).size(self.ppem).build();
                shaper.add_str(text);
                shaper.shape_with(|cluster| {
                    for g in cluster.glyphs {
                        glyphs.push((g.id, advance + g.x, g.y));
                        advance += g.advance;
                    }
                });
            }
        }
        let mut scaler = self.scale.builder(font).size(self.ppem).hint(false).build();
        let mut render = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ]);
        render.format(Format::Alpha);
        if face.embolden {
            render.embolden(self.ppem / 28.0);
        }
        if face.slant {
            render.transform(Some(Transform::skew(Angle::from_degrees(12.0), Angle::ZERO)));
        }
        let mut images: Vec<(Image, i32, i32)> = Vec::new();
        for (id, x, y) in glyphs.into_iter().take(16) {
            if let Some(image) = render.render(&mut scaler, id) {
                let left = x.round() as i32 + image.placement.left;
                let top = -(y.round() as i32) - image.placement.top;
                images.push((image, left, top));
            }
        }
        let mut bitmap = compose(images)?;
        let fallback = index >= STYLES;
        if fallback && (bitmap.width > span || bitmap.height > m.height) {
            bitmap = shrink(bitmap, span, m.height);
            bitmap.x = (span as i32 - bitmap.width as i32) / 2;
            bitmap.y = (m.height as i32 - bitmap.height as i32) / 2;
        } else {
            // Centre glyphs whose own advance differs from the cells they get.
            let slack = if fallback { (span as f32 - advance) / 2.0 } else { 0.0 };
            bitmap.x += slack.max(0.0).round() as i32;
            bitmap.y += m.baseline;
        }
        Some(bitmap)
    }
}

fn measure(face: &Face, ppem: f32, line_height: f32) -> CellMetrics {
    let font = face.font();
    let metrics = font.metrics(&[]).scale(ppem);
    let advance = font.glyph_metrics(&[]).scale(ppem).advance_width(font.charmap().map('0'));
    let natural = metrics.ascent + metrics.descent + metrics.leading;
    let height = (natural * line_height).round().max(2.0);
    let baseline = (metrics.ascent + metrics.leading / 2.0 + (height - natural) / 2.0).round();
    let line = (metrics.stroke_size.round()).max(1.0);
    // Below the baseline, but inside the cell even if the cell is tiny.
    let underline = (baseline - metrics.underline_offset)
        .round()
        .max(baseline + 1.0)
        .min(height - line)
        .max(0.0);
    CellMetrics {
        width: advance.round().max(1.0) as u32,
        height: height as u32,
        baseline: baseline as i32,
        underline: underline as i32,
        strike: (baseline - metrics.x_height / 2.0).round() as i32,
        line: line as u32,
    }
}

/// A hollow box for characters no installed font can show.
fn missing_glyph(span: u32, m: &CellMetrics) -> Bitmap {
    let (w, h) = (span.saturating_sub(2).max(1), (m.height * 2 / 3).max(1));
    let data = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if x == 0 || y == 0 || x == w - 1 || y == h - 1 { 140 } else { 0 }
        })
        .collect();
    Bitmap { x: 1, y: (m.height - h) as i32 / 2, width: w, height: h, color: false, data }
}

/// Merges the glyphs of a cluster into one bitmap.
fn compose(images: Vec<(Image, i32, i32)>) -> Option<Bitmap> {
    let images: Vec<_> = images
        .into_iter()
        .filter(|(i, ..)| i.placement.width > 0 && i.placement.height > 0)
        .collect();
    let color = images.iter().any(|(i, ..)| i.content == Content::Color);
    let left = images.iter().map(|(_, x, _)| *x).min()?;
    let top = images.iter().map(|(_, _, y)| *y).min()?;
    let right = images.iter().map(|(i, x, _)| x + i.placement.width as i32).max()?;
    let bottom = images.iter().map(|(i, _, y)| y + i.placement.height as i32).max()?;
    let (w, h) = ((right - left) as u32, (bottom - top) as u32);
    if w > 2048 || h > 2048 {
        return None;
    }
    let n = if color { 4 } else { 1 };
    let mut data = vec![0; (w * h) as usize * n];
    for (image, x, y) in &images {
        let (iw, ih) = (image.placement.width as usize, image.placement.height as usize);
        for row in 0..ih {
            for col in 0..iw {
                let at = ((*y - top) as usize + row) * w as usize + (*x - left) as usize + col;
                let src = row * iw + col;
                match (color, image.content == Content::Color) {
                    (false, _) => data[at] = data[at].max(image.data[src]),
                    (true, true) => {
                        let pixel = &image.data[src * 4..src * 4 + 4];
                        if pixel[3] >= data[at * 4 + 3] {
                            data[at * 4..at * 4 + 4].copy_from_slice(pixel);
                        }
                    }
                    (true, false) => {}
                }
            }
        }
    }
    Some(Bitmap { x: left, y: top, width: w, height: h, color, data })
}

/// Scales a bitmap down to fit, averaging the source pixels under each output
/// pixel. Colour is weighted by alpha so edges do not darken.
fn shrink(b: Bitmap, max_w: u32, max_h: u32) -> Bitmap {
    let ratio = (max_w as f32 / b.width as f32).min(max_h as f32 / b.height as f32).min(1.0);
    let w = ((b.width as f32 * ratio) as u32).max(1);
    let h = ((b.height as f32 * ratio) as u32).max(1);
    let n = if b.color { 4 } else { 1 };
    let mut data = Vec::with_capacity((w * h) as usize * n);
    for y in 0..h {
        let (y0, y1) = (y * b.height / h, ((y + 1) * b.height).div_ceil(h));
        for x in 0..w {
            let (x0, x1) = (x * b.width / w, ((x + 1) * b.width).div_ceil(w));
            let count = (y1 - y0) * (x1 - x0);
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let at = (sy * b.width + sx) as usize * n;
                    if b.color {
                        let a = u32::from(b.data[at + 3]);
                        for (s, v) in sum.iter_mut().zip(&b.data[at..at + 3]) {
                            *s += u32::from(*v) * a;
                        }
                        sum[3] += a;
                    } else {
                        sum[0] += u32::from(b.data[at]);
                    }
                }
            }
            if b.color {
                let a = sum[3].max(1);
                data.extend([sum[0] / a, sum[1] / a, sum[2] / a, sum[3] / count].map(|v| v as u8));
            } else {
                data.push((sum[0] / count) as u8);
            }
        }
    }
    Bitmap { width: w, height: h, data, ..b }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str, wide: bool) -> GlyphKey {
        let mut chars = text.chars();
        let text = match (chars.next(), chars.next()) {
            (Some(c), None) => GlyphText::Char(c),
            _ => GlyphText::Cluster(text.into()),
        };
        GlyphKey { text, bold: false, italic: false, wide }
    }

    #[test]
    fn every_size_has_usable_metrics() {
        for family in ["", "Menlo"] {
            let (mut fonts, _) = Fonts::new(family, 12.0, 1.0).unwrap();
            for size in 1..80 {
                for line_height in [0.5, 0.8, 1.0, 1.7, 3.0] {
                    fonts.resize(size as f32, line_height);
                    let m = fonts.metrics();
                    assert!(m.width > 0 && m.height > 1, "{size} {m:?}");
                    assert!(m.underline >= 0 && m.underline < m.height as i32, "{size} {m:?}");
                }
            }
        }
    }

    #[test]
    fn rasterises_text_and_fallbacks() {
        let Ok((mut fonts, true)) = Fonts::new("", 26.0, 1.15) else {
            return; // No fonts on this machine.
        };
        let m = fonts.metrics();
        assert!(m.width > 8 && m.height > m.width && m.baseline > 0);
        let a = fonts.rasterize(&key("A", false)).unwrap();
        assert!(!a.color && a.data.iter().any(|v| *v > 200));
        assert!(a.x >= -1 && a.x + a.width as i32 <= m.width as i32 + 1);
        assert!(a.y >= 0 && a.y + a.height as i32 <= m.height as i32);
        assert!(fonts.rasterize(&key(" ", false)).is_none());
        for (text, wide) in
            [("界", true), ("👩‍💻", true), ("🇩🇪", true), ("e\u{301}", false), ("\u{10fffd}", false)]
        {
            let b = fonts.rasterize(&key(text, wide)).unwrap();
            let span = m.width * if wide { 2 } else { 1 };
            assert!(b.width <= span + 2 && b.height <= m.height, "{text} {}x{}", b.width, b.height);
            assert_eq!(b.data.len(), (b.width * b.height) as usize * if b.color { 4 } else { 1 });
        }
        #[cfg(target_os = "macos")]
        assert!(fonts.rasterize(&key("👩‍💻", true)).unwrap().color);
    }

    #[test]
    fn ligatures_replace_glyphs_but_keep_the_grid() {
        let (mut fonts, found) = Fonts::new("", 26.0, 1.0).unwrap();
        assert!(found && fonts.has_ligatures());
        for text in ["->", "=>", "!=", "===", "<=", "::", "&&"] {
            let cells = fonts.shape_run(text, false, false).unwrap();
            assert_eq!(cells.len(), text.len(), "{text}");
            assert!(cells.iter().any(|c| matches!(c, RunCell::Glyph { .. })));
        }
        // Characters that do not combine stay as they are.
        assert_eq!(fonts.shape_run("+;", false, false), None);
        // The arrow is one drawing across both cells.
        let arrow = fonts.shape_run("->", false, false).unwrap();
        let widest = arrow
            .iter()
            .filter_map(|c| match c {
                RunCell::Glyph { glyph, shift } => Some(GlyphKey {
                    text: GlyphText::Shaped { glyph: *glyph, shift: *shift },
                    bold: false,
                    italic: false,
                    wide: false,
                }),
                RunCell::Empty => None,
            })
            .filter_map(|k| fonts.rasterize(&k))
            .map(|b| b.width)
            .max()
            .unwrap();
        assert!(widest > fonts.metrics().width, "{widest}");
        fonts.set_ligatures(false);
        assert_eq!(fonts.shape_run("->", false, false), None);
    }

    #[test]
    fn fonts_without_ligatures_skip_shaping() {
        if let Ok((fonts, true)) = Fonts::new("Menlo", 13.0, 1.0) {
            assert!(!fonts.has_ligatures());
        }
    }

    /// Rare characters show a box first and get their font later, without
    /// keeping the caller waiting.
    #[test]
    fn rare_characters_are_searched_in_the_background() {
        let (mut fonts, _) = Fonts::new("", 26.0, 1.0).unwrap();
        // Media control, Nerd Font icon, hieroglyph, unassigned.
        let rare = ["\u{23f5}", "\u{f121}", "\u{13080}", "\u{10fff0}"];
        fonts.rasterize(&key("\u{10fffe}", false));
        let before = fonts.revision();
        let began = std::time::Instant::now();
        let boxes: Vec<_> =
            rare.iter().map(|c| fonts.rasterize(&key(c, false)).unwrap().data).collect();
        assert!(began.elapsed().as_millis() < 100, "{:?}", began.elapsed());
        let mut revision = before;
        while revision == before || fonts.waiting.is_some() {
            assert!(began.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(10));
            revision = fonts.revision();
            rare.iter().for_each(|c| drop(fonts.rasterize(&key(c, false))));
        }
        let after: Vec<_> =
            rare.iter().map(|c| fonts.rasterize(&key(c, false)).unwrap().data).collect();
        assert_eq!(boxes[3], after[3]);
        #[cfg(target_os = "macos")]
        assert_ne!(boxes[2], after[2]);
    }

    /// Overwriting an installed font must not pull the data away from us.
    #[cfg(unix)]
    #[test]
    fn fonts_may_be_overwritten_while_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("font.ttf");
        std::fs::write(&path, BUNDLED[0]).unwrap();
        let face = load(&path, 0).unwrap();
        std::fs::write(&path, b"").unwrap();
        assert!(*face.data == *BUNDLED[0]);
    }

    #[test]
    fn unknown_family_falls_back() {
        if let Ok((_, found)) = Fonts::new("No Such Font 123", 13.0, 1.0) {
            assert!(!found);
        }
    }
}
