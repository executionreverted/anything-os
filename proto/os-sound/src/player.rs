//! The mixer that runs inside the audio callback: 8 voices, priority stealing with a 3 ms fade,
//! constant-power pan clamped to ±0.4 and a soft clip above −6 dBFS. It never allocates while
//! mixing: voices share the bank's buffers and the slots are fixed.
use crate::bank::Class;
use std::f32::consts::FRAC_PI_4;
use std::sync::Arc;

pub const VOICES: usize = 8;
const STEAL_FADE_MS: f32 = 3.0;
const PAN_LIMIT: f32 = 0.4;
/// −6 dBFS: the knee of the soft clip.
const KNEE: f32 = 0.5;

pub struct Voice {
    pcm: Arc<[f32]>,
    pos: usize,
    gain: [f32; 2],
    class: Class,
    /// Start order, to steal the oldest of the lowest class.
    seq: u64,
    /// Samples left in a steal fade, out of `fade_len`.
    fade: Option<u32>,
}

impl Voice {
    /// `pan` is −1 (left) .. 1 (right); it is clamped to ±0.4. `level` is the output gain.
    pub fn new(pcm: Arc<[f32]>, class: Class, pan: f32, level: f32) -> Voice {
        let [l, r] = pan_gains(pan);
        Voice { pcm, pos: 0, gain: [l * level, r * level], class, seq: 0, fade: None }
    }

    fn done(&self) -> bool {
        self.pos >= self.pcm.len() || self.fade == Some(0)
    }
}

/// Constant-power gains for a pan position.
pub fn pan_gains(pan: f32) -> [f32; 2] {
    let angle = (pan.clamp(-PAN_LIMIT, PAN_LIMIT) + 1.0) * FRAC_PI_4;
    [angle.cos(), angle.sin()]
}

pub fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a <= KNEE {
        x
    } else {
        x.signum() * (KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh())
    }
}

pub struct Mixer {
    voices: [Option<Voice>; VOICES],
    /// Stolen voices finishing their fade.
    fading: [Option<Voice>; VOICES],
    fade_len: u32,
    next_seq: u64,
}

impl Mixer {
    pub fn new(sample_rate: u32) -> Mixer {
        Mixer {
            voices: Default::default(),
            fading: Default::default(),
            fade_len: ((STEAL_FADE_MS / 1000.0 * sample_rate as f32) as u32).max(1),
            next_seq: 0,
        }
    }

    /// Starts `v`. When every slot is busy it steals the oldest voice of the lowest class, as long
    /// as that class does not outrank `v`; otherwise `v` is dropped and this returns false.
    pub fn add(&mut self, mut v: Voice) -> bool {
        v.seq = self.next_seq;
        self.next_seq += 1;
        if let Some(slot) = self.voices.iter_mut().find(|s| s.is_none()) {
            *slot = Some(v);
            return true;
        }
        let victim = (0..VOICES)
            .filter_map(|i| self.voices[i].as_ref().map(|old| (i, old.class, old.seq)))
            .min_by_key(|&(_, class, seq)| (class, seq));
        match victim {
            Some((i, class, _)) if class <= v.class => {
                let mut old = self.voices[i].replace(v).expect("victim slot is busy");
                old.fade = Some(self.fade_len);
                if let Some(slot) = self.fading.iter_mut().find(|s| s.is_none()) {
                    *slot = Some(old);
                }
                true
            }
            _ => false,
        }
    }

    /// Mixes the next `out.len() / 2` stereo frames into `out` (interleaved L R), replacing it.
    pub fn render(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let fade_len = self.fade_len as f32;
        for slot in self.voices.iter_mut().chain(self.fading.iter_mut()) {
            let Some(v) = slot else { continue };
            for frame in out.as_chunks_mut::<2>().0 {
                if v.done() {
                    break;
                }
                let mut s = v.pcm[v.pos];
                if let Some(left) = v.fade.as_mut() {
                    s *= *left as f32 / fade_len;
                    *left -= 1;
                }
                frame[0] += s * v.gain[0];
                frame[1] += s * v.gain[1];
                v.pos += 1;
            }
            if v.done() {
                *slot = None;
            }
        }
        for s in out.iter_mut() {
            *s = soft_clip(*s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(class: Class, len: usize) -> Voice {
        Voice::new(vec![0.25; len].into(), class, 0.0, 1.0)
    }

    #[test]
    fn pan_is_constant_power_and_clamped() {
        for p in [-1.0, -0.4, 0.0, 0.2, 1.0] {
            let [l, r] = pan_gains(p);
            assert!((l * l + r * r - 1.0).abs() < 1e-6);
        }
        assert_eq!(pan_gains(-1.0), pan_gains(-0.4));
        let [l, r] = pan_gains(0.4);
        assert!(r > l && l > 0.4, "a hard pan still keeps the far side");
    }

    #[test]
    fn soft_clip_is_transparent_below_minus_6_and_bounded() {
        assert_eq!(soft_clip(0.4), 0.4);
        assert!(soft_clip(0.8) < 0.8 && soft_clip(0.8) > KNEE);
        assert!(soft_clip(10.0) <= 1.0 && soft_clip(-10.0) >= -1.0);
    }

    #[test]
    fn stealing_respects_priority_and_fades() {
        let mut m = Mixer::new(48_000);
        for _ in 0..VOICES {
            assert!(m.add(voice(Class::Ui, 48_000)));
        }
        // A Micro cue cannot steal from Ui; an Attention cue can.
        assert!(!m.add(voice(Class::Micro, 100)));
        assert!(m.add(voice(Class::Attention, 48_000)));
        assert_eq!(m.fading.iter().flatten().count(), 1);
        // The stolen voice is gone after its 3 ms fade (144 frames at 48 kHz).
        let mut out = vec![0.0; 2 * 200];
        m.render(&mut out);
        assert_eq!(m.fading.iter().flatten().count(), 0);
        assert_eq!(m.voices.iter().flatten().count(), VOICES);
    }

    #[test]
    fn voices_end_and_free_their_slot() {
        let mut m = Mixer::new(48_000);
        m.add(voice(Class::Agent, 10));
        let mut out = vec![0.0; 2 * 16];
        m.render(&mut out);
        assert!(m.voices.iter().chain(&m.fading).all(Option::is_none));
        assert!(out[..20].iter().all(|s| *s > 0.0) && out[20..].iter().all(|s| *s == 0.0));
    }
}
