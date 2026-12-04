//! The heartbeat: a dot-matrix field seen from a slight isometric camera, its dots lifting and
//! brightening as a slow double beat (lub-dub) travels outward from the centre. It is the session's
//! first frames (the boot fade, `Show::intro`), the screensaver (`os-backdrop saver`) and, printed
//! once, the lock screen's background (`os-backdrop heart-png`).
//!
//! The maths lives here once: heart.wgsl repeats it per dot on the GPU (a test keeps the constants
//! equal) and `paint` draws the same dots on the CPU (still tier, the lock-screen print).
//!
//! Cost: one instanced quad per dot (~8k at 1080p), only the dot pixels are shaded. Lean (llvmpipe)
//! renders the saver at half size each way (a quarter of the pixels, upscaled by the compositor) at
//! 20 fps; Full at 30 fps; turbo, reduce motion and the still tier draw one frozen frame.

use std::f32::consts::FRAC_PI_4;

/// Seconds per heartbeat (~38 bpm: a resting, slow pulse).
pub const PERIOD: f32 = 1.6;
/// The second beat (dub) follows the first after this long, at this strength.
pub const DUB_DELAY: f32 = 0.28;
pub const DUB_GAIN: f32 = 0.6;
/// A beat's envelope peaks this long after it starts, then decays (x·e^(1−x)).
pub const ATTACK: f32 = 0.09;
/// The pulse travels outward at this many dot pitches per second ...
pub const SPEED: f32 = 10.0;
/// ... and weakens by 1/e every this many pitches.
pub const REACH: f32 = 16.0;
/// Height of a dot at a full beat, in dot pitches.
pub const LIFT: f32 = 2.2;
/// Camera: turned 45° about the vertical, looking down 30° (a 2:1 isometric diamond).
pub const YAW: f32 = FRAC_PI_4;
pub const ELEVATION: f32 = 0.523_598_8;
/// Dot radius in pitches at rest, and how much a dot swells at a full beat.
pub const DOT: f32 = 0.15;
pub const SWELL: f32 = 0.45;
/// How lit a resting dot is (0: the unlit tone, 1: ink).
pub const BASE: f32 = 0.22;
/// Above this height the theme's agent colour comes in, at most `PEAK_MIX` of it.
pub const PEAK_FROM: f32 = 0.72;
pub const PEAK_MIX: f32 = 0.55;
/// The field fades into the desk from this to this fraction of the screen's half-size.
pub const VIGNETTE: (f32, f32) = (0.55, 1.05);
/// The beat time of the frozen frame (turbo, reduce motion, still tier, the lock screen): the first
/// beat is a ring part-way out, the second just leaving the centre.
pub const STILL_T: f32 = 0.62;
/// Frame rates while it moves: Full, Lean.
pub const FPS_FULL: f32 = 30.0;
pub const FPS_LEAN: f32 = 20.0;
/// Most dots per side (a very wide screen at a small pitch).
const MAX_SIDE: u32 = 160;

/// The boot fade: in over `INTRO_IN`, three beats, then the dots fade out over `INTRO_OUT` and the
/// light field takes over.
pub const INTRO_IN: f32 = 1.2;
pub const INTRO_HOLD: f32 = 3.0 * PERIOD;
pub const INTRO_OUT: f32 = 0.8;
/// The screensaver fades in slowly over the desktop.
pub const SAVER_IN: f32 = 2.5;

/// The saver's outro (`Show::leave`): a last beat sweeps out from where the user touched (the pointer,
/// or the centre for a key). As the wave front passes a dot, the dot kicks up, flares, shrinks and is
/// gone; just behind the front the desk itself turns transparent, so the desktop shows through a
/// growing hole. The front crosses the farthest corner in `OUTRO_SWEEP`; everything is clear by
/// `OUTRO_LEN`. Reduce motion, turbo and the still tier: a plain `OUTRO_PLAIN` fade instead.
pub const OUTRO_SWEEP: f32 = 0.50;
/// A dot's own exit once the front reaches it: kick up, flare, shrink to nothing.
pub const OUTRO_DROP: f32 = 0.08;
/// The hole opens this much after a dot there is gone. A kicked dot drawn over an opening hole is
/// composited over it (premultiplied "over"), so it simply floats over the desktop for its last frames.
pub const OUTRO_LAG: f32 = 0.02;
/// The hole's soft edge, in seconds of the front's travel.
pub const OUTRO_EDGE: f32 = 0.07;
/// Extra lift at the front, in full beats.
pub const OUTRO_KICK: f32 = 1.0;
pub const OUTRO_LEN: f32 = OUTRO_SWEEP + OUTRO_DROP + OUTRO_LAG + OUTRO_EDGE;
pub const OUTRO_PLAIN: f32 = 0.15;
/// Frame rates of the outro: Full, Lean (its ~0.7 s may run faster than the saver's 20 fps).
pub const OUTRO_FPS_FULL: f32 = 60.0;
pub const OUTRO_FPS_LEAN: f32 = 30.0;

/// When the front reaches a dot `d` px from the wake point, `reach` px being the farthest corner.
pub fn drop_start(d: f32, reach: f32) -> f32 {
    (d / reach.max(1.0)).clamp(0.0, 1.0) * OUTRO_SWEEP
}

