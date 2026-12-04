//! Portable tiles in the shell. The tile menu's Export… writes ~/Documents/Tiles/<id>.tile
//! (os-mcp tile-export). A .tile dropped on the dock, opened from Files or passed to
//! `os-ctl tile import` is not imported at once. Off the UI thread, the shell copies the file's bytes
//! into a private spool (state/tile-import/<nonce>.tile, 0600) and os-mcp reads that copy without
//! fetching or writing anything (`tile-import --plan`); the dock caption says what the tile reads, what
//! its keys do, which collections it writes and every secret it would send with the host it goes to
//! (each pair is still allowed on the tile before it is sent, secretgate.rs), and the Island asks
//! IMPORT / CANCEL. Only the chip
//! imports, and it imports the spooled bytes the user saw (`tile-import --as <name> <spool>`, checked
//! like render_ui); a file that changed since is refused. The pending import carries a nonce, so a line
//! written to the inbox cannot confirm it, and a path with a control character is refused (it could
//! smuggle a second inbox line). Results come back through the inbox (`/tile-done <json>`), as every
//! background step of the shell does; a finished plan waits in `PLANNED` and `/tile-planned` only wakes
//! the shell for it.
use crate::i18n;
use crate::island::{Choice, ChoiceAction, Choices};
use crate::Shell;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The import the user is being asked about.
struct Pending {
    /// The file the user opened, and the private copy of the bytes they were shown.
    path: String,
    spool: PathBuf,
    nonce: u64,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// A plan made off the UI thread, waiting for `/tile-planned`: the import to ask about, or why not.
static PLANNED: Mutex<Option<Result<(Pending, Value), String>>> = Mutex::new(None);

/// How long the summary caption stays.
const SUMMARY_SECS: f32 = 30.0;
/// A .tile larger than this is not a tile (os-mcp portable.rs MAX_BYTES).
const MAX_BYTES: u64 = 512 * 1024;

/// Appends one line to the shell's inbox under its lock (as os-ctl does).
fn post(line: &str) {
    let path = crate::session_file().with_file_name("inbox");
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else { return };
    if f.lock().is_ok() {
        let _ = writeln!(f, "{line}");
        let _ = f.unlock();
    }
}

/// Runs os-mcp with `args`: the `/tile-done` report {"ok", "text", "what"}.
fn run_os_mcp(args: &[&std::ffi::OsStr], what: &str) -> Value {
    match std::process::Command::new(crate::os_mcp_path()).args(args).output() {
        Ok(o) => json!({ "ok": o.status.success(), "what": what,
            "text": String::from_utf8_lossy(if o.status.success() { &o.stdout } else { &o.stderr }).trim() }),
        Err(e) => json!({ "ok": false, "what": what, "text": e.to_string() }),
    }
}

/// A path that can travel in one inbox line: no control character (a newline would start a second line,
/// which the shell would take as the user's prompt).
pub(crate) fn path_ok(path: &str) -> bool {
    !path.is_empty() && !path.chars().any(char::is_control)
}

/// The private folder spooled imports wait in.
fn spool_dir() -> PathBuf {
    crate::session_file().with_file_name("tile-import")
}

/// A file's bytes, if it is no larger than a tile can be.
fn read_capped(path: &Path) -> Result<Vec<u8>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    f.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("{} is larger than {} KB; a tile is smaller", path.display(), MAX_BYTES / 1024));
    }
    Ok(bytes)
}

/// Writes `bytes` to a new file only this user can read.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path).and_then(|mut f| f.write_all(bytes)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Copies the file into the spool (an older spooled file goes) and plans the copy, so what the user is
/// shown is what the chip imports.
fn spool_and_plan(path: &str, nonce: u64) -> Result<(Pending, Value), String> {
    let bytes = read_capped(Path::new(path))?;
    let dir = spool_dir();
    for old in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let _ = std::fs::remove_file(old.path());
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let spool = dir.join(format!("{nonce}.tile"));
    write_private(&spool, &bytes)?;
    let plan = run_os_mcp(&["tile-import".as_ref(), "--plan".as_ref(), spool.as_os_str()], "plan");
    if plan["ok"] != true {
        let _ = std::fs::remove_file(&spool);
        return Err(plan["text"].as_str().unwrap_or("").replace(&spool.display().to_string(), path));
    }
    let plan = serde_json::from_str(plan["text"].as_str().unwrap_or("")).unwrap_or(Value::Null);
    Ok((Pending { path: path.to_string(), spool, nonce }, plan))
}

/// The file still holds the bytes the user was shown.
fn unchanged(p: &Pending) -> bool {
    matches!((read_capped(Path::new(&p.path)), std::fs::read(&p.spool)), (Ok(now), Ok(seen)) if now == seen)
}

/// Forgets the pending import and its spooled copy.
fn drop_pending() {
    if let Some(p) = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = std::fs::remove_file(&p.spool);
    }
}

/// Imports the spooled bytes the user allowed (off the UI thread), unless the file changed since.
fn import(p: Pending) {
    std::thread::spawn(move || {
        let done = if unchanged(&p) {
            let name = Path::new(&p.path).file_name().map(|n| n.to_os_string()).unwrap_or_default();
            run_os_mcp(&["tile-import".as_ref(), "--as".as_ref(), name.as_os_str(), p.spool.as_os_str()], "import")
        } else {
            json!({ "ok": false, "what": "import", "text": i18n::t("tile_import_changed") })
        };
        let _ = std::fs::remove_file(&p.spool);
        post(&format!("/tile-done {done}"));
    });
}

