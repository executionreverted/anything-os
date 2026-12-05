// The light field (design §3.3–3.4). Pass 1 renders the field at logical/6 into an Rgba16Float
// texture: R = pool light L, G = the agent pool's share of L, B = grille ripple and reply ring,
// A = the edge light's falloff (it is smooth, so the low-res texture carries it for free).
// Pass 2 composites the base gradient, the achromatic pools (ice only on the agent's share)
// and the dot grille, then the crop marks on the shell's tile grid, then the agent's edge light (the
// field's one coloured element, edge.rs), then dithers before the 8-bit store. An optional photo
// (photo.rs, dithered on the CPU to one texel per print dot) is printed in the ink over the base. Parallax shifts the
// light layer and, less, the grille and marks. Keep in step with params.rs and still.rs.

struct U {
    res: vec4f,     // logical w, h, physical px per logical px, grille on/off
    misc: vec4f,    // laminar phase, dim, ice, floor row y (< 0: whole grille)
    ripple: vec4f,  // origin x, y, seconds since start, emission window (0: none)
    ring: vec4f,    // origin x, y, ring_t 0..1, on
    pools: array<vec4f, 4>, // centre x, y, half-size x, y
    alpha: vec4f,
    grid: vec4f,    // crop marks: first mark x, y, column step, row step
    marks: vec4f,   // columns (0: none), top limit y, edit mode, focus glow
    focus: vec4f,   // focus tile rect x0, y0, x1, y1
    edge: vec4f,    // edge light colour × strength (premultiplied); w: 1 on paper (the light theme)
    shift: vec4f,   // parallax: light layer x, y, grille and marks x, y (logical px)
    scene: vec4f,   // dot modes (scene/mod.rs): cell pitch (device px), on, shape, grid angle
    ground: vec4f,  // the dot mode's own ground (rgb), w 1; w 0: the desk
}

@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var field_tex: texture_2d<f32>;
@group(0) @binding(2) var field_samp: sampler;
@group(0) @binding(3) var photo_tex: texture_2d<f32>;
// One texel per scene cell: colour, and in alpha the glyph (top two bits) and its size (0..63).
@group(0) @binding(4) var scene_tex: texture_2d<f32>;

const CELL: f32 = 6.0;
const PITCH: f32 = 24.0;
const L_MAX: f32 = 0.28;
// The open ring (scene/mod.rs `RING_R`, `RING_W`): outer radius and stroke in cells, at size 0 and
// added at size 1.
const RING_R: vec2f = vec2f(0.30, 0.19);
const RING_W: vec2f = vec2f(0.05, 0.27);
// The dark themes: a graphite room, never black.
const TOP: vec3f = vec3f(30.0, 30.0, 28.0) / 255.0;    // #1e1e1c
const BOTTOM: vec3f = vec3f(20.0, 20.0, 19.0) / 255.0; // #141413
const POOL: vec3f = vec3f(180.0) / 255.0;              // #b4b4b4
const ICE: vec3f = vec3f(148.0, 158.0, 168.0) / 255.0; // #949ea8
// Paper (the light theme): a warm sheet a touch lighter at the top, light pools lift it toward the
// raised paper, the grille and marks are printed ink, the edge light tints like ink on paper.
const PAPER_TOP: vec3f = vec3f(230.0, 228.0, 222.0) / 255.0;    // #e6e4de
const PAPER_BOTTOM: vec3f = vec3f(222.0, 219.0, 212.0) / 255.0; // #dedbd4
const PAPER_LIGHT: vec3f = vec3f(244.0, 242.0, 237.0) / 255.0;  // #f4f2ed
const PAPER_INK: vec3f = vec3f(21.0, 21.0, 19.0) / 255.0;       // #151513
// A printed grille dot is this much stronger than the light it stands for (still.rs PAPER_DOT_INK).
const PAPER_DOT_INK: f32 = 3.2;
const PAPER_AGENT: vec3f = vec3f(47.0, 91.0, 255.0) / 255.0;    // #2f5bff
const RIPPLE_WAVE: f32 = 180.0;
const RIPPLE_HZ: f32 = 0.8;
const RING_PEAK: f32 = 0.12;
const RING_K: f32 = 0.00055; // ~30 px wide
// Crop marks: the rest alpha matches the shell's former #232323 (#3a3a3a in edit mode) over the base.
const MARK_REST: f32 = 0.098;
const MARK_EDIT: f32 = 0.19;
const MARK_ARM: f32 = 3.0;
const RIPPLE_PEAK: f32 = 0.04;
// Edge light: a tight core and a wide halo per screen edge (summed, so corners bloom), nothing
// beyond EDGE_REACH.
const EDGE_CORE: f32 = 22.0;
const EDGE_HALO: f32 = 90.0;
const EDGE_REACH: f32 = 360.0;
// The backdrop photo: logical px per print dot, and the ink a dot lays down (paper, dark), as in
// photo.rs.
const PHOTO_DOT: f32 = 2.0;
const PHOTO_INK: vec2f = vec2f(0.20, 0.14);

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
            b += RIPPLE_PEAK * max(0.0, cos(6.2831853 * (d / RIPPLE_WAVE - RIPPLE_HZ * u.ripple.z))) * exp(-d / 600.0);
        }
    }
    if (u.ring.w > 0.0) {
        let d = distance(p, u.ring.xy);
        let r = u.ring.z * 1.6 * u.res.y;
        b += RING_PEAK * exp(-(d - r) * (d - r) * RING_K) * (1.0 - u.ring.z);
    }
    return b;
}

