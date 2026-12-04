//! Power: the battery (os-power), the screen backlight (brightnessctl, backlight class only: without
//! one it would drive keyboard LEDs), the power profile (power-profiles-daemon's `powerprofilesctl`)
//! and locking now (os-lock). Idle lock / screen-off times are theme keys (theme.rs → hypridle).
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
    /// Screen backlight in percent; None without one (desktops, external monitors, VMs).
    pub backlight: Option<u32>,
    /// (available profiles, active one); Err: why there are none (the i18n text).
    pub profiles: Result<(Vec<String>, String), String>,
}

pub fn load() -> Power {
    let battery = run("os-power", &[]).ok().and_then(|l| parse_battery(&l));
    let backlight = run_for("brightnessctl", &["-m", "-c", "backlight"], 3).ok().and_then(|t| parse_backlight(&t));
    let profiles = run_for("powerprofilesctl", &["list"], 5).map(|t| parse_profiles(&t)).map_err(|e| crate::i18n::t(profiles_off(&e)).to_string());
    Power { battery, backlight, profiles }
}

/// i18n key of why there are no power profiles: the package is missing, or its daemon does not answer.
pub fn profiles_off(e: &CmdErr) -> &'static str {
    match e {
        CmdErr::Missing(_) => "ppd_missing",
        CmdErr::Failed(_) => "ppd_stopped",
    }
}

/// `brightnessctl -m`: "intel_backlight,backlight,400,42%,960" → 42.
pub fn parse_backlight(text: &str) -> Option<u32> {
    let pct = text.lines().next()?.split(',').nth(3)?.trim().strip_suffix('%')?;
    pct.parse().ok().map(|p: u32| p.min(100))
}

/// Sets the backlight; never fully dark (at least 2 raw steps, like the brightness keys).
pub fn set_backlight(percent: u32) -> Result<(), CmdErr> {
    run_for("brightnessctl", &["-q", "-c", "backlight", "-n2", "set", &format!("{percent}%")], 5).map(|_| ())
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

    #[test]
    fn backlight_line() {
        assert_eq!(parse_backlight("intel_backlight,backlight,400,42%,960
"), Some(42));
        assert_eq!(parse_backlight("amdgpu_bl0,backlight,255,100%,255"), Some(100));
        assert_eq!(parse_backlight(""), None);
        assert_eq!(parse_backlight("Failed to read any devices."), None);
    }

    #[test]
    fn why_no_profiles() {
        assert_eq!(profiles_off(&CmdErr::Missing("powerprofilesctl".into())), "ppd_missing");
        assert_eq!(profiles_off(&CmdErr::Failed("Couldn't connect".into())), "ppd_stopped");
    }
}
