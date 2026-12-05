//! Where things live, the user's settings, and small path rules shared by every tool.
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn artifacts_dir() -> PathBuf {
    std::env::var_os("OS_ARTIFACTS").map(PathBuf::from).unwrap_or_else(|| home_dir().join("artifacts"))
}

pub fn attic_dir() -> PathBuf {
    home_dir().join("attic")
}

/// The shell's state folder: inbox, reminders, light state. Same rule as os-shell's session_file().
pub fn shell_state_dir() -> PathBuf {
    let dir = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(home_dir).join("os-shell")
    } else {
        home_dir().join(".local/state/os-shell")
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn approved_commands_path() -> PathBuf {
    shell_state_dir().join("approved-commands.json")
}

/// The tile commands allowed to run (by the user on a tile, or made by a kit).
pub fn approved_commands() -> Vec<String> {
    std::fs::read_to_string(approved_commands_path())
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["commands"].as_array().cloned())
        .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Marks a tile source command the OS's own kits and recipes made (vetted templates, checked params)
/// as allowed, in the list the shell keeps for commands the user allowed (os-shell cmdgate.rs): such a
/// tile runs at once, while a command the agent wrote waits for the user's ALLOW. Tests never write it.
/// Tests that change HOME or OS_ARTIFACTS hold this, so they never run at the same time.
#[cfg(test)]
pub(crate) static TEST_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn trust_kit_command(cmd: &str) {
    if cfg!(test) || cmd.trim().is_empty() {
        return;
    }
    let path = approved_commands_path();
    let mut list = approved_commands();
    if list.iter().any(|c| c == cmd) {
        return;
    }
    list.push(cmd.to_string());
    let extra = list.len().saturating_sub(200);
    list.drain(..extra);
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let text = serde_json::to_string_pretty(&serde_json::json!({ "commands": list })).unwrap_or_default();
    if std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Per-boot scratch files (screen captures). Falls back to the shell state folder.
pub fn runtime_dir() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("os")).unwrap_or_else(shell_state_dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn settings_path() -> PathBuf {
    home_dir().join(".config/os/settings.json")
}

pub fn settings() -> Value {
    std::fs::read_to_string(settings_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// The UI language ("en" or "tr"): OS_LANG, else settings.json "lang", else English.
pub fn ui_lang() -> String {
    std::env::var("OS_LANG")
        .ok()
        .or_else(|| settings()["lang"].as_str().map(str::to_string))
        .filter(|l| l == "tr")
        .unwrap_or_else(|| "en".into())
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => home_dir().join(rest),
        None if p == "~" => home_dir(),
        None => PathBuf::from(p),
    }
}

/// Files the agent must never write through os-mcp (os-protect holds the list; os-rules uses it too).
pub fn is_protected(path: &Path) -> bool {
    os_protect::is_protected(path, &home_dir())
}

/// A user-visible place in the home folder: under ~ and with no hidden (dot) folder on the way.
pub fn is_plain_home_path(path: &Path) -> bool {
    os_protect::is_plain_home_path(path, &home_dir())
}

pub use os_protect::normalize;
