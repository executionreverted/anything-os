//! Orb: a rotating 3D dot sphere (Fibonacci sphere), the agent's body. Monochrome; dot size and
//! brightness follow depth. Red appears only when the agent needs the user (alerts).
//! Motion is integrated (phase += spin * dt), so changing state never scrambles the dots.
//! States:
//!   idle      slow turn; every 9 s one latitude band glints
//!   thinking  bands counter-rotate; one larger dot orbits the equator like a playhead
//!   tool      a tool is running: the sphere flattens into a fast-spinning disc ("writing")
//!   listening ripples
//!   alert     rotation freezes; dots turn red in a 3-step pulse
//!   offline   dots fall into a dim pile and stay there
//!   reply     a ring of dots expands and fades in 3 steps when the answer arrives
use gpui::{div, prelude::*, px, Div, Rgba};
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

const N: usize = 150;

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
}

impl Orb {
    pub fn new() -> Self {
        Self {
            phase: 0.0,
            spin: 0.3,
            swirl: 0.0,
            swirl_phase: 0.0,
            flat: 0.0,
            mode: Mode::Idle,
            mode_since: Instant::now(),
            last: Instant::now(),
            ring: None,
        }
    }

    /// The answer arrived: one expanding ring.
    pub fn pulse_ring(&mut self) {
        self.ring = Some(Instant::now());
    }

    /// True while a gesture still needs every frame. `dt` is the frame step in seconds.
    pub fn animating(&mut self, _dt: f32) -> bool {
        self.ring.map_or(false, |r| r.elapsed().as_secs_f32() < 0.4)
            || (self.mode == Mode::Offline && self.mode_since.elapsed().as_secs_f32() < 0.9)
            || (self.flat > 0.01 && self.flat < 0.99)
    }

