//! System access: external commands (hyprctl, wpctl/pactl, nmcli, vulkaninfo) and the OS config files.
//! Everything here blocks; the UI calls it from background tasks only.
use serde_json::{json, Map, Value};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn config_dir() -> PathBuf {
    home_dir().join(".config/os")
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn agent_path() -> PathBuf {
    config_dir().join("agent.json")
}

// ---------------------------------------------------------------------------------------------
// Commands

#[derive(Debug, Clone)]
pub enum CmdErr {
    /// The program is not installed.
    Missing(String),
    /// It ran and failed: first useful line of its output.
    Failed(String),
}

impl CmdErr {
    pub fn text(&self) -> String {
        match self {
            CmdErr::Missing(p) => crate::i18n::tf("missing_cmd", p.to_uppercase()),
            CmdErr::Failed(s) => s.clone(),
        }
    }
}

/// Runs a program, returns stdout on success. Never goes through a shell.
pub fn run(prog: &str, args: &[&str]) -> Result<String, CmdErr> {
    let out = Command::new(prog).args(args).stdin(Stdio::null()).output().map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            CmdErr::Missing(prog.to_string())
        } else {
            CmdErr::Failed(format!("{prog}: {e}"))
        }
    })?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(stdout)
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .chain(stdout.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_string();
        Err(CmdErr::Failed(if line.is_empty() { format!("{prog}: exit {}", out.status.code().unwrap_or(-1)) } else { line }))
    }
}

// ---------------------------------------------------------------------------------------------
// JSON config files (merged, never clobbered)

pub fn read_json(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(t) if t.trim().is_empty() => Ok(json!({})),
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Merges `values` into the JSON object in `path`, keeping every other key. Refuses to overwrite a
/// file that is not a JSON object (so a hand-edited file with a typo is never lost).
pub fn merge_json(path: &Path, values: Map<String, Value>) -> Result<(), String> {
    let mut obj = match read_json(path)? {
        Value::Object(o) => o,
        _ => return Err(format!("{} is not a JSON object", path.display())),
    };
    obj.extend(values);
    write_atomic(path, &(serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_default() + "\n"))
}

pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp-os-settings");
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

// ---------------------------------------------------------------------------------------------
// 01 Language

pub fn save_lang(code: &str) -> Result<(), String> {
    let mut m = Map::new();
    m.insert("lang".into(), json!(code));
    merge_json(&settings_path(), m)
}

/// Kills os-shell; os-shell-start brings it back. Ok(false) = it was not running.
pub fn restart_shell() -> Result<bool, String> {
    match Command::new("pkill").args(["-x", "os-shell"]).status() {
        Ok(s) if s.success() => Ok(true),
        Ok(s) if s.code() == Some(1) => Ok(false),
        Ok(s) => Err(format!("pkill: exit {}", s.code().unwrap_or(-1))),
        Err(e) => Err(format!("pkill: {e}")),
    }
}

// ---------------------------------------------------------------------------------------------
// 02 Display

#[derive(Clone, Debug)]
pub struct Monitor {
    pub name: String,
    pub description: String,
    pub width: u32,
    pub height: u32,
    pub refresh: f64,
    pub scale: f64,
    pub x: i64,
    pub y: i64,
    /// (width, height, refresh) from availableModes, deduplicated, largest first.
    pub modes: Vec<(u32, u32, f64)>,
}

fn parse_mode(s: &str) -> Option<(u32, u32, f64)> {
    let s = s.trim().trim_end_matches("Hz");
    let (res, rate) = s.split_once('@').unwrap_or((s, "60"));
    let (w, h) = res.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, rate.parse().ok()?))
}

