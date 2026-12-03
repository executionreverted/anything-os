//! The cue palette (design §7.3): what each cue is, its loudness target and its recipe.
//!
//! `TARGETS` is the single source of the cue count: `Cue` discriminants index into it. Every cue
//! is synthesised at the device's sample rate, trimmed, then normalised to its target, so the
//! recipes below only shape the sound and never set the final level.
use crate::loudness::{lufs_m_max, peak_rms_db};
use crate::synth::{env, pitch::*, Buf, Partial, GLASS};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cue {
    Submit,
    Reply,
    Permission,
    Error,
    Notify,
    Birth,
    Tool,
    TilePrint,
    DockOpen,
    DockClose,
    MenuOpen,
    MenuSelect,
    DragLift,
    DragSnap,
    DragDrop,
    AtticIn,
    AtticOut,
    KeyA,
    KeyB,
    KeyC,
    KeySpace,
    KeyBack,
    VolTick,
    Slide,
}

/// Mixer priority, lowest first: a new cue may steal a voice of its own class or below.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Micro,
    Ui,
    Agent,
    Attention,
}

/// Loudness target. Cues of 400 ms or more use the momentary LUFS maximum; shorter cues use the
/// K-weighted 50 ms peak RMS in dBFS (see loudness.rs).
#[derive(Clone, Copy, Debug)]
pub enum Target {
    LufsM(f32),
    PeakRms(f32),
}

impl Target {
    pub fn value(self) -> f32 {
        match self {
            Target::LufsM(v) | Target::PeakRms(v) => v,
        }
    }

    /// Measures `x` the way this target is defined.
    pub fn measure(self, x: &[f32], sr: f32) -> f32 {
        match self {
            Target::LufsM(_) => lufs_m_max(x, sr),
            Target::PeakRms(_) => peak_rms_db(x, sr),
        }
    }
}

pub struct Spec {
    pub cue: Cue,
    /// File and command-line name.
    pub name: &'static str,
    pub class: Class,
    pub target: Target,
}

const fn spec(cue: Cue, name: &'static str, class: Class, target: Target) -> Spec {
    Spec { cue, name, class, target }
}

use Class::*;
use Target::*;

/// Every cue, in `Cue` order.
pub const TARGETS: &[Spec] = &[
    spec(Cue::Submit, "submit", Agent, PeakRms(-32.0)),
    spec(Cue::Reply, "reply", Agent, LufsM(-30.0)),
    spec(Cue::Permission, "permission", Attention, LufsM(-28.0)),
    spec(Cue::Error, "error", Attention, PeakRms(-30.0)),
    spec(Cue::Notify, "notify", Attention, LufsM(-30.0)),
    spec(Cue::Birth, "birth", Agent, LufsM(-26.0)),
    spec(Cue::Tool, "tool", Agent, PeakRms(-44.0)),
    spec(Cue::TilePrint, "tile_print", Ui, PeakRms(-40.0)),
    spec(Cue::DockOpen, "dock_open", Ui, PeakRms(-36.0)),
    spec(Cue::DockClose, "dock_close", Ui, PeakRms(-36.0)),
    spec(Cue::MenuOpen, "menu_open", Ui, PeakRms(-40.0)),
    spec(Cue::MenuSelect, "menu_select", Ui, PeakRms(-40.0)),
    spec(Cue::DragLift, "drag_lift", Ui, PeakRms(-40.0)),
    spec(Cue::DragSnap, "drag_snap", Micro, PeakRms(-48.0)),
    spec(Cue::DragDrop, "drag_drop", Ui, PeakRms(-38.0)),
    spec(Cue::AtticIn, "attic_in", Ui, PeakRms(-38.0)),
    spec(Cue::AtticOut, "attic_out", Ui, PeakRms(-38.0)),
    spec(Cue::KeyA, "key_a", Micro, PeakRms(-46.0)),
    spec(Cue::KeyB, "key_b", Micro, PeakRms(-46.0)),
    spec(Cue::KeyC, "key_c", Micro, PeakRms(-46.0)),
    spec(Cue::KeySpace, "key_space", Micro, PeakRms(-46.0)),
    spec(Cue::KeyBack, "key_back", Micro, PeakRms(-46.0)),
    // The volume tick answers a hardware key, so it ranks with the agent cues and still plays
    // over a fullscreen window (the gate silences Micro and Ui there).
    spec(Cue::VolTick, "vol_tick", Agent, PeakRms(-40.0)),
    spec(Cue::Slide, "slide", Ui, PeakRms(-40.0)),
];

impl Cue {
    pub fn spec(self) -> &'static Spec {
        &TARGETS[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.spec().name
    }

    pub fn class(self) -> Class {
        self.spec().class
    }

    pub fn from_name(name: &str) -> Option<Cue> {
        TARGETS.iter().find(|s| s.name == name).map(|s| s.cue)
    }

    pub fn all() -> impl Iterator<Item = Cue> {
        TARGETS.iter().map(|s| s.cue)
    }
}

