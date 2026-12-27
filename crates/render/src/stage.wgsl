// Draws everything above the ground onto the finished ground picture.
// Colors here are as shown on screen, multiplied by their own opacity.

enable wgpu_binding_array;

struct View {
    origin: vec2f,       // map position of the first pixel, in pixels
    size: vec2f,
    ppu: f32,            // pixels per map unit
    clip_ppu: f32,       // the same for the picture that knows where land is
    clip_origin: vec2f,
}
struct Piece {
    how: vec4f,          // what it is (see below), opacity, texture number, 1 to cut off at the coast
    line: vec4f,         // outline width or radius, dash, gap, style
    edge: vec4f,         // outline color
    fill: Fill,
}
const STAMP = 0.0;
const SHADOW = 1.0;
const STRIP = 2.0;
const FLAT = 3.0;
const CAPSULE = 4.0;

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var repeating: sampler;
@group(0) @binding(2) var clamped: sampler;
@group(0) @binding(3) var land_tex: texture_2d<f32>;
@group(1) @binding(0) var<storage, read> pieces: array<Piece>;
@group(1) @binding(1) var images: binding_array<texture_2d<f32>, 64>;

struct Vertex {
    @location(0) at: vec2f,
    @location(1) uv: vec4f,
    @location(2) grow: vec2f, // moves the corner this many pixels, to leave room for a soft edge
    @location(3) piece: u32,
}
struct Out {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec4f,
    @location(1) map: vec2f,
    @location(2) @interpolate(flat) piece: u32,
}

@vertex
fn object_vs(v: Vertex) -> Out {
    let px = v.at * view.ppu + v.grow;
    let ndc = (px - view.origin) / view.size * 2.0 - 1.0;
    var o: Out;
    o.pos = vec4f(ndc.x, -ndc.y, 0.0, 1.0);
    o.uv = v.uv;
    if (pieces[v.piece].how.x == STRIP) { o.uv.y += sign(v.uv.y) * length(v.grow) / view.ppu; }
    o.map = px / view.ppu;
    o.piece = v.piece;
    return o;
}

fn cover(edge: f32) -> f32 { return clamp(edge * view.ppu + 0.5, 0.0, 1.0); }

fn textured(i: u32, p: vec2f, f: Fill) -> vec3f {
    if (f.place.w > 0.5) { return encode(adjust(f.color.rgb, f)); }
    let pixels = vec2f(textureDimensions(images[i]));
    let repeat = f.place.x * vec2f(1.0, pixels.y / pixels.x);
    let turn = mat2x2f(f.place.y, -f.place.z, f.place.z, f.place.y);
    let step = 1.0 / view.ppu;
    let uv = turn * (p - f.shift.xy) / repeat;
    let across = turn * vec2f(step, 0.0) / repeat;
    let down = turn * vec2f(0.0, step) / repeat;
    if (f.tone.w > 0.5) {
        let o = patches(uv);
        let a = textureSampleGrad(images[i], repeating, o.at[0], across, down).rgb;
        let b = textureSampleGrad(images[i], repeating, o.at[1], across, down).rgb;
        let d = textureSampleGrad(images[i], repeating, o.at[2], across, down).rgb;
        let average = textureSampleLevel(images[i], repeating, uv, 20.0).rgb; // its smallest copy
        return encode(adjust(blend_patches(a, b, d, o.share, average), f));
    }
    let c = textureSampleGrad(images[i], repeating, uv, across, down);
    return encode(adjust(c.rgb, f));
}

// The strip's color and opacity. s runs along it, d across it, h is half its width.
fn strip(s: f32, d: f32, h: f32, total: f32, along: vec2f, p: Piece, i: u32) -> vec4f {
    var away = abs(d);
    if (s < 0.0) { away = length(vec2f(s, d)); }
    if (s > total) { away = length(vec2f(s - total, d)); }
    var inside = h - away;
    let period = (p.line.y + p.line.z) * h * 2.0;
    if (p.line.w == 1.0) { // dashes, with one centred on the start
        let t = abs(fract(s / period + 0.5) - 0.5) * period;
        inside = min(inside, p.line.y * h - t);
    } else if (p.line.w == 2.0) { // dots
        let gap = (1.0 + p.line.z) * h * 2.0;
        // Only whole dots: none that would start past either end.
        let middle = clamp(round(s / gap), 0.0, round(total / gap)) * gap;
        inside = h - length(vec2f(s - middle, d));
    }
    let core = cover(inside);
    let all = cover(inside + p.line.x);
    let c = mix(p.edge.rgb, textured(i, along, p.fill), select(core / max(all, 1e-4), 1.0, p.line.x <= 0.0));
    // Thinner than a pixel: fade instead of breaking up.
    return vec4f(c, all * min(1.0, (h + p.line.x) * 2.0 * view.ppu));
}