pub fn monitors() -> Result<Vec<Monitor>, CmdErr> {
    let out = run("hyprctl", &["monitors", "-j"])?;
    let v: Value = serde_json::from_str(&out).map_err(|e| CmdErr::Failed(format!("hyprctl: {e}")))?;
    let mut list = Vec::new();
    for m in v.as_array().into_iter().flatten() {
        let mut modes: Vec<(u32, u32, f64)> = m["availableModes"].as_array().into_iter().flatten().filter_map(|x| x.as_str().and_then(parse_mode)).collect();
        modes.sort_by(|a, b| (b.0 * b.1).cmp(&(a.0 * a.1)).then(b.0.cmp(&a.0)).then(b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal)));
        modes.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1 && (a.2 - b.2).abs() < 0.05);
        list.push(Monitor {
            name: m["name"].as_str().unwrap_or("").to_string(),
            description: m["description"].as_str().unwrap_or("").to_string(),
            width: m["width"].as_u64().unwrap_or(0) as u32,
            height: m["height"].as_u64().unwrap_or(0) as u32,
            refresh: m["refreshRate"].as_f64().unwrap_or(0.0),
            scale: m["scale"].as_f64().unwrap_or(1.0),
            x: m["x"].as_i64().unwrap_or(0),
            y: m["y"].as_i64().unwrap_or(0),
            modes,
        });
    }
    Ok(list)
}

pub fn fmt_scale(s: f64) -> String {
    let t = format!("{s:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn fmt_rate(r: f64) -> String {
    format!("{r:.2}")
}

/// Applies a mode live (Lua `hl.monitor` via hyprctl eval on Hyprland 0.57+, `hyprctl keyword monitor`
/// as fallback) and persists it to monitors.conf and display.lua.
pub fn apply_monitor(name: &str, w: u32, h: u32, rate: f64, scale: f64) -> Result<(), String> {
    let mode = format!("{w}x{h}@{}", fmt_rate(rate));
    let scale_s = fmt_scale(scale);
    let lua = format!("hl.monitor({{ output = \"{name}\", mode = \"{mode}\", position = \"auto\", scale = {scale_s} }})");
    let applied = match run("hyprctl", &["eval", &lua]) {
        Ok(out) if out.trim() == "ok" || out.trim().is_empty() => Ok(()),
        Ok(out) => Err(out.trim().to_string()),
        Err(e) => Err(e.text()),
    };
    if let Err(eval_err) = applied {
        let kw = format!("{name},{mode},auto,{scale_s}");
        match run("hyprctl", &["keyword", "monitor", &kw]) {
            Ok(out) if out.trim() == "ok" || out.trim().is_empty() => {}
            Ok(out) => return Err(format!("{eval_err} / {}", out.trim())),
            Err(e) => return Err(format!("{eval_err} / {}", e.text())),
        }
    }
    persist_monitor(name, &mode, &scale_s, &lua)
}

fn persist_monitor(name: &str, mode: &str, scale: &str, lua: &str) -> Result<(), String> {
    // monitors.conf: one line per monitor, "name,mode,position,scale".
    let conf = config_dir().join("monitors.conf");
    let old = std::fs::read_to_string(&conf).unwrap_or_default();
    let mut lines: Vec<String> = old
        .lines()
        .filter(|l| l.split(',').next().map(str::trim) != Some(name))
        .map(str::to_string)
        .collect();
    lines.push(format!("{name},{mode},auto,{scale}"));
    write_atomic(&conf, &(lines.join("\n") + "\n"))?;

    // display.lua: the file hyprland.lua loads at start. Replace only this output's hl.monitor line.
    let lua_path = config_dir().join("display.lua");
    let old = std::fs::read_to_string(&lua_path).unwrap_or_default();
    let needle = format!("output = \"{name}\"");
    let mut lines: Vec<String> = old.lines().filter(|l| !(l.contains("hl.monitor") && l.contains(&needle))).map(str::to_string).collect();
    lines.push(lua.to_string());
    write_atomic(&lua_path, &(lines.join("\n") + "\n"))
}

// ---------------------------------------------------------------------------------------------
// 03 Sound (wpctl, pactl as fallback)

#[derive(Clone, Debug)]
pub struct Sound {
    /// 0..=100 (can exceed 100 if something else boosted it).
    pub volume: u32,
    pub muted: bool,
    pub backend: &'static str,
}

pub fn sound() -> Result<Sound, CmdErr> {
    match run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
        Ok(out) => {
            // "Volume: 0.40" or "Volume: 0.40 [MUTED]"
            let vol = out.split_whitespace().nth(1).and_then(|v| v.parse::<f64>().ok()).ok_or_else(|| CmdErr::Failed(out.trim().to_string()))?;
            Ok(Sound { volume: (vol * 100.0).round() as u32, muted: out.contains("MUTED"), backend: "wpctl" })
        }
        Err(CmdErr::Missing(_)) => {
            let out = run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]).map_err(|e| match e {
                CmdErr::Missing(_) => CmdErr::Missing("wpctl".into()),
                other => other,
            })?;
            let vol = out
                .split_whitespace()
                .find_map(|w| w.strip_suffix('%').and_then(|n| n.parse::<u32>().ok()))
                .ok_or_else(|| CmdErr::Failed(out.trim().to_string()))?;
            let mute = run("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).unwrap_or_default();
            Ok(Sound { volume: vol, muted: mute.contains("yes"), backend: "pactl" })
        }
        Err(e) => Err(e),
    }
}

