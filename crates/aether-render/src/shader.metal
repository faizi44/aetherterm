// The Metal twin of aether-wgpu/src/shader.wgsl. Keep the two in step; a test
// compares both with the CPU renderer.
#include <metal_stdlib>
using namespace metal;

struct Grid {
    packed_float2 viewport;
    packed_float2 origin;
    packed_float2 cell;
    uint cols;
    uint cursor_col;
    uint cursor_row;
    uint cursor_wide;
    uint cursor_color;
    uint cursor_text;
    float underline;
    float strike;
    float line;
    float pad;
};

struct Cell {
    packed_uint4 style;   // bg, fg, underline colour, flags
    packed_ushort4 glyph; // atlas x, y, width, height
    packed_short2 offset;
};

struct Rect {
    packed_float4 rect;
    uint color;
};

constant uint UNDERLINE = 1u << 2;
constant uint DOUBLE = 1u << 3;
constant uint CURLY = 1u << 4;
constant uint DOTTED = 1u << 5;
constant uint DASHED = 1u << 6;
constant uint STRIKE = 1u << 7;
constant uint OVERLINE = 1u << 8;
constant uint COLOR_GLYPH = 1u << 31;

static float2 corner(uint i) {
    return float2(i & 1, i >> 1);
}

static float4 to_clip(constant Grid &grid, float2 pixel) {
    float2 p = pixel / float2(grid.viewport) * 2.0 - 1.0;
    return float4(p.x, -p.y, 0.0, 1.0);
}

static bool under_cursor(constant Grid &grid, uint2 at) {
    return at.y == grid.cursor_row
        && (at.x == grid.cursor_col || (grid.cursor_wide == 1 && at.x == grid.cursor_col + 1));
}

struct CellOut {
    float4 position [[position]];
    float2 local;
    uint4 style [[flat]];
    float phase [[flat]];
};

vertex CellOut vs_cell(
    uint v [[vertex_id]],
    uint i [[instance_id]],
    constant Grid &grid [[buffer(0)]],
    device const Cell *cells [[buffer(1)]]
) {
    uint2 at = uint2(i % grid.cols, i / grid.cols);
    float2 cell = float2(grid.cell);
    CellOut out;
    out.local = corner(v) * cell;
    out.position = to_clip(grid, float2(grid.origin) + float2(at) * cell + out.local);
    out.style = uint4(cells[i].style);
    out.phase = float(at.x) * cell.x;
    if (under_cursor(grid, at)) {
        out.style.x = grid.cursor_color;
    }
    return out;
}

fragment float4 fs_cell(CellOut in [[stage_in]], constant Grid &grid [[buffer(0)]]) {
    uint flags = in.style.w;
    float width = grid.cell[0];
    float y = floor(in.local.y);
    float x = floor(in.local.x) + in.phase;
    float t = grid.line;
    float u = grid.underline;
    uint color = in.style.x;
    bool on_underline = y >= u && y < u + t;
    if (flags & DOUBLE) {
        on_underline = on_underline || (y >= u - 2.0 * t && y < u - t);
    } else if (flags & DOTTED) {
        on_underline = on_underline && fmod(floor(x / t), 2.0) < 0.5;
    } else if (flags & DASHED) {
        on_underline = on_underline && fmod(x, width) < floor(width * 2.0 / 3.0);
    } else if (flags & CURLY) {
        float top = u - t + round(sin(x * 6.2831853 / width) * t);
        on_underline = y >= top && y < top + t;
    } else if (!(flags & UNDERLINE)) {
        on_underline = false;
    }
    if (on_underline) {
        color = in.style.z;
    }
    if ((flags & STRIKE) && y >= grid.strike && y < grid.strike + t) {
        color = in.style.y;
    }
    if ((flags & OVERLINE) && y < t) {
        color = in.style.y;
    }
    return float4(unpack_unorm4x8_to_float(color).rgb, 1.0);
}

struct GlyphOut {
    float4 position [[position]];
    float2 texel;
    float4 color [[flat]];
    uint colored [[flat]];
};

vertex GlyphOut vs_glyph(
    uint v [[vertex_id]],
    uint i [[instance_id]],
    constant Grid &grid [[buffer(0)]],
    device const Cell *cells [[buffer(1)]]
) {
    uint2 at = uint2(i % grid.cols, i / grid.cols);
    ushort4 glyph = ushort4(cells[i].glyph);
    float2 size = corner(v) * float2(glyph.zw);
    float2 origin = float2(grid.origin) + float2(at) * float2(grid.cell);
    GlyphOut out;
    out.position = to_clip(grid, origin + float2(short2(cells[i].offset)) + size);
    out.texel = float2(glyph.xy) + size;
    uint fg = under_cursor(grid, at) ? grid.cursor_text : cells[i].style[1];
    out.color = unpack_unorm4x8_to_float(fg);
    out.colored = cells[i].style[3] & COLOR_GLYPH;
    return out;
}

fragment float4 fs_glyph(
    GlyphOut in [[stage_in]],
    texture2d<float> mask [[texture(0)]],
    texture2d<float> color [[texture(1)]]
) {
    // Glyphs sit on whole pixels, so texels map one to one.
    uint2 texel = uint2(in.texel);
    if (in.colored) {
        return color.read(texel);
    }
    return float4(in.color.rgb, mask.read(texel).r);
}

struct RectOut {
    float4 position [[position]];
    float2 uv;
    float4 color [[flat]];
};

vertex RectOut vs_rect(
    uint v [[vertex_id]],
    uint i [[instance_id]],
    constant Grid &grid [[buffer(0)]],
    device const Rect *rects [[buffer(1)]]
) {
    float4 rect = float4(rects[i].rect);
    RectOut out;
    out.position = to_clip(grid, rect.xy + corner(v) * rect.zw);
    out.uv = corner(v);
    out.color = unpack_unorm4x8_to_float(rects[i].color);
    return out;
}

fragment float4 fs_rect(RectOut in [[stage_in]]) {
    return in.color;
}

fragment float4 fs_image(RectOut in [[stage_in]], texture2d<float> image [[texture(0)]]) {
    constexpr sampler smooth(filter::linear);
    return image.sample(smooth, in.uv);
}
