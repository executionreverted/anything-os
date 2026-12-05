//! Intent workspaces in the shell (docs/workspaces.md 9, 18.6): which workspace is active (hyprws.rs),
//! the definitions from `defs.json`, which tiles show on it, the control socket
//! messages (ctl.rs), notices with their actions, and the calls to the os-ws CLI (argv only, always off
//! the UI thread). The composer session lives in composer.rs, the drawing in wsui.rs.
use crate::ctl::Msg;
use crate::hyprws::ActiveWs;
use crate::wake::{channel, Sender};
use crate::wstype::WsType;
use crate::{i18n, Shell};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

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
    /// Tiles (a tile board) or apps (its apps open on entry; the desktop shows no tiles), wstype.rs.
    pub kind: WsType,
    pub show_global: bool,
    pub pinned: Vec<String>,
    /// Its window layout ("tiled", "monocle", "floating").
    pub mode: String,
    /// Who adds its tiles: "agent", "fixed" or "none" (the user always can).
    pub policy: String,
    /// How many tiles the composer makes by itself on entry (never a limit).
    pub compose_hint: i64,
    /// Its intent in the user's words (the confirmed one), shown on its cartridge card.
    pub brief: String,
    /// The apps it opens on entry (allowlist ids), shown on its cartridge card.
    pub apps: Vec<String>,
    /// The user's instructions for the agent while this workspace is on screen (the confirmed
    /// `agent` of its definition; empty: none). Every turn's [OS context] carries them.
    pub agent: String,
}

/// A disabled definition: a cartridge on the bar's shelf (`defs.json` `saved`).
#[derive(Clone, Debug, PartialEq)]
pub struct SavedDef {
    pub name: String,
    pub index: i64,
    pub label_en: String,
    pub label_tr: String,
    pub icon: String,
    pub hue: Option<os_ui::style::Plate>,
    pub brief: String,
}

impl SavedDef {
    pub fn label(&self) -> &str {
        pick_label(&self.label_en, &self.label_tr, &self.name)
    }
}

/// The label in the UI language, else English, else the name.
pub fn pick_label<'a>(en: &'a str, tr: &'a str, name: &'a str) -> &'a str {
    match i18n::lang() {
        i18n::Lang::Tr if !tr.is_empty() => tr,
        _ if !en.is_empty() => en,
        _ => name,
    }
}