pub fn set_volume(backend: &str, pct: u32) -> Result<(), CmdErr> {
    let pct = pct.min(100);
    if backend == "pactl" {
        run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{pct}%")]).map(|_| ())
    } else {
        run("wpctl", &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &format!("{:.2}", pct as f64 / 100.0)]).map(|_| ())
    }
}

pub fn set_mute(backend: &str, mute: bool) -> Result<(), CmdErr> {
    let v = if mute { "1" } else { "0" };
    if backend == "pactl" {
        run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", v]).map(|_| ())
    } else {
        run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", v]).map(|_| ())
    }
}

// ---------------------------------------------------------------------------------------------
// 04 Network (nmcli)

#[derive(Clone, Debug)]
pub struct Device {
    pub device: String,
    pub kind: String,
    pub state: String,
    pub connection: String,
}

#[derive(Clone, Debug)]
pub struct Wifi {
    pub in_use: bool,
    pub ssid: String,
    pub signal: u32,
    pub security: String,
}

#[derive(Clone, Debug)]
pub struct Net {
    pub devices: Vec<Device>,
    pub wifi: Vec<Wifi>,
    pub has_wifi_device: bool,
}

/// Splits one `nmcli -t` line: fields are ':'-separated, literal ':' and '\' are backslash-escaped.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.last_mut().unwrap().push(n);
                }
            }
            ':' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

pub fn network(rescan: bool) -> Result<Net, CmdErr> {
    let out = run("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"])?;
    let devices: Vec<Device> = out
        .lines()
        .map(split_terse)
        .filter(|f| f.len() >= 4 && f[1] != "loopback")
        .map(|f| Device { device: f[0].clone(), kind: f[1].clone(), state: f[2].clone(), connection: f[3].clone() })
        .collect();
    let has_wifi_device = devices.iter().any(|d| d.kind == "wifi");
    let mut wifi = Vec::new();
    if has_wifi_device {
        let rescan_arg = if rescan { "yes" } else { "auto" };
        let out = run("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", rescan_arg])?;
        for f in out.lines().map(split_terse) {
            if f.len() < 4 || f[1].is_empty() {
                continue;
            }
            let w = Wifi { in_use: f[0].trim() == "*", ssid: f[1].clone(), signal: f[2].parse().unwrap_or(0), security: f[3].clone() };
            // Same SSID from several access points: keep the one in use or the strongest.
            match wifi.iter_mut().find(|x: &&mut Wifi| x.ssid == w.ssid) {
                Some(x) => {
                    if w.in_use || (!x.in_use && w.signal > x.signal) {
                        *x = w;
                    }
                }
                None => wifi.push(w),
            }
        }
        wifi.sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.signal.cmp(&a.signal)));
    }
    Ok(Net { devices, wifi, has_wifi_device })
}

