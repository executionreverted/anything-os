//! Orb: the agent's body, painted as dots on one canvas. Monochrome; red appears only when the agent
//! needs the user (alerts).
//!
//! At rest it is a still dot-matrix sphere, like the glyphs on the dock keys: dots on a square grid
//! inside the disc, sized and lit by one key light at 11 o'clock, so the sphere reads by halftone alone.
//! Nothing moves at rest and nothing asks for frames.
//!   idle      the lit matrix sphere
//!   alert     the same sphere in red, after a 3-step pulse (300 ms each), then static
//!   offline   the matrix switched off: unlit dots and one dim ring of dots at the rim
//!
//! While the agent works the matrix gives way (MORPH) to a turning 3D dot sphere (Fibonacci sphere,
//! dot size and brightness by depth). Its motion is integrated (phase += spin * dt), so changing state
//! never scrambles the dots, and it slows down as it fades back into the matrix.
//!   thinking  bands counter-rotate; one larger dot orbits the equator like a playhead
//!   tool      a tool is running: the sphere flattens into a fast-spinning disc ("writing")
//!   listening ripples
//!
//! reply: a ring of dots expands and fades in 3 steps when the answer arrives (any state).
//!
//! Glyph matrix: at rest the matrix can show real state instead of the sphere (a `Face`, chosen by
//! activity.rs): a timer's minutes (its seconds in the last minute) inside a ring of what is left, a
//! progress ring with its percent, a check when something finished, a recording's dot, a caller's
//! initial, or the initial of a notification that needs the user (the only red face). The face
//! morphs in and out over the same grid (MORPH, snapped under reduce motion); a new digit steps in
//! place, and a still face asks for no frames.
use gpui::{canvas, fill, point, prelude::*, px, Bounds, Canvas, Pixels, Rgba, Window};
use os_ui::look::look;
use os_ui::motion::{Animated, Preset, Spring};
use os_ui::style;
use std::f32::consts::{PI, TAU};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Idle,
    Thinking,
    Tool,
    Listening,
    Alert,
    Offline,
}

impl Mode {
    /// The still matrix states.
    fn rests(self) -> bool {
        matches!(self, Mode::Idle | Mode::Alert | Mode::Offline)
    }
}

/// Dots on the turning sphere.
const N: usize = 150;
/// Grid cells across the orb's box (the matrix pitch is `size / GRID`, rounded to whole pixels).
const GRID: f32 = 13.0;
/// A face's finer grid (two 5×7 figures and a ring fit inside the same disc).
const FACE_GRID: f32 = 19.0;
/// The sphere's radius as a share of the box.
const RADIUS: f32 = 0.40;
/// The key light: up-left and toward the viewer (design §5.2), normalized.
const LIGHT: (f32, f32, f32) = (-0.4682, -0.5722, 0.7283);
/// The alert pulse: 3 steps of 300 ms, then static.
const PULSE: [f32; 3] = [0.4, 1.0, 0.4];
const PULSE_STEP: f32 = 0.3;

/// One dot: centre, diameter, colour.
type Dot = (f32, f32, f32, Rgba);

/// What the face's middle shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mask {
    /// 0-99 (one digit centered).
    Digits(u8),
    /// A 5×7 letter (dotmatrix).
    Letter(char),
    /// A recording: a solid dot.
    Rec,
    /// Media: a note.
    Note,
    /// Finished.
    Check,
    /// Only the ring.
    Blank,
}

/// The matrix showing state (module comment): its middle, a ring filled clockwise from 12 o'clock
/// (None: no ring), and red only when it needs the user.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Face {
    pub mask: Mask,
    pub ring: Option<f32>,
    pub red: bool,
}

/// A note, 5×7 (bit 4 is the leftmost dot).
const NOTE: [u8; 7] = [0b00110, 0b00101, 0b00100, 0b00100, 0b01100, 0b11100, 0b11000];

/// A character's 5×7 rows (the dock keys' dot font).
fn glyph(c: char) -> [u8; 7] {
    crate::dotmatrix::body_rows(c).unwrap_or([0; 7])
}

