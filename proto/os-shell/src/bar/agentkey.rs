//! The agent key at the bar's right end carries the agent's dial at 16 px (orb.rs, 12 ticks); the
//! state word is in its tooltip and the agent dropdown.
//!
//! - Idle: one blue tick at twelve, and the last turn's tool calls in orange. No frames.
//! - Connecting, Thinking: a short blue comet sweeps round, a turn in 12 frames.
//! - Permission: the red wedge from eleven to one, held (red: needs you).
//! - Offline: dashed, half-dim ticks; the cause is in the tooltip and the key's text.
//!
//! Frames fall on a fixed grid from the bar's epoch, one timer per frame (`wake::pace`): at most 8 fps
//! on Full and 4 fps on Lean; with reduced motion the first frame stays still. A still state arms no
//! timer, so at idle the key costs nothing.
use crate::orb::{self, Motion, Phase, Reading};
use crate::AgentState;
use os_ui::look::Tier;
use std::time::{Duration, Instant};

/// The key's dial, in px.
pub(crate) const SIZE: f32 = 16.0;
/// A frame drawn this early is already the next one (timers fire a little late or early).
const SLACK: Duration = Duration::from_millis(4);

/// The dial's reading for a state, with the tool calls of the current (or last) turn.
pub(crate) fn reading(state: AgentState, tools: usize) -> Reading {
    let phase = match state {
        AgentState::Idle => Phase::Idle,
        AgentState::Connecting | AgentState::Thinking => Phase::Thinking,
        AgentState::Permission => Phase::Alert,
        AgentState::Offline => Phase::Offline,
    };
    Reading { phase, tools, secs: None }
}

/// The dial's motion at frame `n` (a still state ignores `n`; the wedge holds).
pub(crate) fn motion(state: AgentState, n: usize) -> Motion {
    let turn = orb::geometry(SIZE).n;
    let head = if matches!(state, AgentState::Connecting | AgentState::Thinking) { (n % turn) as f32 / turn as f32 } else { 0.0 };
    Motion { head, still: true, ..Motion::default() }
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
    use crate::orb::{ticks, Ink};
    use crate::wake::{pace, Pace};

    const ALL: [AgentState; 5] = [AgentState::Idle, AgentState::Connecting, AgentState::Thinking, AgentState::Permission, AgentState::Offline];

    fn lit(state: AgentState, tools: usize, n: usize) -> Vec<(usize, Ink)> {
        let g = orb::geometry(SIZE);
        ticks(&reading(state, tools), &motion(state, n), g.n).iter().enumerate().filter(|(_, t)| t.ink != Ink::Base && t.alpha > 0.0).map(|(i, t)| (i, t.ink)).collect()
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
        assert_eq!(lit(AgentState::Idle, 0, 0), lit(AgentState::Idle, 0, 7));
        assert_eq!(lit(AgentState::Idle, 0, 0), vec![(0, Ink::Agent)]);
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
                assert!(p >= Duration::from_millis(1000 / 8), "state {i}: Full ≤ 8 fps");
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
    fn state_dials() {
        // Thinking: a blue comet that goes round in 12 frames.
        let t0 = lit(AgentState::Thinking, 0, 0);
        assert!(!t0.is_empty() && t0.iter().all(|(_, ink)| *ink == Ink::Agent));
        assert_ne!(t0, lit(AgentState::Thinking, 0, 1));
        assert_eq!(lit(AgentState::Thinking, 0, 3), lit(AgentState::Thinking, 0, 15));
        assert_eq!(lit(AgentState::Connecting, 0, 5), lit(AgentState::Thinking, 0, 5));
        // Tool calls: orange ticks after twelve, kept at idle.
        assert_eq!(lit(AgentState::Idle, 2, 0), vec![(0, Ink::Agent), (1, Ink::Action), (2, Ink::Action)]);
        // Red only for needs-you: the permission wedge, held from the first frame.
        for (i, s) in ALL.into_iter().enumerate() {
            let red = lit(s, 0, 0).iter().any(|(_, ink)| *ink == Ink::Alert);
            assert_eq!(red, s == AgentState::Permission, "state {i}");
        }
        assert_eq!(ticks(&reading(AgentState::Permission, 0), &motion(AgentState::Permission, 0), 12)[0].alpha, 1.0);
        // Offline: no lit tick, dashed.
        assert!(lit(AgentState::Offline, 3, 0).is_empty());
    }
}
