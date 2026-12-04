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
use crate::island::Target;
use crate::segments::keycap;
use crate::i18n::Upper;
use crate::{i18n, style, Shell};
use gpui::{canvas, div, prelude::*, px, AnyElement, Context, MouseButton, ScrollHandle, SharedString};
use os_ui::icons::{icon, Icon};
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
/// A widget's name, its line and its size keys under the preview.
const CAPTION_H: f32 = 52.0;
/// The tallest the panel grows: the screen less the top bar and the dock.
const MAX_H: f32 = 820.0;
/// Room the dock, its caption tabs and the gap take at the bottom of the dock layer surface.
const DOCK_RESERVE: f32 = 170.0;

fn catalog_height(vh: f32) -> f32 {
    (vh - 150.0).clamp(360.0, MAX_H).min(crate::surfaces::DOCK_H - DOCK_RESERVE)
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

/// A worker's answer: the catalog read, or a widget added.
enum Done {
    Loaded(Result<Value, String>, i18n::Lang),
    Added(Result<String, String>),
}

pub(crate) struct Catalog {
    pub open: bool,
    pub query: String,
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
            query: String::new(),
            cat: None,
            sel: 0,
            categories: Vec::new(),
            entries: Vec::new(),
            sizes: Vec::new(),
            lang: None,
            loading: false,
            adding: None,
            error: None,
            done: Arc::default(),
            scroll: ScrollHandle::new(),
            press: None,
            origins: Rc::default(),
        }
    }

    /// The entries the category and the query let through, in catalog order.
    pub(crate) fn shown(&self) -> Vec<&Entry> {
        let q = i18n::lower(self.query.trim());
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
        if self.adding.is_some() {
            return false;
        }
        self.adding = Some(e.id.clone());
        self.error = None;
        let call = e.call(size, ws.as_deref()).to_string();
        let done = self.done.clone();
        std::thread::spawn(move || {
            let out = std::process::Command::new(crate::os_mcp_path()).args(["tool", "tile_kit", &call]).stdin(std::process::Stdio::null()).output();
            let added = match out {
                Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string()),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("tile_kit failed").to_string()),
                Err(e) => Err(e.to_string()),
            };
            done.lock().unwrap_or_else(|e| e.into_inner()).push(Done::Added(added));
            crate::wake::poke();
        });
        true
    }
}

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
        c.load();
        self.fx(crate::fx::Fx::MenuOpen, None);
    }

    pub(crate) fn close_catalog(&mut self) {
        self.island.catalog.open = false;
        self.island.catalog.press = None;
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
            if !dragged(press.start, (x, y)) {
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
            let ws = self.ws.current().map(|d| d.name.clone());
            let c = &mut self.island.catalog;
            if let Some(entry) = c.entries.iter().find(|e| e.id == press.id).cloned() {
                c.add(&entry, &press.size, ws);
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
                Done::Added(result) => {
                    c.adding = None;
                    match result {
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
    pub(crate) fn catalog_key(&mut self, key: &str, typed: Option<&str>, shift: bool, cx: &mut Context<Self>) {
        // New tiles go on the workspace the user is on.
        let ws = self.ws.current().map(|d| d.name.clone());
        let c = &mut self.island.catalog;
        match key {
            "escape" => {
                c.open = false;
                c.press = None;
            }
            "backspace" => {
                c.query.pop();
                c.sel = 0;
            }
            "up" => c.step_cat(-1),
            "down" => c.step_cat(1),
            "left" => c.step_sel(-1),
            "right" => c.step_sel(1),
            "tab" if shift => c.step_cat(-1),
            "tab" => c.cycle_size(),
            "enter" => {
                let picked = c.shown().get(c.sel).map(|e| ((*e).clone(), c.size_of(e).to_string()));
                match picked {
                    Some((e, size)) => {
                        c.add(&e, &size, ws);
                    }
                    // Nothing in the catalog: the agent makes what was typed.
                    None if !c.query.trim().is_empty() => {
                        let ask = format!("{}{}", i18n::t("m_new_tile_prefill"), c.query.trim());
                        c.open = false;
                        self.open_input();
                        self.with_input(cx, move |input, window, cx| input.set_text(&ask, window, cx));
                    }
                    None => {}
                }
            }
            _ => {
                if let Some(ch) = typed {
                    c.query.push_str(ch);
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
        Some(Target::new(w, self.catalog_h(), style::RADIUS_PANEL).detached())
    }

    /// The panel's height: the screen less the top bar, the dock and some air, and never taller than
    /// the dock layer surface leaves above the dock (a taller panel was cut at the surface's top edge,
    /// with the desktop showing through).
    fn catalog_h(&self) -> f32 {
        let vh = if self.desk.view_h > 0.0 { self.desk.view_h } else { 1000.0 };
        catalog_height(vh)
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
                .child(div().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(c.query.clone()))
                .child(div().flex_none().w(px(2.0)).h(px(14.0)).bg(style::text()))
        };
        let search = div().h(px(HEAD_H)).flex().items_center().gap(px(10.0)).child(icon(Icon::Search, 14.0, style::muted())).child(query);

        // The categories: all, then each with how many widgets it has.
        let mut cats = div().flex().flex_col().pt(px(8.0));
        let all = std::iter::once((None, i18n::t("cat_all").to_string(), c.entries.len()));
        let rows: Vec<(Option<usize>, String, usize)> = all.chain(c.categories.iter().enumerate().map(|(i, (id, name))| (Some(i), name.clone(), c.count(id)))).collect();
        for (i, name, n) in rows {
            let on = c.cat == i;
            cats = cats.child(
                div()
                    .id(SharedString::from(format!("cat-{}", i.map_or(-1, |i| i as i64))))
                    .h(px(CAT_H))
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
        let grid_h = h - PAD * 2.0 - FOOT_H;
        let mut grid = div().id("catalog-grid").track_scroll(&c.scroll).flex_1().min_w_0().h(px(grid_h)).overflow_y_scroll().flex().flex_wrap().gap(px(CARD_GAP)).pr(px(8.0));
        if shown.is_empty() {
            let line = if loading {
                i18n::t("cat_loading").to_string()
            } else if self.island.catalog.query.trim().is_empty() {
                i18n::t("cat_empty").to_string()
            } else {
                i18n::tf("cat_none", self.island.catalog.query.trim())
            };
            grid = grid.child(div().pt(px(12.0)).child(mono(10.0, style::faint(), line.upper())));
        }
        for (i, (e, size)) in shown.into_iter().enumerate() {
            grid = grid.child(self.render_card(&e, &size, i == sel, adding.as_deref() == Some(e.id.as_str()), cx));
        }

        // Keys and the last error.
        let hint = |keys: &[&str], what: &'static str| div().flex().items_center().gap(px(4.0)).children(keys.iter().map(|k| keycap(k))).child(mono(9.0, style::faint(), i18n::t(what).to_string()).pl(px(4.0)));
        let mut foot = div()
            .h(px(FOOT_H))
            .flex()
            .items_end()
            .gap(px(18.0))
            .child(hint(&["↑", "↓"], "cat_k_cat"))
            .child(hint(&["←", "→"], "cat_k_pick"))
            .child(hint(&["TAB"], "cat_k_size"))
            .child(hint(&["ENTER"], "cat_k_add"))
            .child(hint(&["ESC"], "cat_k_close"))
            .child(mono(9.0, style::faint(), i18n::t("cat_k_drag").to_string()));
        if let Some(err) = self.island.catalog.error.clone() {
            // red: NEEDS-YOU (the widget was not added, or the catalog could not be read).
            foot = foot.child(div().flex_1()).child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::red()).child(err));
        }
        div()
            .size_full()
            .p(px(PAD))
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().flex().gap(px(PAD)).child(side).child(div().w(px(1.0)).h_full().bg(style::edge())).child(grid))
            .child(foot)
            .into_any_element()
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
        let label = |t: &str| div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(t.upper());
        let mut footer = div().h(px(14.0)).flex().items_center().gap(px(8.0));
        if p.data.is_some() {
            footer = footer.child(div().size(px(5.0)).rounded_full().bg(pal.muted)).child(label(i18n::t("cat_live")).text_color(pal.faint));
        }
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
                        .child(crate::tile::header_name(None, &p.title.upper(), w - 58.0, &pal))
                        .child(crate::tile::hue_chip(p.plate, &pal)),
                )
                .child(div().flex_none().h(px(1.0)).bg(pal.rule))
                .child(div().flex_1().min_h_0().flex().flex_col().gap(px(12.0)).pt(px(14.0)).px(px(20.0)).pb(px(17.0)).child(div().flex_1().min_h_0().overflow_hidden().child(body)).child(footer)),
        )
    }

    /// One widget: its preview, its name and line, and its size keys. Clicking the preview adds the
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
        let caption = div()
            .h(px(CAPTION_H))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(e.name.clone()))
                    .child(sizes),
            )
            .child(div().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::muted()).child(e.about.clone()));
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
        for vh in [600.0, 800.0, 1080.0, 1440.0, 2160.0] {
            let h = catalog_height(vh);
            assert!(h + DOCK_RESERVE <= crate::surfaces::DOCK_H, "{vh}: {h}");
            assert!(h >= 360.0 || vh < 510.0);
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
        c.query = "TODAY".into();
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
}
