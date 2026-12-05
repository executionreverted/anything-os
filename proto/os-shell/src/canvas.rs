//! Artifact store and the shell's os-genui host.
//! ~/artifacts/<id>/view.json: {"id","title","size":"2x1","spec":{...}}
//! The user's layout (order, sizes and the cells tiles were dropped on) lives in ~/artifacts/.layout.json
//! and wins over the agent's.
//! Component rendering itself lives in os-genui; this file supplies what it needs from the shell.
use crate::i18n::Sentence;
use crate::menu::{Action, Item};
use crate::Shell;
use gpui::{AnyElement, AppContext, Context, Entity, Focusable, IntoElement, Window};
use os_genui::{action::Run, Change, Clock, Field, FixedMeasure, GenuiHost, ImageCache, ImageState, Lang, Lint, Look, MenuExtra, RunState, Scope, Stage, Tier};
use os_ui::input::{TextInput, TextInputEvent};
use std::cell::RefCell;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// The least time between two scans of the tile folder (a burst of writes is one scan).
const SCAN_GAP: Duration = Duration::from_millis(500);

/// Watches the tile folder and each tile's folder in it with inotify, on a thread: a file written,
/// renamed in or out, made or removed sets `dirty` and wakes the state loop. A tile folder made later is
/// watched before the wake, so a view.json written into it right after is not missed. False without
/// inotify.
#[cfg(target_os = "linux")]
fn watch_folders(root: PathBuf, dirty: Arc<AtomicBool>) -> bool {
    use std::ffi::{CString, OsStr};
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: plain inotify_init1 with no pointers.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return false;
    }
    let add = move |dir: &std::path::Path| -> i32 {
        let Ok(c) = CString::new(dir.as_os_str().as_bytes()) else { return -1 };
        let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_CREATE | libc::IN_DELETE;
        // SAFETY: a valid C string; the descriptor is this function's.
        unsafe { libc::inotify_add_watch(fd, c.as_ptr(), mask) }
    };
    let top = add(&root);
    if top < 0 {
        // SAFETY: the descriptor is ours and not used after this.
        unsafe { libc::close(fd) };
        return false;
    }
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            add(&e.path());
        }
    }
    let spawned = std::thread::Builder::new().name("tiles-watch".into()).spawn(move || {
        let head = std::mem::size_of::<libc::inotify_event>();
        let mut buf = [0u8; 4096];
        loop {
            // SAFETY: the buffer outlives the call and its length is passed.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return;
            }
            let mut at = 0;
            while at + head <= n as usize {
                // SAFETY: a whole header is there; read_unaligned copes with any alignment.
                let ev = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(at).cast::<libc::inotify_event>()) };
                let end = (at + head + ev.len as usize).min(n as usize);
                let name: Vec<u8> = buf[at + head..end].iter().copied().take_while(|b| *b != 0).collect();
                if ev.wd == top && ev.mask & libc::IN_ISDIR != 0 && ev.mask & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0 {
                    add(&root.join(OsStr::from_bytes(&name)));
                }
                at = end;
            }
            dirty.store(true, Ordering::Release);
            crate::wake::poke();
        }
    });
    spawned.is_ok()
}

#[cfg(not(target_os = "linux"))]
fn watch_folders(_root: PathBuf, _dirty: Arc<AtomicBool>) -> bool {
    false
}

pub struct ArtifactView {
    pub title: String,
    pub size: (u32, u32),
    pub spec: Value,
    /// Optional richer focus view (same element tree as `spec`), shown when the tile is opened.
    pub detail: Option<Value>,
    /// Optional live data source (see datasrc.rs); the OS polls it and binds {{paths}} in the spec.
    pub source: Option<Value>,
    /// Agent-defined context menu items for the tile (see menu.rs).
    pub menu: Option<Value>,
    /// The tile's row of next-step chips (`"actions"`, an os-genui Actions items array), drawn at its foot.
    pub actions: Option<Value>,
    /// Where the tile came from (`"provenance"`, written by os-mcp; the Info view shows it).
    pub provenance: Value,
    /// When the agent last wrote the tile (`"updated"`, unix secs).
    pub updated: u64,
    /// A deck (`"kind": "deck"`), not a tile.
    pub deck: bool,
    pub changed_at: Instant,
    /// `"plate": "<hue>"`: the tile's hue chip from the plate ring (its header's square; the cell stays the panel).
    pub plate: Option<os_ui::style::Plate>,
    /// The intent workspace the tile belongs to (`"workspace"` in view.json; none = global).
    pub workspace: Option<String>,
    /// The os-mcp recipe the tile was made from (`"recipe"` in view.json; none = a hand-written spec).
    pub recipe: Option<String>,
    /// The tile designed for its other sizes: `"views": {"1x1": spec}` (the agent's) and a recipe's
    /// `"variants"` (views.rs picks one for the size it is drawn at).
    pub variants: Vec<((u32, u32), Value)>,
    /// Made from a designed kit (`"kit"` in view.json; the catalog's widgets): it is drawn only at the
    /// sizes it has a design for, its own and its views.
    pub designed: bool,
    /// The tile plays by itself by default (view.json `autoplay`, or an ambient kit such as life); the
    /// user's choice in its menu wins (keep.rs).
    pub autoplay: bool,
    /// The kit it was made from and its parameters (`"kit": {id, params}`; Null for a hand-written
    /// spec): Gravity matches the focused window against them (gravity.rs).
    pub kit: Value,
    /// Layout priority: 1 notable (salience notable, ceramic or inverse), 0 normal, -1 ambient.
    pub priority: i8,
    /// When view.json last changed (the age of a static tile's data).
    pub modified: SystemTime,
    /// What the user set with the tile's interactive components (state.json, by element key).
    pub state: Value,
    /// The tile's actions for the agent's tile_act (view.json `acts`: name -> {about, args, ...}).
    pub acts: Value,
    /// The state keys that hold what the user writes (view.json `user_text`): a note tile (notes.rs).
    pub user_text: Vec<String>,
    /// What its changed values do (`"motion": {"update": "roll|flash|none"}`).
    pub update: os_genui::Update,
    /// What it does by itself and from the keyboard (`every`, `keys`, `logic`; play.rs). A program
    /// os-mcp would have refused is left out (logged).
    pub program: os_genui::program::Program,
}

