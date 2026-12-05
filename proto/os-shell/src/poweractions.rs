//! What the shell does itself when the power mode changes (power.rs), on one thread:
//! - Low battery: power-profiles-daemon's power saver, with one quiet notice; the profile the user had
//!   comes back when the machine is plugged in (unless they picked another meanwhile). The profile to
//!   restore lives in `$XDG_RUNTIME_DIR/os/power-saver-from`, so a shell restart keeps it.
//! - "60 Hz on battery" (settings.json `battery_60hz`, Settings > Power, off by default): the built-in
//!   panel (eDP, LVDS, DSI) drops to its 60 Hz mode at the same resolution on battery and goes back to
//!   its preferred mode on AC, through `hyprctl eval` (no reload). Never a panel the user pinned a mode
//!   for in Settings > Display (display.lua), never an external monitor, and at most one switch per
//!   output every DWELL (a modeset blanks some panels for a moment). The switched outputs are kept in
//!   `$XDG_RUNTIME_DIR/os/hz60` for the way back.
use crate::i18n;
use os_ui::powermode::Mode;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

/// At most one refresh switch per output this often.
pub(crate) const DWELL: Duration = Duration::from_secs(30);
const SAVER: &str = "power-saver";
/// The settings.json key of "60 Hz on battery".
pub(crate) const HZ60_KEY: &str = "battery_60hz";

/// A notice for the Island, taken by the state loop (main.rs).
static NOTICE: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn take_notice() -> Option<String> {
    NOTICE.lock().unwrap_or_else(|e| e.into_inner()).take()
}

fn notice(text: String) {
    *NOTICE.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    crate::wake::poke();
}

fn runtime(name: &str) -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("os").join(name))
}

fn run(prog: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(prog).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

// ---- low battery: power saver

/// What to do with the profile on a mode change: Some(profile) to set.
/// `from`: the profile saved when low battery switched to power saver.
pub(crate) fn saver_step(prev: Mode, next: Mode, current: &str, from: Option<&str>) -> (Option<String>, SaverMemo) {
    if next == Mode::Low && prev != Mode::Low {
        if current == SAVER || current.is_empty() {
            return (None, SaverMemo::Keep);
        }
        return (Some(SAVER.into()), SaverMemo::Save(current.into()));
    }
    if next == Mode::Ac {
        if let Some(from) = from {
            // The user moved off power saver meanwhile: theirs stays.
            let back = (current == SAVER).then(|| from.to_string());
            return (back, SaverMemo::Clear);
        }
    }
    (None, SaverMemo::Keep)
}

#[derive(Debug, PartialEq)]
pub(crate) enum SaverMemo {
    Keep,
    Save(String),
    Clear,
}

fn low_battery(prev: Mode, next: Mode) {
    let memo_path = runtime("power-saver-from");
    let from = memo_path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if next != Mode::Low && !(next == Mode::Ac && from.is_some()) {
        return;
    }
    let Some(current) = run("powerprofilesctl", &["get"]) else { return };
    let (set, memo) = saver_step(prev, next, &current, from.as_deref());
    if let Some(p) = &set {
        log::info!("[power] {} -> profile {p}", next.key());
        if run("powerprofilesctl", &["set", p]).is_none() {
            return;
        }
        if p == SAVER {
            notice(i18n::t("power_low_saver").to_string());
        }
    }
    if let Some(path) = memo_path {
        match memo {
            SaverMemo::Save(p) => {
                let _ = std::fs::write(path, p);
            }
            SaverMemo::Clear => {
                let _ = std::fs::remove_file(path);
            }
            SaverMemo::Keep => {}
        }
    }
}

// ---- 60 Hz on battery

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Monitor {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh: f64,
    pub scale: f64,
    /// (width, height, refresh) from availableModes.
    pub modes: Vec<(u32, u32, f64)>,
}

fn parse_mode(s: &str) -> Option<(u32, u32, f64)> {
    let (res, rate) = s.trim().trim_end_matches("Hz").split_once('@')?;
    let (w, h) = res.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, rate.parse().ok()?))
}

pub(crate) fn parse_monitors(json: &str) -> Vec<Monitor> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .into_iter()
        .flatten()
        .map(|m| Monitor {
            name: m["name"].as_str().unwrap_or("").to_string(),
            width: m["width"].as_u64().unwrap_or(0) as u32,
            height: m["height"].as_u64().unwrap_or(0) as u32,
            refresh: m["refreshRate"].as_f64().unwrap_or(0.0),
            scale: m["scale"].as_f64().unwrap_or(1.0),
            modes: m["availableModes"].as_array().into_iter().flatten().filter_map(|x| x.as_str().and_then(parse_mode)).collect(),
        })
        .collect()
}

