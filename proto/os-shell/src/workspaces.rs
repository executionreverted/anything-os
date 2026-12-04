//! Intent workspaces in the shell (docs/workspaces.md 9, 18.6): which workspace is active (hyprws.rs),
//! the definitions from `defs.json`, which tiles show on it and where (tile region), the control socket
//! messages (ctl.rs), notices with their actions, and the calls to the os-ws CLI (argv only, always off
//! the UI thread). The composer session lives in composer.rs, the drawing in wsui.rs.
use crate::ctl::Msg;
use crate::hyprws::ActiveWs;
use crate::wake::{channel, Sender};
use crate::{i18n, Shell};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Tile region in desktop pixels (`defs.json` region box).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WsDef {
    pub name: String,
    pub index: i64,
    pub label_en: String,
    pub label_tr: String,
    /// Its icon's name in the definition ("briefcase", "target", "sparkle").
    pub icon: String,
    /// Its plate hue (the active tab, the desktop seam, the switch hint, peek and overview cards);
    /// None: neutral.
    pub hue: Option<os_ui::style::Plate>,
    pub show_global: bool,
    pub pinned: Vec<String>,
    /// None: the full desktop.
    pub region: Option<Region>,
}

impl WsDef {
    pub fn label(&self) -> &str {
        match i18n::lang() {
            i18n::Lang::Tr if !self.label_tr.is_empty() => &self.label_tr,
            _ if !self.label_en.is_empty() => &self.label_en,
            _ => &self.name,
        }
    }
}

/// Reads the workspace list of `defs.json` (as built, section 18.6).
pub fn parse_defs(v: &Value) -> Vec<WsDef> {
    let Some(list) = v["workspaces"].as_array() else { return Vec::new() };
    let mut out: Vec<WsDef> = list
        .iter()
        .filter_map(|w| {
            let name = w["name"].as_str().filter(|n| os_wsfiles::name_ok(n))?.to_string();
            let index = w["index"].as_i64().filter(|i| (1..=9).contains(i))?;
            let t = &w["tiles"];
            let r = &t["region"];
            let region = match (r["name"].as_str(), r["x"].as_f64(), r["y"].as_f64(), r["w"].as_f64(), r["h"].as_f64()) {
                (Some(n), Some(x), Some(y), Some(w), Some(h)) if n != "full" && w >= 1.0 && h >= 1.0 => {
                    Some(Region { x: x as f32, y: y as f32, w: w as f32, h: h as f32 })
                }
                _ => None,
            };
            Some(WsDef {
                name,
                index,
                label_en: w["label"]["en"].as_str().unwrap_or("").to_string(),
                label_tr: w["label"]["tr"].as_str().unwrap_or("").to_string(),
                icon: w["icon"].as_str().unwrap_or("").to_string(),
                hue: w["hue"].as_str().and_then(os_ui::style::Plate::parse),
                show_global: t["show_global"].as_bool().unwrap_or(true),
                pinned: t["pinned"].as_array().map(|a| a.iter().filter_map(|p| p.as_str().map(String::from)).collect()).unwrap_or_default(),
                region,
            })
        })
        .collect();
    out.sort_by_key(|d| d.index);
    out
}

/// The workspace a tile belongs to: its `workspace` field, else the longest `ws-<name>-` id prefix.
pub fn owner<'a>(id: &str, field: Option<&'a str>, defs: &'a [WsDef]) -> Option<&'a str> {
    if let Some(f) = field.filter(|f| *f != "all") {
        return Some(f);
    }
    defs.iter().filter(|d| id.starts_with(&format!("ws-{}-", d.name))).max_by_key(|d| d.name.len()).map(|d| d.name.as_str())
}

/// Tiles shown on the active workspace, in desktop order (section 9.4): its own tiles, its pinned ones,
/// and the global ones only when it shows them (`show_global`): a workspace that hides them stays empty until it
/// has tiles of its own, even after its last tile goes. Tiles of other intent workspaces never show elsewhere. Without workspace information everything shows.
pub fn visible<'a>(order: &'a [String], owner_of: impl Fn(&str) -> Option<String>, active: Option<i64>, defs: &[WsDef]) -> Vec<&'a String> {
    let Some(active) = active.filter(|_| !defs.is_empty()) else { return order.iter().collect() };
    let def = defs.iter().find(|d| d.index == active);
    let owners: Vec<Option<String>> = order.iter().map(|id| owner_of(id)).collect();
    let Some(def) = def else {
        // A plain workspace: the global desktop.
        return order.iter().zip(&owners).filter(|(_, o)| o.is_none()).map(|(id, _)| id).collect();
    };
    let globals = def.show_global;
    order
        .iter()
        .zip(&owners)
        .filter(|(id, o)| match o.as_deref() {
            Some(n) => n == def.name,
            None => globals || def.pinned.iter().any(|p| p == *id),
        })
        .map(|(id, _)| id)
        .collect()
}