    /// `size` is the orb's square box in px. Returns a box of that size with absolutely positioned dots.
    pub fn sphere(&mut self, t: f32, mode: Mode, size: f32) -> Div {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        if mode != self.mode {
            self.mode = mode;
            self.mode_since = now;
        }
        let since = (now - self.mode_since).as_secs_f32();
        let ease = |rate: f32| 1.0 - (-dt * rate).exp();

        let (spin_to, swirl_to, flat_to) = match mode {
            Mode::Idle => (0.3, 0.0, 0.0),
            Mode::Thinking => (1.5, 0.9, 0.0),
            Mode::Tool => (3.2, 0.0, 1.0),
            Mode::Listening => (0.6, 0.0, 0.0),
            Mode::Alert | Mode::Offline => (0.0, 0.0, 0.0),
        };
        self.spin += (spin_to - self.spin) * ease(if mode == Mode::Alert { 14.0 } else { 3.0 });
        self.swirl += (swirl_to - self.swirl) * ease(4.0);
        // Flattening takes ~250 ms either way.
        self.flat += (flat_to - self.flat) * ease(12.0);
        self.phase = (self.phase + dt * self.spin) % TAU;
        self.swirl_phase = (self.swirl_phase + dt * 1.3) % TAU;

        let golden = PI * (3.0 - 5f32.sqrt());
        let radius = size * 0.40;
        let c = size / 2.0;
        let tilt = 0.42f32;
        let (st, ct) = tilt.sin_cos();
        let base_dot = (size / 30.0).max(1.4);
        // Offline: dots fall under "gravity" over 0.8 s into the bottom third.
        let fall = if mode == Mode::Offline { (since / 0.8).clamp(0.0, 1.0).powi(2) } else { 0.0 };
        // Idle glint: one band lights up for 0.6 s every 9 s.
        let glint_band = if mode == Mode::Idle && t % 9.0 < 0.6 { Some(((t / 9.0).floor() * 1.7).sin() * 0.8) } else { None };

        // x, y, z, radius scale, playhead, glint
        let mut pts: Vec<(f32, f32, f32, f32, bool, bool)> = Vec::with_capacity(N + 1);
        for i in 0..N {
            let y = 1.0 - (i as f32 / (N - 1) as f32) * 2.0;
            let ring = (1.0 - y * y).max(0.0).sqrt();
            // Latitude bands counter-rotate while thinking.
            let theta = golden * i as f32 + self.phase + self.swirl * y * self.swirl_phase.sin() * TAU * 0.25;
            let (x, z) = (theta.cos() * ring, theta.sin() * ring);
            let y = y * (1.0 - 0.7 * self.flat);
            let (mut y2, z2) = (y * ct - z * st, y * st + z * ct);
            let mut x2 = x;
            if fall > 0.0 {
                let h = ((i as f32 * 12.9898).sin() * 43758.545).fract().abs();
                let pile_y = 0.55 + 0.4 * h;
                y2 += (pile_y - y2) * fall;
                x2 *= 1.0 - 0.15 * fall;
            }
            let r_scale = if mode == Mode::Listening {
                let wave = (t * 7.0 + i as f32 * 0.61).sin() * (t * 2.3 + y * 4.0).sin();
                1.0 + 0.13 * wave
            } else {
                1.0
            };
            let glint = glint_band.map_or(false, |b| (y - b).abs() < 0.12);
            pts.push((x2, y2, z2, r_scale, false, glint));
        }
        if mode == Mode::Thinking {
            // The playhead: one larger dot orbiting the equator, 1 revolution per 1.2 s.
            let a = t * TAU / 1.2;
            let (x, z) = (a.cos() * 1.06, a.sin() * 1.06);
            pts.push((x, -z * st, z * ct, 1.0, true, false));
        }
        // Paint back to front.
        pts.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));

        let alert = mode == Mode::Alert;
        // Alert pulse in 3 steps of 300 ms: 0.4, 1.0, 0.4.
        let pulse = if alert { [0.4, 1.0, 0.4][((since * 1000.0 / 300.0) as usize) % 3] } else { 1.0 };
        let dim = if mode == Mode::Offline { 0.3 } else { 1.0 };

        let mut dots: Vec<Div> = pts
            .into_iter()
            .map(|(x, y, z, rs, playhead, glint)| {
                let depth = (z + 1.0) / 2.0; // 0 = back, 1 = front
                let mut d = base_dot * (0.45 + 0.75 * depth);
                let mut a = (0.08 + 0.92 * depth.powf(1.6)) * dim * pulse;
                if glint {
                    a = a.max(0.95);
                }
                // red: NEEDS-YOU (the alert orb; the same #ff2a1a as style::red)
                let (r, g, b) = if alert { (1.0, 0.165, 0.1) } else { (0.95, 0.95, 0.95) };
                if playhead {
                    d = base_dot * 1.5;
                    a = 0.35 + 0.65 * depth;
                }
                let px_ = c + x * radius * rs - d / 2.0;
                let py_ = c + y * radius * rs - d / 2.0;
                div().absolute().left(px(px_)).top(px(py_)).size(px(d)).rounded_full().bg(Rgba { r, g, b, a })
            })
            .collect();

        // Reply ring: 24 dots, 1.0x -> 1.4x radius in 3 steps of 120 ms, fading.
        if let Some(start) = self.ring {
            let step = (start.elapsed().as_secs_f32() / 0.12) as usize;
            if step < 3 {
                let scale = [1.08, 1.24, 1.4][step];
                let a = [0.8, 0.45, 0.15][step];
                let d = base_dot * 0.9;
                for k in 0..24 {
                    let ang = k as f32 / 24.0 * TAU;
                    let (x, y) = (c + ang.cos() * radius * scale - d / 2.0, c + ang.sin() * radius * scale - d / 2.0);
                    dots.push(div().absolute().left(px(x)).top(px(y)).size(px(d)).rounded_full().bg(Rgba { r: 0.95, g: 0.95, b: 0.95, a }));
                }
            } else {
                self.ring = None;
            }
        }

        div().relative().size(px(size)).flex_none().children(dots)
    }
}
