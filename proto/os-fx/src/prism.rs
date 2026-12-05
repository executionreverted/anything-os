//! The prism transition: a press charges the element (its content is pulled toward the origin, each
//! colour channel by a different amount, so the edges split into red, green and blue; a sparse
//! ordered dither rises around the origin), then releases: a ring of coloured dots runs out from the
//! origin, the old content goes dark behind it and the new content comes up through the dots, and a
//! dotted outline lingers on the element's edge before everything settles.
//!
//! Reconstructed frame by frame from the owner's reference clip (`os-fx match`, the report in the
//! commit). The order per pixel:
//!
//! 1. **Wave.** The sample point moves away from the origin by the pull `A(t)` plus a ripple
//!    `rip·sin(2π·d/λ − ω·t)`: content seems drawn in toward the origin and undulates as rings.
//!    `A` eases in over the charge, then springs back (damped cosine) at the release.
//! 2. **Channel split.** Red samples `1 + chroma` times that offset, green 1, blue `1 − chroma`, so
//!    the split always lies along the line to the origin (red outermost).
//! 3. **Swap.** Behind the ring front the old content darkens (`hole`), and the new content fades in
//!    `swap` px behind the front (or after `reveal` s).
//! 4. **Dither energy** per cell (`cell` px, fixed in element space): the charge disc, the ring (a
//!    sharp front with an exponential tail `band` px long), the lingering edge outline; all fade
//!    with the tail.
//! 5. **Ordered dither.** The cell's source colour (sampled at the cell centre) gives a luminance;
//!    `luminance·src + energy` is quantised to `levels` with the Bayer 4 × 4 threshold. The hue is
//!    the source's where it is bright, the palette's where the energy dominates; the palette runs
//!    along the depth behind the front and across x.
//! 6. **Dots.** Each cell is drawn as a square dot (`dot` of the cell), the gaps darkened to `gap`,
//!    mixed over the wave-split source by the energy.
//!
//! `prism.wgsl` is the same maths per fragment; `render` is the CPU reference (tests, llvmpipe and a
//! fallback). Both read the inputs with the same bilinear filter, so they agree to the LSB except
//! where a float lands exactly on a dither threshold.

use crate::color::{bayer4, hex};

/// Every knob of the effect. Lengths are logical px (multiplied by `scale`), times are seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Prism {
    /// Device px per logical px.
    pub scale: f32,
    /// The origin as a fraction of the element (may lie outside it).
    pub origin: [f32; 2],
    /// Master strength of the energy and the wave (0 turns the effect off).
    pub intensity: f32,
    /// Loop period in seconds (0: a one-shot).
    pub period: f32,
    /// The effect is over after this many seconds (one-shot).
    pub length: f32,
    /// Charge: the release time, the disc's radius and rise time, its energy, the share of that
    /// energy at the disc's rim, and the rim's softness.
    pub release: f32,
    pub charge_r: f32,
    pub charge_rise: f32,
    pub charge_e: f32,
    pub charge_floor: f32,
    pub charge_soft: f32,
    /// Wave: the pull's amplitude, its ease-in start, the release spring (decay s, angular rate),
    /// and the ripple (amplitude, wavelength, angular speed).
    pub pull: f32,
    pub pull_in: f32,
    pub spring_decay: f32,
    pub spring_rate: f32,
    pub ripple: f32,
    pub ripple_len: f32,
    pub ripple_speed: f32,
    /// Channel split: red takes 1 + chroma of the offset, blue 1 − chroma.
    pub chroma: f32,
    /// Ring: start speed (px/s), acceleration (px/s²), tail length, energy.
    pub ring_v: f32,
    pub ring_acc: f32,
    pub band: f32,
    pub ring_e: f32,
    /// Swap: the old content's fade width behind the front, the new content's lag and fade width,
    /// and the time after the release when the new content is fully in regardless.
    pub hole: f32,
    pub swap_lag: f32,
    pub swap_w: f32,
    pub reveal: f32,
    /// The tail: starts this long after the release, decays with this time constant.
    pub tail_at: f32,
    pub tail: f32,
    /// The edge outline: energy, width, when it comes in, holds until, and its decay.
    pub edge_e: f32,
    pub edge_w: f32,
    pub edge_at: f32,
    pub edge_hold: f32,
    pub edge_decay: f32,
    /// Dither: cell size, quantisation levels, source weight, energy for full dot cover, dot size
    /// (fraction of the cell), gap brightness.
    pub cell: f32,
    pub levels: f32,
    pub src: f32,
    pub mix_e: f32,
    pub dot: f32,
    pub gap: f32,
    /// Palette coordinate: weight of the depth behind the front, weight of x.
    pub pal_depth: f32,
    pub pal_x: f32,
    /// Five palette stops, sRGB 0..1, from the front's leading colour to the deepest.
    pub palette: [[f32; 3]; 5],
}

