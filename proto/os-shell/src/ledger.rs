//! The activity ledger: what the agent did today. Every finished tool call that changed something
//! (tiles, the attic, files, commands, apps, settings, windows, reminders, workspaces, memories) becomes one
//! entry with a human label, from the ACP tool_call updates the shell already reads (main.rs). Entries
//! are appended to a daily JSONL file, `activity/<YYYY-MM-DD>.jsonl` next to the session file; an undo
//! appends `{"undone": <call id>}`. Files older than KEEP_DAYS are removed at start.
//!
//! Undo paths: a tile the call changed goes back to the version it replaced (os-mcp tile-revert), a tile
//! it created goes to the attic, something it moved to the attic comes back; a command that changed the
//! system or a changed setting is handed to the agent (snapper snapshots, theme_reset), a memory the
//! call saved is forgotten again, a collection record a call (or a tile's delete key) wrote goes back to
//! what it was (os-collections' journal holds the record before the write).
use crate::{i18n, Shell};
use os_ui::icons::Icon;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Daily files kept.
const KEEP_DAYS: u64 = 30;
/// Rows the dropdown lists at most (newest first).
pub(crate) const SHOWN: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Act {
    TileCreated,
    TileUpdated,
    TileRemoved,
    Tiles,
    Attic,
    Restored,
    FileWritten,
    FileDeleted,
    Command,
    Opened,
    Setting,
    Window,
    Reminder,
    Workspace,
    Clipboard,
    /// A workspace the composer prepared (composer.rs), not an OS agent tool call.
    Prepared,
    /// The agent saved or changed a memory (os-memory).
    Remembered,
    Forgot,
    /// A collection was made or got new fields (os-collections).
    Collection,
    RecordSaved,
    RecordDeleted,
    /// An automation ran (rules.rs).
    Automation,
}

const ACTS: [(Act, &str); 22] = [
    (Act::TileCreated, "tile_created"),
    (Act::TileUpdated, "tile_updated"),
    (Act::TileRemoved, "tile_removed"),
    (Act::Tiles, "tiles"),
    (Act::Attic, "attic"),
    (Act::Restored, "restored"),
    (Act::FileWritten, "file_written"),
    (Act::FileDeleted, "file_deleted"),
    (Act::Command, "command"),
    (Act::Opened, "opened"),
    (Act::Setting, "setting"),
    (Act::Window, "window"),
    (Act::Reminder, "reminder"),
    (Act::Workspace, "workspace"),
    (Act::Clipboard, "clipboard"),
    (Act::Prepared, "prepared"),
    (Act::Remembered, "remembered"),
    (Act::Forgot, "forgot"),
    (Act::Collection, "collection"),
    (Act::RecordSaved, "record_saved"),
    (Act::RecordDeleted, "record_deleted"),
    (Act::Automation, "automation"),
];

