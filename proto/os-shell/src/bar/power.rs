//! Battery status for the bar. `os-power watch` (started by os-session) keeps
//! `$XDG_RUNTIME_DIR/os/power` current ("ac=1 battery=87 charging=0", battery=none without a system
//! battery); this thread checks the file's mtime every 5 s and reads it when it changed. The time left
//! comes from sysfs (energy or charge over the present rate) and is refreshed every minute while a
//! battery exists. Power profiles come from powerprofilesctl when it is installed.
use super::{has, run, Hub};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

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

fn state_file() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("os/power"))
}

/// Parses the power file; None without a battery.
pub fn parse(line: &str) -> Option<(bool, u32, bool)> {
    let mut ac = true;
    let mut battery = None;
    let mut charging = false;
    for (k, v) in line.split_whitespace().filter_map(|kv| kv.split_once('=')) {
        match k {
            "ac" => ac = v == "1",
            "battery" => battery = v.parse::<u32>().ok(),
            "charging" => charging = v == "1",
            _ => {}
        }
    }
    Some((ac, battery?.min(100), charging))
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

fn read() -> Option<Power> {
    let (ac, percent, charging) = parse(&std::fs::read_to_string(state_file()?).ok()?)?;
    let (profile, profiles) = profiles();
    Some(Power { ac, percent, charging, minutes: minutes(charging), profile, profiles })
}

pub fn start(hub: Hub) {
    std::thread::spawn(move || {
        let mut stamp: Option<SystemTime> = None;
        let mut last_read = Instant::now();
        let mut first = true;
        loop {
            let now = state_file().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok());
            let battery = hub.read().power.is_some();
            if first || now != stamp || (battery && last_read.elapsed() >= Duration::from_secs(60)) {
                first = false;
                stamp = now;
                last_read = Instant::now();
                let next = read();
                hub.update(|s| {
                    let changed = s.power != next;
                    s.power = next;
                    changed
                });
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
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
        let (profile, profiles) = profiles();
        hub.update(|s| s.power.as_mut().map_or(false, |p| {
            let changed = p.profile != profile;
            p.profile = profile;
            p.profiles = profiles;
            changed
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_line() {
        assert_eq!(parse("ac=0 battery=87 charging=0\n"), Some((false, 87, false)));
        assert_eq!(parse("ac=1 battery=none charging=0"), None);
        assert_eq!(parse("ac=1 battery=100 charging=1"), Some((true, 100, true)));
    }

    #[test]
    fn profiles_list() {
        let l = "  performance:\n    CpuDriver:\tintel_pstate\n    Degraded:   no\n\n* balanced:\n    CpuDriver:\tintel_pstate\n\n  power-saver:\n    CpuDriver:\tintel_pstate\n";
        let (cur, all) = parse_profiles(l);
        assert_eq!(cur.as_deref(), Some("balanced"));
        assert_eq!(all, vec!["performance", "balanced", "power-saver"]);
    }
}