/// The presets: the reference clip, and what the OS would use it for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// The reference clip's left card, 1:1 (in the clip's px: scale 1.923).
    Clip,
    /// A window or tile just took the focus: one quick ring of the agent colour, no swap.
    Focus,
    /// The agent is speaking: soft rings keep leaving the bottom edge, a slight split, looping.
    Speaking,
    /// Something failed: a short, hard red split and a fast ring.
    Error,
    /// A notification arrives: the ring runs in from the top right and brings the new content.
    Arrival,
}

impl Preset {
    pub const ALL: [Preset; 5] = [Preset::Clip, Preset::Focus, Preset::Speaking, Preset::Error, Preset::Arrival];

    pub fn key(self) -> &'static str {
        match self {
            Preset::Clip => "clip",
            Preset::Focus => "focus",
            Preset::Speaking => "speaking",
            Preset::Error => "error",
            Preset::Arrival => "arrival",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == s.trim())
    }
}

/// The agent blue of the dark themes and the alarm red (os-ui style tokens).
const AGENT: u32 = 0x5C83FF;

impl Prism {
    /// The reference clip's left card, in its own px (a 2× capture scaled to 1920 wide: 4 logical
    /// px per cell are 7.69 px there). Fitted by `os-fx match`.
    pub fn clip() -> Self {
        Self {
            scale: 1.923,
            origin: [0.5, 1.0117],
            intensity: 1.0,
            period: 0.0,
            length: 2.2,
            release: 0.533,
            charge_r: 228.8,
            charge_rise: 0.42,
            charge_e: 0.53,
            charge_floor: 0.30,
            charge_soft: 36.4,
            pull: 20.9,
            pull_in: 0.06,
            spring_decay: 0.06,
            spring_rate: 22.0,
            ripple: 2.6,
            ripple_len: 135.2,
            ripple_speed: 9.0,
            chroma: 0.55,
            ring_v: 457.6,
            ring_acc: 728.0,
            band: 124.5,
            ring_e: 1.33,
            hole: 186.4,
            swap_lag: 109.8,
            swap_w: 114.4,
            reveal: 0.30,
            tail_at: 0.45,
            tail: 0.25,
            edge_e: 0.96,
            edge_w: 7.3,
            edge_at: 0.7,
            edge_hold: 0.9,
            edge_decay: 0.5,
            cell: 4.0,
            levels: 2.0,
            src: 1.01,
            mix_e: 0.19,
            dot: 0.37,
            gap: 0.30,
            pal_depth: 0.5,
            pal_x: 0.6,
            palette: [hex(0xFFB02E), hex(0xFF3B4E), hex(0xE23CB4), hex(0x8A4CF0), hex(0x4C5BEA)],
        }
    }

