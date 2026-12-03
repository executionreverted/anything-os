//! Loudness measures used to normalise the bank (design §7.2), on mono signals.
//!
//! - `lufs_m_max`: the highest BS.1770 momentary loudness (K-weighted, 400 ms window), for cues of
//!   400 ms or more.
//! - `peak_rms_db`: the highest RMS of the K-weighted signal over a 50 ms window, in dBFS, for the
//!   clicks, ticks and pips that are too short for a 400 ms window.
//!
//! Both windows slide one sample at a time, and the signal is zero-padded by one window so a
//! short cue is measured as heard: followed by silence.

/// Biquad in f64, direct form I is plenty for an offline measure.
#[derive(Clone, Copy)]
struct Stage {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Stage {
    fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Stage { b, a, x: [0.0; 2], y: [0.0; 2] }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// The two BS.1770 K-weighting stages (head shelf, then RLB high-pass), derived for any rate
/// from the analogue prototype as libebur128 does. At 48 kHz they match the published table.
fn k_weighting(sr: f64) -> [Stage; 2] {
    let pi = std::f64::consts::PI;

    let (f0, gain_db, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (pi * f0 / sr).tan();
    let vh = 10f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Stage::new(
        [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
        [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    );

    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (pi * f0 / sr).tan();
    let a0 = 1.0 + k / q + k * k;
    let highpass = Stage::new([1.0, -2.0, 1.0], [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0]);

    [shelf, highpass]
}

/// Highest mean square of the K-weighted signal over any `window_ms` window.
fn max_mean_square(x: &[f32], sr: f32, window_ms: f32) -> f64 {
    let [mut s1, mut s2] = k_weighting(sr as f64);
    let w = ((window_ms / 1000.0 * sr) as usize).max(1);
    let power: Vec<f64> = x
        .iter()
        .copied()
        .chain(std::iter::repeat_n(0.0, w))
        .map(|v| {
            let y = s2.run(s1.run(v as f64));
            y * y
        })
        .collect();
    let mut acc: f64 = power[..w].iter().sum();
    let mut best = acc;
    for n in w..power.len() {
        acc += power[n] - power[n - w];
        best = best.max(acc);
    }
    (best / w as f64).max(1e-20)
}

pub fn lufs_m_max(x: &[f32], sr: f32) -> f32 {
    (-0.691 + 10.0 * max_mean_square(x, sr, 400.0).log10()) as f32
}

pub fn peak_rms_db(x: &[f32], sr: f32) -> f32 {
    (10.0 * max_mean_square(x, sr, 50.0).log10()) as f32
}

pub fn db(amplitude: f32) -> f32 {
    20.0 * amplitude.max(1e-10).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k_weighting_matches_bs1770_at_48k() {
        let [s1, s2] = k_weighting(48_000.0);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(close(s1.b[0], 1.53512485958697) && close(s1.b[1], -2.69169618940638));
        assert!(close(s1.b[2], 1.19839281085285));
        assert!(close(s1.a[0], -1.69065929318241) && close(s1.a[1], 0.73248077421585));
        assert!(close(s2.a[0], -1.99004745483398) && close(s2.a[1], 0.99007225036621));
    }

    #[test]
    fn a_1k_sine_reads_as_bs1770_says() {
        // BS.1770: a 0 dBFS 997 Hz sine reads −3.01 LUFS, so −20 dBFS reads about −23. The
        // K-weighted RMS has no −0.691 offset: the shelf adds that much at 1 kHz.
        let sr = 48_000.0;
        let x: Vec<f32> = (0..sr as usize * 2)
            .map(|n| 0.1 * (std::f32::consts::TAU * 997.0 * n as f32 / sr).sin())
            .collect();
        assert!((lufs_m_max(&x, sr) + 23.0).abs() < 0.1, "{}", lufs_m_max(&x, sr));
        assert!((peak_rms_db(&x, sr) + 22.3).abs() < 0.2, "{}", peak_rms_db(&x, sr));
    }
}
