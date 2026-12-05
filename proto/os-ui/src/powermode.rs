//! The session's power mode: one definition of "on battery" for every reader. The watcher
//! (`os-shell --power-watch`, UPower over D-Bus) keeps `$XDG_RUNTIME_DIR/os/power` current:
//!
//! `ac=0 battery=63 charging=0 mode=battery since=1765000000 rate_mw=7400 minutes=312`
//!
//! `mode` is `ac`, `battery` or `low`, decided by [`Machine`] with hysteresis: an unplug counts after
//! 5 s, a plug after 2 s (USB-C renegotiation and dock hiccups never flap); LOW enters at 20 % or less
//! on battery and leaves at 25 % or more, or on AC. The fallback writer (`os-power watch`, where UPower
//! is missing) writes the same line without hysteresis; a line without `mode` (an older writer) is read
//! from `ac` and the percentage. Readers watch the file (fswatch.rs) and never poll.
//!
//! No GPUI and no dependencies: os-backdrop includes this module (`#[path]`) too.
use std::path::PathBuf;

/// The unplug must hold this long before the mode leaves AC.
pub const UNPLUG_MS: u64 = 5_000;
/// The plug must hold this long before the mode returns to AC.
pub const PLUG_MS: u64 = 2_000;
/// LOW enters at or below this percent on battery...
pub const LOW_ENTER: u32 = 20;
/// ...and leaves at or above this one (or on AC).
pub const LOW_LEAVE: u32 = 25;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Ac,
    Battery,
    Low,
}

impl Mode {
    pub fn key(self) -> &'static str {
        match self {
            Mode::Ac => "ac",
            Mode::Battery => "battery",
            Mode::Low => "low",
        }
    }

    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "ac" => Some(Mode::Ac),
            "battery" => Some(Mode::Battery),
            "low" => Some(Mode::Low),
            _ => None,
        }
    }

    /// Battery or low.
    pub fn on_battery(self) -> bool {
        self != Mode::Ac
    }
}

/// One reading of the power file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub ac: bool,
    /// None without a system battery (desktops, VMs).
    pub percent: Option<u32>,
    pub charging: bool,
    pub mode: Mode,
    /// Unix time the mode last changed (0 when the writer does not say).
    pub since: u64,
    /// The battery's draw in mW (UPower's EnergyRate), when it reports one.
    pub rate_mw: Option<u32>,
    /// Minutes to empty (discharging) or to full (charging), when known.
    pub minutes: Option<u32>,
}

impl Reading {
    /// Parses a power line; unknown keys are skipped, a missing mode is derived (an older writer).
    pub fn parse(line: &str) -> Reading {
        let mut r = Reading { ac: true, ..Default::default() };
        let mut mode = None;
        for (k, v) in line.split_whitespace().filter_map(|kv| kv.split_once('=')) {
            match k {
                "ac" => r.ac = v == "1",
                "battery" => r.percent = v.parse::<u32>().ok().map(|p| p.min(100)),
                "charging" => r.charging = v == "1",
                "mode" => mode = Mode::parse(v),
                "since" => r.since = v.parse().unwrap_or(0),
                "rate_mw" => r.rate_mw = v.parse().ok().filter(|v| *v > 0),
                "minutes" => r.minutes = v.parse().ok().filter(|v| *v > 0),
                _ => {}
            }
        }
        r.mode = mode.unwrap_or(if r.ac {
            Mode::Ac
        } else if r.percent.is_some_and(|p| p <= LOW_ENTER) {
            Mode::Low
        } else {
            Mode::Battery
        });
        r
    }

    /// The line the watcher writes.
    pub fn line(&self) -> String {
        let mut s = format!(
            "ac={} battery={} charging={} mode={} since={}",
            u8::from(self.ac),
            self.percent.map_or("none".to_string(), |p| p.to_string()),
            u8::from(self.charging),
            self.mode.key(),
            self.since
        );
        if let Some(r) = self.rate_mw {
            s.push_str(&format!(" rate_mw={r}"));
        }
        if let Some(m) = self.minutes {
            s.push_str(&format!(" minutes={m}"));
        }
        s
    }
}

/// `$XDG_RUNTIME_DIR/os/power`.
pub fn path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("os/power"))
}

/// The file as it is now; None when no writer runs (yet).
pub fn read() -> Option<Reading> {
    std::fs::read_to_string(path()?).ok().map(|l| Reading::parse(&l))
}

/// The mode now (AC when nothing is known: a desktop, or the writer has not started).
pub fn current() -> Mode {
    read().map_or(Mode::Ac, |r| r.mode)
}

/// The hysteresis. Times are milliseconds on any monotonic clock; the caller feeds what the battery
/// says and sleeps until the deadline `feed` returns (a pending plug or unplug).
#[derive(Clone, Debug)]
pub struct Machine {
    mode: Mode,
    /// A change of the adapter that has not held long enough yet: (on battery, since ms).
    pending: Option<(bool, u64)>,
}