    pub fn preset(p: Preset) -> Self {
        let clip = Self::clip();
        let base = Self { scale: 1.0, ..clip.clone() };
        match p {
            Preset::Clip => clip,
            Preset::Focus => Self {
                origin: [0.5, 0.5],
                length: 0.9,
                release: 0.0,
                charge_e: 0.0,
                pull: 0.0,
                ripple: 1.5,
                ripple_len: 60.0,
                ripple_speed: 14.0,
                chroma: 0.6,
                ring_v: 700.0,
                ring_acc: 0.0,
                band: 40.0,
                ring_e: 0.7,
                hole: 0.0,
                swap_lag: 0.0,
                reveal: 0.0,
                tail_at: 0.25,
                tail: 0.15,
                edge_e: 0.35,
                edge_at: 0.1,
                edge_hold: 0.3,
                edge_decay: 0.2,
                pal_x: 0.2,
                palette: [hex(0xBFD0FF), hex(0x8FA9FF), hex(AGENT), hex(0x3F63E0), hex(0x2A3FA8)],
                ..base.clone()
            },
            Preset::Speaking => Self {
                origin: [0.5, 1.2],
                intensity: 0.55,
                period: 1.6,
                length: f32::INFINITY,
                release: 0.0,
                charge_e: 0.0,
                pull: 0.0,
                ripple: 1.2,
                ripple_len: 48.0,
                ripple_speed: 10.0,
                chroma: 0.5,
                ring_v: 260.0,
                ring_acc: 0.0,
                band: 30.0,
                ring_e: 0.5,
                hole: 0.0,
                swap_lag: 0.0,
                reveal: 0.0,
                tail_at: 0.8,
                tail: 0.3,
                edge_e: 0.0,
                pal_x: 0.1,
                palette: [hex(0xDDE6FF), hex(0x9DB4FF), hex(AGENT), hex(0x4E6FE8), hex(0x3550C0)],
                ..base.clone()
            },
            Preset::Error => Self {
                origin: [0.5, 0.5],
                length: 0.45,
                release: 0.0,
                charge_e: 0.0,
                pull: 0.0,
                ripple: 4.0,
                ripple_len: 24.0,
                ripple_speed: 40.0,
                chroma: 1.2,
                ring_v: 1400.0,
                ring_acc: 0.0,
                band: 60.0,
                ring_e: 0.9,
                hole: 0.0,
                swap_lag: 0.0,
                reveal: 0.0,
                tail_at: 0.12,
                tail: 0.08,
                edge_e: 0.5,
                edge_at: 0.0,
                edge_hold: 0.15,
                edge_decay: 0.1,
                levels: 1.0,
                pal_x: 0.0,
                palette: [hex(0xFFD0C8), hex(0xFF8A7A), hex(0xFF4D3D), hex(0xD92A1C), hex(0x8E1810)],
                ..base.clone()
            },
            Preset::Arrival => Self {
                origin: [1.0, 0.0],
                length: 1.1,
                release: 0.0,
                charge_e: 0.0,
                pull: 0.0,
                ripple: 2.0,
                ripple_len: 80.0,
                chroma: 0.55,
                ring_v: 600.0,
                ring_acc: 900.0,
                band: 70.0,
                ring_e: 0.8,
                hole: 30.0,
                swap_lag: 60.0,
                swap_w: 80.0,
                reveal: 0.5,
                tail_at: 0.35,
                tail: 0.2,
                edge_e: 0.4,
                edge_at: 0.3,
                edge_hold: 0.6,
                edge_decay: 0.3,
                pal_x: 0.3,
                palette: [hex(0x7FF0D8), hex(0x46C8E8), hex(AGENT), hex(0x6A4CF0), hex(0x3A2FA0)],
                ..base
            },
        }
    }

    /// The effect's own time for wall time `t` (loops wrap).
    pub fn local_t(&self, t: f32) -> f32 {
        if self.period > 0.0 { t.rem_euclid(self.period) } else { t }
    }

    /// The effect has run its course at `t` (never for a loop).
    pub fn done(&self, t: f32) -> bool {
        self.period <= 0.0 && t >= self.length
    }