/// Grid columns in a region: one per 280 px, a single column below 520 px.
pub fn region_cols(w: f32) -> u32 {
    if w < 520.0 {
        1
    } else {
        ((w / 280.0).floor() as u32).clamp(1, crate::desktop::COLS)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum NoticeKind {
    Prepared { entry: u64, apps: u64, tabs: u64 },
    Budget,
    ChangedOutside,
    Proposal,
    ConsentMismatch,
    /// The composer's closing sentence.
    Said(String),
    /// A URL from a workspace tile waits for the user to see its host.
    OpenUrl(String),
    /// The desktop cleanup moved unused tiles to the attic (keep.rs): their titles, and (id, attic
    /// entry) for Undo.
    Cleaned { titles: String, entries: Vec<(String, std::path::PathBuf)> },
}

#[derive(Clone)]
pub struct Notice {
    pub id: u64,
    pub kind: NoticeKind,
    pub ws: Option<String>,
    /// None: stays until the user acts.
    pub until: Option<Instant>,
    /// Review open: the diff lines.
    pub diff: Option<Vec<(char, String)>>,
    pub error: Option<String>,
}

/// Results of os-ws calls and file writes made off the UI thread.
pub enum Done {
    /// A notice action finished; on error the notice stays and shows it.
    Action { notice: u64, result: Result<(), String> },
    Diff { notice: u64, lines: Vec<(char, String)> },
    /// `os-ws prompt compose` (exit code, stdout) and whether the workspace may fetch web pages.
    Prompt { ws: String, code: i32, prompt: String, web: bool },
}

pub struct Ws {
    pub active: ActiveWs,
    pub defs: Vec<WsDef>,
    defs_mtime: Option<SystemTime>,
    /// `defs.json` may have changed: an inotify watch on it sets this and wakes the state loop.
    defs_dirty: Arc<AtomicBool>,
    /// No watch could be set: the mtime is looked at on every tick.
    defs_polled: bool,
    ctl_rx: Receiver<Msg>,
    pub done_tx: Sender<Done>,
    done_rx: Receiver<Done>,
    /// Workspaces whose compose is pending (daemon `state` messages and our own turns).
    pub pending: HashSet<String>,
    pub notices: Vec<Notice>,
    next_notice: u64,
    /// The notice cards' motion (wsui.rs).
    pub ui: crate::wsui::WsMotion,
}

impl Ws {
    pub fn new() -> Self {
        let (ctl_tx, ctl_rx) = channel();
        crate::ctl::start(ctl_tx);
        let (done_tx, done_rx) = channel();
        let defs_dirty = Arc::new(AtomicBool::new(true));
        let flag = defs_dirty.clone();
        let defs_polled = os_ui::fswatch::spawn(vec![os_wsfiles::defs_json_path()], move || {
            flag.store(true, Ordering::Release);
            crate::wake::poke();
        })
        .is_err();
        let mut ws = Self {
            active: ActiveWs::start(),
            defs: Vec::new(),
            defs_mtime: None,
            defs_dirty,
            defs_polled,
            ctl_rx,
            done_tx,
            done_rx,
            pending: HashSet::new(),
            notices: Vec::new(),
            next_notice: 1,
            ui: crate::wsui::WsMotion::new(),
        };
        ws.reload_defs();
        ws
    }

    /// Re-reads `defs.json` when its mtime changed (looked at when the watch saw a write). True when it
    /// changed.
    fn reload_defs(&mut self) -> bool {
        if !self.defs_dirty.swap(false, Ordering::AcqRel) && !self.defs_polled {
            return false;
        }
        let path = os_wsfiles::defs_json_path();
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if mtime == self.defs_mtime {
            return false;
        }
        // No file: no intent workspaces. A file that does not read or parse (caught mid-write) keeps the
        // last definitions and is read again when the write ends (or on the next tick): empty
        // definitions would show every workspace's tiles at once for that time.
        let read = || std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|v| parse_defs(&v));
        let Some(defs) = (if mtime.is_none() { Some(Vec::new()) } else { read() }) else {
            self.defs_dirty.store(true, Ordering::Release);
            return false;
        };
        self.defs_mtime = mtime;
        let changed = defs != self.defs;
        self.defs = defs;
        changed
    }

    /// When the next notice runs out (a deadline of the state loop).
    pub fn wake_at(&self) -> Option<Instant> {
        self.notices.iter().filter_map(|n| n.until).min()
    }

    pub fn by_name(&self, name: &str) -> Option<&WsDef> {
        self.defs.iter().find(|d| d.name == name)
    }

    /// The definition of the active workspace, if it is an intent workspace.
    pub fn current(&self) -> Option<&WsDef> {
        let id = self.active.id?;
        self.defs.iter().find(|d| d.index == id)
    }

    /// The plate hue of workspace `id` (None: a plain workspace, or one without a hue).
    pub fn hue_of(&self, id: Option<i64>) -> Option<os_ui::style::Plate> {
        let id = id?;
        self.defs.iter().find(|d| d.index == id)?.hue
    }

    pub fn label_of(&self, name: &str) -> String {
        self.by_name(name).map(|d| d.label().to_string()).unwrap_or_else(|| name.to_string())
    }

    pub fn notify(&mut self, kind: NoticeKind, ws: Option<String>, secs: Option<f32>) -> u64 {
        // One notice per kind and workspace: a newer one replaces it.
        self.notices.retain(|n| !(std::mem::discriminant(&n.kind) == std::mem::discriminant(&kind) && n.ws == ws));
        let id = self.next_notice;
        self.next_notice += 1;
        self.notices.push(Notice { id, kind, ws, until: secs.map(|s| Instant::now() + Duration::from_secs_f32(s)), diff: None, error: None });
        id
    }

    pub fn dismiss(&mut self, id: u64) {
        self.notices.retain(|n| n.id != id);
    }
}

/// Runs `os-ws ARGS` and returns (exit code, stdout). Blocking: call it off the UI thread.
pub fn os_ws(args: &[&str]) -> (i32, String) {
    let out = std::process::Command::new(os_wsfiles::os_ws_bin()).args(args).stdin(std::process::Stdio::null()).output();
    match out {
        Ok(o) => (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned()),
        Err(e) => {
            log::warn!("[ws] os-ws {}: {e}", args.first().unwrap_or(&""));
            (-1, String::new())
        }
    }
}

/// Fire and forget: `os-ws ARGS` on a thread; failures are logged.
pub fn os_ws_bg(args: Vec<String>) {
    std::thread::spawn(move || {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, _) = os_ws(&refs);
        if code != 0 && code != 3 {
            log::warn!("[ws] os-ws {} exited {code}", refs.first().unwrap_or(&""));
        }
    });
}