/// Connects to a Wi-Fi network. The password goes straight to nmcli and is never logged or stored here
/// (NetworkManager keeps it in its own connection profile).
pub fn wifi_connect(ssid: &str, password: Option<String>) -> Result<(), CmdErr> {
    let mut args: Vec<&str> = vec!["device", "wifi", "connect", ssid];
    let pw;
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        pw = p;
        args.push("password");
        args.push(&pw);
    }
    run("nmcli", &args).map(|_| ())
}

// ---------------------------------------------------------------------------------------------
// 05 Agent (~/.config/os/agent.json, shared with the shell's orb settings)

pub const DEFAULT_AGENT_CMD: &str = "opencode acp";
pub const DEFAULT_HEARTBEAT: u64 = 600;

#[derive(Clone, Debug)]
pub struct AgentCfg {
    pub cmd: String,
    pub heartbeat_secs: u64,
}

pub fn agent_cfg() -> Result<AgentCfg, String> {
    let v = read_json(&agent_path())?;
    let cmd = v["agent_cmd"]
        .as_str()
        .map(str::to_string)
        .or_else(|| std::env::var("OS_AGENT_CMD").ok())
        .unwrap_or_else(|| DEFAULT_AGENT_CMD.to_string());
    let heartbeat_secs = v["heartbeat_secs"]
        .as_u64()
        .or_else(|| v["heartbeat_secs"].as_str().and_then(|s| s.parse().ok()))
        .or_else(|| std::env::var("OS_HEARTBEAT_SECS").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(DEFAULT_HEARTBEAT);
    Ok(AgentCfg { cmd, heartbeat_secs })
}

pub fn save_agent_cmd(cmd: &str) -> Result<(), String> {
    let mut m = Map::new();
    m.insert("agent_cmd".into(), json!(cmd));
    merge_json(&agent_path(), m)
}

pub fn save_heartbeat(secs: u64) -> Result<(), String> {
    let mut m = Map::new();
    m.insert("heartbeat_secs".into(), json!(secs));
    merge_json(&agent_path(), m)
}

// ---------------------------------------------------------------------------------------------
// 06 Data

pub fn attic_dir() -> PathBuf {
    home_dir().join("attic")
}

pub fn artifacts_dir() -> PathBuf {
    home_dir().join("artifacts")
}

pub fn attic_days() -> u64 {
    read_json(&settings_path()).ok().and_then(|v| v["attic_days"].as_u64()).unwrap_or(7).clamp(1, 30)
}

pub fn save_attic_days(days: u64) -> Result<(), String> {
    let mut m = Map::new();
    m.insert("attic_days".into(), json!(days.clamp(1, 30)));
    merge_json(&settings_path(), m)
}

#[derive(Clone, Debug, Default)]
pub struct DirInfo {
    pub exists: bool,
    pub entries: usize,
    pub files: usize,
    pub bytes: u64,
}

/// Size of a tree (symlinks are not followed), top-level entry count and file count.
pub fn dir_info(path: &Path) -> DirInfo {
    let Ok(rd) = std::fs::read_dir(path) else { return DirInfo::default() };
    let mut info = DirInfo { exists: true, ..Default::default() };
    let mut stack = Vec::new();
    for e in rd.flatten() {
        info.entries += 1;
        stack.push(e.path());
    }
    while let Some(p) = stack.pop() {
        let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
        if md.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&p) {
                stack.extend(rd.flatten().map(|e| e.path()));
            }
        } else {
            info.files += 1;
            info.bytes += md.len();
        }
    }
    info
}

pub fn fmt_bytes(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else if v < 10.0 {
        format!("{v:.1} {}", U[i])
    } else {
        format!("{v:.0} {}", U[i])
    }
}

