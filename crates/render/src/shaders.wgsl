// Everything here works in map units, so the result does not depend on pixel size.

struct Canvas {
    origin_px: vec2f,   // map position of this canvas's first pixel, in pixels
    size_px: vec2f,
    ppu: f32,           // pixels per map unit
    reach: f32,         // map units
    outline_width: f32,
    inner_shadow: f32,
    inner_shadow_strength: f32,
    shallows: f32,
    shallows_strength: f32,
    ripple_count: f32,
    ripple_gap: f32,
    ripple_width: f32,
    ripple_strength: f32,
    live_layer: f32,    // 0 land, 1 water, 2 and up the extra layers
    transparent: f32,   // 1 leaves out the base color
    unused: f32,
    live_opacity: f32,
    live_mode: f32,     // 0 none, 1 paint, 2 erase
    land_opacity: f32,
    water_opacity: f32,
    phase: vec2f,       // where this canvas starts within a coarse cell, in pixels
    outline_color: vec4f,
    shallows_color: vec4f,
    ripple_color: vec4f,
    base_color: vec4f,
    lines: vec4f,       // strength and softness of the outline, spread and softness of the ripples
    shore: vec4f,       // distance, strength, unevenness, 1 to cover paint
    shore_color: vec4f,
    glow: vec4f,        // distance, strength, unevenness
    glow_color: vec4f,
    wide: vec4f,        // where to read wide_tex: cells per map unit, first cell x and y, 1 if there is one
    live_shape: vec4f,  // as Segment.shape
    live_seed: vec4u,
    extra: array<vec4f, 6>, // for each extra paint layer: opacity, 1 if on water
    work: vec4f,        // pixels being measured near the coast: left, top, right, bottom
    coarse_work: vec4f, // the same for the coarse grid, in coarse cells
    land_fill: Fill,
    water_fill: Fill,
    live_fill: Fill,
}

@group(0) @binding(0) var<uniform> canvas: Canvas;
@group(0) @binding(1) var field_tex: texture_2d<f32>;
@group(0) @binding(2) var seed_tex: texture_2d<f32>;
@group(0) @binding(3) var near_tex: texture_2d<f32>;
@group(0) @binding(4) var paint_tex: texture_2d<f32>;
@group(0) @binding(5) var mask_tex: texture_2d<f32>;
@group(0) @binding(6) var land_tile: texture_2d<f32>;
@group(0) @binding(7) var water_tile: texture_2d<f32>;
@group(0) @binding(8) var brush_tile: texture_2d<f32>;
@group(0) @binding(9) var tile_sampler: sampler;
@group(0) @binding(10) var<uniform> jump: vec4f;
@group(0) @binding(11) var finer_tex: texture_2d<f32>;

struct ShapeData {
    shape: vec4f,       // rough_size, rough, number of points, rough_size again
    seed: vec4u,
    points: array<vec4f, 256>, // two per entry
}
@group(0) @binding(12) var<uniform> outline: ShapeData;
@group(0) @binding(13) var far_tex: texture_2d<f32>;
@group(0) @binding(14) var water_paint_tex: texture_2d<f32>;
@group(0) @binding(15) var extra_0: texture_2d<f32>;
@group(0) @binding(16) var extra_1: texture_2d<f32>;
@group(0) @binding(17) var extra_2: texture_2d<f32>;
@group(0) @binding(18) var extra_3: texture_2d<f32>;
@group(0) @binding(19) var extra_4: texture_2d<f32>;
@group(0) @binding(20) var extra_5: texture_2d<f32>;

// Distances to the coast on a much coarser canvas, which sees far enough for the glow.
@group(0) @binding(21) var wide_tex: texture_2d<f32>;

const ROUGH_REACH = 0.55;
const NO_SEED = 30000.0;
const NEAR = 24.0; // pixels from the coast that are measured in full detail
const CELL = 4;    // pixels per coarse cell, each way

fn map_pos(px: vec2f) -> vec2f { return (canvas.origin_px + px) / canvas.ppu; }

// ---- strokes: one capsule per segment ----

struct Segment {
    @location(0) ends: vec4f,
    @location(1) shape: vec4f, // radius, rough, softness, size of the bays along a rough edge
    @location(2) @interpolate(flat) seed: u32,
    @location(3) press: vec2f, // share of the radius at each end
}
struct SegmentOut {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) ends: vec4f,
    @location(1) @interpolate(flat) shape: vec4f,
    @location(2) @interpolate(flat) seed: u32,
    @location(3) @interpolate(flat) press: vec2f,
}