    /// The uniform block of prism.wgsl: 16 vec4s (the element size is passed with it).
    pub fn uniforms(&self, t: f32, size: [f32; 2]) -> [[f32; 4]; 16] {
        let p = &self.palette;
        [
            [size[0], size[1], self.scale, self.local_t(t)],
            [self.origin[0], self.origin[1], self.intensity, self.release],
            [self.charge_r, self.charge_rise, self.charge_e, self.charge_floor],
            [self.charge_soft, self.pull, self.pull_in, self.spring_decay],
            [self.spring_rate, self.ripple, self.ripple_len, self.ripple_speed],
            [self.chroma, self.ring_v, self.ring_acc, self.band],
            [self.ring_e, self.hole, self.swap_lag, self.swap_w],
            [self.reveal, self.tail_at, self.tail, self.edge_e],
            [self.edge_w, self.edge_at, self.edge_hold, self.edge_decay],
            [self.cell, self.levels, self.src, self.mix_e],
            [self.dot, self.gap, self.pal_depth, self.pal_x],
            [p[0][0], p[0][1], p[0][2], 0.0],
            [p[1][0], p[1][1], p[1][2], 0.0],
            [p[2][0], p[2][1], p[2][2], 0.0],
            [p[3][0], p[3][1], p[3][2], 0.0],
            [p[4][0], p[4][1], p[4][2], 0.0],
        ]
    }
}

/// An RGBA8 image, row-major.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<[u8; 4]>,
}

impl Image {
    pub fn new(w: u32, h: u32, px: Vec<[u8; 4]>) -> Self {
        assert_eq!(px.len(), (w * h) as usize);
        Self { w, h, px }
    }

    pub fn filled(w: u32, h: u32, c: [u8; 4]) -> Self {
        Self { w, h, px: vec![c; (w * h) as usize] }
    }

    /// Bilinear sample at pixel coordinates (texel centres at integers), clamped to the edge; 0..1.
    /// prism.wgsl's `sample_rgb` does the same.
    pub fn sample(&self, x: f32, y: f32) -> [f32; 3] {
        let x = x.clamp(0.0, self.w as f32 - 1.0);
        let y = y.clamp(0.0, self.h as f32 - 1.0);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as u32, y0 as u32);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let at = |x: u32, y: u32| self.px[(y * self.w + x) as usize];
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        let mut out = [0.0; 3];
        for k in 0..3 {
            let top = a[k] as f32 + (b[k] as f32 - a[k] as f32) * fx;
            let bot = c[k] as f32 + (d[k] as f32 - c[k] as f32) * fx;
            out[k] = (top + (bot - top) * fy) / 255.0;
        }
        out
    }
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The time-dependent state shared by every pixel of a frame.
#[derive(Clone, Copy, Debug)]
pub struct Curves {
    /// Charge disc radius (device px).
    pub rc: f32,
    /// The pull (device px).
    pub pull: f32,
    /// The ripple's envelope (0..1).
    pub ripple_env: f32,
    /// Ring front radius (device px); None before the release.
    pub front: Option<f32>,
}

impl Prism {
    pub fn curves(&self, t: f32) -> Curves {
        let s = self.scale;
        let rise = if self.charge_rise > 0.0 { (t / self.charge_rise).clamp(0.0, 1.0) } else { 1.0 };
        let rc = self.charge_r * s * (1.0 - (1.0 - rise) * (1.0 - rise));
        let amp = self.pull * s * self.intensity;
        let pull = if t < self.release {
            amp * smooth(self.pull_in, self.release, t)
        } else {
            let u = t - self.release;
            amp * (-u / self.spring_decay.max(1e-4)).exp() * (u * self.spring_rate).cos()
        };
        let ripple_env = if amp > 0.0 { (pull / amp).abs() } else { self.intensity.min(1.0) };
        let front = (t >= self.release).then(|| {
            let u = t - self.release;
            rc + self.ring_v * s * u + 0.5 * self.ring_acc * s * u * u
        });
        Curves { rc, pull, ripple_env, front }
    }
}

