// The heartbeat (heartbeat.rs): one instanced quad per dot, farthest first. The vertex stage lifts
// and projects the dot; the fragment stage draws an anti-aliased disc, premultiplied, over the desk
// cleared by the pass (or drawn with its hole by desk_fs during the saver's outro). The constants mirror heartbeat.rs (a test keeps them equal).

struct H {
    view: vec4f,   // target w, h (px), px per pitch, beat time (s)
    grid: vec4f,   // dots per side, fade, dots, unused
    bg: vec4f,
    off: vec4f,
    ink: vec4f,
    peak: vec4f,
    outro: vec4f,  // wake point x, y (px), outro time (s; < 0: none), reach (px)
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
const OUTRO_SWEEP: f32 = 0.5;
const OUTRO_DROP: f32 = 0.08;
const OUTRO_LAG: f32 = 0.02;
const OUTRO_EDGE: f32 = 0.07;
const OUTRO_KICK: f32 = 1.0;
const PI: f32 = 3.14159265;

fn drop_start(d: f32) -> f32 {
    return clamp(d / max(u.outro.w, 1.0), 0.0, 1.0) * OUTRO_SWEEP;
}

// A dot's outro: (alpha, size, kick), as heartbeat.rs dot_outro.
fn dot_outro(d: f32) -> vec3f {
    let v = (u.outro.z - drop_start(d)) / OUTRO_DROP;
    if (v <= 0.0) {
        return vec3f(1.0, 1.0, 0.0);
    }
    if (v >= 1.0) {
        return vec3f(0.0);
    }
    return vec3f(1.0 - smoothstep(0.0, 1.0, v), 1.0 - v * v, sin(v * PI));
}

fn hole_alpha(d: f32) -> f32 {
    return 1.0 - smoothstep(0.0, 1.0, (u.outro.z - drop_start(d) - OUTRO_DROP - OUTRO_LAG) / OUTRO_EDGE);
}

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
    let size = u.view.xy;
    let p = u.view.z;
    var lift = wave(r, u.view.w);
    var o = vec3f(1.0, 1.0, 0.0);
    if (u.outro.z >= 0.0) {
        o = dot_outro(distance(size * 0.5 + project(x, z, 0.0) * p, u.outro.xy));
        lift += o.z * OUTRO_KICK;
    }
    let s = project(x, z, lift * LIFT);
    let at = size * 0.5 + s * p;
    let e = (at / size - 0.5) * 2.0;
    let vis = 1.0 - smoothstep(VIGNETTE.x, VIGNETTE.y, length(e));
    let l = min(lift, 1.0);
    var col = mix(u.off.rgb, u.ink.rgb, BASE + (1.0 - BASE) * l);
    col = mix(col, u.peak.rgb, PEAK_MIX * smoothstep(PEAK_FROM, 1.0, lift));
    let radius = p * DOT * (1.0 + SWELL * l) * o.y;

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
    let alpha = vis * u.grid.z * o.x;
    if (alpha <= 0.002) {
        out.pos = vec4f(-2.0, -2.0, 0.0, 1.0);
    }
    out.local = local;
    out.radius = radius;
    out.col = col;
    out.alpha = alpha;
    return out;
}

@fragment
fn fs(v: V) -> @location(0) vec4f {
    let cover = (1.0 - smoothstep(v.radius - 0.6, v.radius + 0.6, length(v.local))) * v.alpha;
    if (cover <= 0.0) {
        discard;
    }
    // Premultiplied "over" (blend One, OneMinusSrcAlpha) for colour and alpha: a dot over the
    // outro's opened desk is composited over the desktop, not added to nothing.
    let c = cover * u.grid.y;
    return vec4f(v.col * c, c);
}

// The outro's desk: a full-screen triangle, the desk premultiplied by its alpha, open (clear) behind the
// wave front (heartbeat.rs hole_alpha). Drawn without blending, after a clear to transparent.
@vertex
fn desk_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}

@fragment
fn desk_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let a = hole_alpha(distance(pos.xy, u.outro.xy)) * u.grid.y;
    return vec4f(u.bg.rgb * a, a);
}
