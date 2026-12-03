// The light field (design §3.3–3.4). Pass 1 renders the field at logical/6 into an Rgba16Float
// texture: R = pool light L, G = the agent pool's share of L, B = grille ripple and reply ring.
// Pass 2 composites the base gradient, the achromatic pools (ice only on the agent's share)
// and the dot grille, then dithers before the 8-bit store. Keep in step with params.rs.

struct U {
    res: vec4f,     // logical w, h, physical px per logical px, grille on/off
    misc: vec4f,    // laminar phase, dim, ice, floor row y (< 0: whole grille)
    ripple: vec4f,  // origin x, y, seconds since start, emission window (0: none)
    ring: vec4f,    // origin x, y, ring_t 0..1, on
    pools: array<vec4f, 4>, // centre x, y, half-size x, y
    alpha: vec4f,
}

@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var field_tex: texture_2d<f32>;
@group(0) @binding(2) var field_samp: sampler;

const CELL: f32 = 6.0;
const PITCH: f32 = 24.0;
const L_MAX: f32 = 0.28;
const TOP: vec3f = vec3f(11.0, 12.0, 14.0) / 255.0;    // #0b0c0e
const BOTTOM: vec3f = vec3f(4.0, 4.0, 5.0) / 255.0;    // #040405
const POOL: vec3f = vec3f(180.0) / 255.0;              // #b4b4b4
const ICE: vec3f = vec3f(148.0, 158.0, 168.0) / 255.0; // #949ea8
const RIPPLE_WAVE: f32 = 180.0;
const RIPPLE_HZ: f32 = 0.8;
const RING_PEAK: f32 = 0.12;
const RING_K: f32 = 0.00055; // ~30 px wide

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}

fn hash(p: vec2f) -> f32 {
    return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.547);
}

fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = p - i;
    let w = f * f * (3.0 - 2.0 * f);
    let a = hash(i);
    let b = hash(i + vec2f(1.0, 0.0));
    let c = hash(i + vec2f(0.0, 1.0));
    let d = hash(i + vec2f(1.0, 1.0));
    return a + (b - a) * w.x + (c - a) * w.y + (a - b - c + d) * w.x * w.y;
}

fn fbm2(p: vec2f) -> f32 {
    return 0.65 * noise(p) + 0.35 * noise(p * 2.03 + vec2f(7.1, 3.4));
}

// (L, P4 share of L) at logical point p: four anisotropic Gaussians and one laminar term.
fn light(p: vec2f) -> vec2f {
    var l = 0.0;
    var p4 = 0.0;
    for (var i = 0; i < 4; i++) {
        let d = (p - u.pools[i].xy) / u.pools[i].zw;
        let g = u.alpha[i] * exp(-dot(d, d));
        l += g;
        if (i == 3) {
            p4 = g;
        }
    }
    let t = u.misc.x;
    let uv = p / u.res.y;
    let warp = 0.6 * (vec2f(noise(uv * 0.7 + vec2f(t * 0.013, 0.0)),
                            noise(uv * 0.7 + vec2f(5.2, t * 0.011))) - 0.5);
    let m = 1.0 + 0.12 * (fbm2(uv * 1.1 + warp + vec2f(t * 0.007, 0.0)) - 0.5);
    let share = select(0.0, p4 / l, l > 1e-5);
    return vec2f(l * m, share);
}

// Grille brightening: the thinking/tool wave train and the reply ring.
fn waves(p: vec2f) -> f32 {
    var b = 0.0;
    if (u.ripple.w > 0.0) {
        let d = distance(p, u.ripple.xy);
        // Only fronts emitted inside the window exist: three for thinking, one per tool call.
        let emitted = u.ripple.z - d / (RIPPLE_WAVE * RIPPLE_HZ);
        if (emitted >= 0.0 && emitted < u.ripple.w) {
            b += 0.04 * max(0.0, cos(6.2831853 * (d / RIPPLE_WAVE - RIPPLE_HZ * u.ripple.z))) * exp(-d / 600.0);
        }
    }
    if (u.ring.w > 0.0) {
        let d = distance(p, u.ring.xy);
        let r = u.ring.z * 1.6 * u.res.y;
        b += RING_PEAK * exp(-(d - r) * (d - r) * RING_K) * (1.0 - u.ring.z);
    }
    return b;
}

@fragment
fn field_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = pos.xy * CELL;
    return vec4f(light(p), waves(p), 1.0);
}

fn bayer4(c: vec2u) -> f32 {
    var m = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0,
                           3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    return m[(c.y % 4u) * 4u + (c.x % 4u)];
}

@fragment
fn composite_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = pos.xy / u.res.z;
    let span = vec2f(textureDimensions(field_tex)) * CELL;
    let f = textureSampleLevel(field_tex, field_samp, p / span, 0.0);
    let l = min(f.x, L_MAX);
    let dim = u.misc.y;
    var col = mix(TOP, BOTTOM, clamp(p.y / u.res.y, 0.0, 1.0));
    col += dim * (l * POOL + f.y * l * u.misc.z * (ICE - POOL));

    // Grille: each dot takes the field at its own centre, so it reads as one discrete element.
    let c = (floor(p / PITCH) + 0.5) * PITCH;
    let fd = textureSampleLevel(field_tex, field_samp, c / span, 0.0);
    let ld = min(fd.x, L_MAX);
    var show = u.res.w;
    if (u.misc.w >= 0.0) {
        let floor_row = (floor(u.misc.w / PITCH) + 0.5) * PITCH;
        show *= select(0.0, 1.0, abs(c.y - floor_row) < 1.0);
    }
    let radius = 0.5 * (1.5 + sqrt(ld));
    let cover = 1.0 - smoothstep(radius - 0.375, radius + 0.375, distance(p, c));
    let a = clamp((0.035 + 0.10 * ld + fd.z) * dim * show, 0.0, 1.0) * cover;
    col += (vec3f(1.0) - col) * a;

    // ±0.5 LSB ordered dither, the same offset on every channel so grey stays grey.
    col += ((bayer4(vec2u(pos.xy)) + 0.5) / 16.0 - 0.5) / 255.0;
    return vec4f(col, 1.0);
}