/// A dot's outro state at outro time `t`: (alpha, size, kick), each 0..1. Untouched before the front,
/// then a kick (sin hump) while it shrinks and fades, gone after `OUTRO_DROP`.
pub fn dot_outro(d: f32, reach: f32, t: f32) -> (f32, f32, f32) {
    let u = (t - drop_start(d, reach)) / OUTRO_DROP;
    if u <= 0.0 {
        (1.0, 1.0, 0.0)
    } else if u >= 1.0 {
        (0.0, 0.0, 0.0)
    } else {
        (1.0 - smooth(u), 1.0 - u * u, (u * std::f32::consts::PI).sin())
    }
}

/// The desk's alpha at a pixel `d` px from the wake point at outro time `t`: 1 until the front has
/// passed and the dot there is gone, then 0 over the soft edge.
pub fn hole_alpha(d: f32, reach: f32, t: f32) -> f32 {
    1.0 - smooth((t - drop_start(d, reach) - OUTRO_DROP - OUTRO_LAG) / OUTRO_EDGE)
}

/// The plain outro's alpha (reduce motion, turbo, still tier).
pub fn plain_alpha(t: f32) -> f32 {
    1.0 - smooth(t / OUTRO_PLAIN)
}

/// The farthest screen corner from `(x, y)` in a `w`×`h` screen.
pub fn reach(w: f32, h: f32, x: f32, y: f32) -> f32 {
    let dx = x.max(w - x);
    let dy = y.max(h - y);
    (dx * dx + dy * dy).sqrt()
}

/// One beat's envelope at `t` seconds after it starts: 0 before, 1 at `ATTACK`, then decaying.
pub fn pulse(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    let x = t / ATTACK;
    x * (1.0 - x).exp()
}

/// The double beat at time `t`: lub, then dub, every `PERIOD`.
pub fn beat(t: f32) -> f32 {
    let p = t.rem_euclid(PERIOD);
    pulse(p) + DUB_GAIN * pulse(p - DUB_DELAY)
}

/// Height (0..~1) of a dot `r` pitches from the centre at time `t`: the beat, delayed by the
/// distance it travelled and weakened by it.
pub fn wave(r: f32, t: f32) -> f32 {
    beat(t - r / SPEED) * (-r / REACH).exp()
}

/// Ground point (x, z) at height y (all in pitches) to screen offset from the centre (pitches, y
/// down): turned by `YAW`, the far side up the screen, height straight up.
pub fn project(x: f32, z: f32, y: f32) -> [f32; 2] {
    let (s, c) = YAW.sin_cos();
    let (se, ce) = ELEVATION.sin_cos();
    let across = x * c - z * s;
    let depth = x * s + z * c;
    [across, -depth * se - y * ce]
}

/// Dots per side so that the turned grid covers the screen out to the vignette.
pub fn side(w: f32, h: f32, pitch: f32) -> u32 {
    let (s, c) = YAW.sin_cos();
    let n = VIGNETTE.1 * 0.75 * (w + h / ELEVATION.sin()) / ((s.abs() + c.abs()) * pitch);
    (n.ceil() as u32 + 2).clamp(8, MAX_SIDE)
}

/// Screen px per dot pitch for a logical screen height.
pub fn pitch(h: f32) -> f32 {
    (h / 42.0).clamp(16.0, 36.0)
}

/// Grid (i, j) of the `k`-th dot drawn, farthest first, so nearer dots cover the ones behind.
pub fn dot_at(k: u32, n: u32) -> (u32, u32) {
    (n - 1 - k % n, n - 1 - k / n)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Palette {
    Paper,
    Graphite,
    Signal,
}

impl Palette {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "paper" => Some(Self::Paper),
            "graphite" => Some(Self::Graphite),
            "signal" => Some(Self::Signal),
            _ => None,
        }
    }

    /// desk, unlit dot, ink, agent: os-ui style.rs tokens (a test keeps them equal).
    pub fn hex(self) -> [u32; 4] {
        match self {
            Self::Paper => [0xE3E1DB, 0xD3D0C8, 0x151513, 0x2F5BFF],
            Self::Graphite => [0x191918, 0x2C2B28, 0xECEAE4, 0x5C83FF],
            Self::Signal => [0x17181B, 0x2E3136, 0xF1F1EC, 0x2EE6FF],
        }
    }

    fn rgb(self) -> [[f32; 3]; 4] {
        self.hex().map(rgb)
    }
}

/// 0xRRGGBB to sRGB 0..1.
pub fn rgb(hex: u32) -> [f32; 3] {
    [(hex >> 16 & 0xff) as f32 / 255.0, (hex >> 8 & 0xff) as f32 / 255.0, (hex & 0xff) as f32 / 255.0]
}

/// The uniform block of heart.wgsl (`H`), six vec4s.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Uniforms {
    /// target w, h (px), px per pitch, beat time (s)
    pub view: [f32; 4],
    /// dots per side, fade (0 black/clear .. 1), dots (0 none .. 1), unused
    pub grid: [f32; 4],
    pub bg: [f32; 4],
    pub off: [f32; 4],
    pub ink: [f32; 4],
    pub peak: [f32; 4],
    /// the outro: wake point x, y (target px), outro time (s; < 0: none), reach (target px)
    pub outro: [f32; 4],
}

