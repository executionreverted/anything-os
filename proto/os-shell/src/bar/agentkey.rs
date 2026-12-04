//! The agent key at the bar's right end carries the agent's state as a 7×7 dot glyph; the state word
//! is in its tooltip and the agent dropdown.
//!
//! - Idle: the agent ring, still. No frames.
//! - Connecting: one dot sweeps slowly round the dim ring.
//! - Thinking: two opposite dots orbit the dim ring round the lit core.
//! - Permission: the ring, still, with a steady red badge (red: needs you).
//! - Offline: the dim ring crossed by a red slash; the cause is in the tooltip and the key's text.
//!
//! Frames fall on a fixed grid from the bar's epoch, one timer per frame (`wake::pace`): at most 8 fps
//! on Full and 4 fps on Lean; with reduced motion the first frame stays still. A still state arms no
//! timer, so at idle the key costs nothing.
use super::ui::{Rows, AGENT};
use crate::AgentState;
use os_ui::look::Tier;
use std::time::{Duration, Instant};

/// The ring's dots, clockwise from the top centre.
const RING: [(usize, usize); 16] =
    [(0, 3), (0, 4), (1, 5), (2, 6), (3, 6), (4, 6), (5, 5), (6, 4), (6, 3), (6, 2), (5, 1), (4, 0), (3, 0), (2, 0), (1, 1), (0, 2)];
const CORE: Rows = [0, 0, 0, 0b0001000, 0, 0, 0];
/// Bottom left to top right.
const SLASH: Rows = [0b0000001, 0b0000010, 0b0000100, 0b0001000, 0b0010000, 0b0100000, 0b1000000];
/// A frame drawn this early is already the next one (timers fire a little late or early).
const SLACK: Duration = Duration::from_millis(4);

/// The ink of the key's lit dots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ink {
    Muted,
    Text,
    Agent,
    Red,
}

/// One frame of the key: the lit dots, the glyph's shape (the rest of it is dim), the lit ink, and
/// whether the needs-you badge shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub lit: Rows,
    pub shape: Rows,
    pub ink: Ink,
    pub badge: bool,
}

fn or(a: Rows, b: Rows) -> Rows {
    std::array::from_fn(|r| a[r] | b[r])
}

/// The ring's dot `i` (wrapping) alone.
fn ring_dot(i: usize) -> Rows {
    let (r, c) = RING[i % RING.len()];
    let mut rows = [0; 7];
    rows[r] = 1 << (6 - c);
    rows
}

/// The key of a state at frame `n` (still states ignore `n`).
pub(crate) fn key(state: AgentState, n: usize) -> Key {
    let still = |ink, badge| Key { lit: AGENT, shape: AGENT, ink, badge };
    match state {
        AgentState::Idle => still(Ink::Muted, false),
        AgentState::Permission => still(Ink::Text, true),
        AgentState::Connecting => Key { lit: ring_dot(n), shape: AGENT, ink: Ink::Text, badge: false },
        AgentState::Thinking => Key { lit: or(CORE, or(ring_dot(n), ring_dot(n + RING.len() / 2))), shape: AGENT, ink: Ink::Agent, badge: false },
        AgentState::Offline => Key { lit: SLASH, shape: or(AGENT, SLASH), ink: Ink::Red, badge: false },
    }
}

/// How long a frame of the state shows; None: the state is still.
pub(crate) fn period(state: AgentState, tier: Tier, reduce_motion: bool) -> Option<Duration> {
    let ms = match (state, tier) {
        _ if reduce_motion => return None,
        (AgentState::Connecting, Tier::Full) => 250,
        (AgentState::Connecting, Tier::Lean) => 500,
        (AgentState::Thinking, Tier::Full) => 125,
        (AgentState::Thinking, Tier::Lean) => 250,
        _ => return None,
    };
    Some(Duration::from_millis(ms))
}

