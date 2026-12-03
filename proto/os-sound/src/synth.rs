//! Synthesis primitives. Every cue is a mono `Buf` built by layering these voices at a given
//! sample rate; nothing is sampled from files. Times are in milliseconds, levels are linear.
use std::f32::consts::TAU;

/// D major pentatonic (D E F# A B) plus the two out-of-key error notes.
pub mod pitch {
    pub const D5: f32 = 587.33;
    pub const E5: f32 = 659.26;
    pub const FS5: f32 = 739.99;
    pub const A5: f32 = 880.0;
    pub const B5: f32 = 987.77;
    pub const D6: f32 = 1174.66;
    pub const E6: f32 = 1318.51;
    /// Out of key: used only by the error cue.
    pub const B4: f32 = 493.88;
    /// Out of key: used only by the error cue.
    pub const GS4: f32 = 415.30;
}

/// Linear attack, then an exponential decay with time constant `decay`.
#[derive(Clone, Copy)]
pub struct Env {
    pub attack: f32,
    pub decay: f32,
}

pub const fn env(attack: f32, decay: f32) -> Env {
    Env { attack, decay }
}

/// A voice stops once its envelope has decayed under −100 dB.
const SILENT: f32 = 1e-5;

/// One bell partial: frequency ratio, amplitude and decay time constant (ms).
#[derive(Clone, Copy)]
pub struct Partial {
    pub ratio: f32,
    pub amp: f32,
    pub decay: f32,
}

/// The glass voice: partials 1 / 2 / 3.01 / 4.17.
pub const GLASS: [Partial; 4] = [
    Partial { ratio: 1.0, amp: 1.0, decay: 380.0 },
    Partial { ratio: 2.0, amp: 0.32, decay: 210.0 },
    Partial { ratio: 3.01, amp: 0.16, decay: 130.0 },
    Partial { ratio: 4.17, amp: 0.07, decay: 80.0 },
];

/// xorshift32: deterministic noise, so every render of a cue is identical.
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Rng(seed.wrapping_mul(2_654_435_761) | 1)
    }

    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// RBJ biquad, transposed direct form II.