/// One frame's constants, derived once.
pub(crate) struct Frame<'a> {
    p: &'a Prism,
    c: Curves,
    t: f32,
    w: f32,
    h: f32,
    o: [f32; 2],
}

impl<'a> Frame<'a> {
    /// Frame `t` (wall time; a loop wraps) of `p` on a `w` × `h` px element.
    pub(crate) fn new(p: &'a Prism, t: f32, w: f32, h: f32) -> Self {
        let t = p.local_t(t);
        Frame { p, c: p.curves(t), t, w, h, o: [p.origin[0] * w, p.origin[1] * h] }
    }
}

impl Frame<'_> {
    /// Steps 1–3 at pixel point (x, y): the wave-split, swapped source (0..1).
    fn source(&self, a: &Image, b: &Image, x: f32, y: f32) -> [f32; 3] {
        let p = self.p;
        let s = p.scale;
        let (dx, dy) = (self.o[0] - x, self.o[1] - y);
        let d = (dx * dx + dy * dy).sqrt();
        let (ux, uy) = (dx / d.max(1.0), dy / d.max(1.0));
        let rip = p.ripple * s * p.intensity * self.c.ripple_env * (d / (p.ripple_len * s) * std::f32::consts::TAU - self.t * p.ripple_speed).sin();
        let (gone, reveal) = match self.c.front {
            Some(f) => {
                let bh = f - d;
                let gone = if p.hole > 0.0 { smooth(0.0, p.hole * s, bh) } else { 0.0 };
                let swap = if p.swap_lag + p.swap_w > 0.0 { smooth(p.swap_lag * s, (p.swap_lag + p.swap_w) * s, bh) } else { 1.0 };
                let late = smooth(0.0, 0.35, self.t - p.release - p.reveal);
                (gone, swap.max(late))
            }
            None => (0.0, 0.0),
        };
        let k = [1.0 + p.chroma, 1.0, 1.0 - p.chroma];
        let mut out = [0.0; 3];
        for (c, kc) in k.iter().enumerate() {
            let mag = (self.c.pull + rip) * kc;
            let (sx, sy) = (x - ux * mag, y - uy * mag);
            let old = a.sample(sx, sy)[c];
            let new = b.sample(sx, sy)[c];
            out[c] = old * (1.0 - gone) * (1.0 - reveal) + new * reveal;
        }
        out
    }

    /// Step 4 for the cell centred at (pcx, pcy): its dither energy (up to 1.2 times the intensity)
    /// and how far it lies behind the ring front (the palette's depth).
    pub(crate) fn energy(&self, pcx: f32, pcy: f32) -> (f32, f32) {
        let p = self.p;
        let s = p.scale;
        let dcell = ((pcx - self.o[0]).powi(2) + (pcy - self.o[1]).powi(2)).sqrt();
        let rc = self.c.rc;
        let near = (1.0 - dcell / rc.max(1.0)).clamp(0.0, 1.0);
        let mut e_charge = p.charge_e * smooth(rc + p.charge_soft * s, rc - 30.0 * s, dcell) * smooth(0.0, 0.08, self.t) * (p.charge_floor + (1.0 - p.charge_floor) * near);
        let (behind, e_ring) = match self.c.front {
            Some(f) => {
                let behind = f - dcell;
                let ring = smooth(-40.0 * s, 10.0 * s, behind) * (-behind.max(0.0) / (p.band * s)).exp() * smooth(0.0, 0.08, self.t - p.release);
                if p.release > 0.0 {
                    e_charge *= (-(self.t - p.release) / 0.08).exp();
                }
                (behind, ring)
            }
            None => (rc - dcell, 0.0),
        };
        let sdf = pcx.min(pcy).min(self.w - pcx).min(self.h - pcy);
        let e_edge = p.edge_e * (-sdf / (p.edge_w * s)).exp() * smooth(p.edge_at, p.edge_at + 0.3, self.t) * (-(self.t - p.edge_hold).max(0.0) / p.edge_decay.max(1e-4)).exp();
        let tail = (-(self.t - p.release - p.tail_at).max(0.0) / p.tail.max(1e-4)).exp();
        let e = (((e_charge + e_ring * p.ring_e) * tail + e_edge).clamp(0.0, 1.2)) * p.intensity;
        (e, behind)
    }

    /// Steps 4–6 at pixel (x, y), given the source there.
    fn pixel(&self, a: &Image, b: &Image, x: f32, y: f32, src: [f32; 3]) -> [f32; 3] {
        let p = self.p;
        let s = p.scale;
        let cell = p.cell * s;
        let (cx, cy) = ((x / cell).floor(), (y / cell).floor());
        let (pcx, pcy) = ((cx + 0.5) * cell, (cy + 0.5) * cell);
        let (e, behind) = self.energy(pcx, pcy);
        if e <= 0.0 {
            return src;
        }
        let u = p.pal_depth * (behind.max(0.0) / (2.0 * p.band * s)).clamp(0.0, 1.0) + p.pal_x * pcx / self.w;
        let col = palette(&p.palette, u);
        let base = self.source(a, b, pcx, pcy);
        let lum = 0.2126 * base[0] + 0.7152 * base[1] + 0.0722 * base[2];
        let xin = (lum * p.src + e).clamp(0.0, 1.0);
        let th = bayer4(cx as i64, cy as i64);
        let q = (((xin * p.levels + th).floor()) / p.levels).clamp(0.0, 1.0);
        let wgt = e / (e + lum + 1e-3);
        let mut hue = [0.0; 3];
        for k in 0..3 {
            hue[k] = base[k] * (1.0 - wgt) + col[k] * wgt;
        }
        let peak = hue[0].max(hue[1]).max(hue[2]).max(1e-3);
        let f = ((x - pcx).abs().max((y - pcy).abs())) / cell;
        let m = smooth(p.dot + 0.06, p.dot - 0.04, f);
        let shown = smooth(0.0, p.mix_e, e);
        let mut out = [0.0; 3];
        for k in 0..3 {
            let dot = hue[k] / peak * q;
            let dotted = dot * m + src[k] * (1.0 - m) * p.gap;
            out[k] = (src[k] * (1.0 - shown) + dotted * shown).clamp(0.0, 1.0);
        }
        out
    }
}