impl Machine {
    /// The first reading counts at once (no debounce at start).
    pub fn new(on_battery: bool, percent: Option<u32>) -> Machine {
        let mode = if !on_battery {
            Mode::Ac
        } else if percent.is_some_and(|p| p <= LOW_ENTER) {
            Mode::Low
        } else {
            Mode::Battery
        };
        Machine { mode, pending: None }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Takes a reading at `now_ms`. Returns when to feed again (ms) while a change waits to hold.
    pub fn feed(&mut self, on_battery: bool, percent: Option<u32>, now_ms: u64) -> Option<u64> {
        if on_battery != self.mode.on_battery() {
            let since = match self.pending {
                Some((b, t)) if b == on_battery => t,
                _ => {
                    self.pending = Some((on_battery, now_ms));
                    now_ms
                }
            };
            let hold = if on_battery { UNPLUG_MS } else { PLUG_MS };
            if now_ms.saturating_sub(since) < hold {
                return Some(since + hold);
            }
            self.pending = None;
            self.mode = if !on_battery {
                Mode::Ac
            } else if percent.is_some_and(|p| p <= LOW_ENTER) {
                Mode::Low
            } else {
                Mode::Battery
            };
            return None;
        }
        self.pending = None;
        match (self.mode, percent) {
            (Mode::Battery, Some(p)) if p <= LOW_ENTER => self.mode = Mode::Low,
            (Mode::Low, Some(p)) if p >= LOW_LEAVE => self.mode = Mode::Battery,
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_round_trip_and_old_lines_derive_the_mode() {
        let r = Reading::parse("ac=0 battery=63 charging=0 mode=battery since=1765000000 rate_mw=7400 minutes=312\n");
        assert_eq!(r, Reading { ac: false, percent: Some(63), charging: false, mode: Mode::Battery, since: 1765000000, rate_mw: Some(7400), minutes: Some(312) });
        assert_eq!(Reading::parse(&r.line()), r);
        // os-power's older line: no mode.
        assert_eq!(Reading::parse("ac=1 battery=87 charging=1").mode, Mode::Ac);
        assert_eq!(Reading::parse("ac=0 battery=87 charging=0").mode, Mode::Battery);
        assert_eq!(Reading::parse("ac=0 battery=12 charging=0").mode, Mode::Low);
        let none = Reading::parse("ac=1 battery=none charging=0 mode=ac");
        assert_eq!(none.percent, None);
        assert_eq!(none.line(), "ac=1 battery=none charging=0 mode=ac since=0");
        assert_eq!(Reading::parse("").mode, Mode::Ac, "an empty file is AC");
        assert_eq!(Reading::parse("ac=0 battery=50 mode=bogus").mode, Mode::Battery);
    }

    #[test]
    fn an_unplug_holds_five_seconds_and_a_plug_two() {
        let mut m = Machine::new(false, Some(80));
        assert_eq!(m.feed(true, Some(80), 1_000), Some(6_000), "unplugged: wait 5 s");
        assert_eq!(m.mode(), Mode::Ac);
        assert_eq!(m.feed(true, Some(80), 3_000), Some(6_000), "still waiting");
        assert_eq!(m.feed(true, Some(80), 6_000), None);
        assert_eq!(m.mode(), Mode::Battery);
        assert_eq!(m.feed(false, Some(80), 10_000), Some(12_000), "plugged: wait 2 s");
        assert_eq!(m.feed(false, Some(80), 12_000), None);
        assert_eq!(m.mode(), Mode::Ac);
    }

    #[test]
    fn a_flap_never_changes_the_mode() {
        let mut m = Machine::new(false, Some(80));
        m.feed(true, Some(80), 0);
        m.feed(false, Some(80), 2_000);
        assert_eq!(m.feed(true, Some(80), 4_000), Some(9_000), "the unplug starts over");
        m.feed(false, Some(80), 8_000);
        m.feed(true, Some(80), 20_000);
        assert_eq!(m.mode(), Mode::Ac);
        let mut b = Machine::new(true, Some(80));
        b.feed(false, Some(80), 0);
        b.feed(true, Some(80), 1_500);
        assert_eq!(b.feed(false, Some(80), 3_000), Some(5_000), "the plug starts over");
        assert_eq!(b.mode(), Mode::Battery);
    }

    #[test]
    fn low_has_hysteresis() {
        let mut m = Machine::new(true, Some(30));
        assert_eq!(m.mode(), Mode::Battery);
        m.feed(true, Some(21), 0);
        assert_eq!(m.mode(), Mode::Battery);
        m.feed(true, Some(20), 0);
        assert_eq!(m.mode(), Mode::Low);
        for p in [21, 22, 24, 23] {
            m.feed(true, Some(p), 0);
            assert_eq!(m.mode(), Mode::Low, "{p} % stays low");
        }
        m.feed(true, Some(25), 0);
        assert_eq!(m.mode(), Mode::Battery);
        m.feed(true, Some(15), 0);
        assert_eq!(m.mode(), Mode::Low);
        // Plugged in from LOW: straight to AC after the 2 s.
        m.feed(false, Some(15), 100);
        m.feed(false, Some(15), 2_100);
        assert_eq!(m.mode(), Mode::Ac);
        // Unplugged at 15 %: LOW at once when the unplug holds.
        m.feed(true, Some(15), 3_000);
        m.feed(true, Some(15), 8_000);
        assert_eq!(m.mode(), Mode::Low);
        assert_eq!(Machine::new(true, Some(10)).mode(), Mode::Low);
        assert_eq!(Machine::new(true, None).mode(), Mode::Battery, "no percentage: never low");
    }
}
