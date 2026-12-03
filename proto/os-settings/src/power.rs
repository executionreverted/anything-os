//! Power: the battery (os-power), the power profile (power-profiles-daemon's `powerprofilesctl`) and
//! locking now (os-lock). Idle lock / screen-off times are theme keys (theme.rs → hypridle).
use crate::sys::{run, run_for, spawn, CmdErr};

#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    pub percent: u32,
    pub charging: bool,
    pub ac: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Power {
    /// None: no system battery (desktops, VMs).
    pub battery: Option<Battery>,
    /// (available profiles, active one); Err: powerprofilesctl is missing or its daemon is not running.
    pub profiles: Result<(Vec<String>, String), String>,
}

pub fn load() -> Power {
    let battery = run("os-power", &[]).ok().and_then(|l| parse_battery(&l));
    let profiles = run_for("powerprofilesctl", &["list"], 5).map(|t| parse_profiles(&t)).map_err(|e| e.text());
    Power { battery, profiles }
}

/// `ac=1 battery=87 charging=0` (battery=none without a system battery).
pub fn parse_battery(line: &str) -> Option<Battery> {
    let field = |k: &str| line.split_whitespace().find_map(|w| w.strip_prefix(k)?.strip_prefix('='));
    Some(Battery { percent: field("battery")?.parse().ok()?, charging: field("charging") == Some("1"), ac: field("ac") == Some("1") })
}

/// `powerprofilesctl list`: profile names end with ':' at the start of a line; '*' marks the active one.
pub fn parse_profiles(text: &str) -> (Vec<String>, String) {
    let mut all = Vec::new();
    let mut active = String::new();
    for line in text.lines() {
        let t = line.trim_start();
        let (star, rest) = match t.strip_prefix('*') {
            Some(r) => (true, r.trim_start()),
            None => (false, t),
        };
        let Some(name) = rest.strip_suffix(':') else { continue };
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        if star {
            active = name.to_string();
        }
        all.push(name.to_string());
    }
    (all, active)
}

pub fn set_profile(p: &str) -> Result<(), CmdErr> {
    run_for("powerprofilesctl", &["set", p], 5).map(|_| ())
}

pub fn lock_now() -> Result<(), CmdErr> {
    spawn("os-lock", &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_line() {
        assert_eq!(parse_battery("ac=1 battery=none charging=0"), None);
        assert_eq!(parse_battery("ac=0 battery=87 charging=0"), Some(Battery { percent: 87, charging: false, ac: false }));
    }

    #[test]
    fn profiles_list() {
        let t = "  performance:\n    CpuDriver:\tintel_pstate\n\n* balanced:\n    CpuDriver:\tintel_pstate\n\n  power-saver:\n    CpuDriver:\tintel_pstate\n";
        let (all, active) = parse_profiles(t);
        assert_eq!(all, vec!["performance", "balanced", "power-saver"]);
        assert_eq!(active, "balanced");
    }
}
