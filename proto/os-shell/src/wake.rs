//! What wakes the shell's state loop (surfaces.rs `start_ticker`), so that at rest it costs nothing.
//!
//! The loop sleeps on one channel. Everything that changes shared state from outside the UI thread
//! pokes it: every channel a worker thread hands results to the UI through is a [`channel`] (its sends
//! poke), and threads that publish through a flag or a mutex call [`poke`] themselves; inotify watches
//! (fswatch) poke for the inbox, the workspace definitions and the tile folder. What changes with time
//! alone is a deadline each subsystem reports (`Shell::tick_deadlines`): the loop arms one timer for
//! the earliest of them, or for the next turn of the minute.
//!
//! The minute is the one safety tick kept, because it is needed anyway: `{{clock|...}}` bindings,
//! "5 MIN AGO" labels, the lock screen's state file and the new day's review turn with the wall clock,
//! and nothing else would wake the loop for them. While the agent works (a turn, a build's scanner
//! light, a composer turn) the loop runs at 20 Hz as before; that is work, not rest.
use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The loop's pace while something is busy, and the soonest it looks again after a tick.
pub(crate) const BUSY: Duration = Duration::from_millis(50);

fn pair() -> &'static (async_channel::Sender<()>, async_channel::Receiver<()>) {
    static PAIR: OnceLock<(async_channel::Sender<()>, async_channel::Receiver<()>)> = OnceLock::new();
    // One pending wake is enough: a tick looks at everything.
    PAIR.get_or_init(|| async_channel::bounded(1))
}

/// Wakes the state loop from any thread (cheap; wakes coalesce).
pub(crate) fn poke() {
    let _ = pair().0.try_send(());
}

/// What the state loop sleeps on.
pub(crate) fn receiver() -> async_channel::Receiver<()> {
    pair().1.clone()
}

/// The sending half of a [`channel`]: a send also wakes the state loop.
pub(crate) struct Sender<T>(mpsc::Sender<T>);

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Sender<T> {
    pub fn send(&self, value: T) -> Result<(), mpsc::SendError<T>> {
        let sent = self.0.send(value);
        poke();
        sent
    }
}

/// A channel from a worker thread to the UI: what is sent is taken at once, not on a timer.
pub(crate) fn channel<T>() -> (Sender<T>, mpsc::Receiver<T>) {
    let (tx, rx) = mpsc::channel();
    (Sender(tx), rx)
}

/// When the state loop looks next: `BUSY` from now while something is busy, otherwise at the earliest
/// deadline or the next turn of the minute (`unix_ms`: the wall clock now), and with `per_second` (a
/// visible clock element) at the next turn of the second. Never sooner than `BUSY` from now, so a
/// deadline nobody clears can cost no more than the old fixed 20 Hz.
pub(crate) fn next_tick(now: Instant, unix_ms: u64, busy: bool, per_second: bool, deadlines: impl IntoIterator<Item = Instant>) -> Instant {
    let soonest = now + BUSY;
    if busy {
        return soonest;
    }
    // A little after the turn, so the clock read then is past it.
    let turn = |period: u64| now + Duration::from_millis(period - unix_ms % period + 5);
    let mut at = turn(60_000);
    if per_second {
        at = at.min(turn(1_000));
    }
    deadlines.into_iter().fold(at, Instant::min).max(soonest)
}

/// What a surface does at the end of a frame.
#[derive(Debug, PartialEq)]
pub(crate) enum Pace {
    /// Something moves: the next vsync frame.
    Frame,
    /// Nothing moves; something changes by itself then: one timer for it.
    At(Instant),
    /// Nothing moves and nothing is due (or the timer for it is already set).
    Rest,
}

/// The frame decision of a surface: `animating` (its parts' OR), the next moment it changes by itself
/// (`wake`) and the timer already set for it (`armed`).
pub(crate) fn pace(animating: bool, wake: Option<Instant>, armed: Option<Instant>) -> Pace {
    match wake {
        _ if animating => Pace::Frame,
        Some(at) if Some(at) != armed => Pace::At(at),
        _ => Pace::Rest,
    }
}

/// The wall clock in ms since the epoch.
pub(crate) fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_rest_the_loop_waits_for_the_minute() {
        let now = Instant::now();
        // 12:00:20.000: the minute turns in 40 s.
        let at = next_tick(now, 1_800_000_020_000, false, false, []);
        assert_eq!(at, now + Duration::from_millis(40_005));
        // Not a frame, not a 20 Hz tick: nothing earlier than that.
        assert!(at - now > Duration::from_secs(30));
    }

    #[test]
    fn busy_and_deadlines_come_first() {
        let now = Instant::now();
        let ms = 1_800_000_020_000;
        assert_eq!(next_tick(now, ms, true, false, []), now + BUSY);
        let toast = now + Duration::from_secs(4);
        assert_eq!(next_tick(now, ms, false, false, [now + Duration::from_secs(9), toast]), toast);
        // A clock element on screen: the next second (12:00:20.250 -> 750 ms).
        assert_eq!(next_tick(now, ms + 250, false, true, [toast]), now + Duration::from_millis(755));
    }

    #[test]
    fn a_past_deadline_costs_no_more_than_the_old_ticker() {
        let now = Instant::now();
        let stale = now.checked_sub(Duration::from_secs(5)).unwrap_or(now);
        assert_eq!(next_tick(now, 1_800_000_020_000, false, false, [stale]), now + BUSY);
    }

    #[test]
    fn an_idle_surface_requests_no_frame() {
        let now = Instant::now();
        assert_eq!(pace(false, None, None), Pace::Rest);
        assert_eq!(pace(true, None, None), Pace::Frame);
        let at = now + Duration::from_secs(3);
        assert_eq!(pace(false, Some(at), None), Pace::At(at));
        // Its timer is already set: nothing new.
        assert_eq!(pace(false, Some(at), Some(at)), Pace::Rest);
        assert_eq!(pace(true, Some(at), Some(at)), Pace::Frame);
    }

    #[test]
    fn a_send_wakes_the_loop() {
        let rx = receiver();
        while rx.try_recv().is_ok() {}
        let (tx, data) = channel();
        std::thread::spawn(move || tx.send(7).unwrap()).join().unwrap();
        assert_eq!(data.try_recv(), Ok(7));
        assert!(rx.try_recv().is_ok(), "the send poked");
    }
}