impl Uniforms {
    pub const SIZE: usize = std::mem::size_of::<Self>();

    pub fn bytes(&self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        let floats = self.view.iter().chain(&self.grid).chain(&self.bg).chain(&self.off).chain(&self.ink).chain(&self.peak);
        let floats = floats.chain(&self.outro);
        for (chunk, f) in out.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
            *chunk = f.to_ne_bytes();
        }
        out
    }

    /// Dots in one frame.
    pub fn dots(&self) -> u32 {
        let n = self.grid[0] as u32;
        n * n
    }

    /// The clear colour: the desk, scaled by the fade (premultiplied); clear during the outro, whose
    /// desk is drawn with its hole (heart.wgsl `desk_fs`).
    pub fn clear(&self) -> [f32; 4] {
        if self.leaving() {
            return [0.0; 4];
        }
        let f = self.grid[1];
        [self.bg[0] * f, self.bg[1] * f, self.bg[2] * f, f]
    }

    /// The wave outro runs.
    pub fn leaving(&self) -> bool {
        self.outro[2] >= 0.0
    }
}

/// A heartbeat on screen: when it began, how it fades in and out, whether it moves.
#[derive(Clone, Debug)]
pub struct Show {
    start: f32,
    fade_in: f32,
    /// The dots fade out from this time over this long (the boot fade's hand-over).
    out: Option<(f32, f32)>,
    /// Scheduled `out` (the boot fade).
    auto_out: Option<f32>,
    pub frozen: bool,
    pub palette: Palette,
    /// The dots' strength (the lock-screen print is quieter under its text).
    pub strength: f32,
    /// The outro: when it began, the wake point (logical px), plain (a fade) or the wave.
    outro: Option<Outro>,
}

