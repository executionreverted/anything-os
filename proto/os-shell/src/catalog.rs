//! The tile catalog (Super+T, `os-ctl tiles`, the desktop's "New tile…" and the empty desktop): an Island
//! top segment that grows out of the dock into a large panel (the Island's morph), with the categories and
//! a search line on the left and the widgets on the right, each drawn by the real tile renderer at its
//! real size on the desktop grid.
//!
//! The entries come from os-mcp (`os-mcp catalog`, catalog.rs there): read once off the UI thread when
//! the catalog first opens (again when the UI language changed), already expanded and checked, with
//! preview data standing in for their sources. A preview is bound and drawn like a tile; nothing in it
//! runs or ticks, so an open catalog asks for no frames of its own.
//!
//! Clicking a widget (or Enter) adds it: a `tile_kit` call to os-mcp with the entry's kit, params and
//! the size picked, off the UI thread. It expands locally, so no model is involved; the desktop places
//! the new tile where its layout has room, on the workspace the user is on.
//!
//! Dragging a widget places it: past a few px the panel closes and the desktop shows the widget's preview
//! under the pointer, with the tiles making room on the cell it would land on (desktop.rs `Placing`);
//! letting go adds it there, over the dock adds nothing, Esc puts it back. The panel lives on the dock's
//! layer surface and the grid on the desktop's, and a drag cannot move between Wayland surfaces: the
//! press gives the dock surface the pointer until the button is let go (the compositor's implicit grab),
//! so the dock surface reads the whole drag through window-level listeners (they see the pointer above
//! the surface too, at negative y) and hands it to the shared desktop state in desktop coordinates. Should
//! the desktop get the pointer instead, it moves the preview itself, and its release or a click places it.
//!
//! Keys: typing searches, Up/Down pick the category, Left/Right the widget, Tab its size, Enter adds
//! it (with nothing found, Enter asks the agent to make what was typed), Esc closes.
//!
//! An app workspace (wstype.rs) shows no tiles, so a widget added there would not be seen. On one, a
//! click or Enter on a widget asks "Add to which workspace?" in place of the widgets: the workspaces
//! that hold tiles, in the bar's order, each with its dot glyph (1-9, the arrows and Enter, or a click
//! pick one; Esc steps back). The widget goes to that workspace's tiles (tile_kit with its name) and
//! the footer says where, with a key to go there; the user stays where they are. With no such workspace
//! the one row is "New workspace": a name, then an empty workspace (newws.rs) is written and the widget
//! added to it. A press on an app workspace never becomes a drag (there is no grid to drop on).
use crate::island::Target;
use crate::room::dense;
use crate::segments::keycap;
use crate::i18n::Sentence;
use crate::workspaces::WsDef;
use crate::{i18n, style, Shell};
use gpui::{canvas, div, prelude::*, px, AnyElement, Context, MouseButton, ScrollHandle, SharedString};
use os_ui::icons::{icon, tip, Icon};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// How far (px) a pressed widget moves before the press is a drag.
const DRAG_START: f32 = 5.0;

const PAD: f32 = 18.0;
const SIDE_W: f32 = 200.0;
const HEAD_H: f32 = 36.0;
const CAT_H: f32 = 30.0;
const FOOT_H: f32 = 34.0;
/// Between two widgets, and under a preview before its name.
const CARD_GAP: f32 = 24.0;
/// A widget's name and its size keys under the preview (its line is the name's tooltip).
const CAPTION_H: f32 = 28.0;
/// The tallest the panel grows: the screen less the top bar and the dock.
const MAX_H: f32 = 820.0;
/// Room the dock, its caption tabs and the gap take at the bottom of the dock layer surface.
const DOCK_RESERVE: f32 = 170.0;

/// The panel's height on a screen `vh` tall whose room above the dock holds a detached panel `stand`
/// tall (room.rs): on a short screen the room decides, so it never reaches the top bar.
fn catalog_height(vh: f32, stand: f32) -> f32 {
    (vh - 150.0).clamp(360.0, MAX_H).min(crate::surfaces::DOCK_H - DOCK_RESERVE).min(stand)
}

/// One widget's preview at one size: what os-mcp expanded (the view) and the data it binds.
#[derive(Clone, Debug)]
pub(crate) struct Preview {
    pub title: String,
    pub spec: Value,
    pub state: Value,
    pub data: Option<Value>,
    pub plate: Option<os_ui::style::Plate>,
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub id: String,
    pub kit: String,
    pub name: String,
    pub about: String,
    pub category: String,
    pub sizes: Vec<String>,
    pub params: Value,
    pub plate: Option<String>,
    pub previews: Vec<(String, Preview)>,
}

impl Entry {
    fn preview(&self, size: &str) -> Option<&Preview> {
        self.previews.iter().find(|(s, _)| s == size).map(|(_, p)| p)
    }

    /// The `tile_kit` call that adds it at `size`, on workspace `ws` (None: no intent workspace).
    pub fn call(&self, size: &str, ws: Option<&str>) -> Value {
        let mut c = json!({ "kit": self.kit, "params": self.params, "size": size });
        if let Some(ws) = ws {
            c["workspace"] = json!(ws);
        }
        if let Some(p) = &self.plate {
            c["plate"] = json!(p);
        }
        c
    }

    fn hay(&self, category: &str) -> String {
        i18n::lower(&format!("{} {} {} {} {}", self.name, self.about, self.id, self.kit, category))
    }
}

/// What `os-mcp catalog` printed, parsed: the categories (id, name) and the entries.
pub(crate) fn parse(v: &Value) -> (Vec<(String, String)>, Vec<Entry>) {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let categories = v["categories"].as_array().into_iter().flatten().map(|c| (s(&c["id"]), s(&c["name"]))).collect();
    let entries = v["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let sizes: Vec<String> = e["sizes"].as_array()?.iter().filter_map(|x| x.as_str().map(String::from)).collect();
            let previews: Vec<(String, Preview)> = sizes
                .iter()
                .filter_map(|size| {
                    let p = &e["previews"][size.as_str()];
                    p.get("spec")?;
                    let preview = Preview {
                        title: s(&p["title"]),
                        spec: p["spec"].clone(),
                        state: p.get("state").cloned().unwrap_or(json!({})),
                        data: p.get("data").filter(|d| !d.is_null()).cloned(),
                        plate: os_genui::plate_for(p),
                    };
                    Some((size.clone(), preview))
                })
                .collect();
            (!previews.is_empty()).then(|| Entry {
                id: s(&e["id"]),
                kit: s(&e["kit"]),
                name: s(&e["name"]),
                about: s(&e["about"]),
                category: s(&e["category"]),
                sizes: previews.iter().map(|(size, _)| size.clone()).collect(),
                params: e["params"].clone(),
                plate: e["plate"].as_str().map(String::from),
                previews,
            })
        })
        .collect();
    (categories, entries)
}

