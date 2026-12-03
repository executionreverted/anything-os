//! Notifications: the shell is the notification daemon (os-shell notices.rs). Do not disturb and the
//! history live in its notifications.json; changes go through the shell's inbox (`/notify-dnd on|off`,
//! `/notify-clear`), which it reads 20 times a second.
use crate::sys::{home_dir, running};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Notify {
    pub dnd: bool,
    /// Notifications kept in the history.
    pub history: usize,
}

fn state_path() -> PathBuf {
    home_dir().join(".local/state/os-shell/notifications.json")
}

/// The shell's notifications.json: `{"dnd": bool, "history": [note]}` (missing: nothing yet).
pub fn parse(text: &str) -> Notify {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    Notify { dnd: v["dnd"].as_bool().unwrap_or(false), history: v["history"].as_array().map_or(0, Vec::len) }
}

fn read() -> Notify {
    parse(&std::fs::read_to_string(state_path()).unwrap_or_default())
}

pub fn load() -> Result<Notify, String> {
    if !running("os-shell") {
        return Err(crate::i18n::t("notif_shell_missing").to_string());
    }
    Ok(read())
}

pub fn set_dnd(on: bool) -> Result<(), String> {
    crate::agent::inbox(if on { "/notify-dnd on" } else { "/notify-dnd off" })?;
    settle(|n| n.dnd == on);
    Ok(())
}

/// Empties the history (the shell tells every sender still listening that its notification closed).
pub fn clear() -> Result<(), String> {
    crate::agent::inbox("/notify-clear")?;
    settle(|n| n.history == 0);
    Ok(())
}

/// Waits (1 s at most) until the shell has written the change, so the reload shows it.
fn settle(done: impl Fn(&Notify) -> bool) {
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until && !done(&read()) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_file() {
        assert_eq!(parse(r#"{"dnd": true, "history": [{"id": 1}, {"id": 2}]}"#), Notify { dnd: true, history: 2 });
        assert_eq!(parse(""), Notify { dnd: false, history: 0 });
    }
}
