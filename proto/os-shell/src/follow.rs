//! Following the tail of text that is still being written (a streaming reply, a running step's
//! output): the view stays on the newest line while it grows; a wheel up stops following, and
//! scrolling back to the bottom follows again.
//!
//! `Tail` is the rule; `TailScroll` applies it to a gpui scroll area (`ScrollHandle`): call `pin`
//! while building the frame and `wheel` from the area's scroll-wheel listener.
use gpui::{px, ScrollHandle, ScrollEvent};

/// How close to the end (px) still counts as at the bottom.
const AT_END: f32 = 1.0;

/// The follow rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tail {
    following: bool,
}

impl Default for Tail {
    fn default() -> Self {
        Tail { following: true }
    }
}

impl Tail {
    pub(crate) fn following(&self) -> bool {
        self.following
    }

    /// A wheel step (`dy` > 0: towards the top, as gpui's deltas go). Scrolling up lets go of the tail.
    pub(crate) fn wheel(&mut self, dy: f32) {
        if dy > 0.0 {
            self.following = false;
        }
    }

    /// A frame with the view `scrolled` px down a range of `max` px: back at the end it follows again.
    /// True when the view should stand at the end.
    pub(crate) fn frame(&mut self, scrolled: f32, max: f32) -> bool {
        if !self.following && scrolled >= max - AT_END {
            self.following = true;
        }
        self.following
    }

    /// New text to follow (a new turn, another step's output): from its end again.
    pub(crate) fn reset(&mut self) {
        self.following = true;
    }
}

/// A scroll area that follows its tail.
#[derive(Default)]
pub(crate) struct TailScroll {
    pub handle: ScrollHandle,
    pub tail: Tail,
    /// What is followed (a turn, a step): a new one starts at its end.
    of: Option<String>,
}

impl TailScroll {
    /// Called while building the frame for the text `of`: the area stands at its end while following
    /// (applied after layout, so it holds for text that grew this frame).
    pub(crate) fn pin(&mut self, of: &str) {
        if self.of.as_deref() != Some(of) {
            self.of = Some(of.to_string());
            self.tail.reset();
        }
        let scrolled = -f32::from(self.handle.offset().y);
        let max = f32::from(self.handle.max_offset().y);
        if self.tail.frame(scrolled, max) {
            self.handle.scroll_to_bottom();
        }
    }

    /// The area's wheel listener.
    pub(crate) fn wheel(&mut self, e: &ScrollEvent) {
        self.tail.wheel(f32::from(e.delta.pixel_delta(px(15.0)).y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_while_the_text_grows() {
        let mut t = Tail::default();
        // The text grows: each frame the range is larger and the view is pinned to it.
        for max in [0.0_f32, 15.0, 30.0, 45.0] {
            // Laid out before the pin applies: the view is one line short of the new end.
            assert!(t.frame((max - 15.0).max(0.0), max), "pinned while following at {max}");
        }
        // A wheel down (towards the end) never lets go.
        t.wheel(-20.0);
        assert!(t.following());
    }

    #[test]
    fn a_wheel_up_stops_following_until_the_end_is_reached_again() {
        let mut t = Tail::default();
        assert!(t.frame(60.0, 60.0));
        t.wheel(30.0);
        assert!(!t.following());
        // The text keeps growing while the user reads above: the view stays where it is.
        assert!(!t.frame(30.0, 75.0));
        assert!(!t.frame(30.0, 120.0));
        // Scrolled back down to the end: following again.
        assert!(t.frame(119.5, 120.0));
        assert!(t.frame(120.0, 160.0));
    }

    #[test]
    fn new_text_follows_from_its_end() {
        let mut t = Tail::default();
        t.wheel(10.0);
        assert!(!t.frame(0.0, 100.0));
        t.reset();
        assert!(t.frame(0.0, 100.0));
    }
}