// Edge light falloff at logical point p: a core and a halo per screen edge, summed, so the corners
// bloom (0 .. ~1.4 there).
fn edge_glow(p: vec2f) -> f32 {
    let d = max(vec4f(p.x, u.res.x - p.x, p.y, u.res.y - p.y), vec4f(0.0));
    if (min(min(d.x, d.y), min(d.z, d.w)) > EDGE_REACH) {
        return 0.0;
    }
    let core = exp(-d / EDGE_CORE);
    let halo = exp(-d / EDGE_HALO);
    return 0.55 * dot(core, vec4f(1.0)) + 0.45 * dot(halo, vec4f(1.0));
}

@fragment
fn field_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = pos.xy * CELL;
    return vec4f(light(p), waves(p), edge_glow(p));
}

// Lit share of the focus tile at mark centre c: 1 on its corners and edges, 0 a cell away.
fn focus_near(c: vec2f) -> f32 {
    let q = max(max(u.focus.xy - c, c - u.focus.zw), vec2f(0.0));
    return 1.0 - smoothstep(8.0, 40.0, length(q));
}

// Crop-mark alpha at logical point p: a `+` on every gutter crossing of the shell's grid. A mark
// takes the light, the waves and the focus glow at its own centre, so it reads as one element; a
// passing wave front stretches its arms by up to 2 px, the focus tile's marks by 1 px more.
fn marks(p: vec2f, span: vec2f) -> f32 {
    let cols = u.marks.x;
    if (cols <= 0.0 || u.misc.w >= 0.0) {
        return 0.0;
    }
    let idx = floor((p - u.grid.xy) / u.grid.zw + 0.5);
    // The shell drew each bar on the px its rounded position starts.
    let c = floor(u.grid.xy + idx * u.grid.zw + 0.5) + 0.5;
    if (idx.x < 0.0 || idx.x > cols || idx.y < 0.0 || c.y - 0.5 < u.marks.y) {
        return 0.0;
    }
    let f = textureSampleLevel(field_tex, field_samp, c / span, 0.0);
    let wave = clamp(f.z / RIPPLE_PEAK, 0.0, 1.0);
    let lit = u.marks.w * focus_near(c);
    let arm = MARK_ARM + floor(2.0 * wave + 0.5) + select(0.0, 1.0, lit > 0.5);
    let d = abs(p - c);
    if (!((d.y < 0.5 && d.x < arm + 0.5) || (d.x < 0.5 && d.y < arm + 0.5))) {
        return 0.0;
    }
    let rest = select(MARK_REST, MARK_EDIT, u.marks.z > 0.5);
    return min(rest + 0.45 * min(f.x, L_MAX) + 2.0 * f.z + 0.22 * lit, 0.6);
}