impl Mask {
    /// The lit cells, as (column, row) offsets from the matrix's middle.
    fn cells(self) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        let mut put = |rows: &[u8], width: i32, x0: i32, y0: i32| {
            for (r, bits) in rows.iter().enumerate() {
                for c in 0..width {
                    if bits & (1 << (width - 1 - c)) != 0 {
                        out.push((x0 + c, y0 + r as i32));
                    }
                }
            }
        };
        match self {
            Mask::Digits(n) if n < 10 => put(&glyph(char::from(b'0' + n)), 5, -2, -3),
            Mask::Digits(n) => {
                let n = n.min(99);
                put(&glyph(char::from(b'0' + n / 10)), 5, -5, -3);
                put(&glyph(char::from(b'0' + n % 10)), 5, 1, -3);
            }
            Mask::Letter(c) => put(&glyph(c), 5, -2, -3),
            Mask::Note => put(&NOTE, 5, -2, -3),
            Mask::Rec => out.extend((-3..=3).flat_map(|j| (-3..=3).map(move |i| (i, j))).filter(|(i, j)| i * i + j * j <= 10)),
            Mask::Check => out.extend([(-5, 0), (-4, 1), (-3, 2), (-2, 3), (-1, 2), (0, 1), (1, 0), (2, -1), (3, -2), (4, -3)]),
            Mask::Blank => {}
        }
        out
    }
}

pub struct Orb {
    phase: f32,
    spin: f32,
    swirl: f32,
    swirl_phase: f32,
    flat: f32,
    mode: Mode,
    mode_since: Instant,
    last: Instant,
    ring: Option<Instant>,
    /// 0 = the turning sphere, 1 = the still matrix.
    rest: Spring,
    /// On the matrix: 1 = the lit sphere, 0 = switched off (offline).
    lit: Spring,
    /// 1 = the matrix shows `face`, 0 = the sphere.
    face_amt: Spring,
    /// The face shown (kept while it morphs away).
    face: Option<Face>,
}

impl Orb {
    pub fn new() -> Self {
        Self {
            phase: 0.0,
            spin: 0.0,
            swirl: 0.0,
            swirl_phase: 0.0,
            flat: 0.0,
            mode: Mode::Idle,
            mode_since: Instant::now(),
            last: Instant::now(),
            ring: None,
            rest: Spring::ratio(Preset::Morph, 1.0),
            lit: Spring::ratio(Preset::Morph, 1.0),
            face_amt: Spring::ratio(Preset::Morph, 0.0),
            face: None,
        }
    }

    /// The answer arrived: one expanding ring.
    pub fn pulse_ring(&mut self) {
        if look().turbo {
            return;
        }
        self.ring = Some(Instant::now());
    }

    /// True while a gesture still needs every frame (the springs step as the orb is drawn, so the
    /// single-window desktop, which never asks, animates the same).
    pub fn animating(&mut self, _dt: f32) -> bool {
        let since = self.mode_since.elapsed().as_secs_f32();
        !self.rest.at_rest()
            || !self.lit.at_rest()
            || !self.face_amt.at_rest()
            || self.ring.map_or(false, |r| r.elapsed().as_secs_f32() < 0.4)
            || (self.mode == Mode::Alert && since < PULSE_STEP * PULSE.len() as f32 && !look().turbo)
            // The sphere is still on screen and unflattening.
            || (self.rest.get() < 1.0 && self.flat > 0.01 && self.flat < 0.99)
    }