fn to_clip(px: vec2f) -> vec4f {
    let ndc = px / canvas.size_px * 2.0 - 1.0;
    return vec4f(ndc.x, -ndc.y, 0.0, 1.0);
}

fn corner(i: u32) -> vec2f { return vec2f(f32(i & 1u), f32(i >> 1u)); }

@vertex
fn segment_vs(@builtin(vertex_index) i: u32, s: Segment) -> SegmentOut {
    let reach = s.shape.x + s.shape.w * s.shape.y * ROUGH_REACH + 2.0 / canvas.ppu;
    let lo = min(s.ends.xy, s.ends.zw) - reach;
    let hi = max(s.ends.xy, s.ends.zw) + reach;
    var o: SegmentOut;
    o.pos = to_clip(mix(lo, hi, corner(i)) * canvas.ppu - canvas.origin_px);
    o.ends = s.ends;
    o.shape = s.shape;
    o.seed = s.seed;
    o.press = s.press;
    return o;
}

// How far inside a smooth round edge a point is. Keep in step with `Stroke::depth` in the core.
fn depth(s: SegmentOut) -> f32 {
    let p = map_pos(s.pos.xy);
    let ab = s.ends.zw - s.ends.xy;
    let ap = p - s.ends.xy;
    let t = clamp(dot(ap, ab) / max(dot(ab, ab), 1e-6), 0.0, 1.0);
    return s.shape.x * (s.press.x + (s.press.y - s.press.x) * t) - length(ap - ab * t);
}

// Makes the edge ragged. `solid` is the depth past which exact values don't matter.
fn ragged(plain: f32, p: vec2f, shape: vec4f, seed: u32, solid: f32) -> f32 {
    let amp = shape.w * shape.y * ROUGH_REACH;
    if (amp <= 0.0 || plain + amp < -2.0 / canvas.ppu || plain - amp > solid) { return plain; }
    return plain + amp * fbm(p / (shape.w * 1.1) + 17.0, seed, 6);
}

fn land_depth(s: SegmentOut) -> f32 {
    return ragged(depth(s), map_pos(s.pos.xy), s.shape, s.seed, 4.0 / canvas.ppu);
}

// Paint strength from the depth stored in the mask. Working this out once per
// stroke, not once per segment, is what keeps large paint strokes fast.
fn strength(px: vec2f, shape: vec4f, seed: u32) -> f32 {
    let plain = textureLoad(mask_tex, vec2i(px), 0).r;
    let fade = max(shape.z * shape.x, 1.0 / canvas.ppu);
    return smoothstep(0.0, fade, ragged(plain, map_pos(px), shape, seed, fade) + 0.5 / canvas.ppu);
}

@fragment
fn land_add_fs(s: SegmentOut) -> @location(0) vec4f { return vec4f(land_depth(s)); }
@fragment
fn land_sub_fs(s: SegmentOut) -> @location(0) vec4f { return vec4f(-land_depth(s)); }
@fragment
fn mask_fs(s: SegmentOut) -> @location(0) vec4f { return vec4f(depth(s)); }

// ---- filled shapes ----

fn shape_point(i: i32) -> vec2f {
    let pair = outline.points[i / 2];
    return select(pair.zw, pair.xy, i % 2 == 0);
}

// How far inside the shape a point is, before the edge is made ragged.
fn shape_depth(p: vec2f) -> f32 {
    let count = i32(outline.shape.z);
    var nearest = 1e12;
    var is_inside = false;
    var b = shape_point(count - 1);
    for (var i = 0; i < count; i++) {
        let a = shape_point(i);
        let e = b - a;
        let w = p - a;
        let off = w - e * clamp(dot(w, e) / max(dot(e, e), 1e-6), 0.0, 1.0);
        nearest = min(nearest, dot(off, off));
        if ((a.y > p.y) != (b.y > p.y) && p.x < e.x * w.y / e.y + a.x) { is_inside = !is_inside; }
        b = a;
    }
    return select(-1.0, 1.0, is_inside) * sqrt(nearest);
}

fn shape_land(px: vec2f) -> f32 {
    let p = map_pos(px);
    return ragged(shape_depth(p), p, outline.shape, outline.seed.x, 4.0 / canvas.ppu);
}
@fragment
fn shape_add_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f { return vec4f(shape_land(pos.xy)); }
@fragment
fn shape_sub_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f { return vec4f(-shape_land(pos.xy)); }

