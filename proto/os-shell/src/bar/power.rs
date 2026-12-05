//! Battery status for the bar. The power watcher (`os-shell --power-watch`, else `os-power watch`) keeps
//! `$XDG_RUNTIME_DIR/os/power` current; crate::power reads it on inotify and this module turns each
//! change into the bar's `Power`. The time left comes with the line (UPower's estimate) or, from the
//! fallback writer, from sysfs at that moment. The power profile is read once and again on
//! power-profiles-daemon's PropertiesChanged signal: no timer, no process per minute.
use super::{has, run, Hub};
use os_ui::powermode::Reading;
use std::path::Path;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
pub struct Power {
    pub ac: bool,
    pub percent: u32,
    pub charging: bool,
    /// Minutes until empty (discharging) or full (charging), when the battery reports a rate.
    pub minutes: Option<u32>,
    pub profile: Option<String>,
    pub profiles: Vec<String>,
}

impl Power {
    /// R1 territory: the battery is almost empty and nothing charges it.
    pub fn critical(&self) -> bool {
        !self.ac && !self.charging && self.percent <= 10
    }
}

/// The profile as last read: (active, all).
static PROFILES: Mutex<(Option<String>, Vec<String>)> = Mutex::new((None, Vec::new()));

fn profiles_now() -> (Option<String>, Vec<String>) {
    PROFILES.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn num(path: &Path) -> Option<f64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Minutes to empty or to full over every system battery (sysfs), if they report a rate.
fn minutes(charging: bool) -> Option<u32> {
    let (mut now, mut full, mut rate) = (0.0, 0.0, 0.0);
    for dir in std::fs::read_dir("/sys/class/power_supply").ok()?.flatten().map(|e| e.path()) {
        let kind = std::fs::read_to_string(dir.join("type")).unwrap_or_default();
        let scope = std::fs::read_to_string(dir.join("scope")).unwrap_or_default();
        if kind.trim() != "Battery" || scope.trim() == "Device" {
            continue;
        }
        let (n, f, r) = match (num(&dir.join("energy_now")), num(&dir.join("energy_full")), num(&dir.join("power_now"))) {
            (Some(n), Some(f), Some(r)) => (n, f, r),
            _ => match (num(&dir.join("charge_now")), num(&dir.join("charge_full")), num(&dir.join("current_now"))) {
                (Some(n), Some(f), Some(r)) => (n, f, r),
                _ => continue,
            },
        };
        now += n;
        full += f;
        rate += r.abs();
    }
    if rate <= 0.0 {
        return None;
    }
    let hours = if charging { (full - now).max(0.0) / rate } else { now / rate };
    Some((hours * 60.0).round() as u32).filter(|m| *m > 0 && *m < 48 * 60)
}

/// Current profile and the available ones (`powerprofilesctl list` marks the current one with '*').
pub fn parse_profiles(list: &str) -> (Option<String>, Vec<String>) {
    let mut current = None;
    let mut all = Vec::new();
    for line in list.lines() {
        let t = line.trim();
        let Some(name) = t.strip_suffix(':') else { continue };
        let (star, name) = match name.strip_prefix('*') {
            Some(n) => (true, n.trim()),
            None => (false, name.trim()),
        };
        if name.is_empty() || name.contains(' ') {
            continue;
        }
        if star {
            current = Some(name.to_string());
        }
        all.push(name.to_string());
    }
    (current, all)
}

fn profiles() -> (Option<String>, Vec<String>) {
    if !has("powerprofilesctl") {
        return (None, Vec::new());
    }
    run("powerprofilesctl", &["list"]).map(|l| parse_profiles(&l)).unwrap_or_default()
}

/// The bar's battery from a reading; None without a battery.
pub fn of(r: &Reading, profile: (Option<String>, Vec<String>)) -> Option<Power> {
    let percent = r.percent?;
    let minutes = r.minutes.or_else(|| minutes(r.charging));
    Some(Power { ac: r.ac, percent, charging: r.charging, minutes, profile: profile.0, profiles: profile.1 })
}

fn apply(hub: &Hub, r: &Option<Reading>) {
    let next = r.as_ref().and_then(|r| of(r, profiles_now()));
    hub.update(|s| {
        let changed = s.power != next;
        s.power = next;
        changed
    });
}

/// Reads the profiles again and shows them.
fn refresh_profiles(hub: &Hub) {
    let (profile, all) = profiles();
    *PROFILES.lock().unwrap_or_else(|e| e.into_inner()) = (profile.clone(), all.clone());
    hub.update(|s| {
        s.power.as_mut().map_or(false, |p| {
            let changed = p.profile != profile || p.profiles != all;
            p.profile = profile;
            p.profiles = all;
            changed
        })
    });
}

/// Calls `on` for every PropertiesChanged of power-profiles-daemon; returns when there is no system bus.
fn listen_profiles(on: impl Fn()) {
    let Ok(conn) = zbus::blocking::Connection::system() else { return };
    let rule = || -> zbus::Result<zbus::MatchRule<'static>> {
        Ok(zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.DBus.Properties")?
            .member("PropertiesChanged")?
            .path("/org/freedesktop/UPower/PowerProfiles")?
            .build())
    };
    let Ok(rule) = rule() else { return };
    let Ok(it) = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(8)) else { return };
    for _ in it {
        on();
    }
}

pub fn start(hub: Hub) {
    let h = hub.clone();
    std::thread::spawn(move || {
        refresh_profiles(&h);
        if has("powerprofilesctl") {
            listen_profiles(|| refresh_profiles(&h));
        }
    });
    crate::power::start();
    crate::power::subscribe(move |r| apply(&hub, r));
}

/// Switches the power profile.
pub fn set_profile(hub: &Hub, name: String) {
    hub.update(|s| s.power.as_mut().map_or(false, |p| {
        p.profile = Some(name.clone());
        true
    }));
    let hub = hub.clone();
    std::thread::spawn(move || {
        let _ = run("powerprofilesctl", &["set", &name]);
        refresh_profiles(&hub);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_becomes_the_battery_key() {
        let r = Reading::parse("ac=0 battery=87 charging=0 mode=battery since=1 rate_mw=6000 minutes=200");
        let p = of(&r, (Some("balanced".into()), vec!["balanced".into()])).unwrap();
        assert_eq!((p.ac, p.percent, p.charging, p.minutes, p.profile.as_deref()), (false, 87, false, Some(200), Some("balanced")));
        assert_eq!(of(&Reading::parse("ac=1 battery=none charging=0 mode=ac"), (None, Vec::new())), None);
    }

    #[test]
    fn profiles_list() {
        let l = "  performance:\n    CpuDriver:\tintel_pstate\n    Degraded:   no\n\n* balanced:\n    CpuDriver:\tintel_pstate\n\n  power-saver:\n    CpuDriver:\tintel_pstate\n";
        let (cur, all) = parse_profiles(l);
        assert_eq!(cur.as_deref(), Some("balanced"));
        assert_eq!(all, vec!["performance", "balanced", "power-saver"]);
    }
}