/// One element's motion clock (see `GenuiHost::clock`).
pub struct ElementClock {
    start: Instant,
    /// The age it stands still at while the pointer is on the element.
    held: Option<f32>,
    /// Last drawn (clocks of elements gone for a minute are dropped).
    seen: Instant,
}

/// Clocks kept before the unseen ones are dropped.
const CLOCKS_KEPT: usize = 256;

pub struct Canvas {
    dir: PathBuf,
    pub views: BTreeMap<String, ArtifactView>,
    /// Desktop order: new tiles join its end; a workspace without cells yet is packed in it (layout.rs).
    pub order: Vec<String>,
    /// Sizes the user set by hand.
    pub user_sizes: HashMap<String, (u32, u32)>,
    /// Cells the user dropped tiles on before free placement (`"at"`): the old packer kept them there.
    pub pins: HashMap<String, (u32, u32)>,
    /// Every tile's cell on each workspace (`"cells"`, layout.rs).
    pub cells: crate::layout::WsCells,
    last_scan: Instant,
    /// Something in the folder changed since the last scan: an inotify watch on it and on every tile's
    /// folder sets this and wakes the state loop (`watch_folders`).
    dirty: Arc<AtomicBool>,
    /// No watch could be set: the folder is scanned every 500 ms as it changes or not.
    polled: bool,
    /// .layout.json's mtime as last read or written: a newer one (the agent's `arrange`) is applied.
    layout_stamp: std::cell::Cell<Option<SystemTime>>,
    /// Number of folder scans so far (the first one reports every artifact on disk as "added").
    pub scans: u64,
    /// Images that Image components show (fetched, processed and cached off the render thread).
    pub images: ImageCache,
    /// Pinned tiles and when each was last used (keep.rs).
    pub keep: crate::keep::Keep,
    /// Editable fields of Input elements, by "artifact#key" (kept across frames).
    inputs: RefCell<HashMap<String, TileField>>,
    /// Interactive elements with a drag in progress (not saved yet), by "artifact#key".
    pub(crate) drafts: HashSet<String>,
    /// The time scrubber shows a snapshot (scrub.rs): no scans, and the layout is not written.
    pub(crate) frozen: bool,
    /// Tiles whose state the user saved, and when (the heartbeat's NOTES item takes them, notes.rs).
    pub(crate) saved: RefCell<HashMap<String, Instant>>,
    /// Notes whose editor is open (os-genui note.rs), by "artifact#key": they show their source.
    notes_open: RefCell<HashSet<String>>,
    /// Where each scrolling note stands, by "artifact#key" (kept across frames).
    scrolls: RefCell<HashMap<String, gpui::ScrollHandle>>,
}

pub fn parse_size(s: &str) -> (u32, u32) {
    let mut it = s.split('x').filter_map(|n| n.trim().parse::<u32>().ok());
    match (it.next(), it.next()) {
        (Some(w), Some(h)) => (w.clamp(1, 6), h.clamp(1, 3)),
        _ => (2, 1),
    }
}

pub const SIZE_CYCLE: &[(u32, u32)] = &[(1, 1), (2, 1), (2, 2), (3, 1), (3, 2), (1, 2), (4, 2), (6, 1), (2, 3), (3, 3), (4, 3)];

impl Canvas {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let keep = crate::keep::Keep::load(&dir);
        let dirty = Arc::new(AtomicBool::new(true));
        let polled = !watch_folders(dir.clone(), dirty.clone());
        let mut c = Self {
            dir,
            views: BTreeMap::new(),
            order: Vec::new(),
            user_sizes: HashMap::new(),
            pins: HashMap::new(),
            cells: Default::default(),
            last_scan: Instant::now() - std::time::Duration::from_secs(10),
            dirty,
            polled,
            layout_stamp: std::cell::Cell::new(None),
            scans: 0,
            images: ImageCache::for_home(crate::home_dir()).on_ready(crate::wake::poke),
            keep,
            inputs: RefCell::new(HashMap::new()),
            drafts: HashSet::new(),
            saved: RefCell::new(HashMap::new()),
            notes_open: RefCell::new(HashSet::new()),
            scrolls: RefCell::new(HashMap::new()),
            frozen: false,
        };
        c.load_layout();
        c
    }

    fn layout_path(&self) -> PathBuf {
        self.dir.join(".layout.json")
    }

    fn layout_mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(self.layout_path()).and_then(|m| m.modified()).ok()
    }

    fn load_layout(&mut self) {
        self.layout_stamp.set(self.layout_mtime());
        // A truncated file (power loss) is kept as .layout.json.corrupt and the desktop starts unplaced.
        let Some(v) = crate::statefile::load_json(&self.layout_path()) else { return };
        self.apply_layout(&v);
    }

    /// Order, hand-set sizes and dropped cells from a layout file's JSON (.layout.json or a snapshot's).
    pub(crate) fn apply_layout(&mut self, v: &Value) {
        let mut seen = HashSet::new();
        self.order = v["order"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).filter(|id| seen.insert(id.clone())).collect())
            .unwrap_or_default();
        self.user_sizes.clear();
        if let Some(m) = v["sizes"].as_object() {
            for (k, s) in m {
                self.user_sizes.insert(k.clone(), parse_size(s.as_str().unwrap_or("2x1")));
            }
        }
        self.pins.clear();
        for (k, cell) in v["at"].as_object().into_iter().flatten() {
            if let (Some(c), Some(r)) = (cell[0].as_u64(), cell[1].as_u64()) {
                self.pins.insert(k.clone(), (c.min(crate::desktop::COLS as u64) as u32, r.min(999) as u32));
            }
        }
        self.cells = crate::layout::cells_from_json(&v["cells"]);
    }

    pub fn save_layout(&self) {
        if self.frozen {
            return;
        }
        let sizes: serde_json::Map<String, Value> =
            self.user_sizes.iter().map(|(k, (w, h))| (k.clone(), json!(format!("{w}x{h}")))).collect();
        let at: serde_json::Map<String, Value> = self.pins.iter().map(|(k, (c, r))| (k.clone(), json!([c, r]))).collect();
        // Atomic, and not written when nothing changed (a drop that lands where it was).
        let doc = json!({ "order": self.order, "sizes": sizes, "at": at, "cells": crate::layout::cells_to_json(&self.cells) });
        if let Err(e) = crate::statefile::write_if_changed(&self.layout_path(), doc.to_string().as_bytes()) {
            log::warn!("[canvas] .layout.json: {e}");
        }
        self.layout_stamp.set(self.layout_mtime());
    }

    pub fn size_of(&self, id: &str) -> (u32, u32) {
        self.user_sizes.get(id).copied().or_else(|| self.views.get(id).map(|v| v.size)).unwrap_or((2, 1))
    }

    /// Scans the folder when it changed, at most every 500 ms; returns ids that were added. A tile
    /// whose image just finished loading counts as changed, so it is drawn again.
    pub fn scan(&mut self) -> Vec<String> {
        for id in self.images.take_ready() {
            if let Some(v) = self.views.get_mut(&id) {
                v.changed_at = Instant::now();
            }
        }
        if self.frozen || self.last_scan.elapsed() < SCAN_GAP || !(self.polled || self.dirty.swap(false, Ordering::AcqRel)) {
            return Vec::new();
        }
        self.last_scan = Instant::now();
        self.scans += 1;
        // Someone else (the agent's `arrange`) rewrote the layout: apply it; the grid's LAYOUT springs
        // carry every tile to its new place in one move.
        if self.layout_mtime() != self.layout_stamp.get() {
            self.load_layout();
        }
        let mut seen = Vec::new();
        let mut added = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.dir) {
            for e in entries.flatten() {
                let path = e.path().join("view.json");
                let Ok(meta) = std::fs::metadata(&path) else { continue };
                let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                let id = e.file_name().to_string_lossy().into_owned();
                seen.push(id.clone());
                if self.views.get(&id).map_or(false, |v| v.modified == modified) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                for f in os_genui::bind::unknown_filters(&v) {
                    log::warn!("[canvas] {id}: unknown binding filter '{f}'");
                }
                if !self.views.contains_key(&id) {
                    added.push(id.clone());
                }
                // os-mcp writes state.json before view.json, so both are read together.
                let state = std::fs::read_to_string(e.path().join("state.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
                self.views.insert(id.clone(), view_from(&v, &id, modified, state));
            }
        }
        self.finish_scan(seen, added)
    }
}

