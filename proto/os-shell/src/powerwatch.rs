//! `os-shell --power-watch`: the session's power watcher (os-session starts it; its own process, so
//! it outlives shell restarts, named `os-powerd` so `pgrep -x os-shell` never sees it). UPower is the
//! source: it polls the battery itself at its own adaptive rate and signals the adapter and the charge
//! (PropertiesChanged); this process sleeps on those signals and writes `$XDG_RUNTIME_DIR/os/power`
//! (os_ui::powermode, with the hysteresis of its `Machine`) only when the line changes.
//!
//! Exits non-zero when UPower does not answer (no system bus, a dev VM without it): os-session then
//! runs `os-power watch`, the sysfs fallback.
use os_ui::powermode::{Machine, Mode, Reading};
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zbus::zvariant::OwnedValue;

const UPOWER: &str = "org.freedesktop.UPower";
const DISPLAY: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
/// UPower device State: 1 charging, 2 discharging, 4 fully charged, 5 pending charge.
const CHARGING: u32 = 1;
const DISCHARGING: u32 = 2;
/// A read that failed (UPower restarting) is tried again after this.
const RETRY: Duration = Duration::from_secs(5);
/// Signals a change produces come in bursts; one read takes them all.
const BURST: Duration = Duration::from_millis(200);

/// What UPower says, before the hysteresis.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Raw {
    pub on_battery: bool,
    pub present: bool,
    pub percent: f64,
    pub state: u32,
    /// Watts.
    pub rate: f64,
    /// Seconds.
    pub to_empty: i64,
    pub to_full: i64,
}

impl Raw {
    /// The file's line for this reading under `mode`, changed at `since`.
    pub fn reading(&self, mode: Mode, since: u64) -> Reading {
        let percent = self.present.then(|| self.percent.round().clamp(0.0, 100.0) as u32);
        let secs = match self.state {
            DISCHARGING => self.to_empty,
            CHARGING => self.to_full,
            _ => 0,
        };
        Reading {
            ac: !self.on_battery,
            percent,
            charging: self.present && self.state == CHARGING,
            mode,
            since,
            rate_mw: (self.present && self.rate > 0.0).then(|| (self.rate * 1000.0).round() as u32),
            // UPower reports nothing useful past two days (and 0 while it is still estimating).
            minutes: (self.present && secs > 0 && secs < 48 * 3600).then(|| ((secs + 30) / 60) as u32),
        }
    }
}

fn props(conn: &zbus::blocking::Connection, path: &str, iface: &str) -> zbus::Result<HashMap<String, OwnedValue>> {
    let reply = conn.call_method(Some(UPOWER), path, Some("org.freedesktop.DBus.Properties"), "GetAll", &(iface,))?;
    reply.body().deserialize()
}

fn read(conn: &zbus::blocking::Connection) -> zbus::Result<Raw> {
    let up = props(conn, "/org/freedesktop/UPower", UPOWER)?;
    let dev = props(conn, DISPLAY, "org.freedesktop.UPower.Device").unwrap_or_default();
    let get = |m: &HashMap<String, OwnedValue>, k: &str| m.get(k).cloned();
    let b = |v: Option<OwnedValue>| v.and_then(|v| v.downcast_ref::<bool>().ok()).unwrap_or(false);
    let f = |v: Option<OwnedValue>| v.and_then(|v| v.downcast_ref::<f64>().ok()).unwrap_or(0.0);
    let u = |v: Option<OwnedValue>| v.and_then(|v| v.downcast_ref::<u32>().ok()).unwrap_or(0);
    let i = |v: Option<OwnedValue>| v.and_then(|v| v.downcast_ref::<i64>().ok()).unwrap_or(0);
    // The display device is the combined system battery; Type 2 is a battery (0 when there is none).
    let present = b(get(&dev, "IsPresent")) && u(get(&dev, "Type")) == 2;
    Ok(Raw {
        on_battery: b(get(&up, "OnBattery")),
        present,
        percent: f(get(&dev, "Percentage")),
        state: u(get(&dev, "State")),
        rate: f(get(&dev, "EnergyRate")),
        to_empty: i(get(&dev, "TimeToEmpty")),
        to_full: i(get(&dev, "TimeToFull")),
    })
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn publish(line: &str) {
    let Some(path) = os_ui::powermode::path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, format!("{line}\n")).and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
        log::warn!("[power] cannot write {}", path.display());
    }
}