/// A widget pressed in the panel: a click adds it, a drag places it (see the module comment).
struct Press {
    id: String,
    size: String,
    /// Where it was pressed (window coordinates) and the pointer's offset inside the preview.
    start: (f32, f32),
    grab: (f32, f32),
}

/// A worker's answer: the catalog read, or a widget added (to a workspace picked in the choice step).
enum Done {
    Loaded(Result<Value, String>, i18n::Lang),
    Added(Result<String, String>, Option<Added>),
}

/// A widget added to a workspace other than the one on screen: where it went (the footer's line).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Added {
    pub label: String,
    pub index: i64,
}

/// The "Add to which workspace?" step (see the module comment).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    /// The workspaces that hold tiles (or, with none, the one "New workspace" row), `at` highlighted.
    List { at: usize },
    /// The new workspace's name being typed.
    Name { text: String },
}

/// What a key does in the choice step.
#[derive(Debug, PartialEq)]
pub(crate) enum StepOut {
    Stay(Step),
    /// Back to the widgets.
    Back,
    /// Add to the target at this place in the list.
    To(usize),
    /// Create an empty workspace with this name, then add to it.
    Create(String),
    Ignored,
}

/// A widget waiting for its workspace.
#[derive(Clone, Debug)]
pub(crate) struct Choice {
    pub entry: Entry,
    pub size: String,
    pub step: Step,
}

/// The workspaces a widget can go to, in the bar's order (`order`, names): those that show tiles.
pub(crate) fn targets<'a>(defs: &'a [WsDef], order: &[String]) -> Vec<&'a WsDef> {
    order.iter().filter_map(|n| defs.iter().find(|d| &d.name == n)).filter(|d| crate::wstype::shows_tiles(Some(d))).collect()
}

/// Target `i` of the list: the workspace name tile_kit gets, and where the footer says it went.
pub(crate) fn chosen(targets: &[&WsDef], i: usize) -> Option<(String, Added)> {
    targets.get(i).map(|d| (d.name.clone(), Added { label: d.label().to_string(), index: d.index }))
}

/// One key in the choice step, with `n` targets in the list (0: the one row is "New workspace").
pub(crate) fn step_key(step: &Step, key: &str, typed: Option<&str>, n: usize) -> StepOut {
    match step {
        Step::List { at } => {
            let rows = n.max(1);
            let wrap = |by: isize| Step::List { at: (*at as isize + by).rem_euclid(rows as isize) as usize };
            let pick = |i: usize| if n == 0 { StepOut::Stay(Step::Name { text: String::new() }) } else { StepOut::To(i) };
            match key {
                "escape" => StepOut::Back,
                "up" | "left" => StepOut::Stay(wrap(-1)),
                "down" | "right" | "tab" => StepOut::Stay(wrap(1)),
                "enter" | "return" | "kp_enter" => pick((*at).min(rows - 1)),
                _ => match key.strip_prefix("kp_").unwrap_or(key).parse::<usize>() {
                    Ok(d) if (1..=rows.min(9)).contains(&d) => pick(d - 1),
                    _ => StepOut::Ignored,
                },
            }
        }
        // The name field is the new-workspace flow's own (Empty); its Esc goes back to the list.
        Step::Name { text } => {
            use crate::newws::{Kind, Out};
            match crate::newws::key(&crate::newws::Step::Write { kind: Kind::Empty, text: text.clone() }, key, typed, &[Kind::Empty], 0) {
                Out::Stay(crate::newws::Step::Write { text, .. }) => StepOut::Stay(Step::Name { text }),
                Out::Stay(_) | Out::Leave => StepOut::Stay(Step::List { at: 0 }),
                Out::Empty(label) => StepOut::Create(label),
                _ => StepOut::Ignored,
            }
        }
    }
}

pub(crate) struct Catalog {
    pub open: bool,
    pub query: os_ui::keyfield::KeyField,
    /// The category shown (None: all of them).
    pub cat: Option<usize>,
    /// The selected widget, an index into `shown()`.
    pub sel: usize,
    categories: Vec<(String, String)>,
    entries: Vec<Entry>,
    /// The size picked per entry id (else its first).
    sizes: Vec<(String, String)>,
    lang: Option<i18n::Lang>,
    loading: bool,
    /// The entry being added.
    adding: Option<String>,
    /// The last error (reading the catalog or adding a widget).
    pub error: Option<String>,
    /// A widget waiting for its workspace (on an app workspace).
    pub choice: Option<Choice>,
    /// Where the last widget went when that was not the workspace on screen.
    pub added: Option<Added>,
    done: Arc<Mutex<Vec<Done>>>,
    scroll: ScrollHandle,
    press: Option<Press>,
    /// Each preview's top-left corner (window coordinates) at the last frame, by entry id.
    origins: Rc<RefCell<HashMap<String, (f32, f32)>>>,
}

impl Catalog {
    pub fn new() -> Self {
        Self {
            open: false,
            query: os_ui::keyfield::KeyField::new(),
            cat: None,
            sel: 0,
            categories: Vec::new(),
            entries: Vec::new(),
            sizes: Vec::new(),
            lang: None,
            loading: false,
            adding: None,
            error: None,
            choice: None,
            added: None,
            done: Arc::default(),
            scroll: ScrollHandle::new(),
            press: None,
            origins: Rc::default(),
        }
    }

    /// The entries the category and the query let through, in catalog order.
    pub(crate) fn shown(&self) -> Vec<&Entry> {
        let q = i18n::lower(self.query.text().trim());
        let cat = self.cat.and_then(|i| self.categories.get(i)).map(|c| c.0.as_str());
        self.entries
            .iter()
            .filter(|e| cat.map_or(true, |c| e.category == c))
            .filter(|e| q.is_empty() || e.hay(self.category_name(&e.category)).contains(&q))
            .collect()
    }

