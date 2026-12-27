// Shared by every shader.

struct Fill {
    place: vec4f, // map units per repeat, cosine and sine of the rotation, 1 for a plain color
    shift: vec4f, // offset x and y, hue in radians, saturation
    tone: vec4f,  // brightness, contrast, 1 if any color is adjusted, 1 to hide repeats
    color: vec4f, // linear
}

// ---- noise: whole-number hashing, so every graphics card agrees ----

fn hash(cell: vec2i, seed: u32) -> f32 {
    var v = bitcast<vec2u>(cell) * vec2u(1664525u, 22695477u) + vec2u(seed * 2654435769u, seed ^ 1013904223u);
    v.x += v.y * 1664525u;
    v.y += v.x * 1664525u;
    v = v ^ (v >> vec2u(16u));
    v.x += v.y * 1664525u;
    return f32((v.x ^ (v.x >> 15u)) & 0xffffffu) / 16777215.0;
}

fn value_noise(p: vec2f, seed: u32) -> f32 {
    let c = floor(p);
    let f = p - c;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let i = vec2i(c);
    return mix(
        mix(hash(i, seed), hash(i + vec2i(1, 0), seed), u.x),
        mix(hash(i + vec2i(0, 1), seed), hash(i + vec2i(1, 1), seed), u.x),
        u.y) * 2.0 - 1.0;
}

fn fbm(p: vec2f, seed: u32, octaves: i32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var q = p;
    for (var i = 0; i < octaves; i++) {
        sum += value_noise(q, seed + u32(i) * 101u) * amp;
        q = vec2f(q.x * 1.62 - q.y * 1.21, q.x * 1.21 + q.y * 1.62);
        amp *= 0.52;
    }
    return clamp(sum * 1.25, -1.0, 1.0);
}

fn adjust(linear: vec3f, f: Fill) -> vec3f {
    if (f.tone.z == 0.0) { return linear; }
    var c = pow(max(linear, vec3f(0.0)), vec3f(1.0 / 2.2)); // adjusted as people see it
    let grey_axis = vec3f(0.57735027);
    let cos_hue = cos(f.shift.z);
    c = c * cos_hue + cross(grey_axis, c) * sin(f.shift.z) + grey_axis * dot(grey_axis, c) * (1.0 - cos_hue);
    c = mix(vec3f(dot(c, vec3f(0.299, 0.587, 0.114))), c, 1.0 + f.shift.w);
    c = (c - 0.5) * (1.0 + f.tone.y * select(1.0, 2.0, f.tone.y > 0.0)) + 0.5;
    c *= 1.0 + f.tone.x;
    return pow(clamp(c, vec3f(0.0), vec3f(1.0)), vec3f(2.2));
}

// ---- laying a texture without a visible repeat ----
//
// The plane is split into triangles. Each corner has its own randomly chosen part of the texture,
// and the three around a point are blended. Nothing is turned, so waves keep their direction.

struct Patches {
    at: array<vec2f, 3>, // where to read the texture
    share: vec3f,        // how much of each, adding up to 1
}

const PATCHES = 1.6; // patches across one repeat of the texture

fn patches(uv: vec2f) -> Patches {
    let q = uv * PATCHES;
    let skewed = vec2f(q.x - q.y * 0.57735027, q.y * 1.15470054);
    let cell = floor(skewed);
    let f = skewed - cell;
    let upper = f.x + f.y > 1.0;
    let i = vec2i(cell);
    let a = select(i, i + vec2i(1, 1), upper);
    let b = i + vec2i(1, 0);
    let c = i + vec2i(0, 1);
    let near = select(vec3f(1.0 - f.x - f.y, f.x, f.y), vec3f(f.x + f.y - 1.0, 1.0 - f.y, 1.0 - f.x), upper);
    let sharp = near * near * near;
    var o: Patches;
    o.at = array<vec2f, 3>(uv + spot(a), uv + spot(b), uv + spot(c));
    o.share = sharp / (sharp.x + sharp.y + sharp.z);
    return o;
}

fn spot(corner: vec2i) -> vec2f { return vec2f(hash(corner, 7001u), hash(corner, 7002u)); }

// Averaging flattens a texture. Measured from its average color, this puts the contrast back.
fn blend_patches(a: vec3f, b: vec3f, c: vec3f, share: vec3f, average: vec3f) -> vec3f {
    let mixed = a * share.x + b * share.y + c * share.z;
    return max(average + (mixed - average) / length(share), vec3f(0.0));
}

fn encode(c: vec3f) -> vec3f {
    let x = clamp(c, vec3f(0.0), vec3f(1.0));
    return select(1.055 * pow(x, vec3f(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3f(0.0031308));
}

fn decode(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}