// The photo's ink at logical point p: 1 on a printed dot, 0 elsewhere and without a photo.
fn photo_ink(p: vec2f) -> f32 {
    let d = vec2i(floor(p / PHOTO_DOT));
    let dims = vec2i(textureDimensions(photo_tex));
    if (any(d < vec2i(0)) || any(d >= dims)) {
        return 0.0;
    }
    return textureLoad(photo_tex, d, 0).r;
}

fn bayer4(c: vec2u) -> f32 {
    var m = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0,
                           3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    return m[(c.y % 4u) * 4u + (c.x % 4u)];
}

// A scene cell drawn over the desk (or the mode's own ground) at device pixel `pix`. A dot cell is
// drawn in the grid's shape (round, square, open ring, diamond: scene/mod.rs `Shape`), a line cell
// as a fine | / \ through the cell. A grid with an angle is turned about the screen's centre.
// still.rs `scene_px` is the same.
fn scene_dot(pix: vec2f, desk_in: vec3f) -> vec3f {
    return scene_dot_as(pix, desk_in, u32(u.scene.z + 0.5), u.scene.w != 0.0);
}

// scene_dot with the grid's shape and turn given: Lean passes them as pipeline constants, so the
// CPU rasteriser, which runs every side of a branch, runs only the one shape.
fn scene_dot_as(pix: vec2f, desk_in: vec3f, shape: u32, turned: bool) -> vec3f {
    let desk = select(desk_in, u.ground.xyz, u.ground.w > 0.5);
    let pitch = u.scene.x;
    let dims = vec2i(textureDimensions(scene_tex));
    var q = pix;
    let angle = u.scene.w;
    if (turned) {
        let d = pix - u.res.xy * u.res.z * 0.5;
        let cs = cos(angle);
        let sn = sin(angle);
        q = vec2f(cs * d.x + sn * d.y, cs * d.y - sn * d.x) + vec2f(dims) * pitch * 0.5;
    }
    let ci = vec2i(floor(q / pitch));
    if (any(ci >= dims) || any(ci < vec2i(0))) {
        return desk;
    }
    let c = textureLoad(scene_tex, ci, 0);
    let packed = u32(round(c.a * 255.0));
    let glyph = packed >> 6u;
    let size = f32(packed & 63u) / 63.0;
    let local = q - (vec2f(ci) + 0.5) * pitch;
    var cover = 0.0;
    if (glyph == 0u) {
        if (shape == 1u) {
            let r = 0.5 * pitch * size;
            cover = 1.0 - smoothstep(r - 0.5, r + 0.5, max(abs(local.x), abs(local.y)));
        } else if (shape == 2u) {
            let d = length(local);
            let outer = pitch * (RING_R.x + RING_R.y * size);
            let inner = outer - pitch * (RING_W.x + RING_W.y * size);
            cover = (1.0 - smoothstep(outer - 0.5, outer + 0.5, d)) * smoothstep(inner - 0.5, inner + 0.5, d);
        } else if (shape == 3u) {
            let r = pitch * size;
            cover = 1.0 - smoothstep(r - 0.7, r + 0.7, abs(local.x) + abs(local.y));
        } else {
            let r = 0.5 * pitch * size;
            cover = 1.0 - smoothstep(r - 0.6, r + 0.6, length(local));
        }
    } else {
        var dir = vec2f(0.0, 1.0);
        var half = 0.5 * pitch;
        if (glyph == 2u) {
            dir = vec2f(0.70710677, -0.70710677);
            half = 0.70710677 * pitch;
        } else if (glyph == 3u) {
            dir = vec2f(0.70710677, 0.70710677);
            half = 0.70710677 * pitch;
        }
        let along = abs(dot(local, dir));
        let across = abs(local.x * dir.y - local.y * dir.x);
        let w = max(0.5, 0.06 * pitch);
        cover = (1.0 - smoothstep(w - 0.5, w + 0.5, across)) * (1.0 - smoothstep(half - 0.5, half + 0.5, along)) * size;
    }
    return mix(desk, c.rgb, cover);
}