/// A tile as the desktop draws it, from its view.json (a snapshot's too, scrub.rs).
pub(crate) fn view_from(v: &Value, id: &str, modified: SystemTime, state: Value) -> ArtifactView {
    ArtifactView {
        title: v["title"].as_str().unwrap_or(id).to_string(),
        size: parse_size(v["size"].as_str().unwrap_or("2x1")),
        spec: v["spec"].clone(),
        detail: v.get("detail").filter(|x| x.is_object()).cloned(),
        source: v.get("source").filter(|x| x.is_object()).cloned(),
        menu: v.get("menu").filter(|x| x.is_array()).cloned(),
        actions: v.get("actions").filter(|x| x.as_array().is_some_and(|a| !a.is_empty())).cloned(),
        provenance: v["provenance"].clone(),
        updated: v["updated"].as_u64().unwrap_or(0),
        deck: v["kind"].as_str() == Some("deck"),
        changed_at: Instant::now(),
        plate: os_genui::plate_for(v),
        workspace: v["workspace"].as_str().filter(|w| os_wsfiles::name_ok(w)).map(String::from),
        recipe: v["recipe"].as_str().map(String::from),
        variants: v["views"]
            .as_object()
            .into_iter()
            .chain(v["variants"].as_object())
            .flatten()
            .filter(|(_, spec)| spec.is_object())
            .filter_map(|(s, spec)| Some((os_bento::parse_size(s)?, spec.clone())))
            .collect(),
        designed: v["kit"].is_object(),
        autoplay: v["autoplay"].as_bool().unwrap_or_else(|| crate::play::AMBIENT_KITS.contains(&v["kit"]["id"].as_str().unwrap_or(""))),
        kit: v.get("kit").filter(|k| k.is_object()).cloned().unwrap_or(Value::Null),
        priority: match (v["salience"].as_str(), v["material"].as_str(), v["tone"].as_str()) {
            (Some("ambient"), _, _) => -1,
            (Some("notable"), _, _) | (_, Some("ceramic"), _) | (_, _, Some("inverse")) => 1,
            _ => 0,
        },
        modified,
        update: os_genui::Update::parse(v["motion"]["update"].as_str().unwrap_or("")),
        program: os_genui::program::parse(v).unwrap_or_else(|e| {
            log::warn!("[canvas] {id}: program: {e}");
            Default::default()
        }),
        acts: v.get("acts").filter(|a| a.is_object()).cloned().unwrap_or(Value::Null),
        user_text: match &v["user_text"] {
            Value::String(k) => vec![k.clone()],
            Value::Array(ks) => ks.iter().filter_map(Value::as_str).map(String::from).take(4).collect(),
            _ => Vec::new(),
        },
        state,
    }
}

impl Canvas {
    /// The end of a scan: tiles no longer on disk leave the views and the order.
    fn finish_scan(&mut self, seen: Vec<String>, added: Vec<String>) -> Vec<String> {
        self.views.retain(|id, _| seen.contains(id));
        // Removed tiles drop out of the layout. Added ones are placed by the shell (`Shell::scan_tiles`);
        // on startup every artifact on disk looks "added", and those already in the saved order stay.
        let before = self.order.clone();
        self.order.retain(|id| self.views.contains_key(id));
        for id in self.views.keys() {
            if !self.order.contains(id) && !added.contains(id) {
                self.order.push(id.clone());
            }
        }
        if self.order != before {
            self.save_layout();
        }
        added
    }