/// The frame to draw now and when the next one is due (None: no timer).
pub(crate) fn tick(state: AgentState, tier: Tier, reduce_motion: bool, epoch: Instant, now: Instant) -> (usize, Option<Instant>) {
    let Some(p) = period(state, tier, reduce_motion) else { return (0, None) };
    let n = ((now + SLACK).saturating_duration_since(epoch).as_millis() / p.as_millis()) as usize;
    (n, Some(epoch + p * (n as u32 + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wake::{pace, Pace};

    const ALL: [AgentState; 5] = [AgentState::Idle, AgentState::Connecting, AgentState::Thinking, AgentState::Permission, AgentState::Offline];

    fn dots(r: Rows) -> u32 {
        r.iter().map(|b| b.count_ones()).sum()
    }

    #[test]
    fn the_ring_is_the_agent_glyph() {
        let ring = (0..RING.len()).fold([0; 7], |acc, i| or(acc, ring_dot(i)));
        assert_eq!(or(ring, CORE), AGENT);
        assert_eq!(dots(ring), 16);
    }

    #[test]
    fn idle_is_still_and_arms_no_timer() {
        let epoch = Instant::now();
        for tier in [Tier::Full, Tier::Lean] {
            for reduce in [false, true] {
                for at in [0u64, 37, 125, 999, 60_000] {
                    let now = epoch + Duration::from_millis(at);
                    let (n, next) = tick(AgentState::Idle, tier, reduce, epoch, now);
                    assert_eq!((n, next), (0, None));
                    assert_eq!(pace(false, next, None), Pace::Rest, "no wake at idle");
                }
            }
        }
        assert_eq!(key(AgentState::Idle, 0), key(AgentState::Idle, 7));
    }

    #[test]
    fn only_connecting_and_thinking_move() {
        for (i, s) in ALL.into_iter().enumerate() {
            let moves = period(s, Tier::Full, false).is_some();
            assert_eq!(moves, matches!(s, AgentState::Connecting | AgentState::Thinking), "state {i}");
            // Reduced motion: every state is still.
            assert_eq!(period(s, Tier::Full, true), None);
            assert_eq!(period(s, Tier::Lean, true), None);
        }
    }

    #[test]
    fn frame_rates_stay_low() {
        for (i, s) in ALL.into_iter().enumerate() {
            if let Some(p) = period(s, Tier::Full, false) {
                assert!(p >= Duration::from_millis(1000 / 12), "state {i}: Full ≤ 12 fps");
            }
            if let Some(p) = period(s, Tier::Lean, false) {
                assert!(p >= Duration::from_millis(250), "state {i}: Lean ≤ 4 fps");
            }
        }
    }

    #[test]
    fn frames_fall_on_a_grid() {
        let epoch = Instant::now();
        let at = |ms| epoch + Duration::from_millis(ms);
        // Thinking on Full: 125 ms frames.
        assert_eq!(tick(AgentState::Thinking, Tier::Full, false, epoch, at(0)), (0, Some(at(125))));
        assert_eq!(tick(AgentState::Thinking, Tier::Full, false, epoch, at(300)), (2, Some(at(375))));
        // A timer that fires a hair early still draws the frame it was set for.
        assert_eq!(tick(AgentState::Thinking, Tier::Full, false, epoch, at(373)), (3, Some(at(500))));
        // A redraw for something else within a frame asks for the timer already set: nothing new.
        let (_, next) = tick(AgentState::Connecting, Tier::Lean, false, epoch, at(10));
        assert_eq!(next, Some(at(500)));
        assert_eq!(pace(false, next, next), Pace::Rest);
        // Reduced motion: the first frame, still.
        assert_eq!(tick(AgentState::Thinking, Tier::Full, true, epoch, at(300)), (0, None));
    }

    #[test]
    fn state_glyphs() {
        // Connecting: one dot travels round the ring, the full turn in 16 frames.
        assert_eq!(dots(key(AgentState::Connecting, 0).lit), 1);
        assert_ne!(key(AgentState::Connecting, 0), key(AgentState::Connecting, 1));
        assert_eq!(key(AgentState::Connecting, 3), key(AgentState::Connecting, 19));
        // Thinking: the core and two opposite ring dots, in the agent's blue.
        let t = key(AgentState::Thinking, 0);
        assert_eq!(t.lit, or(CORE, or(ring_dot(0), ring_dot(8))));
        assert_eq!(t.ink, Ink::Agent);
        // Red only for needs-you: the permission badge and the offline slash.
        for (i, s) in ALL.into_iter().enumerate() {
            let k = key(s, 0);
            let red = k.badge || k.ink == Ink::Red;
            assert_eq!(red, matches!(s, AgentState::Permission | AgentState::Offline), "state {i}");
        }
        let off = key(AgentState::Offline, 0);
        assert_eq!(off.lit, SLASH);
        // Every lit dot is part of the glyph's shape.
        for (i, s) in ALL.into_iter().enumerate() {
            for n in 0..16 {
                let k = key(s, n);
                assert!(k.lit.iter().zip(k.shape).all(|(l, s)| l & !s == 0), "state {i}, frame {n}");
            }
        }
    }
}
