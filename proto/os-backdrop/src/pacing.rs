//! Frame pacing (design §3.6). A frame is drawn only when the previous frame's `wl_surface.frame`
//! callback has fired and `now − last ≥ 1/fps`; `Pacer::due` says when the next one is wanted,
//! or `None` when the field holds and the process should sleep.

use crate::hypr_events::Cover;
use crate::tier::Tier;
use std::time::{Duration, Instant};

/// Full boosts to this rate for a short while after a state change or ring.
const BOOST_FPS: f32 = 60.0;
const BOOST: Duration = Duration::from_secs(2);
const FULL_COVERED_FPS: f32 = 10.0;
const FULL_BATTERY_FPS: f32 = 20.0;
/// A moving dot mode behind windows (only its uncovered edges show).
const SCENE_COVERED_FPS: f32 = 5.0;
/// After a frame the surface could not take (Outdated, Lost, Timeout), the next try waits this long.
const SKIP_RETRY: Duration = Duration::from_millis(50);

pub struct Pacer {
    tier: Tier,
    /// Lean stop-motion rate (`OS_BACKDROP_LEAN_IDLE_FPS`); 0 keeps the field still.
    lean_idle_fps: f32,
    /// Turbo performance mode: on any tier, only frames for a change (as the still tier), no boost.
    pub turbo: bool,
    cover: Cover,
    locked: bool,
    pub on_battery: bool,
    /// A dot mode is up (Full or Lean): its frame rate (0: it holds still), in place of the field's
    /// 30 on Full, beside the field's steps on Lean.
    pub scene_fps: Option<f32>,
    /// Something changed that the next frame must show (held while dark).
    dirty: bool,
    /// One more frame is owed after going dark, because something was pending (rings the
    /// caller clears, or an undrawn change), so nothing in flight stays frozen on screen.
    final_frame: bool,
    boost_until: Option<Instant>,
    last: Option<Instant>,
    /// No frame before this, set when the last one was skipped.
    retry_at: Option<Instant>,
    /// Frames that reached the screen since start (`os-power report` reads it from the pong).
    pub frames: u64,
}

impl Pacer {
    pub fn new(tier: Tier, lean_idle_fps: f32) -> Self {
        Self {
            tier,
            lean_idle_fps,
            turbo: false,
            cover: Cover::default(),
            locked: false,
            on_battery: false,
            scene_fps: None,
            dirty: true,
            final_frame: false,
            boost_until: None,
            last: None,
            retry_at: None,
            frames: 0,
        }
    }