impl Act {
    fn name(self) -> &'static str {
        ACTS.iter().find(|(a, _)| *a == self).map_or("tiles", |(_, n)| n)
    }

    fn parse(name: &str) -> Option<Self> {
        ACTS.iter().find(|(_, n)| *n == name).map(|(a, _)| *a)
    }

    pub fn icon(self) -> Icon {
        match self {
            Act::TileCreated => Icon::Plus,
            Act::TileUpdated => Icon::Rename,
            Act::TileRemoved | Act::FileDeleted => Icon::Trash,
            Act::Tiles => Icon::Grid,
            Act::Attic => Icon::Archive,
            Act::Restored => Icon::Restore,
            Act::FileWritten => Icon::FileText,
            Act::Command => Icon::Terminal,
            Act::Opened | Act::Window => Icon::AppWindow,
            Act::Setting => Icon::Sliders,
            Act::Reminder => Icon::Clock,
            Act::Workspace => Icon::Briefcase,
            Act::Prepared => Icon::Wand,
            Act::Clipboard => Icon::Copy,
            Act::Remembered => Icon::ScrollText,
            Act::Forgot => Icon::Erase,
            Act::Collection | Act::RecordSaved => Icon::Database,
            Act::RecordDeleted => Icon::Trash,
            Act::Automation => Icon::Clock,
        }
    }

    pub fn label(self) -> &'static str {
        i18n::t(match self {
            Act::TileCreated => "act_tile_created",
            Act::TileUpdated => "act_tile_updated",
            Act::TileRemoved => "act_tile_removed",
            Act::Tiles => "act_tiles",
            Act::Attic => "act_attic",
            Act::Restored => "act_restored",
            Act::FileWritten => "act_file_written",
            Act::FileDeleted => "act_file_deleted",
            Act::Command => "act_command",
            Act::Opened => "act_opened",
            Act::Setting => "act_setting",
            Act::Window => "act_window",
            Act::Reminder => "act_reminder",
            Act::Workspace => "act_workspace",
            Act::Prepared => "act_prepared",
            Act::Clipboard => "act_clipboard",
            Act::Remembered => "act_remembered",
            Act::Forgot => "act_forgot",
            Act::Collection => "act_collection",
            Act::RecordSaved => "act_record_saved",
            Act::RecordDeleted => "act_record_deleted",
            Act::Automation => "act_automation",
        })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Undo {
    None,
    /// Put the tile back at this history version (os-mcp tile-revert).
    Version { id: String, version: u64 },
    /// The call created this tile: it goes to the attic.
    Retire { id: String },
    /// The call moved this path to the attic: it comes back.
    Restore { path: String },
    /// A tile app added a line to this file: cut it back to `from` bytes (if it is still `to` long).
    Truncate { path: String, from: u64, to: u64 },
    /// A system change or a setting: the agent undoes it.
    Ask,
    /// The call saved this memory: it is forgotten.
    Forget { id: String },
    /// A collection record goes back to `before` (None: the write made it, so it is removed), unless
    /// someone changed it after the write (journal change `seq`).
    Record { name: String, id: String, before: Option<Value>, seq: Option<u64> },
    /// An automation moved a file: it goes back from `to` to `from` (rules.rs).
    FileBack { from: String, to: String },
    /// An automation copied a file: the copy goes to the attic.
    Discard { path: String },
    /// The call set this reminder: it is cancelled (os-mcp cancel_reminder).
    Cancel { id: String },
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Entry {
    pub call: String,
    pub at: u64,
    pub act: Act,
    pub target: String,
    pub undo: Undo,
    pub undone: bool,
}

impl Entry {
    fn to_json(&self) -> Value {
        let undo = match &self.undo {
            Undo::None => Value::Null,
            Undo::Version { id, version } => json!({ "version": version, "id": id }),
            Undo::Retire { id } => json!({ "retire": id }),
            Undo::Restore { path } => json!({ "restore": path }),
            Undo::Truncate { path, from, to } => json!({ "truncate": path, "from": from, "to": to }),
            Undo::Ask => json!("ask"),
            Undo::Forget { id } => json!({ "forget": id }),
            Undo::Record { name, id, before, seq } => json!({ "collection": name, "id": id, "before": before, "seq": seq }),
            Undo::FileBack { from, to } => json!({ "file_back": to, "from": from }),
            Undo::Discard { path } => json!({ "discard": path }),
            Undo::Cancel { id } => json!({ "cancel": id }),
        };
        json!({ "call": self.call, "at": self.at, "act": self.act.name(), "target": self.target, "undo": undo })
    }

    fn from_json(v: &Value) -> Option<Self> {
        let u = &v["undo"];
        let s = |k: &str| u[k].as_str().map(str::to_string);
        let undo = if u.as_str() == Some("ask") {
            Undo::Ask
        } else if let (Some(id), Some(version)) = (s("id"), u["version"].as_u64()) {
            Undo::Version { id, version }
        } else if let Some(id) = s("retire") {
            Undo::Retire { id }
        } else if let Some(id) = s("forget") {
            Undo::Forget { id }
        } else if let (Some(name), Some(id)) = (s("collection"), s("id")) {
            Undo::Record { name, id, before: Some(u["before"].clone()).filter(|b| !b.is_null()), seq: u["seq"].as_u64() }
        } else if let (Some(to), Some(from)) = (s("file_back"), s("from")) {
            Undo::FileBack { from, to }
        } else if let Some(id) = s("cancel") {
            Undo::Cancel { id }
        } else if let Some(path) = s("discard") {
            Undo::Discard { path }
        } else if let Some(path) = s("restore") {
            Undo::Restore { path }
        } else if let (Some(path), Some(from), Some(to)) = (s("truncate"), u["from"].as_u64(), u["to"].as_u64()) {
            Undo::Truncate { path, from, to }
        } else {
            Undo::None
        };
        Some(Entry {
            call: v["call"].as_str()?.to_string(),
            at: v["at"].as_u64()?,
            act: Act::parse(v["act"].as_str()?)?,
            target: v["target"].as_str().unwrap_or_default().to_string(),
            undo,
            undone: false,
        })
    }
}

/// A row of the ledger dropdown.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Row {
    pub call: String,
    pub time: String,
    pub act: Act,
    pub target: String,
    pub can_undo: bool,
    pub undone: bool,
}

/// A tool call that has started and not finished.
struct Running {
    title: String,
    kind: String,
    input: Value,
    /// The first line of the call's reply (a record write names the record it made).
    output: String,
    at: u64,
}

pub(crate) struct Ledger {
    running: HashMap<String, Running>,
    /// Today's entries, oldest first.
    pub today: Vec<Entry>,
    day: String,
    /// Record undos run off the UI thread: (call, the collection, or why it was refused).
    undone_tx: crate::wake::Sender<(String, Result<String, String>)>,
    undone_rx: std::sync::mpsc::Receiver<(String, Result<String, String>)>,
}

fn dir() -> PathBuf {
    crate::session_file().with_file_name("activity")
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn file_for(day: &str) -> PathBuf {
    dir().join(format!("{day}.jsonl"))
}

/// A day's entries with their undo marks applied.
fn read_day(path: &Path) -> Vec<Entry> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut out: Vec<Entry> = Vec::new();
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        match v["undone"].as_str() {
            Some(call) => out.iter_mut().filter(|e| e.call == call).for_each(|e| e.undone = true),
            None => out.extend(Entry::from_json(&v)),
        }
    }
    out
}

fn append(day: &str, v: &Value) {
    if let Some(e) = Entry::from_json(v) {
        crate::timeline::agent(&format!("{} {}", e.act.label(), e.target));
    }
    let path = file_for(day);
    let _ = std::fs::create_dir_all(dir());
    let ok = std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| writeln!(f, "{v}"));
    if ok.is_err() {
        log::warn!("[ledger] could not write {}", path.display());
    }
}