@fragment
fn composite_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = pos.xy / u.res.z;
    // Parallax: the light layer is drawn moved by shift.xy, the grille and marks by shift.zw.
    let pl = p - u.shift.xy;
    let pg = p - u.shift.zw;
    let span = vec2f(textureDimensions(field_tex)) * CELL;
    let f = textureSampleLevel(field_tex, field_samp, pl / span, 0.0);
    let l = min(f.x, L_MAX);
    let dim = u.misc.y;
    let paper = u.edge.w > 0.5;
    let ty = clamp(p.y / u.res.y, 0.0, 1.0);
    var col = mix(TOP, BOTTOM, ty);
    if (paper) {
        col = mix(PAPER_TOP, PAPER_BOTTOM, ty);
        col = mix(col, PAPER_LIGHT, clamp(dim * l * 2.2, 0.0, 1.0));
        col = mix(col, PAPER_AGENT, clamp(f.y * l * u.misc.z * 0.5, 0.0, 1.0));
    } else {
        col += dim * (l * POOL + f.y * l * u.misc.z * (ICE - POOL));
    }
    // The photo prints under the grille and the marks: ink on paper, the light dot tone in the dark.
    let ink = photo_ink(p);
    col = select(mix(col, POOL, ink * PHOTO_INK.y), mix(col, PAPER_INK, ink * PHOTO_INK.x), paper);
    // A dot mode replaces the light, the photo and the grille; the marks and the edge light stay.
    let scene_on = u.scene.y > 0.5;
    if (scene_on) {
        col = scene_dot(pos.xy, select(mix(TOP, BOTTOM, ty), mix(PAPER_TOP, PAPER_BOTTOM, ty), paper));
    }

    // Grille: each dot takes the field at its own centre, so it reads as one discrete element.
    let c = (floor(pg / PITCH) + 0.5) * PITCH;
    let fd = textureSampleLevel(field_tex, field_samp, c / span, 0.0);
    let ld = min(fd.x, L_MAX);
    var show = select(u.res.w, 0.0, scene_on);
    if (u.misc.w >= 0.0) {
        let floor_row = (floor(u.misc.w / PITCH) + 0.5) * PITCH;
        show *= select(0.0, 1.0, abs(c.y - floor_row) < 1.0);
    }
    let radius = 0.5 * (1.5 + sqrt(ld));
    let cover = 1.0 - smoothstep(radius - 0.375, radius + 0.375, distance(pg, c));
    let a = clamp((0.035 + 0.10 * ld + fd.z) * dim * show, 0.0, 1.0) * cover;
    if (paper) {
        // Printed: the dots and marks are ink, a little stronger than the light they stand for.
        col = mix(col, PAPER_INK, clamp(a * PAPER_DOT_INK, 0.0, 1.0));
        col = mix(col, PAPER_INK, clamp(marks(pg, span) * dim * 0.9, 0.0, 1.0));
        // The edge light tints like ink: multiply toward its hue.
        let e = u.edge.xyz;
        let s = max(max(e.x, e.y), e.z);
        col *= vec3f(1.0) - clamp(f.w * (vec3f(s) - e) * 1.4, vec3f(0.0), vec3f(0.6));
    } else {
        col += (vec3f(1.0) - col) * a;
        col += (vec3f(1.0) - col) * marks(pg, span) * dim;
        col += u.edge.xyz * f.w;
    }

    // ±0.5 LSB ordered dither, the same offset on every channel so grey stays grey.
    col += ((bayer4(vec2u(pos.xy)) + 0.5) / 16.0 - 0.5) / 255.0;
    return vec4f(col, 1.0);
}