    /// Marks the look as changed; Full also boosts for a moment.
    pub fn changed(&mut self, now: Instant) {
        self.dirty = true;
        if self.tier == Tier::Gpu && !self.turbo {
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

    /// The continuous frame rate wanted now; 0 means only dirty frames. `anim`: the rate Lean steps
    /// what is in flight at (rings, the edge light, parallax; 0: nothing, `Field::lean_fps`).
    pub fn fps(&self, now: Instant, anim: f32) -> f32 {
        if self.dark() || self.turbo {
            return 0.0;
        }
        match self.tier {
            Tier::Gpu => {
                let boosted = self.boost_until.is_some_and(|t| now < t);
                if let Some(scene) = self.scene_fps {
                    // A dot mode moves at its own rate (≤ 30), slower behind windows, and only
                    // at the field's Lean steps when it holds still.
                    let rate = if self.cover.windows { scene.min(SCENE_COVERED_FPS) } else if self.on_battery { scene.min(FULL_BATTERY_FPS) } else { scene };
                    return if boosted && !self.on_battery && !self.cover.windows { BOOST_FPS } else { rate.max(anim) };
                }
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
            Tier::Cpu => {
                // A Lean dot mode's stop-motion, at half its rate on battery (any window over the
                // output already stops every frame, `dark`).
                let scene = self.scene_fps.map_or(0.0, |s| if self.on_battery { s * 0.5 } else { s });
                anim.max(scene).max(self.tier.idle_fps(self.lean_idle_fps))
            }
            Tier::Still => 0.0,
        }
    }

    /// When the next frame should be drawn, or None to sleep until something changes.
    /// `anim`: as in `fps`.
    pub fn due(&self, now: Instant, anim: f32) -> Option<Instant> {
        let due = if self.dark() {
            self.final_frame.then_some(now)
        } else if self.dirty {
            Some(now)
        } else {
            let fps = self.fps(now, anim);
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
        self.frames += 1;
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
    fn turbo_draws_only_changes_on_every_tier() {
        let now = Instant::now();
        for tier in [Tier::Gpu, Tier::Cpu] {
            let mut p = Pacer::new(tier, 4.0);
            p.turbo = true;
            p.changed(now);
            assert_eq!(p.due(now, 4.0), Some(now), "{tier:?}: a change is drawn");
            p.drawn(now);
            assert_eq!(p.fps(now, 4.0), 0.0, "{tier:?}: no boost, no idle rate, no Lean steps");
            assert_eq!(p.due(now + Duration::from_secs(1), 4.0), None, "{tier:?}: then it sleeps");
        }
    }

    #[test]
    fn lean_is_still_when_idle() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Cpu, 0.0);
        assert_eq!(p.due(now, 0.0), Some(now), "first frame");
        p.drawn(now);
        assert_eq!(p.due(now, 0.0), None);
        assert_eq!(p.due(now, 4.0), Some(now + Duration::from_millis(250)));
    }

    const WINDOWS: Cover = Cover { windows: true, fullscreen: false };

    #[test]
    fn lean_cover_edges_draw_nothing_when_nothing_changed() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Cpu, 0.0);
        p.drawn(now);
        assert!(p.set_cover(WINDOWS, false, now));
        assert_eq!(p.due(now, 0.0), None);
        p.changed(now);
        assert_eq!(p.due(now, 0.0), None, "changes while covered wait");
        assert!(!p.set_cover(Cover::default(), false, now));
        assert_eq!(p.due(now, 0.0), Some(now), "and are drawn on uncover");
        p.drawn(now);
        p.set_cover(WINDOWS, false, now);
        assert!(!p.set_cover(Cover::default(), false, now));
        assert_eq!(p.due(now, 0.0), None, "the compositor still holds the last frame");
    }

    #[test]
    fn lean_covered_draws_one_final_frame_then_waits() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Cpu, 0.0);
        p.drawn(now);
        assert!(p.set_cover(WINDOWS, true, now));
        assert_eq!(p.due(now, 0.0), Some(now), "the frame that clears the rings");
        p.drawn(now);
        assert_eq!(p.due(now, 4.0), None);
    }

    #[test]
    fn a_skipped_frame_keeps_the_change_and_retries() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Cpu, 0.0);
        p.drawn(now);
        p.changed(now);
        p.skipped(now);
        assert_eq!(p.due(now, 0.0), Some(now + SKIP_RETRY), "still owed, after a pause");
        p.drawn(now + SKIP_RETRY);
        assert_eq!(p.due(now + SKIP_RETRY, 0.0), None);
        p.set_cover(WINDOWS, true, now);
        p.skipped(now);
        assert_eq!(p.due(now, 0.0), Some(now + SKIP_RETRY), "the final frame is owed too");
    }

    #[test]
    fn full_rates() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Gpu, 0.0);
        p.drawn(now);
        assert_eq!(p.fps(now, 0.0), 30.0);
        p.changed(now);
        assert_eq!(p.fps(now, 0.0), 60.0);
        assert_eq!(p.fps(now + BOOST, 0.0), 30.0);
        p.set_cover(WINDOWS, false, now);
        assert_eq!(p.fps(now, 0.0), 10.0);
        p.set_cover(Cover { windows: true, fullscreen: true }, false, now);
        assert_eq!(p.fps(now, 0.0), 0.0);
        p.set_cover(Cover::default(), false, now);
        p.on_battery = true;
        assert_eq!(p.fps(now + BOOST, 0.0), 20.0);
    }

    #[test]
    fn a_dot_mode_paces_full_at_its_own_rate_and_stops_when_hidden() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Gpu, 0.0);
        p.scene_fps = Some(15.0);
        p.drawn(now);
        assert_eq!(p.fps(now, 0.0), 15.0);
        p.set_cover(WINDOWS, false, now);
        assert_eq!(p.fps(now, 0.0), SCENE_COVERED_FPS);
        p.set_cover(Cover { windows: true, fullscreen: true }, false, now);
        assert_eq!(p.fps(now, 0.0), 0.0, "a fullscreen app pauses it");
        p.set_cover(Cover::default(), false, now);
        p.scene_fps = Some(0.0);
        assert_eq!(p.fps(now + BOOST, 0.0), 0.0, "a still scene draws only changes");
        assert_eq!(p.fps(now + BOOST, 4.0), 4.0, "and the edge light's steps");
        p.scene_fps = Some(30.0);
        p.turbo = true;
        assert_eq!(p.fps(now + BOOST, 0.0), 0.0, "turbo holds it");
    }

    #[test]
    fn a_dot_mode_paces_lean_as_stop_motion_and_stops_under_any_window() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Cpu, 0.0);
        p.scene_fps = Some(1.0);
        p.drawn(now);
        assert_eq!(p.fps(now, 0.0), 1.0);
        assert_eq!(p.due(now, 0.0), Some(now + Duration::from_secs(1)));
        assert_eq!(p.fps(now, 5.0), 5.0, "the edge light's keyframes still win while they run");
        p.on_battery = true;
        assert_eq!(p.fps(now, 0.0), 0.5, "half on battery");
        p.on_battery = false;
        p.changed(now);
        assert_eq!(p.fps(now, 0.0), 1.0, "Lean never boosts");
        p.drawn(now);
        p.set_cover(WINDOWS, false, now);
        assert_eq!(p.fps(now, 0.0), 0.0, "a window over the output stops it");
        assert_eq!(p.due(now, 0.0), None);
        p.set_cover(Cover::default(), false, now);
        p.turbo = true;
        assert_eq!(p.fps(now, 0.0), 0.0, "turbo holds it");
        p.turbo = false;
        p.scene_fps = Some(0.0);
        assert_eq!(p.fps(now, 0.0), 0.0, "a held scene draws only changes");
        let mut still = Pacer::new(Tier::Still, 0.0);
        still.scene_fps = Some(1.0);
        assert_eq!(still.fps(now, 0.0), 0.0, "the still tier never moves");
    }

    #[test]
    fn lock_stops_everything() {
        let now = Instant::now();
        let mut p = Pacer::new(Tier::Gpu, 0.0);
        p.drawn(now);
        assert!(p.set_locked(true, false, now));
        p.drawn(now);
        assert_eq!(p.due(now, 0.0), None);
    }
}