// Shapes being painted store their plain depth. The edge is made ragged later, in `strength`.
@fragment
fn shape_mask_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f { return vec4f(shape_depth(map_pos(pos.xy))); }

// ---- whole-area passes ----

fn cover(i: u32) -> vec4f {
    return vec4f(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1), 0.0, 1.0);
}
@vertex
fn full_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f { return cover(i); }
@fragment
fn clear_field_fs() -> @location(0) vec4f { return vec4f(-10000.0); }
@fragment
fn clear_zero_fs() -> @location(0) vec4f { return vec4f(0.0); }

// The color of a fill at a point. `t` is its texture.
fn fill(t: texture_2d<f32>, p: vec2f, f: Fill) -> vec3f {
    if (f.place.w > 0.5) { return adjust(f.color.rgb, f); }
    let pixels = vec2f(textureDimensions(t));
    let repeat = f.place.x * vec2f(1.0, pixels.y / pixels.x); // keeps textures that aren't square in proportion
    let turn = mat2x2f(f.place.y, -f.place.z, f.place.z, f.place.y);
    let across = turn * vec2f(1.0 / canvas.ppu, 0.0) / repeat;
    let down = turn * vec2f(0.0, 1.0 / canvas.ppu) / repeat;
    let uv = turn * (p - f.shift.xy) / repeat;
    if (f.tone.w > 0.5) {
        let o = patches(uv);
        let a = textureSampleGrad(t, tile_sampler, o.at[0], across, down).rgb;
        let b = textureSampleGrad(t, tile_sampler, o.at[1], across, down).rgb;
        let c = textureSampleGrad(t, tile_sampler, o.at[2], across, down).rgb;
        let average = textureSampleLevel(t, tile_sampler, uv, 20.0).rgb; // its smallest copy
        return adjust(blend_patches(a, b, c, o.share, average), f);
    }
    return adjust(textureSampleGrad(t, tile_sampler, uv, across, down).rgb, f);
}

// Slow changes in brightness across the map, which hide that textures repeat.
fn broad_noise(p: vec2f) -> f32 { return fbm(p / 1500.0, 91u, 3); }
fn variation(broad: f32, on_water: f32) -> f32 { return 1.0 + mix(0.20, 0.16, on_water) * broad; }

// Plain colors cancel the variation, so they come out exactly as chosen.
fn steady(c: vec3f, f: Fill, vary: f32) -> vec3f { return c / select(1.0, vary, f.place.w > 0.5); }

struct StyleIn {
    @location(0) shape: vec4f, // as Segment.shape
    @location(1) style: vec2f, // opacity, 1 if on water
    @location(2) @interpolate(flat) seed: u32,
    @location(3) place: vec4f, // as Fill
    @location(4) shift: vec4f,
    @location(5) tone: vec4f,
    @location(6) color: vec4f,
}
struct StyleOut {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) shape: vec4f,
    @location(1) @interpolate(flat) style: vec2f,
    @location(2) @interpolate(flat) seed: u32,
    @location(3) @interpolate(flat) place: vec4f,
    @location(4) @interpolate(flat) shift: vec4f,
    @location(5) @interpolate(flat) tone: vec4f,
    @location(6) @interpolate(flat) color: vec4f,
}
@vertex
fn paint_vs(@builtin(vertex_index) i: u32, s: StyleIn) -> StyleOut {
    return StyleOut(cover(i), s.shape, s.style, s.seed, s.place, s.shift, s.tone, s.color);
}
@fragment
fn paint_fs(s: StyleOut) -> @location(0) vec4f {
    let a = strength(s.pos.xy, s.shape, s.seed) * s.style.x;
    if (a <= 0.0) { return vec4f(0.0); }
    let p = map_pos(s.pos.xy);
    let f = Fill(s.place, s.shift, s.tone, s.color);
    var c = fill(brush_tile, p, f);
    if (f.place.w > 0.5) { c = steady(c, f, variation(broad_noise(p), s.style.y)); }
    return vec4f(c * a, a);
}

// ---- distance to the coast (jump flooding) ----
//
// Within NEAR pixels of the coast it is measured for every pixel. Further out it
// changes smoothly, so a grid of coarse cells is measured and blended in between.
// Cells line up with the whole map, not with this canvas, so every canvas agrees.

