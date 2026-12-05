//! The agent's edge light: a soft bloom along all four screen edges whose colour says what the agent
//! is doing. It is the field's one coloured element (an owner decision; the rest stays achromatic).
//!
//! - A state the agent stays in (working, needs you, listening, offline) has a steady tone: it fades
//!   in, then breathes slowly. Offline pulses once and holds dim instead.
//! - A moment (a reply arrived, an error) flashes once over whatever is steady.
//! - Idle is dark and draws nothing.
//!
//! The light is additive and premultiplied (`Edge::light`), so a fading tone and a flash simply sum.
//! The shader draws the bloom analytically into the low-res field texture (field.wgsl `edge_glow`).
//!
//! Tiers: Full breathes. A Lean frame costs ~33 ms of CPU at 1080p (llvmpipe), so Lean does not
//! breathe: it steps fades, flashes and pulses at `LEAN_FPS` keyframes (each over within 1.6 s) and
//! holds a steady tone at its mean, drawing nothing. The still tier draws the tone as it holds.

use crate::ipc::Mode;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    /// Thinking or running a tool.
    Working,
    /// A permission request waits for the user (the red ledger's NEEDS-YOU).
    NeedsYou,
    /// Voice input is open.
    Listening,
    /// The agent is unreachable: one deep pulse, then a dim hold.
    Offline,
    /// An error: one deep pulse that fades out.
    Error,
    /// A reply arrived: a brief white flash.
    Done,
}

/// How a tone looks: colour (sRGB 0..255), peak strength at the very edge (0..1), and the breathing
/// period in seconds (0: it does not breathe).
pub struct Look {
    pub rgb: [f32; 3],
    pub peak: f32,
    pub breathe_s: f32,
}

/// The palette, the one place to tune the edge light (design review). NEEDS-YOU uses the ledger red
/// (os_ui `style::red`, #ff2a1a).
pub const PALETTE: [(Tone, Look); 6] = [
    (Tone::Working, Look { rgb: [255.0, 140.0, 48.0], peak: 0.16, breathe_s: 4.0 }),
    (Tone::NeedsYou, Look { rgb: [255.0, 42.0, 26.0], peak: 0.34, breathe_s: 2.2 }),
    (Tone::Listening, Look { rgb: [64.0, 200.0, 240.0], peak: 0.28, breathe_s: 3.2 }),
    (Tone::Offline, Look { rgb: [150.0, 16.0, 16.0], peak: 0.36, breathe_s: 0.0 }),
    (Tone::Error, Look { rgb: [190.0, 20.0, 16.0], peak: 0.40, breathe_s: 0.0 }),
    (Tone::Done, Look { rgb: [255.0, 255.0, 255.0], peak: 0.22, breathe_s: 0.0 }),
];

/// Lean draws the edge light's changes at this rate (stop-motion keyframes; nothing while it holds).
pub const LEAN_FPS: f32 = 5.0;
/// A steady tone fades in over this long; the one it replaces fades out over `FADE_OUT_S`.
const RISE_S: f32 = 0.6;
const FADE_OUT_S: f32 = 0.5;
/// Breathing swings between this share of the peak and the peak.
const BREATHE_LOW: f32 = 0.6;
/// A pulse (offline, error) rises over `PULSE_RISE_S` and falls over `PULSE_FALL_S`; offline holds at
/// `OFFLINE_HOLD` of its peak after it.
const PULSE_RISE_S: f32 = 0.2;
const PULSE_FALL_S: f32 = 1.4;
const OFFLINE_HOLD: f32 = 0.3;
/// The reply flash: a quick rise, then it fades out.
const FLASH_RISE_S: f32 = 0.08;
const FLASH_FALL_S: f32 = 0.9;

pub fn look(tone: Tone) -> &'static Look {
    &PALETTE.iter().find(|(t, _)| *t == tone).expect("every tone has a look").1
}

impl Tone {
    /// The steady tone of an agent state (None: dark).
    pub fn of(mode: Mode) -> Option<Tone> {
        match mode {
            Mode::Thinking | Mode::Tool => Some(Tone::Working),
            Mode::Alert => Some(Tone::NeedsYou),
            Mode::Listening => Some(Tone::Listening),
            Mode::Offline => Some(Tone::Offline),
            Mode::Idle | Mode::Reply | Mode::Stage => None,
        }
    }

    /// A moment from the shell (`{"t":"edge","flash":...}`).
    pub fn flash(name: &str) -> Option<Tone> {
        match name {
            "done" => Some(Tone::Done),
            "error" => Some(Tone::Error),
            _ => None,
        }
    }

    /// Seconds after its start when the tone stops changing (None: it breathes on).
    fn settles(self, breathe: bool) -> Option<f32> {
        match self {
            Tone::Offline | Tone::Error => Some(PULSE_RISE_S + PULSE_FALL_S),
            Tone::Done => Some(FLASH_RISE_S + FLASH_FALL_S),
            _ if breathe && look(self).breathe_s > 0.0 => None,
            _ => Some(RISE_S),
        }
    }