    /// `size` is the orb's square box in px. Returns a canvas of that size that paints the dots.
    /// `face` shows on the still matrix (the caller passes a resting mode with it).
    pub fn sphere(&mut self, t: f32, mode: Mode, size: f32, face: Option<Face>) -> Canvas<()> {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        // The first step after rest is one frame long, not the time spent resting (design §6.1).
        let spring_dt = if self.rest.at_rest() && self.lit.at_rest() && self.face_amt.at_rest() { 1.0 / 60.0 } else { dt };
        // Turbo: never the turning sphere, only the still matrix in the mode's colour.
        let turbo = look().turbo;
        if mode != self.mode {
            self.mode = mode;
            self.mode_since = now;
            self.rest.to(if mode.rests() || turbo { 1.0 } else { 0.0 });
            self.lit.to(if mode == Mode::Offline { 0.0 } else { 1.0 });
        }
        let reduce = look().reduce_motion;
        self.rest.step(spring_dt, reduce);
        self.lit.step(spring_dt, reduce);
        match face {
            Some(f) => {
                self.face = Some(f);
                self.face_amt.to(1.0);
            }
            None => self.face_amt.to(0.0),
        }
        self.face_amt.step(spring_dt, reduce);
        if face.is_none() && self.face_amt.at_rest() {
            self.face = None;
        }
        let since = (now - self.mode_since).as_secs_f32();
        let rest = self.rest.get().clamp(0.0, 1.0);

        let mut dots: Vec<Dot> = Vec::with_capacity(N + 160);
        if rest < 1.0 {
            self.turning(t, dt, size, 1.0 - rest, &mut dots);
        } else if self.rest.at_rest() {
            // Settled into the matrix: the sphere is not drawn and starts again from a stop.
            self.spin = 0.0;
            self.swirl = 0.0;
        }
        if rest > 0.0 {
            // Alert: 0.4, 1.0, 0.4, then lit for as long as the ask waits.
            let alert = mode == Mode::Alert;
            let pulse = if alert && !turbo { PULSE.get((since / PULSE_STEP) as usize).copied().unwrap_or(1.0) } else { 1.0 };
            let amount = if self.face.is_some() { self.face_amt.get().clamp(0.0, 1.0) } else { 0.0 };
            // The face crossfades with the sphere's matrix inside the same disc.
            matrix(size, self.lit.get().clamp(0.0, 1.0), alert, rest * pulse * (1.0 - amount), &mut dots);
            if let Some(f) = self.face.filter(|_| amount > 0.0) {
                face_matrix(size, f, rest * amount, &mut dots);
            }
        }
        self.reply_ring(size, &mut dots);

        canvas(
            |_, _, _| {},
            move |b: Bounds<Pixels>, _, window: &mut Window, _| {
                let (ox, oy) = (f32::from(b.origin.x), f32::from(b.origin.y));
                for (x, y, d, color) in &dots {
                    let bounds = Bounds::new(point(px(ox + x - d / 2.0), px(oy + y - d / 2.0)), gpui::size(px(*d), px(*d)));
                    window.paint_quad(fill(bounds, *color).corner_radii(px(d / 2.0)));
                }
            },
        )
        .size(px(size))
        .flex_none()
    }

