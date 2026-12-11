//! System access shared by every section (command runner, detached programs, JSON config files) plus
//! the small sections: language, display (hyprctl), data and about. The other sections have their own
//! modules. Everything here blocks; the UI calls it from background tasks only.
use serde_json::{json, Map, Value};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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

impl From<os_hw::cmd::CmdErr> for CmdErr {
    fn from(e: os_hw::cmd::CmdErr) -> Self {
        match e {
            os_hw::cmd::CmdErr::Missing(p) => CmdErr::Missing(p),
            os_hw::cmd::CmdErr::Failed(s) => CmdErr::Failed(s),
        }
    }
}

impl CmdErr {
    pub fn text(&self) -> String {
        match self {
            CmdErr::Missing(p) => crate::i18n::tf("missing_cmd", p.to_string()),
            CmdErr::Failed(s) => s.clone(),
        }
    }
}

fn spawn_err(prog: &str, e: std::io::Error) -> CmdErr {
    if e.kind() == ErrorKind::NotFound {
        CmdErr::Missing(prog.to_string())
    } else {
        CmdErr::Failed(format!("{prog}: {e}"))
    }
}

fn finish(prog: &str, ok: bool, code: Option<i32>, stdout: Vec<u8>, stderr: Vec<u8>) -> Result<String, CmdErr> {
    let stdout = String::from_utf8_lossy(&stdout).into_owned();
    if ok {
        return Ok(stdout);
    }
    let err = String::from_utf8_lossy(&stderr);
    let line = err.lines().chain(stdout.lines()).map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    Err(CmdErr::Failed(if line.is_empty() { format!("{prog}: exit {}", code.unwrap_or(-1)) } else { line }))
}

/// Runs a program, returns stdout on success. Never goes through a shell.
pub fn run(prog: &str, args: &[&str]) -> Result<String, CmdErr> {
    let out = Command::new(prog).args(args).stdin(Stdio::null()).output().map_err(|e| spawn_err(prog, e))?;
    finish(prog, out.status.success(), out.status.code(), out.stdout, out.stderr)
}

/// Like `run`, but the program is killed after `secs` (tools that wait forever for a missing daemon,
/// e.g. bluetoothctl without bluetoothd).
pub fn run_for(prog: &str, args: &[&str], secs: u64) -> Result<String, CmdErr> {
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| spawn_err(prog, e))?;
    let drain = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = drain(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = Instant::now() + Duration::from_secs(secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => return Err(CmdErr::Failed(format!("{prog}: {e}"))),
        }
    };
    let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    match status {
        Some(s) => finish(prog, s.success(), s.code(), stdout, stderr),
        None => Err(CmdErr::Failed(crate::i18n::tf("timed_out", prog.to_string()))),
    }
}

/// Finds an executable on PATH (plus ~/.npm-global/bin, where the session installs the agent CLIs).
pub fn which(prog: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.push(home_dir().join(".npm-global/bin"));
    dirs.into_iter()
        .map(|d| d.join(prog))
        .find(|p| std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false))
}

/// Is a process with exactly this name running?
pub fn running(name: &str) -> bool {
    Command::new("pgrep").args(["-x", name]).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

pub use os_hw::wifi::split_terse;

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

/// Removes one key from the JSON object in `path` (same refusal rule as `merge_json`).
pub fn remove_json_key(path: &Path, key: &str) -> Result<(), String> {
    let mut obj = match read_json(path)? {
        Value::Object(o) => o,
        _ => return Err(format!("{} is not a JSON object", path.display())),
    };
    if obj.remove(key).is_none() {
        return Ok(());
    }
    write_atomic(path, &(serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_default() + "\n"))
}

pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    write_file(path, text, None)
}

/// Atomic write of a file only its owner can read (mode 600 from the first byte on).
pub fn write_private(path: &Path, text: &str) -> Result<(), String> {
    write_file(path, text, Some(0o600))
}

fn write_file(path: &Path, text: &str, mode: Option<u32>) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp-os-settings");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    if let Some(m) = mode {
        opts.mode(m);
    }
    let res = opts.open(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        if let Some(m) = mode {
            // The umask can only remove bits; set the exact mode anyway.
            f.set_permissions(std::fs::Permissions::from_mode(m))?;
        }
        f.sync_all()
    });
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", tmp.display()));
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

// ---------------------------------------------------------------------------------------------
// Language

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
// Display

// The monitors and their modes, the Lua that applies one and display.lua: os-hw (shared with the shell's
// first-run setup and its 60 Hz on battery).
pub use os_hw::display::{fmt_scale, hypr_eval, Monitor};

