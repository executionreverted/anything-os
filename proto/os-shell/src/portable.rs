//! Portable tiles in the shell. The tile menu's Export… writes ~/Documents/Tiles/<id>.tile
//! (os-mcp tile-export). A .tile dropped on the dock, opened from Files or passed to
//! `os-ctl tile import` is not imported at once: os-mcp reads it without fetching or writing
//! anything (`tile-import --plan`), the dock caption says what the tile reads, what its keys do and
//! which collections it writes, and the Island asks IMPORT / CANCEL. Only the chip imports it
//! (`tile-import`, checked like render_ui); the pending import carries a nonce, so a line written to
//! the inbox cannot confirm it. Results come back through the inbox (`/tile-done <json>`), as every
//! background step of the shell does.
use crate::i18n;
use crate::island::{Choice, ChoiceAction, Choices};
use crate::Shell;
use serde_json::{json, Value};
use std::io::Write;
use std::sync::Mutex;

/// The import the user is being asked about: (path, nonce).
static PENDING: Mutex<Option<(String, u64)>> = Mutex::new(None);

/// How long the summary caption stays.
const SUMMARY_SECS: f32 = 30.0;

/// Appends one line to the shell's inbox under its lock (as os-ctl does).
fn post(line: &str) {
    let path = crate::session_file().with_file_name("inbox");
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else { return };
    if f.lock().is_ok() {
        let _ = writeln!(f, "{line}");
        let _ = f.unlock();
    }
}

/// Runs os-mcp with `args` off the UI thread and posts `/tile-done {"ok", "text", "what"}`.
fn run_then_post(args: Vec<String>, what: &'static str) {
    let exe = crate::os_mcp_path();
    std::thread::spawn(move || {
        let done = match std::process::Command::new(exe).args(&args).output() {
            Ok(o) => json!({ "ok": o.status.success(), "what": what,
                "text": String::from_utf8_lossy(if o.status.success() { &o.stdout } else { &o.stderr }).trim() }),
            Err(e) => json!({ "ok": false, "what": what, "text": e.to_string() }),
        };
        post(&format!("/tile-done {done}"));
    });
}

/// The permission summary of a plan, one caption line: "READS web api.open-meteo.com · DOES opens
/// github.com, runs playerctl · WRITES spend".
pub(crate) fn summary(plan: &Value) -> String {
    let list = |k: &str| plan[k].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let parts: Vec<String> = [("reads", "tile_reads"), ("bridges", "tile_does"), ("collections", "tile_writes")]
        .into_iter()
        .filter_map(|(k, label)| {
            let items = list(k);
            (!items.is_empty()).then(|| format!("{} {items}", i18n::t(label)))
        })
        .collect();
    if parts.is_empty() {
        i18n::t("tile_self_contained").to_string()
    } else {
        parts.join("  ·  ")
    }
}

/// A nonce for a pending import: not guessable from outside the shell.
fn nonce() -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    t ^ (std::process::id() as u64).rotate_left(32) ^ (&PENDING as *const _ as u64)
}

impl Shell {
    /// Writes the tile's .tile file (the tile menu's Export…); the caption names where it went.
    pub(crate) fn export_tile(&mut self, id: &str) {
        let title = self.canvas.views.get(id).map(|v| v.title.clone()).unwrap_or_default();
        self.show_progress(i18n::t("tile_export"), &title);
        run_then_post(vec!["tile-export".into(), id.to_string()], "export");
    }

    /// `/tile-import <path>`, `/tile-import-confirm <nonce>` and `/tile-done <json>` from the inbox.
    pub(crate) fn tile_command(&mut self, text: &str) {
        if let Some(path) = text.strip_prefix("/tile-import ") {
            self.ask_import(path.trim());
        } else if let Some(n) = text.strip_prefix("/tile-import-confirm ") {
            let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
            match pending {
                Some((path, nonce)) if n.trim().parse::<u64>().ok() == Some(nonce) => {
                    self.show_progress(i18n::t("tile_import"), &crate::info::shown_path(&path));
                    run_then_post(vec!["tile-import".into(), path], "import");
                }
                _ => log::warn!("[tile] import confirmation without a pending import"),
            }
        } else if let Some(json) = text.strip_prefix("/tile-done ") {
            let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
            let ok = v["ok"].as_bool() == Some(true);
            let text = v["text"].as_str().unwrap_or("");
            let line = match (v["what"].as_str(), ok) {
                (Some("export"), true) => crate::info::shown_path(text),
                // render_ui's report: its first line says where the tile went.
                (_, true) => text.lines().next().unwrap_or("").to_string(),
                (_, false) => text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_string(),
            };
            let label = match (v["what"].as_str(), ok) {
                (Some("export"), true) => i18n::t("tile_exported"),
                (_, true) => i18n::t("tile_imported"),
                (Some("export"), false) => i18n::t("tile_export_failed"),
                (_, false) => i18n::t("tile_import_failed"),
            };
            self.show_caption(label, &line, !ok, 6.0);
        }
    }

    /// Reads the file's plan (local, no fetch) and asks: the caption says what the tile does, the
    /// Island offers IMPORT / CANCEL.
    pub(crate) fn ask_import(&mut self, path: &str) {
        let out = std::process::Command::new(crate::os_mcp_path()).args(["tile-import", "--plan", path]).output();
        let plan: Value = match out {
            Ok(o) if o.status.success() => serde_json::from_slice(&o.stdout).unwrap_or(Value::Null),
            Ok(o) => {
                self.show_caption(i18n::t("tile_import_failed"), String::from_utf8_lossy(&o.stderr).trim(), true, 6.0);
                return;
            }
            Err(e) => {
                self.show_caption(i18n::t("tile_import_failed"), &e.to_string(), true, 6.0);
                return;
            }
        };
        let title = plan["title"].as_str().unwrap_or("tile").to_string();
        if let Some(err) = plan["errors"].as_array().and_then(|e| e.first()).and_then(Value::as_str) {
            self.show_caption(&i18n::tf("tile_import_refused", &title), err, true, 10.0);
            return;
        }
        let n = nonce();
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((path.to_string(), n));
        self.show_caption(&i18n::tf("tile_import_what", &title), &summary(&plan), false, SUMMARY_SECS);
        let chip = |label: &str, action, primary| Choice { label: label.to_string(), action, primary };
        self.island.choices = Some(Choices {
            title: i18n::t("tile_import_ask").to_string(),
            items: vec![
                chip(i18n::t("tile_import_yes"), ChoiceAction::Run(format!("/tile-import-confirm {n}")), true),
                chip(i18n::t("cancel"), ChoiceAction::Dismiss, false),
            ],
            transient: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_names_what_the_tile_reads_does_and_writes() {
        let plan = json!({ "reads": ["web api.open-meteo.com"], "bridges": ["opens github.com", "runs playerctl"], "collections": ["spend"] });
        let s = summary(&plan);
        assert!(s.contains("api.open-meteo.com") && s.contains("opens github.com, runs playerctl") && s.contains("spend"), "{s}");
        assert_eq!(s.matches("  ·  ").count(), 2);
        assert_eq!(summary(&json!({ "reads": [], "bridges": [], "collections": [] })), i18n::t("tile_self_contained"));
    }

    #[test]
    fn nonces_differ() {
        let a = nonce();
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_ne!(a, nonce());
    }
}