impl Shell {
    /// The owner workspace of a tile.
    pub(crate) fn tile_ws(&self, id: &str) -> Option<String> {
        let field = self.canvas.views.get(id).and_then(|v| v.workspace.as_deref());
        owner(id, field, &self.ws.defs).map(String::from)
    }

    /// Tiles drawn on the desktop now, in order, and the tile column they are docked in (None: the full grid).
    /// A workspace's tiles dock in its column only while it has a tiled window: until then the windows'
    /// columns are empty, so the tiles use the whole desktop; they dock when one opens and spread out again
    /// when the last one closes or floats (desktop.rs). Docking only changes how they are drawn.
    pub(crate) fn ws_tiles(&self) -> (Vec<String>, Option<Region>) {
        let windows = self.ws.active.id.map_or(false, |id| self.ws.active.has_tiled(id));
        (self.ws_shown(&self.canvas.order), self.ws.current().and_then(|d| d.region).filter(|_| windows))
    }

    /// The tiles of `order` that the active workspace shows.
    pub(crate) fn ws_shown(&self, order: &[String]) -> Vec<String> {
        self.shown_on(order, self.ws.active.id)
    }

    /// The tiles of `order` that workspace `ws` shows (None: no workspace, every tile).
    pub(crate) fn shown_on(&self, order: &[String], ws: Option<i64>) -> Vec<String> {
        let order: Vec<String> = order.iter().filter(|id| self.canvas.views.contains_key(*id)).cloned().collect();
        visible(&order, |id| self.tile_ws(id), ws, &self.ws.defs).into_iter().cloned().collect()
    }

    /// The active workspace is being composed (tiles shimmer, the orb thinks).
    pub(crate) fn ws_composing(&self) -> Option<&str> {
        let cur = self.ws.current()?;
        (self.ws.pending.contains(&cur.name) || self.composer.busy_with(&cur.name)).then_some(cur.name.as_str())
    }