fn field_at(p: vec2i) -> f32 {
    return textureLoad(field_tex, clamp(p, vec2i(0), vec2i(canvas.size_px) - 1), 0).r;
}

@fragment
fn seed_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = vec2i(pos.xy);
    let f = field_at(p);
    let n = vec4f(field_at(p + vec2i(1, 0)), field_at(p - vec2i(1, 0)), field_at(p + vec2i(0, 1)), field_at(p - vec2i(0, 1)));
    let crossed = (n > vec4f(0.0)) != vec4<bool>(f > 0.0);
    if (!any(crossed)) { return vec4f(NO_SEED); }
    let g = vec2f(n.x - n.y, n.z - n.w) * 0.5;
    let along = -f * g / max(dot(g, g), 1e-12);
    if (dot(along, along) < 1.0) { return vec4f(along, 0.0, 0.0); }
    var best = vec2f(NO_SEED);
    let t = f / (f - n);
    if (crossed.x) { best = vec2f(t.x, 0.0); }
    if (crossed.y && t.y < length(best)) { best = vec2f(-t.y, 0.0); }
    if (crossed.z && t.z < length(best)) { best = vec2f(0.0, t.z); }
    if (crossed.w && t.w < length(best)) { best = vec2f(0.0, -t.w); }
    return vec4f(best, 0.0, 0.0);
}

@fragment
fn jump_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = vec2i(pos.xy);
    let step = i32(jump.x);
    var best = textureLoad(seed_tex, p, 0).xy;
    var best_d = dot(best, best);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let o = vec2i(x, y) * step;
            let q = p + o;
            if ((x == 0 && y == 0) || any(q < vec2i(canvas.work.xy)) || any(q >= vec2i(canvas.work.zw))) { continue; }
            let s = textureLoad(seed_tex, q, 0).xy;
            if (s.x >= NO_SEED) { continue; }
            let c = s + vec2f(o);
            let d = dot(c, c);
            if (d < best_d) { best = c; best_d = d; }
        }
    }
    return vec4f(best, 0.0, 0.0);
}

// Distance in pixels, up to NEAR. Positive on land.
@fragment
fn near_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = vec2i(pos.xy);
    let d = min(length(textureLoad(seed_tex, p, 0).xy), NEAR);
    return vec4f(select(-d, d, textureLoad(field_tex, p, 0).r > 0.0));
}

fn cell_centre(cell: vec2i) -> vec2f { return (vec2f(cell) + 0.5) * f32(CELL) - canvas.phase; }

// The piece of coast nearest the middle of each cell that contains any.
@fragment
fn gather_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let cell = vec2i(pos.xy);
    let centre = cell_centre(cell);
    var best = vec2f(NO_SEED);
    for (var i = 0; i < CELL * CELL; i++) {
        let p = cell * CELL - vec2i(canvas.phase) + vec2i(i % CELL, i / CELL);
        if (any(p < vec2i(0)) || any(p >= vec2i(canvas.size_px))) { continue; }
        let s = textureLoad(seed_tex, p, 0).xy;
        if (s.x >= NO_SEED) { continue; }
        let c = vec2f(p) + 0.5 + s - centre;
        if (dot(c, c) < dot(best, best)) { best = c; }
    }
    return vec4f(best, 0.0, 0.0);
}

@fragment
fn far_jump_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let cell = vec2i(pos.xy);
    let step = i32(jump.x);
    var best = textureLoad(seed_tex, cell, 0).xy;
    for (var i = 0; i < 9; i++) {
        let o = (vec2i(i % 3, i / 3) - 1) * step;
        let q = cell + o;
        if (i == 4 || any(q < vec2i(canvas.coarse_work.xy)) || any(q >= vec2i(canvas.coarse_work.zw))) { continue; }
        let s = textureLoad(seed_tex, q, 0).xy;
        if (s.x >= NO_SEED) { continue; }
        let c = s + vec2f(o * CELL);
        if (dot(c, c) < dot(best, best)) { best = c; }
    }
    return vec4f(best, 0.0, 0.0);
}

@fragment
fn far_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    return vec4f(min(length(textureLoad(seed_tex, vec2i(pos.xy), 0).xy) / canvas.ppu, canvas.reach + 2.0 * f32(CELL) / canvas.ppu));
}