    /// Sets the workspace a tile belongs to (its view.json `workspace` field; None: removed), on disk and
    /// in the view at once (tilews.rs).
    pub fn set_workspace(&mut self, id: &str, ws: Option<&str>) -> Result<(), String> {
        crate::tilews::write_field(&self.dir.join(id), ws)?;
        if let Some(v) = self.views.get_mut(id) {
            v.workspace = ws.map(String::from);
        }
        Ok(())
    }

    /// The folder os-mcp writes the drafts of tiles being built into (live.rs).
    pub fn drafts_dir(&self) -> PathBuf {
        self.dir.join(".building")
    }

    /// The next scan runs at once (a tile is about to arrive).
    pub fn scan_soon(&mut self) {
        self.last_scan = Instant::now().checked_sub(std::time::Duration::from_secs(1)).unwrap_or(self.last_scan);
        self.dirty.store(true, Ordering::Release);
    }

    /// When a scan the gap held back is due (a deadline of the state loop).
    pub fn wake_at(&self) -> Option<Instant> {
        (!self.frozen && (self.polled || self.dirty.load(Ordering::Acquire))).then(|| self.last_scan + SCAN_GAP)
    }

    /// What the desktop's snapshots cover changed when this changes: the tiles, their files' times and
    /// the layout file's time.
    pub(crate) fn signature(&self) -> (usize, Option<SystemTime>, Option<SystemTime>) {
        (self.views.len(), self.views.values().map(|v| v.modified).max(), self.layout_stamp.get())
    }

    /// Moves a tile to the attic (never deleted outright; purged after a few days); returns its entry.
    pub fn retire(&mut self, id: &str, reason: &str) -> Option<PathBuf> {
        let entry = match crate::attic::discard(&self.dir.join(id), reason) {
            Ok(entry) => Some(entry),
            Err(e) => {
                log::warn!("[attic] {id}: {e}");
                let _ = std::fs::remove_file(self.dir.join(id).join("view.json"));
                None
            }
        };
        self.views.remove(id);
        self.order.retain(|x| x != id);
        self.user_sizes.remove(id);
        self.pins.remove(id);
        for ws in self.cells.values_mut() {
            ws.remove(id);
        }
        self.save_layout();
        entry
    }
}

pub use os_genui::{Est, Palette};

/// Text metrics for layout estimates outside a frame (close to Inter and JetBrains Mono).
const MEASURE: FixedMeasure = FixedMeasure { sans_em: 0.52, mono_em: 0.65 };

/// Estimated height of an element tree at `width`, and whether the compact rendering clips it.
pub fn estimate(el: &Value, width: f32, compact: bool) -> Est {
    os_genui::estimate(el, width, compact, &MEASURE)
}

/// The UI language as the renderer and the binding filters see it.
pub(crate) fn genui_lang() -> Lang {
    match crate::i18n::lang() {
        crate::i18n::Lang::Tr => Lang::Tr,
        _ => Lang::En,
    }
}

/// The prompt a list item asks when the user wants to know more about it.
fn tell_more(text: &str) -> String {
    format!("Tell me more about this (use a tile if useful): {text}")
}

/// How long a changed dot-matrix number stays marked: a 450 ms white flash on Full, one 120 ms
/// dot-off step on Lean.
fn fresh_ms(tier: Tier) -> u128 {
    match tier {
        Tier::Full => 450,
        Tier::Lean => 120,
    }
}

impl GenuiHost for Shell {
    fn body(&self) -> (f32, f32) {
        self.desk.body.get()
    }

    fn set_body(&self, body: (f32, f32)) {
        self.desk.body.set(body);
    }

    /// Previous value of a dot-matrix number while its change is still "fresh", else None.
    /// A fresh change keeps the desktop drawing until the flash is over.
    fn changed_prev(&self, key: &str, value: &str) -> Option<String> {
        let mut memory = self.desk.dot_memory.borrow_mut();
        let now = Instant::now();
        let Some(entry) = memory.get_mut(key) else {
            memory.insert(key.to_string(), (value.to_string(), None, now));
            return None;
        };
        if entry.0 != value {
            entry.1 = Some(std::mem::replace(&mut entry.0, value.to_string()));
            entry.2 = now;
        }
        let prev = if entry.2.elapsed().as_millis() < fresh_ms(self.tier()) { entry.1.clone() } else { None };
        if prev.is_some() {
            self.desk.flash_live.set(true);
        }
        prev
    }

    /// A fresh number rolls in on the DATA spring (exact at any frame time); Lean holds the half-way
    /// (dot-off) step for its one flash frame, reduce-motion none (the flash stays).
    fn changed_roll(&self, key: &str) -> f32 {
        let m = os_ui::motion::mode();
        if m.reduce {
            return 1.0;
        }
        if m.lean {
            return 0.5;
        }
        let age = self.desk.dot_memory.borrow().get(key).map(|e| e.2.elapsed().as_secs_f32());
        age.map_or(1.0, |a| os_ui::motion::Preset::Data.response_at(a))
    }

    fn on_prompt(&mut self, artifact: String, prompt: String, confirm: Option<String>, cx: &mut Context<Self>) {
        self.tile_prompt(&artifact, prompt, confirm);
        cx.notify();
    }

    fn on_local(&mut self, artifact: String, step: os_genui::Local, cx: &mut Context<Self>) {
        self.canvas.keep.touch(&artifact);
        let action = match crate::menu::local_action(&artifact, step) {
            Action::Url(u) if self.tile_ws(&artifact).is_some() => Action::UrlAsk(u),
            other => other,
        };
        self.run_action(action, cx);
    }

    fn on_run(&mut self, artifact: String, key: String, run: Run, cx: &mut Context<Self>) {
        self.canvas.keep.touch(&artifact);
        self.actions.start(artifact, key, run);
        cx.notify();
    }

    fn run_state(&self, key: &str) -> RunState {
        self.actions.state(key)
    }

    fn on_ops(&mut self, artifact: String, key: String, ops: Vec<os_genui::ops::Op>, cx: &mut Context<Self>) {
        self.canvas.keep.touch(&artifact);
        self.apply_ops(&artifact, &key, &ops);
        cx.notify();
    }

