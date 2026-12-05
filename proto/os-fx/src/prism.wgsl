// The prism transition (prism.rs has the description and the CPU reference; keep them in step).
// One full-screen triangle over the element: binding 1 is the content before, binding 2 after (the
// same texture for a pulse). Inputs are read with textureLoad and filtered by hand, the way the
// CPU reference does, so both give the same frames.

struct U {
    size: vec4f,     // w, h (px), scale, t
    a: vec4f,        // origin x, y (fraction), intensity, release
    charge: vec4f,   // radius, rise, energy, floor
    b: vec4f,        // charge softness, pull, pull_in, spring decay
    wave: vec4f,     // spring rate, ripple, ripple length, ripple speed
    ring: vec4f,     // chroma, ring v, ring acc, band
    swap: vec4f,     // ring energy, hole, swap lag, swap width
    tail: vec4f,     // reveal, tail at, tail, edge energy
    edge: vec4f,     // edge width, edge at, edge hold, edge decay
    dither: vec4f,   // cell, levels, src, mix_e
    dots: vec4f,     // dot, gap, palette depth weight, palette x weight
    pal: array<vec4f, 5>,
}

@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var tex_a: texture_2d<f32>;
@group(0) @binding(2) var tex_b: texture_2d<f32>;

const TAU: f32 = 6.2831855;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}

fn sample_rgb(t: texture_2d<f32>, p: vec2f) -> vec3f {
    let dims = vec2f(textureDimensions(t));
    let q = clamp(p, vec2f(0.0), dims - 1.0);
    let f0 = floor(q);
    let f = q - f0;
    let i0 = vec2i(f0);
    let i1 = min(i0 + 1, vec2i(dims) - 1);
    let a = textureLoad(t, i0, 0).rgb * 255.0;
    let b = textureLoad(t, vec2i(i1.x, i0.y), 0).rgb * 255.0;
    let c = textureLoad(t, vec2i(i0.x, i1.y), 0).rgb * 255.0;
    let d = textureLoad(t, i1, 0).rgb * 255.0;
    let top = a + (b - a) * f.x;
    let bot = c + (d - c) * f.x;
    return (top + (bot - top) * f.y) / 255.0;
}

fn bayer4(c: vec2i) -> f32 {
    var m = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0,
                           3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    let x = ((c.x % 4) + 4) % 4;
    let y = ((c.y % 4) + 4) % 4;
    return (m[y * 4 + x] + 0.5) / 16.0;
}

fn palette(v: f32) -> vec3f {
    let x = clamp(v, 0.0, 1.0) * 4.0;
    let i = min(u32(floor(x)), 3u);
    let f = x - f32(i);
    return mix(u.pal[i].rgb, u.pal[i + 1u].rgb, f);
}

struct Curves {
    rc: f32,
    pull: f32,
    ripple_env: f32,
    front: f32,
    released: bool,
}

fn curves(t: f32) -> Curves {
    var c: Curves;
    let s = u.size.z;
    var rise = 1.0;
    if (u.charge.y > 0.0) {
        rise = clamp(t / u.charge.y, 0.0, 1.0);
    }
    c.rc = u.charge.x * s * (1.0 - (1.0 - rise) * (1.0 - rise));
    let amp = u.b.y * s * u.a.z;
    let release = u.a.w;
    if (t < release) {
        c.pull = amp * smoothstep(u.b.z, release, t);
    } else {
        let v = t - release;
        c.pull = amp * exp(-v / max(u.b.w, 1e-4)) * cos(v * u.wave.x);
    }
    c.ripple_env = min(u.a.z, 1.0);
    if (amp > 0.0) {
        c.ripple_env = abs(c.pull / amp);
    }
    c.released = t >= release;
    let v = t - release;
    c.front = c.rc + u.ring.y * s * v + 0.5 * u.ring.z * s * v * v;
    return c;
}

