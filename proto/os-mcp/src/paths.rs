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

/// Files the agent must never write through os-mcp: its own config, the OS config, the user's grants and
/// settings, keys, the shell's state (inbox, reminders) and the memory store (only the memory tools write it).
pub fn is_protected(path: &Path) -> bool {
    let home = home_dir();
    let dirs = [
        home.join(".config/opencode"),
        home.join(".ssh"),
        home.join(".gnupg"),
        home.join(".local/state/os-shell"),
        home.join(".local/share/os/memory"),
        PathBuf::from("/etc/os"),
    ];
    let files = [home.join(".config/os/settings.json"), home.join(".config/os/grants.json")];
    dirs.iter().any(|d| path.starts_with(d)) || files.iter().any(|f| path == f)
}

/// A user-visible place in the home folder: under ~ and with no hidden (dot) folder on the way.
pub fn is_plain_home_path(path: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(home_dir()) else { return false };
    rest.components().all(|c| !c.as_os_str().to_string_lossy().starts_with('.'))
        && rest.components().next().is_some()
}

/// Normalizes "a/b/../c" without touching the disk (the path may not exist yet).
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}
