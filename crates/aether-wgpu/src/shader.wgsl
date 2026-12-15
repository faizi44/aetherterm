struct Grid {
    viewport: vec2f,
    origin: vec2f,
    cell: vec2f,
    cols: u32,
    cursor_col: u32,
    cursor_row: u32,
    cursor_wide: u32,
    cursor_color: u32,
    cursor_text: u32,
    underline: f32,
    strike: f32,
    line: f32,
    pad: f32,
}

@group(0) @binding(0) var<uniform> grid: Grid;
@group(1) @binding(0) var mask_atlas: texture_2d<f32>;
@group(1) @binding(1) var color_atlas: texture_2d<f32>;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

const UNDERLINE = 1u << 2u;
const DOUBLE = 1u << 3u;
const CURLY = 1u << 4u;
const DOTTED = 1u << 5u;
const DASHED = 1u << 6u;
const STRIKE = 1u << 7u;
const OVERLINE = 1u << 8u;
const COLOR_GLYPH = 1u << 31u;

struct Cell {
    // bg, fg, underline colour, flags
    @location(0) style: vec4u,
    // atlas x, y, width, height
    @location(1) glyph: vec4u,
    @location(2) offset: vec2i,
}

struct CellOut {
    @builtin(position) position: vec4f,
    @location(0) local: vec2f,
    @location(1) @interpolate(flat) style: vec4u,
    @location(2) @interpolate(flat) phase: f32,
}

fn corner(i: u32) -> vec2f {
    return vec2f(f32(i & 1u), f32(i >> 1u));
}

fn to_clip(pixel: vec2f) -> vec4f {
    let p = pixel / grid.viewport * 2.0 - 1.0;
    return vec4f(p.x, -p.y, 0.0, 1.0);
}

fn under_cursor(col: u32, row: u32) -> bool {
    return row == grid.cursor_row
        && (col == grid.cursor_col || (grid.cursor_wide == 1u && col == grid.cursor_col + 1u));
}

@vertex
fn vs_cell(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32, cell: Cell) -> CellOut {
    let at = vec2u(i % grid.cols, i / grid.cols);
    let local = corner(v) * grid.cell;
    var out: CellOut;
    out.position = to_clip(grid.origin + vec2f(at) * grid.cell + local);
    out.local = local;
    out.style = cell.style;
    out.phase = f32(at.x) * grid.cell.x;
    if under_cursor(at.x, at.y) {
        out.style.x = grid.cursor_color;
    }
    return out;
}

@fragment
fn fs_cell(in: CellOut) -> @location(0) vec4f {
    let flags = in.style.w;
    let y = floor(in.local.y);
    let x = floor(in.local.x) + in.phase;
    let t = grid.line;
    let u = grid.underline;
    var color = in.style.x;
    var on_underline = y >= u && y < u + t;
    if (flags & DOUBLE) != 0u {
        on_underline = on_underline || (y >= u - 2.0 * t && y < u - t);
    } else if (flags & DOTTED) != 0u {
        on_underline = on_underline && (floor(x / t) % 2.0) < 0.5;
    } else if (flags & DASHED) != 0u {
        on_underline = on_underline && (x % grid.cell.x) < floor(grid.cell.x * 2.0 / 3.0);
    } else if (flags & CURLY) != 0u {
        let top = u - t + round(sin(x * 6.2831853 / grid.cell.x) * t);
        on_underline = y >= top && y < top + t;
    } else if (flags & UNDERLINE) == 0u {
        on_underline = false;
    }
    if on_underline {
        color = in.style.z;
    }
    if (flags & STRIKE) != 0u && y >= grid.strike && y < grid.strike + t {
        color = in.style.y;
    }
    if (flags & OVERLINE) != 0u && y < t {
        color = in.style.y;
    }
    return vec4f(unpack4x8unorm(color).rgb, 1.0);
}

struct GlyphOut {
    @builtin(position) position: vec4f,
    @location(0) texel: vec2f,
    @location(1) @interpolate(flat) color: vec4f,
    @location(2) @interpolate(flat) colored: u32,
}

@vertex
fn vs_glyph(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32, cell: Cell) -> GlyphOut {
    let at = vec2u(i % grid.cols, i / grid.cols);
    let size = corner(v) * vec2f(cell.glyph.zw);
    var out: GlyphOut;
    out.position = to_clip(grid.origin + vec2f(at) * grid.cell + vec2f(cell.offset) + size);
    out.texel = vec2f(cell.glyph.xy) + size;
    var fg = cell.style.y;
    if under_cursor(at.x, at.y) {
        fg = grid.cursor_text;
    }
    out.color = unpack4x8unorm(fg);
    out.colored = cell.style.w & COLOR_GLYPH;
    return out;
}

@fragment
fn fs_glyph(in: GlyphOut) -> @location(0) vec4f {
    // Glyphs sit on whole pixels, so texels map one to one.
    let texel = vec2i(in.texel);
    if in.colored != 0u {
        return textureLoad(color_atlas, texel, 0);
    }
    return vec4f(in.color.rgb, textureLoad(mask_atlas, texel, 0).r);
}

struct RectOut {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) color: vec4f,
}

@vertex
fn vs_rect(
    @builtin(vertex_index) v: u32,
    @location(0) rect: vec4f,
    @location(1) color: u32,
) -> RectOut {
    var out: RectOut;
    out.position = to_clip(rect.xy + corner(v) * rect.zw);
    out.uv = corner(v);
    out.color = unpack4x8unorm(color);
    return out;
}

@fragment
fn fs_rect(in: RectOut) -> @location(0) vec4f {
    return in.color;
}

@fragment
fn fs_image(in: RectOut) -> @location(0) vec4f {
    return textureSample(image, image_sampler, in.uv);
}
