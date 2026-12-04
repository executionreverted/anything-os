// The heartbeat (heartbeat.rs): one instanced quad per dot, farthest first. The vertex stage lifts
// and projects the dot; the fragment stage draws an anti-aliased disc, premultiplied, over the desk
// cleared by the pass. The constants mirror heartbeat.rs (a test keeps them equal).

struct H {
    view: vec4f,   // target w, h (px), px per pitch, beat time (s)
    grid: vec4f,   // dots per side, fade, dots, unused
    bg: vec4f,
    off: vec4f,
    ink: vec4f,
    peak: vec4f,
}

@group(0) @binding(0) var<uniform> u: H;

const PERIOD: f32 = 1.6;
const DUB_DELAY: f32 = 0.28;
const DUB_GAIN: f32 = 0.6;
const ATTACK: f32 = 0.09;
const SPEED: f32 = 10.0;
const REACH: f32 = 16.0;
const LIFT: f32 = 2.2;
const YAW: f32 = 0.7853982;
const ELEVATION: f32 = 0.5235988;
const DOT: f32 = 0.15;
const SWELL: f32 = 0.45;
const BASE: f32 = 0.22;
const PEAK_FROM: f32 = 0.72;
const PEAK_MIX: f32 = 0.55;
const VIGNETTE: vec2f = vec2f(0.55, 1.05);

fn pulse(t: f32) -> f32 {
    if (t <= 0.0) {
        return 0.0;
    }
    let x = t / ATTACK;
    return x * exp(1.0 - x);
}

fn beat(t: f32) -> f32 {
    let p = t - floor(t / PERIOD) * PERIOD;
    return pulse(p) + DUB_GAIN * pulse(p - DUB_DELAY);
}

fn wave(r: f32, t: f32) -> f32 {
    return beat(t - r / SPEED) * exp(-r / REACH);
}

fn project(x: f32, z: f32, y: f32) -> vec2f {
    let s = sin(YAW);
    let c = cos(YAW);
    let across = x * c - z * s;
    let depth = x * s + z * c;
    return vec2f(across, -depth * sin(ELEVATION) - y * cos(ELEVATION));
}

struct V {
    @builtin(position) pos: vec4f,
    @location(0) local: vec2f,     // px from the dot's centre
    @location(1) radius: f32,
    @location(2) col: vec3f,
    @location(3) alpha: f32,
}

@vertex
fn vs(@builtin(vertex_index) vi: u32, @builtin(instance_index) k: u32) -> V {
    let n = u32(u.grid.x);
    let i = n - 1u - k % n;
    let j = n - 1u - k / n;
    let c = (f32(n) - 1.0) * 0.5;
    let x = f32(i) - c;
    let z = f32(j) - c;
    let r = sqrt(x * x + z * z);
    let lift = wave(r, u.view.w);
    let s = project(x, z, lift * LIFT);
    let size = u.view.xy;
    let p = u.view.z;
    let at = size * 0.5 + s * p;
    let e = (at / size - 0.5) * 2.0;
    let vis = 1.0 - smoothstep(VIGNETTE.x, VIGNETTE.y, length(e));
    let l = min(lift, 1.0);
    var col = mix(u.off.rgb, u.ink.rgb, BASE + (1.0 - BASE) * l);
    col = mix(col, u.peak.rgb, PEAK_MIX * smoothstep(PEAK_FROM, 1.0, lift));
    let radius = p * DOT * (1.0 + SWELL * l);

    // Two triangles covering the disc and its anti-aliased rim.
    var corners = array<vec2f, 6>(
        vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
        vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
    );
    let local = corners[vi] * (radius + 1.0);
    let px = at + local;
    var out: V;
    out.pos = vec4f(px.x / size.x * 2.0 - 1.0, 1.0 - px.y / size.y * 2.0, 0.0, 1.0);
    // A dot fully outside the vignette collapses to a point off screen: no fragments.
    if (vis * u.grid.z <= 0.002) {
        out.pos = vec4f(-2.0, -2.0, 0.0, 1.0);
    }
    out.local = local;
    out.radius = radius;
    out.col = col;
    out.alpha = vis * u.grid.z;
    return out;
}

@fragment
fn fs(v: V) -> @location(0) vec4f {
    let cover = (1.0 - smoothstep(v.radius - 0.6, v.radius + 0.6, length(v.local))) * v.alpha;
    if (cover <= 0.0) {
        discard;
    }
    // Premultiplied "over" (blend One, OneMinusSrcAlpha), alpha kept at the pass's fade.
    return vec4f(v.col * cover * u.grid.y, cover);
}