/// Removes daily files older than KEEP_DAYS.
fn prune() {
    let Ok(rd) = std::fs::read_dir(dir()) else { return };
    let max = std::time::Duration::from_secs(KEEP_DAYS * 86_400);
    for e in rd.flatten() {
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map_or(false, |age| age > max) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

impl Ledger {
    pub fn new() -> Self {
        prune();
        let day = today();
        let (undone_tx, undone_rx) = crate::wake::channel();
        Self { running: HashMap::new(), today: read_day(&file_for(&day)), day, undone_tx, undone_rx }
    }

    /// A new day starts an empty ledger.
    fn roll(&mut self) {
        let day = today();
        if day != self.day {
            self.today.clear();
            self.day = day;
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        use chrono::TimeZone;
        self.today
            .iter()
            .rev()
            .take(SHOWN)
            .map(|e| Row {
                call: e.call.clone(),
                time: chrono::Local.timestamp_opt(e.at as i64, 0).single().map_or(String::new(), |t| t.format("%H:%M").to_string()),
                act: e.act,
                target: e.target.clone(),
                can_undo: e.undo != Undo::None && !e.undone,
                undone: e.undone,
            })
            .collect()
    }
}

/// The tool behind a call title: os-mcp's tools arrive as "os_<name>".
fn tool_name(title: &str) -> &str {
    let t = title.trim();
    t.strip_prefix("os_").filter(|_| !t.contains(' ')).unwrap_or(t)
}

/// Commands that only read: no ledger entry. A command counts as a change when any of its parts starts
/// with another program or it writes a file.
const READ_ONLY: &[&str] = &[
    "date", "ls", "cat", "df", "du", "uptime", "whoami", "id", "echo", "printf", "which", "grep", "rg", "head", "tail", "find", "pwd", "stat", "file", "wc",
    "sort", "uniq", "awk", "sed", "cut", "tr", "free", "ps", "pgrep", "hyprctl", "curl", "wget", "jq", "sleep", "export", "cd", "test", "true", "uname",
    "hostname", "lsblk", "ip", "nmcli", "env", "type", "command", "strings", "readlink", "realpath", "basename", "dirname", "tree", "less", "journalctl",
];

pub(crate) fn command_changes(cmd: &str) -> bool {
    let cleaned = cmd.replace("&>/dev/null", "").replace("2>/dev/null", "").replace(">/dev/null", "").replace("2>&1", "");
    // The command's parts outside quotes (quoted text is dropped, so its "|" or ">" split nothing).
    let mut parts = vec![String::new()];
    let mut quote: Option<char> = None;
    for c in cleaned.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => {
                quote = Some(c);
                parts.last_mut().expect("a part").push('Q');
            }
            (None, ';' | '|' | '&' | '\n' | '(' | ')' | '`') => parts.push(String::new()),
            (None, c) => parts.last_mut().expect("a part").push(c),
        }
    }
    parts.iter().any(|p| {
        let writes = p.contains('>');
        let program = p.split_whitespace().find(|w| !w.contains('=')).map(|w| w.rsplit('/').next().unwrap_or(w));
        writes || program.map_or(false, |w| w == "tee" || (!READ_ONLY.contains(&w) && !w.starts_with('$') && !w.starts_with('{') && w != "Q"))
    })
}

/// A command that changes the system (packages, services, /etc): its undo is a snapshot rollback.
pub(crate) fn command_is_system(cmd: &str) -> bool {
    ["sudo ", "pacman ", "systemctl ", "snapper ", "/etc/", "useradd", "usermod", "passwd", "mkinitcpio", "grub-"].iter().any(|k| cmd.contains(k))
}

/// The first `n` characters of a one-line target.
fn short(s: &str, n: usize) -> String {
    let line = s.lines().next().unwrap_or("").trim();
    match line.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line.to_string(),
    }
}

/// Every "id" in a tool's input (bulk tools name several tiles), at most four.
fn ids_in(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                match (k.as_str(), x.as_str()) {
                    ("id", Some(id)) if out.len() < 4 && !out.iter().any(|o| o == id) => out.push(id.to_string()),
                    _ => ids_in(x, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| ids_in(x, out)),
        _ => {}
    }
}