    /// The turning sphere, at opacity `alpha`.
    fn turning(&mut self, t: f32, dt: f32, size: f32, alpha: f32, out: &mut Vec<Dot>) {
        let mode = self.mode;
        let ease = |rate: f32| 1.0 - (-dt * rate).exp();
        let (spin_to, swirl_to, flat_to) = match mode {
            Mode::Thinking => (1.5, 0.9, 0.0),
            Mode::Tool => (3.2, 0.0, 1.0),
            Mode::Listening => (0.6, 0.0, 0.0),
            // Fading into the matrix, it comes to a stop.
            Mode::Idle | Mode::Alert | Mode::Offline => (0.0, 0.0, 0.0),
        };
        self.spin += (spin_to - self.spin) * ease(3.0);
        self.swirl += (swirl_to - self.swirl) * ease(4.0);
        // Flattening takes ~250 ms either way.
        self.flat += (flat_to - self.flat) * ease(12.0);
        self.phase = (self.phase + dt * self.spin) % TAU;
        self.swirl_phase = (self.swirl_phase + dt * 1.3) % TAU;

        let golden = PI * (3.0 - 5f32.sqrt());
        let radius = size * RADIUS;
        let c = size / 2.0;
        let (st, ct) = 0.42f32.sin_cos();
        let base_dot = (size / 30.0).max(1.4);

        // x, y, z, radius scale, playhead
        let mut pts: Vec<(f32, f32, f32, f32, bool)> = Vec::with_capacity(N + 1);
        for i in 0..N {
            let y = 1.0 - (i as f32 / (N - 1) as f32) * 2.0;
            let ring = (1.0 - y * y).max(0.0).sqrt();
            // Latitude bands counter-rotate while thinking.
            let theta = golden * i as f32 + self.phase + self.swirl * y * self.swirl_phase.sin() * TAU * 0.25;
            let (x, z) = (theta.cos() * ring, theta.sin() * ring);
            let y = y * (1.0 - 0.7 * self.flat);
            let (y2, z2) = (y * ct - z * st, y * st + z * ct);
            let r_scale = if mode == Mode::Listening {
                let wave = (t * 7.0 + i as f32 * 0.61).sin() * (t * 2.3 + y * 4.0).sin();
                1.0 + 0.13 * wave
            } else {
                1.0
            };
            pts.push((x, y2, z2, r_scale, false));
        }
        if mode == Mode::Thinking {
            // The playhead: one larger dot orbiting the equator, 1 revolution per 1.2 s.
            let a = t * TAU / 1.2;
            let (x, z) = (a.cos() * 1.06, a.sin() * 1.06);
            pts.push((x, -z * st, z * ct, 1.0, true));
        }
        // Paint back to front.
        pts.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
        let ink = style::text();
        out.extend(pts.into_iter().map(|(x, y, z, rs, playhead)| {
            let depth = (z + 1.0) / 2.0; // 0 = back, 1 = front
            let (d, a) = if playhead {
                (base_dot * 1.5, 0.35 + 0.65 * depth)
            } else {
                // The lit side (left) is a touch brighter (design §5.2).
                (base_dot * (0.45 + 0.75 * depth), (0.08 + 0.92 * depth.powf(1.6) + 0.08 * (-x).max(0.0)).min(1.0))
            };
            (c + x * radius * rs, c + y * radius * rs, d, Rgba { a: a * alpha, ..ink })
        }));
    }

    /// Reply ring: 24 dots, 1.08x -> 1.4x radius in 3 steps of 120 ms, fading.
    fn reply_ring(&mut self, size: f32, out: &mut Vec<Dot>) {
        let Some(start) = self.ring else { return };
        let step = (start.elapsed().as_secs_f32() / 0.12) as usize;
        if step >= 3 {
            self.ring = None;
            return;
        }
        let (radius, c) = (size * RADIUS, size / 2.0);
        let scale = [1.08, 1.24, 1.4][step];
        let a = [0.8, 0.45, 0.15][step];
        let d = (size / 30.0).max(1.4) * 0.9;
        let ink = style::text();
        out.extend((0..24).map(|k| {
            let ang = k as f32 / 24.0 * TAU;
            (c + ang.cos() * radius * scale, c + ang.sin() * radius * scale, d, Rgba { a, ..ink })
        }));
    }
}

/// The still matrix sphere: dots on a square grid inside the disc. `lit` blends the switched-off look
/// (0: faint unlit dots, a dim rim ring) into the lit sphere (1: dot size and brightness by the key
/// light); `alpha` is the layer's opacity.
fn matrix(size: f32, lit: f32, alert: bool, alpha: f32, out: &mut Vec<Dot>) {
    if alpha <= 0.0 {
        return;
    }
    let radius = size * RADIUS;
    // Whole pixels, like the key glyphs: an integer pitch, and every dot snapped to the pixel grid.
    let pitch = (size / GRID).round().max(2.0);
    let c = size / 2.0;
    // red: NEEDS-YOU (the permission ask)
    let ink = if alert { style::red() } else { style::text() };
    let k = (radius / pitch) as i32 + 1;
    for j in -k..=k {
        for i in -k..=k {
            let (x, y) = (i as f32 * pitch, j as f32 * pitch);
            let dist = (x * x + y * y).sqrt();
            // A cell needs room for its whole dot: no lone tips on the axes.
            if dist > radius - 0.5 {
                continue;
            }
            let (nx, ny) = (x / radius, y / radius);
            let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
            let light = (nx * LIGHT.0 + ny * LIGHT.1 + nz * LIGHT.2).max(0.0);
            let (on_d, on_a) = (0.22 + 0.50 * light, 0.30 + 0.70 * light);
            let (off_d, off_a) = if dist > radius - pitch * 0.95 { (0.34, 0.36) } else { (0.28, 0.10) };
            let d = (pitch * (off_d + (on_d - off_d) * lit)).round().max(1.0);
            let a = off_a + (on_a - off_a) * lit;
            let snap = |v: f32| (v - d / 2.0).round() + d / 2.0;
            out.push((snap(c + x), snap(c + y), d, Rgba { a: a * alpha, ..ink }));
        }
    }
}