    fn ticking(&self) {
        self.desk.ticking.set(true);
    }

    /// Clocks start when an element is first drawn where it can be seen; one moves only while its tile
    /// is on screen, nothing covers the desktop, no other tile is open in the focus view and the
    /// pointer is not on it (tiles off screen are not drawn at all).
    fn clock(&self, artifact: &str, key: &str) -> Option<Clock> {
        let visible = !self.running.desktop_covered() && self.desk.expanded.as_ref().map_or(true, |e| e.id == artifact);
        let reduce = os_ui::motion::mode().reduce;
        let now = Instant::now();
        let mut clocks = self.desk.clocks.borrow_mut();
        if !clocks.contains_key(key) {
            if !visible {
                return Some(Clock { age: 0.0, live: false, reduce });
            }
            if clocks.len() >= CLOCKS_KEPT {
                clocks.retain(|_, c| c.seen.elapsed().as_secs() < 60);
            }
            clocks.insert(key.to_string(), ElementClock { start: now, held: None, seen: now });
        }
        let c = clocks.get_mut(key)?;
        c.seen = now;
        let age = c.held.unwrap_or_else(|| (now - c.start).as_secs_f32());
        Some(Clock { age, live: visible && c.held.is_none(), reduce })
    }

    fn frame_in(&self, secs: f32) {
        let wake = self.desk.clock_wake.get().map_or(secs, |w| w.min(secs));
        self.desk.clock_wake.set(Some(wake));
    }

    /// The pointer on an element holds its clock where it is; leaving lets it run on from there.
    fn on_hover(&mut self, key: String, hovered: bool, cx: &mut Context<Self>) {
        let mut clocks = self.desk.clocks.borrow_mut();
        let Some(c) = clocks.get_mut(&key) else { return };
        match (hovered, c.held) {
            (true, None) => c.held = Some(c.start.elapsed().as_secs_f32()),
            (false, Some(age)) => {
                c.held = None;
                c.start = Instant::now().checked_sub(std::time::Duration::from_secs_f32(age)).unwrap_or(c.start);
            }
            _ => return,
        }
        drop(clocks);
        cx.notify();
    }

    fn on_item(&mut self, text: String, cx: &mut Context<Self>) {
        self.user_prompt(tell_more(&text));
        cx.notify();
    }

    fn state(&self, artifact: &str) -> Option<&Value> {
        self.canvas.views.get(artifact).map(|v| &v.state).filter(|s| s.is_object())
    }

    /// Keeps the value in the tile's state (in memory while a drag runs, in state.json once committed)
    /// and, with on_change agent, queues the sentence for the agent.
    fn on_change(&mut self, change: Change, cx: &mut Context<Self>) {
        let Change { artifact, key, value, tell, commit } = change;
        if commit {
            self.canvas.keep.touch(&artifact);
        }
        let Some(view) = self.canvas.views.get_mut(&artifact) else { return };
        if !view.state.is_object() {
            view.state = Value::Object(Default::default());
        }
        // A form's field writes into its draft ("entry.note"); a key that is no path stays flat.
        let path = os_genui::ops::key_path(&key).unwrap_or_else(|_| vec![key.clone()]);
        let same = os_genui::ops::get(&view.state, &path) == Some(&value);
        if os_genui::ops::put(&mut view.state, &path, value.clone()).is_err() {
            view.state[key.as_str()] = value;
        }
        let draft = format!("{artifact}#{key}");
        if !commit {
            self.canvas.drafts.insert(draft);
        } else {
            self.canvas.drafts.remove(&draft);
            self.canvas.save_state(&artifact);
            // A daily note tile writes its file now (vault.rs).
            self.vault_tick();
            if let Some(line) = tell {
                self.user_prompt(line);
            }
        }
        if !same || commit {
            cx.notify();
        }
    }

    fn draft(&self, artifact: &str, key: &str) -> bool {
        self.canvas.drafts.contains(&format!("{artifact}#{key}"))
    }

    /// Links from tiles open like the tile's own menu links (a workspace tile asks first).
    fn on_url(&mut self, artifact: String, url: String, cx: &mut Context<Self>) {
        // A note's [[wikilink]] opens that note in the note view; a #tag is no address.
        if let Some(target) = url.strip_prefix("wiki:") {
            self.expect_window();
            crate::vault::open(target);
            return;
        }
        if url.starts_with("tag:") {
            return;
        }
        let action = if self.tile_ws(&artifact).is_some() { Action::UrlAsk(url) } else { Action::Url(url) };
        self.run_action(action, cx);
    }

