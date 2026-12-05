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