/// What a finished call did: its act, its target and (before the history is looked at) its undo.
/// None for calls that only read or talk.
pub(crate) fn classify(title: &str, kind: &str, input: &Value, home: &Path, artifacts: &Path) -> Option<(Act, String, Undo)> {
    let s = |k: &str| input[k].as_str().unwrap_or("").trim().to_string();
    let path = |p: &str| -> String {
        match p.strip_prefix("~/") {
            Some(rest) => home.join(rest).to_string_lossy().into_owned(),
            None => p.to_string(),
        }
    };
    let shown = |p: &str| crate::mention::display_path(Path::new(p), home);
    match kind {
        "execute" => {
            let cmd = s("command");
            let cmd = if cmd.is_empty() { title.to_string() } else { cmd };
            if !command_changes(&cmd) {
                return None;
            }
            let undo = if command_is_system(&cmd) { Undo::Ask } else { Undo::None };
            return Some((Act::Command, short(&cmd, 80), undo));
        }
        "edit" => {
            let p = [s("filePath"), s("path"), s("file_path")].into_iter().find(|p| !p.is_empty()).unwrap_or_else(|| title.to_string());
            return Some((Act::FileWritten, shown(&path(&p)), Undo::None));
        }
        "delete" | "move" => return Some((Act::FileDeleted, short(title, 80), Undo::None)),
        _ => {}
    }
    let id = s("id");
    let named = |fallback: &str| {
        let t = s("title");
        if t.is_empty() { fallback.to_string() } else { t }
    };
    Some(match tool_name(title) {
        // Created or updated: settled against the tile's history when the call finishes.
        "render_ui" | "tile_kit" | "tile_patch" | "create_deck" | "update_slide" | "revert" | "tile_act" => (Act::TileUpdated, named(&id), Undo::Retire { id }),
        "render_many" | "edit_many" | "append_item" | "arrange" | "desktop_revert" | "retire" | "restore_batch" => {
            let mut ids = Vec::new();
            ids_in(input, &mut ids);
            (if tool_name(title) == "retire" { Act::Attic } else { Act::Tiles }, ids.join(", "), Undo::None)
        }
        "remove_ui" => {
            let original = artifacts.join(&id).to_string_lossy().into_owned();
            (Act::TileRemoved, id, Undo::Restore { path: original })
        }
        "discard" => {
            let p = path(&s("path"));
            (Act::Attic, shown(&p), Undo::Restore { path: p })
        }
        "restore" => (Act::Restored, s("name"), Undo::None),
        "save" | "save_anywhere" | "import_image" => (Act::FileWritten, shown(&path(&s("path"))), Undo::None),
        // A note in the vault: its vault-relative path.
        "notes_write" => (Act::FileWritten, short(&format!("notes/{}", s("path")), 60), Undo::None),
        "open" | "open_any" => (Act::Opened, short(&s("target"), 60), Undo::None),
        "theme" if matches!(s("action").as_str(), "set" | "apply") => {
            let keys: Vec<String> = input["values"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
            (Act::Setting, format!("theme {}", keys.join(", ")).trim().to_string(), Undo::Ask)
        }
        // A switch to another colour theme (a theme file): undone by switching back.
        "theme" if s("action") == "use" => (Act::Setting, short(&format!("theme {}", s("name")), 60), Undo::Ask),
        "theme_reset" => (Act::Setting, "theme".into(), Undo::None),
        "shortcut_set" => (Act::Setting, short(&format!("shortcut {}", s("id")), 60), Undo::Ask),
        "system" if !matches!(s("action").as_str(), "" | "info") => {
            let value = input["value"].as_u64().map(|v| format!(" {v}")).unwrap_or_default();
            (Act::Setting, format!("{}{value}", s("action")), Undo::None)
        }
        "window" => (Act::Window, s("action"), Undo::None),
        "window_close" => (Act::Window, "close".into(), Undo::None),
        "remind" => (Act::Reminder, short(&s("text"), 60), Undo::None),
        "cancel_reminder" => (Act::Reminder, s("id"), Undo::None),
        "day_note" => (Act::Reminder, short(&format!("{} {}", s("date"), s("text")), 60), Undo::None),
        "workspace_create" | "workspace_update" => (Act::Workspace, s("name"), Undo::None),
        "clipboard_write" => (Act::Clipboard, short(&s("text"), 60), Undo::None),
        // A save's undo is settled when it finishes: only a memory the call created is forgotten.
        "memory_save" | "memory_update" => {
            let text = short(&s("text"), 60);
            (Act::Remembered, if text.is_empty() { s("id") } else { text }, Undo::None)
        }
        "memory_forget" => (Act::Forgot, s("id"), Undo::None),
        // A record write's undo is settled when it finishes, from the collections journal.
        "collection_create" => (Act::Collection, s("name"), Undo::None),
        "collection_upsert" => {
            let fields: Vec<String> = input["record"].as_object().into_iter().flatten().filter(|(k, _)| *k != "id").map(|(_, v)| v.as_str().map_or_else(|| v.to_string(), str::to_string)).collect();
            (Act::RecordSaved, short(&format!("{}: {}", s("name"), fields.join(" ")), 60), Undo::None)
        }
        "collection_delete" => (Act::RecordDeleted, format!("{} {}", s("name"), s("id")), Undo::None),
        // Automation rules saved, changed or deleted by the agent (their runs are logged by rules.rs).
        "rule_create" => (Act::Automation, input["rule"]["name"].as_str().unwrap_or("").to_string(), Undo::None),
        "rule_update" | "rule_delete" => (Act::Automation, s("id"), Undo::None),
        _ => return None,
    })
}

/// The reminder a remind call set, from its reply ("Reminder r3 set for 18:00 (in 40 min).").
fn reminder_id(output: &str) -> Option<String> {
    let id = output.trim_start().strip_prefix("Reminder ")?.split_whitespace().next()?;
    output.contains(" set for ").then(|| id.to_string())
}

/// The agent's tag on a note tile: what it did from one of the note's lines. A tap undoes the call (and
/// the tag goes); a tag that was not tapped fades after TAG_TTL.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NoteTag {
    pub tile: String,
    pub call: String,
    pub text: String,
    pub at: u64,
}

/// How long a tag stays on its note.
pub(crate) const TAG_TTL: u64 = 12 * 3600;
/// Tags one note wears at most (the newest).
pub(crate) const TAGS_PER_NOTE: usize = 2;

/// The tag's words for a call: "reminder 18:00", "day note 2026-12-24", "todo-1 add".
pub(crate) fn tag_text(tool: &str, input: &Value, output: &str) -> Option<String> {
    let s = |k: &str| input[k].as_str().unwrap_or("").trim().to_string();
    let text = match tool {
        "remind" => {
            let when = output.split(" set for ").nth(1).and_then(|r| r.split(" (").next()).map(str::to_string).unwrap_or_else(|| s("at"));
            format!("reminder {when}")
        }
        "day_note" => format!("day note {}", s("date")),
        "tile_act" => format!("{} {}", s("id"), s("action")),
        _ => return None,
    };
    Some(short(text.trim(), 32))
}

/// Adds a tag; a note keeps its newest TAGS_PER_NOTE, and old tags go.
pub(crate) fn push_tag(tags: &mut Vec<NoteTag>, tag: NoteTag) {
    let now = tag.at;
    tags.retain(|t| now.saturating_sub(t.at) < TAG_TTL);
    tags.push(tag);
    let tile = tags.last().map(|t| t.tile.clone()).unwrap_or_default();
    while tags.iter().filter(|t| t.tile == tile).count() > TAGS_PER_NOTE {
        if let Some(i) = tags.iter().position(|t| t.tile == tile) {
            tags.remove(i);
        }
    }
}

/// The record a collection write names: the call's id, else the one its reply names ("Added record
/// k1 in ...").
fn written_id(input: &Value, output: &str) -> Option<String> {
    let given = input["id"].as_str().or_else(|| input["record"]["id"].as_str()).map(str::trim).filter(|s| !s.is_empty());
    let replied = ["Added record ", "Changed record ", "Deleted record "].iter().find_map(|p| output.trim_start().strip_prefix(p)?.split_whitespace().next());
    given.or(replied).map(str::to_string)
}

