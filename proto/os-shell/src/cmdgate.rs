//! Tile `command` sources run only with the user's yes. A plain read-only argv (os_genui::action::
//! read_command: df, free, uptime …) runs as it is; any other command string waits on its tile with an
//! ALLOW key until the user presses it, and from then on that exact string runs (a changed character
//! is a new command). The approvals are kept in ~/.local/state/os-shell/approved-commands.json, which
//! the agent's file tools and os-mcp may not write (opencode.json, os-protect). Bash could still write
//! it, so every source command also runs with no_new_privs and without the API keys (datasrc.rs): an
//! approval it forged gains it nothing its own shell does not have.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The error a source reports while its command waits for the user's yes (tile.rs shows ALLOW).
pub const NEEDS_APPROVAL: &str = "needs-approval";
/// Longest command kept (a longer one is never approved).
const MAX_LEN: usize = 2000;
const MAX_KEPT: usize = 200;

fn store() -> PathBuf {
    crate::session_file().with_file_name("approved-commands.json")
}

fn read(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["commands"].as_array().cloned())
        .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// The list with `cmd` added (exact text, newest last, at most MAX_KEPT).
fn with(mut list: Vec<String>, cmd: &str) -> Vec<String> {
    list.retain(|c| c != cmd);
    list.push(cmd.to_string());
    let extra = list.len().saturating_sub(MAX_KEPT);
    list.drain(..extra);
    list
}

pub fn is_approved(cmd: &str) -> bool {
    approved_in(&store(), cmd)
}

fn approved_in(path: &Path, cmd: &str) -> bool {
    !cmd.trim().is_empty() && read(path).iter().any(|c| c == cmd)
}

/// Remembers the user's yes for this exact command.
pub fn approve(cmd: &str) -> Result<(), String> {
    approve_in(&store(), cmd)
}

fn approve_in(path: &Path, cmd: &str) -> Result<(), String> {
    if cmd.trim().is_empty() || cmd.len() > MAX_LEN {
        return Err("not a command".into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&json!({ "commands": with(read(path), cmd) })).unwrap_or_default();
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| e.to_string())
}

/// How a `command` source may run now.
#[derive(Debug, PartialEq)]
pub enum Gate {
    /// A plain read-only argv: run it without a shell.
    Read(Vec<String>),
    /// The user allowed this exact string: `sh -c` it.
    Approved,
    /// Not yet allowed.
    Ask,
}

pub fn gate(cmd: &str) -> Gate {
    gate_in(&store(), cmd)
}

fn gate_in(path: &Path, cmd: &str) -> Gate {
    if let Some(argv) = os_genui::action::read_command(cmd) {
        Gate::Read(argv)
    } else if approved_in(path, cmd) {
        Gate::Approved
    } else {
        Gate::Ask
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_approved_command_runs() {
        let dir = std::env::temp_dir().join(format!("os-cmdgate-{}", std::process::id()));
        let path = dir.join("approved-commands.json");
        assert_eq!(gate_in(&path, "df -h /"), Gate::Read(vec!["df".into(), "-h".into(), "/".into()]));
        assert_eq!(gate_in(&path, "os-health --json"), Gate::Ask);
        approve_in(&path, "os-health --json").unwrap();
        assert_eq!(gate_in(&path, "os-health --json"), Gate::Approved);
        assert_eq!(gate_in(&path, "os-health --json; id"), Gate::Ask);
        assert_eq!(gate_in(&path, "os-health  --json"), Gate::Ask);
        approve_in(&path, "os-health --json").unwrap();
        assert_eq!(read(&path), vec!["os-health --json".to_string()]);
        assert!(approve_in(&path, "  ").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_list_keeps_the_newest() {
        let list: Vec<String> = (0..MAX_KEPT).map(|i| i.to_string()).collect();
        let out = with(list, "new");
        assert_eq!(out.len(), MAX_KEPT);
        assert_eq!(out.first().map(String::as_str), Some("1"));
        assert_eq!(out.last().map(String::as_str), Some("new"));
    }
}
