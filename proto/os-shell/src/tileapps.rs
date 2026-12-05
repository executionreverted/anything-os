//! Tile apps (os-genui ops.rs): a key's operations change the tile's state here, then the shell carries
//! out what reaches outside the tile: the clipboard, notifications and runs (checked argv), apps by
//! desktop id, a question to the agent, and appending a line to a file under ~. A tile writes a file
//! only after the user allowed that tile and file once (Island chips; remembered in tile-writes.json
//! beside the session file), and every write is an activity ledger entry whose undo cuts the line off
//! again. Running countdowns that reach zero are stopped here, once a second, and their `on_done` runs.
//! Collection writes (a Form saving to "@name", insert/update/delete) are made on a thread before the
//! state is saved: all are checked against their schemas first, and a refused one changes nothing and
//! says why.
//! Tiles bound to the collection read it again at once; a delete is a ledger entry the user can undo.
//! A download key (`download`, `cancel_download`) hands the link to os-mcp (media.rs), which checks it
//! again and runs yt-dlp as a background job; `scroll` opens a document the way the artifacts panel does.
use crate::wake::Sender;
use crate::Shell;
use gpui::{Context, Window};
use os_genui::ops::{self, Effect, Op};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// Text a paste keeps at most.
const PASTE_MAX: usize = 4000;
const PASTE_TIMEOUT: Duration = Duration::from_secs(2);

/// A write waiting for the user to allow it.
struct Pending {
    artifact: String,
    key: String,
    file: String,
    line: String,
}

/// A clipboard read that finished: (artifact, state path, text or why not).
type Pasted = (String, Vec<String>, Result<String, String>);

/// os-mcp answered a download key: (artifact, what it said or why not).
type MediaDone = (String, Result<String, String>);
/// How long `os-mcp media-start` and `media-cancel` may take (they start or stop a job and return).
const MEDIA_TIMEOUT: Duration = Duration::from_secs(10);