    fn category_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.categories.iter().find(|c| c.0 == id).map_or(id, |c| c.1.as_str())
    }

    fn count(&self, cat: &str) -> usize {
        self.entries.iter().filter(|e| e.category == cat).count()
    }

    /// The size picked for an entry.
    pub(crate) fn size_of<'a>(&'a self, e: &'a Entry) -> &'a str {
        self.sizes.iter().find(|(id, _)| *id == e.id).map_or_else(|| e.sizes[0].as_str(), |(_, s)| s.as_str())
    }

    fn set_size(&mut self, id: &str, size: String) {
        self.sizes.retain(|(e, _)| e != id);
        self.sizes.push((id.to_string(), size));
    }

    /// The next size of the selected entry, round.
    fn cycle_size(&mut self) {
        let Some(e) = self.shown().get(self.sel).map(|e| (*e).clone()) else { return };
        let at = e.sizes.iter().position(|s| s == self.size_of(&e)).unwrap_or(0);
        self.set_size(&e.id, e.sizes[(at + 1) % e.sizes.len()].clone());
    }

    fn step_cat(&mut self, by: i32) {
        // None (all) comes before the first category.
        let n = self.categories.len() as i32 + 1;
        let at = self.cat.map_or(0, |i| i as i32 + 1);
        let next = (at + by).rem_euclid(n.max(1));
        self.cat = (next > 0).then(|| next as usize - 1);
        self.sel = 0;
        self.scroll.scroll_to_item(0);
    }

    fn step_sel(&mut self, by: i32) {
        let n = self.shown().len() as i32;
        if n == 0 {
            return;
        }
        self.sel = (self.sel as i32 + by).clamp(0, n - 1) as usize;
        self.scroll.scroll_to_item(self.sel);
    }

    /// Reads the catalog on a worker thread (os-mcp in the shell's UI language).
    fn load(&mut self) {
        let lang = i18n::lang();
        if self.loading || (self.lang == Some(lang) && !self.entries.is_empty()) {
            return;
        }
        self.loading = true;
        let done = self.done.clone();
        std::thread::spawn(move || {
            let out = std::process::Command::new(crate::os_mcp_path())
                .arg("catalog")
                .env("OS_LANG", if lang == i18n::Lang::Tr { "tr" } else { "en" })
                .stdin(std::process::Stdio::null())
                .output();
            let read = match out {
                Ok(o) if o.status.success() => serde_json::from_slice::<Value>(&o.stdout).map_err(|e| e.to_string()),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("os-mcp catalog failed").to_string()),
                Err(e) => Err(e.to_string()),
            };
            done.lock().unwrap_or_else(|e| e.into_inner()).push(Done::Loaded(read, lang));
            crate::wake::poke();
        });
    }

    /// Adds `e` at `size` through os-mcp's tile_kit, on a worker thread. False when another one is
    /// being added (nothing started).
    pub(crate) fn add(&mut self, e: &Entry, size: &str, ws: Option<String>) -> bool {
        self.add_to(e, size, ws, None, None)
    }

    /// `add`, saying where it went (`to`: a workspace not on screen) and running `before` first on the
    /// worker (writing a new workspace); its error is the add's.
    fn add_to(&mut self, e: &Entry, size: &str, ws: Option<String>, to: Option<Added>, before: Option<Before>) -> bool {
        if self.adding.is_some() {
            return false;
        }
        self.adding = Some(e.id.clone());
        self.error = None;
        self.added = None;
        let call = e.call(size, ws.as_deref()).to_string();
        let done = self.done.clone();
        std::thread::spawn(move || {
            if let Some(Err(why)) = before.map(|f| f()) {
                done.lock().unwrap_or_else(|e| e.into_inner()).push(Done::Added(Err(why), to));
                crate::wake::poke();
                return;
            }
            let out = std::process::Command::new(crate::os_mcp_path()).args(["tool", "tile_kit", &call]).stdin(std::process::Stdio::null()).output();
            let added = match out {
                Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string()),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("tile_kit failed").to_string()),
                Err(e) => Err(e.to_string()),
            };
            done.lock().unwrap_or_else(|e| e.into_inner()).push(Done::Added(added, to));
            crate::wake::poke();
        });
        true
    }
}

/// Work done on the add's worker before tile_kit (writing a new workspace).
type Before = Box<dyn FnOnce() -> Result<(), String> + Send>;

/// The press at `start` has moved far enough to `at` to be a drag.
fn dragged(start: (f32, f32), at: (f32, f32)) -> bool {
    (at.0 - start.0).abs() + (at.1 - start.1).abs() > DRAG_START
}

impl Shell {
    /// `/tiles`: opens the catalog or closes it.
    pub(crate) fn toggle_catalog(&mut self) {
        if self.island.catalog.open {
            self.close_catalog();
        } else {
            self.open_catalog();
        }
    }

    pub(crate) fn open_catalog(&mut self) {
        self.close_launcher();
        self.island.keysheet.open = false;
        self.island.sessions.close();
        self.settings_open = false;
        self.desk.menu = None;
        self.close_input();
        self.desk.focus_input = Some(false);
        let c = &mut self.island.catalog;
        c.open = true;
        c.query.clear();
        c.sel = 0;
        c.error = None;
        c.choice = None;
        c.added = None;
        c.load();
        self.fx(crate::fx::Fx::MenuOpen, None);
    }

    pub(crate) fn close_catalog(&mut self) {
        self.island.catalog.open = false;
        self.island.catalog.press = None;
        self.island.catalog.choice = None;
    }

    /// Adds a widget the user picked (a click or Enter): to the workspace on screen when it shows tiles,
    /// else the choice step asks which one.
    fn catalog_pick(&mut self, entry: Entry, size: String) {
        if self.ws_shows_tiles() {
            let ws = self.ws.current().map(|d| d.name.clone());
            self.island.catalog.add(&entry, &size, ws);
            return;
        }
        let c = &mut self.island.catalog;
        c.added = None;
        c.error = None;
        c.choice = Some(Choice { entry, size, step: Step::List { at: 0 } });
        self.fx(crate::fx::Fx::MenuOpen, None);
    }

    /// The workspaces the choice step lists, in the bar's order.
    fn catalog_targets(&self) -> Vec<&WsDef> {
        targets(&self.ws.defs, &self.ws.bar_order())
    }

    /// The choice step's answer: the waiting widget goes to target `i` (the workspace on screen stays).
    fn catalog_choose(&mut self, i: usize) {
        let Some((name, to)) = chosen(&self.catalog_targets(), i) else { return };
        let c = &mut self.island.catalog;
        // Another widget is on its way: this one waits on the list.
        if c.adding.is_some() {
            return;
        }
        let Some(choice) = c.choice.take() else { return };
        c.add_to(&choice.entry, &choice.size, Some(name), Some(to), None);
        self.fx(crate::fx::Fx::MenuSelect, None);
    }

    /// No workspace holds tiles: an empty one named `label` (the new-workspace flow's Empty) is written
    /// and synced on the worker, then the waiting widget is added to it. The user stays where they are.
    fn catalog_create(&mut self, label: &str) {
        if self.island.catalog.adding.is_some() {
            return;
        }
        let Some((name, slot, text)) = self.plan_empty_workspace(label) else { return };
        let c = &mut self.island.catalog;
        let Some(choice) = c.choice.take() else { return };
        let to = Added { label: label.trim().to_string(), index: slot };
        let ws = name.clone();
        let before: Before = Box::new(move || {
            os_wsfiles::write_definition(&ws, &text, "a new empty workspace for a tile")?;
            // os-ws writes defs.json, where os-mcp looks the workspace up.
            crate::workspaces::os_ws(&["sync"]);
            Ok(())
        });
        c.add_to(&choice.entry, &choice.size, Some(name), Some(to), Some(before));
        self.fx(crate::fx::Fx::MenuSelect, None);
    }