#[derive(Clone, Copy, Debug)]
struct Outro {
    start: f32,
    at: [f32; 2],
    plain: bool,
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Show {
    /// Fades in over `fade_in` s from `now` (0: at once).
    pub fn new(now: f32, fade_in: f32, frozen: bool, palette: Palette) -> Self {
        Self { start: now, fade_in, out: None, auto_out: None, frozen, palette, strength: 1.0, outro: None }
    }

    /// The boot fade: in, three beats, the dots out. Frozen (turbo, reduce motion): one frame, then
    /// out after the same hold so the session still opens on it.
    pub fn intro(now: f32, frozen: bool, palette: Palette) -> Self {
        let fade = if frozen { 0.0 } else { INTRO_IN };
        Self { auto_out: Some(now + fade + INTRO_HOLD), ..Self::new(now, fade, frozen, palette) }
    }

    /// Starts the dots' fade-out (no-op if one runs).
    pub fn end(&mut self, now: f32, secs: f32) {
        if self.out.is_none() {
            self.out = Some((now, if self.frozen { 0.0 } else { secs }));
        }
    }

    /// Runs scheduled work; true when the look changed (the fade-out began).
    pub fn tick(&mut self, now: f32) -> bool {
        match self.auto_out {
            Some(at) if now >= at && self.out.is_none() => {
                self.end(now, INTRO_OUT);
                true
            }
            _ => false,
        }
    }

    /// The next time `tick` has work, as seconds from `now`.
    pub fn next_deadline(&self, now: f32) -> Option<f32> {
        self.auto_out.filter(|_| self.out.is_none()).map(|at| (at - now).max(0.0))
    }

    /// The dots are gone: the caller drops the show.
    pub fn done(&self, now: f32) -> bool {
        self.out.is_some_and(|(at, secs)| now >= at + secs)
    }

    pub fn fade(&self, now: f32) -> f32 {
        if self.fade_in <= 0.0 { 1.0 } else { smooth((now - self.start) / self.fade_in) }
    }

    fn dots(&self, now: f32) -> f32 {
        let out = self.out.map_or(1.0, |(at, secs)| if secs <= 0.0 { 0.0 } else { 1.0 - smooth((now - at) / secs) });
        out * self.strength
    }

    /// The saver leaves: the wave from `at` (logical px), or a plain fade (`plain`: reduce motion, turbo,
    /// still tier). Only the first call counts.
    pub fn leave(&mut self, now: f32, at: [f32; 2], plain: bool) {
        if self.outro.is_none() {
            self.outro = Some(Outro { start: now, at, plain });
        }
    }

    /// The outro has begun.
    pub fn leaving(&self) -> bool {
        self.outro.is_some()
    }

    /// The outro is over: nothing is left on screen.
    pub fn left(&self, now: f32) -> bool {
        self.outro.is_some_and(|o| now - o.start >= if o.plain { OUTRO_PLAIN } else { OUTRO_LEN })
    }

    /// Seconds until the outro is over (None before it begins).
    pub fn left_in(&self, now: f32) -> Option<f32> {
        self.outro.map(|o| (o.start + if o.plain { OUTRO_PLAIN } else { OUTRO_LEN } - now).max(0.0))
    }

    /// Frames are wanted continuously (moving, or fading).
    pub fn animating(&self, now: f32) -> bool {
        self.outro.is_some()
            || !self.frozen || self.fade(now) < 1.0 || self.out.is_some_and(|_| !self.done(now))
    }

    /// The fade-in is over (the saver can declare itself opaque).
    pub fn faded_in(&self, now: f32) -> bool {
        self.fade(now) >= 1.0
    }

    /// The uniform block for a target of `w`×`h` logical px drawn at `scale` px per logical px.
    pub fn uniforms(&self, now: f32, w: f32, h: f32, scale: f32) -> Uniforms {
        let t = if self.frozen { STILL_T } else { now - self.start };
        let p = pitch(h);
        let [bg, off, ink, peak] = self.palette.rgb();
        let v = |c: [f32; 3]| [c[0], c[1], c[2], 1.0];
        let mut fade = self.fade(now);
        let mut outro = [0.0, 0.0, -1.0, 0.0];
        match self.outro {
            Some(o) if o.plain => fade *= plain_alpha(now - o.start),
            Some(o) => {
                // The wave starts at the fade reached so far: a wake during the fade-in is still a wave.
                outro = [o.at[0] * scale, o.at[1] * scale, now - o.start, reach(w, h, o.at[0], o.at[1]) * scale];
            }
            None => {}
        }
        Uniforms {
            view: [w * scale, h * scale, p * scale, t],
            grid: [side(w, h, p) as f32, fade, self.dots(now), 0.0],
            bg: v(bg),
            off: v(off),
            ink: v(ink),
            peak: v(peak),
            outro,
        }
    }
}

/// One dot as drawn: centre (px), radius (px), colour, strength 0..1 (vignette × dots).
pub struct Dot {
    pub at: [f32; 2],
    pub radius: f32,
    pub rgb: [f32; 3],
    pub alpha: f32,
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    smooth((x - e0) / (e1 - e0))
}

/// The `k`-th dot of a frame (heart.wgsl `vs` does the same per instance).
pub fn dot(u: &Uniforms, k: u32) -> Dot {
    let n = u.grid[0] as u32;
    let [w, h, p, t] = u.view;
    let (i, j) = dot_at(k, n);
    let c = (n as f32 - 1.0) * 0.5;
    let (x, z) = (i as f32 - c, j as f32 - c);
    let r = (x * x + z * z).sqrt();
    let (mut lift, mut size, mut gone) = (wave(r, t), 1.0, 1.0);
    if u.leaving() {
        let rest = project(x, z, 0.0);
        let d = (w * 0.5 + rest[0] * p - u.outro[0]).hypot(h * 0.5 + rest[1] * p - u.outro[1]);
        let (a, sz, kick) = dot_outro(d, u.outro[3], u.outro[2]);
        lift += kick * OUTRO_KICK;
        size = sz;
        gone = a;
    }
    let s = project(x, z, lift * LIFT);
    let at = [w * 0.5 + s[0] * p, h * 0.5 + s[1] * p];
    let e = [(at[0] / w - 0.5) * 2.0, (at[1] / h - 0.5) * 2.0];
    let vis = 1.0 - smoothstep(VIGNETTE.0, VIGNETTE.1, (e[0] * e[0] + e[1] * e[1]).sqrt());
    let l = lift.min(1.0);
    let col = mix3([u.off[0], u.off[1], u.off[2]], [u.ink[0], u.ink[1], u.ink[2]], BASE + (1.0 - BASE) * l);
    let col = mix3(col, [u.peak[0], u.peak[1], u.peak[2]], PEAK_MIX * smoothstep(PEAK_FROM, 1.0, lift));
    Dot { at, radius: p * DOT * (1.0 + SWELL * l) * size, rgb: col, alpha: vis * u.grid[2] * gone }
}

/// Paints a frame on the CPU: premultiplied RGBA floats 0..1, `w`×`h` (must match `u.view`).
pub fn paint(u: &Uniforms) -> Vec<[f32; 4]> {
    let (w, h) = (u.view[0].max(1.0) as usize, u.view[1].max(1.0) as usize);
    let f = u.grid[1];
    // The desk, premultiplied: its alpha is the fade, opened behind the outro's front.
    let mut px: Vec<[f32; 4]> = (0..w * h)
        .map(|i| {
            let a = if u.leaving() {
                let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                f * hole_alpha((x - u.outro[0]).hypot(y - u.outro[1]), u.outro[3], u.outro[2])
            } else {
                f
            };
            [u.bg[0] * a, u.bg[1] * a, u.bg[2] * a, a]
        })
        .collect();
    if u.grid[2] > 0.0 {
        for k in 0..u.dots() {
            let d = dot(u, k);
            if d.alpha <= 0.002 {
                continue;
            }
            let reach = d.radius + 1.0;
            let x0 = (d.at[0] - reach).floor().max(0.0) as usize;
            let y0 = (d.at[1] - reach).floor().max(0.0) as usize;
            let x1 = ((d.at[0] + reach).ceil() as isize).min(w as isize - 1);
            let y1 = ((d.at[1] + reach).ceil() as isize).min(h as isize - 1);
            if x1 < 0 || y1 < 0 {
                continue;
            }
            for y in y0..=y1 as usize {
                for x in x0..=x1 as usize {
                    let dist = ((x as f32 + 0.5 - d.at[0]).powi(2) + (y as f32 + 0.5 - d.at[1]).powi(2)).sqrt();
                    // Premultiplied "over", as heart.wgsl blends.
                    let c = (1.0 - smoothstep(d.radius - 0.6, d.radius + 0.6, dist)) * d.alpha * f;
                    if c > 0.0 {
                        let p = &mut px[y * w + x];
                        *p = [d.rgb[0] * c + p[0] * (1.0 - c), d.rgb[1] * c + p[1] * (1.0 - c), d.rgb[2] * c + p[2] * (1.0 - c), c + p[3] * (1.0 - c)];
                    }
                }
            }
        }
    }
    px
}

/// Ordered 4×4 dither offset at pixel index `i` of a `w`-wide image (as still.rs).
fn dither(i: usize, w: usize) -> f32 {
    const BAYER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
    (BAYER[(i / w % 4) * 4 + i % w % 4] + 0.5) / 16.0 - 0.5
}

/// A painted frame into a wl_shm ARGB8888/XRGB8888 canvas (little-endian B, G, R, A).
pub fn to_shm(px: &[[f32; 4]], canvas: &mut [u8], w: usize) {
    for (i, (p, out)) in px.iter().zip(canvas.as_chunks_mut::<4>().0).enumerate() {
        let d = dither(i, w);
        let q = |v: f32| (v * 255.0 + d).round().clamp(0.0, 255.0) as u8;
        *out = [q(p[2]), q(p[1]), q(p[0]), q(p[3])];
    }
}

/// `os-backdrop heart-png OUT.png [--size WxH] [--theme paper|graphite|signal] [--strength S] [--at S]
/// [--outro S [--from X,Y]]`: one frozen frame (or the frame at `--at` seconds) as an opaque PNG, on the
/// CPU. os-theme prints the lock screen's background with it. `--outro`: the saver's outro S seconds in
/// (wake point `--from`, default the centre), as an RGBA PNG (straight alpha) so the hole shows.
pub fn png(args: &[String]) -> i32 {
    match png_inner(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("os-backdrop heart-png: {e}");
            if e.starts_with("usage") { 2 } else { 1 }
        }
    }
}