pub fn monitors() -> Result<Vec<Monitor>, CmdErr> {
    os_hw::display::monitors().map_err(CmdErr::from)
}

// ---------------------------------------------------------------------------------------------
// Data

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

/// Opens a folder in os-files (created first, so a fresh account opens an empty folder).
pub fn open_folder(dir: &Path) -> Result<(), CmdErr> {
    let _ = std::fs::create_dir_all(dir);
    spawn("os-files", &[&dir.to_string_lossy()])
}

// ---------------------------------------------------------------------------------------------
// Detached programs

/// Starts a program without waiting for it; a thread reaps it so no zombie is left behind.
pub fn spawn(prog: &str, args: &[&str]) -> Result<(), CmdErr> {
    let mut child = Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| spawn_err(prog, e))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The class of the terminals Settings opens: Hyprland floats it centred and focused in front of Settings
/// (hyprland.lua, os-float-popup), never tiled behind the floating Settings window.
pub const TERMINAL_CLASS: &str = "os-popup";

/// os-term's arguments for `script` in sh, with the closing hint as `$1`.
fn terminal_args<'a>(title: &'a str, full: &'a str, hint: &'a str) -> [&'a str; 10] {
    ["--class", TERMINAL_CLASS, "--title", title, "-e", "sh", "-c", full, "sh", hint]
}

/// Opens os-term running `script` in sh, in front of Settings. The window stays open until Enter, so the
/// user can read the outcome (system updates).
pub fn terminal(title: &str, script: &str) -> Result<(), CmdErr> {
    let full = format!("{script}; printf '\\n%s' \"$1\"; read -r _");
    spawn("os-term", &terminal_args(title, &full, crate::i18n::t("press_enter")))
}

/// Hands a prompt to the OS agent through the shell's inbox (`os-ctl say`).
pub fn ask_agent(text: &str) -> Result<(), CmdErr> {
    run("os-ctl", &["say", text]).map(|_| ())
}

// ---------------------------------------------------------------------------------------------
// About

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
        format!("{d} d {h:02}:{m:02}")
    } else {
        format!("{h:02}:{m:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// The text of the `hl.window_rule` named `name` in the Lua config (up to its closing brace).
    fn lua_rule<'a>(lua: &'a str, name: &str) -> &'a str {
        let at = lua.find(&format!("name = \"{name}\"")).unwrap_or_else(|| panic!("no rule {name}"));
        let rest = &lua[at..];
        &rest[..rest.find("})").expect("the rule closes")]
    }

    #[test]
    fn what_settings_opens_comes_up_in_front_of_it() {
        let lua = include_str!("../../../image/rootfs/etc/os/hypr/hyprland.lua");
        // Settings floats, so a window that tiles would open behind it.
        let settings = lua_rule(lua, "os-float-settings");
        assert!(settings.contains("^(os-settings)$") && settings.contains("float = true"));
        // Its terminals (system updates) carry the popup class, which floats centred and keeps the focus a
        // new window takes; a newer floating window stacks above the older ones.
        assert_eq!(&terminal_args("Updates", "true", "Press Enter")[..2], &["--class", TERMINAL_CLASS]);
        let popup = lua_rule(lua, "os-float-popup");
        assert!(popup.contains(&format!("^({TERMINAL_CLASS})$")) && popup.contains("float = true") && popup.contains("center = true"));
        assert!(!popup.contains("no_initial_focus"));
        // Anything else it opens (Files for a folder, an editor) floats over it on open instead of tiling.
        assert!(lua.contains(r#"["os-settings"] = true"#));
        let hook = lua.split("local function os_over_panel").nth(1).expect("the over-panel hook");
        let hook = &hook[..hook.find("\nend\n").expect("the hook ends")];
        assert!(hook.contains(r#"hl.dsp.window.float({ action = "set", window = sel })"#) && hook.contains("hl.dsp.window.center({ window = sel })"));
        assert!(hook.contains("w.floating") && hook.contains("o.workspace.id == ws"));
        let open = lua.split(r#"pcall(hl.on, "window.open", function(w)"#).nth(1).expect("the window.open hook");
        let open = &open[..open.find("end)").expect("the hook ends")];
        assert!(open.contains("pcall(os_over_panel, w)") && open.contains("pcall(os_fit_float, w)"));
        assert!(open.find("os_over_panel").unwrap() < open.find("os_fit_float").unwrap());
    }
}