/// The palette at `u` (0..1): linear between the five stops (sRGB), as prism.wgsl.
pub(crate) fn palette(stops: &[[f32; 3]; 5], u: f32) -> [f32; 3] {
    let x = u.clamp(0.0, 1.0) * 4.0;
    let i = (x.floor() as usize).min(3);
    let f = x - i as f32;
    let (a, b) = (stops[i], stops[i + 1]);
    [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f]
}

/// The CPU reference: frame `t` of the effect from `a` (before) to `b` (after; pass `a` again for a
/// pulse on one input). Both must be the same size. Rows can be split across threads by the caller
/// with `render_rows`.
pub fn render(p: &Prism, a: &Image, b: &Image, t: f32) -> Image {
    let mut out = Image::filled(a.w, a.h, [0, 0, 0, 255]);
    render_rows(p, a, b, t, 0, a.h, &mut out.px);
    out
}

/// Renders rows `y0..y1` into `out` (that many rows of `a.w` pixels).
pub fn render_rows(p: &Prism, a: &Image, b: &Image, t: f32, y0: u32, y1: u32, out: &mut [[u8; 4]]) {
    assert_eq!((a.w, a.h), (b.w, b.h), "both inputs must be the same size");
    let f = Frame::new(p, t, a.w as f32, a.h as f32);
    for y in y0..y1 {
        for x in 0..a.w {
            let (fx, fy) = (x as f32, y as f32);
            let src = f.source(a, b, fx, fy);
            let c = f.pixel(a, b, fx, fy, src);
            let alpha = a.px[(y * a.w + x) as usize][3];
            out[((y - y0) * a.w + x) as usize] = [q8(c[0]), q8(c[1]), q8(c[2]), alpha];
        }
    }
}