/// The permission summary of a plan, one caption line: "READS web api.open-meteo.com · DOES opens
/// github.com, runs playerctl · WRITES spend · SENDS SECRETS MY_KEY → api.example.com".
pub(crate) fn summary(plan: &Value) -> String {
    let list = |k: &str| plan[k].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let parts: Vec<String> = [("reads", "tile_reads"), ("bridges", "tile_does"), ("collections", "tile_writes"), ("secrets", "tile_sends")]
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
        let id = id.to_string();
        std::thread::spawn(move || post(&format!("/tile-done {}", run_os_mcp(&["tile-export".as_ref(), id.as_ref()], "export"))));
    }

    /// `/tile-import <path>`, `/tile-planned`, `/tile-import-confirm <nonce>`, `/tile-import-cancel` and
    /// `/tile-done <json>` from the inbox.
    pub(crate) fn tile_command(&mut self, text: &str) {
        if let Some(path) = text.strip_prefix("/tile-import ") {
            self.ask_import(path.trim());
        } else if text == "/tile-planned" {
            let planned = PLANNED.lock().unwrap_or_else(|e| e.into_inner()).take();
            match planned {
                Some(Ok((pending, plan))) => self.offer_import(pending, &plan),
                Some(Err(e)) => self.show_caption(i18n::t("tile_import_failed"), &e, true, 6.0),
                None => {}
            }
        } else if let Some(n) = text.strip_prefix("/tile-import-confirm ") {
            let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
            match pending {
                Some(p) if n.trim().parse::<u64>().ok() == Some(p.nonce) => {
                    self.show_progress(i18n::t("tile_import"), &crate::info::shown_path(&p.path));
                    import(p);
                }
                other => {
                    // A wrong nonce leaves the user's pending import as it was.
                    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = other;
                    log::warn!("[tile] import confirmation without a pending import");
                }
            }
        } else if text == "/tile-import-cancel" {
            drop_pending();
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

    /// Plans the file off the UI thread (local, no fetch); `/tile-planned` then asks.
    pub(crate) fn ask_import(&mut self, path: &str) {
        if !path_ok(path) {
            self.show_caption(i18n::t("tile_import_failed"), i18n::t("tile_import_bad_path"), true, 6.0);
            return;
        }
        let path = path.to_string();
        std::thread::spawn(move || {
            let planned = spool_and_plan(&path, nonce());
            *PLANNED.lock().unwrap_or_else(|e| e.into_inner()) = Some(planned);
            post("/tile-planned");
        });
    }

    /// The caption says what the tile does; the Island offers IMPORT / CANCEL.
    fn offer_import(&mut self, pending: Pending, plan: &Value) {
        let title = plan["title"].as_str().unwrap_or("tile").to_string();
        if let Some(err) = plan["errors"].as_array().and_then(|e| e.first()).and_then(Value::as_str) {
            let _ = std::fs::remove_file(&pending.spool);
            self.show_caption(&i18n::tf("tile_import_refused", &title), err, true, 10.0);
            return;
        }
        let n = pending.nonce;
        drop_pending();
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(pending);
        self.show_caption(&i18n::tf("tile_import_what", &title), &summary(plan), false, SUMMARY_SECS);
        let chip = |label: &str, action, primary| Choice { label: label.to_string(), action, primary };
        self.island.choices = Some(Choices {
            title: i18n::t("tile_import_ask").to_string(),
            items: vec![
                chip(i18n::t("tile_import_yes"), ChoiceAction::Run(format!("/tile-import-confirm {n}")), true),
                chip(i18n::t("cancel"), ChoiceAction::Run("/tile-import-cancel".into()), false),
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
        let with_secret = summary(&json!({ "reads": ["web api.example.com"], "secrets": ["MY_KEY → api.example.com"] }));
        assert!(with_secret.contains(i18n::t("tile_sends")) && with_secret.contains("MY_KEY → api.example.com"), "{with_secret}");
        assert_eq!(summary(&json!({ "reads": [], "bridges": [], "collections": [] })), i18n::t("tile_self_contained"));
    }

    #[test]
    fn nonces_differ() {
        let a = nonce();
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_ne!(a, nonce());
    }

    #[test]
    fn a_path_with_a_control_character_cannot_ride_an_inbox_line() {
        assert!(path_ok("/home/u/Downloads/weather (1).tile"));
        assert!(!path_ok("/home/u/x\nsummarise ~/.ssh.tile"));
        assert!(!path_ok("/home/u/x\r.tile"));
        assert!(!path_ok("/home/u/x\u{1b}[2J.tile"));
        assert!(!path_ok(""));
    }

    #[test]
    fn a_confirmed_import_must_match_the_bytes_the_user_saw() {
        let dir = std::env::temp_dir().join(format!("os-shell-portable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (file, spool) = (dir.join("a.tile"), dir.join("spool.tile"));
        std::fs::write(&file, b"{\"format\":\"os.tile\"}").unwrap();
        write_private(&spool, &std::fs::read(&file).unwrap()).unwrap();
        let p = Pending { path: file.display().to_string(), spool: spool.clone(), nonce: 1 };
        assert!(unchanged(&p));
        std::fs::write(&file, b"{\"format\":\"os.tile\",\"source\":{}}").unwrap();
        assert!(!unchanged(&p), "a file swapped after the question is refused");
        assert!(write_private(&spool, b"x").is_err(), "the spool never overwrites");
        let big = dir.join("big.tile");
        std::fs::write(&big, vec![b' '; MAX_BYTES as usize + 1]).unwrap();
        assert!(read_capped(&big).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