fn png_inner(args: &[String]) -> Result<(), String> {
    const USAGE: &str =
        "usage: os-backdrop heart-png OUT.png [--size WxH] [--theme paper|graphite|signal] [--strength S] [--at S] [--outro S [--from X,Y]]";
    let mut it = args.iter();
    let out = it.next().filter(|a| !a.starts_with("--")).ok_or(USAGE)?;
    let (mut size, mut palette, mut strength, mut at) = ((1920u32, 1080u32), crate::theme::palette(), 1.0f32, None);
    let (mut outro, mut from) = (None::<f32>, None::<[f32; 2]>);
    while let Some(arg) = it.next() {
        let value = it.next().ok_or(USAGE)?;
        match arg.as_str() {
            "--size" => {
                let (w, h) = value.split_once('x').ok_or(USAGE)?;
                size = (w.parse().map_err(|_| USAGE)?, h.parse().map_err(|_| USAGE)?);
                if size.0 == 0 || size.1 == 0 || size.0 > 8192 || size.1 > 8192 {
                    return Err(format!("bad size {value}"));
                }
            }
            "--theme" => palette = Palette::parse(value).ok_or(format!("unknown theme {value}"))?,
            "--strength" => strength = value.parse::<f32>().map_err(|_| USAGE)?.clamp(0.0, 1.0),
            "--at" => at = Some(value.parse::<f32>().map_err(|_| USAGE)?),
            "--outro" => outro = Some(value.parse::<f32>().map_err(|_| USAGE)?.max(0.0)),
            "--from" => {
                let (x, y) = value.split_once(',').ok_or(USAGE)?;
                from = Some([x.parse().map_err(|_| USAGE)?, y.parse().map_err(|_| USAGE)?]);
            }
            _ => return Err(USAGE.into()),
        }
    }
    let mut show = Show::new(0.0, 0.0, at.is_none(), palette);
    show.strength = strength;
    let (fw, fh) = (size.0 as f32, size.1 as f32);
    let t = at.unwrap_or(0.0);
    if outro.is_some() {
        show.leave(t, from.unwrap_or([fw * 0.5, fh * 0.5]), false);
    }
    let px = paint(&show.uniforms(t + outro.unwrap_or(0.0), fw, fh, 1.0));
    let w = size.0 as usize;
    let channels = if outro.is_some() { 4 } else { 3 };
    let mut bytes = Vec::with_capacity(px.len() * channels);
    for (i, p) in px.iter().enumerate() {
        let d = dither(i, w);
        let q = |v: f32| (v * 255.0 + d).round().clamp(0.0, 255.0) as u8;
        // Straight alpha in the PNG: un-premultiply.
        let a = if channels == 4 { p[3] } else { 1.0 };
        let un = |v: f32| if a > 0.0 { v / a } else { 0.0 };
        bytes.extend([q(un(p[0])), q(un(p[1])), q(un(p[2]))]);
        if channels == 4 {
            bytes.push(q(a));
        }
    }
    let color = if channels == 4 { image::ColorType::Rgba8 } else { image::ColorType::Rgb8 };
    let tmp = format!("{out}.tmp");
    image::save_buffer_with_format(&tmp, &bytes, size.0, size.1, color, image::ImageFormat::Png)
        .map_err(|e| format!("{tmp}: {e}"))?;
    std::fs::rename(&tmp, out).map_err(|e| format!("{out}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_beat_is_a_lub_then_a_softer_dub_then_rest() {
        assert_eq!(pulse(0.0), 0.0);
        assert!((pulse(ATTACK) - 1.0).abs() < 1e-6, "the envelope peaks at 1 after the attack");
        assert!(pulse(ATTACK * 0.5) < 1.0 && pulse(ATTACK * 2.0) < 1.0);
        // Lub at the attack, dub after the delay, quieter.
        let lub = beat(ATTACK);
        let dub = beat(DUB_DELAY + ATTACK);
        assert!(lub > 0.99 && lub < 1.1, "lub {lub}");
        assert!(dub > DUB_GAIN * 0.95 && dub < lub, "dub {dub}");
        // A trough between them, and near-silence before the next lub.
        let trough = beat(DUB_DELAY - 0.02);
        assert!(trough < dub, "trough {trough} under dub {dub}");
        assert!(beat(PERIOD - 0.05) < 0.01, "rest before the next beat: {}", beat(PERIOD - 0.05));
        // Periodic, never negative.
        for i in 0..200 {
            let t = i as f32 * 0.037;
            assert!((beat(t) - beat(t + PERIOD)).abs() < 1e-3);
            assert!(beat(t) >= 0.0);
        }
    }

    #[test]
    fn the_pulse_travels_outward_and_weakens() {
        // The crest reaches r later by r / SPEED.
        let r = 8.0;
        let at_centre = wave(0.0, ATTACK);
        let there = wave(r, ATTACK + r / SPEED);
        assert!((there - at_centre * (-r / REACH).exp()).abs() < 1e-4);
        assert!(there < at_centre);
        // Before the crest arrives, the far dot is still at rest.
        assert!(wave(r, 0.3) < 0.05 && wave(0.0, 0.3) > 0.1, "{} {}", wave(r, 0.3), wave(0.0, 0.3));
    }

    #[test]
    fn iso_projection_puts_far_up_near_down_height_straight_up() {
        let o = project(0.0, 0.0, 0.0);
        assert_eq!(o, [0.0, 0.0]);
        // Far (+x, +z both increase depth at 45°) goes up the screen, with no sideways drift on the diagonal.
        let far = project(1.0, 1.0, 0.0);
        assert!(far[0].abs() < 1e-6 && far[1] < 0.0);
        // Isometric 2:1: one step along x moves twice as far across as up.
        let step = project(1.0, 0.0, 0.0);
        assert!((step[0] / -step[1] - 2.0).abs() < 1e-3, "{step:?}");
        // Height lifts straight up by cos(elevation).
        let up = project(0.0, 0.0, 1.0);
        assert!(up[0].abs() < 1e-6 && (up[1] + ELEVATION.cos()).abs() < 1e-6);
    }

    #[test]
    fn farther_dots_are_drawn_first() {
        let n = 9;
        let c = (n as f32 - 1.0) * 0.5;
        let depth = |k: u32| {
            let (i, j) = dot_at(k, n);
            -project(i as f32 - c, j as f32 - c, 0.0)[1]
        };
        // Within a screen column (same i − j) the order is strictly far to near.
        for k in 0..n * n {
            for l in k + 1..n * n {
                let (a, b) = (dot_at(k, n), dot_at(l, n));
                if a.0 as i32 - a.1 as i32 == b.0 as i32 - b.1 as i32 {
                    assert!(depth(k) > depth(l), "{a:?} before {b:?}");
                }
            }
        }
        // Every dot exactly once.
        let mut seen = vec![false; (n * n) as usize];
        for k in 0..n * n {
            let (i, j) = dot_at(k, n);
            seen[(j * n + i) as usize] = true;
        }
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn the_grid_covers_the_screen_inside_the_vignette() {
        for (w, h) in [(1920.0, 1080.0), (1280.0, 800.0), (3840.0, 2160.0), (2560.0, 1080.0)] {
            let p = pitch(h);
            let u = Show::new(0.0, 0.0, true, Palette::Paper).uniforms(0.0, w, h, 1.0);
            let n = side(w, h, p);
            assert!(n < MAX_SIDE, "{w}x{h}: {n}");
            // The four corners of the grid lie outside the visible ellipse.
            for k in [0, n - 1, n * (n - 1), n * n - 1] {
                let d = dot(&u, k);
                let e = ((d.at[0] / w - 0.5) * 2.0, (d.at[1] / h - 0.5) * 2.0);
                let reach = (e.0 * e.0 + e.1 * e.1).sqrt();
                assert!(d.alpha == 0.0 || reach >= VIGNETTE.1 * 0.7, "{w}x{h}: corner {k} at {reach}");
            }
            // A point on the screen's horizontal and vertical edges inside the vignette has dots near it:
            // the grid's diamond reaches past the screen's middle edges.
            let half_across = (n as f32 - 1.0) * 0.5 * (YAW.sin() + YAW.cos()) * p;
            let half_up = half_across * ELEVATION.sin();
            assert!(half_across >= w * 0.5 * 0.9 && half_up >= h * 0.5 * 0.9, "{w}x{h}: {half_across} {half_up}");
        }
    }

    #[test]
    fn fades_and_hand_over() {
        let mut s = Show::intro(10.0, false, Palette::Graphite);
        assert_eq!(s.fade(10.0), 0.0);
        assert!(s.fade(10.0 + INTRO_IN * 0.5) > 0.4 && s.fade(10.0 + INTRO_IN * 0.5) < 0.6);
        assert_eq!(s.fade(10.0 + INTRO_IN), 1.0);
        assert!(s.animating(11.0));
        let end = 10.0 + INTRO_IN + INTRO_HOLD;
        assert_eq!(s.next_deadline(10.0), Some(INTRO_IN + INTRO_HOLD));
        assert!(!s.tick(end - 0.01));
        assert!(s.tick(end));
        assert_eq!(s.next_deadline(end), None);
        assert!(!s.done(end + INTRO_OUT * 0.5));
        assert!(s.uniforms(end + INTRO_OUT * 0.5, 1920.0, 1080.0, 1.0).grid[2] < 1.0);
        assert!(s.done(end + INTRO_OUT));

        // Frozen (turbo): one frame, no fade, nothing to animate.
        let f = Show::new(0.0, SAVER_IN, true, Palette::Paper);
        let f = Show { fade_in: 0.0, ..f };
        assert!(!f.animating(0.0) && f.faded_in(0.0));
        assert_eq!(f.uniforms(0.0, 100.0, 100.0, 1.0).view[3], STILL_T);
    }

    #[test]
    fn colours_follow_the_theme_tokens() {
        let style = include_str!("../../os-ui/src/style.rs");
        for (p, name) in [(Palette::Paper, "PAPER"), (Palette::Graphite, "GRAPHITE"), (Palette::Signal, "SIGNAL")] {
            let block = style.split(&format!("pub const {name}: Tokens")).nth(1).expect(name);
            let block = block.split("};").next().unwrap();
            let [desk, off, ink, agent] = p.hex();
            for (key, v) in [("desk", desk), ("dot_off", off), ("ink", ink), ("agent", agent)] {
                assert!(block.contains(&format!("    {key}: 0x{v:06X},")), "{name}.{key} = {v:06X}");
            }
        }
    }

    #[test]
    fn the_shader_uses_the_same_numbers() {
        let src = include_str!("heart.wgsl");
        for (name, v) in [
            ("PERIOD", PERIOD),
            ("DUB_DELAY", DUB_DELAY),
            ("DUB_GAIN", DUB_GAIN),
            ("ATTACK", ATTACK),
            ("SPEED", SPEED),
            ("REACH", REACH),
            ("LIFT", LIFT),
            ("YAW", YAW),
            ("ELEVATION", ELEVATION),
            ("DOT", DOT),
            ("SWELL", SWELL),
            ("BASE", BASE),
            ("PEAK_FROM", PEAK_FROM),
            ("PEAK_MIX", PEAK_MIX),
            ("OUTRO_SWEEP", OUTRO_SWEEP),
            ("OUTRO_DROP", OUTRO_DROP),
            ("OUTRO_LAG", OUTRO_LAG),
            ("OUTRO_EDGE", OUTRO_EDGE),
            ("OUTRO_KICK", OUTRO_KICK),
        ] {
            let line = src.lines().find(|l| l.starts_with(&format!("const {name}: f32 = "))).unwrap_or_else(|| panic!("{name} missing"));
            let num: f32 = line.rsplit('=').next().unwrap().trim().trim_end_matches(';').parse().unwrap();
            assert!((num - v).abs() < 1e-5, "{name}: shader {num}, Rust {v}");
        }
        assert!(src.contains(&format!("const VIGNETTE: vec2f = vec2f({:.2}, {:.2});", VIGNETTE.0, VIGNETTE.1)));
    }

    #[test]
    fn shader_parses_and_validates() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(include_str!("heart.wgsl")).unwrap_or_else(|e| panic!("{e}"));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
    }

    #[test]
    fn the_outro_drops_dots_by_distance_from_the_wake_point() {
        let reach = 1000.0;
        // The front: the wake point at once, the farthest corner at the end of the sweep, linear between.
        assert_eq!(drop_start(0.0, reach), 0.0);
        assert!((drop_start(500.0, reach) - OUTRO_SWEEP * 0.5).abs() < 1e-6);
        assert_eq!(drop_start(reach * 2.0, reach), OUTRO_SWEEP, "clamped at the corner");
        // A dot is untouched before the front, kicks and fades while it passes, gone after.
        let d = 400.0;
        let at = drop_start(d, reach);
        assert_eq!(dot_outro(d, reach, at - 0.01), (1.0, 1.0, 0.0));
        let (a, size, kick) = dot_outro(d, reach, at + OUTRO_DROP * 0.5);
        assert!((a - 0.5).abs() < 1e-4 && (size - 0.75).abs() < 1e-4 && (kick - 1.0).abs() < 1e-4, "{a} {size} {kick}");
        assert_eq!(dot_outro(d, reach, at + OUTRO_DROP), (0.0, 0.0, 0.0));
        // Nearer dots go first.
        assert!(dot_outro(100.0, reach, 0.07).0 < dot_outro(600.0, reach, 0.07).0);
        // The whole outro fits the brief's 450-700 ms.
        assert!((0.45..=0.7 + 1e-6).contains(&OUTRO_LEN), "{OUTRO_LEN}");
        // A dot's exit is a narrow band behind the front (a fifth of the sweep at most).
        assert!(OUTRO_DROP <= OUTRO_SWEEP * 0.2);
    }

    #[test]
    fn the_desk_opens_only_where_the_dots_are_gone() {
        let reach = 1200.0;
        for d in [0.0, 200.0, 650.0, 1199.0] {
            for i in 0..=140 {
                let t = i as f32 * 0.005;
                let hole = hole_alpha(d, reach, t);
                assert!((0.0..=1.0).contains(&hole));
                if hole < 1.0 {
                    // The dot resting here is gone before its desk opens.
                    let (a, _, _) = dot_outro(d, reach, t);
                    assert_eq!(a, 0.0, "d {d} t {t}: the dot ({a}) over an opening hole ({hole})");
                }
            }
        }
        // Monotone, and fully open everywhere at the end.
        assert!(hole_alpha(300.0, reach, 0.2) >= hole_alpha(300.0, reach, 0.3));
        assert_eq!(hole_alpha(reach, reach, OUTRO_LEN), 0.0);
        assert_eq!(hole_alpha(0.0, reach, 0.0), 1.0);
        assert!((reach_of_corner() - (960f32.hypot(540.0))).abs() < 1e-3);
    }

    fn reach_of_corner() -> f32 {
        reach(1920.0, 1080.0, 960.0, 540.0)
    }

    #[test]
    fn the_outro_frame_reveals_the_desktop_around_the_wake_point() {
        let mut s = Show::new(0.0, 0.0, false, Palette::Graphite);
        s.leave(1.0, [80.0, 50.0], false);
        assert!(s.leaving() && !s.left(1.0 + OUTRO_LEN - 0.01) && s.left(1.0 + OUTRO_LEN));
        assert!(s.animating(1.2));
        // A second wake does not restart it.
        s.leave(1.3, [0.0, 0.0], false);
        let u = s.uniforms(1.0 + OUTRO_SWEEP * 0.6, 320.0, 200.0, 1.0);
        assert!(u.leaving() && u.clear() == [0.0; 4]);
        let px = paint(&u);
        let at = |x: usize, y: usize| px[y * 320 + x];
        assert_eq!(at(80, 50)[3], 0.0, "open at the wake point");
        assert_eq!(at(319, 199)[3], 1.0, "the far corner still desk");
        // Premultiplied throughout.
        assert!(px.iter().all(|p| p[0] <= p[3] + 1e-6 && p[2] <= p[3] + 1e-6));
        assert!(paint(&s.uniforms(1.0 + OUTRO_LEN, 320.0, 200.0, 1.0)).iter().all(|p| p[3] == 0.0));
    }

    #[test]
    fn reduce_motion_leaves_with_a_plain_fade() {
        let mut s = Show::new(0.0, 0.0, true, Palette::Paper);
        assert!(!s.animating(5.0));
        s.leave(5.0, [10.0, 10.0], true);
        assert!(s.animating(5.0), "the fade needs frames even when frozen");
        let u = s.uniforms(5.0 + OUTRO_PLAIN * 0.5, 100.0, 100.0, 1.0);
        assert!(!u.leaving(), "no wave");
        assert!(u.grid[1] > 0.4 && u.grid[1] < 0.6, "{}", u.grid[1]);
        assert_eq!(plain_alpha(0.0), 1.0);
        assert_eq!(plain_alpha(OUTRO_PLAIN), 0.0);
        assert!(!s.left(5.0 + OUTRO_PLAIN - 0.01) && s.left(5.0 + OUTRO_PLAIN));
    }

    #[test]
    fn the_cpu_frame_has_lit_dots_on_the_desk() {
        let s = Show::new(0.0, 0.0, true, Palette::Graphite);
        let u = s.uniforms(0.0, 320.0, 200.0, 1.0);
        let px = paint(&u);
        let bg = rgb(0x191918);
        let lit = px.iter().filter(|p| p[0] > bg[0] + 0.05).count();
        assert!(lit > 100, "{lit} lit px");
        // The corners stay desk (vignette).
        assert!((px[0][0] - bg[0]).abs() < 1e-3 && px[0][3] == 1.0);
        // Fade 0 is clear.
        let clear = Show::new(0.0, 1.0, true, Palette::Graphite);
        assert!(paint(&clear.uniforms(0.0, 32.0, 20.0, 1.0)).iter().all(|p| p[3] == 0.0 && p[0] == 0.0));
    }
}