// Blends the four cells around a point.
fn cells(t: texture_2d<f32>, u: vec2f) -> f32 {
    let i = vec2i(floor(u));
    let f = fract(u);
    let last = vec2i(textureDimensions(t)) - 1;
    let a = textureLoad(t, clamp(i, vec2i(0), last), 0).r;
    let b = textureLoad(t, clamp(i + vec2i(1, 0), vec2i(0), last), 0).r;
    let c = textureLoad(t, clamp(i + vec2i(0, 1), vec2i(0), last), 0).r;
    let d = textureLoad(t, clamp(i + vec2i(1, 1), vec2i(0), last), 0).r;
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Distance to the coast in map units, positive on land.
fn coast_distance(px: vec2f) -> f32 {
    let near = textureLoad(near_tex, vec2i(px), 0).r;
    let blend = smoothstep(NEAR * 0.5, NEAR * 0.95, abs(near));
    if (blend <= 0.0 || canvas.reach * canvas.ppu <= NEAR * 0.5) { return near / canvas.ppu; }
    let far = cells(far_tex, (px + canvas.phase) / f32(CELL) - 0.5);
    return select(-1.0, 1.0, near > 0.0) * mix(abs(near) / canvas.ppu, far, blend);
}

// ---- final picture ----

// A layer's ground with its paint on top, and then the stroke being drawn if it is on this layer.
fn painted(ground: vec3f, paint: vec4f, px: vec2f, vary: f32, live: bool) -> vec3f {
    let c = ground * (1.0 - paint.a) + paint.rgb;
    if (canvas.live_mode == 0.0 || !live) { return c; }
    let a = strength(px, canvas.live_shape, canvas.live_seed.x) * canvas.live_opacity;
    if (canvas.live_mode > 1.5) { return mix(c, ground, a); } // erasing returns to the ground
    return mix(c, steady(fill(brush_tile, map_pos(px), canvas.live_fill), canvas.live_fill, vary), a);
}

fn extra_paint(i: i32, px: vec2i) -> vec4f {
    switch i {
        case 0: { return textureLoad(extra_0, px, 0); }
        case 1: { return textureLoad(extra_1, px, 0); }
        case 2: { return textureLoad(extra_2, px, 0); }
        case 3: { return textureLoad(extra_3, px, 0); }
        case 4: { return textureLoad(extra_4, px, 0); }
        default: { return textureLoad(extra_5, px, 0); }
    }
}

// The extra paint layers of one side of the coast, over what is there already.
fn layered(below: vec3f, pos: vec2f, vary: f32, on_water: f32) -> vec3f {
    var c = below;
    for (var i = 0; i < 6; i++) {
        let e = canvas.extra[i];
        if (e.x <= 0.0 || e.y != on_water) { continue; }
        c = mix(c, painted(c, extra_paint(i, vec2i(pos)), pos, vary, canvas.live_layer == f32(i) + 2.0), e.x);
    }
    return c;
}

// A distance that comes and goes along the coast. Never more than `most`.
fn uneven(most: f32, by: f32, p: vec2f, bays: f32, seed: u32) -> f32 {
    if (by <= 0.0) { return most; }
    return most * (1.0 - by * (0.5 - 0.5 * fbm(p / bays, seed, 3)));
}

// How much of a line covers a point this far from its middle.
fn line_cover(away: f32, width: f32, softness: f32) -> f32 {
    let hard = clamp((width * 0.5 - away) * canvas.ppu + 0.5, 0.0, 1.0);
    if (softness <= 0.0) { return hard; }
    let fade = max(softness * width, 1.0 / canvas.ppu);
    return smoothstep(0.0, 1.0, (width * 0.5 - away) / fade + 0.5);
}

// The beach over the ground. The ground's own light and dark spots still show through it.
fn beached(c: vec3f, p: vec2f, d: f32) -> vec3f {
    let across = uneven(canvas.shore.x, canvas.shore.z, p, 420.0, 57u);
    let share = canvas.shore.y * (1.0 - smoothstep(0.0, max(across, 1.0), d));
    if (share <= 0.0) { return c; }
    let light = vec3f(0.2126, 0.7152, 0.0722);
    let detail = clamp(dot(c, light) / max(dot(average_land(), light), 0.02), 0.6, 1.5);
    return mix(c, canvas.shore_color.rgb * mix(1.0, detail, 0.5), share);
}

fn average_land() -> vec3f {
    if (canvas.land_fill.place.w > 0.5) { return adjust(canvas.land_fill.color.rgb, canvas.land_fill); }
    return adjust(textureSampleLevel(land_tile, tile_sampler, vec2f(0.5), 20.0).rgb, canvas.land_fill);
}

@fragment
fn compose_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let px = vec2i(pos.xy);
    let p = map_pos(pos.xy);
    let d = coast_distance(pos.xy);
    let land_cover = clamp(d * canvas.ppu + 0.5, 0.0, 1.0);
    let broad = broad_noise(p);
    let over_water = variation(broad, 1.0);
    let over_land = variation(broad, 0.0);

    var water = steady(fill(water_tile, p, canvas.water_fill), canvas.water_fill, over_water);
    if (land_cover < 1.0) {
        water = painted(water, textureLoad(water_paint_tex, px, 0), pos.xy, over_water, canvas.live_layer == 1.0);
        water = layered(water, pos.xy, over_water, 1.0);
    }
    // From here on colors carry their own opacity, for transparent exports.
    var sea = mix(canvas.base_color * (1.0 - canvas.transparent), vec4f(water * over_water, 1.0), canvas.water_opacity);
    if (land_cover < 1.0) {
        let off = max(-d, 0.0);
        if (canvas.wide.w > 0.0 && canvas.glow.y > 0.0) {
            let far = max(cells(wide_tex, p * canvas.wide.x + canvas.wide.yz - 0.5), 0.0);
            let glow = 1.0 - smoothstep(0.0, 1.0, far / max(uneven(canvas.glow.x, canvas.glow.z, p, 1100.0, 58u), 1.0));
            sea = mix(sea, canvas.glow_color, glow * canvas.glow.y * canvas.land_opacity);
        }
        let shallow = pow(1.0 - clamp(off / max(canvas.shallows, 1.0), 0.0, 1.0), 2.0);
        sea = mix(sea, canvas.shallows_color, shallow * canvas.shallows_strength * canvas.land_opacity);
        for (var i = 1.0; i <= canvas.ripple_count; i += 1.0) {
            let at = canvas.ripple_gap * i * (1.0 + canvas.lines.z * (i - 1.0) * 0.5);
            let fade = 1.0 - (i - 1.0) / canvas.ripple_count;
            sea = mix(sea, canvas.ripple_color, line_cover(abs(off - at), canvas.ripple_width, canvas.lines.w) * canvas.ripple_strength * fade * canvas.land_opacity);
        }
    }

    var land = vec3f(0.0);
    if (land_cover > 0.0) {
        land = steady(fill(land_tile, p, canvas.land_fill), canvas.land_fill, over_land);
        let beach = canvas.shore.x > 0.0 && d < canvas.shore.x;
        if (beach && canvas.shore.w < 0.5) { land = beached(land, p, d); }
        land = painted(land, textureLoad(paint_tex, px, 0), pos.xy, over_land, canvas.live_layer == 0.0);
        land = layered(land, pos.xy, over_land, 0.0);
        if (beach && canvas.shore.w > 0.5) { land = beached(land, p, d); }
        land *= over_land;
        let edge = 1.0 - clamp(d / max(canvas.inner_shadow, 1.0), 0.0, 1.0);
        land *= 1.0 - edge * edge * canvas.inner_shadow_strength;
    }

    var c = mix(sea, vec4f(land, 1.0), land_cover * canvas.land_opacity);
    let outline = line_cover(abs(d), canvas.outline_width, canvas.lines.y);
    c = mix(c, canvas.outline_color, canvas.land_opacity * canvas.lines.x * outline * min(canvas.outline_width * canvas.ppu, 1.0));
    if (canvas.transparent == 0.0) { return vec4f(encode(c.rgb), 1.0); }
    if (c.a < 0.002) { return vec4f(vec3f(1.0 / 255.0), 0.0); } // all zero would mean "not drawn"
    return vec4f(encode(c.rgb / c.a), c.a);
}

@fragment
fn shrink_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let last = vec2i(textureDimensions(finer_tex)) - 1;
    let p = vec2i(pos.xy) * 2;
    return (textureLoad(finer_tex, min(p, last), 0)
        + textureLoad(finer_tex, min(p + vec2i(1, 0), last), 0)
        + textureLoad(finer_tex, min(p + vec2i(0, 1), last), 0)
        + textureLoad(finer_tex, min(p + vec2i(1, 1), last), 0)) * 0.25;
}