fn sstep(e0: f32, e1: f32, x: f32) -> f32 {
    // smoothstep that also takes e0 > e1 (WGSL leaves that undefined), as prism.rs `smooth`.
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn source(c: Curves, t: f32, p: vec2f, o: vec2f) -> vec3f {
    let s = u.size.z;
    let dv = o - p;
    let d = length(dv);
    let dir = dv / max(d, 1.0);
    let rip = u.wave.y * s * u.a.z * c.ripple_env * sin(d / (u.wave.z * s) * TAU - t * u.wave.w);
    var gone = 0.0;
    var reveal = 0.0;
    if (c.released) {
        let bh = c.front - d;
        if (u.swap.y > 0.0) {
            gone = sstep(0.0, u.swap.y * s, bh);
        }
        var swap = 1.0;
        if (u.swap.z + u.swap.w > 0.0) {
            swap = sstep(u.swap.z * s, (u.swap.z + u.swap.w) * s, bh);
        }
        let late = sstep(0.0, 0.35, t - u.a.w - u.tail.x);
        reveal = max(swap, late);
    }
    let k = vec3f(1.0 + u.ring.x, 1.0, 1.0 - u.ring.x);
    var out: vec3f;
    for (var ch = 0; ch < 3; ch++) {
        let mag = (c.pull + rip) * k[ch];
        let q = p - dir * mag;
        let old = sample_rgb(tex_a, q)[ch];
        let after = sample_rgb(tex_b, q)[ch];
        out[ch] = old * (1.0 - gone) * (1.0 - reveal) + after * reveal;
    }
    return out;
}

@fragment
fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let t = u.size.w;
    let s = u.size.z;
    let w = u.size.x;
    let h = u.size.y;
    let o = vec2f(u.a.x * w, u.a.y * h);
    let p = floor(pos.xy);
    let c = curves(t);
    let alpha = textureLoad(tex_a, vec2i(p), 0).a;
    let src = source(c, t, p, o);

    let cell = u.dither.x * s;
    let ci = floor(p / cell);
    let pc = (ci + 0.5) * cell;
    let dcell = length(pc - o);
    let rc = c.rc;
    let near = clamp(1.0 - dcell / max(rc, 1.0), 0.0, 1.0);
    var e_charge = u.charge.z * sstep(rc + u.b.x * s, rc - 30.0 * s, dcell) * sstep(0.0, 0.08, t)
        * (u.charge.w + (1.0 - u.charge.w) * near);
    var behind = rc - dcell;
    var e_ring = 0.0;
    if (c.released) {
        behind = c.front - dcell;
        e_ring = sstep(-40.0 * s, 10.0 * s, behind) * exp(-max(behind, 0.0) / (u.ring.w * s)) * sstep(0.0, 0.08, t - u.a.w);
        if (u.a.w > 0.0) {
            e_charge *= exp(-(t - u.a.w) / 0.08);
        }
    }
    let sdf = min(min(pc.x, pc.y), min(w - pc.x, h - pc.y));
    let e_edge = u.tail.w * exp(-sdf / (u.edge.x * s)) * sstep(u.edge.y, u.edge.y + 0.3, t)
        * exp(-max(t - u.edge.z, 0.0) / max(u.edge.w, 1e-4));
    let tail = exp(-max(t - u.a.w - u.tail.y, 0.0) / max(u.tail.z, 1e-4));
    let e = clamp((e_charge + e_ring * u.swap.x) * tail + e_edge, 0.0, 1.2) * u.a.z;
    if (e <= 0.0) {
        return vec4f(src, alpha);
    }
    let pv = u.dots.z * clamp(max(behind, 0.0) / (2.0 * u.ring.w * s), 0.0, 1.0) + u.dots.w * pc.x / w;
    let col = palette(pv);
    let base = source(c, t, pc, o);
    let lum = dot(base, vec3f(0.2126, 0.7152, 0.0722));
    let xin = clamp(lum * u.dither.z + e, 0.0, 1.0);
    let th = bayer4(vec2i(ci));
    let q = clamp(floor(xin * u.dither.y + th) / u.dither.y, 0.0, 1.0);
    let wgt = e / (e + lum + 1e-3);
    let hue = base * (1.0 - wgt) + col * wgt;
    let peak = max(max(max(hue.r, hue.g), hue.b), 1e-3);
    let f = max(abs(p.x - pc.x), abs(p.y - pc.y)) / cell;
    let m = sstep(u.dots.x + 0.06, u.dots.x - 0.04, f);
    let shown = sstep(0.0, u.dither.w, e);
    let dotc = hue / peak * q;
    let dotted = dotc * m + src * (1.0 - m) * u.dots.y;
    return vec4f(clamp(src * (1.0 - shown) + dotted * shown, vec3f(0.0), vec3f(1.0)), alpha);
}