/// The undo of a collection_upsert or collection_delete call that started at `since`: that record's
/// write in the collections journal, with the record as it was before. A write whose record is not
/// known has no undo (another record's write is never taken for it).
fn record_undo(journal: &os_collections::Journal, input: &Value, output: &str, since: u64) -> Option<Undo> {
    let name = input["name"].as_str()?.trim();
    let id = written_id(input, output)?;
    let change = journal.latest(name, Some(&id), since)?;
    if !matches!(change.op, os_collections::Op::Insert | os_collections::Op::Update | os_collections::Op::Delete) {
        return None;
    }
    Some(Undo::Record { name: name.to_string(), id, before: change.before.map(|b| b.to_json()), seq: Some(change.seq) })
}

/// The history version a call that started at `since` pushed for tile `id` (the version it replaced).
fn pushed_version(artifacts: &Path, id: &str, since: u64) -> Option<u64> {
    let dir = artifacts.join(id).join("history");
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n: u64 = e.file_name().to_string_lossy().strip_suffix(".json")?.parse().ok()?;
            let v: Value = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
            (v["at"].as_u64()? + 1 >= since).then_some(n)
        })
        .min()
}

/// Puts tile `id` back at history version `version` (os-mcp tile-revert, off the UI thread; os-mcp
/// pushes the version it replaces first).
pub(crate) fn revert_tile(id: &str, version: u64) {
    let (exe, id, version) = (crate::os_mcp_path(), id.to_string(), version.to_string());
    std::thread::spawn(move || match std::process::Command::new(&exe).args(["tile-revert", &id, &version]).output() {
        Ok(o) if o.status.success() => log::info!("[ledger] {id} back at version {version}"),
        Ok(o) => log::warn!("[ledger] tile-revert {id} {version}: {}", String::from_utf8_lossy(&o.stderr).trim()),
        Err(e) => log::warn!("[ledger] {}: {e}", exe.display()),
    });
}

impl Shell {
    /// Follows a tool call (or its update) of the OS agent's session; a finished one that changed
    /// something becomes a ledger entry.
    pub(crate) fn ledger_note(&mut self, u: &Value) {
        let Some(call) = u["toolCallId"].as_str().map(str::to_string) else { return };
        let r = self.ledger.running.entry(call.clone()).or_insert_with(|| Running { title: String::new(), kind: String::new(), input: json!({}), output: String::new(), at: crate::keep::now_secs() });
        if let Some(t) = u["title"].as_str().filter(|t| !t.is_empty()) {
            r.title = t.to_string();
        }
        if let Some(k) = u["kind"].as_str().filter(|k| !k.is_empty()) {
            r.kind = k.to_string();
        }
        if u["rawInput"].as_object().map_or(false, |m| !m.is_empty()) {
            r.input = u["rawInput"].clone();
        }
        if let Some(text) = u["content"].as_array().and_then(|a| a.iter().find_map(|c| c.pointer("/content/text").and_then(Value::as_str))) {
            r.output = text.lines().next().unwrap_or("").to_string();
        }
        match u["status"].as_str() {
            Some("completed") => {}
            Some("failed") => {
                self.ledger.running.remove(&call);
                return;
            }
            _ => return,
        }
        let Some(r) = self.ledger.running.remove(&call) else { return };
        let Some((mut act, target, mut undo)) = classify(&r.title, &r.kind, &r.input, &crate::home_dir(), &crate::artifacts_dir()) else { return };
        if let Undo::Retire { id } = &undo {
            // A call that replaced a tile pushed the old version into its history; one that pushed
            // nothing created the tile.
            undo = match pushed_version(&crate::artifacts_dir(), id, r.at) {
                Some(version) => Undo::Version { id: id.clone(), version },
                None if id.is_empty() => Undo::None,
                None => {
                    act = Act::TileCreated;
                    undo
                }
            };
        }
        if tool_name(&r.title) == "memory_save" {
            if let Some(id) = r.input["text"].as_str().and_then(|t| os_memory::Store::open().created_since(t, r.at)) {
                undo = Undo::Forget { id };
            }
        }
        if tool_name(&r.title) == "remind" {
            if let Some(id) = reminder_id(&r.output) {
                undo = Undo::Cancel { id };
            }
        }
        if matches!(tool_name(&r.title), "collection_upsert" | "collection_delete") {
            undo = record_undo(&os_collections::Store::open().journal(), &r.input, &r.output, r.at).unwrap_or(Undo::None);
        }
        let entry = Entry { call, at: crate::keep::now_secs(), act, target, undo, undone: false };
        // Done from a note's line (the heartbeat's NOTES item): the note tile wears a tag of it.
        if let Some(note) = r.input["note"].as_str().filter(|n| self.canvas.views.contains_key(*n)) {
            if let Some(text) = tag_text(tool_name(&r.title), &r.input, &r.output) {
                push_tag(&mut self.note_tags, NoteTag { tile: note.to_string(), call: entry.call.clone(), text, at: entry.at });
            }
        }
        self.ledger.roll();
        append(&self.ledger.day, &entry.to_json());
        // A tile it made, changed or removed is an event of its workspace's tile history (tilehist.rs).
        self.hist_from_ledger(&entry, &r.title, &r.input);
        self.ledger.today.push(entry);
    }

    /// A finished composer turn: "Prepared  Fun: 3 tiles" (or what it said, or why it failed). The
    /// workspace's own notice carries its undo.
    pub(crate) fn ledger_prepared(&mut self, ws: &str, what: String) {
        let at = crate::keep::now_secs();
        let entry = Entry { call: format!("ws-{ws}-{at}"), at, act: Act::Prepared, target: format!("{}: {what}", self.ws.label_of(ws)), undo: Undo::None, undone: false };
        self.ledger.roll();
        append(&self.ledger.day, &entry.to_json());
        self.ledger.today.push(entry);
    }

