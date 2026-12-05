//! Each workspace's tile history: what happened to its tiles, who did it and when, with enough to undo
//! and redo it. One append-only JSONL journal per workspace in `~/.local/state/os/tile-history/<ws>.jsonl`.
//!
//! An event line: {"seq","at","tile","title","kind","who","prompt"?,"call"?,"state"}. Undo, redo and the
//! link of an event to the agent's tool call are appended as {"op":"undo"|"redo"|"link","seq",...}; an
//! undo or a redo carries the event's state after it (the attic entry a tile went to, the history version
//! a redo goes back to). A journal holds at most CAP events and none older than KEEP_DAYS: past that it is
//! written again compacted (the events with their states and the redo stack).
//!
//! Kinds and their undo:
//! - add / import (the user from the catalog, the agent, a file import): the tile goes to the attic; redo
//!   brings it back from there;
//! - remove: the tile comes back from the attic onto the cell it had; redo sends it to the attic again;
//! - move / resize (the user's drag, size key, swap, nudge): the cells the change moved go back, and the
//!   tile's size set by hand; redo puts them where the change left them;
//! - a move to another workspace (tilews.rs; a layout event of the workspace it left): the tile goes back
//!   to the workspace and the cell it came from; redo moves it there again;
//! - edit / restyle (the agent's render_ui, tile_kit, tile_patch on a tile that was there): the tile goes
//!   back to the version os-mcp pushed into its history (`os-mcp tile-revert`); redo goes back to the
//!   version that revert pushed in turn.
//! Ctrl+Z undoes the newest event that is not undone; Ctrl+Shift+Z redoes the last undone one. A new
//! event clears the redo stack. An event the agent made through a tool call that is in today's activity
//! ledger is undone through the ledger (ledger.rs `ledger_undo`), so both show it undone.
use crate::{i18n, Shell};
use os_bento::{Cell, Size};
use os_ui::icons::Icon;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Events a workspace's journal keeps.
pub(crate) const CAP: usize = 200;
/// Events older than this are dropped.
pub(crate) const KEEP_DAYS: u64 = 30;
/// A tile that appears counts as new when it was created this recently (an older one came back from the
/// attic or the time scrubber).
const FRESH_SECS: u64 = 120;
/// A tile that appears this soon after the user dropped a widget from the catalog is the user's.
const USER_ADD: Duration = Duration::from_secs(20);
/// A prompt is kept to this many characters.
const PROMPT_MAX: usize = 120;
/// Patch roots that only change how a tile looks (a tile_patch touching only these is a restyle).
const STYLE_ROOTS: &[&str] = &["material", "plate", "tone", "salience", "motion"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Add,
    Remove,
    /// Moved or resized.
    Layout,
    /// Edited or made again by the agent.
    Edit,
    Restyle,
    Import,
}

const KINDS: [(Kind, &str); 6] = [(Kind::Add, "add"), (Kind::Remove, "remove"), (Kind::Layout, "layout"), (Kind::Edit, "edit"), (Kind::Restyle, "restyle"), (Kind::Import, "import")];