fn q8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test card: dark ground, a light bar, a mid-grey block.
    fn card(w: u32, h: u32) -> Image {
        let mut px = vec![[25, 25, 25, 255]; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                if (h / 3..h / 3 + 6).contains(&y) && (w / 5..w * 4 / 5).contains(&x) {
                    px[(y * w + x) as usize] = [235, 235, 235, 255];
                }
                if y > h * 2 / 3 && x > w / 3 && x < w * 2 / 3 {
                    px[(y * w + x) as usize] = [120, 120, 120, 255];
                }
            }
        }
        Image::new(w, h, px)
    }

    #[test]
    fn frames_are_deterministic() {
        let a = card(96, 80);
        for preset in Preset::ALL {
            let p = Prism::preset(preset);
            for t in [0.0, 0.2, 0.55, 0.7, 1.1] {
                assert_eq!(render(&p, &a, &a, t), render(&p, &a, &a, t), "{preset:?} at {t}");
            }
        }
    }

    #[test]
    fn known_pixels() {
        let a = card(400, 300);
        let b = Image::filled(400, 300, [200, 40, 40, 255]);
        let p = Prism::preset(Preset::Arrival);
        let still = Prism { intensity: 0.0, hole: 0.0, swap_lag: 1e6, reveal: 1e6, ..p.clone() };
        assert_eq!(render(&still, &a, &b, 0.4), a, "no strength and no swap is the identity");
        // Long after a one-shot: the new content, untouched.
        assert_eq!(render(&p, &a, &b, 10.0), b);
        // Mid-way: the corner the ring left first shows the new content; far ahead of the front the
        // old one still shows.
        let mid = render(&p, &a, &b, 0.3);
        let at = |x: u32, y: u32| mid.px[(y * 400 + x) as usize];
        assert!(at(398, 2)[0] > 150 && at(398, 2)[1] < 90, "top right {:?}", at(398, 2));
        assert_eq!(at(2, 298), a.px[298 * 400 + 2], "bottom left untouched yet");
    }

    #[test]
    fn the_split_runs_along_the_line_to_the_origin() {
        // A white dot on black, the origin straight below: red lands above green, blue below.
        let mut px = vec![[0, 0, 0, 255]; 64 * 64];
        for y in 30..34 {
            for x in 30..34 {
                px[y * 64 + x] = [255, 255, 255, 255];
            }
        }
        let a = Image::new(64, 64, px);
        let p = Prism { origin: [0.5, 4.0], pull: 6.0, ripple: 0.0, charge_e: 0.0, edge_e: 0.0, ring_e: 0.0, release: 1.0, pull_in: 0.0, scale: 1.0, ..Prism::clip() };
        let f = render(&p, &a, &a, 0.99);
        let col = |c: usize| (0..64).filter(|y| f.px[y * 64 + 31][c] > 128).collect::<Vec<_>>();
        let (r, g, b) = (col(0), col(1), col(2));
        assert!(r[0] > g[0] && g[0] > b[0], "pulled toward the origin, red most: r {r:?} g {g:?} b {b:?}");
    }

    #[test]
    fn a_still_input_gives_still_dots() {
        // The dither is fixed in element space: with the energy held (a loop at the same phase),
        // the dot pattern of a still input is identical frame to frame.
        let a = card(80, 64);
        let p = Prism::preset(Preset::Speaking);
        let one = render(&p, &a, &a, 0.3);
        let two = render(&p, &a, &a, 0.3 + p.period * 3.0);
        assert_eq!(one, two);
    }

    #[test]
    fn presets_parse_and_end() {
        for p in Preset::ALL {
            assert_eq!(Preset::parse(p.key()), Some(p));
            let fx = Prism::preset(p);
            assert_eq!(fx.done(100.0), p != Preset::Speaking, "{p:?}");
        }
    }
}
