//! The shell's Queue: a release that is ready also leaves a ticket in its DECIDE lane, with "Update now"
//! (✓ runs `os-update apply --now --notify`) and "Later" (✕). Posted the way os-mcp and os-ctl drive the
//! shell: one line appended to its inbox (~/.local/state/os-shell/inbox) under the inbox lock, which the
//! shell takes too while it reads and empties the file (os-shell inbox.rs, queue.rs `UpdateOffer`).
//!
//!   /update-offer {"version": "0.4.0", "summary": "<first changelog line>"}   the ticket (a newer one replaces it)
//!   /update-clear                                                           installed or staged: the ticket goes
use crate::util::{home, Res};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The longest summary the ticket carries (the shell cuts it again).
const SUMMARY_MAX: usize = 120;

/// The shell's inbox (os-shell main.rs `session_file`'s folder).
pub fn inbox() -> PathBuf {
    home().join(".local/state/os-shell/inbox")
}

/// One line, no control characters: the shell takes a line it does not know as the user's prompt, so
/// nothing may smuggle a second one in.
fn clean(s: &str, max: usize) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// The ticket line for a release.
pub fn offer_line(version: &str, changelog: &str) -> String {
    let summary = changelog.lines().map(|l| l.trim().trim_start_matches(['-', '*']).trim()).find(|l| !l.is_empty()).unwrap_or("");
    let v = serde_json::json!({ "version": clean(version, 64), "summary": clean(summary, SUMMARY_MAX) });
    format!("/update-offer {v}")
}

pub const CLEAR_LINE: &str = "/update-clear";

/// Appends `line` to the inbox at `path` under its lock. Only when the shell's folder exists: without
/// a shell (a tty, a fresh account) there is nobody to read it.
pub fn post_at(path: &Path, line: &str) -> Res<()> {
    if line.contains(['\n', '\r']) {
        return Err("an inbox line has no line breaks".into());
    }
    let dir = path.parent().ok_or("no inbox folder")?;
    if !dir.is_dir() {
        return Err(format!("{}: no shell here", dir.display()));
    }
    let mut f = OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.lock().map_err(|e| format!("{}: {e}", path.display()))?;
    let r = f.write_all(format!("{line}\n").as_bytes()).map_err(|e| format!("{}: {e}", path.display()));
    let _ = f.unlock();
    r
}

/// Best effort: the notification still says it when the shell is not there.
pub fn post(line: &str) {
    if let Err(e) = post_at(&inbox(), line) {
        eprintln!("os-update: no Queue ticket ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::testdir::TempDir;

    #[test]
    fn the_offer_line_is_one_line_of_json() {
        let l = offer_line("0.4.0", "\n- Weather glyphs\nsecond line\n");
        assert_eq!(l, r#"/update-offer {"summary":"Weather glyphs","version":"0.4.0"}"#);
        let v: serde_json::Value = serde_json::from_str(l.strip_prefix("/update-offer ").unwrap()).unwrap();
        assert_eq!((v["version"].as_str(), v["summary"].as_str()), (Some("0.4.0"), Some("Weather glyphs")));
        // A changelog cannot add a line of its own, and a long one is cut.
        let evil = offer_line("0.4.0\n/prompt", &format!("a\u{7}b\r/notify {}", "x".repeat(500)));
        assert!(!evil.contains(['\n', '\r', '\u{7}']));
        let v: serde_json::Value = serde_json::from_str(evil.strip_prefix("/update-offer ").unwrap()).unwrap();
        assert_eq!(v["summary"].as_str().unwrap().chars().count(), SUMMARY_MAX);
        assert_eq!(v["version"].as_str(), Some("0.4.0 /prompt"));
        assert_eq!(offer_line("1.0.0", ""), r#"/update-offer {"summary":"","version":"1.0.0"}"#);
    }

    #[test]
    fn lines_append_to_the_inbox_only_where_a_shell_lives() {
        let t = TempDir::new("queue");
        let inbox = t.path().join("os-shell/inbox");
        assert!(post_at(&inbox, CLEAR_LINE).is_err(), "no shell folder, no file");
        assert!(!inbox.exists());
        std::fs::create_dir_all(inbox.parent().unwrap()).unwrap();
        std::fs::write(&inbox, "/heartbeat\n").unwrap();
        post_at(&inbox, &offer_line("0.4.0", "Fixes")).unwrap();
        post_at(&inbox, CLEAR_LINE).unwrap();
        assert_eq!(std::fs::read_to_string(&inbox).unwrap(), "/heartbeat\n/update-offer {\"summary\":\"Fixes\",\"version\":\"0.4.0\"}\n/update-clear\n");
        assert!(post_at(&inbox, "a\nb").is_err());
    }
}