    /// A tile app added a line to a file (tileapps.rs); the undo cuts it off again.
    pub(crate) fn ledger_tile_write(&mut self, artifact: &str, shown: &str, path: &Path, from: u64, to: u64) {
        let at = crate::keep::now_secs();
        let title = self.canvas.views.get(artifact).map_or(artifact, |v| v.title.as_str());
        let entry = Entry {
            call: format!("tile-{artifact}-{at}-{to}"),
            at,
            act: Act::FileWritten,
            target: format!("{shown} ({title})"),
            undo: Undo::Truncate { path: path.to_string_lossy().to_string(), from, to },
            undone: false,
        };
        self.ledger.roll();
        append(&self.ledger.day, &entry.to_json());
        self.ledger.today.push(entry);
    }

    /// An automation's run (rules.rs): "Rule name: what it did", with the undo of a file it moved or copied.
    pub(crate) fn ledger_rule(&mut self, call: String, target: String, undo: Undo) {
        let entry = Entry { call, at: crate::keep::now_secs(), act: Act::Automation, target, undo, undone: false };
        self.ledger.roll();
        append(&self.ledger.day, &entry.to_json());
        self.ledger.today.push(entry);
    }

    /// A reminder that fired (reminders.rs).
    pub(crate) fn ledger_reminder(&mut self, call: String, target: String) {
        let entry = Entry { call, at: crate::keep::now_secs(), act: Act::Reminder, target, undo: Undo::None, undone: false };
        self.ledger.roll();
        append(&self.ledger.day, &entry.to_json());
        self.ledger.today.push(entry);
    }

    /// A tile's delete key removed a collection record (journal change `seq`); the undo puts it back.
    pub(crate) fn ledger_record_deleted(&mut self, artifact: &str, name: &str, gone: &os_collections::Record, seq: Option<u64>) {
        let at = crate::keep::now_secs();
        let title = self.canvas.views.get(artifact).map_or(artifact, |v| v.title.as_str());
        let entry = Entry {
            call: format!("tile-{artifact}-{at}-{}", gone.id),
            at,
            act: Act::RecordDeleted,
            target: format!("{name} {} ({title})", gone.id),
            undo: Undo::Record { name: name.to_string(), id: gone.id.clone(), before: Some(gone.to_json()), seq },
            undone: false,
        };
        self.ledger.roll();
        append(&self.ledger.day, &entry.to_json());
        self.ledger.today.push(entry);
    }

    /// Undoes one of today's entries.
    pub(crate) fn ledger_undo(&mut self, call: &str) {
        self.ledger.roll();
        let Some(e) = self.ledger.today.iter().find(|e| e.call == call && !e.undone).cloned() else { return };
        // The tile history's event of this call is undone with it (tilehist.rs).
        let hist = matches!(e.undo, Undo::Version { .. } | Undo::Retire { .. } | Undo::Restore { .. }).then(|| self.hist_ledger_prepare(call)).flatten();
        let done = match &e.undo {
            Undo::None => false,
            Undo::Version { id, version } => {
                revert_tile(id, *version);
                true
            }
            Undo::Retire { id } => self.canvas.retire(id, "undone from the activity ledger").is_some(),
            Undo::Restore { path } => match crate::attic::latest_for(Path::new(path)).map(|entry| crate::attic::restore(&entry)) {
                Some(Ok(_)) => true,
                Some(Err(err)) => {
                    log::warn!("[ledger] restore {path}: {err}");
                    false
                }
                None => {
                    log::warn!("[ledger] no attic entry for {path}");
                    false
                }
            },
            Undo::Truncate { path, from, to } => match crate::tileapps::truncate_back(path, *from, *to) {
                Ok(()) => true,
                Err(err) => {
                    log::warn!("[ledger] undo the line added to {path}: {err}");
                    false
                }
            },
            Undo::Forget { id } => match os_memory::Store::open().forget(id) {
                Ok(_) => true,
                Err(err) => {
                    log::warn!("[ledger] forget memory {id}: {err}");
                    false
                }
            },
            Undo::Record { name, id, before, seq } => {
                // Off the UI thread (the collection's lock may make it wait); `tick_ledger` settles it.
                let before = before.as_ref().and_then(os_collections::Record::from_json);
                let (tx, call, name, id, seq) = (self.ledger.undone_tx.clone(), e.call.clone(), name.clone(), id.clone(), *seq);
                std::thread::spawn(move || {
                    let done = os_collections::Store::open().restore_since(&name, &id, before.as_ref(), seq).map(|()| name);
                    let _ = tx.send((call, done));
                });
                false
            }
            Undo::FileBack { from, to } => match crate::rules::undo_move(from, to) {
                Ok(()) => true,
                Err(err) => {
                    log::warn!("[ledger] move {to} back: {err}");
                    false
                }
            },
            Undo::Cancel { id } => {
                let (exe, args) = (crate::os_mcp_path(), json!({ "id": id }).to_string());
                std::thread::spawn(move || match std::process::Command::new(&exe).args(["tool", "cancel_reminder", &args]).output() {
                    Ok(o) if o.status.success() => log::info!("[ledger] {}", String::from_utf8_lossy(&o.stdout).trim()),
                    Ok(o) => log::warn!("[ledger] cancel_reminder: {}", String::from_utf8_lossy(&o.stderr).trim()),
                    Err(e) => log::warn!("[ledger] {}: {e}", exe.display()),
                });
                true
            }
            Undo::Discard { path } => match crate::rules::undo_copy(path) {
                Ok(()) => true,
                Err(err) => {
                    log::warn!("[ledger] {path} to the attic: {err}");
                    false
                }
            },
            Undo::Ask => {
                let time = self.ledger.rows().into_iter().find(|r| r.call == e.call).map(|r| r.time).unwrap_or_default();
                self.user_prompt(format!(
                    "UNDO: reverse what you did at {time}: {} ({}). If it changed the system, roll it back from the \
                     snapper snapshot taken before it (list the snapshots first); if it changed a setting, set it \
                     back. Tell me in one sentence what you restored.",
                    e.act.label(),
                    e.target
                ));
                true
            }
        };
        if done {
            self.ledger_undone(&e);
            if let Some(h) = hist {
                self.hist_ledger_settle(h);
            }
        }
    }