    /// Strength as a share of the peak, `t` seconds after the tone started; without `breathe` a
    /// breathing tone holds at its mean.
    fn level(self, t: f32, breathe: bool) -> f32 {
        let t = t.max(0.0);
        match self {
            Tone::Offline | Tone::Error => {
                let hold = if self == Tone::Offline { OFFLINE_HOLD } else { 0.0 };
                if t < PULSE_RISE_S {
                    smooth(t / PULSE_RISE_S)
                } else {
                    hold + (1.0 - hold) * (1.0 - smooth((t - PULSE_RISE_S) / PULSE_FALL_S))
                }
            }
            Tone::Done if t < FLASH_RISE_S => t / FLASH_RISE_S,
            Tone::Done => (1.0 - (t - FLASH_RISE_S) / FLASH_FALL_S).max(0.0).powi(2),
            _ => {
                let period = look(self).breathe_s;
                let swing = match (period > 0.0, breathe) {
                    (false, _) => 1.0,
                    (true, false) => (1.0 + BREATHE_LOW) / 2.0,
                    (true, true) => BREATHE_LOW + (1.0 - BREATHE_LOW) * (0.5 - 0.5 * (std::f32::consts::TAU * t / period).cos()),
                };
                smooth(t / RISE_S) * swing
            }
        }
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The edge light's state. Times are seconds on the field clock.
pub struct Edge {
    /// Steady tones breathe (Full only).
    breathe: bool,
    /// The agent state's tone and when it began.
    steady: Option<(Tone, f32)>,
    /// The steady tone has stopped changing (its rise or pulse is over); it holds from here.
    steady_settled: bool,
    /// The tone it replaced, its level when replaced, and when.
    fading: Option<(Tone, f32, f32)>,
    flash: Option<(Tone, f32)>,
}

impl Edge {
    pub fn new(breathe: bool) -> Self {
        Self { breathe, steady: None, steady_settled: false, fading: None, flash: None }
    }

    /// The agent state changed: its tone takes over, the old one fades out. True when it changed.
    pub fn set(&mut self, tone: Option<Tone>, now: f32) -> bool {
        if self.steady.map(|(t, _)| t) == tone {
            return false;
        }
        self.fading = self.steady.map(|(t, start)| (t, t.level(now - start, self.breathe), now));
        self.steady = tone.map(|t| (t, now));
        self.steady_settled = false;
        true
    }

    pub fn flash(&mut self, tone: Tone, now: f32) {
        self.flash = Some((tone, now));
    }

    /// The light at `now`: colour × strength, summed over what shows (0..1 per channel).
    pub fn light(&self, now: f32) -> [f32; 3] {
        let parts = [
            self.steady.map(|(t, start)| (t, t.level(now - start, self.breathe))),
            self.fading.map(|(t, from, start)| (t, from * (1.0 - smooth((now - start) / FADE_OUT_S)))),
            self.flash.filter(|(_, start)| now >= *start).map(|(t, start)| (t, t.level(now - start, self.breathe))),
        ];
        let mut out = [0.0; 3];
        for (tone, level) in parts.into_iter().flatten() {
            let l = look(tone);
            for (o, c) in out.iter_mut().zip(l.rgb) {
                *o += c / 255.0 * l.peak * level;
            }
        }
        out
    }

    /// The steady tone as it holds, without fades, flashes or breathing (the still tier draws once).
    pub fn held(&self) -> [f32; 3] {
        let Some((tone, _)) = self.steady else { return [0.0; 3] };
        let l = look(tone);
        let level = tone.level(f32::MAX, false);
        l.rgb.map(|c| c / 255.0 * l.peak * level)
    }

    /// When the last change in progress ends (a fade, a flash, a pulse, a rise), if one is. A change
    /// stays here until `expire` drops it, so it is never in the past once that ran: the event loop
    /// sleeps until this time, and a past one would wake it at once, forever.
    pub fn settles_at(&self) -> Option<f32> {
        let steady = self.steady.filter(|_| !self.steady_settled);
        let steady = steady.and_then(|(t, start)| t.settles(self.breathe).map(|s| start + s));
        let fading = self.fading.map(|(_, _, start)| start + FADE_OUT_S);
        let flash = self.flash.and_then(|(t, start)| t.settles(self.breathe).map(|s| start + s));
        [steady, fading, flash].into_iter().flatten().reduce(f32::max)
    }

    /// The light changes at `now`: something breathes, fades, flashes or pulses.
    pub fn animating(&self, now: f32) -> bool {
        let breathing = self.steady.is_some_and(|(t, _)| t.settles(self.breathe).is_none());
        breathing || self.settles_at().is_some_and(|end| now < end)
    }

    /// Drops what has ended by `now`, and marks a steady tone that stopped changing as held. True
    /// when something did (the frame showing its end is owed).
    pub fn expire(&mut self, now: f32) -> bool {
        let mut ended = false;
        let risen = self.steady.is_some_and(|(t, start)| t.settles(self.breathe).is_some_and(|s| now >= start + s));
        if risen && !self.steady_settled {
            self.steady_settled = true;
            ended = true;
        }
        if self.fading.is_some_and(|(_, _, start)| now >= start + FADE_OUT_S) {
            self.fading = None;
            ended = true;
        }
        if self.flash.is_some_and(|(t, start)| t.settles(self.breathe).is_some_and(|s| now >= start + s)) {
            self.flash = None;
            ended = true;
        }
        ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strength(e: &Edge, now: f32) -> f32 {
        e.light(now).iter().sum()
    }

    #[test]
    fn every_tone_has_one_look() {
        for tone in [Tone::Working, Tone::NeedsYou, Tone::Listening, Tone::Offline, Tone::Error, Tone::Done] {
            assert_eq!(PALETTE.iter().filter(|(t, _)| *t == tone).count(), 1, "{tone:?}");
        }
    }

    #[test]
    fn idle_is_dark_and_still() {
        let mut e = Edge::new(true);
        assert!(!e.set(Tone::of(Mode::Idle), 0.0));
        assert_eq!(e.light(5.0), [0.0; 3]);
        assert!(!e.animating(5.0));
        assert_eq!(e.settles_at(), None);
    }

    #[test]
    fn working_fades_in_then_breathes_amber() {
        let mut e = Edge::new(true);
        assert!(e.set(Tone::of(Mode::Thinking), 0.0));
        assert!(!e.set(Tone::of(Mode::Tool), 1.0), "thinking and tool share the tone");
        assert_eq!(strength(&e, 0.0), 0.0);
        let [r, g, b] = e.light(2.0);
        assert!(r > g && g > b && b > 0.0, "amber: {r} {g} {b}");
        // It breathes: trough at whole periods, peak at half.
        let (low, high) = (strength(&e, 4.0), strength(&e, 6.0));
        assert!((low / high - BREATHE_LOW).abs() < 1e-3, "{low} {high}");
        assert!(e.animating(100.0));
    }

    #[test]
    fn going_idle_fades_the_tone_out_then_holds() {
        let mut e = Edge::new(true);
        e.set(Some(Tone::NeedsYou), 0.0);
        let before = strength(&e, 3.0);
        e.set(None, 3.0);
        assert!((strength(&e, 3.0) - before).abs() < 1e-6, "no jump");
        assert!(strength(&e, 3.25) < before);
        assert_eq!(e.settles_at(), Some(3.0 + FADE_OUT_S));
        assert!(e.expire(3.0 + FADE_OUT_S));
        assert_eq!(e.light(4.0), [0.0; 3]);
        assert!(!e.animating(4.0));
        assert_eq!(e.held(), [0.0; 3]);
        e.set(Some(Tone::Offline), 5.0);
        assert!(e.held()[0] > 0.0 && e.held()[0] < look(Tone::Offline).peak);
    }

    #[test]
    fn lean_holds_a_steady_tone_at_its_mean() {
        let mut e = Edge::new(false);
        e.set(Some(Tone::Working), 0.0);
        assert!(e.animating(0.3) && !e.animating(RISE_S));
        assert_eq!(e.settles_at(), Some(RISE_S));
        assert!(!e.expire(RISE_S - 0.01));
        assert!(e.expire(RISE_S), "the frame showing the risen tone is owed");
        assert_eq!(e.settles_at(), None, "then nothing is pending");
        assert!(!e.expire(100.0) && !e.animating(100.0));
        assert_eq!(e.light(RISE_S), e.light(100.0));
        assert_eq!(e.light(100.0), e.held());
    }

    #[test]
    fn offline_pulses_once_then_holds_dim() {
        let mut e = Edge::new(true);
        e.set(Tone::of(Mode::Offline), 0.0);
        let peak = strength(&e, PULSE_RISE_S);
        let end = e.settles_at().unwrap();
        assert!(e.animating(end - 0.01) && !e.animating(end));
        assert!((strength(&e, end) / peak - OFFLINE_HOLD).abs() < 1e-3);
        assert!((strength(&e, end + 30.0) / peak - OFFLINE_HOLD).abs() < 1e-3, "holds");
        assert!(e.expire(end) && e.settles_at().is_none(), "and nothing is pending once it holds");
    }

    #[test]
    fn flashes_sum_over_the_steady_tone_and_end() {
        let mut e = Edge::new(true);
        e.set(Some(Tone::Working), 0.0);
        e.flash(Tone::flash("done").unwrap(), 10.0);
        let [r, g, b] = e.light(10.0 + FLASH_RISE_S);
        assert!(b > 0.2 && r > b, "white over amber: {r} {g} {b}");
        assert!(!e.expire(10.5));
        assert!(e.expire(11.0));
        assert!(Tone::flash("nope").is_none());
        e.set(None, 20.0);
        e.expire(21.0);
        e.flash(Tone::Error, 30.0);
        assert!(strength(&e, 30.0 + PULSE_RISE_S) > 0.3);
        assert!(strength(&e, 30.0 + PULSE_RISE_S + PULSE_FALL_S) < 1e-6, "an error does not hold");
    }
}