/// The glass voice with a shorter ring, for chords that must stay inside a short buffer.
const GLASS_SHORT: [Partial; 4] = [
    Partial { ratio: 1.0, amp: 1.0, decay: 260.0 },
    Partial { ratio: 2.0, amp: 0.32, decay: 150.0 },
    Partial { ratio: 3.01, amp: 0.16, decay: 95.0 },
    Partial { ratio: 4.17, amp: 0.07, decay: 60.0 },
];

/// The raw recipe: shape only, any level.
fn recipe(cue: Cue, sr: f32) -> Buf {
    let mut b;
    match cue {
        // Machined: a click and one FM blip on D5.
        Cue::Submit => {
            b = Buf::new(sr, 120.0);
            b.click(0.0, 5000.0, 1.0, 1.5, 0.6, 5);
            b.fm(0.0, D5, 1.0, 1.2, 15.0, env(1.0, 30.0), 0.5);
        }
        // Glass: A5, then D6, in a small room.
        Cue::Reply => {
            b = Buf::new(sr, 1000.0);
            b.bell(0.0, A5, &GLASS, 2.0, 0.5);
            b.bell(90.0, D6, &GLASS, 2.0, 0.42);
            b.room(0.25, 0.62);
            b.fade_out(200.0);
        }
        // Glass: D5, F#5, A5 rising. Played once per ask; there is no re-chime.
        Cue::Permission => {
            b = Buf::new(sr, 1000.0);
            for (i, f) in [D5, FS5, A5].into_iter().enumerate() {
                b.bell(i as f32 * 90.0, f, &GLASS, 2.0, 0.42);
            }
            b.room(0.2, 0.6);
            b.fade_out(200.0);
        }
        // The only out-of-key sound: a square falling B4 → G#4 under a 1.8 kHz low-pass.
        Cue::Error => {
            b = Buf::new(sr, 260.0);
            b.square(0.0, B4, 70.0, 60.0, 0.3);
            b.square(110.0, GS4, 90.0, 80.0, 0.3);
            b.lowpass(1800.0);
        }
        // Glass: E5 and B5 together.
        Cue::Notify => {
            b = Buf::new(sr, 1000.0);
            b.bell(0.0, E5, &GLASS, 2.0, 0.45);
            b.bell(0.0, B5, &GLASS, 2.0, 0.3);
            b.room(0.3, 0.66);
            b.fade_out(200.0);
        }
        // Boot: three glass notes stacked in fifths (D5, A5, E6), all inside 1.2 s.
        Cue::Birth => {
            b = Buf::new(sr, 1200.0);
            for (i, f) in [D5, A5, E6].into_iter().enumerate() {
                b.bell(i as f32 * 140.0, f, &GLASS_SHORT, 3.0, 0.4);
            }
            b.room(0.3, 0.66);
            b.fade_out(300.0);
        }
        // One muted unpitched tick for the first tool call of a turn.
        Cue::Tool => {
            b = Buf::new(sr, 30.0);
            b.click(0.0, 1800.0, 1.5, 2.0, 1.0, 21);
            b.lowpass(4000.0);
        }
        // One tick; the player pans it to the tile.
        Cue::TilePrint => {
            b = Buf::new(sr, 30.0);
            b.click(0.0, 3000.0, 2.0, 2.5, 1.0, 30);
        }
        // Machined swishes: band noise sweeping up to open, down to close.
        Cue::DockOpen => {
            b = Buf::new(sr, 170.0);
            b.noise(0.0, 800.0, 3200.0, 120.0, 2.0, env(20.0, 40.0), 1.0, 3);
            b.click(110.0, 3800.0, 1.2, 1.2, 0.5, 6);
        }
        Cue::DockClose => {
            b = Buf::new(sr, 150.0);
            b.noise(0.0, 3000.0, 900.0, 100.0, 2.0, env(10.0, 40.0), 1.0, 4);
        }
        Cue::MenuOpen => {
            b = Buf::new(sr, 60.0);
            b.click(0.0, 3000.0, 1.0, 1.2, 0.6, 40);
            b.noise(0.0, 700.0, 700.0, 1.0, 1.5, env(0.5, 8.0), 0.5, 42);
        }
        Cue::MenuSelect => {
            b = Buf::new(sr, 40.0);
            b.click(0.0, 4500.0, 1.0, 1.0, 0.6, 41);
            b.noise(0.0, 1200.0, 1200.0, 1.0, 1.5, env(0.3, 4.0), 0.4, 43);
        }
        // Drag: a short upward rustle, a tiny detent, a low settle.
        Cue::DragLift => {
            b = Buf::new(sr, 80.0);
            b.noise(0.0, 1200.0, 2400.0, 40.0, 1.5, env(4.0, 15.0), 1.0, 50);
        }
        Cue::DragSnap => {
            b = Buf::new(sr, 25.0);
            b.click(0.0, 6000.0, 1.5, 1.5, 1.0, 52);
        }
        Cue::DragDrop => {
            b = Buf::new(sr, 110.0);
            b.noise(0.0, 160.0, 160.0, 1.0, 1.0, env(0.5, 25.0), 1.0, 51);
            b.click(0.0, 2500.0, 1.0, 1.5, 0.5, 53);
            b.highpass(60.0);
        }
        // Drawer: a slide and its latch (in: slide then latch; out: latch then slide).
        Cue::AtticIn => {
            b = Buf::new(sr, 260.0);
            b.noise(0.0, 2500.0, 600.0, 180.0, 1.8, env(20.0, 70.0), 0.8, 60);
            b.click(190.0, 1800.0, 1.5, 3.0, 0.8, 62);
        }
        Cue::AtticOut => {
            b = Buf::new(sr, 260.0);
            b.click(0.0, 1800.0, 1.5, 3.0, 0.8, 63);
            b.noise(10.0, 600.0, 2500.0, 180.0, 1.8, env(40.0, 70.0), 0.8, 61);
        }
        // "tk": a dry top click over a small body, three slightly different caps.
        Cue::KeyA | Cue::KeyB | Cue::KeyC => {
            let (top, seed) = match cue {
                Cue::KeyA => (4200.0, 7),
                Cue::KeyB => (4500.0, 8),
                _ => (3900.0, 9),
            };
            b = Buf::new(sr, 25.0);
            b.click(0.0, top, 1.4, 2.5, 1.0, seed);
            b.noise(0.0, 1900.0, 1900.0, 1.0, 1.5, env(0.2, 3.0), 0.3, seed + 10);
        }
        Cue::KeySpace => {
            b = Buf::new(sr, 30.0);
            b.click(0.0, 2600.0, 1.2, 3.5, 1.0, 11);
            b.noise(0.0, 1200.0, 1200.0, 1.0, 1.5, env(0.2, 4.0), 0.35, 12);
        }
        Cue::KeyBack => {
            b = Buf::new(sr, 35.0);
            b.noise(0.0, 3400.0, 2200.0, 25.0, 1.4, env(0.2, 4.0), 1.0, 13);
        }
        Cue::VolTick => {
            b = Buf::new(sr, 25.0);
            b.click(0.0, 2500.0, 1.5, 1.5, 1.0, 70);
        }
        // A page turning: a falling paper rustle on a soft click.
        Cue::Slide => {
            b = Buf::new(sr, 60.0);
            b.noise(0.0, 5000.0, 1500.0, 30.0, 1.2, env(2.0, 12.0), 1.0, 80);
            b.click(0.0, 3000.0, 1.0, 1.2, 0.4, 81);
        }
    }
    b
}