/// `os-mcp media-start <kind> <url>` or `media-cancel <id>`: its one line, or why not.
fn media_cli(args: &[&str]) -> Result<String, String> {
    let mut c = Command::new(crate::os_mcp_path());
    c.args(args);
    let out = crate::actions::run_with_timeout(c, MEDIA_TIMEOUT)?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// A key whose collection writes ran on a thread: what to finish on the UI thread.
struct Wrote {
    artifact: String,
    key: String,
    /// The tile's state after the key, saved once the writes succeeded.
    state: Value,
    effects: Vec<Effect>,
    /// Each write made: the collection, and the record a delete removed with its journal change.
    written: Vec<(String, Option<(os_collections::Record, Option<u64>)>)>,
    result: Result<(), String>,
}

pub(crate) struct TileApps {
    /// "artifact\tfile" pairs the user allowed to write.
    allowed: BTreeSet<String>,
    pending: HashMap<u64, Pending>,
    next: u64,
    tx: Sender<Pasted>,
    rx: Receiver<Pasted>,
    /// Tiles whose Input fields must show their state again (a form saved, cleared or loaded).
    pub(crate) resync: HashSet<String>,
    /// The second the countdowns were last checked.
    checked: i64,
    /// A countdown was running then: they are looked at every second.
    pub counting: bool,
    wrote_tx: Sender<Wrote>,
    wrote_rx: Receiver<Wrote>,
    /// Tiles whose collection writes are running (their keys wait).
    writing: HashSet<String>,
    media_tx: Sender<MediaDone>,
    media_rx: Receiver<MediaDone>,
}

fn allowed_file() -> PathBuf {
    crate::session_file().with_file_name("tile-writes.json")
}

impl TileApps {
    pub fn new() -> Self {
        let allowed = std::fs::read_to_string(allowed_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let (tx, rx) = crate::wake::channel();
        let (wrote_tx, wrote_rx) = crate::wake::channel();
        let (media_tx, media_rx) = crate::wake::channel();
        Self { allowed, pending: HashMap::new(), next: 0, tx, rx, resync: HashSet::new(), checked: 0, counting: false, wrote_tx, wrote_rx, writing: HashSet::new(), media_tx, media_rx }
    }

    /// The countdowns are looked at on the next tick (a tile's state changed), not at the next second.
    pub fn recheck(&mut self) {
        self.checked = 0;
    }

    fn allow(&mut self, artifact: &str, file: &str) {
        self.allowed.insert(format!("{artifact}\t{file}"));
        let text = serde_json::to_string(&self.allowed).unwrap_or_default();
        if let Err(e) = std::fs::write(allowed_file(), text) {
            log::warn!("[tileapps] {}: {e}", allowed_file().display());
        }
    }
}

/// Appends `line` to `file` (a ~/ path; made if missing, with its folder). Returns the path and its
/// length before and after.
fn append_line(file: &str, line: &str) -> Result<(PathBuf, u64, u64), String> {
    let path = crate::home_dir().join(ops::writable_file(file)?);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let before = std::fs::metadata(&path).map_or(0, |m| m.len());
    if before > ops::FILE_MAX {
        return Err("the file is too large to add to".into());
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| e.to_string())?;
    // A file that does not end in a newline gets one first, so the line stands on its own.
    let lead = before > 0 && std::fs::read(&path).ok().and_then(|b| b.last().copied()) != Some(b'\n');
    let text = format!("{}{}\n", if lead { "\n" } else { "" }, line.replace(['\n', '\r'], " "));
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    Ok((path, before, before + text.len() as u64))
}

/// Cuts a file back to `from` bytes if nothing was added after the write that made it `to` long.
pub(crate) fn truncate_back(path: &str, from: u64, to: u64) -> Result<(), String> {
    let f = std::fs::OpenOptions::new().write(true).open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    if len != to {
        return Err("the file changed since".into());
    }
    f.set_len(from).map_err(|e| e.to_string())
}

/// Puts text on the clipboard (wl-copy, argv only, reaped off the UI thread).
pub(crate) fn copy(text: &str) {
    let mut c = Command::new("wl-copy");
    crate::childenv::for_app(&mut c).args(["--", text]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    match c.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => log::warn!("[tileapps] wl-copy: {e}"),
    }
}

/// The clipboard's text (wl-paste), cut to PASTE_MAX characters.
fn paste() -> Result<String, String> {
    let mut c = Command::new("wl-paste");
    crate::childenv::for_app(&mut c).args(["-n", "-t", "text"]);
    let out = crate::actions::run_with_timeout(c, PASTE_TIMEOUT)?;
    Ok(String::from_utf8_lossy(&out).chars().take(PASTE_MAX).collect())
}

/// Makes a key's collection writes (off the UI thread): every one is checked first, so a refused one
/// leaves all as they were. `written` gets each write made.
fn write_collections(store: &os_collections::Store, writes: &[Effect], written: &mut Vec<(String, Option<(os_collections::Record, Option<u64>)>)>) -> Result<(), String> {
    for w in writes {
        if let Effect::Collection { name, id, fields: Some(f) } = w {
            // An id that is not there yet is a new record with that id.
            let id = id.as_deref().filter(|id| store.get(name, id).is_ok());
            store.check(name, id, f)?;
        }
    }
    for w in writes {
        let Effect::Collection { name, id, fields } = w else { continue };
        let gone = match fields {
            Some(f) => {
                store.upsert(name, id.as_deref(), f)?;
                None
            }
            // A delete keeps its journal change, so its undo never reverts a later one.
            None => {
                let gone = store.delete(name, id.as_deref().unwrap_or_default())?;
                let seq = store.journal().latest(name, Some(&gone.id), 0).map(|c| c.seq);
                Some((gone, seq))
            }
        };
        written.push((name.clone(), gone));
    }
    Ok(())
}

/// A state value as the text an Input shows.
fn field_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

impl Shell {
    /// Applies a key's operations to the tile's state (all or nothing), saves it and carries out the
    /// effects. A failure marks the key red (run_state) and changes nothing. Collection writes (a lock
    /// file may make them wait) happen on a thread; the state is saved when they are done
    /// (`tick_tileapps`), and the tile's keys wait meanwhile.
    pub(crate) fn apply_ops(&mut self, artifact: &str, key: &str, ops: &[Op]) {
        if self.tileapps.writing.contains(artifact) {
            log::info!("[tileapps] {artifact} {key}: still saving, the key waits");
            return;
        }
        let data = self.source_data(artifact).cloned().unwrap_or(Value::Null);
        let Some(mut state) = self.canvas.views.get(artifact).map(|v| v.state.clone()) else { return };
        match ops::apply(&mut state, ops, &data, os_genui::apps::clock_now()) {
            Ok(effects) => {
                let (writes, effects): (Vec<Effect>, Vec<Effect>) = effects.into_iter().partition(|e| matches!(e, Effect::Collection { .. }));
                let mut wrote = Wrote { artifact: artifact.to_string(), key: key.to_string(), state, effects, written: Vec::new(), result: Ok(()) };
                if writes.is_empty() {
                    self.ops_done(wrote);
                    return;
                }
                self.tileapps.writing.insert(artifact.to_string());
                let tx = self.tileapps.wrote_tx.clone();
                std::thread::spawn(move || {
                    wrote.result = write_collections(&os_collections::Store::open(), &writes, &mut wrote.written);
                    let _ = tx.send(wrote);
                });
            }
            Err(why) => {
                log::warn!("[tileapps] {artifact} {key}: {why}");
                self.actions.fail(&artifact, key.to_string(), why);
            }
        }
    }

    /// A key's collection writes are done: tiles bound to a written collection read it again, deletes go
    /// to the ledger (undo), then the state is saved and the other effects run (unless a write failed).
    fn ops_done(&mut self, w: Wrote) {
        let Wrote { artifact, key, state, effects, written, result } = w;
        self.tileapps.writing.remove(&artifact);
        for (name, gone) in written {
            if let Some((gone, seq)) = gone {
                self.ledger_record_deleted(&artifact, &name, &gone, seq);
            }
            self.sources.refresh_collection(&name);
        }
        if let Err(why) = result {
            log::warn!("[tileapps] {artifact} {key}: {why}");
            self.show_caption(crate::i18n::t("m_not_saved"), &why, false, 4.0);
            self.actions.fail(&artifact, key, why);
            return;
        }
        let Some(view) = self.canvas.views.get_mut(&artifact) else { return };
        view.state = state;
        view.changed_at = std::time::Instant::now();
        self.canvas.save_state(&artifact);
        self.tileapps.resync.insert(artifact.clone());
        // A daily note tile's added line goes to its file now (vault.rs).
        self.vault_tick();
        for effect in effects {
            self.carry_out(&artifact, &key, effect);
        }
    }

    fn carry_out(&mut self, artifact: &str, key: &str, effect: Effect) {
        match effect {
            Effect::Copy(text) => {
                copy(&text);
                self.show_caption(crate::i18n::t("m_copied"), "", false, 1.2);
            }
            Effect::Paste(path) => {
                let (tx, artifact) = (self.tileapps.tx.clone(), artifact.to_string());
                std::thread::spawn(move || {
                    let _ = tx.send((artifact, path, paste()));
                });
            }
            Effect::Launch(id) => match self.island.launcher.app_by_id(&id) {
                Some(e) => {
                    self.expect_window();
                    crate::apps::spawn(&if e.terminal { format!("os-term -e {}", crate::launcher::quote(&e.exec)) } else { e.exec.clone() });
                }
                None => self.actions.fail(&artifact, key.to_string(), format!("no app {id}")),
            },
            Effect::Write { file, line } => {
                if self.tileapps.allowed.contains(&format!("{artifact}\t{file}")) {
                    self.write_line(artifact, key, &file, &line);
                } else {
                    self.ask_to_write(Pending { artifact: artifact.to_string(), key: key.to_string(), file, line });
                }
            }
            Effect::Run(run) => {
                // `open` hands an address to its app, which may open a window.
                if run.argv.first().is_some_and(|p| p == "xdg-open") {
                    self.expect_window();
                }
                self.actions.start(artifact.to_string(), key.to_string(), run)
            }
            Effect::Ask(text) => self.tile_prompt(artifact, text, None),
            Effect::Key(k) => {
                if !self.play_logic_key(artifact, &k) {
                    self.actions.fail(&artifact, key.to_string(), format!("key {k}: the tile has no logic"));
                }
            }
            Effect::Download { url, kind } => {
                let (tx, artifact) = (self.tileapps.media_tx.clone(), artifact.to_string());
                std::thread::spawn(move || {
                    // "clipboard": the link the user copied (os-mcp checks whatever it is).
                    let url = match url {
                        Some(u) => Ok(u),
                        None => paste().map(|t| t.trim().to_string()),
                    };
                    let _ = tx.send((artifact, url.and_then(|u| media_cli(&["media-start", &kind, &u]))));
                });
            }
            Effect::CancelDownload(id) => {
                let (tx, artifact) = (self.tileapps.media_tx.clone(), artifact.to_string());
                std::thread::spawn(move || {
                    let _ = tx.send((artifact, media_cli(&["media-cancel", &id])));
                });
            }
            Effect::Scroll(id) => self.show_scroll(&id),
            // Written before the state was saved (write_collections).
            Effect::Collection { .. } => {}
            Effect::Note(path) => {
                self.expect_window();
                crate::vault::open(&path);
            }
        }
    }

    fn write_line(&mut self, artifact: &str, key: &str, file: &str, line: &str) {
        match append_line(file, line) {
            Ok((path, from, to)) => {
                log::info!("[tileapps] {artifact} added a line to {file}");
                self.ledger_tile_write(artifact, file, &path, from, to);
                // Tiles that show the file read it again.
                let readers: Vec<String> = self
                    .canvas
                    .views
                    .iter()
                    .filter(|(_, v)| v.source.as_ref().and_then(|s| s["file"].as_str()) == Some(file))
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in readers {
                    self.sources.refresh_now(&id);
                }
            }
            Err(why) => {
                log::warn!("[tileapps] {artifact} {file}: {why}");
                self.actions.fail(&artifact, key.to_string(), why);
            }
        }
    }

    /// The first write of a tile to a file: the Island asks (Allow / Cancel).
    fn ask_to_write(&mut self, p: Pending) {
        let id = self.tileapps.next;
        self.tileapps.next += 1;
        // The Island shows a short title: the file's name (the ledger keeps the whole path).
        let question = crate::i18n::tf("tile_write_ask", p.file.rsplit('/').next().unwrap_or(&p.file));
        self.tileapps.pending.clear();
        self.tileapps.pending.insert(id, p);
        let chip = |label: &str, action, primary| crate::island::Choice { label: label.to_string(), action, primary };
        self.island.choices = Some(crate::island::Choices {
            title: question,
            items: vec![
                chip(crate::i18n::t("tile_write_allow"), crate::island::ChoiceAction::AllowWrite(id), true),
                chip(crate::i18n::t("cancel"), crate::island::ChoiceAction::Dismiss, false),
            ],
            transient: false,
        });
    }

    /// The user allowed a pending write: it happens now, and that tile may write that file from now on.
    pub(crate) fn allow_write(&mut self, id: u64) {
        let Some(p) = self.tileapps.pending.remove(&id) else { return };
        self.tileapps.allow(&p.artifact, &p.file);
        self.write_line(&p.artifact, &p.key, &p.file, &p.line);
    }

    /// Collects finished clipboard reads and stops countdowns that ran out. True when a tile changed.
    pub(crate) fn tick_tileapps(&mut self) -> bool {
        let mut changed = false;
        while let Ok(wrote) = self.tileapps.wrote_rx.try_recv() {
            self.ops_done(wrote);
            changed = true;
        }
        while let Ok((artifact, said)) = self.tileapps.media_rx.try_recv() {
            // The tile reads its jobs again at once (a new row, or one that stopped).
            self.sources.refresh_now(&artifact);
            if let Err(why) = said {
                log::warn!("[tileapps] {artifact}: download: {why}");
                self.show_caption(crate::i18n::t("m_not_downloaded"), why.lines().next().unwrap_or(""), true, 4.0);
            }
            changed = true;
        }
        while let Ok((artifact, path, text)) = self.tileapps.rx.try_recv() {
            let Some(view) = self.canvas.views.get_mut(&artifact) else { continue };
            match text {
                Ok(text) => {
                    if !view.state.is_object() {
                        view.state = json!({});
                    }
                    if ops::put(&mut view.state, &path, Value::String(text)).is_ok() {
                        self.canvas.save_state(&artifact);
                        self.tileapps.resync.insert(artifact);
                        changed = true;
                    }
                }
                Err(why) => log::warn!("[tileapps] {artifact}: paste: {why}"),
            }
        }
        let sec = chrono::Utc::now().timestamp();
        if sec == self.tileapps.checked {
            return changed;
        }
        self.tileapps.checked = sec;
        let now = os_genui::apps::unix_now();
        let mut done = Vec::new();
        // Running countdowns are Live Activities in the Island (activity.rs).
        let mut running = Vec::new();
        for (id, view) in &self.canvas.views {
            if !view.state.is_object() || os_genui::apps::timers(&view.spec).is_empty() {
                continue;
            }
            let bound = self.bound_spec(id);
            for el in os_genui::apps::timers(&bound) {
                let r = os_genui::apps::timer_reading(el, Some(&view.state), now);
                let key = el["props"]["key"].as_str().unwrap_or_default();
                if r.running && r.left == Some(0.0) {
                    if let Some(ops) = os_genui::apps::timer_finish(el) {
                        done.push((id.clone(), format!("{id}#{key}"), ops));
                    }
                } else if let (true, Some(left)) = (r.running, r.left) {
                    running.push((id.clone(), key.to_string(), left, left + r.elapsed));
                }
            }
        }
        for (id, key, ops) in done {
            self.apply_ops(&id, &key, &ops);
            changed = true;
        }
        self.tileapps.counting = !running.is_empty();
        changed | self.sync_tile_timers(running)
    }

    /// Input fields show their tile's state again after operations changed it (Window needed).
    pub(crate) fn sync_tile_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tileapps.resync.is_empty() {
            return;
        }
        let tiles = std::mem::take(&mut self.tileapps.resync);
        for (input, artifact, key) in self.canvas.inputs_of(&tiles) {
            let state = self.canvas.views.get(&artifact).map(|v| &v.state);
            let want = field_text(ops::key_path(&key).ok().and_then(|p| state.and_then(|s| ops::get(s, &p))));
            if input.read(cx).text() != want {
                input.update(cx, |i, cx| i.set_text(want, window, cx));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_writes_are_checked_first_and_report_what_they_made() {
        let root = std::env::temp_dir().join(format!("tileapps-coll-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = os_collections::Store::at(&root);
        store.create("books", &os_collections::schema::parse_fields(&json!([{"name": "title", "type": "text", "required": true}])).unwrap()).unwrap();
        let rec = |v: Value| Effect::Collection { name: "books".into(), id: None, fields: Some(v.as_object().unwrap().clone()) };
        // The second write is refused, so neither is made.
        let mut written = Vec::new();
        assert!(write_collections(&store, &[rec(json!({"title": "A"})), rec(json!({"pages": 3}))], &mut written).is_err());
        assert!(written.is_empty() && store.records("books").unwrap().is_empty());
        write_collections(&store, &[rec(json!({"title": "A"}))], &mut written).unwrap();
        let id = store.records("books").unwrap()[0].id.clone();
        write_collections(&store, &[Effect::Collection { name: "books".into(), id: Some(id.clone()), fields: None }], &mut written).unwrap();
        assert_eq!(written.len(), 2);
        assert!(written[0].1.is_none());
        assert_eq!(written[1].1.as_ref().map(|(r, _)| r.id.as_str()), Some(id.as_str()));
        assert_eq!(written[1].1.as_ref().and_then(|(_, seq)| *seq), Some(store.journal().last_seq()), "the delete's own change");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn field_texts() {
        assert_eq!(field_text(None), "");
        assert_eq!(field_text(Some(&json!(null))), "");
        assert_eq!(field_text(Some(&json!("hi"))), "hi");
        assert_eq!(field_text(Some(&json!(4))), "4");
    }

    #[test]
    fn truncate_back_only_when_unchanged() {
        let dir = std::env::temp_dir().join(format!("tileapps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("n.md");
        std::fs::write(&p, "a\nb\n").unwrap();
        let path = p.to_string_lossy().to_string();
        assert!(truncate_back(&path, 2, 5).is_err(), "the length does not match");
        truncate_back(&path, 2, 4).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "a\n");
        let _ = std::fs::remove_dir_all(dir);
    }
}