    fn ledger_undone(&mut self, e: &Entry) {
        if let Some(x) = self.ledger.today.iter_mut().find(|x| x.call == e.call) {
            x.undone = true;
        }
        self.note_tags.retain(|t| t.call != e.call);
        append(&self.ledger.day, &json!({ "undone": e.call, "at": crate::keep::now_secs() }));
        self.show_caption(i18n::t("act_undone"), &format!("{} {}", e.act.label(), e.target), false, 3.0);
    }

    /// Settles record undos that finished on their thread. True when the ledger changed.
    pub(crate) fn tick_ledger(&mut self) -> bool {
        let mut changed = false;
        while let Ok((call, done)) = self.ledger.undone_rx.try_recv() {
            let Some(e) = self.ledger.today.iter().find(|e| e.call == call).cloned() else { continue };
            match done {
                Ok(name) => {
                    self.sources.refresh_collection(&name);
                    self.ledger_undone(&e);
                }
                Err(why) => {
                    log::warn!("[ledger] undo {call}: {why}");
                    self.show_caption(i18n::t("act_not_undone"), &why, true, 6.0);
                }
            }
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_become_acts() {
        let home = Path::new("/home/u");
        let c = |title: &str, kind: &str, input: Value| classify(title, kind, &input, home, &home.join("artifacts"));
        assert_eq!(c("os_render_ui", "other", json!({ "id": "w", "title": "Weather" })), Some((Act::TileUpdated, "Weather".into(), Undo::Retire { id: "w".into() })));
        assert_eq!(c("os_tile_kit", "other", json!({ "kit": "timer", "id": "tea" })), Some((Act::TileUpdated, "tea".into(), Undo::Retire { id: "tea".into() })));
        assert_eq!(c("os_remove_ui", "other", json!({ "id": "w" })).map(|x| x.2), Some(Undo::Restore { path: "/home/u/artifacts/w".into() }));
        assert_eq!(c("os_discard", "other", json!({ "path": "~/tmp/a.txt", "reason": "done" })), Some((Act::Attic, "~/tmp/a.txt".into(), Undo::Restore { path: "/home/u/tmp/a.txt".into() })));
        assert_eq!(c("os_list_ui", "other", json!({})), None);
        assert_eq!(c("os_theme", "other", json!({ "action": "get" })), None);
        assert_eq!(c("os_theme", "other", json!({ "action": "set", "values": { "accent": "#fff" } })).map(|x| (x.0, x.2)), Some((Act::Setting, Undo::Ask)));
        assert_eq!(c("date +%H:%M", "execute", json!({ "command": "date +%H:%M; df -h / | tail -1" })), None);
        assert_eq!(c("x", "execute", json!({ "command": "sudo pacman -S btop" })).map(|x| x.2), Some(Undo::Ask));
        assert_eq!(c("x", "execute", json!({ "command": "echo hi > ~/note.txt" })).map(|x| (x.0, x.2)), Some((Act::Command, Undo::None)));
        assert_eq!(c("write", "edit", json!({ "filePath": "/home/u/notes/a.md" })).map(|x| x.1), Some("~/notes/a.md".into()));
        assert_eq!(c("os_render_many", "other", json!({ "tiles": [{ "id": "a" }, { "id": "b" }] })).map(|x| x.1), Some("a, b".into()));
        assert_eq!(c("os_memory_save", "other", json!({ "text": "Prefers dark themes.", "kind": "preference" })), Some((Act::Remembered, "Prefers dark themes.".into(), Undo::None)));
        assert_eq!(c("os_memory_update", "other", json!({ "id": "m4", "pinned": true })).map(|x| x.1), Some("m4".into()));
        assert_eq!(c("os_memory_forget", "other", json!({ "id": "m4" })).map(|x| (x.0, x.1)), Some((Act::Forgot, "m4".into())));
        assert_eq!(c("os_memory_search", "other", json!({ "query": "x" })), None);
    }

    #[test]
    fn a_note_tag_undoes_its_call() {
        let home = Path::new("/home/u");
        let c = |title: &str, input: Value| classify(title, "other", &input, home, &home.join("artifacts"));
        // tile_act is a tile change: its undo settles to the history version it pushed.
        assert_eq!(c("os_tile_act", json!({ "id": "todo-1", "action": "add", "args": { "text": "x" } })).map(|x| (x.0, x.2)), Some((Act::TileUpdated, Undo::Retire { id: "todo-1".into() })));
        assert_eq!(reminder_id("Reminder r3 set for 18:00 (in 40 min)."), Some("r3".into()));
        assert_eq!(reminder_id("Reminder r3 cancelled."), None);
        let e = Entry { call: "c1".into(), at: 1, act: Act::Reminder, target: "Call Ahmet".into(), undo: Undo::Cancel { id: "r3".into() }, undone: false };
        assert_eq!(Entry::from_json(&e.to_json()), Some(e));
        assert_eq!(tag_text("remind", &json!({ "at": "18:00", "text": "Call Ahmet", "note": "sticky" }), "Reminder r3 set for Thu 18:00 (in 40 min)."), Some("reminder Thu 18:00".into()));
        assert_eq!(tag_text("tile_act", &json!({ "id": "todo-1", "action": "add" }), "Done"), Some("todo-1 add".into()));
        assert_eq!(tag_text("day_note", &json!({ "date": "2026-12-24", "text": "gift" }), ""), Some("day note 2026-12-24".into()));
        assert_eq!(tag_text("memory_save", &json!({ "text": "x" }), ""), None, "learning leaves no tag");
        let mut tags = Vec::new();
        let tag = |call: &str, at: u64| NoteTag { tile: "sticky".into(), call: call.into(), text: "reminder 18:00".into(), at };
        for (i, call) in ["a", "b", "c"].iter().enumerate() {
            push_tag(&mut tags, tag(call, 100 + i as u64));
        }
        assert_eq!(tags.iter().map(|t| t.call.as_str()).collect::<Vec<_>>(), vec!["b", "c"], "a note keeps its newest two");
        push_tag(&mut tags, tag("d", 100 + TAG_TTL + 5));
        assert_eq!(tags.len(), 1, "old tags fade");
    }

    #[test]
    fn commands_that_only_read() {
        assert!(!command_changes("ls -la ~ 2>/dev/null | head"));
        assert!(!command_changes("FOO=1 date \"+%H\""));
        assert!(!command_changes("date \"+%H:%M|%A|%d %B %Y\"; df -h / | tail -1 | awk '{print $5}'"));
        assert!(command_changes("mkdir -p ~/x"));
        assert!(command_changes("cat a > b"));
        assert!(command_is_system("sudo systemctl restart x"));
        assert!(!command_is_system("mkdir x"));
    }

    #[test]
    fn collection_calls_become_acts() {
        let home = Path::new("/home/u");
        let c = |title: &str, input: Value| classify(title, "other", &input, home, &home.join("artifacts"));
        assert_eq!(c("os_collection_create", json!({ "name": "expenses", "fields": [] })).map(|x| (x.0, x.1)), Some((Act::Collection, "expenses".into())));
        assert_eq!(c("os_collection_upsert", json!({ "name": "expenses", "record": { "amount": 12, "note": "lunch" } })).map(|x| (x.0, x.1)), Some((Act::RecordSaved, "expenses: 12 lunch".into())));
        assert_eq!(c("os_collection_delete", json!({ "name": "expenses", "id": "k1" })).map(|x| (x.0, x.1)), Some((Act::RecordDeleted, "expenses k1".into())));
        assert_eq!(c("os_collection_query", json!({ "name": "expenses" })), None);
    }

    #[test]
    fn a_record_undo_is_the_agents_own_write() {
        let root = std::env::temp_dir().join(format!("ledger-records-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = os_collections::Store::at(&root);
        store.create("notes", &os_collections::schema::parse_fields(&json!([{ "name": "t", "type": "text" }])).unwrap()).unwrap();
        let obj = |v: Value| v.as_object().unwrap().clone();
        let agent = store.upsert("notes", None, &obj(json!({ "t": "agent" }))).unwrap();
        // A tile's form saves another record while the agent's call is still running.
        store.upsert("notes", None, &obj(json!({ "t": "form" }))).unwrap();
        let input = json!({ "name": "notes", "record": { "t": "agent" } });
        let reply = format!("Added record {} in \"notes\": {{\"t\":\"agent\"}}", agent.record.id);
        match record_undo(&store.journal(), &input, &reply, 0) {
            Some(Undo::Record { id, before: None, seq: Some(_), .. }) => assert_eq!(id, agent.record.id),
            other => panic!("{other:?}"),
        }
        assert_eq!(record_undo(&store.journal(), &input, "", 0), None, "an unknown record has no undo");
        assert_eq!(written_id(&json!({ "id": " k1 " }), "Deleted record k2 from"), Some("k1".into()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn entries_round_trip() {
        for undo in [Undo::None, Undo::Ask, Undo::Version { id: "t".into(), version: 4 }, Undo::Retire { id: "t".into() }, Undo::Restore { path: "/p".into() }, Undo::Truncate { path: "/n.md".into(), from: 3, to: 9 }, Undo::Forget { id: "m3".into() }, Undo::Record { name: "expenses".into(), id: "k1".into(), before: None, seq: Some(7) }, Undo::FileBack { from: "/h/Downloads/a.pdf".into(), to: "/h/PDF/a.pdf".into() }, Undo::Discard { path: "/h/B/a.pdf".into() }, Undo::Record { name: "expenses".into(), id: "k1".into(), before: Some(json!({ "id": "k1", "created": 1, "updated": 1, "fields": { "amount": 3 } })), seq: None }] {
            let e = Entry { call: "c1".into(), at: 9, act: Act::RecordSaved, target: "T".into(), undo, undone: false };
            assert_eq!(Entry::from_json(&e.to_json()), Some(e));
        }
    }

    #[test]
    fn undo_marks_apply_on_read() {
        let dir = std::env::temp_dir().join(format!("ledger-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("d.jsonl");
        let e = Entry { call: "c1".into(), at: 9, act: Act::Command, target: "x".into(), undo: Undo::Ask, undone: false };
        std::fs::write(&f, format!("{}\n{}\nnot json\n", e.to_json(), json!({ "undone": "c1" }))).unwrap();
        let read = read_day(&f);
        assert_eq!(read.len(), 1);
        assert!(read[0].undone);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_pushed_by_the_call() {
        let dir = std::env::temp_dir().join(format!("ledger-hist-{}", std::process::id()));
        let h = dir.join("t/history");
        std::fs::create_dir_all(&h).unwrap();
        std::fs::write(h.join("001.json"), json!({ "at": 100 }).to_string()).unwrap();
        std::fs::write(h.join("002.json"), json!({ "at": 500 }).to_string()).unwrap();
        assert_eq!(pushed_version(&dir, "t", 500), Some(2));
        assert_eq!(pushed_version(&dir, "t", 900), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
