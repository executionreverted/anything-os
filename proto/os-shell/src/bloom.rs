//! The change bloom: a tile whose live data changed (a new GitHub event, a reminder, an agent's job)
//! gets a soft agent-blue glow under it for a moment, once per change, timed as the focus bloom
//! (navigate.rs): a quick fade in, a short hold, a slow fade out. Nothing at rest; nothing under
//! reduce motion or turbo. Only sources that ask for it (`"bloom": true`) bloom, and only when new
//! data replaces older data: the first load is not a change.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::navigate::{FADE_IN_MS, FADE_OUT_MS, HOLD_MS};

/// The whole bloom, in ms.
pub(crate) const BLOOM_MS: u64 = FADE_IN_MS + HOLD_MS + FADE_OUT_MS;
/// The glow's strongest alpha (the focus bloom's 40%).
pub(crate) const PEAK: f32 = 0.4;

/// How strong the bloom is `t` after its change: 0 to 1 over the fade in, 1 for the hold, back to 0
/// over the fade out (eased out), 0 after.
pub(crate) fn level(t: Duration) -> f32 {
    let ms = t.as_secs_f32() * 1000.0;
    let (fade_in, hold, fade_out) = (FADE_IN_MS as f32, HOLD_MS as f32, FADE_OUT_MS as f32);
    if ms < fade_in {
        ms / fade_in
    } else if ms < fade_in + hold {
        1.0
    } else if ms < fade_in + hold + fade_out {
        let k = 1.0 - (ms - fade_in - hold) / fade_out;
        k * k
    } else {
        0.0
    }
}

/// Whether a source's changes bloom its tile.
pub(crate) fn wants(source: Option<&serde_json::Value>) -> bool {
    source.is_some_and(|s| s["bloom"] == serde_json::Value::Bool(true))
}

#[derive(Default)]
pub(crate) struct Blooms {
    at: HashMap<String, Instant>,
}

impl Blooms {
    /// A change to `id`'s data: its bloom starts now, unless motion is calm (reduce motion, turbo).
    pub(crate) fn changed(&mut self, id: &str, now: Instant, calm: bool) {
        if !calm {
            self.at.insert(id.to_string(), now);
        }
    }

    /// The bloom's strength on `id` now (0 at rest).
    pub(crate) fn level(&self, id: &str, now: Instant) -> f32 {
        self.at.get(id).map_or(0.0, |t| level(now.saturating_duration_since(*t)))
    }

    /// A bloom is still showing: the desktop wants frames. Ended ones are dropped.
    pub(crate) fn animating(&mut self, now: Instant) -> bool {
        self.at.retain(|_, t| now.saturating_duration_since(*t) < Duration::from_millis(BLOOM_MS));
        !self.at.is_empty()
    }
}

/// Reduce motion or turbo: no bloom.
pub(crate) fn calm() -> bool {
    let look = os_ui::look::look();
    look.reduce_motion || look.turbo
}

/// How fast a window the switcher's highlight left lets its glow go (ms).
pub(crate) const LEAVE_MS: u64 = 2 * FADE_IN_MS;
/// Hyprland's window rounding (hyprland.lua `rounding`, the theme's radius): the glow hugs it.
pub(crate) const WINDOW_R: f32 = 16.0;
/// How far the glow reaches past the window's edge, and its blur (hyprland.lua's shadow `range`).
pub(crate) const GLOW_RANGE: f32 = 60.0;

/// No switcher glow: reduce motion, turbo or the Lean tier.
pub(crate) fn glow_off() -> bool {
    let look = os_ui::look::look();
    look.reduce_motion || look.turbo || look.tier == os_ui::look::Tier::Lean
}

/// The switcher's glow: the window Alt+Tab highlights blooms the way a window the shell takes you to
/// does (the focus bloom's colour, peak and timing), drawn around the window on the cue overlay while the
/// focus stays where it is. It follows the highlight: the window it leaves lets its glow go in
/// `LEAVE_MS`. Nothing at rest.
#[derive(Default)]
pub(crate) struct Glow {
    /// The highlighted window's address (its rect is being read, or it glows).
    pub want: Option<String>,
    halos: Vec<Halo>,
}

struct Halo {
    key: String,
    /// x, y, w, h on the overlay surface.
    rect: [f32; 4],
    start: Instant,
    /// When the highlight moved on.
    left: Option<Instant>,
}

impl Halo {
    fn level(&self, now: Instant) -> f32 {
        match self.left {
            None => level(now.saturating_duration_since(self.start)),
            Some(t) => {
                let base = level(t.saturating_duration_since(self.start));
                let k = 1.0 - (now.saturating_duration_since(t).as_secs_f32() * 1000.0 / LEAVE_MS as f32).clamp(0.0, 1.0);
                base * k * k
            }
        }
    }

    fn done(&self, now: Instant) -> bool {
        match self.left {
            None => now.saturating_duration_since(self.start) >= Duration::from_millis(BLOOM_MS),
            Some(t) => now.saturating_duration_since(t) >= Duration::from_millis(LEAVE_MS),
        }
    }
}

impl Glow {
    /// The highlighted window `key` is at `rect`: it starts glowing (it keeps its glow when it already
    /// does). Nothing when `off`.
    pub(crate) fn show(&mut self, key: &str, rect: [f32; 4], now: Instant, off: bool) {
        for h in self.halos.iter_mut().filter(|h| h.left.is_none() && h.key != key) {
            h.left = Some(now);
        }
        if off {
            return;
        }
        match self.halos.iter_mut().find(|h| h.left.is_none() && h.key == key) {
            Some(h) => h.rect = rect,
            None => self.halos.push(Halo { key: key.to_string(), rect, start: now, left: None }),
        }
    }