/// The built-in panel's connectors.
pub(crate) fn built_in(name: &str) -> bool {
    ["eDP", "LVDS", "DSI"].iter().any(|p| name.starts_with(p))
}

/// The user pinned a mode for this output in Settings > Display (display.lua).
pub(crate) fn pinned(display_lua: &str, name: &str) -> bool {
    let needle = format!("output = \"{name}\"");
    display_lua.lines().any(|l| l.contains("hl.monitor") && l.contains(&needle))
}

/// The Lua that drops `m` to 60 Hz on battery: a built-in panel above 60 Hz, not pinned, with a
/// 60 Hz mode at its resolution.
pub(crate) fn to_60(m: &Monitor, display_lua: &str) -> Option<String> {
    if !built_in(&m.name) || pinned(display_lua, &m.name) || m.refresh < 61.0 {
        return None;
    }
    let (w, h, r) = m.modes.iter().copied().filter(|(w, h, r)| *w == m.width && *h == m.height && (*r - 60.0).abs() < 0.6).min_by(|a, b| (a.2 - 60.0).abs().total_cmp(&(b.2 - 60.0).abs()))?;
    Some(format!("hl.monitor({{ output = \"{}\", mode = \"{w}x{h}@{r:.2}\", position = \"auto\", scale = {} }})", m.name, fmt_scale(m.scale)))
}

/// The Lua that gives `m` its preferred mode back (hyprland.lua's default for every output).
pub(crate) fn back(m: &Monitor) -> String {
    format!("hl.monitor({{ output = \"{}\", mode = \"preferred\", position = \"auto\", scale = {} }})", m.name, fmt_scale(m.scale))
}