    /// One os-ui TextInput per Input element, made on first draw. It shows the state's value (refreshed
    /// whenever that changes: a kit's editor opens on the note it edits); Enter (Ctrl+Enter in a text
    /// area, or a click elsewhere) submits it as a change; Escape puts the kept text back and runs cancel.
    fn text_input(&self, field: Field, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = format!("{}#{}", field.artifact, field.key);
        let mut inputs = self.canvas.inputs.borrow_mut();
        if inputs.get(&id).map_or(true, |t| !t.field.same_element(&field)) {
            let placeholder = field.placeholder.clone();
            let input = cx.new(|cx| TextInput::new(cx, placeholder));
            let shell = cx.entity().downgrade();
            let artifact = field.artifact.clone();
            let (multiline, autosave, rows) = (field.multiline, field.autosave, field.rows);
            let blur_shell = shell.clone();
            let blur_id = id.clone();
            input.update(cx, |i, cx| {
                if multiline {
                    i.set_max_rows(if rows > 0 { rows } else { 3 }, cx);
                    i.set_enter_newline(true, cx);
                    // A note's editor sets its text as the rendered note does: it does not move when it opens.
                    if autosave {
                        i.set_text_style(os_ui::style::sans(), os_genui::note::SIZE, os_genui::note::LH, cx);
                    }
                    // A click elsewhere keeps the note (Escape is the way out without saving).
                    i.on_blur(move |text, _window, cx| {
                        let _ = blur_shell.update(cx, |shell, cx| shell.field_blur(&blur_id, text, cx));
                    });
                } else {
                    i.set_single_line(cx);
                }
                // The text menu's agent item: the selection goes to the composer, the tile as a reference.
                i.on_ask(crate::i18n::t("m_ask_selection").sentence(), move |text, _window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.refer(&artifact);
                        shell.run_action(Action::Ask(format!("\"{}\" ", text.trim())), cx);
                    });
                });
            });
            let key = id.clone();
            cx.subscribe(&input, move |this: &mut Shell, input, ev: &TextInputEvent, cx| {
                let Some(f) = this.canvas.inputs.borrow().get(&key).map(|t| t.field.clone()) else { return };
                match ev {
                    // A note: Ctrl+Enter and Escape leave it; what is typed is kept, never put back.
                    TextInputEvent::Submit(_) | TextInputEvent::Cancel if f.autosave => this.note_leave(&key, cx),
                    TextInputEvent::Changed if f.autosave => this.note_typed(&key, cx),
                    TextInputEvent::Submit(text) => this.field_submit(&key, &f, text, cx),
                    TextInputEvent::Cancel => {
                        if let Some(t) = this.canvas.inputs.borrow_mut().get_mut(&key) {
                            (t.shown, t.quiet_blur) = (None, true);
                        }
                        input.update(cx, |i, cx| {
                            i.replace_text(f.value.clone(), cx);
                            i.request_focus(false, cx);
                        });
                        if f.live {
                            this.on_change(f.restore(), cx);
                        }
                        if !f.cancel.is_empty() {
                            this.on_ops(f.artifact.clone(), key.clone(), f.cancel.clone(), cx);
                        }
                    }
                    // A form's field is in its draft as it is typed.
                    TextInputEvent::Changed if f.live => {
                        let mut change = f.submit(input.read(cx).text().to_string());
                        (change.commit, change.tell) = (false, None);
                        this.on_change(change, cx);
                    }
                    _ => {}
                }
            })
            .detach();
            // A note opened before its editor was ever drawn takes the keyboard as it appears.
            if self.canvas.notes_open.borrow().contains(&id) {
                input.update(cx, |i, cx| i.request_focus(true, cx));
            }
            let save = Autosave::new(&field.value);
            inputs.insert(id.clone(), TileField { input, field: field.clone(), shown: None, quiet_blur: false, save });
        }
        let t = inputs.get_mut(&id)?;
        // A resized note shows as many rows as its new box holds, with the same editor.
        if field.rows > 0 && field.rows != t.field.rows {
            let rows = field.rows;
            t.input.update(cx, |i, cx| i.set_max_rows(rows, cx));
        }
        let text = t.input.read(cx).text().to_string();
        let (replace, focus) = field_sync(t.shown.as_deref(), &field.value, &text, field.autofocus);
        // An open note is the user's: a value from elsewhere waits until they leave it.
        let replace = replace.filter(|_| !(field.autosave && self.canvas.notes_open.borrow().contains(&id)));
        if let Some(text) = &replace {
            t.save.kept(text);
        }
        if replace.is_some() || focus {
            t.input.update(cx, |i, cx| {
                if let Some(text) = replace {
                    i.replace_text(text, cx);
                }
                if focus {
                    i.request_focus(true, cx);
                }
            });
        }
        if t.shown.as_deref() != Some(field.value.as_str()) {
            t.quiet_blur = false;
        }
        t.shown = Some(field.value.clone());
        t.field = field;
        Some(t.input.clone().into_any_element())
    }

    fn field_editing(&self, artifact: &str, key: &str) -> bool {
        self.canvas.notes_open.borrow().contains(&format!("{artifact}#{key}"))
    }

    /// The rendered note was clicked: its editor opens (drawn next frame) and takes the keyboard.
    fn edit_field(&mut self, artifact: String, key: String, cx: &mut Context<Self>) {
        let id = format!("{artifact}#{key}");
        self.canvas.notes_open.borrow_mut().insert(id.clone());
        if let Some(input) = self.canvas.inputs.borrow().get(&id).map(|t| t.input.clone()) {
            input.update(cx, |i, cx| i.request_focus(true, cx));
        }
        cx.notify();
    }

    fn scroll_handle(&self, key: &str) -> Option<gpui::ScrollHandle> {
        Some(self.canvas.scrolls.borrow_mut().entry(key.to_string()).or_default().clone())
    }

    fn on_menu(&mut self, menu: MenuExtra) {
        let items = match menu {
            MenuExtra::Spec(v) => crate::menu::from_json(&v, None),
            MenuExtra::Item(text) => vec![
                Item::new(crate::i18n::t("m_tell_more"), Action::Prompt(tell_more(&text))),
                Item::new(crate::i18n::t("m_copy"), Action::Copy(text)),
            ],
        };
        if items.is_empty() {
            return;
        }
        self.desk.menu_extra.extend(items);
        self.desk.menu_extra.push(Item::sep());
    }

    fn image_path(&self, artifact: &str, src: &str, look: Look) -> ImageState {
        self.canvas.images.get_look(artifact, &self.canvas.dir.join(artifact), src, look)
    }

    fn site_glyph(&self, url: &str) -> Option<[u8; 7]> {
        crate::favicon::glyph(url)
    }

    fn lint(&self, lint: Lint) {
        log::debug!("[genui] {lint}");
    }

    fn tier(&self) -> Tier {
        os_ui::look::look().tier
    }
}

/// A tile's Input editor: the field it draws and the state value it last showed (`None` after a submit
/// or Escape, so the next draw shows the state again); `quiet_blur`: Escape let go of the keyboard, so
/// the blur that follows saves nothing.
pub(crate) struct TileField {
    input: Entity<TextInput>,
    field: Field,
    shown: Option<String>,
    quiet_blur: bool,
    /// A note's autosave (unused by other fields).
    save: Autosave,
}

/// How long a note waits after the last keystroke before it keeps what was typed.
pub(crate) const AUTOSAVE_IDLE: Duration = Duration::from_millis(800);

/// A note's autosave: the text last kept in the state, and how many keys were typed (a save that comes
/// due carries the count it was scheduled at: a key typed since makes it wait for the next one).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Autosave {
    kept: String,
    typed: u64,
}