    /// Removes a tile; a workspace tile also sets that workspace's override and is not re-added.
    pub(crate) fn remove_tile(&mut self, id: &str) {
        if let Some(ws) = self.tile_ws(id) {
            os_ws_bg(vec!["override".into(), ws, "--tile".into(), id.to_string()]);
        }
        self.canvas.remove(id);
    }

    /// Tile menu "Refresh this workspace": mark it stale and compose it now.
    pub(crate) fn refresh_workspace(&mut self, ws: String) {
        os_ws_bg(vec!["refresh".into(), ws.clone()]);
        self.composer.enqueue(&ws, "user_request");
    }

    /// Takes a workspace switch Hyprland reported: the desktop slides its scenes (deskmotion.rs) and the
    /// Island names the workspace (osd.rs), unless the bar's tabs switched to it. Called as soon as the
    /// event thread wakes the shell (surfaces.rs) and by the shared ticker. True when it switched.
    pub(crate) fn poll_switch(&mut self) -> bool {
        let before = self.ws.active.id;
        if !self.ws.active.poll() {
            return false;
        }
        let (hues, to) = ((self.ws.hue_of(before), self.ws.hue_of(self.ws.active.id)), self.ws.active.id);
        self.desk.motion.scene_change(before, to, self.ws.active.switched, hues);
        self.workspace_hint(before);
        // First-run setup's tour waits for a switch (Super+Tab).
        self.onboard_seen(crate::onboard::Seen::Workspace);
        true
    }

    /// Workspace events, notices and the composer. Driven by the shared ticker; true when something
    /// visible changed.
    pub(crate) fn tick_workspaces(&mut self, input_busy: bool) -> bool {
        // A window opened, closed, moved, floated or tiled: the tiles may dock or spread out (the event
        // thread already knows which workspaces have tiled windows), and the window read runs at once.
        let mut changed = self.ws.active.windows_changed();
        if changed {
            self.running.refresh_soon();
        }
        changed |= self.poll_switch();
        changed |= self.ws.reload_defs();
        while let Ok(msg) = self.ws.ctl_rx.try_recv() {
            log::info!("[ctl] {msg:?}");
            self.on_ctl(msg);
            changed = true;
        }
        while let Ok(done) = self.ws.done_rx.try_recv() {
            self.on_done(done);
            changed = true;
        }
        changed |= self.tick_composer(input_busy);
        let before = self.ws.notices.len();
        self.ws.notices.retain(|n| n.until.map_or(true, |u| Instant::now() < u));
        changed | (self.ws.notices.len() != before)
    }

    fn on_ctl(&mut self, msg: Msg) {
        match msg {
            Msg::Compose { ws, reason } => self.composer.enqueue(&ws, &reason),
            Msg::State { ws, pending } => {
                if pending {
                    self.ws.pending.insert(ws);
                } else {
                    self.ws.pending.remove(&ws);
                }
            }
            Msg::Prepared { ws, entry, apps, tabs } => {
                if apps + tabs > 0 {
                    self.ws.notify(NoticeKind::Prepared { entry, apps, tabs }, Some(ws), Some(6.0));
                }
            }
            Msg::Budget => {
                self.ws.notify(NoticeKind::Budget, None, Some(6.0));
            }
            Msg::ChangedOutside { ws } => {
                self.ws.notify(NoticeKind::ChangedOutside, Some(ws), None);
            }
            Msg::Proposal { ws } => {
                self.ws.notify(NoticeKind::Proposal, Some(ws), None);
            }
            Msg::ConsentMismatch => {
                self.ws.notify(NoticeKind::ConsentMismatch, None, None);
            }
        }
    }

    fn on_done(&mut self, done: Done) {
        match done {
            Done::Action { notice, result: Ok(()) } => self.ws.dismiss(notice),
            Done::Action { notice, result: Err(e) } => {
                log::warn!("[ws] notice action: {e}");
                if let Some(n) = self.ws.notices.iter_mut().find(|n| n.id == notice) {
                    n.error = Some(e);
                }
            }
            Done::Diff { notice, lines } => {
                if let Some(n) = self.ws.notices.iter_mut().find(|n| n.id == notice) {
                    n.diff = Some(lines);
                }
            }
            Done::Prompt { ws, code, prompt, web } => self.composer_prompt(ws, code, prompt, web),
        }
    }