@fragment
fn object_fs(v: Out) -> @location(0) vec4f {
    let p = pieces[v.piece];
    let i = u32(p.how.z);
    let dx = dpdx(v.uv.xy);
    let dy = dpdy(v.uv.xy);
    var c = vec4f(0.0);
    if (p.how.x <= SHADOW) {
        let pixels = vec2f(textureDimensions(images[i]));
        var t = textureSampleGrad(images[i], clamped, v.uv.xy, dx, dy);
        if (p.line.x > 0.0) {
            // Blurring averages a smaller version of the picture.
            let wide = exp2(p.line.x) / pixels;
            let gx = select(vec2f(wide.x, 0.0), dx, length(dx * pixels) > exp2(p.line.x));
            let gy = select(vec2f(0.0, wide.y), dy, length(dy * pixels) > exp2(p.line.x));
            t = vec4f(0.0);
            for (var k = 0; k < 9; k++) {
                let by = vec2f(f32(k % 3 - 1), f32(k / 3 - 1));
                let weight = (2.0 - abs(by.x)) * (2.0 - abs(by.y)) / 16.0;
                t += textureSampleGrad(images[i], clamped, v.uv.xy + by * wide * 0.7, gx, gy) * weight;
            }
        }
        var a = t.a;
        if (p.line.z > 0.0) {
            // Melts into the map toward the bottom, a little unevenly, like a brush lifting off.
            let y = (v.uv.y - p.line.w) / (1.0 - 2.0 * p.line.w);
            let x = v.uv.x * 6.2832;
            let lift = 0.10 * sin(x * 2.0 + 0.7) + 0.07 * sin(x * 5.0 + 2.1);
            a *= smoothstep(0.0, 1.0, (1.0 - y) / p.line.z * (1.0 + lift) - 0.08);
        }
        c = vec4f(0.0, 0.0, 0.0, a);
        if (p.how.x == STAMP && a > 0.0) { c = vec4f(encode(adjust(t.rgb / max(t.a, 1e-4), p.fill)), a); }
    } else if (p.how.x == STRIP) {
        c = strip(v.uv.x, v.uv.y, v.uv.z, v.uv.w, v.uv.xy, p, i);
    } else if (p.how.x == FLAT) {
        c = vec4f(textured(i, v.map, p.fill), v.uv.x);
    } else {
        let ab = v.uv.zw - v.uv.xy;
        let ap = v.map - v.uv.xy;
        let away = length(ap - ab * clamp(dot(ap, ab) / max(dot(ab, ab), 1e-9), 0.0, 1.0));
        let soft = p.line.y; // 0 for a crisp edge
        let a = select(cover(p.line.x - away), 1.0 - smoothstep(0.0, 1.0, away / max(p.line.x, 1e-6)), soft > 0.0);
        c = vec4f(p.edge.rgb, a);
    }
    var a = c.a * p.how.y;
    if (p.how.w > 0.0) {
        let at = (v.map * view.clip_ppu - view.clip_origin) / vec2f(textureDimensions(land_tex));
        a *= cover(textureSampleLevel(land_tex, clamped, at, 0.0).r / view.clip_ppu);
    }
    return vec4f(c.rgb * a, a);
}

// ---- whole pictures ----

struct Sheet {
    map: vec4f,  // left, top, right, bottom on the map
    uv: vec4f,   // the same on the picture
}
@group(1) @binding(0) var<uniform> sheet: Sheet;
@group(1) @binding(1) var picture: texture_2d<f32>;

struct SheetOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}
@vertex
fn sheet_vs(@builtin(vertex_index) i: u32) -> SheetOut {
    let t = vec2f(f32(i & 1u), f32(i >> 1u));
    let px = round(mix(sheet.map.xy, sheet.map.zw, t) * view.ppu - view.origin);
    let ndc = px / view.size * 2.0 - 1.0;
    return SheetOut(vec4f(ndc.x, -ndc.y, 0.0, 1.0), mix(sheet.uv.xy, sheet.uv.zw, t));
}
@fragment
fn sheet_fs(v: SheetOut) -> @location(0) vec4f {
    let c = textureSample(picture, clamped, v.uv);
    if (c.a >= 1.0) { return c; }
    // Never all zero, which would mean "not drawn".
    return vec4f(max(c.rgb * c.a, vec3f(1.0 / 255.0)), c.a);
}

// ---- grid and filter layers ----

struct Cover {
    fill: Fill,     // a filter's changes, or the grid's color
    grid: vec4f,    // cell width, offset x and y, line width
    how: vec4f,     // 0 to 3 for the shape of the grid, opacity
}
@group(1) @binding(2) var<uniform> over: Cover;

@vertex
fn over_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1), 0.0, 1.0);
}

fn to_line(v: f32) -> f32 { return abs(fract(v + 0.5) - 0.5); }

fn hex_edge(q: vec2f) -> f32 {
    // Distance to the edge of the hexagon around q, for hexagons 1 wide with a point at the top.
    let r = vec2f(1.0, 1.7320508);
    let a = q - r * round(q / r);
    let b = q - r * (round(q / r - 0.5) + 0.5);
    let c = abs(select(b, a, dot(a, a) < dot(b, b)));
    return 0.5 - max(c.x, dot(c, vec2f(0.5, 0.8660254)));
}

@fragment
fn grid_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let q = ((view.origin + pos.xy) / view.ppu - over.grid.yz) / over.grid.x;
    var d = 0.0;
    if (over.how.x == 0.0) { d = min(to_line(q.x), to_line(q.y)); }
    else if (over.how.x == 1.0) { d = hex_edge(q); }
    else if (over.how.x == 2.0) { d = hex_edge(q.yx); }
    else { d = min(to_line(q.x * 0.5 + q.y), to_line(q.x * 0.5 - q.y)) * 0.8944272; }
    let half_width = max(over.grid.w * 0.5, 0.35 / view.ppu);
    let a = cover(half_width - d * over.grid.x) * over.how.y * min(1.0, over.grid.w * view.ppu + 0.3);
    return vec4f(over.fill.color.rgb * a, a);
}

@fragment
fn filter_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let c = textureLoad(picture, vec2i(pos.xy), 0);
    if (c.a <= 0.0) { return c; }
    let shown = c.rgb / c.a;
    return vec4f(mix(shown, encode(adjust(decode(shown), over.fill)), over.how.y) * c.a, c.a);
}

// Turns colors multiplied by opacity back into plain ones, for see-through images.
@fragment
fn finish_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let c = textureLoad(picture, vec2i(pos.xy), 0);
    return vec4f(max(c.rgb / max(c.a, 1.0 / 255.0), vec3f(1.0 / 255.0)), c.a);
}