impl Autosave {
    pub(crate) fn new(kept: &str) -> Self {
        Autosave { kept: kept.to_string(), typed: 0 }
    }

    /// A key was typed: the save it schedules (AUTOSAVE_IDLE later) carries this number.
    pub(crate) fn typed(&mut self) -> u64 {
        self.typed += 1;
        self.typed
    }

    /// Save `n` came due: the text to keep, when no key was typed since and the text changed.
    pub(crate) fn idle(&self, n: u64, text: &str) -> Option<String> {
        (n == self.typed && text != self.kept).then(|| text.to_string())
    }

    /// The editor let go of the keyboard: the text to keep, when it changed.
    pub(crate) fn leave(&self, text: &str) -> Option<String> {
        (text != self.kept).then(|| text.to_string())
    }

    /// The state holds `text` now (kept by a save, or changed elsewhere).
    pub(crate) fn kept(&mut self, text: &str) {
        self.kept = text.to_string();
    }
}

/// What a tile's editor does when drawn with the state's `value`, having last shown `shown` and holding
/// `text`: the text to put in (when the state changed under it) and whether to take the keyboard (a
/// field shown only in a state, as it opens). While the state stays what it showed, the user's typing
/// is left alone.
pub(crate) fn field_sync(shown: Option<&str>, value: &str, text: &str, autofocus: bool) -> (Option<String>, bool) {
    if shown == Some(value) {
        return (None, false);
    }
    ((text != value).then(|| value.to_string()), autofocus)
}

impl Shell {
    /// Enter (Ctrl+Enter in a text area): keeps the text, then saves the form or runs the field's `do`.
    fn field_submit(&mut self, key: &str, f: &Field, text: &str, cx: &mut Context<Self>) {
        if !f.live && text.trim().is_empty() {
            return;
        }
        if let Some(t) = self.canvas.inputs.borrow_mut().get_mut(key) {
            (t.shown, t.quiet_blur) = (None, true);
        }
        self.on_change(f.submit(text.trim().to_string()), cx);
        if !f.ops.is_empty() {
            self.on_ops(f.artifact.clone(), key.to_string(), f.ops.clone(), cx);
        }
    }

    /// A text area lost the keyboard: a click elsewhere saves it, unless Enter or Escape just closed it.
    /// A note keeps what was typed and closes.
    fn field_blur(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        if self.canvas.inputs.borrow().get(key).is_some_and(|t| t.field.autosave) {
            return self.note_close(key, text, cx);
        }
        let Some(f) = self.canvas.inputs.borrow().get(key).filter(|t| t.shown.is_some() && !t.quiet_blur).map(|t| t.field.clone()) else { return };
        self.field_submit(key, &f, &text, cx);
    }

    /// A key typed in a note: a save AUTOSAVE_IDLE later, if nothing is typed before it.
    fn note_typed(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(n) = self.canvas.inputs.borrow_mut().get_mut(key).map(|t| t.save.typed()) else { return };
        let key = key.to_string();
        cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(AUTOSAVE_IDLE).await;
            let _ = shell.update(cx, |shell, cx| {
                let due = shell.canvas.inputs.borrow().get(&key).and_then(|t| t.save.idle(n, t.input.read(cx).text()));
                if let Some(text) = due {
                    shell.note_keep(&key, text, cx);
                }
            });
        })
        .detach();
    }

    /// Escape or Ctrl+Enter in a note: it lets go of the keyboard; what was typed is kept.
    fn note_leave(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some((input, text)) = self.canvas.inputs.borrow().get(key).map(|t| (t.input.clone(), t.input.read(cx).text().to_string())) else { return };
        input.update(cx, |i, cx| i.request_focus(false, cx));
        self.note_close(key, text, cx);
    }

    /// A note's editor closed: it keeps the text if it changed and shows the rendered note again.
    fn note_close(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        self.canvas.notes_open.borrow_mut().remove(key);
        let due = self.canvas.inputs.borrow().get(key).and_then(|t| t.save.leave(&text));
        if let Some(text) = due {
            self.note_keep(key, text, cx);
        }
        cx.notify();
    }

    /// Keeps a note's text in its tile's state (state.json; the heartbeat sees it, notes.rs).
    fn note_keep(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        let Some(f) = self.canvas.inputs.borrow_mut().get_mut(key).map(|t| {
            t.save.kept(&text);
            t.shown = Some(text.clone());
            t.field.clone()
        }) else {
            return;
        };
        self.on_change(f.keep(text), cx);
    }
}

impl Canvas {
    /// Writes a tile's state to its state.json (atomically).
    pub(crate) fn save_state(&self, artifact: &str) {
        let Some(view) = self.views.get(artifact) else { return };
        let path = self.dir.join(artifact).join("state.json");
        let tmp = path.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, view.state.to_string()).and_then(|()| std::fs::rename(&tmp, &path)) {
            log::warn!("[state] {artifact}: {e}");
        }
        // A note the user saved waits for the heartbeat's NOTES item (notes.rs).
        self.saved.borrow_mut().insert(artifact.to_string(), Instant::now());
    }

    /// The Input fields of these tiles: (field, artifact, key).
    pub(crate) fn inputs_of(&self, tiles: &HashSet<String>) -> Vec<(Entity<TextInput>, String, String)> {
        self.inputs.borrow().values().filter(|t| tiles.contains(&t.field.artifact)).map(|t| (t.input.clone(), t.field.artifact.clone(), t.field.key.clone())).collect()
    }

    /// Does a tile's Input field have the keyboard? Then keys are typed into it, not into the composer.
    pub(crate) fn input_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.inputs.borrow().values().any(|t| t.input.focus_handle(cx).is_focused(window))
    }
}

impl Shell {
    /// Tiles on screen now (programs run only there, play.rs).
    pub(crate) fn visible_tiles(&self) -> HashSet<String> {
        self.desk.on_screen(self.running.desktop_covered())
    }

    /// Tiles near the viewport (the band): their data sources run at their pace (see datasrc.rs).
    pub(crate) fn near_tiles(&self) -> HashSet<String> {
        self.desk.near(self.running.desktop_covered())
    }