    /// Runs a notice's action off the UI thread; the notice closes when it succeeds.
    pub(crate) fn notice_action(&mut self, notice: u64, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let tx = self.ws.done_tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Action { notice, result: work() });
        });
    }

    /// Opens the review of a notice (diff of the change or of the proposal).
    pub(crate) fn notice_review(&mut self, notice: u64) {
        let Some(n) = self.ws.notices.iter().find(|n| n.id == notice) else { return };
        let (Some(ws), kind) = (n.ws.clone(), n.kind.clone()) else { return };
        let tx = self.ws.done_tx.clone();
        std::thread::spawn(move || {
            let lines = if kind == NoticeKind::Proposal { os_wsfiles::proposal_diff(&ws) } else { os_wsfiles::review_diff(&ws) };
            let _ = tx.send(Done::Diff { notice, lines });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn defs() -> Vec<WsDef> {
        parse_defs(&json!({ "caps": {}, "workspaces": [
            { "name": "work", "index": 1, "label": { "en": "Work", "tr": "İş" }, "hue": "sky",
              "tiles": { "policy": "agent", "max": 4, "show_global": false, "pinned": [],
                         "region": { "name": "tiles", "monitor": "Virtual-1", "x": 20, "y": 20, "w": 564, "h": 928 } } },
            { "name": "focus", "index": 2, "label": { "en": "Focus" },
              "tiles": { "policy": "none", "show_global": false, "region": { "name": "full", "x": 20, "y": 20, "w": 1880, "h": 928 } } },
            { "name": "fun", "index": 3, "label": { "en": "Fun" }, "tiles": { "show_global": false, "region": { "name": "full" } } },
            { "name": "work-two", "index": 4, "tiles": { "show_global": true, "region": { "name": "tiles" } } },
            { "name": "read", "index": 7, "tiles": { "show_global": false, "pinned": ["notes"] } },
            { "name": "Bad", "index": 5 }, { "name": "x", "index": 12 }
        ] }))
    }

    #[test]
    fn defs_parse() {
        let d = defs();
        assert_eq!(d.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), vec!["work", "focus", "fun", "work-two", "read"]);
        assert_eq!(d[0].region, Some(Region { x: 20.0, y: 20.0, w: 564.0, h: 928.0 }));
        assert_eq!(d[1].region, None, "full is the whole desktop");
        assert_eq!(d[3].region, None, "a region without a box (no Hyprland at sync) is the whole desktop");
        assert_eq!(d[4].pinned, vec!["notes"]);
        assert_eq!(d[0].hue, Some(os_ui::style::Plate::Sky));
        assert_eq!(d[1].hue, None, "no hue: neutral");
    }

    #[test]
    fn owners() {
        let d = defs();
        assert_eq!(owner("ws-work-todo", None, &d), Some("work"));
        assert_eq!(owner("ws-work-two-x", None, &d), Some("work-two"), "longest prefix wins");
        assert_eq!(owner("weather", Some("fun"), &d), Some("fun"));
        assert_eq!(owner("ws-work-todo", Some("all"), &d), Some("work"));
        assert_eq!(owner("weather", None, &d), None);
        assert_eq!(owner("ws-nothing-x", None, &d), None);
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn shown(order: &[String], active: Option<i64>, d: &[WsDef]) -> Vec<String> {
        visible(order, |id| owner(id, None, d).map(String::from), active, d).into_iter().cloned().collect()
    }

    #[test]
    fn visibility_rules() {
        let d = defs();
        let order = ids(&["notes", "weather", "ws-work-todo", "ws-fun-news"]);
        // Work has its own tile and does not show globals.
        assert_eq!(shown(&order, Some(1), &d), ids(&["ws-work-todo"]));
        // Focus has no tiles: an empty desktop.
        assert!(shown(&order, Some(2), &d).is_empty());
        // Read shows only its pinned tile.
        assert_eq!(shown(&order, Some(7), &d), ids(&["notes"]));
        // Fun shows its tile; work's tile never shows there.
        assert_eq!(shown(&order, Some(3), &d), ids(&["ws-fun-news"]));
        // A plain workspace shows the global desktop.
        assert_eq!(shown(&order, Some(6), &d), ids(&["notes", "weather"]));
        // No Hyprland or no definitions: everything.
        assert_eq!(shown(&order, None, &d), order);
        assert_eq!(shown(&order, Some(1), &[]), order);
    }

    #[test]
    fn hidden_globals_stay_hidden_without_own_tiles() {
        let d = defs();
        let order = ids(&["notes", "weather", "ws-fun-news"]);
        assert!(shown(&order, Some(1), &d).is_empty(), "work hides globals, even with no tile of its own");
    }

    #[test]
    fn region_columns() {
        assert_eq!(region_cols(564.0), 2);
        assert_eq!(region_cols(519.0), 1);
        assert_eq!(region_cols(300.0), 1);
        assert_eq!(region_cols(1880.0), 6);
    }
}