/// The shelf's saved cartridges of `defs.json`.
pub fn parse_saved(v: &Value) -> Vec<SavedDef> {
    let Some(list) = v["saved"].as_array() else { return Vec::new() };
    list.iter()
        .filter_map(|w| {
            Some(SavedDef {
                name: w["name"].as_str().filter(|n| os_wsfiles::name_ok(n))?.to_string(),
                index: w["index"].as_i64().filter(|i| (1..=9).contains(i))?,
                label_en: w["label"]["en"].as_str().unwrap_or("").to_string(),
                label_tr: w["label"]["tr"].as_str().unwrap_or("").to_string(),
                icon: w["icon"].as_str().unwrap_or("").to_string(),
                hue: w["hue"].as_str().and_then(os_ui::style::Plate::parse),
                brief: w["brief"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

impl WsDef {
    pub fn label(&self) -> &str {
        pick_label(&self.label_en, &self.label_tr, &self.name)
    }

    /// The [OS context] sentence with this workspace's agent instructions ("" without any). The user
    /// accepted them with the definition (os-ws keeps only the confirmed text), so they are the user's
    /// words: one line, without control characters or angle brackets, at most 800 characters.
    pub fn agent_line(&self) -> String {
        let text: String = self
            .agent
            .split(['\n', '\r'])
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| match c {
                '<' => '‹',
                '>' => '›',
                c => c,
            })
            .take(800)
            .collect();
        if text.is_empty() {
            return String::new();
        }
        format!(
            " The user's instructions for how you work on workspace {} (set with it; follow them while it is on screen \
             unless the user asks otherwise in this turn): {text}",
            self.name
        )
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
            let apps: Vec<String> = w["apps"].as_array().map(|a| a.iter().filter_map(|p| p.as_str().map(String::from)).collect()).unwrap_or_default();
            let policy = t["policy"].as_str().unwrap_or("agent").to_string();
            let kind = w["type"].as_str().and_then(WsType::parse).unwrap_or_else(|| WsType::derive(&policy, !apps.is_empty()));
            Some(WsDef {
                name,
                index,
                label_en: w["label"]["en"].as_str().unwrap_or("").to_string(),
                label_tr: w["label"]["tr"].as_str().unwrap_or("").to_string(),
                icon: w["icon"].as_str().unwrap_or("").to_string(),
                hue: w["hue"].as_str().and_then(os_ui::style::Plate::parse),
                kind,
                show_global: t["show_global"].as_bool().unwrap_or(true),
                pinned: t["pinned"].as_array().map(|a| a.iter().filter_map(|p| p.as_str().map(String::from)).collect()).unwrap_or_default(),
                mode: w["mode"].as_str().unwrap_or("tiled").to_string(),
                policy,
                // A defs.json written before the rename says `max`.
                compose_hint: t["compose_hint"].as_i64().or_else(|| t["max"].as_i64()).unwrap_or(4),
                brief: w["brief"].as_str().unwrap_or("").to_string(),
                apps,
                agent: w["agent"].as_str().unwrap_or("").chars().take(800).collect(),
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
/// An app workspace (wstype.rs) shows none at all; its tiles are kept for when it is a tile board again.
pub fn visible<'a>(order: &'a [String], owner_of: impl Fn(&str) -> Option<String>, active: Option<i64>, defs: &[WsDef]) -> Vec<&'a String> {
    let Some(active) = active.filter(|_| !defs.is_empty()) else { return order.iter().collect() };
    let def = defs.iter().find(|d| d.index == active);
    let owners: Vec<Option<String>> = order.iter().map(|id| owner_of(id)).collect();
    let Some(def) = def else {
        // A plain workspace: the global desktop.
        return order.iter().zip(&owners).filter(|(_, o)| o.is_none()).map(|(id, _)| id).collect();
    };
    if !crate::wstype::shows_tiles(Some(def)) {
        return Vec::new();
    }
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

#[derive(Clone, Debug, PartialEq)]
pub enum NoticeKind {
    Prepared { entry: u64, apps: u64, tabs: u64 },
    Budget,
    ChangedOutside,
    Proposal,
    ConsentMismatch,
    /// The composer's closing sentence.
    Said(String),
    /// The composer could not prepare the workspace: why, in a few words (RETRY composes it again).
    ComposeFailed(String),
    /// A URL from a workspace tile waits for the user to see its host.
    OpenUrl(String),
    /// The desktop cleanup moved unused tiles to the attic (keep.rs): their titles, and (id, attic
    /// entry) for Undo.
    Cleaned { titles: String, entries: Vec<(String, std::path::PathBuf)> },
    /// A tile dragged onto another workspace's cartridge went there (tilews.rs): Undo brings it back.
    TileMoved(crate::tilews::Moved),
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
    /// A change from the tab menu (`os-ws set`/`reset`, wsmenu.rs) failed.
    Failed,
}

pub struct Ws {
    pub active: ActiveWs,
    pub defs: Vec<WsDef>,
    /// Disabled definitions: the cartridges on the bar's shelf.
    pub saved: Vec<SavedDef>,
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
    /// Where the tab menu opened (window x; wsmenu.rs), so its pages open there too.
    pub menu_x: f32,
    /// A new order of the cartridges sent to `os-ws order` and not yet in defs.json: the names, and when
    /// it was sent. The bar shows it meanwhile (`bar_order`).
    pub order_pending: Option<(Vec<String>, Instant)>,
}

/// How long a sent order is shown without defs.json confirming it.
const ORDER_WAIT: Duration = Duration::from_secs(5);

/// The bar's order (names): `pending` while it is a reordering of the same workspaces, else the
/// definitions' (by number).
pub fn shown_order(defs: &[WsDef], pending: Option<&[String]>) -> Vec<String> {
    let real: Vec<String> = defs.iter().map(|d| d.name.clone()).collect();
    match pending {
        Some(p) if p.len() == real.len() && real.iter().all(|n| p.contains(n)) => p.to_vec(),
        _ => real,
    }
}

/// A pending order is done with once defs.json shows it, or once it no longer fits the definitions (a
/// workspace came or went).
pub fn order_settled(defs: &[WsDef], pending: &[String]) -> bool {
    let real: Vec<String> = defs.iter().map(|d| d.name.clone()).collect();
    real == pending || shown_order(defs, Some(pending)) == real
}

/// A temporary workspace's name in the bar's order ("#7"): never a definition's (`name_ok` takes no '#').
pub fn temp_name(index: i64) -> String {
    format!("#{index}")
}

/// The number of a temporary workspace's name; None for a definition's.
pub fn temp_index(name: &str) -> Option<i64> {
    name.strip_prefix('#')?.parse().ok().filter(|i| *i >= 1)
}

/// Temporary workspaces: Hyprland workspaces without a definition that hold a window (Super+Shift+7
/// sent one there), and the active one (Super+7 went to an empty number), by number. Hyprland drops a
/// workspace once it is empty and left, and so does this list. None without definitions: the bar shows
/// no cartridges then.
pub fn temporary(defs: &[WsDef], windows: impl IntoIterator<Item = i64>, active: Option<i64>) -> Vec<i64> {
    if defs.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<i64> = windows.into_iter().chain(active).filter(|i| *i >= 1 && !defs.iter().any(|d| d.index == *i)).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The bar's order with the temporary workspaces among the definitions by number: each one before the
/// first definition with a higher number, the rest at the end.
pub fn with_temporary(order: &[String], defs: &[WsDef], temps: &[i64]) -> Vec<String> {
    let mut temps = temps.iter().copied().peekable();
    let mut out = Vec::with_capacity(order.len() + temps.len());
    for name in order {
        if let Some(index) = defs.iter().find(|d| d.name == *name).map(|d| d.index) {
            while let Some(t) = temps.next_if(|t| *t < index) {
                out.push(temp_name(t));
            }
        }
        out.push(name.clone());
    }
    out.extend(temps.map(temp_name));
    out
}

/// "Keep" on a temporary workspace: a plain definition on its number (the default type, nothing composed:
/// `compose = "manual"`), named and labelled as the cartridge was ("workspace-7", "Workspace 7"; the
/// Turkish label from the same i18n key). None when the number is not 1-9 or a definition (in the bar
/// or on the shelf) holds it.
pub fn kept_definition(index: i64, defs: &[WsDef], saved: &[SavedDef]) -> Option<(String, String)> {
    if !(1..=9).contains(&index) || defs.iter().any(|d| d.index == index) || saved.iter().any(|d| d.index == index) {
        return None;
    }
    let taken = |n: &str| defs.iter().any(|d| d.name == n) || saved.iter().any(|d| d.name == n);
    let (en, tr) = i18n::both("overview_ws")?;
    let name = crate::newws::slug(&en.replacen("{}", &index.to_string(), 1), taken)?;
    let q = |s: &str| serde_json::to_string(&s.replacen("{}", &index.to_string(), 1)).unwrap_or_else(|_| "\"\"".into());
    let text = format!("name = \"{name}\"\nindex = {index}\nlabel = {{ en = {}, tr = {} }}\ncompose = \"manual\"\n", q(en), q(tr));
    Some((name, text))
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
            saved: Vec::new(),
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
            menu_x: 0.0,
            order_pending: None,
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
        let read = || std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|v| (parse_defs(&v), parse_saved(&v)));
        let Some((defs, saved)) = (if mtime.is_none() { Some((Vec::new(), Vec::new())) } else { read() }) else {
            self.defs_dirty.store(true, Ordering::Release);
            return false;
        };
        self.defs_mtime = mtime;
        let changed = defs != self.defs || saved != self.saved;
        self.defs = defs;
        self.saved = saved;
        if self.order_pending.as_ref().is_some_and(|(p, _)| order_settled(&self.defs, p)) {
            self.order_pending = None;
        }
        changed
    }

    /// The cartridges' order (names) as the bar shows it: a reorder just sent, else by number.
    pub fn bar_order(&self) -> Vec<String> {
        let pending = self.order_pending.as_ref().filter(|(_, at)| at.elapsed() < ORDER_WAIT).map(|(p, _)| p.as_slice());
        shown_order(&self.defs, pending)
    }

    /// The temporary workspaces as Hyprland has them now (`temporary`).
    pub fn temporary(&self) -> Vec<i64> {
        temporary(&self.defs, self.active.view().windows.iter().map(|w| w.ws), self.active.id)
    }

    /// The cartridges' order (names) with the temporary workspaces (`temp_name`) among them by number.
    pub fn tab_order(&self) -> Vec<String> {
        with_temporary(&self.bar_order(), &self.defs, &self.temporary())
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

/// Workspace `ws` is being prepared (the cartridge's dot and tooltip, the tiles' breathing).
pub(crate) fn preparing(pending: &HashSet<String>, composer: &crate::composer::Composer, ws: &str) -> bool {
    pending.contains(ws) || composer.busy_with(ws)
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

    /// The tiles of `order` that the active workspace shows.
    pub(crate) fn ws_shown(&self, order: &[String]) -> Vec<String> {
        self.shown_on(order, self.ws.active.id)
    }

    /// The tiles of `order` that workspace `ws` shows (None: no workspace, every tile).
    pub(crate) fn shown_on(&self, order: &[String], ws: Option<i64>) -> Vec<String> {
        let order: Vec<String> = order.iter().filter(|id| self.canvas.views.contains_key(*id)).cloned().collect();
        visible(&order, |id| self.tile_ws(id), ws, &self.ws.defs).into_iter().cloned().collect()
    }

    /// The active workspace is being composed (its tiles breathe). Only a look: nothing the user can
    /// do on it (right click, drag, open) waits for the composer.
    pub(crate) fn ws_composing(&self) -> Option<&str> {
        let cur = self.ws.current()?;
        self.ws_busy(&cur.name).then_some(cur.name.as_str())
    }

    /// Workspace `ws` is being prepared: the daemon asked for it, or a composer turn for it runs.
    pub(crate) fn ws_busy(&self, ws: &str) -> bool {
        preparing(&self.ws.pending, &self.composer, ws)
    }

    /// Removes a tile; a workspace tile also sets that workspace's override and is not re-added.
    pub(crate) fn remove_tile(&mut self, id: &str) {
        // It dissolves where it was drawn (cue.rs).
        self.cue_tile_gone(id);
        if let Some(ws) = self.tile_ws(id) {
            os_ws_bg(vec!["override".into(), ws, "--tile".into(), id.to_string()]);
        }
        self.hist_remove(id);
    }

    /// Tile menu "Refresh this workspace": mark it stale and compose it now.
    pub(crate) fn refresh_workspace(&mut self, ws: String) {
        os_ws_bg(vec!["refresh".into(), ws.clone()]);
        self.composer.enqueue(&ws, "user_request");
    }

    /// RETRY on a failed compose's notice: every provider may compose again, and the workspace is
    /// composed now.
    pub(crate) fn retry_compose(&mut self, notice: u64, ws: String) {
        self.ws.dismiss(notice);
        self.composer.new_chance();
        self.refresh_workspace(ws);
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
        // A menu about the workspace left behind (its tab's settings) does not follow the switch.
        self.desk.menu = None;
        self.desk.motion.scene_change(before, to, self.ws.active.switched, hues);
        self.workspace_hint(before);
        // First-run setup's tour waits for a switch (Super+Tab).
        self.onboard_seen(crate::onboard::Seen::Workspace);
        true
    }

    /// Workspace events, notices and the composer. Driven by the shared ticker; true when something
    /// visible changed.
    pub(crate) fn tick_workspaces(&mut self, input_busy: bool) -> bool {
        // A window opened, closed, moved, floated or tiled: the window read runs at once.
        let mut changed = self.ws.active.windows_changed();
        if changed {
            self.running.refresh_soon();
        }
        // A click on a window (or any focus change) never reaches the shell's surfaces: an open
        // context menu would stay. Focus moving to a window closes it, as a click elsewhere does.
        // A menu with a row being typed in stays: taking the keyboard to type is itself a focus change.
        if self.ws.active.focus_changed() && self.desk.menu.as_ref().is_some_and(|m| m.edit.is_none()) {
            self.desk.menu = None;
            changed = true;
        }
        changed |= self.poll_switch();
        if self.ws.reload_defs() {
            changed = true;
            // A new workspace: the desk takes the creation cue (cue.rs).
            self.cue_workspaces();
        }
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
            Done::Failed => {
                // A reorder that failed: the bar goes back to the numbers' order.
                self.ws.order_pending = None;
                self.show_caption(i18n::t("wsm_failed"), "", false, 3.0)
            }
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

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_workspace_carries_its_agent_instructions() {
        let d = parse_defs(&json!({ "workspaces": [
            { "name": "dev", "index": 4, "agent": "Be terse.\nAsk before <push>.", "tiles": { "policy": "fixed" } },
            { "name": "fun", "index": 5 }
        ] }));
        let line = d[0].agent_line();
        assert!(line.contains("workspace dev") && line.ends_with("Be terse. Ask before ‹push›."), "{line}");
        assert_eq!(d[1].agent_line(), "", "none: nothing is said");
    }

    #[test]
    fn a_reorder_shows_at_once_until_defs_json_has_it() {
        let d = defs();
        let real = names(&["work", "focus", "fun", "work-two", "read"]);
        assert_eq!(shown_order(&d, None), real, "by number");
        // Just dropped: the new order, before os-ws has renumbered anything.
        let want = names(&["fun", "work", "focus", "work-two", "read"]);
        assert_eq!(shown_order(&d, Some(&want)), want);
        assert!(!order_settled(&d, &want), "defs.json still has the old numbers");
        // defs.json with the new numbers: the same order, and the pending one is done with.
        let mut renumbered = d.clone();
        for (i, n) in want.iter().enumerate() {
            renumbered.iter_mut().find(|x| &x.name == n).unwrap().index = i as i64 + 1;
        }
        renumbered.sort_by_key(|x| x.index);
        assert_eq!(shown_order(&renumbered, None), want);
        assert!(order_settled(&renumbered, &want));
        // A workspace came or went meanwhile: the pending order no longer fits and is dropped.
        let fewer = names(&["fun", "work", "focus", "work-two"]);
        assert_eq!(shown_order(&d, Some(&fewer)), real);
        assert!(order_settled(&d, &fewer));
        let other = names(&["fun", "work", "focus", "work-two", "nope"]);
        assert_eq!(shown_order(&d, Some(&other)), real);
    }

    /// `hyprctl -j clients` as Hyprland writes it: windows on workspaces 1, 5 (two), 7 and 9, one on the
    /// scratchpad (a special workspace) and one not mapped yet.
    fn clients() -> Value {
        let c = |addr: &str, ws: i64, name: &str| json!({ "address": addr, "mapped": true, "hidden": false, "at": [0, 0], "size": [800, 600],
            "workspace": { "id": ws, "name": name }, "floating": false, "pinned": false, "monitor": 0, "class": "app", "title": "t", "focusHistoryID": 1 });
        let mut unmapped = c("0x7", 6, "6");
        unmapped["mapped"] = json!(false);
        json!([c("0x1", 1, "1"), c("0x2", 5, "5"), c("0x3", 5, "5"), c("0x4", 7, "7"), c("0x5", 9, "9"), c("0x6", -98, "special:scratch"), unmapped])
    }

    fn hypr_ws() -> Vec<i64> {
        crate::overview::parse(&clients(), &json!([])).wins.iter().map(|w| w.ws).collect()
    }

    #[test]
    fn numbers_in_use_without_a_definition_are_temporary() {
        let d = defs();
        // 1 and 7 are defined, the scratchpad is special, an unmapped window holds nothing yet.
        assert_eq!(temporary(&d, hypr_ws(), Some(1)), vec![5, 9]);
        // Super+6 onto an empty number: temporary while it is the active one.
        assert_eq!(temporary(&d, hypr_ws(), Some(6)), vec![5, 6, 9]);
        assert_eq!(temporary(&d, hypr_ws(), Some(2)), vec![5, 9], "a defined empty one is not temporary");
        // Without definitions the bar has no cartridges: nothing is temporary.
        assert!(temporary(&[], hypr_ws(), Some(6)).is_empty());
    }

    #[test]
    fn a_temporary_workspace_goes_when_it_is_empty_and_left() {
        let d = defs();
        // Super+Shift+5 sent a window there.
        assert_eq!(temporary(&d, [1, 5], Some(1)), vec![5]);
        // Super+5 went along, then the window closed: still there while it is on screen.
        assert_eq!(temporary(&d, [1], Some(5)), vec![5]);
        // Super+1 left it empty: Hyprland drops it, and so does the bar.
        assert!(temporary(&d, [1], Some(1)).is_empty());
        let order = with_temporary(&shown_order(&d, None), &d, &temporary(&d, [1], Some(1)));
        assert_eq!(order, shown_order(&d, None));
    }

    #[test]
    fn temporary_cartridges_sit_among_the_definitions_by_number() {
        let d = defs();
        let temps = [5, 6, 9];
        assert_eq!(with_temporary(&shown_order(&d, None), &d, &temps), names(&["work", "focus", "fun", "work-two", "#5", "#6", "read", "#9"]));
        // A reorder just dropped (not renumbered yet): each before the first definition numbered above it.
        let pending = names(&["fun", "work", "focus", "work-two", "read"]);
        assert_eq!(with_temporary(&pending, &d, &temps), names(&["fun", "work", "focus", "work-two", "#5", "#6", "read", "#9"]));
        assert_eq!(with_temporary(&shown_order(&d, None), &d, &[]), shown_order(&d, None));
        // The names are never a definition's.
        assert_eq!(temp_index(&temp_name(7)), Some(7));
        assert_eq!(temp_index("work"), None);
        assert_eq!(temp_index("#0"), None);
        assert!(!os_wsfiles::name_ok(&temp_name(7)));
    }

    #[test]
    fn keep_writes_a_plain_definition_on_its_number() {
        let d = defs();
        let (name, text) = kept_definition(5, &d, &[]).expect("5 is free");
        assert_eq!(name, "workspace-5");
        let form = os_wsfiles::parse_form(&text).expect("valid TOML");
        let (en, tr) = i18n::both("overview_ws").unwrap();
        assert_eq!((form.label_en.as_str(), form.label_tr.as_str()), (en.replace("{}", "5").as_str(), tr.replace("{}", "5").as_str()));
        assert!(form.manual, "nothing is composed for it");
        // os-ws reads it back as a definition on 5, of the default type.
        let parsed = parse_defs(&json!({ "workspaces": [{ "name": name, "index": 5, "label": { "en": form.label_en } }] }));
        assert_eq!(parsed[0].kind, WsType::default());
        assert!(text.contains("index = 5\n"));
        // A defined number, one past 9, or one a shelved definition holds: not kept.
        assert!(kept_definition(7, &d, &[]).is_none());
        assert!(kept_definition(10, &d, &[]).is_none());
        let shelved = SavedDef { name: "trip".into(), index: 5, label_en: String::new(), label_tr: String::new(), icon: String::new(), hue: None, brief: String::new() };
        assert!(kept_definition(5, &d, &[shelved]).is_none());
        // The name is free: a definition called workspace-6 makes Keep on 6 take the next copy name.
        let mut taken = d.clone();
        taken[0].name = "workspace-6".into();
        assert_eq!(kept_definition(6, &taken, &[]).map(|(n, _)| n), Some("workspace-6-2".into()));
    }

    fn defs() -> Vec<WsDef> {
        parse_defs(&json!({ "caps": {}, "workspaces": [
            { "name": "work", "index": 1, "label": { "en": "Work", "tr": "İş" }, "hue": "sky",
              "tiles": { "policy": "agent", "max": 4, "show_global": false, "pinned": [] } },
            { "name": "focus", "index": 2, "label": { "en": "Focus" }, "tiles": { "policy": "none", "show_global": false } },
            { "name": "fun", "index": 3, "label": { "en": "Fun" }, "tiles": { "show_global": false } },
            { "name": "work-two", "index": 4, "tiles": { "show_global": true } },
            { "name": "read", "index": 7, "tiles": { "show_global": false, "pinned": ["notes"] } },
            { "name": "Bad", "index": 5 }, { "name": "x", "index": 12 }
        ] }))
    }

    #[test]
    fn defs_parse() {
        let d = defs();
        assert_eq!(d.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), vec!["work", "focus", "fun", "work-two", "read"]);
        assert!(!d[0].show_global && d[3].show_global);
        assert_eq!(d[4].pinned, vec!["notes"]);
        assert_eq!(d[0].hue, Some(os_ui::style::Plate::Sky));
        assert_eq!(d[1].hue, None, "no hue: neutral");
        assert_eq!((d[0].policy.as_str(), d[0].compose_hint), ("agent", 4), "an older `max` reads as the hint");
        assert_eq!((d[1].policy.as_str(), d[2].compose_hint), ("none", 4));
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
    fn home_is_workspace_one_and_keeps_the_work_tiles() {
        // The image's Home: workspace 1 under its old name, with the dot, showing the global tiles.
        let root = include_str!("../../../image/rootfs/etc/os/workspaces/work.toml");
        for line in ["name = \"work\"", "index = 1", "icon = \"dot\"", "label = { en = \"Home\", tr = \"Ev\" }"] {
            assert!(root.contains(line), "{line}");
        }
        assert!(root.contains("show_global = true"));
        // defs.json as os-ws writes it from that file.
        let d = parse_defs(&json!({ "workspaces": [
            { "name": "work", "index": 1, "label": { "en": "Home", "tr": "Ev" }, "icon": "dot", "hue": "stone",
              "tiles": { "policy": "agent", "compose_hint": 4, "show_global": true } },
            { "name": "fun", "index": 3, "label": { "en": "Fun" }, "tiles": { "show_global": false } }
        ] }));
        // Tiles made for "work" before the rename (by id, or by their workspace field) stay on Home, with
        // the global desktop; Fun's never show there.
        let order = ids(&["notes", "ws-work-todo", "old-work-tile", "ws-fun-news"]);
        let owner_of = |id: &str| match id {
            "old-work-tile" => Some("work".to_string()),
            _ => owner(id, None, &d).map(String::from),
        };
        let on_home: Vec<String> = visible(&order, owner_of, Some(1), &d).into_iter().cloned().collect();
        assert_eq!(on_home, ids(&["notes", "ws-work-todo", "old-work-tile"]));
        assert_eq!(d[0].label_en, "Home");
        assert_eq!(crate::bar::wstabs::resolve(&d[0].icon, &d[0].name, d[0].index, || None), crate::bar::wstabs::Logo::Dot);
    }

    #[test]
    fn hidden_globals_stay_hidden_without_own_tiles() {
        let d = defs();
        let order = ids(&["notes", "weather", "ws-fun-news"]);
        assert!(shown(&order, Some(1), &d).is_empty(), "work hides globals, even with no tile of its own");
    }
}