/// Sends a tick for every UPower PropertiesChanged signal; returns when the bus goes away.
fn listen(conn: zbus::blocking::Connection, tx: mpsc::Sender<()>) {
    let rule = || -> zbus::Result<zbus::MatchRule<'static>> {
        Ok(zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(UPOWER)?
            .interface("org.freedesktop.DBus.Properties")?
            .member("PropertiesChanged")?
            .build())
    };
    let Ok(rule) = rule() else { return };
    let Ok(it) = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(32)) else { return };
    for _ in it {
        if tx.send(()).is_err() {
            return;
        }
    }
}

/// Names the process so `pgrep -x os-shell` (and `pkill -x os-shell`, Settings' shell restart) skip it.
fn rename() {
    #[cfg(target_os = "linux")]
    // SAFETY: PR_SET_NAME reads a NUL-terminated string of at most 16 bytes.
    unsafe {
        libc::prctl(libc::PR_SET_NAME, c"os-powerd".as_ptr() as libc::c_ulong, 0, 0, 0);
    }
}

pub(crate) fn run() -> i32 {
    rename();
    let conn = match zbus::blocking::Connection::system() {
        Ok(c) => c,
        Err(e) => {
            log::warn!("[power] no system bus: {e}");
            return 3;
        }
    };
    let mut raw = match read(&conn) {
        Ok(r) => r,
        Err(e) => {
            log::warn!("[power] UPower does not answer: {e}");
            return 3;
        }
    };
    let (tx, rx) = mpsc::channel();
    let c = conn.clone();
    std::thread::spawn(move || listen(c, tx));
    let start = Instant::now();
    let ms = || start.elapsed().as_millis() as u64;
    let mut machine = Machine::new(raw.on_battery, raw.present.then_some(raw.percent.round() as u32));
    let mut since = unix_now();
    let mut last = String::new();
    let mut deadline: Option<u64> = None;
    log::info!("[power] watching UPower: {}", machine.mode().key());
    loop {
        let line = raw.reading(machine.mode(), since).line();
        if line != last {
            publish(&line);
            last = line;
        }
        let woke = match deadline {
            Some(d) => rx.recv_timeout(Duration::from_millis(d.saturating_sub(ms()))),
            None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        if woke == Err(mpsc::RecvTimeoutError::Disconnected) {
            log::warn!("[power] the system bus went away");
            return 4;
        }
        while rx.recv_timeout(BURST).is_ok() {}
        match read(&conn) {
            Ok(r) => raw = r,
            Err(e) => {
                log::warn!("[power] read: {e}");
                deadline = Some(ms() + RETRY.as_millis() as u64);
                continue;
            }
        }
        let before = machine.mode();
        deadline = machine.feed(raw.on_battery, raw.present.then_some(raw.percent.round() as u32), ms());
        if machine.mode() != before {
            since = unix_now();
            log::info!("[power] {} -> {}", before.key(), machine.mode().key());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upower_readings_become_lines() {
        let r = Raw { on_battery: true, present: true, percent: 62.6, state: DISCHARGING, rate: 7.43, to_empty: 18_700, to_full: 0 };
        assert_eq!(r.reading(Mode::Battery, 9).line(), "ac=0 battery=63 charging=0 mode=battery since=9 rate_mw=7430 minutes=312");
        let c = Raw { on_battery: false, present: true, percent: 80.0, state: CHARGING, rate: 30.0, to_empty: 0, to_full: 1_800 };
        assert_eq!(c.reading(Mode::Ac, 1).line(), "ac=1 battery=80 charging=1 mode=ac since=1 rate_mw=30000 minutes=30");
        // At a charge threshold: plugged in, not charging, no rate.
        let held = Raw { on_battery: false, present: true, percent: 80.0, state: 5, rate: 0.0, to_empty: 0, to_full: 0 };
        assert_eq!(held.reading(Mode::Ac, 1).line(), "ac=1 battery=80 charging=0 mode=ac since=1");
        // A desktop: no battery.
        let desk = Raw::default();
        assert_eq!(desk.reading(Mode::Ac, 0).line(), "ac=1 battery=none charging=0 mode=ac since=0");
        // Estimates past two days are noise.
        let idle = Raw { to_empty: 3 * 86_400, ..r };
        assert_eq!(idle.reading(Mode::Battery, 0).minutes, None);
    }
}
