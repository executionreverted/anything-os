//! Frame pacing (design §3.6). A frame is drawn only when the previous frame's `wl_surface.frame`
//! callback has fired and `now − last ≥ 1/fps`; `Pacer::due` says when the next one is wanted,
//! or `None` when the field holds and the process should sleep.

use crate::hypr_events::Cover;
use crate::tier::Tier;
use std::time::{Duration, Instant};

/// Full boosts to this rate for a short while after a state change or ring.
const BOOST_FPS: f32 = 60.0;
const BOOST: Duration = Duration::from_secs(2);
/// Lean steps grille ripples and rings at this rate, only while they are in flight.
const LEAN_RING_FPS: f32 = 4.0;
const FULL_COVERED_FPS: f32 = 10.0;
const FULL_BATTERY_FPS: f32 = 20.0;
/// After a frame the surface could not take (Outdated, Lost, Timeout), the next try waits this long.
const SKIP_RETRY: Duration = Duration::from_millis(50);

pub struct Pacer {
    tier: Tier,
    /// Lean stop-motion rate (`OS_BACKDROP_LEAN_IDLE_FPS`); 0 keeps the field still.
    lean_idle_fps: f32,
    cover: Cover,
    locked: bool,
    pub on_battery: bool,
    /// Something changed that the next frame must show (held while dark).
    dirty: bool,
    /// One more frame is owed after going dark, because something was pending (rings the
    /// caller clears, or an undrawn change), so nothing in flight stays frozen on screen.
    final_frame: bool,
    boost_until: Option<Instant>,
    last: Option<Instant>,
    /// No frame before this, set when the last one was skipped.
    retry_at: Option<Instant>,
}

impl Pacer {
    pub fn new(tier: Tier, lean_idle_fps: f32) -> Self {
        Self {
            tier,
            lean_idle_fps,
            cover: Cover::default(),
            locked: false,
            on_battery: false,
            dirty: true,
            final_frame: false,
            boost_until: None,
            last: None,
            retry_at: None,
        }
    }

    /// Marks the look as changed; Full also boosts for a moment.
    pub fn changed(&mut self, now: Instant) {
        self.dirty = true;
        if self.tier == Tier::Gpu {
            self.boost_until = Some(now + BOOST);
        }
    }

    /// Updates the cover. `rings`: a ripple or ring is in flight. Returns true when this made
    /// the field go dark; the caller then clears its rings for the final frame.
    pub fn set_cover(&mut self, cover: Cover, rings: bool, now: Instant) -> bool {
        let was = self.dark();
        self.cover = cover;
        self.transition(was, rings, now)
    }

    /// Session lock from the shell; same contract as `set_cover`.
    pub fn set_locked(&mut self, locked: bool, rings: bool, now: Instant) -> bool {
        let was = self.dark();
        self.locked = locked;
        self.transition(was, rings, now)
    }

    /// The compositor keeps the last buffer, so neither edge draws unless something is pending;
    /// changes made while dark are drawn on the way back.
    fn transition(&mut self, was_dark: bool, rings: bool, now: Instant) -> bool {
        let dark = self.dark();
        if dark && !was_dark {
            self.final_frame = self.dirty || rings;
            self.dirty |= rings;
        } else if was_dark && !dark && self.dirty {
            self.changed(now);
        }
        dark && !was_dark
    }

    /// True while frames must stop after the current one (Lean covered, Full fullscreen, lock).
    pub fn dark(&self) -> bool {
        self.locked
            || match self.tier {
                Tier::Gpu => self.cover.fullscreen,
                Tier::Cpu | Tier::Still => self.cover.windows,
            }
    }

    /// The continuous frame rate wanted now; 0 means only dirty frames.
    pub fn fps(&self, now: Instant, rings: bool) -> f32 {
        if self.dark() {
            return 0.0;
        }
        match self.tier {
            Tier::Gpu => {
                let boosted = self.boost_until.is_some_and(|t| now < t);
                if self.cover.windows {
                    FULL_COVERED_FPS
                } else if boosted && !self.on_battery {
                    BOOST_FPS
                } else if self.on_battery {
                    FULL_BATTERY_FPS
                } else {
                    self.tier.idle_fps(0.0)
                }
            }
            Tier::Cpu if rings => LEAN_RING_FPS,
            Tier::Cpu => self.tier.idle_fps(self.lean_idle_fps),
            Tier::Still => 0.0,
        }
    }

