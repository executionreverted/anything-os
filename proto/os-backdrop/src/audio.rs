//! The oscilloscope's ear: the default output's monitor, read through PipeWire's `pw-record` at
//! 8 kHz mono 16-bit (16 kB/s), so the trace can follow what plays. It runs only while the
//! oscilloscope moves on screen (scene/mod.rs `Engine::listen`); a reader thread cuts the stream
//! into windows of `WINDOW` samples and keeps the last one. Without pw-record the scope just idles.

use crate::scene::scope::Sound;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Samples per window (32 ms at 8 kHz).
pub const WINDOW: usize = 256;
const RATE: &str = "8000";
/// Below this RMS the output counts as silent.
pub const SILENCE: f32 = 0.004;
/// A window older than this is stale (the stream stalled or ended).
const STALE: Duration = Duration::from_millis(300);

pub struct Tap {
    child: Child,
    last: Arc<Mutex<Option<(Instant, Sound)>>>,
}

impl Tap {
    pub fn start() -> Option<Self> {
        let mut child = Command::new("pw-record")
            .args(["-P", "{ stream.capture.sink = true }", "--rate", RATE, "--channels", "1", "--format", "s16", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| log::info!("oscilloscope: no pw-record ({e}), idling"))
            .ok()?;
        let mut out = child.stdout.take()?;
        let last = Arc::new(Mutex::new(None));
        let shared = last.clone();
        std::thread::Builder::new()
            .name("scope-tap".into())
            .spawn(move || {
                let mut buf = [0u8; WINDOW * 2];
                while out.read_exact(&mut buf).is_ok() {
                    let samples: Vec<i16> = buf.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                    if let Ok(mut l) = shared.lock() {
                        *l = Some((Instant::now(), analyse(&samples)));
                    }
                }
            })
            .ok()?;
        Some(Self { child, last })
    }

    /// The last window, if it is fresh and not silent.
    pub fn sound(&self) -> Option<Sound> {
        let l = self.last.lock().ok()?;
        l.as_ref().filter(|(at, s)| at.elapsed() < STALE && s.level >= SILENCE).map(|(_, s)| s.clone())
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // The reader thread ends with the pipe.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A window's level (RMS) and its waveform from the first rising zero crossing in its first half
/// (so a steady tone draws the same trace every window), the rest padded by wrapping.
pub fn analyse(samples: &[i16]) -> Sound {
    let v: Vec<f32> = samples.iter().map(|&s| s as f32 / 32768.0).collect();
    if v.is_empty() {
        return Sound::default();
    }
    let level = (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
    let start = (1..v.len() / 2).find(|&i| v[i - 1] < 0.0 && v[i] >= 0.0).unwrap_or(0);
    let n = v.len() / 2;
    let wave = (0..n).map(|i| v[(start + i) % v.len()]).collect();
    Sound { level, wave }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_reads_as_its_level_and_starts_on_a_rising_edge() {
        let tone: Vec<i16> = (0..WINDOW).map(|i| ((i as f32 * 0.3 + 1.0).sin() * 16000.0) as i16).collect();
        let s = analyse(&tone);
        assert!((s.level - 16000.0 / 32768.0 / 2f32.sqrt()).abs() < 0.02, "{}", s.level);
        assert_eq!(s.wave.len(), WINDOW / 2);
        assert!(s.wave[0] >= 0.0 && s.wave[0] < 0.2 && s.wave[1] > s.wave[0], "triggered on the rise");
        let quiet = analyse(&[0i16; WINDOW]);
        assert!(quiet.level < SILENCE);
        assert_eq!(analyse(&[]), Sound::default());
    }
}
