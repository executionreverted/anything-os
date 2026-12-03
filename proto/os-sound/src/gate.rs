//! Policy and rate limits (design §7.2 Gate, §7.3 quiet/full columns). The gate decides whether a
//! cue sounds; it never shapes or delays one.
//!
//! - Off plays nothing. Quiet plays submit, reply (only after a turn over 1.5 s with the dock not
//!   focused), permission, error, notify, birth and the volume tick. Full adds the rest.
//! - Key clicks need `keys`, in either mode. The slide cue needs a running presentation.
//! - Turns run from submit to reply: at most one tool cue and one permission chime each.
//! - Per-cue spacing: error ≥ 3 s, notify ≥ 10 s, drag snap ≤ 12/s; tile prints ≤ 3 per batch.
//! - Micro and Ui cues are silent while a window is fullscreen.
//! - A token bucket (8/s, burst 4) caps everything below Attention; Attention cues always pass
//!   but still drain it.
//! - Birth plays once per boot (a marker in `$XDG_RUNTIME_DIR`, which is cleared at boot).
use crate::bank::{Class, Cue, TARGETS};
use crate::settings::{Mode, Settings};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// What the shell knows at the moment of the event.
#[derive(Clone, Copy, Debug, Default)]
pub struct Context {
    /// The dock input has keyboard focus (the user is looking at the reply as it streams).
    pub dock_focused: bool,
    /// A window is fullscreen on the output.
    pub fullscreen: bool,
    /// The presentation stage is open.
    pub presenting: bool,
}

const RATE: f32 = 8.0;
const BURST: f32 = 4.0;
const SLOW_TURN: Duration = Duration::from_millis(1500);
/// A gap this long between tile prints starts a new batch.
const BATCH_GAP: Duration = Duration::from_millis(1500);
const PRINTS_PER_BATCH: u32 = 3;

/// The shortest gap between two plays of `cue`, when it has one.
fn spacing(cue: Cue) -> Option<Duration> {
    match cue {
        Cue::Error => Some(Duration::from_secs(3)),
        Cue::Notify => Some(Duration::from_secs(10)),
        Cue::DragSnap => Some(Duration::from_millis(1000 / 12)),
        _ => None,
    }
}

pub struct Gate {
    settings: Settings,
    tokens: f32,
    refilled: Option<Instant>,
    last_played: Vec<Option<Instant>>,
    turn_start: Option<Instant>,
    tool_played: bool,
    permission_played: bool,
    batch_last: Option<Instant>,
    batch_count: u32,
    birth_played: bool,
    birth_marker: Option<PathBuf>,
}

impl Gate {
    /// `birth_marker`: where to remember that the boot sound played (None: once per gate).
    pub fn new(settings: Settings, birth_marker: Option<PathBuf>) -> Gate {
        Gate {
            settings,
            tokens: BURST,
            refilled: None,
            last_played: vec![None; TARGETS.len()],
            turn_start: None,
            tool_played: false,
            permission_played: false,
            batch_last: None,
            batch_count: 0,
            birth_played: false,
            birth_marker,
        }
    }