    /// The tile's spec with live data and the clock bound in. Every tile binds, so `{{clock|...}}`
    /// works without a source; the desktop redraws when the minute turns.
    pub(crate) fn bound_spec(&self, id: &str) -> Value {
        let Some(view) = self.canvas.views.get(id) else { return Value::Null };
        crate::datasrc::bind(&view.spec, self.source_data(id), Some(&view.state))
    }

    /// The tile's focus view (`detail`) with live data and the clock bound in, if it has one.
    /// The tile's chips as an Actions element, bound to its data like the spec.
    pub(crate) fn bound_actions(&self, id: &str) -> Option<Value> {
        let view = self.canvas.views.get(id)?;
        let items = crate::datasrc::bind(view.actions.as_ref()?, self.source_data(id), Some(&view.state));
        Some(json!({ "type": "Actions", "props": { "items": items } }))
    }

    pub(crate) fn bound_detail(&self, id: &str) -> Option<Value> {
        let detail = self.canvas.views.get(id)?.detail.as_ref()?;
        let state = &self.canvas.views.get(id)?.state;
        Some(crate::datasrc::bind(detail, self.source_data(id), Some(state)))
    }

    /// The latest data of a tile's source (None without a source or before the first fetch).
    pub(crate) fn source_data(&self, id: &str) -> Option<&Value> {
        self.canvas.views.get(id)?.source.as_ref()?;
        self.sources.states.get(id)?.data.as_ref()
    }

    /// Health of a data-bound tile: (error, stale). Stale = no good data for 3x its refresh interval.
    pub(crate) fn source_health(&self, id: &str) -> (bool, bool) {
        let Some(src) = self.canvas.views.get(id).and_then(|v| v.source.as_ref()) else { return (false, false) };
        let Some(st) = self.sources.states.get(id) else { return (false, false) };
        (st.error.is_some(), crate::datasrc::is_stale(st, src))
    }

    /// Status of a data-bound tile: ("5M", false) or (SOURCE ERROR, true). None for plain tiles.
    pub(crate) fn source_status(&self, id: &str) -> Option<(String, bool)> {
        self.canvas.views.get(id)?.source.as_ref()?;
        let st = self.sources.states.get(id)?;
        if matches!(st.error.as_deref(), Some(crate::cmdgate::NEEDS_APPROVAL | crate::secretgate::NEEDS_APPROVAL)) {
            return Some((crate::i18n::t("source_needs_allow").to_string(), true));
        }
        if st.error.is_some() {
            return Some((crate::i18n::t("source_error").to_string(), true));
        }
        st.last_ok.map(|t| (crate::datasrc::ago(t).map_or_else(|| crate::i18n::t("updated_now").to_string(), |a| crate::i18n::tf("updated_ago", a)), false))
    }

    /// Renders a tile body (`path` = the tile id) or a focus view (`path` = "x-<id>") through os-genui.
    /// `compact`: inside a tile (text is clamped); `pal`: the module's ink and paper.
    pub(crate) fn render_el(&self, el: &Value, path: &str, compact: bool, pal: &Palette, cx: &mut Context<Self>) -> AnyElement {
        self.render_staged(el, path, compact, pal, Stage::Done, cx)
    }

    /// `render_el` for a tile the agent is writing (live.rs): its skeleton, or its content resolving.
    pub(crate) fn render_staged(&self, el: &Value, path: &str, compact: bool, pal: &Palette, stage: Stage, cx: &mut Context<Self>) -> AnyElement {
        let artifact = path.strip_prefix("x-").unwrap_or(path);
        let update = self.canvas.views.get(artifact).map_or_else(Default::default, |v| v.update);
        let scope = Scope { artifact, compact, pal: *pal, lang: genui_lang(), stage, update };
        os_genui::render_spec(self, el, path, &scope, cx)
    }
}

#[cfg(test)]
mod field_tests {
    use super::{field_sync, Autosave};

    #[test]
    fn a_note_keeps_what_is_typed_once_the_typing_stops_and_when_it_closes() {
        let mut s = Autosave::new("Süt al");
        // Two keys: the first key's save comes due while the second waits; only the last one keeps.
        let first = s.typed();
        let second = s.typed();
        assert_eq!(s.idle(first, "Süt al\nçay"), None, "a key was typed since");
        assert_eq!(s.idle(second, "Süt al\nçay"), Some("Süt al\nçay".into()));
        s.kept("Süt al\nçay");
        // Nothing changed since the last save: nothing to keep, at idle or on leaving.
        let third = s.typed();
        assert_eq!(s.idle(third, "Süt al\nçay"), None);
        assert_eq!(s.leave("Süt al\nçay"), None);
        // Leaving keeps what was typed before the save came due (a click elsewhere, Escape).
        assert_eq!(s.leave("Süt al\nçay\n- [ ] şeker"), Some("Süt al\nçay\n- [ ] şeker".into()));
        // Spacing and line ends are the user's: kept as typed.
        assert_eq!(s.leave("  girinti\n"), Some("  girinti\n".into()));
    }

    #[test]
    fn an_editor_opens_on_the_kept_text_and_leaves_typing_alone() {
        // The sticky's pencil copies the note into the draft: the editor shows it and takes the keyboard.
        assert_eq!(field_sync(None, "Call mom", "", true), (Some("Call mom".into()), true));
        // While the state stays what it showed, the user's typing is theirs.
        assert_eq!(field_sync(Some("Call mom"), "Call mom", "Call mom on Sunday", true), (None, false));
        // After Escape or a submit (shown is None) the next draw shows the state again: the old text.
        assert_eq!(field_sync(None, "Call mom", "Call mom on Sunday", true), (Some("Call mom".into()), true));
        // A field that is always there is refreshed but never takes the keyboard by itself.
        assert_eq!(field_sync(Some(""), "Rome", "", false), (Some("Rome".into()), false));
        // A form's field typed into: the draft already holds the text, nothing to put back.
        assert_eq!(field_sync(Some("Ro"), "Rom", "Rom", false), (None, false));
    }
}