fn fmt_scale(s: f64) -> String {
    let t = format!("{s:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn hz60_on() -> bool {
    crate::keep::settings()[HZ60_KEY].as_bool().unwrap_or(false)
}

/// The outputs this module switched to 60 Hz.
fn switched() -> Vec<String> {
    runtime("hz60").and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

fn save_switched(names: &[String]) {
    let Some(p) = runtime("hz60") else { return };
    if names.is_empty() {
        let _ = std::fs::remove_file(p);
    } else {
        let _ = std::fs::write(p, names.join("\n") + "\n");
    }
}

/// When the next switch may happen: None now, else how long to wait.
pub(crate) fn dwell_left(last: Option<Instant>, now: Instant) -> Option<Duration> {
    let left = last.map(|l| (l + DWELL).saturating_duration_since(now))?;
    (!left.is_zero()).then_some(left)
}

/// Brings the refresh in line with `mode` and the setting. Returns how long to wait when the dwell
/// holds a switch back.
fn refresh(mode: Mode, last: &mut Option<Instant>) -> Option<Duration> {
    let want = mode.on_battery() && hz60_on();
    let done = switched();
    if want == !done.is_empty() && !want {
        return None;
    }
    let monitors = parse_monitors(&run("hyprctl", &["monitors", "-j"])?);
    let lua = std::fs::read_to_string(crate::home_dir().join(".config/os/display.lua")).unwrap_or_default();
    let todo: Vec<(String, String)> = if want {
        monitors.iter().filter(|m| !done.contains(&m.name)).filter_map(|m| to_60(m, &lua).map(|l| (m.name.clone(), l))).collect()
    } else {
        monitors.iter().filter(|m| done.contains(&m.name)).map(|m| (m.name.clone(), back(m))).collect()
    };
    if todo.is_empty() {
        if !want {
            save_switched(&[]);
        }
        return None;
    }
    if let Some(wait) = dwell_left(*last, Instant::now()) {
        return Some(wait);
    }
    let mut now_switched = if want { done } else { Vec::new() };
    for (name, l) in todo {
        let ok = run("hyprctl", &["eval", &l]).is_some_and(|o| o.is_empty() || o == "ok");
        log::info!("[power] {name}: {} ({})", if want { "60 Hz on battery" } else { "preferred mode" }, if ok { "ok" } else { "failed" });
        if want && ok {
            now_switched.push(name);
        }
    }
    *last = Some(Instant::now());
    save_switched(&now_switched);
    None
}

enum Tick {
    Mode(Mode),
    Settings,
}

/// Starts the thread (once).
pub(crate) fn start() {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    let (tx, rx) = mpsc::channel::<Tick>();
    let t = tx.clone();
    crate::power::start();
    crate::power::subscribe(move |r| {
        let _ = t.send(Tick::Mode(r.as_ref().map_or(Mode::Ac, |r| r.mode)));
    });
    let settings = crate::home_dir().join(".config/os/settings.json");
    let _ = os_ui::fswatch::spawn(vec![settings], move || {
        let _ = tx.send(Tick::Settings);
    });
    std::thread::Builder::new()
        .name("power-actions".into())
        .spawn(move || {
            // Unknown until the first reading: the first one is a change only when it is low.
            let mut mode = Mode::Ac;
            let mut first = true;
            let mut last_switch: Option<Instant> = None;
            let mut wait: Option<Duration> = None;
            loop {
                let tick = match wait {
                    Some(w) => match rx.recv_timeout(w) {
                        Ok(t) => Some(t),
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    },
                    None => match rx.recv() {
                        Ok(t) => Some(t),
                        Err(_) => return,
                    },
                };
                // Every reading comes here (the charge, the draw): only a new mode, a settings change
                // or a dwell that ended has work.
                let due = match tick {
                    Some(Tick::Mode(next)) if next != mode || first => {
                        low_battery(if first { Mode::Ac } else { mode }, next);
                        mode = next;
                        first = false;
                        true
                    }
                    Some(Tick::Mode(_)) => false,
                    Some(Tick::Settings) | None => true,
                };
                if due {
                    wait = refresh(mode, &mut last_switch);
                }
            }
        })
        .map_err(|e| log::warn!("[power] no power actions thread: {e}"))
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_battery_switches_to_power_saver_and_gives_the_profile_back() {
        assert_eq!(saver_step(Mode::Battery, Mode::Low, "balanced", None), (Some(SAVER.into()), SaverMemo::Save("balanced".into())));
        assert_eq!(saver_step(Mode::Battery, Mode::Low, SAVER, None), (None, SaverMemo::Keep), "already saving: nothing to give back");
        assert_eq!(saver_step(Mode::Low, Mode::Ac, SAVER, Some("balanced")), (Some("balanced".into()), SaverMemo::Clear));
        assert_eq!(saver_step(Mode::Low, Mode::Ac, "performance", Some("balanced")), (None, SaverMemo::Clear), "the user's own pick stays");
        assert_eq!(saver_step(Mode::Low, Mode::Battery, SAVER, Some("balanced")), (None, SaverMemo::Keep), "back above 25 %: still on battery");
        assert_eq!(saver_step(Mode::Ac, Mode::Battery, "balanced", None), (None, SaverMemo::Keep));
        assert_eq!(saver_step(Mode::Battery, Mode::Ac, "balanced", None), (None, SaverMemo::Keep));
    }

    const MONITORS: &str = r#"[
      {"name":"eDP-1","width":2560,"height":1600,"refreshRate":165.00400,"scale":1.25,
       "availableModes":["2560x1600@165.00Hz","2560x1600@60.00Hz","1920x1200@60.00Hz"]},
      {"name":"DP-2","width":3840,"height":2160,"refreshRate":144.0,"scale":1.5,
       "availableModes":["3840x2160@144.00Hz","3840x2160@60.00Hz"]},
      {"name":"eDP-2","width":1920,"height":1080,"refreshRate":60.0,"scale":1.0,"availableModes":["1920x1080@60.00Hz"]}
    ]"#;

    #[test]
    fn only_a_fast_built_in_panel_drops_to_60_hz() {
        let m = parse_monitors(MONITORS);
        assert_eq!(to_60(&m[0], ""), Some(r#"hl.monitor({ output = "eDP-1", mode = "2560x1600@60.00", position = "auto", scale = 1.25 })"#.into()));
        assert_eq!(to_60(&m[1], ""), None, "an external monitor is left alone");
        assert_eq!(to_60(&m[2], ""), None, "a 60 Hz panel has nothing to drop");
        let lua = "hl.monitor({ output = \"eDP-1\", mode = \"2560x1600@165.00\", position = \"auto\", scale = 1.25 })\n";
        assert_eq!(to_60(&m[0], lua), None, "a mode the user pinned is never touched");
        let no60 = Monitor { modes: vec![(2560, 1600, 165.0), (1920, 1200, 60.0)], ..m[0].clone() };
        assert_eq!(to_60(&no60, ""), None, "no 60 Hz mode at the same resolution");
        assert_eq!(back(&m[0]), r#"hl.monitor({ output = "eDP-1", mode = "preferred", position = "auto", scale = 1.25 })"#);
    }

    #[test]
    fn a_switch_waits_for_the_dwell() {
        let t0 = Instant::now();
        assert_eq!(dwell_left(None, t0), None);
        assert_eq!(dwell_left(Some(t0), t0 + Duration::from_secs(10)), Some(Duration::from_secs(20)));
        assert_eq!(dwell_left(Some(t0), t0 + DWELL), None);
    }
}