    /// When the next frame should be drawn, or None to sleep until something changes.
    /// `rings`: a grille ripple or ring is in flight.
    pub fn due(&self, now: Instant, rings: bool) -> Option<Instant> {
        let due = if self.dark() {
            self.final_frame.then_some(now)
        } else if self.dirty {
            Some(now)
        } else {
            let fps = self.fps(now, rings);
            (fps > 0.0).then(|| self.last.map_or(now, |l| l + Duration::from_secs_f32(1.0 / fps)))
        };
        due.map(|d| self.retry_at.map_or(d, |r| d.max(r)))
    }

    /// A frame reached the screen: what was pending is shown.
    pub fn drawn(&mut self, now: Instant) {
        self.dirty = false;
        self.final_frame = false;
        self.last = Some(now);
        self.retry_at = None;
    }

    /// The frame was skipped: whatever made it due stays pending and is retried shortly.
    pub fn skipped(&mut self, now: Instant) {
        self.retry_at = Some(now + SKIP_RETRY);
    }
}

/// True when every battery reports discharging (Full drops to 20 fps then).
pub fn on_battery() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else { return false };
    let mut any = false;
    for entry in dir.flatten() {
        let p = entry.path();
        if std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Battery") {
            any = true;
            if std::fs::read_to_string(p.join("status")).map_or(true, |s| s.trim() != "Discharging") {
                return false;
            }
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lean_is_still_when_idle() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Cpu, 0.0);
        assert_eq!(p.due(now, false), Some(now), "first frame");
        p.drawn(now);
        assert_eq!(p.due(now, false), None);
        assert_eq!(p.due(now, true), Some(now + Duration::from_millis(250)));
    }

    const WINDOWS: Cover = Cover { windows: true, fullscreen: false };

    #[test]
    fn lean_cover_edges_draw_nothing_when_nothing_changed() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Cpu, 0.0);
        p.drawn(now);
        assert!(p.set_cover(WINDOWS, false, now));
        assert_eq!(p.due(now, false), None);
        p.changed(now);
        assert_eq!(p.due(now, false), None, "changes while covered wait");
        assert!(!p.set_cover(Cover::default(), false, now));
        assert_eq!(p.due(now, false), Some(now), "and are drawn on uncover");
        p.drawn(now);
        p.set_cover(WINDOWS, false, now);
        assert!(!p.set_cover(Cover::default(), false, now));
        assert_eq!(p.due(now, false), None, "the compositor still holds the last frame");
    }

    #[test]
    fn lean_covered_draws_one_final_frame_then_waits() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Cpu, 0.0);
        p.drawn(now);
        assert!(p.set_cover(WINDOWS, true, now));
        assert_eq!(p.due(now, false), Some(now), "the frame that clears the rings");
        p.drawn(now);
        assert_eq!(p.due(now, true), None);
    }

    #[test]
    fn a_skipped_frame_keeps_the_change_and_retries() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Cpu, 0.0);
        p.drawn(now);
        p.changed(now);
        p.skipped(now);
        assert_eq!(p.due(now, false), Some(now + SKIP_RETRY), "still owed, after a pause");
        p.drawn(now + SKIP_RETRY);
        assert_eq!(p.due(now + SKIP_RETRY, false), None);
        p.set_cover(WINDOWS, true, now);
        p.skipped(now);
        assert_eq!(p.due(now, false), Some(now + SKIP_RETRY), "the final frame is owed too");
    }

    #[test]
    fn full_rates() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Gpu, 0.0);
        p.drawn(now);
        assert_eq!(p.fps(now, false), 30.0);
        p.changed(now);
        assert_eq!(p.fps(now, false), 60.0);
        assert_eq!(p.fps(now + BOOST, false), 30.0);
        p.set_cover(WINDOWS, false, now);
        assert_eq!(p.fps(now, false), 10.0);
        p.set_cover(Cover { windows: true, fullscreen: true }, false, now);
        assert_eq!(p.fps(now, false), 0.0);
        p.set_cover(Cover::default(), false, now);
        p.on_battery = true;
        assert_eq!(p.fps(now + BOOST, false), 20.0);
    }

    #[test]
    fn lock_stops_everything() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Gpu, 0.0);
        p.drawn(now);
        assert!(p.set_locked(true, false, now));
        p.drawn(now);
        assert_eq!(p.due(now, false), None);
    }
}