    /// A key while the choice step is up.
    fn catalog_choice_key(&mut self, key: &str, typed: Option<&str>) {
        let n = self.catalog_targets().len();
        let Some(step) = self.island.catalog.choice.as_ref().map(|c| c.step.clone()) else { return };
        match step_key(&step, key, typed, n) {
            StepOut::Stay(next) => {
                if let Some(c) = self.island.catalog.choice.as_mut() {
                    c.step = next;
                }
            }
            StepOut::Back => self.island.catalog.choice = None,
            StepOut::To(i) => self.catalog_choose(i),
            StepOut::Create(label) => self.catalog_create(&label),
            StepOut::Ignored => {}
        }
    }

    /// The footer's key: goes to the workspace the last widget went to, closing the catalog.
    fn catalog_go(&mut self) {
        if let Some(a) = self.island.catalog.added.take() {
            crate::hyprws::focus(a.index);
            self.close_catalog();
        }
    }

    /// The pointer moved on the catalog's surface (`x`, `y` in its coordinates; `dy` takes them to the
    /// desktop's) with the left button `held`: a pressed widget that moved far enough is picked up (the
    /// panel closes, the desktop shows it under the pointer), a held one follows. True when that changed
    /// anything.
    pub(crate) fn catalog_pointer_move(&mut self, x: f32, y: f32, dy: f32, held: bool) -> bool {
        if let Some(press) = self.island.catalog.press.as_ref() {
            if !held || !self.island.catalog.open {
                self.island.catalog.press = None;
                return false;
            }
            // An app workspace has no grid to drop on: the press stays a click (it asks where).
            if !dragged(press.start, (x, y)) || !self.ws_shows_tiles() {
                return false;
            }
            let Some(press) = self.island.catalog.press.take() else { return false };
            let c = &mut self.island.catalog;
            let Some(entry) = c.entries.iter().find(|e| e.id == press.id).cloned() else { return false };
            let cells = os_bento::parse_size(&press.size).unwrap_or((2, 1));
            c.open = false;
            self.desk.placing = Some(crate::desktop::Placing { entry, size: press.size, cells, grab: press.grab, cell: None });
            self.fx(crate::fx::Fx::DragLift, Some((x, y + dy)));
        }
        self.place_move(x, y + dy)
    }

    /// The left button was let go on the catalog's surface: a press that did not move adds its widget
    /// (to the first free hole), a held widget lands on its cell. True when that changed anything.
    pub(crate) fn catalog_pointer_up(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if let Some(press) = self.island.catalog.press.take() {
            if let Some(entry) = self.island.catalog.entries.iter().find(|e| e.id == press.id).cloned() {
                self.catalog_pick(entry, press.size);
            }
            return true;
        }
        if self.desk.placing.is_none() {
            return false;
        }
        self.place_move(x, y + dy);
        self.place_drop()
    }

    /// Takes the workers' answers. True when the catalog changed.
    pub(crate) fn tick_catalog(&mut self) -> bool {
        let done: Vec<Done> = std::mem::take(&mut *self.island.catalog.done.lock().unwrap_or_else(|e| e.into_inner()));
        if done.is_empty() {
            return false;
        }
        for d in done {
            let c = &mut self.island.catalog;
            match d {
                Done::Loaded(read, lang) => {
                    c.loading = false;
                    match read {
                        Ok(v) => {
                            (c.categories, c.entries) = parse(&v);
                            c.lang = Some(lang);
                            c.sel = 0;
                        }
                        Err(why) => c.error = Some(why),
                    }
                }
                Done::Added(result, to) => {
                    c.adding = None;
                    match result {
                        // Added to a workspace not on screen: the catalog stays and says where it went.
                        Ok(_) if to.is_some() => {
                            c.added = to;
                            self.fx(crate::fx::Fx::MenuOpen, None);
                        }
                        // The desktop places the new tile (its artifact folder appears); the catalog has done its job.
                        Ok(_) => {
                            c.open = false;
                            self.fx(crate::fx::Fx::MenuOpen, None);
                        }
                        Err(why) => {
                            c.error = Some(why);
                            // A widget dropped on the desktop: the panel comes back to say why it is not there.
                            if self.desk.landing.take().is_some() {
                                c.open = true;
                            }
                        }
                    }
                }
            }
        }
        true
    }