/// Opens the attic in the file manager (detached; the child is reaped by a thread).
pub fn open_attic() -> Result<(), CmdErr> {
    let dir = attic_dir();
    let _ = std::fs::create_dir_all(&dir);
    let child = Command::new("os-files").arg(&dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            CmdErr::Missing("os-files".into())
        } else {
            CmdErr::Failed(format!("os-files: {e}"))
        }
    })?;
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// 07 About

#[derive(Clone, Debug, Default)]
pub struct About {
    pub hostname: String,
    pub kernel: String,
    pub uptime_secs: u64,
    pub cpu: String,
    pub cores: usize,
    pub mem_total_kb: u64,
    pub mem_avail_kb: u64,
    pub gpu: String,
    pub software_render: bool,
}

fn read_trim(p: &str) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

pub fn about() -> About {
    let mut a = About {
        hostname: read_trim("/proc/sys/kernel/hostname"),
        kernel: read_trim("/proc/sys/kernel/osrelease"),
        uptime_secs: read_trim("/proc/uptime").split('.').next().and_then(|s| s.parse().ok()).unwrap_or(0),
        cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        ..Default::default()
    };
    let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    a.cpu = cpuinfo
        .lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    for l in std::fs::read_to_string("/proc/meminfo").unwrap_or_default().lines() {
        let kb = || l.split_whitespace().nth(1).and_then(|v| v.parse().ok()).unwrap_or(0);
        if l.starts_with("MemTotal:") {
            a.mem_total_kb = kb();
        } else if l.starts_with("MemAvailable:") {
            a.mem_avail_kb = kb();
        }
    }
    if let Ok(out) = run("vulkaninfo", &["--summary"]) {
        if let Some(name) = out.lines().find(|l| l.trim_start().starts_with("deviceName")).and_then(|l| l.split_once('=')).map(|(_, v)| v.trim().to_string()) {
            a.software_render = name.to_lowercase().contains("llvmpipe") || out.contains("PHYSICAL_DEVICE_TYPE_CPU");
            a.gpu = name;
        }
    }
    if a.gpu.is_empty() {
        if let Ok(out) = run("lspci", &[]) {
            if let Some(l) = out.lines().find(|l| {
                let l = l.to_lowercase();
                l.contains("vga") || l.contains("3d controller") || l.contains("display controller")
            }) {
                a.gpu = l.splitn(2, ": ").nth(1).unwrap_or(l).trim().to_string();
            }
        }
    }
    a
}

pub fn fmt_uptime(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3600;
    let m = (secs % 3600) / 60;
    if d > 0 {
        format!("{d}D {h:02}:{m:02}")
    } else {
        format!("{h:02}:{m:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terse_split() {
        assert_eq!(split_terse(r"*:My\:Net:80:WPA2"), vec!["*", "My:Net", "80", "WPA2"]);
        assert_eq!(split_terse(":a\\\\b::"), vec!["", "a\\b", "", ""]);
    }

    #[test]
    fn merge_keeps_other_keys() {
        let dir = std::env::temp_dir().join(format!("os-settings-test-{}", std::process::id()));
        let p = dir.join("agent.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&p, r#"{"model": "opencode/big", "thought_level": "high"}"#).unwrap();
        let mut m = Map::new();
        m.insert("heartbeat_secs".into(), json!(900));
        merge_json(&p, m).unwrap();
        let v = read_json(&p).unwrap();
        assert_eq!(v["model"], "opencode/big");
        assert_eq!(v["thought_level"], "high");
        assert_eq!(v["heartbeat_secs"], 900);
        // A broken file is refused, not overwritten.
        std::fs::write(&p, "{ not json").unwrap();
        assert!(merge_json(&p, Map::new()).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn modes() {
        assert_eq!(parse_mode("1920x1080@60.00Hz"), Some((1920, 1080, 60.0)));
        assert_eq!(fmt_scale(1.0), "1");
        assert_eq!(fmt_scale(1.25), "1.25");
        assert_eq!(fmt_scale(1.5), "1.5");
    }
}
