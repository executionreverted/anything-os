//! Power: the battery (os-power), the screen backlight (brightnessctl, backlight class only: without
//! one it would drive keyboard LEDs), the power profile (power-profiles-daemon's `powerprofilesctl`)
//! and locking now (os-lock). Idle lock / screen-off times are theme keys (theme.rs → hypridle).
//! The charge limit is UPower's (`EnableChargeThreshold` on the battery, through busctl; polkit lets
//! the active session do it): the row shows only where the battery supports one. "60 Hz on battery"
//! is settings.json `battery_60hz` (prefs.rs), which the shell applies (os-shell poweractions.rs); its
//! row shows only with a built-in panel faster than 60 Hz.
use crate::sys::{run, run_for, spawn, CmdErr};

const UPOWER: &str = "org.freedesktop.UPower";
const DEVICE: &str = "org.freedesktop.UPower.Device";

/// The battery's charge limit (UPower): its device, whether it is on, where charging stops.
#[derive(Clone, Debug, PartialEq)]
pub struct ChargeLimit {
    pub path: String,
    pub on: bool,
    pub end: u32,
}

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
    /// None: the battery has no charge limit (or there is no battery, or no UPower).
    pub charge_limit: Option<ChargeLimit>,
    /// A built-in panel faster than 60 Hz with a 60 Hz mode (the "60 Hz on battery" row).
    pub fast_panel: bool,
}

pub fn load() -> Power {
    let battery = run("os-power", &[]).ok().and_then(|l| parse_battery(&l));
    let backlight = run_for("brightnessctl", &["-m", "-c", "backlight"], 3).ok().and_then(|t| parse_backlight(&t));
    let profiles = run_for("powerprofilesctl", &["list"], 5).map(|t| parse_profiles(&t)).map_err(|e| crate::i18n::t(profiles_off(&e)).to_string());
    let charge_limit = battery.as_ref().and_then(|_| charge_limit());
    let fast_panel = battery.is_some() && crate::sys::monitors().is_ok_and(|ms| ms.iter().any(|m| fast_panel(&m.name, m.width, m.height, &m.modes)));
    Power { battery, backlight, profiles, charge_limit, fast_panel }
}

/// A built-in panel (eDP, LVDS, DSI) with a mode above 60 Hz and one at 60 Hz at its resolution.
pub fn fast_panel(name: &str, w: u32, h: u32, modes: &[(u32, u32, f64)]) -> bool {
    let built_in = ["eDP", "LVDS", "DSI"].iter().any(|p| name.starts_with(p));
    let at = |f: &dyn Fn(f64) -> bool| modes.iter().any(|(mw, mh, r)| *mw == w && *mh == h && f(*r));
    built_in && at(&|r| r >= 61.0) && at(&|r| (r - 60.0).abs() < 0.6)
}

/// busctl's object path list: `ao 2 "/a" "/b"` → ["/a", "/b"].
pub fn parse_paths(text: &str) -> Vec<String> {
    text.split('"').skip(1).step_by(2).map(str::to_string).collect()
}

/// busctl's `b true`.
pub fn parse_bool(text: &str) -> Option<bool> {
    match text.trim().strip_prefix("b ")? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// busctl's `u 80`.
pub fn parse_u32(text: &str) -> Option<u32> {
    text.trim().strip_prefix("u ")?.trim().parse().ok()
}

fn charge_limit() -> Option<ChargeLimit> {
    let devices = run_for("busctl", &["--system", "call", UPOWER, "/org/freedesktop/UPower", UPOWER, "EnumerateDevices"], 3).ok()?;
    parse_paths(&devices).into_iter().filter(|p| p.contains("/battery_")).find_map(|path| {
        let get = |prop: &str| run_for("busctl", &["--system", "get-property", UPOWER, &path, DEVICE, prop], 3).ok();
        if get("ChargeThresholdSupported").and_then(|t| parse_bool(&t)) != Some(true) {
            return None;
        }
        let on = get("ChargeThresholdEnabled").and_then(|t| parse_bool(&t)).unwrap_or(false);
        let end = get("ChargeEndThreshold").and_then(|t| parse_u32(&t)).filter(|e| (50..100).contains(e)).unwrap_or(80);
        Some(ChargeLimit { path, on, end })
    })
}

pub fn set_charge_limit(path: &str, on: bool) -> Result<(), CmdErr> {
    run_for("busctl", &["--system", "call", UPOWER, path, DEVICE, "EnableChargeThreshold", "b", if on { "true" } else { "false" }], 10).map(|_| ())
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
    fn upower_answers_through_busctl() {
        assert_eq!(parse_paths("ao 2 \"/org/freedesktop/UPower/devices/line_power_AC\" \"/org/freedesktop/UPower/devices/battery_BAT0\"\n"), vec!["/org/freedesktop/UPower/devices/line_power_AC", "/org/freedesktop/UPower/devices/battery_BAT0"]);
        assert_eq!(parse_paths("ao 0\n"), Vec::<String>::new());
        assert_eq!(parse_bool("b true\n"), Some(true));
        assert_eq!(parse_bool("b false"), Some(false));
        assert_eq!(parse_bool("u 1"), None);
        assert_eq!(parse_u32("u 80\n"), Some(80));
        assert_eq!(parse_u32("b true"), None);
    }

    #[test]
    fn only_a_fast_built_in_panel_offers_60_hz() {
        let modes = [(2560, 1600, 165.0), (2560, 1600, 60.0), (1920, 1200, 60.0)];
        assert!(fast_panel("eDP-1", 2560, 1600, &modes));
        assert!(!fast_panel("DP-2", 2560, 1600, &modes), "an external monitor");
        assert!(!fast_panel("eDP-1", 1920, 1200, &modes), "no faster mode at this resolution");
        assert!(!fast_panel("eDP-1", 2560, 1600, &[(2560, 1600, 165.0)]), "no 60 Hz mode");
    }

    #[test]
    fn why_no_profiles() {
        assert_eq!(profiles_off(&CmdErr::Missing("powerprofilesctl".into())), "ppd_missing");
        assert_eq!(profiles_off(&CmdErr::Failed("Couldn't connect".into())), "ppd_stopped");
    }
}