/// Synthesises `cue` at `sr` and normalises it to its target.
pub fn render(cue: Cue, sr: u32) -> Vec<f32> {
    let sr = sr as f32;
    let mut b = recipe(cue, sr);
    b.trim();
    let target = cue.spec().target;
    let gain = 10f32.powf((target.value() - target.measure(&b.x, sr)) / 20.0);
    for v in b.x.iter_mut() {
        *v *= gain;
    }
    b.fade_out(3.0);
    b.x
}

/// Every cue, rendered once for one sample rate.
pub struct Bank {
    pub sr: u32,
    cues: Vec<Arc<[f32]>>,
}

impl Bank {
    pub fn render(sr: u32) -> Bank {
        Bank { sr, cues: Cue::all().map(|c| render(c, sr).into()).collect() }
    }

    pub fn get(&self, cue: Cue) -> &Arc<[f32]> {
        &self.cues[cue as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loudness::db;

    #[test]
    fn targets_follow_cue_order() {
        for (i, s) in TARGETS.iter().enumerate() {
            assert_eq!(s.cue as usize, i, "{} is out of order", s.name);
            assert_eq!(Cue::from_name(s.name), Some(s.cue));
        }
    }

    #[test]
    fn every_cue_meets_its_target() {
        for sr in [44_100, 48_000] {
            for s in TARGETS {
                let x = render(s.cue, sr);
                let ms = x.len() as f32 / sr as f32 * 1000.0;
                let long = matches!(s.target, Target::LufsM(_));
                assert_eq!(long, ms >= 400.0, "{} is {ms:.0} ms but uses {:?}", s.name, s.target);
                // ±0.5 LU for long cues, ±0.5 dB for short ones.
                let got = s.target.measure(&x, sr as f32);
                assert!((got - s.target.value()).abs() <= 0.5, "{}: {got:.2} vs {:?}", s.name, s.target);
                let peak = db(x.iter().fold(0.0, |m, v| m.max(v.abs())));
                assert!(peak <= -12.0, "{}: peak {peak:.1} dBFS", s.name);
            }
        }
    }

    #[test]
    fn birth_fits_in_1200_ms() {
        assert!(render(Cue::Birth, 48_000).len() <= 48_000 * 12 / 10);
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "timing is only meaningful in release")]
    fn the_bank_synthesises_in_under_50_ms() {
        let t = std::time::Instant::now();
        let bank = Bank::render(48_000);
        let ms = t.elapsed().as_secs_f32() * 1000.0;
        assert_eq!(bank.cues.len(), TARGETS.len());
        assert!(ms < 50.0, "{ms:.1} ms");
    }
}