/// A face on its finer grid: the mask's cells lit, the rim a ring filled clockwise from 12 o'clock, the
/// rest a calm field of faint dots; `alpha` is the layer's opacity.
fn face_matrix(size: f32, face: Face, alpha: f32, out: &mut Vec<Dot>) {
    let radius = size * RADIUS;
    let pitch = (size / FACE_GRID).round().max(2.0);
    let c = size / 2.0;
    // red: NEEDS-YOU (a notification waits for the user)
    let ink = if face.red { style::red() } else { style::text() };
    let cells = face.mask.cells();
    let k = (radius / pitch) as i32 + 1;
    for j in -k..=k {
        for i in -k..=k {
            let (x, y) = (i as f32 * pitch, j as f32 * pitch);
            let dist = (x * x + y * y).sqrt();
            if dist > radius - 0.5 {
                continue;
            }
            let (d, a) = if cells.contains(&(i, j)) {
                (0.75, 1.0)
            } else if let Some(ring) = face.ring.filter(|_| dist > radius - pitch * 0.95) {
                let turn = x.atan2(-y).rem_euclid(TAU) / TAU;
                if turn < ring { (0.6, 0.9) } else { (0.35, 0.2) }
            } else {
                (0.3, 0.14)
            };
            let d = (pitch * d).round().max(1.0);
            let snap = |v: f32| (v - d / 2.0).round() + d / 2.0;
            out.push((snap(c + x), snap(c + y), d, Rgba { a: a * alpha, ..ink }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dots(size: f32, lit: f32) -> Vec<Dot> {
        let mut out = Vec::new();
        matrix(size, lit, false, 1.0, &mut out);
        out
    }

    #[test]
    fn matrix_is_lit_from_the_upper_left() {
        let d = dots(76.0, 1.0);
        let c = 38.0;
        let upper_left = d.iter().filter(|p| p.0 < c && p.1 < c).map(|p| p.2).sum::<f32>();
        let lower_right = d.iter().filter(|p| p.0 > c && p.1 > c).map(|p| p.2).sum::<f32>();
        assert!(upper_left > lower_right * 1.5, "{upper_left} vs {lower_right}");
        // Every dot stays inside the disc and leaves a gap to its neighbours.
        let pitch = (76.0 / GRID).round();
        assert!(d.iter().all(|p| p.2 < pitch * 0.8 && ((p.0 - c).powi(2) + (p.1 - c).powi(2)).sqrt() <= 76.0 * RADIUS + 0.5));
    }

    #[test]
    fn offline_is_a_dim_ring_never_a_pile() {
        let d = dots(76.0, 0.0);
        let c = 38.0;
        let pitch = (76.0 / GRID).round();
        let rim = |p: &Dot| ((p.0 - c).powi(2) + (p.1 - c).powi(2)).sqrt() > 76.0 * RADIUS - pitch * 0.95;
        // Symmetric top/bottom: nothing collects at the bottom.
        let top = d.iter().filter(|p| p.1 < c).count();
        let bottom = d.iter().filter(|p| p.1 > c).count();
        assert_eq!(top, bottom);
        assert!(d.iter().all(|p| p.3.a <= 0.4));
        assert!(d.iter().filter(|p| rim(p)).all(|p| p.3.a > d.iter().filter(|q| !rim(q)).map(|q| q.3.a).fold(0.0, f32::max)));
    }

    #[test]
    fn rest_asks_for_no_frames() {
        let mut orb = Orb::new();
        let _ = orb.sphere(0.0, Mode::Idle, 76.0, None);
        assert!(!orb.animating(1.0 / 60.0));
        // Working: the sphere takes over, then settles back into the matrix and stops asking.
        let _ = orb.sphere(0.0, Mode::Thinking, 76.0, None);
        assert!(orb.animating(1.0 / 60.0));
        let _ = orb.sphere(0.1, Mode::Offline, 76.0, None);
        for _ in 0..40 {
            orb.last -= std::time::Duration::from_millis(100);
            let _ = orb.sphere(0.1, Mode::Offline, 76.0, None);
        }
        assert!(!orb.animating(1.0 / 60.0));
        assert_eq!((orb.rest.get(), orb.lit.get()), (1.0, 0.0));
    }

    fn face_dots(face: Face) -> Vec<Dot> {
        let mut out = Vec::new();
        face_matrix(76.0, face, 1.0, &mut out);
        out
    }

    #[test]
    fn every_face_fits_inside_the_ring() {
        let radius = 76.0 * RADIUS;
        let pitch = (76.0 / FACE_GRID).round();
        for mask in [Mask::Digits(88), Mask::Digits(7), Mask::Letter('M'), Mask::Letter('W'), Mask::Rec, Mask::Note, Mask::Check] {
            let cells = mask.cells();
            assert!(!cells.is_empty(), "{mask:?}");
            for (i, j) in cells {
                let d = ((i as f32 * pitch).powi(2) + (j as f32 * pitch).powi(2)).sqrt();
                assert!(d <= radius - pitch * 0.95, "{mask:?} ({i}, {j}) runs into the ring");
            }
        }
        // Two digits side by side with a column between them.
        assert!(Mask::Digits(10).cells().iter().all(|(i, _)| *i != 0));
    }

    #[test]
    fn the_ring_fills_clockwise_from_the_top() {
        let lit = |ring: f32| face_dots(Face { mask: Mask::Blank, ring: Some(ring), red: false }).iter().filter(|d| d.3.a > 0.5).count();
        let full = lit(1.0);
        assert!(full >= 20, "{full}");
        assert_eq!(lit(0.0), 0);
        assert!((lit(0.5) as i32 - full as i32 / 2).abs() <= 2);
        // A quarter lights the upper right.
        let c = 38.0;
        let quarter = face_dots(Face { mask: Mask::Blank, ring: Some(0.25), red: false });
        assert!(quarter.iter().filter(|d| d.3.a > 0.5).all(|d| d.0 >= c - 1.0 && d.1 <= c + 1.0));
    }

    #[test]
    fn only_a_face_that_needs_the_user_is_red() {
        let r = style::red();
        let red = |red: bool| face_dots(Face { mask: Mask::Letter('A'), ring: None, red }).iter().any(|d| (d.3.r - r.r).abs() + (d.3.g - r.g).abs() + (d.3.b - r.b).abs() < 1e-3);
        assert!(red(true));
        assert!(!red(false));
    }

    #[test]
    fn a_still_face_asks_for_no_frames() {
        let mut orb = Orb::new();
        let face = Face { mask: Mask::Digits(25), ring: Some(0.4), red: false };
        let _ = orb.sphere(0.0, Mode::Idle, 76.0, Some(face));
        assert!(orb.animating(1.0 / 60.0));
        for _ in 0..40 {
            orb.last -= std::time::Duration::from_millis(100);
            let _ = orb.sphere(0.0, Mode::Idle, 76.0, Some(face));
        }
        assert!(!orb.animating(1.0 / 60.0));
        // A new digit steps in place without frames.
        let _ = orb.sphere(0.0, Mode::Idle, 76.0, Some(Face { mask: Mask::Digits(24), ..face }));
        assert!(!orb.animating(1.0 / 60.0));
    }
}