    /// Keys while the catalog is open (it takes every key).
    pub(crate) fn catalog_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut Context<Self>) {
        if self.island.catalog.choice.is_some() {
            self.catalog_choice_key(key, typed);
            return;
        }
        let shift = m.shift;
        let c = &mut self.island.catalog;
        match key {
            "escape" => {
                c.open = false;
                c.press = None;
            }
            "up" => c.step_cat(-1),
            "down" => c.step_cat(1),
            // Plain Left / Right walk the widgets; with Ctrl or Shift they edit the search.
            "left" if crate::field::plain(m) => c.step_sel(-1),
            "right" if crate::field::plain(m) => c.step_sel(1),
            "tab" if shift => c.step_cat(-1),
            "tab" => c.cycle_size(),
            "enter" => {
                let picked = c.shown().get(c.sel).map(|e| ((*e).clone(), c.size_of(e).to_string()));
                match picked {
                    // New tiles go on the workspace the user is on (or one picked, on an app workspace).
                    Some((e, size)) => self.catalog_pick(e, size),
                    // Nothing in the catalog: the agent makes what was typed.
                    None if !c.query.text().trim().is_empty() => {
                        let ask = format!("{}{}", i18n::t("m_new_tile_prefill"), c.query.text().trim());
                        c.open = false;
                        self.open_input();
                        self.with_input(cx, move |input, window, cx| input.set_text(&ask, window, cx));
                    }
                    None => {}
                }
            }
            _ => {
                if crate::field::key(&mut c.query, key, typed, m, cx) == os_ui::keyfield::Keyed::Changed {
                    c.sel = 0;
                    c.scroll.scroll_to_item(0);
                }
            }
        }
    }

    /// The panel: wide enough for the widest widget at its real size beside the categories, as tall as
    /// the screen allows.
    pub(crate) fn catalog_target(&self, vw: f32) -> Option<Target> {
        if !self.island.catalog.open {
            return None;
        }
        let w = (vw - 96.0).min(SIDE_W + PAD * 3.0 + self.tile_px("4x2").0 + 40.0);
        // Its own width: snapped to the panel scale it stood narrower than its categories and a 4x2 card,
        // and the cards wrapped one per row with the right half empty.
        Some(Target::new(w, self.catalog_h(), style::RADIUS_PANEL).own_width().detached())
    }

    /// The panel's height: the screen less the top bar, the dock and some air, and never taller than
    /// the dock layer surface leaves above the dock (a taller panel was cut at the surface's top edge,
    /// with the desktop showing through), nor than the room above the dock (room.rs).
    fn catalog_h(&self) -> f32 {
        catalog_height(self.screen_h(), self.stand_h(true))
    }

    /// A grid size in px on this desktop (the columns follow the screen; rows are fixed).
    fn tile_px(&self, size: &str) -> (f32, f32) {
        let (c, r) = os_bento::parse_size(size).unwrap_or((2, 1));
        let col_w = if self.desk.full.col_w > 120.0 { self.desk.full.col_w } else { 208.0 };
        let gap = crate::desktop::GAP;
        (c as f32 * col_w + (c as f32 - 1.0) * gap, r as f32 * crate::desktop::ROW_H + (r as f32 - 1.0) * gap)
    }

    /// The catalog's content, `w` wide.
    pub(crate) fn render_catalog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let h = self.catalog_h();
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let c = &self.island.catalog;
        let query = if c.query.is_empty() {
            div().flex_1().flex().items_center().gap(px(6.0)).child(div().w(px(2.0)).h(px(14.0)).bg(style::text())).child(mono(10.0, style::faint(), i18n::t("cat_search").to_string()))
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(1.0))
                .child(crate::field::view(&c.query, style::sans(), 14.0, style::text(), Some(div().flex_none().w(px(2.0)).h(px(14.0)).bg(style::text()).into_any_element())))
        };
        let search = div().h(px(dense(HEAD_H))).flex().items_center().gap(px(10.0)).child(icon(Icon::Search, 14.0, style::muted())).child(query);

        // The categories: all, then each with how many widgets it has.
        let mut cats = div().flex().flex_col().pt(px(8.0));
        let all = std::iter::once((None, i18n::t("cat_all").to_string(), c.entries.len()));
        let rows: Vec<(Option<usize>, String, usize)> = all.chain(c.categories.iter().enumerate().map(|(i, (id, name))| (Some(i), name.clone(), c.count(id)))).collect();
        for (i, name, n) in rows {
            let on = c.cat == i;
            cats = cats.child(
                div()
                    .id(SharedString::from(format!("cat-{}", i.map_or(-1, |i| i as i64))))
                    .h(px(dense(CAT_H)))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(style::RADIUS_KEY_SMALL))
                    .cursor_pointer()
                    .when(on, |d| d.bg(style::key()))
                    .hover(|s| s.bg(style::key_hover()))
                    .child(div().size(px(5.0)).rounded_full().bg(if on { style::text() } else { style::dot_off() }))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(if n == 0 { style::faint() } else { style::text() }).child(name))
                    .child(mono(10.0, style::faint(), n.to_string()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            let c = &mut this.island.catalog;
                            c.cat = i;
                            c.sel = 0;
                            c.scroll.scroll_to_item(0);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        let side = div().w(px(SIDE_W)).flex_none().flex().flex_col().child(search).child(div().h(px(1.0)).bg(style::edge())).child(cats);

        // The widgets.
        let shown: Vec<(Entry, String)> = c.shown().into_iter().map(|e| (e.clone(), c.size_of(e).to_string())).collect();
        let (sel, adding, loading) = (c.sel, c.adding.clone(), c.loading);
        let grid_h = h - dense(PAD) * 2.0 - dense(FOOT_H);
        let mut grid = div().id("catalog-grid").track_scroll(&c.scroll).flex_1().min_w_0().h(px(grid_h)).overflow_y_scroll().flex().flex_wrap().gap(px(dense(CARD_GAP))).pr(px(8.0));
        if shown.is_empty() {
            let line = if loading {
                i18n::t("cat_loading").to_string()
            } else if self.island.catalog.query.text().trim().is_empty() {
                i18n::t("cat_empty").to_string()
            } else {
                i18n::tf("cat_none", self.island.catalog.query.text().trim())
            };
            grid = grid.child(div().pt(px(12.0)).child(mono(10.0, style::faint(), line.sentence())));
        }
        let choice = self.island.catalog.choice.clone();
        let right = match &choice {
            // On an app workspace: which workspace the picked widget goes to, in place of the widgets.
            Some(choice) => self.render_choice(choice, cx),
            None => {
                for (i, (e, size)) in shown.into_iter().enumerate() {
                    grid = grid.child(self.render_card(&e, &size, i == sel, adding.as_deref() == Some(e.id.as_str()), cx));
                }
                grid.into_any_element()
            }
        };

        // Keys, the last error, and where the last widget went.
        let hint = |keys: &[&str], what: &'static str| div().flex().items_center().gap(px(4.0)).children(keys.iter().map(|k| keycap(k))).child(mono(9.0, style::faint(), i18n::t(what).to_string()).pl(px(4.0)));
        let foot = div().h(px(dense(FOOT_H))).flex().items_end().gap(px(18.0));
        let mut foot = match choice.as_ref().map(|c| &c.step) {
            Some(Step::List { .. }) => foot.child(hint(&["1-9"], "cat_k_choose")).child(hint(&["↑", "↓"], "cat_k_move")).child(hint(&["ENTER"], "cat_k_add")).child(hint(&["ESC"], "cat_k_back")),
            Some(Step::Name { .. }) => foot.child(hint(&["ENTER"], "cat_k_create")).child(hint(&["ESC"], "cat_k_back")),
            None => foot
                .child(hint(&["↑", "↓"], "cat_k_cat"))
                .child(hint(&["←", "→"], "cat_k_pick"))
                .child(hint(&["TAB"], "cat_k_size"))
                .child(hint(&["ENTER"], "cat_k_add"))
                .child(hint(&["ESC"], "cat_k_close"))
                .when(self.ws_shows_tiles(), |d| d.child(mono(9.0, style::faint(), i18n::t("cat_k_drag").to_string()))),
        };
        if let Some(err) = self.island.catalog.error.clone() {
            // red: NEEDS-YOU (the widget was not added, or the catalog could not be read).
            foot = foot.child(div().flex_1()).child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::red()).child(err));
        } else if let Some(a) = self.island.catalog.added.clone() {
            foot = foot.child(div().flex_1()).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::text()).child(i18n::tf("cat_added", &a.label)))
                    .child(crate::bar::ui::icon_key_tip("cat-go", Icon::ArrowRight, i18n::t("cat_go"), true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            cx.stop_propagation();
                            this.catalog_go();
                            cx.notify();
                        }),
                    )),
            );
        }
        div()
            .size_full()
            .p(px(dense(PAD)))
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().flex().gap(px(dense(PAD))).child(side).child(div().w(px(1.0)).h_full().bg(style::edge())).child(right))
            .child(foot)
            .into_any_element()
    }

    /// The choice step: the question, the widget's name, and the workspaces that hold tiles as rows (the
    /// categories' rows: dot glyph, name, digit key), or the new workspace's name being typed.
    fn render_choice(&self, choice: &Choice, cx: &mut Context<Self>) -> AnyElement {
        let sans = |size: f32, color: gpui::Rgba, text: String| div().min_w_0().truncate().font_family(style::sans()).text_size(px(size)).text_color(color).child(text);
        let head = div().flex().flex_col().gap(px(4.0)).child(sans(14.0, style::text(), i18n::t("cat_to_title").to_string())).child(sans(12.0, style::muted(), choice.entry.name.clone()));
        let row = |id: String, glyph: Option<crate::bar::ui::Rows>, name: String, digit: usize, on: bool| {
            let ink = if on { style::text() } else { style::muted() };
            div()
                .id(SharedString::from(id))
                .h(px(dense(CAT_H)))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(style::RADIUS_KEY_SMALL))
                .cursor_pointer()
                .when(on, |d| d.bg(style::key()))
                .hover(|s| s.bg(style::key_hover()))
                .child(match glyph {
                    Some(rows) => crate::bar::ui::glyph(rows, rows, ink, crate::bar::ui::dim()).into_any_element(),
                    None => div().flex_none().size(px(crate::bar::ui::GLYPH)).into_any_element(),
                })
                .child(div().flex_1().child(sans(13.0, style::text(), name)))
                .child(keycap(&digit.to_string()))
        };
        let mut list = div().w(px(320.0)).flex().flex_col();
        match &choice.step {
            Step::List { at } => {
                let targets: Vec<(String, Option<crate::bar::ui::Rows>)> =
                    self.catalog_targets().iter().map(|d| (d.label().to_string(), crate::bar::wstabs::mark_of(&d.icon, &d.name, d.index))).collect();
                if targets.is_empty() {
                    list = list.child(div().pb(px(8.0)).child(sans(12.0, style::muted(), i18n::t("cat_to_none").to_string()))).child(
                        row("cat-to-new".into(), Some(crate::newws::Kind::Empty.glyph()), i18n::t("cat_to_new").to_string(), 1, true).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _e, _w, cx| {
                                cx.stop_propagation();
                                if let Some(c) = this.island.catalog.choice.as_mut() {
                                    c.step = Step::Name { text: String::new() };
                                }
                                cx.notify();
                            }),
                        ),
                    );
                }
                for (i, (label, glyph)) in targets.into_iter().enumerate().take(9) {
                    list = list.child(row(format!("cat-to-{i}"), glyph, label, i + 1, i == *at).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            cx.stop_propagation();
                            this.catalog_choose(i);
                            cx.notify();
                        }),
                    ));
                }
            }
            // The name field: the search line's text and caret on a key-coloured row.
            Step::Name { text } => {
                let field = div()
                    .h(px(dense(CAT_H)))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .rounded(px(style::RADIUS_KEY_SMALL))
                    .bg(style::key())
                    .child(div().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(text.clone()))
                    .child(div().flex_none().w(px(2.0)).h(px(14.0)).bg(style::text()));
                list = list.child(div().pb(px(8.0)).child(sans(12.0, style::muted(), i18n::t("nw_name").to_string()))).child(field);
            }
        }
        div().flex_1().min_w_0().pt(px(8.0)).flex().flex_col().gap(px(16.0)).child(head).child(list).into_any_element()
    }

    /// A widget's preview at `size`: the tile it adds, drawn by the real renderer at its real size with
    /// the preview data (a picture: its keys and fields are not live). The catalog's cards and the widget
    /// held over the desktop draw it; `selected` lights its ring.
    pub(crate) fn render_preview(&self, e: &Entry, size: &str, selected: bool, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let (w, h) = self.tile_px(size);
        let p = e.preview(size)?;
        let pal = os_genui::Palette::tile();
        let path = format!("catalog-{}-{size}", e.id);
        // The body box as render_tile gives it: padding, header strip, footer and the gaps come off.
        self.desk.body.set(crate::tile::body_box(w, h));
        let spec = crate::datasrc::bind(&p.spec, p.data.as_ref(), Some(&p.state));
        let body = self.render_el(&spec, &path, true, &pal, cx);
        Some(
            div()
                .w(px(w))
                .h(px(h))
                .flex()
                .flex_col()
                .rounded(px(style::RADIUS))
                .bg(pal.bg)
                .border_1()
                .border_color(if selected { style::text() } else { pal.edge })
                .overflow_hidden()
                // The tile's header strip (tile.rs) and seam: the name and the plate's hue chip.
                .child(
                    div()
                        .flex_none()
                        .h(px(crate::tile::HEADER_H))
                        .px(px(20.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(crate::tile::header_name(&p.title.sentence(), w - 58.0, &pal))
                        .children(crate::tile::hue_chip(p.plate)),
                )
                .child(div().flex_none().h(px(1.0)).bg(pal.rule))
                .child(div().flex_1().min_h_0().flex().flex_col().pt(px(14.0)).px(px(20.0)).pb(px(17.0)).child(div().flex_1().min_h_0().overflow_hidden().child(body))),
        )
    }

    /// One widget: its preview, its name (its line in the tooltip), and its size keys. Clicking the preview adds the
    /// widget, dragging it places it on the desktop (`catalog_pointer_move`).
    fn render_card(&self, e: &Entry, size: &str, selected: bool, adding: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(preview) = self.render_preview(e, size, selected, cx) else { return div().into_any_element() };
        let (w, _) = self.tile_px(size);
        let edge_lit = os_genui::Palette::tile().edge_lit;
        let (id, call_size) = (e.id.clone(), size.to_string());
        let origins = self.island.catalog.origins.clone();
        let origin_id = e.id.clone();
        let frame = preview
            .id(SharedString::from(format!("cat-tile-{}", e.id)))
            .relative()
            .cursor_pointer()
            .hover(move |s| s.border_color(edge_lit))
            .when(adding, |d| d.opacity(0.5))
            // A cover over the body: it notes where the preview is (a drag keeps the pointer's place in it).
            .child(
                canvas(
                    move |b, _, _| {
                        origins.borrow_mut().insert(origin_id.clone(), (f32::from(b.origin.x), f32::from(b.origin.y)));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _w, cx| {
                    let at = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let c = &mut this.island.catalog;
                    c.sel = c.shown().iter().position(|x| x.id == id).unwrap_or(0);
                    let origin = c.origins.borrow().get(&id).copied().unwrap_or(at);
                    c.press = Some(Press { id: id.clone(), size: call_size.clone(), start: at, grab: (at.0 - origin.0, at.1 - origin.1) });
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        // Size keys, a strip of the widget's layouts: each its shape in cells and its name (S, M, L, XL or
        // columns × rows), the picked one lit.
        let sizes = div().flex_none().flex().gap(px(4.0)).children(e.sizes.iter().map(|s| {
            let on = s == size;
            let (id, s2) = (e.id.clone(), s.clone());
            div()
                .id(SharedString::from(format!("cat-size-{}-{s}", e.id)))
                .h(px(20.0))
                .px(px(7.0))
                .flex()
                .items_center()
                .rounded(px(style::RADIUS_KEY_SMALL))
                .border_1()
                .border_color(if on { style::text() } else { style::edge() })
                .when(on, |d| d.bg(style::key()))
                .cursor_pointer()
                .hover(|st| st.bg(style::key_hover()))
                .font_family(style::mono())
                .text_size(px(10.0))
                .text_color(if on { style::text() } else { style::muted() })
                .gap(px(5.0))
                .child(layout_glyph(s, on))
                .child(match os_bento::parse_size(s).map(crate::views::layout_name) {
                    Some(n) if !n.contains('X') => n,
                    _ => s.replace('x', "×"),
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        let c = &mut this.island.catalog;
                        c.set_size(&id, s2.clone());
                        c.sel = c.shown().iter().position(|x| x.id == id).unwrap_or(c.sel);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        }));
        let about = e.about.clone();
        let name = div()
            .id(SharedString::from(format!("cat-name-{}", e.id)))
            .flex_1()
            .min_w_0()
            .truncate()
            .font_family(style::sans())
            .text_size(px(14.0))
            .text_color(style::text())
            .child(e.name.clone())
            .when(!about.is_empty(), |d| d.tooltip(tip(about)));
        let caption = div().h(px(dense(CAPTION_H))).flex().items_center().gap(px(10.0)).child(name).child(sizes);
        div().flex_none().w(px(w.max(260.0))).flex().flex_col().gap(px(10.0)).child(frame).child(caption).into_any_element()
    }
}

/// A layout's shape for the size strip: its cells as 3 px squares, 1 px apart.
fn layout_glyph(size: &str, on: bool) -> gpui::Div {
    let (w, h) = os_bento::parse_size(size).unwrap_or((2, 1));
    let cell = |_| div().size(px(3.0)).bg(if on { style::text() } else { style::muted() });
    div().flex().flex_col().gap(px(1.0)).children((0..h).map(|_| div().flex().gap(px(1.0)).children((0..w).map(cell))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_fits_in_the_dock_surface_on_every_screen() {
        for vh in [600.0, 720.0, 768.0, 800.0, 900.0, 1080.0, 1440.0, 2160.0] {
            for pct in [75, 100, 150] {
                let band = crate::dockscale::zone(crate::dockscale::effective(pct, vh));
                let stand = crate::room::stand(crate::room::panel_room(vh, band), true);
                let h = catalog_height(vh, stand);
                assert!(h + DOCK_RESERVE <= crate::surfaces::DOCK_H, "{vh}: {h}");
                // Inside the room above the dock: never up to the top bar.
                assert!(h <= stand, "{vh} {pct}: {h} > {stand}");
                assert!(h >= 360.0 || vh < 768.0, "{vh} {pct}: {h}");
            }
        }
    }

    #[test]
    fn a_press_is_a_drag_past_a_few_px() {
        assert!(!dragged((100.0, 100.0), (103.0, 102.0)), "a click that trembles still adds");
        assert!(dragged((100.0, 100.0), (104.0, 102.0)));
        assert!(dragged((100.0, 100.0), (100.0, -40.0)), "above the dock surface (negative y) too");
    }

    fn sample() -> Value {
        json!({
            "lang": "en",
            "categories": [{ "id": "time", "name": "Time" }, { "id": "system", "name": "System" }],
            "entries": [
                { "id": "day-progress", "kit": "progress", "name": "Day progress", "about": "How much of today is gone", "category": "time",
                  "sizes": ["2x1", "2x2"], "params": { "span": "day" }, "plate": null,
                  "previews": { "2x1": { "title": "Day", "spec": { "type": "Metric" }, "state": {}, "data": { "pct": "61.4" } },
                                "2x2": { "title": "Day", "spec": { "type": "Display" }, "state": {}, "data": { "pct": "61.4" } } } },
                { "id": "sticky", "kit": "sticky", "name": "Sticky note", "about": "One note", "category": "productivity",
                  "sizes": ["2x2"], "params": {}, "plate": "yellow",
                  "previews": { "2x2": { "title": "Note", "spec": { "type": "Text" }, "state": { "note": "x" }, "data": null, "plate": "yellow" } } },
                { "id": "broken", "kit": "x", "name": "Broken", "about": "", "category": "time", "sizes": ["2x1"], "params": {}, "previews": {} }
            ]
        })
    }

    fn loaded() -> Catalog {
        let mut c = Catalog::new();
        (c.categories, c.entries) = parse(&sample());
        c
    }

    #[test]
    fn entries_without_a_preview_are_left_out() {
        let c = loaded();
        assert_eq!(c.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["day-progress", "sticky"]);
        assert_eq!(c.entries[1].previews[0].1.plate, Some(os_ui::style::Plate::Yellow));
        assert!(c.entries[1].previews[0].1.data.is_none());
        assert_eq!(c.entries[1].call("2x2", None), json!({ "kit": "sticky", "params": {}, "size": "2x2", "plate": "yellow" }));
        assert_eq!(c.entries[1].call("2x2", Some("work"))["workspace"], json!("work"), "a new tile lands on the workspace the user is on");
    }

    #[test]
    fn search_categories_and_sizes() {
        let mut c = loaded();
        assert_eq!(c.shown().len(), 2);
        c.query.set_text("TODAY");
        assert_eq!(c.shown().len(), 1, "the search ignores case and reads the line too");
        c.query.clear();
        c.step_cat(1);
        assert_eq!(c.cat, Some(0));
        assert_eq!(c.shown().iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["day-progress"]);
        c.step_cat(-1);
        c.step_cat(-1);
        assert_eq!(c.cat, Some(1), "the categories go round");
        assert!(c.shown().is_empty());
        c.cat = None;
        assert_eq!(c.size_of(&c.entries[0].clone()), "2x1");
        c.cycle_size();
        assert_eq!(c.size_of(&c.entries[0].clone()), "2x2");
        c.cycle_size();
        assert_eq!(c.size_of(&c.entries[0].clone()), "2x1", "sizes go round");
        c.step_sel(5);
        assert_eq!(c.sel, 1, "the selection stops at the last widget");
        c.step_sel(-9);
        assert_eq!(c.sel, 0);
    }

    /// home (tiles, 1), mail (apps, 2), dev (tiles, 3), old (derived apps, 4), notes (tiles, 5).
    fn defs() -> Vec<WsDef> {
        crate::workspaces::parse_defs(&json!({ "workspaces": [
            { "name": "dev", "index": 3, "type": "tiles", "label": { "en": "Dev" } },
            { "name": "home", "index": 1, "type": "tiles" },
            { "name": "mail", "index": 2, "type": "apps", "apps": ["thunderbird"], "tiles": { "policy": "none" } },
            { "name": "old", "index": 4, "apps": ["os-term"], "tiles": { "policy": "none" } },
            { "name": "notes", "index": 5 }
        ] }))
    }

    fn names(t: &[&WsDef]) -> Vec<String> {
        t.iter().map(|d| d.name.clone()).collect()
    }

    #[test]
    fn only_tile_boards_can_take_a_widget() {
        let d = defs();
        let order = crate::workspaces::shown_order(&d, None);
        assert_eq!(names(&targets(&d, &order)), ["home", "dev", "notes"], "the app workspaces (typed or derived) are left out");
        let mail = d.iter().find(|w| w.name == "mail");
        assert!(!crate::wstype::shows_tiles(mail), "on mail the catalog asks where");
        assert!(crate::wstype::shows_tiles(d.iter().find(|w| w.name == "dev")));
        assert!(crate::wstype::shows_tiles(None), "a plain workspace adds where it is");
    }

    #[test]
    fn the_list_follows_the_bar_order() {
        let d = defs();
        // By number while nothing is being reordered.
        assert_eq!(names(&targets(&d, &crate::workspaces::shown_order(&d, None))), ["home", "dev", "notes"]);
        // A reorder just sent to os-ws: the bar shows it, and so does the list.
        let pending: Vec<String> = ["notes", "mail", "home", "old", "dev"].iter().map(|s| s.to_string()).collect();
        let order = crate::workspaces::shown_order(&d, Some(pending.as_slice()));
        assert_eq!(names(&targets(&d, &order)), ["notes", "home", "dev"]);
    }

    #[test]
    fn digits_arrows_and_enter_pick_a_row() {
        let list = |at| Step::List { at };
        assert_eq!(step_key(&list(0), "1", Some("1"), 3), StepOut::To(0));
        assert_eq!(step_key(&list(0), "3", Some("3"), 3), StepOut::To(2));
        assert_eq!(step_key(&list(0), "kp_2", None, 3), StepOut::To(1));
        assert_eq!(step_key(&list(0), "4", Some("4"), 3), StepOut::Ignored, "no fourth row");
        assert_eq!(step_key(&list(0), "0", Some("0"), 3), StepOut::Ignored);
        assert_eq!(step_key(&list(0), "9", Some("9"), 12), StepOut::To(8), "digits stop at 9");
        assert_eq!(step_key(&list(0), "down", None, 3), StepOut::Stay(list(1)));
        assert_eq!(step_key(&list(0), "up", None, 3), StepOut::Stay(list(2)), "the arrows go round");
        assert_eq!(step_key(&list(2), "enter", None, 3), StepOut::To(2));
        assert_eq!(step_key(&list(1), "escape", None, 3), StepOut::Back);
        assert_eq!(step_key(&list(1), "x", Some("x"), 3), StepOut::Ignored, "typing does not search here");
    }

    #[test]
    fn the_widget_goes_to_the_chosen_workspace_not_the_one_on_screen() {
        let d = defs();
        let current = d.iter().find(|w| w.index == 2).unwrap();
        assert!(!crate::wstype::shows_tiles(Some(current)));
        let t = targets(&d, &crate::workspaces::shown_order(&d, None));
        let StepOut::To(i) = step_key(&Step::List { at: 0 }, "2", Some("2"), t.len()) else { panic!("2 picks a row") };
        let (ws, to) = chosen(&t, i).unwrap();
        assert_eq!(ws, "dev");
        assert_eq!(to, Added { label: "Dev".into(), index: 3 }, "the footer names it and its key goes to its number");
        let c = loaded();
        let call = c.entries[0].call("2x1", Some(&ws));
        assert_eq!(call["workspace"], json!("dev"));
        assert_ne!(call["workspace"], json!(current.name));
        assert!(chosen(&t, 7).is_none());
    }

    #[test]
    fn with_no_tile_board_a_new_workspace_is_named_and_takes_the_widget() {
        let d = crate::workspaces::parse_defs(&json!({ "workspaces": [
            { "name": "mail", "index": 2, "type": "apps", "apps": ["thunderbird"] }
        ] }));
        let t = targets(&d, &crate::workspaces::shown_order(&d, None));
        assert!(t.is_empty());
        // The one row is "New workspace": Enter or 1 opens its name field.
        let list = Step::List { at: 0 };
        let name = |s: &str| Step::Name { text: s.into() };
        assert_eq!(step_key(&list, "enter", None, 0), StepOut::Stay(name("")));
        assert_eq!(step_key(&list, "1", Some("1"), 0), StepOut::Stay(name("")));
        assert_eq!(step_key(&list, "2", Some("2"), 0), StepOut::Ignored);
        assert_eq!(step_key(&list, "down", None, 0), StepOut::Stay(list.clone()));
        // Typing, Esc back to the list, Enter creates.
        assert_eq!(step_key(&name("Boar"), "d", Some("d"), 0), StepOut::Stay(name("Board")));
        assert_eq!(step_key(&name("Board"), "backspace", None, 0), StepOut::Stay(name("Boar")));
        assert_eq!(step_key(&name("Board"), "escape", None, 0), StepOut::Stay(list));
        assert_eq!(step_key(&name("  "), "enter", None, 0), StepOut::Ignored);
        assert_eq!(step_key(&name(" Board "), "enter", None, 0), StepOut::Create("Board".into()));
        // What the new-workspace flow writes for it is a tile board, so the widget can land there.
        let text = crate::newws::empty_definition("board", 1, "Board");
        let form = os_wsfiles::parse_form(&text).expect("valid TOML");
        assert_eq!(form.label_en, "Board");
        let made = crate::workspaces::parse_defs(&json!({ "workspaces": [{ "name": "board", "index": 1, "label": { "en": "Board" } }] }));
        assert_eq!(names(&targets(&made, &["board".to_string()])), ["board"]);
    }
}