// Lean (llvmpipe) dot modes (render.rs `Canvas`): the frame is kept in a canvas between frames and
// only the cells that changed are drawn again, a quad over each run of them in a row (`cell_vs`), with
// `lean_fs`: composite_fs without the light, the photo and the grille, which a dot mode replaces.
// A whole frame (`vs` + `lean_fs`) and a redrawn cell give the same pixels.
@vertex
fn cell_vs(@builtin(vertex_index) vi: u32, @location(0) run: vec3u) -> @builtin(position) vec4f {
    var corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0),
        vec2f(0.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0),
    );
    let px = (vec2f(run.xy) + corners[vi] * vec2f(f32(run.z), 1.0)) * u.scene.x;
    let size = u.res.xy * u.res.z;
    return vec4f(px.x / size.x * 2.0 - 1.0, 1.0 - px.y / size.y * 2.0, 0.0, 1.0);
}

// What a Lean pipeline draws (render.rs `LeanKey`): the crop marks, the edge light, the grid's shape
// and whether it is turned. Constant per pipeline, so llvmpipe compiles only what is on.
override LEAN_MARKS: bool = true;
override LEAN_EDGE: bool = true;
override LEAN_SHAPE: u32 = 0u;
override LEAN_TURNED: bool = false;

// The crop marks over a dot mode on Lean: as `marks`, at their rest shade and the focus glow; the
// light and the waves they would take from the field are under the dot mode, so they are not read.
fn lean_marks(p: vec2f) -> f32 {
    let cols = u.marks.x;
    if (cols <= 0.0 || u.misc.w >= 0.0) {
        return 0.0;
    }
    let idx = floor((p - u.grid.xy) / u.grid.zw + 0.5);
    let c = floor(u.grid.xy + idx * u.grid.zw + 0.5) + 0.5;
    if (idx.x < 0.0 || idx.x > cols || idx.y < 0.0 || c.y - 0.5 < u.marks.y) {
        return 0.0;
    }
    let lit = u.marks.w * focus_near(c);
    let arm = MARK_ARM + select(0.0, 1.0, lit > 0.5);
    let d = abs(p - c);
    if (!((d.y < 0.5 && d.x < arm + 0.5) || (d.x < 0.5 && d.y < arm + 0.5))) {
        return 0.0;
    }
    let rest = select(MARK_REST, MARK_EDIT, u.marks.z > 0.5);
    return min(rest + 0.22 * lit, 0.6);
}

// bayer4 without the table, which llvmpipe indexes slowly.
fn bayer4_bits(c: vec2u) -> f32 {
    let x = c.x & 3u;
    let y = c.y & 3u;
    let xy = x ^ y;
    return f32(((xy & 1u) << 3u) | ((y & 1u) << 2u) | (xy & 2u) | ((y & 2u) >> 1u));
}

@fragment
fn lean_fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = pos.xy / u.res.z;
    let pg = p - u.shift.zw;
    let paper = u.edge.w > 0.5;
    let ty = clamp(p.y / u.res.y, 0.0, 1.0);
    var col = scene_dot_as(pos.xy, select(mix(TOP, BOTTOM, ty), mix(PAPER_TOP, PAPER_BOTTOM, ty), paper), LEAN_SHAPE, LEAN_TURNED);
    var m = 0.0;
    if (LEAN_MARKS) {
        m = lean_marks(pg) * u.misc.y;
    }
    var glow = 0.0;
    if (LEAN_EDGE) {
        let span = vec2f(textureDimensions(field_tex)) * CELL;
        glow = textureSampleLevel(field_tex, field_samp, (p - u.shift.xy) / span, 0.0).w;
    }
    if (paper) {
        col = mix(col, PAPER_INK, clamp(m * 0.9, 0.0, 1.0));
        let e = u.edge.xyz;
        let s = max(max(e.x, e.y), e.z);
        col *= vec3f(1.0) - clamp(glow * (vec3f(s) - e) * 1.4, vec3f(0.0), vec3f(0.6));
    } else {
        col += (vec3f(1.0) - col) * m;
        col += u.edge.xyz * glow;
    }
    col += ((bayer4_bits(vec2u(pos.xy)) + 0.5) / 16.0 - 0.5) / 255.0;
    return vec4f(col, 1.0);
}