    /// The highlight moved on (or the switcher closed): every glow goes.
    pub(crate) fn leave(&mut self, now: Instant) {
        for h in self.halos.iter_mut().filter(|h| h.left.is_none()) {
            h.left = Some(now);
        }
    }

    /// A glow is drawn: the overlay wants frames. Ended ones are dropped.
    pub(crate) fn animating(&mut self, now: Instant) -> bool {
        self.halos.retain(|h| !h.done(now));
        !self.halos.is_empty()
    }

    pub(crate) fn live(&self) -> bool {
        !self.halos.is_empty()
    }

    /// Every glow now: its window's rect and the colour's alpha.
    pub(crate) fn frame(&self, now: Instant) -> Vec<([f32; 4], f32)> {
        self.halos.iter().map(|h| (h.rect, PEAK * h.level(now))).filter(|(_, a)| *a > 0.004).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_change_blooms_once_and_goes() {
        let mut b = Blooms::default();
        let t0 = Instant::now();
        assert_eq!(b.level("gh", t0), 0.0, "nothing at rest");
        assert!(!b.animating(t0));
        b.changed("gh", t0, false);
        assert!(b.animating(t0));
        assert!(b.level("gh", t0 + ms(60)) > 0.4 && b.level("gh", t0 + ms(60)) < 0.6, "fading in");
        assert_eq!(b.level("gh", t0 + ms(FADE_IN_MS + 50)), 1.0, "held");
        let out = b.level("gh", t0 + ms(FADE_IN_MS + HOLD_MS + 350));
        assert!(out > 0.0 && out < 0.5, "fading out: {out}");
        assert_eq!(b.level("other", t0 + ms(60)), 0.0, "only the tile that changed");
        // Done: no frames, nothing drawn, and no second bloom without a second change.
        let after = t0 + ms(BLOOM_MS + 1);
        assert!(!b.animating(after));
        assert_eq!(b.level("gh", after), 0.0);
        assert_eq!(b.level("gh", after + ms(5000)), 0.0);
        b.changed("gh", after, false);
        assert_eq!(b.level("gh", after + ms(FADE_IN_MS + 10)), 1.0, "the next change blooms again");
    }

    #[test]
    fn the_switcher_glow_follows_the_highlight() {
        let mut g = Glow::default();
        let t0 = Instant::now();
        assert!(!g.animating(t0) && g.frame(t0).is_empty(), "nothing at rest");
        let a = [10.0, 20.0, 400.0, 300.0];
        g.show("0xa", a, t0, false);
        assert!(g.animating(t0));
        let f = g.frame(t0 + ms(FADE_IN_MS + 10));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, a);
        assert!((f[0].1 - PEAK).abs() < 1e-4, "the focus bloom's peak: {}", f[0].1);
        // The highlight moves on: the new window glows, the old one lets go fast.
        let t1 = t0 + ms(FADE_IN_MS + 20);
        g.show("0xb", [500.0, 20.0, 300.0, 300.0], t1, false);
        let f = g.frame(t1 + ms(FADE_IN_MS + 10));
        assert!(f.iter().any(|(r, a)| r[0] == 500.0 && (*a - PEAK).abs() < 1e-4));
        assert!(f.iter().all(|(r, a)| r[0] != 10.0 || *a < PEAK * 0.3), "the left window fades: {f:?}");
        assert!(g.frame(t1 + ms(LEAVE_MS + 1)).iter().all(|(r, _)| r[0] == 500.0));
        // The same window again keeps its glow (no restart), and it is transient.
        g.show("0xb", [500.0, 20.0, 300.0, 300.0], t1 + ms(200), false);
        assert!(!g.animating(t1 + ms(BLOOM_MS + 1)), "a held highlight does not glow forever");
        // The switcher closes: the glow goes at once.
        let t2 = t1 + ms(5000);
        g.show("0xc", a, t2, false);
        g.leave(t2 + ms(50));
        assert!(!g.animating(t2 + ms(50 + LEAVE_MS)));
    }

    #[test]
    fn no_switcher_glow_when_it_is_off() {
        let mut g = Glow::default();
        let t0 = Instant::now();
        g.show("0xa", [0.0, 0.0, 100.0, 100.0], t0, true);
        assert!(!g.animating(t0) && g.frame(t0 + ms(FADE_IN_MS)).is_empty());
    }

    #[test]
    fn calm_motion_never_blooms() {
        let mut b = Blooms::default();
        let t0 = Instant::now();
        b.changed("gh", t0, true);
        assert!(!b.animating(t0));
        assert_eq!(b.level("gh", t0 + ms(FADE_IN_MS + 10)), 0.0);
    }

    #[test]
    fn only_sources_that_ask_bloom() {
        use serde_json::json;
        assert!(wants(Some(&json!({ "watch": ["gh", "api", "x"], "bloom": true }))));
        assert!(!wants(Some(&json!({ "command": "date" }))));
        assert!(!wants(Some(&json!({ "command": "date", "bloom": "yes" }))));
        assert!(!wants(None));
        assert_eq!(level(ms(BLOOM_MS)), 0.0);
        assert!(PEAK <= 0.4, "no stronger than the focus bloom");
    }
}