impl Kind {
    fn name(self) -> &'static str {
        KINDS.iter().find(|(k, _)| *k == self).map_or("edit", |(_, n)| n)
    }

    fn parse(s: &str) -> Option<Self> {
        KINDS.iter().find(|(_, n)| *n == s).map(|(k, _)| *k)
    }

    pub fn icon(self) -> Icon {
        match self {
            Kind::Add => Icon::Plus,
            Kind::Remove => Icon::Trash,
            Kind::Layout => Icon::Grid,
            Kind::Edit => Icon::Wand,
            Kind::Restyle => Icon::Palette,
            Kind::Import => Icon::Download,
        }
    }

    pub fn label(self) -> &'static str {
        i18n::t(match self {
            Kind::Add => "th_add",
            Kind::Remove => "th_remove",
            Kind::Layout => "th_layout",
            Kind::Edit => "th_edit",
            Kind::Restyle => "th_restyle",
            Kind::Import => "th_import",
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Who {
    User,
    Agent,
}

/// What an event needs to be undone and redone.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum State {
    /// Add / import: the attic entry the tile went to while the add is undone.
    Added { attic: Option<String> },
    /// Remove: the attic entry the tile is in while the removal stands, and the cell and hand-set size it had.
    Removed { attic: Option<String>, cell: Option<Cell>, size: Option<Size> },
    /// Move / resize: every cell the change moved (before, after), and the tile's hand-set size (before, after).
    Layout { cells: Vec<(String, Option<Cell>, Option<Cell>)>, size: (Option<Size>, Option<Size>) },
    /// Edit / restyle: the tile's history version an undo goes back to, and the one a redo goes back to.
    Version { undo: u64, redo: Option<u64> },
    /// Moved to another workspace (tilews.rs): what the move changed.
    Ws(crate::tilews::Moved),
}

fn cell_json(c: &Option<Cell>) -> Value {
    c.as_ref().map_or(Value::Null, |c| json!(c.encode()))
}

fn cell_from(v: &Value) -> Option<Cell> {
    let nums: Vec<u64> = v.as_array()?.iter().filter_map(Value::as_u64).collect();
    Cell::decode(&nums)
}

fn size_json(s: &Option<Size>) -> Value {
    s.map_or(Value::Null, |(w, h)| json!([w, h]))
}

fn size_from(v: &Value) -> Option<Size> {
    Some((v[0].as_u64()? as u32, v[1].as_u64()? as u32))
}

impl State {
    fn to_json(&self) -> Value {
        match self {
            State::Added { attic } => json!({ "added": attic }),
            State::Removed { attic, cell, size } => json!({ "removed": attic, "cell": cell_json(cell), "size": size_json(size) }),
            State::Layout { cells, size } => json!({
                "cells": cells.iter().map(|(id, b, a)| json!([id, cell_json(b), cell_json(a)])).collect::<Vec<_>>(),
                "size": [size_json(&size.0), size_json(&size.1)],
            }),
            State::Version { undo, redo } => json!({ "version": undo, "redo": redo }),
            State::Ws(m) => json!({ "ws_move": m.to_json() }),
        }
    }

    fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str| v[k].as_str().map(str::to_string);
        if let Some(o) = v.as_object() {
            if let Some(m) = o.get("ws_move") {
                return crate::tilews::Moved::from_json(m).map(State::Ws);
            }
            if o.contains_key("added") {
                return Some(State::Added { attic: s("added") });
            }
            if o.contains_key("removed") {
                return Some(State::Removed { attic: s("removed"), cell: cell_from(&v["cell"]), size: size_from(&v["size"]) });
            }
            if let Some(cells) = v["cells"].as_array() {
                let cells = cells.iter().filter_map(|c| Some((c[0].as_str()?.to_string(), cell_from(&c[1]), cell_from(&c[2])))).collect();
                return Some(State::Layout { cells, size: (size_from(&v["size"][0]), size_from(&v["size"][1])) });
            }
            if let Some(undo) = v["version"].as_u64() {
                return Some(State::Version { undo, redo: v["redo"].as_u64() });
            }
        }
        None
    }

    /// Whether an undo can do anything with it.
    fn undoable(&self) -> bool {
        match self {
            State::Added { .. } | State::Version { .. } | State::Ws(_) => true,
            State::Removed { attic, .. } => attic.is_some(),
            State::Layout { cells, size } => !cells.is_empty() || size.0 != size.1,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Event {
    pub seq: u64,
    pub at: u64,
    pub tile: String,
    pub title: String,
    pub kind: Kind,
    pub who: Who,
    /// The words of the user's prompt the agent was answering.
    pub prompt: Option<String>,
    /// The agent's tool call (the activity ledger's entry).
    pub call: Option<String>,
    pub state: State,
    pub undone: bool,
}

impl Event {
    pub(crate) fn new(tile: &str, title: &str, kind: Kind, who: Who, state: State) -> Self {
        Event { seq: 0, at: crate::keep::now_secs(), tile: tile.to_string(), title: title.to_string(), kind, who, prompt: None, call: None, state, undone: false }
    }

    fn to_json(&self) -> Value {
        let mut v = json!({
            "seq": self.seq, "at": self.at, "tile": self.tile, "title": self.title, "kind": self.kind.name(),
            "who": if self.who == Who::User { "user" } else { "agent" }, "state": self.state.to_json(),
        });
        if let Some(p) = &self.prompt {
            v["prompt"] = json!(p);
        }
        if let Some(c) = &self.call {
            v["call"] = json!(c);
        }
        if self.undone {
            v["undone"] = json!(true);
        }
        v
    }

    fn from_json(v: &Value) -> Option<Self> {
        Some(Event {
            seq: v["seq"].as_u64()?,
            at: v["at"].as_u64()?,
            tile: v["tile"].as_str()?.to_string(),
            title: v["title"].as_str().unwrap_or_default().to_string(),
            kind: Kind::parse(v["kind"].as_str()?)?,
            who: if v["who"].as_str() == Some("user") { Who::User } else { Who::Agent },
            prompt: v["prompt"].as_str().map(str::to_string),
            call: v["call"].as_str().map(str::to_string),
            state: State::from_json(&v["state"])?,
            undone: v["undone"].as_bool().unwrap_or(false),
        })
    }

    /// The undo can run now (not undone, and its state allows it).
    pub(crate) fn can_undo(&self) -> bool {
        !self.undone && self.state.undoable()
    }
}

/// One workspace's journal, read into memory.
pub(crate) struct Journal {
    path: PathBuf,
    /// Oldest first.
    pub events: Vec<Event>,
    /// Undone events a redo can bring back, the next one last.
    pub redo: Vec<u64>,
    /// Lines in the file (compaction runs when they are far more than the events).
    lines: usize,
}

impl Journal {
    /// Reads the journal at `path` (an empty one when there is none) and prunes it as of `now`.
    pub(crate) fn open(path: PathBuf, now: u64) -> Self {
        // Bytes, lossy: a stick pulled mid-write can leave a cut line (or a cut character); the lines
        // before it stay, and the cut one is closed so the next record starts on its own line.
        let bytes = std::fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        if bytes.last().is_some_and(|b| *b != 10) {
            let _ = std::fs::OpenOptions::new().append(true).open(&path).and_then(|mut f| f.write_all(&[10]));
        }
        let mut j = Journal { path, events: Vec::new(), redo: Vec::new(), lines: 0 };
        for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            j.lines += 1;
            j.apply(&v);
        }
        if !j.prune(now) && j.lines > 2 * CAP + 50 {
            j.compact();
        }
        j
    }

    fn apply(&mut self, v: &Value) {
        let seq = v["seq"].as_u64().unwrap_or(0);
        match v["op"].as_str() {
            None => {
                if let Some(e) = Event::from_json(v) {
                    self.redo.clear();
                    self.events.retain(|x| x.seq != e.seq);
                    self.events.push(e);
                }
            }
            Some("undo") => {
                let state = State::from_json(&v["state"]);
                if let Some(e) = self.events.iter_mut().find(|e| e.seq == seq) {
                    e.undone = true;
                    if let Some(s) = state {
                        e.state = s;
                    }
                    self.redo.retain(|s| *s != seq);
                    self.redo.push(seq);
                }
            }
            Some("redo") => {
                let state = State::from_json(&v["state"]);
                if let Some(e) = self.events.iter_mut().find(|e| e.seq == seq) {
                    e.undone = false;
                    if let Some(s) = state {
                        e.state = s;
                    }
                }
                self.redo.retain(|s| *s != seq);
            }
            Some("link") => {
                if let Some(e) = self.events.iter_mut().find(|e| e.seq == seq) {
                    e.call = v["call"].as_str().map(str::to_string);
                    e.who = Who::Agent;
                }
            }
            Some("redo_stack") => {
                self.redo = v["seqs"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
            }
            Some(_) => {}
        }
    }

    fn write_line(&mut self, v: &Value) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let ok = std::fs::OpenOptions::new().create(true).append(true).open(&self.path).and_then(|mut f| writeln!(f, "{v}"));
        if ok.is_err() {
            log::warn!("[tilehist] could not write {}", self.path.display());
        }
        self.lines += 1;
    }

    /// Applies a record and appends it.
    fn record(&mut self, v: Value) {
        self.apply(&v);
        self.write_line(&v);
    }

    /// Appends a new event (its seq is the next one) and clears the redo stack. Returns its seq.
    pub(crate) fn push(&mut self, mut e: Event) -> u64 {
        e.seq = self.events.last().map_or(1, |l| l.seq + 1);
        e.undone = false;
        let seq = e.seq;
        let now = e.at;
        self.record(e.to_json());
        if (self.events.len() > CAP || self.lines > 2 * CAP + 50) && !self.prune(now) {
            self.compact();
        }
        seq
    }

    pub(crate) fn get(&self, seq: u64) -> Option<&Event> {
        self.events.iter().find(|e| e.seq == seq)
    }

    /// The event Ctrl+Z undoes: the newest one that can be undone.
    /// The newest event with state `state` that is not undone.
    pub(crate) fn standing(&self, state: &State) -> Option<u64> {
        self.events.iter().rev().find(|e| !e.undone && e.state == *state).map(|e| e.seq)
    }

    pub(crate) fn next_undo(&self) -> Option<u64> {
        self.events.iter().rev().find(|e| e.can_undo()).map(|e| e.seq)
    }

    /// The event Ctrl+Shift+Z redoes: the last one undone (while no new event came after it).
    pub(crate) fn next_redo(&self) -> Option<u64> {
        self.redo.last().copied()
    }

    pub(crate) fn redoable(&self, seq: u64) -> bool {
        self.redo.contains(&seq)
    }

    /// Event `seq` was undone; `state` is what it holds now.
    pub(crate) fn undone(&mut self, seq: u64, state: State) {
        self.record(json!({ "op": "undo", "seq": seq, "state": state.to_json(), "at": crate::keep::now_secs() }));
    }

    /// Event `seq` was redone; `state` is what it holds now.
    pub(crate) fn redone(&mut self, seq: u64, state: State) {
        self.record(json!({ "op": "redo", "seq": seq, "state": state.to_json(), "at": crate::keep::now_secs() }));
    }

    /// Event `seq` was the agent's tool call `call`.
    pub(crate) fn link(&mut self, seq: u64, call: &str) {
        self.record(json!({ "op": "link", "seq": seq, "call": call }));
    }

    /// Drops events older than KEEP_DAYS and the oldest past CAP. True when any went.
    fn prune(&mut self, now: u64) -> bool {
        let before = self.events.len();
        let oldest = now.saturating_sub(KEEP_DAYS * 86_400);
        self.events.retain(|e| e.at >= oldest);
        if self.events.len() > CAP {
            let cut = self.events.len() - CAP;
            self.events.drain(..cut);
        }
        let kept: HashSet<u64> = self.events.iter().map(|e| e.seq).collect();
        self.redo.retain(|s| kept.contains(s));
        let pruned = self.events.len() != before;
        if pruned {
            self.compact();
        }
        pruned
    }

    /// Writes the journal again: its events as they stand, then the redo stack.
    fn compact(&mut self) {
        let mut text = String::new();
        for e in &self.events {
            text.push_str(&e.to_json().to_string());
            text.push('\n');
        }
        text.push_str(&json!({ "op": "redo_stack", "seqs": self.redo }).to_string());
        text.push('\n');
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = self.path.with_extension("jsonl.tmp");
        if let Err(e) = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &self.path)) {
            log::warn!("[tilehist] could not compact {}: {e}", self.path.display());
        }
        self.lines = self.events.len() + 1;
    }

    /// The rows of the history view, newest first.
    pub(crate) fn rows(&self, now: u64) -> Vec<Row> {
        let cursor = self.events.iter().rev().find(|e| !e.undone).map(|e| e.seq);
        self.events
            .iter()
            .rev()
            .map(|e| Row {
                seq: e.seq,
                kind: e.kind,
                who: e.who,
                title: if e.title.is_empty() { e.tile.clone() } else { e.title.clone() },
                prompt: e.prompt.clone(),
                ago: ago(now.saturating_sub(e.at)),
                undone: e.undone,
                redoable: e.undone && self.redoable(e.seq),
                can_undo: e.can_undo(),
                cursor: cursor == Some(e.seq),
            })
            .collect()
    }
}