#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    /// RBJ intermediates: (alpha, cos w).
    fn rbj(sr: f32, hz: f32, q: f32) -> (f32, f32) {
        let w = TAU * hz.min(sr * 0.45) / sr;
        (w.sin() / (2.0 * q), w.cos())
    }

    fn bandpass(sr: f32, hz: f32, q: f32) -> Self {
        let (al, c) = Self::rbj(sr, hz, q);
        let a0 = 1.0 + al;
        Self::from_coeffs(al / a0, 0.0, -al / a0, -2.0 * c / a0, (1.0 - al) / a0)
    }

    fn lowpass(sr: f32, hz: f32, q: f32) -> Self {
        let (al, c) = Self::rbj(sr, hz, q);
        let a0 = 1.0 + al;
        let b = (1.0 - c) / a0;
        Self::from_coeffs(b / 2.0, b, b / 2.0, -2.0 * c / a0, (1.0 - al) / a0)
    }

    fn highpass(sr: f32, hz: f32, q: f32) -> Self {
        let (al, c) = Self::rbj(sr, hz, q);
        let a0 = 1.0 + al;
        let b = (1.0 + c) / a0;
        Self::from_coeffs(b / 2.0, -b, b / 2.0, -2.0 * c / a0, (1.0 - al) / a0)
    }

    fn from_coeffs(b0: f32, b1: f32, b2: f32, a1: f32, a2: f32) -> Self {
        Self { b0, b1, b2, a1, a2, z1: 0.0, z2: 0.0 }
    }

    /// Swaps the coefficients and keeps the state (for swept filters).
    fn retune(&mut self, o: Biquad) {
        (self.b0, self.b1, self.b2, self.a1, self.a2) = (o.b0, o.b1, o.b2, o.a1, o.a2);
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Exponential glide from `f0` to `f1` over `ms`.
fn glide(t_ms: f32, f0: f32, f1: f32, ms: f32) -> f32 {
    f0 * (f1 / f0).powf((t_ms / ms.max(1e-3)).min(1.0))
}

/// A mono buffer under construction.
pub struct Buf {
    pub sr: f32,
    pub x: Vec<f32>,
}

impl Buf {
    pub fn new(sr: f32, ms: f32) -> Self {
        Buf { sr, x: vec![0.0; (ms / 1000.0 * sr) as usize] }
    }

    fn index(&self, ms: f32) -> usize {
        ((ms / 1000.0 * self.sr) as usize).min(self.x.len())
    }

    /// Adds `e(t)·f(t)` from `at` on (t in ms since `at`) until the envelope has decayed away.
    /// The decay runs as a per-sample multiply, so long tails cost no `exp` calls.
    fn add(&mut self, at: f32, e: Env, mut f: impl FnMut(f32) -> f32) {
        let s0 = self.index(at);
        let ms_per_sample = 1000.0 / self.sr;
        let attack = (e.attack / ms_per_sample).max(1.0);
        let fall = (-ms_per_sample / e.decay).exp();
        let mut level = 1.0f32;
        for (i, v) in self.x[s0..].iter_mut().enumerate() {
            let i = i as f32;
            let amp = if i < attack {
                i / attack
            } else {
                let a = level;
                level *= fall;
                a
            };
            if amp < SILENT && i >= attack {
                break;
            }
            *v += amp * f(i * ms_per_sample);
        }
    }

    /// Two-operator FM blip: carrier `f`, modulator at `ratio·f` with an index that decays from
    /// `index` with time constant `index_decay`.
    #[allow(clippy::too_many_arguments)]
    pub fn fm(&mut self, at: f32, f: f32, ratio: f32, index: f32, index_decay: f32, e: Env, gain: f32) {
        let sr = self.sr;
        let (mut pc, mut pm) = (0.0f32, 0.0f32);
        self.add(at, e, |t| {
            pm += TAU * f * ratio / sr;
            pc += TAU * f / sr;
            let idx = index * (-t / index_decay).exp();
            gain * (pc + idx * pm.sin()).sin()
        });
    }

    /// Additive bell built from `partials`. Each partial is a rotating phasor (f64, so it does
    /// not drift over a long tail) instead of a `sin` per sample.
    pub fn bell(&mut self, at: f32, f: f32, partials: &[Partial], attack: f32, gain: f32) {
        for p in partials {
            let (s, c) = (std::f64::consts::TAU * (f * p.ratio) as f64 / self.sr as f64).sin_cos();
            let (mut re, mut im) = (1.0f64, 0.0f64);
            self.add(at, env(attack, p.decay), |_| {
                let out = im as f32;
                (re, im) = (re * c - im * s, re * s + im * c);
                gain * p.amp * out
            });
        }
    }

    /// Band-passed white noise whose centre glides from `f0` to `f1` over `glide_ms`.
    #[allow(clippy::too_many_arguments)]
    pub fn noise(&mut self, at: f32, f0: f32, f1: f32, glide_ms: f32, q: f32, e: Env, gain: f32, seed: u32) {
        let sr = self.sr;
        let mut rng = Rng::new(seed);
        let mut bq = Biquad::bandpass(sr, f0, q);
        let mut n = 0u32;
        self.add(at, e, |t| {
            if n.is_multiple_of(32) && f0 != f1 {
                bq.retune(Biquad::bandpass(sr, glide(t, f0, f1, glide_ms), q));
            }
            n += 1;
            gain * bq.run(rng.next())
        });
    }

    /// A dry unpitched click: a very short band of noise around `hz`.
    pub fn click(&mut self, at: f32, hz: f32, q: f32, decay: f32, gain: f32, seed: u32) {
        self.noise(at, hz, hz, 1.0, q, env(0.1, decay), gain, seed);
    }

    /// Band-limited square (odd harmonics below 6 kHz), gated to `dur` with a 4 ms release.
    pub fn square(&mut self, at: f32, f: f32, dur: f32, decay: f32, gain: f32) {
        let harmonics: Vec<f32> = (0..).map(|k| (2 * k + 1) as f32).take_while(|k| f * k < 6000.0).collect();
        self.add(at, env(1.0, decay), |t| {
            if t >= dur {
                return 0.0;
            }
            let release = ((dur - t) / 4.0).min(1.0);
            let v: f32 = harmonics.iter().map(|k| (TAU * f * k * t / 1000.0).sin() / k).sum();
            gain * release * v
        });
    }

    /// A small Schroeder room (4 damped combs and 2 allpasses) mixed in at `wet`.
    pub fn room(&mut self, wet: f32, feedback: f32) {
        let scale = self.sr / 48_000.0;
        let delay = |d: usize| ((d as f32 * scale) as usize).max(1);
        let mut y = vec![0.0f32; self.x.len()];
        for d in [1557, 1617, 1491, 1422].map(delay) {
            let (mut line, mut i, mut damp) = (vec![0.0f32; d], 0, 0.0f32);
            for (n, out) in y.iter_mut().enumerate() {
                let o = line[i];
                damp = o * 0.7 + damp * 0.3;
                line[i] = self.x[n] + damp * feedback;
                i = (i + 1) % d;
                *out += o * 0.25;
            }
        }
        for d in [225, 556].map(delay) {
            let (mut line, mut i) = (vec![0.0f32; d], 0);
            for v in y.iter_mut() {
                let b = line[i];
                line[i] = *v + b * 0.5;
                *v = b - *v * 0.5;
                i = (i + 1) % d;
            }
        }
        for (x, w) in self.x.iter_mut().zip(y) {
            *x += wet * w;
        }
    }

    pub fn lowpass(&mut self, hz: f32) {
        self.filter(Biquad::lowpass(self.sr, hz, std::f32::consts::FRAC_1_SQRT_2));
    }

    pub fn highpass(&mut self, hz: f32) {
        self.filter(Biquad::highpass(self.sr, hz, std::f32::consts::FRAC_1_SQRT_2));
    }

    fn filter(&mut self, mut bq: Biquad) {
        for v in self.x.iter_mut() {
            *v = bq.run(*v);
        }
    }

    /// Linear fade over the last `ms`, so a tail cut by the buffer end never clicks.
    pub fn fade_out(&mut self, ms: f32) {
        let n = ((ms / 1000.0 * self.sr) as usize).min(self.x.len());
        let len = self.x.len();
        for i in 0..n {
            self.x[len - 1 - i] *= i as f32 / n as f32;
        }
    }

    /// Drops the tail that stays more than 60 dB under the peak.
    pub fn trim(&mut self) {
        let floor = self.peak() * 1e-3;
        let end = self.x.iter().rposition(|v| v.abs() > floor).map_or(0, |i| i + 1);
        self.x.truncate(end);
    }

    pub fn peak(&self) -> f32 {
        self.x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }
}