    /// The boot marker under `$XDG_RUNTIME_DIR/os`.
    pub fn runtime_birth_marker() -> Option<PathBuf> {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
        Some(PathBuf::from(dir).join("os/sound-birth"))
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    /// Records the event and says whether `cue` should sound now.
    pub fn admit(&mut self, cue: Cue, ctx: &Context, now: Instant) -> bool {
        let turn_took = self.track(cue, now);
        let ok = self.allowed(cue, ctx, now, turn_took) && self.take_token(cue, now);
        if ok {
            self.commit(cue, now);
        }
        ok
    }

    /// Bookkeeping that happens whether or not the cue sounds. Returns the turn length on reply.
    fn track(&mut self, cue: Cue, now: Instant) -> Option<Duration> {
        match cue {
            Cue::Submit => {
                self.turn_start = Some(now);
                self.tool_played = false;
                self.permission_played = false;
                None
            }
            Cue::Reply => {
                self.tool_played = false;
                self.permission_played = false;
                self.turn_start.take().map(|t| now.saturating_duration_since(t))
            }
            Cue::TilePrint => {
                if self.batch_last.is_none_or(|t| now.saturating_duration_since(t) >= BATCH_GAP) {
                    self.batch_count = 0;
                }
                self.batch_last = Some(now);
                None
            }
            _ => None,
        }
    }

    fn allowed(&self, cue: Cue, ctx: &Context, now: Instant, turn_took: Option<Duration>) -> bool {
        let full = match self.settings.mode {
            Mode::Off => return false,
            Mode::Quiet => false,
            Mode::Full => true,
        };
        if ctx.fullscreen && cue.class() <= Class::Ui {
            return false;
        }
        if let (Some(gap), Some(last)) = (spacing(cue), self.last_played[cue as usize]) {
            if now.saturating_duration_since(last) < gap {
                return false;
            }
        }
        match cue {
            Cue::Submit | Cue::Error | Cue::Notify | Cue::VolTick => true,
            // Only a user turn (opened by submit) can chime, and only a slow one.
            Cue::Reply => turn_took.is_some_and(|d| d > SLOW_TURN) && (full || !ctx.dock_focused),
            Cue::Permission => !self.permission_played,
            Cue::Birth => !self.birth_played && !self.birth_marker.as_ref().is_some_and(|p| p.exists()),
            Cue::Tool => full && !self.tool_played,
            Cue::TilePrint => full && self.batch_count < PRINTS_PER_BATCH,
            Cue::DockOpen
            | Cue::DockClose
            | Cue::MenuOpen
            | Cue::MenuSelect
            | Cue::DragLift
            | Cue::DragSnap
            | Cue::DragDrop
            | Cue::AtticIn
            | Cue::AtticOut => full,
            Cue::KeyA | Cue::KeyB | Cue::KeyC | Cue::KeySpace | Cue::KeyBack => self.settings.keys,
            Cue::Slide => ctx.presenting,
        }
    }

    fn take_token(&mut self, cue: Cue, now: Instant) -> bool {
        if let Some(t) = self.refilled {
            self.tokens = (self.tokens + now.saturating_duration_since(t).as_secs_f32() * RATE).min(BURST);
        }
        self.refilled = Some(now);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else if cue.class() == Class::Attention {
            self.tokens = (self.tokens - 1.0).max(0.0);
            true
        } else {
            false
        }
    }

    fn commit(&mut self, cue: Cue, now: Instant) {
        self.last_played[cue as usize] = Some(now);
        match cue {
            Cue::Tool => self.tool_played = true,
            Cue::Permission => self.permission_played = true,
            Cue::TilePrint => self.batch_count += 1,
            Cue::Birth => {
                self.birth_played = true;
                if let Some(p) = &self.birth_marker {
                    let written = p.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(p, b""));
                    if let Err(e) = written {
                        log::warn!("sound: cannot write the birth marker {}: {e}", p.display());
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(mode: Mode) -> Gate {
        Gate::new(Settings { mode, ..Settings::default() }, None)
    }

    fn ms(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// Plays a scripted turn and returns the cues that sounded.
    fn script(g: &mut Gate, events: &[(u64, Cue)], ctx: Context) -> Vec<Cue> {
        let t0 = Instant::now();
        events.iter().filter(|(t, c)| g.admit(*c, &ctx, ms(t0, *t))).map(|(_, c)| *c).collect()
    }

    /// A 10-tool turn: submit, ten tool calls that print tiles, two permission asks, a reply 6 s
    /// later, with the dock not focused.
    fn ten_tool_turn() -> Vec<(u64, Cue)> {
        let mut ev = vec![(0, Cue::Submit), (5, Cue::KeyA)];
        for i in 0..10u64 {
            let t = 300 + i * 500;
            ev.push((t, Cue::Tool));
            ev.push((t + 50, Cue::TilePrint));
            if i % 5 == 2 {
                ev.push((t + 100, Cue::Permission));
            }
        }
        ev.push((6000, Cue::Reply));
        ev
    }

    #[test]
    fn a_ten_tool_turn_in_quiet_mode_makes_at_most_three_sounds() {
        let played = script(&mut gate(Mode::Quiet), &ten_tool_turn(), Context::default());
        assert_eq!(played, vec![Cue::Submit, Cue::Permission, Cue::Reply]);
    }

    #[test]
    fn full_mode_ticks_one_tool_and_three_prints_per_batch() {
        let played = script(&mut gate(Mode::Full), &ten_tool_turn(), Context::default());
        assert_eq!(played.iter().filter(|c| **c == Cue::Tool).count(), 1);
        assert_eq!(played.iter().filter(|c| **c == Cue::Permission).count(), 1);
        // Prints 500 ms apart stay one batch.
        assert_eq!(played.iter().filter(|c| **c == Cue::TilePrint).count(), 3);
        assert_eq!(played.last(), Some(&Cue::Reply));
    }

    #[test]
    fn off_plays_nothing() {
        let played = script(&mut gate(Mode::Off), &ten_tool_turn(), Context::default());
        assert!(played.is_empty());
    }

    #[test]
    fn reply_needs_a_slow_turn_and_in_quiet_an_unfocused_dock() {
        let fast = [(0, Cue::Submit), (1200, Cue::Reply)];
        assert_eq!(script(&mut gate(Mode::Quiet), &fast, Context::default()), vec![Cue::Submit]);
        let slow = [(0, Cue::Submit), (2000, Cue::Reply)];
        let focused = Context { dock_focused: true, ..Context::default() };
        assert_eq!(script(&mut gate(Mode::Quiet), &slow, focused), vec![Cue::Submit]);
        assert_eq!(script(&mut gate(Mode::Full), &slow, focused), vec![Cue::Submit, Cue::Reply]);
        // A reply with no user turn (a heartbeat) never chimes.
        assert!(script(&mut gate(Mode::Full), &[(0, Cue::Reply)], Context::default()).is_empty());
    }

    #[test]
    fn spacing_limits_error_notify_and_snap() {
        let ev = [(0, Cue::Error), (1000, Cue::Error), (3100, Cue::Error)];
        assert_eq!(script(&mut gate(Mode::Quiet), &ev, Context::default()).len(), 2);
        let ev = [(0, Cue::Notify), (9000, Cue::Notify), (10_000, Cue::Notify)];
        assert_eq!(script(&mut gate(Mode::Quiet), &ev, Context::default()).len(), 2);
        // 30 snaps over one second: the bucket and the 12/s spacing both bite.
        let ev: Vec<_> = (0..30u64).map(|i| (i * 33, Cue::DragSnap)).collect();
        let n = script(&mut gate(Mode::Full), &ev, Context::default()).len();
        assert!((4..=12).contains(&n), "{n}");
    }

    #[test]
    fn the_bucket_allows_a_burst_of_four_then_eight_per_second() {
        let mut g = Gate::new(Settings { keys: true, ..Settings::default() }, None);
        let burst: Vec<_> = (0..10u64).map(|i| (i, Cue::KeyA)).collect();
        assert_eq!(script(&mut g, &burst, Context::default()).len(), 4);
        let mut g = Gate::new(Settings { keys: true, ..Settings::default() }, None);
        let steady: Vec<_> = (0..40u64).map(|i| (i * 50, Cue::KeyB)).collect();
        let n = script(&mut g, &steady, Context::default()).len();
        assert!((18..=21).contains(&n), "{n} keys over 2 s");
    }

    #[test]
    fn attention_passes_an_empty_bucket() {
        let mut g = Gate::new(Settings { keys: true, ..Settings::default() }, None);
        let ev = [(0, Cue::KeyA), (1, Cue::KeyA), (2, Cue::KeyA), (3, Cue::KeyA), (4, Cue::Permission)];
        assert_eq!(script(&mut g, &ev, Context::default()).last(), Some(&Cue::Permission));
    }

    #[test]
    fn key_clicks_need_the_setting() {
        assert!(script(&mut gate(Mode::Full), &[(0, Cue::KeyA)], Context::default()).is_empty());
    }

    #[test]
    fn fullscreen_silences_micro_and_ui_only() {
        let fs = Context { fullscreen: true, ..Context::default() };
        let ev = [(0, Cue::MenuOpen), (10, Cue::DragSnap), (20, Cue::VolTick), (30, Cue::Error)];
        assert_eq!(script(&mut gate(Mode::Full), &ev, fs), vec![Cue::VolTick, Cue::Error]);
    }

    #[test]
    fn slide_plays_only_while_presenting() {
        assert!(script(&mut gate(Mode::Full), &[(0, Cue::Slide)], Context::default()).is_empty());
        let on = Context { presenting: true, ..Context::default() };
        assert_eq!(script(&mut gate(Mode::Quiet), &[(0, Cue::Slide)], on), vec![Cue::Slide]);
    }

    #[test]
    fn birth_plays_once_per_boot() {
        let dir = std::env::temp_dir().join(format!("os-sound-test-{}", std::process::id()));
        let marker = dir.join("os/sound-birth");
        let _ = std::fs::remove_dir_all(&dir);
        let mut first = Gate::new(Settings::default(), Some(marker.clone()));
        assert_eq!(script(&mut first, &[(0, Cue::Birth), (5000, Cue::Birth)], Context::default()), vec![Cue::Birth]);
        // A restarted shell in the same boot finds the marker.
        let mut second = Gate::new(Settings::default(), Some(marker));
        assert!(script(&mut second, &[(0, Cue::Birth)], Context::default()).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