/// A row of the history view.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Row {
    pub seq: u64,
    pub kind: Kind,
    pub who: Who,
    pub title: String,
    pub prompt: Option<String>,
    pub ago: String,
    pub undone: bool,
    pub redoable: bool,
    pub can_undo: bool,
    /// The newest event that stands: where Ctrl+Z acts.
    pub cursor: bool,
}

/// "NOW", "5 MIN", "3 H", "2 D".
fn ago(secs: u64) -> String {
    if secs < 60 {
        i18n::t("th_now").to_string()
    } else {
        crate::info::span(secs)
    }
}

/// The journal file of workspace `ws` in `dir` ("" is the desktop without a workspace).
pub(crate) fn file_for(dir: &Path, ws: &str) -> PathBuf {
    let name: String = ws.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    dir.join(format!("{}.jsonl", if name.is_empty() { "_desktop" } else { &name }))
}

/// The version os-mcp gives the next entry of a tile's history (history.rs `push`): one past the newest.
pub(crate) fn next_version(artifacts: &Path, id: &str) -> u64 {
    std::fs::read_dir(artifacts.join(id).join("history"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json")?.parse::<u64>().ok())
        .max()
        .map_or(1, |n| n + 1)
}

/// Whether a tool call that changed a tile only restyled it (a tile_patch whose ops touch only style roots).
pub(crate) fn is_restyle(tool: &str, input: &Value) -> bool {
    if tool.trim().trim_start_matches("os_") != "tile_patch" || input.get("from").is_some() {
        return false;
    }
    let ops = input["ops"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    !ops.is_empty()
        && ops.iter().all(|op| {
            let path = op["path"].as_str().unwrap_or("");
            let root = path.trim_start_matches('/').split(['/', '.', '[']).next().unwrap_or("");
            STYLE_ROOTS.contains(&root)
        })
}

/// What a layout event changed: the cells that differ between `before` and `after`, sorted by tile.
pub(crate) fn cell_diff(before: &HashMap<String, Cell>, after: &HashMap<String, Cell>) -> Vec<(String, Option<Cell>, Option<Cell>)> {
    let mut ids: Vec<&String> = before.keys().chain(after.keys()).collect();
    ids.sort();
    ids.dedup();
    ids.into_iter().filter(|id| before.get(*id) != after.get(*id)).map(|id| (id.clone(), before.get(id).copied(), after.get(id).copied())).collect()
}

/// Puts a layout event's cells and size on one side (`undo`: before, else after) into `cells` and `sizes`.
pub(crate) fn apply_layout(state: &State, tile: &str, undo: bool, cells: &mut HashMap<String, Cell>, sizes: &mut HashMap<String, Size>) {
    let State::Layout { cells: changed, size } = state else { return };
    for (id, b, a) in changed {
        match if undo { b } else { a } {
            Some(c) => {
                cells.insert(id.clone(), *c);
            }
            None => {
                cells.remove(id);
            }
        }
    }
    match if undo { size.0 } else { size.1 } {
        Some(s) => {
            sizes.insert(tile.to_string(), s);
        }
        None => {
            sizes.remove(tile);
        }
    }
}

/// The journals of every workspace, opened as they are needed.
pub(crate) struct Hist {
    dir: PathBuf,
    open: HashMap<String, Journal>,
    /// Bumped on every change (the bar redraws its history panel).
    pub rev: u64,
    /// The user dropped a widget from the catalog (the tile that appears next is the user's).
    pub user_add: Option<Instant>,
    /// Tiles the history itself brought back: their arrival is not a new add.
    expect: HashSet<String>,
    /// The layout before a hand-made change (move, resize, swap).
    mark: Option<Mark>,
}

/// A workspace's cells and a tile's hand-set size before a layout change.
pub(crate) struct Mark {
    ws: String,
    tile: String,
    cells: HashMap<String, Cell>,
    size: Option<Size>,
}

impl Hist {
    pub(crate) fn new() -> Self {
        Self::at(crate::onboard::state_dir().join("tile-history"))
    }

    pub(crate) fn at(dir: PathBuf) -> Self {
        Hist { dir, open: HashMap::new(), rev: 0, user_add: None, expect: HashSet::new(), mark: None }
    }

    /// A layout change that moved nothing: no event.
    pub(crate) fn mark_clear(&mut self) {
        self.mark = None;
    }

    pub(crate) fn journal(&mut self, ws: &str) -> &mut Journal {
        let dir = self.dir.clone();
        self.open.entry(ws.to_string()).or_insert_with(|| Journal::open(file_for(&dir, ws), crate::keep::now_secs()))
    }

    /// Every workspace that has a journal on disk (and those open).
    fn known(&self) -> Vec<String> {
        let mut out: Vec<String> = self.open.keys().cloned().collect();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(ws) = name.strip_suffix(".jsonl") {
                let ws = if ws == "_desktop" { String::new() } else { ws.to_string() };
                if !out.contains(&ws) {
                    out.push(ws);
                }
            }
        }
        out
    }

    /// The event of the agent's tool call `call`: its workspace and seq.
    pub(crate) fn find_call(&mut self, call: &str) -> Option<(String, u64)> {
        for ws in self.known() {
            if let Some(e) = self.journal(&ws).events.iter().rev().find(|e| e.call.as_deref() == Some(call)) {
                return Some((ws, e.seq));
            }
        }
        None
    }

    /// A recent add of tile `id` on any open journal (the tile arrived and the ledger names it, or the other way round).
    fn recent_add(&mut self, ws: &str, id: &str, now: u64) -> Option<u64> {
        self.journal(ws).events.iter().rev().find(|e| e.tile == id && matches!(e.kind, Kind::Add | Kind::Import) && now.saturating_sub(e.at) <= FRESH_SECS).map(|e| e.seq)
    }

    fn push(&mut self, ws: &str, e: Event) -> u64 {
        self.rev += 1;
        self.journal(ws).push(e)
    }
}

/// The first `n` characters of one line.
fn short(s: &str, n: usize) -> String {
    let line = s.lines().next().unwrap_or("").trim();
    match line.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line.to_string(),
    }
}

/// The result of an undo or a redo, for the caption.
enum Done {
    /// It ran: the event's new state (None: the ledger's undo settles it).
    Ran(Option<State>),
    Failed(String),
}

impl Shell {
    /// The workspace whose journal a tile's events go to: its own, else the one on screen.
    pub(crate) fn hist_ws_of(&self, id: &str) -> String {
        self.tile_ws(id).unwrap_or_else(|| self.ws_key())
    }

    fn hist_title(&self, id: &str) -> String {
        self.canvas.views.get(id).map(|v| v.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| id.to_string())
    }

    /// The agent or the composer is at work (a tile that appears now is the agent's).
    fn hist_agent_busy(&self) -> bool {
        matches!(self.state, crate::AgentState::Thinking | crate::AgentState::Permission) || self.ws.defs.iter().any(|d| self.composer.busy_with(&d.name))
    }

    /// Before a hand-made layout change of tile `id` on the workspace on screen.
    pub(crate) fn hist_mark(&mut self, id: &str) {
        let ws = self.ws_key();
        let cells = self.canvas.cells.get(&ws).cloned().unwrap_or_default();
        let size = self.canvas.user_sizes.get(id).copied();
        self.hist.mark = Some(Mark { ws, tile: id.to_string(), cells, size });
    }

    /// After it: the layout pass settles what the change moved, and what changed is one event.
    pub(crate) fn hist_moved(&mut self) {
        let Some(m) = self.hist.mark.take() else { return };
        if m.ws != self.ws_key() {
            return;
        }
        let order = self.canvas.order.clone();
        let shown = self.ws_shown(&order);
        self.lay_out(&shown, self.desk.layout.rows.max(1));
        let after = self.canvas.cells.get(&m.ws).cloned().unwrap_or_default();
        let size = (m.size, self.canvas.user_sizes.get(&m.tile).copied());
        let state = State::Layout { cells: cell_diff(&m.cells, &after), size };
        if !state.undoable() {
            return;
        }
        let title = self.hist_title(&m.tile);
        self.hist.push(&m.ws, Event::new(&m.tile, &title, Kind::Layout, Who::User, state));
    }

    /// The user moved a tile to another workspace (tilews.rs): an event of the workspace it left.
    pub(crate) fn hist_ws_moved(&mut self, m: &crate::tilews::Moved) {
        let title = self.hist_title(&m.tile);
        self.hist.push(&m.from, Event::new(&m.tile, &title, Kind::Layout, Who::User, State::Ws(m.clone())));
    }

    /// The history event of move `m` while it stands (not undone).
    pub(crate) fn hist_ws_event(&mut self, m: &crate::tilews::Moved) -> Option<u64> {
        self.hist.journal(&m.from).standing(&State::Ws(m.clone()))
    }

    /// The user removes a tile (to the attic); returns its attic entry.
    pub(crate) fn hist_remove(&mut self, id: &str) -> Option<PathBuf> {
        let ws = self.hist_ws_of(id);
        let title = self.hist_title(id);
        let cell = self.canvas.cells.get(&ws).and_then(|c| c.get(id)).copied();
        let size = self.canvas.user_sizes.get(id).copied();
        let entry = self.canvas.retire(id, "removed from the desktop by the user");
        let attic = entry.as_ref().map(|p| p.to_string_lossy().into_owned());
        self.hist.push(&ws, Event::new(id, &title, Kind::Remove, Who::User, State::Removed { attic, cell, size }));
        entry
    }

    /// A tile appeared on the desktop (not the first scan). A new one (created moments ago) is an add:
    /// the user's from the catalog, an import, or the agent's.
    pub(crate) fn hist_appeared(&mut self, id: &str) {
        if self.hist.expect.remove(id) {
            return;
        }
        let Some(view) = self.canvas.views.get(id) else { return };
        let now = crate::keep::now_secs();
        let created = &view.provenance["created"];
        let at = created["at"].as_u64().unwrap_or(view.updated);
        if now.saturating_sub(at) > FRESH_SECS {
            return;
        }
        let ws = self.hist_ws_of(id);
        if self.hist.recent_add(&ws, id, now).is_some() {
            return;
        }
        let import = created["kind"].as_str() == Some("import");
        let by_user = self.hist.user_add.map_or(false, |t| t.elapsed() < USER_ADD);
        if by_user {
            self.hist.user_add = None;
        }
        // Not the user's drop and the agent at work: the agent's (its tool call links it, ledger.rs).
        let who = if by_user || !self.hist_agent_busy() { Who::User } else { Who::Agent };
        let mut e = Event::new(id, &view.title, if import { Kind::Import } else { Kind::Add }, who, State::Added { attic: None });
        if who == Who::Agent {
            e.prompt = created["prompt"].as_str().map(|p| short(p, PROMPT_MAX));
        }
        self.hist.push(&ws, e);
    }

    /// An activity ledger entry of the agent's (ledger.rs): a tile it made, changed or removed.
    pub(crate) fn hist_from_ledger(&mut self, e: &crate::ledger::Entry, tool: &str, input: &Value) {
        use crate::ledger::{Act, Undo};
        let prompt = self.turn.prompt().map(|p| short(p, PROMPT_MAX));
        let now = crate::keep::now_secs();
        match (&e.act, &e.undo) {
            (Act::TileCreated, Undo::Retire { id }) => {
                let ws = self.hist_ws_of(id);
                if let Some(seq) = self.hist.recent_add(&ws, id, now) {
                    // The tile arrived before the call finished.
                    let j = self.hist.journal(&ws);
                    if j.get(seq).map_or(false, |x| x.call.is_none()) {
                        j.link(seq, &e.call);
                    }
                    self.hist.rev += 1;
                    return;
                }
                let mut ev = Event::new(id, &e.target, Kind::Add, Who::Agent, State::Added { attic: None });
                (ev.prompt, ev.call) = (prompt, Some(e.call.clone()));
                self.hist.push(&ws, ev);
            }
            (Act::TileUpdated, Undo::Version { id, version }) => {
                let ws = self.hist_ws_of(id);
                let kind = if is_restyle(tool, input) { Kind::Restyle } else { Kind::Edit };
                let mut ev = Event::new(id, &e.target, kind, Who::Agent, State::Version { undo: *version, redo: None });
                (ev.prompt, ev.call) = (prompt, Some(e.call.clone()));
                self.hist.push(&ws, ev);
            }
            (Act::TileRemoved, Undo::Restore { path }) => {
                let id = e.target.clone();
                let ws = self.hist_ws_of(&id);
                let title = self.hist_title(&id);
                let cell = self.canvas.cells.get(&ws).and_then(|c| c.get(&id)).copied();
                let size = self.canvas.user_sizes.get(&id).copied();
                let attic = crate::attic::latest_for(Path::new(path)).map(|p| p.to_string_lossy().into_owned());
                let mut ev = Event::new(&id, &title, Kind::Remove, Who::Agent, State::Removed { attic, cell, size });
                (ev.prompt, ev.call) = (prompt, Some(e.call.clone()));
                self.hist.push(&ws, ev);
            }
            _ => {}
        }
    }

    /// The ledger is about to undo call `call`: the history event it made, and the history version the
    /// revert will push (where a redo goes back to).
    pub(crate) fn hist_ledger_prepare(&mut self, call: &str) -> Option<(String, u64, u64)> {
        let (ws, seq) = self.hist.find_call(call)?;
        let e = self.hist.journal(&ws).get(seq)?.clone();
        (!e.undone).then(|| (ws, seq, next_version(&crate::artifacts_dir(), &e.tile)))
    }

    /// The ledger undid it: the history event is undone too.
    pub(crate) fn hist_ledger_settle(&mut self, (ws, seq, next): (String, u64, u64)) {
        let Some(e) = self.hist.journal(&ws).get(seq).cloned() else { return };
        let state = match e.state {
            State::Added { .. } => State::Added { attic: crate::attic::latest_for(&crate::artifacts_dir().join(&e.tile)).map(|p| p.to_string_lossy().into_owned()) },
            State::Removed { cell, size, .. } => {
                self.hist_put_back(&ws, &e.tile, cell, size);
                State::Removed { attic: None, cell, size }
            }
            State::Version { undo, .. } => State::Version { undo, redo: Some(next) },
            s => s,
        };
        self.hist.journal(&ws).undone(seq, state);
        self.hist.rev += 1;
    }

    /// A tile coming back from the attic gets its cell and hand-set size again (the scan adds it).
    fn hist_put_back(&mut self, ws: &str, id: &str, cell: Option<Cell>, size: Option<Size>) {
        if let Some(c) = cell {
            self.canvas.cells.entry(ws.to_string()).or_default().insert(id.to_string(), c);
        }
        if let Some(s) = size {
            self.canvas.user_sizes.insert(id.to_string(), s);
        }
        self.canvas.save_layout();
        self.hist.expect.insert(id.to_string());
        self.canvas.scan_soon();
    }

    /// Ctrl+Z, or a row's undo key: undoes event `seq` of workspace `ws` (None: the newest that stands).
    pub(crate) fn hist_undo(&mut self, ws: &str, seq: Option<u64>) -> bool {
        let Some(seq) = seq.or_else(|| self.hist.journal(ws).next_undo()) else {
            self.show_caption(i18n::t("th_nothing_undo"), "", false, 1.5);
            return false;
        };
        let Some(e) = self.hist.journal(ws).get(seq).cloned().filter(Event::can_undo) else { return false };
        // An agent call still standing in today's ledger is undone there (both show it undone).
        if let Some(call) = e.call.as_deref() {
            if self.ledger.today.iter().any(|x| x.call == call && !x.undone && x.undo != crate::ledger::Undo::None) {
                self.ledger_undo(call);
                let done = self.hist.journal(ws).get(seq).map_or(false, |x| x.undone);
                self.hist_caption(&e, done, true);
                return done;
            }
        }
        let artifacts = crate::artifacts_dir();
        let outcome = match &e.state {
            State::Added { .. } => match self.canvas.retire(&e.tile, "undone from the tile history") {
                Some(p) => Done::Ran(Some(State::Added { attic: Some(p.to_string_lossy().into_owned()) })),
                None => Done::Failed(i18n::t("th_gone").to_string()),
            },
            State::Removed { attic: Some(a), cell, size } => match crate::attic::restore(Path::new(a)) {
                Ok(_) => {
                    self.hist_put_back(ws, &e.tile, *cell, *size);
                    Done::Ran(Some(State::Removed { attic: None, cell: *cell, size: *size }))
                }
                Err(err) => Done::Failed(err.to_string()),
            },
            State::Layout { .. } => {
                self.hist_layout(ws, &e, true);
                Done::Ran(Some(e.state.clone()))
            }
            State::Version { undo, .. } => {
                let next = next_version(&artifacts, &e.tile);
                crate::ledger::revert_tile(&e.tile, *undo);
                Done::Ran(Some(State::Version { undo: *undo, redo: Some(next) }))
            }
            State::Ws(m) => match self.unmove_tile(m) {
                Ok(()) => Done::Ran(Some(e.state.clone())),
                Err(err) => Done::Failed(err),
            },
            State::Removed { attic: None, .. } => Done::Failed(i18n::t("th_gone").to_string()),
        };
        self.hist_finish(ws, &e, outcome, true)
    }

    /// Ctrl+Shift+Z, or a row's redo key: redoes event `seq` (None: the last undone).
    pub(crate) fn hist_redo(&mut self, ws: &str, seq: Option<u64>) -> bool {
        let Some(seq) = seq.or_else(|| self.hist.journal(ws).next_redo()) else {
            self.show_caption(i18n::t("th_nothing_redo"), "", false, 1.5);
            return false;
        };
        let j = self.hist.journal(ws);
        let Some(e) = j.get(seq).cloned().filter(|e| e.undone && j.redoable(seq)) else { return false };
        let outcome = match &e.state {
            State::Added { attic: Some(a) } => match crate::attic::restore(Path::new(a)) {
                Ok(_) => {
                    self.hist.expect.insert(e.tile.clone());
                    self.canvas.scan_soon();
                    Done::Ran(Some(State::Added { attic: None }))
                }
                Err(err) => Done::Failed(err.to_string()),
            },
            State::Removed { .. } => {
                let cell = self.canvas.cells.get(ws).and_then(|c| c.get(&e.tile)).copied();
                let size = self.canvas.user_sizes.get(&e.tile).copied();
                match self.canvas.retire(&e.tile, "removed again from the tile history") {
                    Some(p) => Done::Ran(Some(State::Removed { attic: Some(p.to_string_lossy().into_owned()), cell, size })),
                    None => Done::Failed(i18n::t("th_gone").to_string()),
                }
            }
            State::Layout { .. } => {
                self.hist_layout(ws, &e, false);
                Done::Ran(Some(e.state.clone()))
            }
            State::Version { redo: Some(r), .. } => {
                let next = next_version(&crate::artifacts_dir(), &e.tile);
                crate::ledger::revert_tile(&e.tile, *r);
                Done::Ran(Some(State::Version { undo: next, redo: None }))
            }
            State::Ws(m) => match self.remove_tile_again(m) {
                Ok(()) => Done::Ran(Some(e.state.clone())),
                Err(err) => Done::Failed(err),
            },
            _ => Done::Failed(i18n::t("th_gone").to_string()),
        };
        self.hist_finish(ws, &e, outcome, false)
    }

    fn hist_layout(&mut self, ws: &str, e: &Event, undo: bool) {
        let cells = self.canvas.cells.entry(ws.to_string()).or_default();
        apply_layout(&e.state, &e.tile, undo, cells, &mut self.canvas.user_sizes);
        self.canvas.save_layout();
    }

    fn hist_finish(&mut self, ws: &str, e: &Event, outcome: Done, undo: bool) -> bool {
        let ran = match outcome {
            Done::Ran(Some(state)) => {
                let j = self.hist.journal(ws);
                if undo {
                    j.undone(e.seq, state);
                } else {
                    j.redone(e.seq, state);
                }
                true
            }
            Done::Ran(None) => true,
            Done::Failed(why) => {
                log::warn!("[tilehist] {} {} {}: {why}", if undo { "undo" } else { "redo" }, e.kind.name(), e.tile);
                self.show_caption(i18n::t(if undo { "th_not_undone" } else { "th_not_redone" }), &why, true, 4.0);
                return false;
            }
        };
        self.hist.rev += 1;
        self.hist_caption(e, ran, undo);
        ran
    }

    fn hist_caption(&mut self, e: &Event, ran: bool, undo: bool) {
        if ran {
            let label = i18n::t(if undo { "act_undone" } else { "th_redone" });
            self.show_caption(label, &format!("{} {}", e.kind.label(), e.title), false, 2.0);
        }
    }

    /// The history view's rows of workspace `ws`, newest first.
    pub(crate) fn hist_rows(&mut self, ws: &str) -> Vec<Row> {
        self.hist.journal(ws).rows(crate::keep::now_secs())
    }

    /// Whether Ctrl+Z / Ctrl+Shift+Z have anything on workspace `ws`.
    pub(crate) fn hist_can(&mut self, ws: &str) -> (bool, bool) {
        let j = self.hist.journal(ws);
        (j.next_undo().is_some(), j.next_redo().is_some())
    }

    /// Opens the history view of workspace `ws` (the bar's dropdown under its tab).
    pub(crate) fn open_history(&mut self, ws: &str) {
        let Some(d) = self.ws.by_name(ws) else { return };
        self.desk.menu = None;
        self.open_bar_module(crate::topbar::Module::History(d.index));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tilehist-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn ev(tile: &str, kind: Kind, state: State) -> Event {
        Event::new(tile, tile, kind, Who::User, state)
    }

    fn cell(col: u32, row: u32) -> Cell {
        Cell { col, row, w: 2, h: 1, asked: (2, 1) }
    }

    fn moved() -> crate::tilews::Moved {
        crate::tilews::Moved { tile: "t".into(), from: "work".into(), to: "focus".into(), field: None, from_cell: Some(cell(1, 2)), to_cell: None, landed: cell(0, 3) }
    }

    #[test]
    fn a_move_to_another_workspace_is_the_next_undo_where_it_left() {
        let dir = tmp("wsmove");
        let mut j = Journal::open(file_for(&dir, "work"), 1_000);
        j.push(ev("a", Kind::Layout, State::Layout { cells: vec![("a".into(), Some(cell(0, 0)), Some(cell(2, 0)))], size: (None, None) }));
        let m = j.push(ev("t", Kind::Layout, State::Ws(moved())));
        assert!(j.get(m).unwrap().can_undo());
        assert_eq!(j.next_undo(), Some(m), "Ctrl+Z takes the move first");
        // The notice's Undo finds the same event, so both undos settle one event.
        assert_eq!(j.standing(&State::Ws(moved())), Some(m));
        j.undone(m, State::Ws(moved()));
        assert_eq!(j.standing(&State::Ws(moved())), None, "undone: the notice's Undo has nothing left to do");
        assert_eq!(j.next_redo(), Some(m));
        assert_ne!(j.next_undo(), Some(m));
        // Read back from the file as it was.
        let r = Journal::open(file_for(&dir, "work"), 1_000);
        assert_eq!(r.get(m).unwrap().state, State::Ws(moved()));
        assert!(r.get(m).unwrap().undone);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn events_append_and_read_back() {
        let dir = tmp("append");
        let path = file_for(&dir, "work");
        let mut j = Journal::open(path.clone(), 1_000);
        let a = j.push(ev("a", Kind::Add, State::Added { attic: None }));
        let mut b = ev("b", Kind::Edit, State::Version { undo: 3, redo: None });
        b.who = Who::Agent;
        b.prompt = Some("make it blue".into());
        let b_seq = j.push(b);
        assert_eq!((a, b_seq), (1, 2));
        j.undone(b_seq, State::Version { undo: 3, redo: Some(5) });
        j.link(a, "call-1");
        let r = Journal::open(path, 1_000);
        assert_eq!(r.events, j.events);
        assert_eq!(r.redo, vec![2]);
        assert_eq!(r.get(1).unwrap().call.as_deref(), Some("call-1"));
        assert_eq!(r.get(1).unwrap().who, Who::Agent, "a linked event is the agent's");
        assert_eq!(r.get(2).unwrap().state, State::Version { undo: 3, redo: Some(5) });
        assert!(r.get(2).unwrap().undone);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_state_round_trips() {
        for s in [
            State::Added { attic: None },
            State::Added { attic: Some("/h/attic/1-a".into()) },
            State::Removed { attic: Some("/h/attic/2-b".into()), cell: Some(cell(2, 1)), size: Some((3, 2)) },
            State::Removed { attic: None, cell: None, size: None },
            State::Layout { cells: vec![("a".into(), Some(cell(0, 0)), Some(cell(2, 0))), ("n".into(), None, Some(cell(0, 1)))], size: (None, Some((2, 2))) },
            State::Version { undo: 4, redo: None },
            State::Version { undo: 4, redo: Some(9) },
            State::Ws(moved()),
            State::Ws(crate::tilews::Moved { field: Some("work".into()), from_cell: None, to_cell: Some(cell(4, 4)), ..moved() }),
        ] {
            assert_eq!(State::from_json(&s.to_json()), Some(s));
        }
    }

    #[test]
    fn a_cut_last_line_is_skipped_and_the_next_record_survives() {
        let dir = tmp("cut");
        let path = file_for(&dir, "");
        let mut j = Journal::open(path.clone(), 0);
        let mut e = ev("a", Kind::Add, State::Added { attic: None });
        e.at = 10_000_000;
        j.push(e);
        // Power loss: half a record, no newline.
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"{\"seq\":2,\"tile\":\"b\",\"ki").unwrap();
        drop(f);
        let mut j = Journal::open(path.clone(), 10_000_000);
        assert_eq!(j.events.len(), 1);
        let mut e = ev("c", Kind::Add, State::Added { attic: None });
        e.at = 10_000_001;
        j.push(e);
        let r = Journal::open(path, 10_000_000);
        assert_eq!(r.events.iter().map(|e| e.tile.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_journal_is_capped_and_old_events_are_pruned() {
        let dir = tmp("cap");
        let path = file_for(&dir, "");
        assert!(path.ends_with("_desktop.jsonl"));
        let mut j = Journal::open(path.clone(), 0);
        for i in 0..(CAP + 30) {
            let mut e = ev(&format!("t{i}"), Kind::Add, State::Added { attic: None });
            e.at = 10_000_000 + i as u64;
            j.push(e);
        }
        assert_eq!(j.events.len(), CAP);
        assert_eq!(j.events[0].tile, "t30", "the oldest went first");
        let lines = std::fs::read_to_string(&path).unwrap().lines().count();
        assert!(lines <= 2 * CAP + 51, "the file was compacted ({lines} lines)");
        let r = Journal::open(path.clone(), 10_000_000);
        assert_eq!(r.events.len(), CAP);
        assert_eq!(r.events.last().unwrap().seq, (CAP + 30) as u64, "seqs go on after a compaction");
        // A month later everything older than KEEP_DAYS is gone, also from the file.
        let later = 10_000_000 + KEEP_DAYS * 86_400 + 100;
        let r = Journal::open(path.clone(), later);
        assert!(r.events.iter().all(|e| e.at + KEEP_DAYS * 86_400 >= later));
        assert_eq!(r.events.len(), 130, "the events of the window's last 130 s stay");
        assert_eq!(Journal::open(path, later).events, r.events);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_event_clears_the_redo_stack() {
        let dir = tmp("redo");
        let path = file_for(&dir, "work");
        let mut j = Journal::open(path.clone(), 0);
        let a = j.push(ev("a", Kind::Add, State::Added { attic: None }));
        let b = j.push(ev("b", Kind::Add, State::Added { attic: None }));
        assert_eq!(j.next_undo(), Some(b));
        j.undone(b, State::Added { attic: Some("/attic/b".into()) });
        assert_eq!(j.next_undo(), Some(a), "the next undo is the one before");
        assert_eq!(j.next_redo(), Some(b));
        j.undone(a, State::Added { attic: Some("/attic/a".into()) });
        assert_eq!(j.next_redo(), Some(a), "redo brings back the last undone first");
        j.redone(a, State::Added { attic: None });
        assert_eq!(j.next_redo(), Some(b));
        assert_eq!(j.next_undo(), Some(a));
        // A new event: b can no longer be redone (it stays undone).
        j.push(ev("c", Kind::Add, State::Added { attic: None }));
        assert_eq!(j.next_redo(), None);
        assert!(j.get(b).unwrap().undone);
        let r = Journal::open(path, 0);
        assert_eq!(r.next_redo(), None, "and so it reads back");
        let rows = r.rows(0);
        assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![3, 2, 1], "newest first");
        assert!(rows[0].cursor);
        assert!(rows[1].undone && !rows[1].redoable);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rows_mark_the_cursor_and_dim_what_redo_brings_back() {
        let mut j = Journal::open(tmp("rows").join("w.jsonl"), 0);
        let mut first = ev("a", Kind::Add, State::Added { attic: None });
        first.at = 30;
        let a = j.push(first);
        let b = j.push(ev("b", Kind::Layout, State::Layout { cells: vec![("b".into(), Some(cell(0, 0)), Some(cell(2, 0)))], size: (None, None) }));
        j.undone(b, State::Layout { cells: vec![("b".into(), Some(cell(0, 0)), Some(cell(2, 0)))], size: (None, None) });
        let rows = j.rows(100);
        assert!(rows[0].redoable && !rows[0].cursor && !rows[0].can_undo);
        assert!(rows[1].cursor && rows[1].can_undo && rows[1].seq == a);
        assert_eq!(rows[1].ago, i18n::t("span_min").replacen("{}", "1", 1));
    }

    #[test]
    fn undoing_a_layout_puts_the_cells_and_size_back_and_redo_forward() {
        let before: HashMap<String, Cell> = [("a".to_string(), cell(0, 0)), ("b".to_string(), cell(2, 0))].into();
        let after: HashMap<String, Cell> = [("a".to_string(), cell(2, 0)), ("b".to_string(), cell(0, 0)), ("c".to_string(), cell(0, 1))].into();
        let diff = cell_diff(&before, &after);
        assert_eq!(diff.len(), 3);
        let state = State::Layout { cells: diff, size: (None, Some((3, 2))) };
        let (mut cells, mut sizes) = (after.clone(), HashMap::from([("a".to_string(), (3, 2))]));
        apply_layout(&state, "a", true, &mut cells, &mut sizes);
        assert_eq!(cells, before);
        assert!(sizes.is_empty(), "the size set by hand is unset again");
        apply_layout(&state, "a", false, &mut cells, &mut sizes);
        assert_eq!(cells, after);
        assert_eq!(sizes.get("a"), Some(&(3, 2)));
        assert!(!State::Layout { cells: cell_diff(&before, &before), size: (None, None) }.undoable(), "nothing moved: no event");
    }

    #[test]
    fn what_each_kind_can_undo() {
        assert!(ev("a", Kind::Add, State::Added { attic: None }).can_undo());
        assert!(ev("a", Kind::Remove, State::Removed { attic: Some("/x".into()), cell: None, size: None }).can_undo());
        assert!(!ev("a", Kind::Remove, State::Removed { attic: None, cell: None, size: None }).can_undo(), "nothing in the attic");
        assert!(ev("a", Kind::Edit, State::Version { undo: 1, redo: None }).can_undo());
        let mut done = ev("a", Kind::Restyle, State::Version { undo: 1, redo: None });
        done.undone = true;
        assert!(!done.can_undo());
    }

    #[test]
    fn the_next_version_is_one_past_the_newest() {
        let dir = tmp("ver");
        assert_eq!(next_version(&dir, "t"), 1);
        std::fs::create_dir_all(dir.join("t/history")).unwrap();
        std::fs::write(dir.join("t/history/003.json"), "{}").unwrap();
        std::fs::write(dir.join("t/history/012.json"), "{}").unwrap();
        assert_eq!(next_version(&dir, "t"), 13);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_patch_of_style_roots_is_a_restyle() {
        assert!(is_restyle("os_tile_patch", &json!({ "id": "t", "ops": [{ "op": "replace", "path": "/plate", "value": "mint" }, { "op": "replace", "path": "tone", "value": "inverse" }] })));
        assert!(!is_restyle("os_tile_patch", &json!({ "id": "t", "ops": [{ "op": "replace", "path": "/plate", "value": "mint" }, { "op": "replace", "path": "/title", "value": "X" }] })));
        assert!(!is_restyle("os_render_ui", &json!({ "id": "t", "plate": "mint" })));
        assert!(!is_restyle("os_tile_patch", &json!({ "id": "t", "ops": [] })));
    }

    #[test]
    fn a_removed_tile_comes_back_from_the_attic() {
        // The attic is the real one under a temporary HOME-less root: discard and restore by entry path.
        let dir = tmp("attic");
        let tile = dir.join("artifacts/w");
        std::fs::create_dir_all(&tile).unwrap();
        std::fs::write(tile.join("view.json"), "{}").unwrap();
        let entry = dir.join("attic/1-w");
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::rename(&tile, entry.join("w")).unwrap();
        std::fs::write(entry.join(".attic.json"), json!({ "original": tile.to_string_lossy(), "discarded_at": 1 }).to_string()).unwrap();
        let mut j = Journal::open(dir.join("h.jsonl"), 0);
        let seq = j.push(ev("w", Kind::Remove, State::Removed { attic: Some(entry.to_string_lossy().into_owned()), cell: Some(cell(1, 0)), size: None }));
        let State::Removed { attic: Some(a), .. } = j.get(seq).unwrap().state.clone() else { panic!() };
        assert_eq!(crate::attic::restore(Path::new(&a)).unwrap(), tile);
        assert!(tile.join("view.json").exists(), "the tile is back where it was");
        assert!(!entry.exists(), "its attic entry is gone");
        j.undone(seq, State::Removed { attic: None, cell: Some(cell(1, 0)), size: None });
        assert!(!j.get(seq).unwrap().can_undo(), "undone: only a redo sends it away again");
        assert_eq!(j.next_redo(), Some(seq));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
