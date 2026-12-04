//! The shell's inbox (~/.local/state/os-shell/inbox): os-mcp drives the shell by appending slash commands.
//!
//! Commands os-mcp writes (the shell's inbox.rs handles them):
//!   /notify {"title"?, "text", "level": "quiet|normal|urgent"}      a notification (Island toast, bell history)
//!   /notify {"kind": "copied", "text": "<first 40 chars>"}         "COPIED · ..." for 4 s (clipboard_write)
//!   /choices {"id", "title"?, "choices": [Choice]}                 chips in the island tray
//!   /light {"preset", "intensity", "ttl_s"}                        the light field (set_light)
//!   /open <tile-id>                                                opens a tile in the focus view (show)
//!   /activity {"op", "id", "kind"?, "title"?, "progress"?, "ends_at"?}  a Live Activity in the Island (activity)
//!   /reminders-reload                                              reminders.json changed
//!   /artifacts-reload                                              the scrolls changed (scrolls.rs)
//!   /scroll <id>                                                   opens a scroll (artifact_create, artifact_show)
//! A Choice is {"key": "<i18n key>"} or {"label": "<literal text>"}, plus at most one action:
//!   "send": "<text>"  submitted to the agent as the user's message,
//!   "run": "<slash command>"  run by the shell (only /present and /desktop-revert are used),
//! and "primary": true for the one ceramic chip. A chip with no action only dismisses the offer.
//! Offers have no timeout: chips stay until the user picks one or a newer offer replaces them.
use crate::paths::shell_state_dir;
use serde_json::{json, Value};
use std::io::Write;

pub fn send(line: &str) -> Result<(), String> {
    let line = line.replace(['\n', '\r'], " ");
    let path = shell_state_dir().join("inbox");
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    // Under the inbox lock: the shell reads and empties the file under it too.
    f.lock().map_err(|e| e.to_string())?;
    f.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())
}

/// Puts choice chips in the tray (see the module comment for the Choice shape).
pub fn offer(id: &str, title: &str, choices: Vec<Value>) -> Result<(), String> {
    send(&format!("/choices {}", json!({ "id": id, "title": title, "choices": choices })))
}
