//! os-files: the LLM-first OS file manager.
//! GPUI front end in the OS style: black, grays, one red accent with meaning, numbered mono labels,
//! chunky modules. Redraws only on input or when the watched folder changes (1 s mtime poll).
//! Never deletes: MOVE TO ATTIC moves items to ~/attic/<secs>-<name>/ with an .attic.json manifest.
mod fsops;
mod i18n;
mod icons;
mod panel;

use fsops::Entry;
use gpui::{
    div, prelude::*, px, rgba, size, uniform_list, AnyElement, App, Bounds, ClipboardItem, Context, Div, FocusHandle, FontWeight,
    KeyDownEvent, MouseButton, MouseDownEvent, ScrollStrategy, SharedString, TitlebarOptions, UniformListScrollHandle, Window,
    WindowBounds, WindowOptions,
};
use i18n::{t, tf, Upper};
use os_ui::{chrome, style};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const HEADER_H: f32 = 40.0;
const PAD: f32 = 14.0;
const GAP: f32 = 10.0;
const SIDEBAR_W: f32 = 188.0;
const ROW_H: f32 = 30.0;
const COLS_H: f32 = 28.0;
const CELL_W: f32 = 116.0;
const CELL_H: f32 = 104.0;
const INNER: f32 = 8.0;
const MENU_W: f32 = 252.0;
const MENU_ITEM_H: f32 = 32.0;
const MENU_HEAD_H: f32 = 28.0;
const MENU_SEP_H: f32 = 9.0;

#[derive(Clone, Copy, PartialEq)]
enum View {
    List,
    Grid,
}

#[derive(Clone)]
enum Act {
    Open(PathBuf),
    Terminal(PathBuf),
    CopyPath(PathBuf),
    Rename(PathBuf),
    NewFolder,
    Ask(PathBuf),
    Attach(PathBuf),
    Attic(PathBuf),
}

struct MenuItem {
    label: &'static str,
    /// None draws a separator.
    act: Option<Act>,
    danger: bool,
}

struct Menu {
    x: f32,
    y: f32,
    title: String,
    items: Vec<MenuItem>,
}

struct Rename {
    path: PathBuf,
    text: String,
    /// The whole name is selected: the first typed character replaces it.
    fresh: bool,
}

struct Status {
    text: String,
    bad: bool,
    until: Instant,
}

struct Files {
    cwd: PathBuf,
    entries: Vec<Entry>,
    /// Indices into `entries` after the hidden/filter pass.
    visible: Vec<usize>,
    /// Index into `visible`.
    sel: Option<usize>,
    show_hidden: bool,
    view: View,
    filter: String,
    rename: Option<Rename>,
    menu: Option<Menu>,
    status: Option<Status>,
    error: Option<String>,
    mtime: Option<SystemTime>,
    places: Vec<(&'static str, PathBuf)>,
    grid_cols: usize,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    panel: panel::Panel,
}

fn places() -> Vec<(&'static str, PathBuf)> {
    let h = fsops::home();
    let all = [
        ("home", h.clone()),
        ("desktop", h.join("Desktop")),
        ("documents", h.join("Documents")),
        ("downloads", h.join("Downloads")),
        ("artifacts", h.join("artifacts")),
        ("attic", h.join("attic")),
        ("root", PathBuf::from("/")),
    ];
    all.into_iter().filter(|(_, p)| p.is_dir()).collect()
}

/// A chunky module: tile background, 1px edge, 1px lit top bevel.
fn module() -> Div {
    div()
        .relative()
        .rounded(px(style::RADIUS))
        .bg(style::tile())
        .border_1()
        .border_color(style::edge())
        .child(div().absolute().top(px(-1.0)).left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(style::bevel()))
}

fn label(text: impl Into<SharedString>, color: gpui::Rgba) -> Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

fn transparent() -> gpui::Rgba {
    rgba(0x00000000)
}

impl Files {
    fn new(start: PathBuf, select: Option<String>, cx: &mut Context<Self>) -> Self {
        // Watch the current folder: one cheap stat per second, redraw only when something changed.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(1000)).await;
            if this.update(cx, |v, cx| v.tick(cx)).is_err() {
                break;
            }
        })
        .detach();
        let mut me = Self {
            cwd: start.clone(),
            entries: Vec::new(),
            visible: Vec::new(),
            sel: None,
            show_hidden: false,
            view: View::List,
            filter: String::new(),
            rename: None,
            menu: None,
            status: None,
            error: None,
            mtime: None,
            places: Vec::new(),
            grid_cols: 4,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            panel: panel::Panel::new(),
        };
        me.navigate(start, select);
        me
    }

    // ---------- state ----------

    fn navigate(&mut self, dir: PathBuf, select: Option<String>) {
        self.cwd = dir;
        self.drop_panel();
        self.filter.clear();
        self.rename = None;
        self.menu = None;
        self.reload(select);
        self.scroll.scroll_to_item(self.sel.unwrap_or(0), ScrollStrategy::Top);
    }

    fn selected_name(&self) -> Option<String> {
        self.selected().map(|e| e.name.clone())
    }

    fn reload(&mut self, keep: Option<String>) {
        self.places = places();
        self.panel.stale = true;
        self.mtime = fsops::dir_mtime(&self.cwd);
        match fsops::list(&self.cwd) {
            Ok(list) => {
                self.entries = list;
                self.error = None;
            }
            Err(e) => {
                self.entries.clear();
                self.error = Some(e.to_string());
            }
        }
        self.refilter(keep);
    }

    fn refilter(&mut self, keep: Option<String>) {
        let needle = self.filter.to_lowercase();
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| (self.show_hidden || !e.hidden) && (needle.is_empty() || e.name.to_lowercase().contains(&needle)))
            .map(|(i, _)| i)
            .collect();
        let kept = keep.and_then(|name| self.visible.iter().position(|&i| self.entries[i].name == name));
        self.sel = kept.or(if self.visible.is_empty() { None } else { Some(0) });
    }

    fn selected(&self) -> Option<&Entry> {
        self.sel.and_then(|s| self.visible.get(s)).map(|&i| &self.entries[i])
    }

    fn entry_at(&self, vis: usize) -> Option<&Entry> {
        self.visible.get(vis).map(|&i| &self.entries[i])
    }

    fn set_status(&mut self, text: impl Into<String>, bad: bool) {
        self.status = Some(Status { text: text.into(), bad, until: Instant::now() + Duration::from_millis(if bad { 4000 } else { 2200 }) });
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut dirty = false;
        if self.status.as_ref().map_or(false, |s| Instant::now() >= s.until) {
            self.status = None;
            dirty = true;
        }
        if !self.cwd.is_dir() {
            // The folder went away: fall back to the nearest existing ancestor.
            let mut p = self.cwd.clone();
            while !p.is_dir() && p.pop() {}
            if !p.is_dir() {
                p = fsops::home();
            }
            self.navigate(p, None);
            dirty = true;
        } else if fsops::dir_mtime(&self.cwd) != self.mtime && self.rename.is_none() {
            let keep = self.selected_name();
            self.reload(keep);
            dirty = true;
        }
        if dirty {
            cx.notify();
        }
    }

    fn reveal(&self) {
        if let Some(s) = self.sel {
            let row = if self.view == View::Grid { s / self.grid_cols.max(1) } else { s };
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    fn move_sel(&mut self, delta: isize) {
        if self.visible.is_empty() {
            return;
        }
        let max = self.visible.len() as isize - 1;
        let cur = self.sel.map(|s| s as isize).unwrap_or(-1);
        let next = if cur < 0 { 0 } else { (cur + delta).clamp(0, max) };
        self.sel = Some(next as usize);
        self.reveal();
    }

    fn open(&mut self, path: &Path, is_dir: bool) {
        if is_dir {
            self.navigate(path.to_path_buf(), None);
        } else {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match fsops::open_file(path) {
                Ok(()) => self.set_status(format!("{} · {name}", t("opening")), false),
                Err(e) => self.set_status(format!("{} · {e}", t("error")), true),
            }
        }
    }

    fn open_selected(&mut self) {
        if let Some(e) = self.selected().cloned() {
            self.open(&e.path, e.is_dir);
        }
    }

    fn go_up(&mut self) {
        let Some(parent) = self.cwd.parent().map(Path::to_path_buf) else { return };
        let came_from = self.cwd.file_name().map(|n| n.to_string_lossy().into_owned());
        self.navigate(parent, came_from);
        self.reveal();
    }

    fn start_rename(&mut self, path: PathBuf) {
        let text = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.rename = Some(Rename { path, text, fresh: true });
    }

    fn commit_rename(&mut self) {
        let Some(r) = self.rename.take() else { return };
        match fsops::rename(&r.path, &r.text) {
            Ok(to) => {
                let name = to.file_name().map(|n| n.to_string_lossy().into_owned());
                self.reload(name);
                self.reveal();
                if to != r.path {
                    self.set_status(t("renamed"), false);
                }
            }
            Err(fsops::RenameError::Invalid) => self.set_status(t("bad_name"), true),
            Err(fsops::RenameError::Exists) => self.set_status(t("exists"), true),
            Err(fsops::RenameError::Io(e)) => self.set_status(format!("{} · {e}", t("error")), true),
        }
    }

    fn run(&mut self, act: Act, cx: &mut Context<Self>) {
        self.menu = None;
        match act {
            Act::Open(p) => {
                let is_dir = p.is_dir();
                self.open(&p, is_dir);
            }
            Act::Terminal(dir) => match fsops::open_terminal(&dir) {
                Ok(()) => self.set_status(format!("{} · {}", t("opening"), t("m_terminal")), false),
                Err(e) => self.set_status(format!("{} · {e}", t("error")), true),
            },
            Act::CopyPath(p) => {
                cx.write_to_clipboard(ClipboardItem::new_string(p.to_string_lossy().into_owned()));
                self.set_status(t("copied"), false);
            }
            Act::Rename(p) => self.start_rename(p),
            Act::NewFolder => match fsops::new_folder(&self.cwd, t("new_folder_name")) {
                Ok(p) => {
                    self.filter.clear();
                    self.reload(p.file_name().map(|n| n.to_string_lossy().into_owned()));
                    self.reveal();
                    self.start_rename(p);
                }
                Err(e) => self.set_status(format!("{} · {e}", t("error")), true),
            },
            Act::Ask(p) => match fsops::ask_agent(&p) {
                Ok(()) => self.set_status(t("sent_agent"), false),
                Err(e) => self.set_status(format!("{} · {e}", t("error")), true),
            },
            Act::Attach(p) => match fsops::attach_to_agent(&p) {
                Ok(()) => self.set_status(t("attached_orb"), false),
                Err(e) => self.set_status(format!("{} · {e}", t("error")), true),
            },
            Act::Attic(p) => {
                let next = self.sel.and_then(|s| self.entry_at(s + 1).or_else(|| s.checked_sub(1).and_then(|s| self.entry_at(s)))).map(|e| e.name.clone());
                match fsops::move_to_attic(&p) {
                    Ok(_) => {
                        self.reload(next);
                        self.set_status(t("moved_attic"), false);
                    }
                    Err(e) => self.set_status(format!("{} · {e}", t("error")), true),
                }
            }
        }
        cx.notify();
    }

    /// Context menu for an item (Some) or for the current folder (None).
    fn open_menu(&mut self, target: Option<Entry>, x: f32, y: f32) {
        let mut items = Vec::new();
        let item = |label, act| MenuItem { label, act: Some(act), danger: false };
        let sep = || MenuItem { label: "", act: None, danger: false };
        let title;
        match target {
            Some(e) => {
                title = e.name.clone();
                let term_dir = if e.is_dir { e.path.clone() } else { self.cwd.clone() };
                items.push(item("m_open", Act::Open(e.path.clone())));
                items.push(item("m_terminal", Act::Terminal(term_dir)));
                items.push(item("m_copy_path", Act::CopyPath(e.path.clone())));
                items.push(sep());
                items.push(item("m_rename", Act::Rename(e.path.clone())));
                items.push(item("m_new_folder", Act::NewFolder));
                items.push(item("m_ask", Act::Ask(e.path.clone())));
                items.push(item("m_attach", Act::Attach(e.path.clone())));
                items.push(sep());
                items.push(MenuItem { label: "m_attic", act: Some(Act::Attic(e.path.clone())), danger: true });
            }
            None => {
                title = self.cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
                items.push(item("m_terminal", Act::Terminal(self.cwd.clone())));
                items.push(item("m_copy_path", Act::CopyPath(self.cwd.clone())));
                items.push(item("m_new_folder", Act::NewFolder));
                items.push(item("m_ask", Act::Ask(self.cwd.clone())));
                items.push(item("m_attach", Act::Attach(self.cwd.clone())));
            }
        }
        self.menu = Some(Menu { x, y, title, items });
    }

    /// Context menu from the keyboard (Shift+F10 / Menu key), placed near the selected item.
    fn key_menu(&mut self) {
        let x = PAD + SIDEBAR_W + GAP + 60.0;
        let y = match (self.view, self.sel) {
            (View::List, Some(s)) => HEADER_H + PAD + INNER + COLS_H + 4.0 + (s.min(14) as f32 + 1.0) * ROW_H,
            (View::Grid, Some(s)) => HEADER_H + PAD + INNER + 4.0 + ((s / self.grid_cols.max(1)).min(4) as f32 + 0.8) * CELL_H,
            _ => HEADER_H + PAD + 40.0,
        };
        let target = self.selected().cloned();
        self.open_menu(target, x, y);
    }

    // ---------- input ----------

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        let typed = ks.key_char.clone().filter(|c| !m.control && !m.alt && !m.platform && !c.chars().any(char::is_control));

        // Inline rename owns the keyboard.
        if let Some(r) = self.rename.as_mut() {
            match key {
                "enter" => self.commit_rename(),
                "escape" => self.rename = None,
                "backspace" if m.control || m.alt || r.fresh => {
                    r.text.clear();
                    r.fresh = false;
                }
                "backspace" => {
                    r.text.pop();
                }
                "u" if m.control => r.text.clear(),
                "a" if m.control => r.fresh = true,
                "left" | "right" | "end" | "home" => r.fresh = false,
                _ => {
                    if let Some(c) = typed {
                        if r.fresh {
                            r.text.clear();
                            r.fresh = false;
                        }
                        r.text.push_str(&c);
                    }
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // An open menu: Esc closes, digits pick a numbered item.
        if let Some(menu) = &self.menu {
            if key == "escape" {
                self.menu = None;
            } else if let Some(d) = key.parse::<usize>().ok().filter(|d| *d >= 1) {
                let act = menu.items.iter().filter_map(|i| i.act.clone()).nth(d - 1);
                if let Some(act) = act {
                    self.run(act, cx);
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        let grid = self.view == View::Grid;
        let cols = self.grid_cols.max(1) as isize;
        match key {
            "up" if m.alt => self.go_up(),
            "left" if m.alt => self.go_up(),
            "up" => self.move_sel(if grid { -cols } else { -1 }),
            "down" => self.move_sel(if grid { cols } else { 1 }),
            "left" if grid => self.move_sel(-1),
            "right" if grid => self.move_sel(1),
            "pageup" => self.move_sel(if grid { -cols * 4 } else { -12 }),
            "pagedown" => self.move_sel(if grid { cols * 4 } else { 12 }),
            "home" => self.move_sel(-(self.visible.len() as isize)),
            "end" => self.move_sel(self.visible.len() as isize),
            "enter" => self.open_selected(),
            "f10" if m.shift => self.key_menu(),
            "menu" | "contextmenu" | "apps" => self.key_menu(),
            "f2" => {
                if let Some(e) = self.selected() {
                    let p = e.path.clone();
                    self.start_rename(p);
                }
            }
            "backspace" => {
                if self.filter.is_empty() {
                    self.go_up();
                } else {
                    self.filter.pop();
                    let keep = self.selected_name();
                    self.refilter(keep);
                    self.reveal();
                }
            }
            "escape" => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    let keep = self.selected_name();
                    self.refilter(keep);
                    self.reveal();
                } else {
                    self.hide_panel();
                }
            }
            "space" if self.filter.is_empty() => {
                if self.panel.open {
                    self.hide_panel();
                } else {
                    self.show_panel();
                }
            }
            "h" if m.control => {
                self.show_hidden = !self.show_hidden;
                let keep = self.selected_name();
                self.refilter(keep);
                self.reveal();
            }
            "l" if m.control => {
                self.view = if grid { View::List } else { View::Grid };
                self.reveal();
            }
            _ => {
                let Some(c) = typed else { return };
                if c == " " && self.filter.is_empty() {
                    return;
                }
                self.filter.push_str(&c);
                self.refilter(None);
                self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Mouse down on an item: select; double click opens; right click opens the item menu.
    fn item_mouse(&mut self, vis: usize, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.menu = None;
        if self.rename.as_ref().map_or(false, |r| Some(&r.path) != self.entry_at(vis).map(|e| &e.path)) {
            self.commit_rename();
        }
        self.sel = Some(vis);
        if ev.button == MouseButton::Right {
            let e = self.entry_at(vis).cloned();
            self.open_menu(e, f32::from(ev.position.x), f32::from(ev.position.y));
        } else if ev.click_count >= 2 && self.rename.is_none() {
            self.open_selected();
        } else if self.rename.is_none() {
            // Single click: the detail panel slides in from the right (or crossfades to this item if open).
            self.show_panel();
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ---------- rendering ----------

    fn render_header(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        // Breadcrumb: "~" for home, then the remaining components; long paths keep the last segments.
        let home = fsops::home();
        let mut crumbs: Vec<(String, PathBuf)> = Vec::new();
        let rest = if let Ok(rel) = self.cwd.strip_prefix(&home) {
            crumbs.push(("~".into(), home.clone()));
            rel.to_path_buf()
        } else {
            crumbs.push(("/".into(), PathBuf::from("/")));
            self.cwd.strip_prefix("/").map(Path::to_path_buf).unwrap_or_default()
        };
        let mut acc = crumbs[0].1.clone();
        for c in rest.components() {
            acc.push(c);
            crumbs.push((c.as_os_str().to_string_lossy().into_owned(), acc.clone()));
        }
        let skip = crumbs.len().saturating_sub(6);
        let last = crumbs.len() - 1;
        let mut path_el = div().flex().items_center().gap(px(2.0)).min_w_0().overflow_hidden();
        if skip > 0 {
            path_el = path_el.child(label("…", style::faint()).px(px(4.0)));
        }
        let mut prev_root = skip == 0;
        for (i, (name, path)) in crumbs.into_iter().enumerate().skip(skip) {
            if i > skip && !prev_root {
                path_el = path_el.child(label("/", style::faint()));
            }
            prev_root = name == "/";
            let is_last = i == last;
            path_el = path_el.child(
                div()
                    .id(SharedString::from(format!("crumb-{i}")))
                    .flex_none()
                    .px(px(5.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .font_family(style::mono())
                    .text_size(px(11.0))
                    .text_color(if is_last { style::text() } else { style::muted() })
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key_hover()).text_color(style::text()))
                    .active(|s| s.bg(style::faint()))
                    .child(name)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.navigate(path.clone(), None);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }

        let count = self.visible.len();
        let right_text = match &self.status {
            Some(s) => label(s.text.clone(), if s.bad { style::red() } else { style::text() }),
            None => label(if count == 1 { t("item_one").to_string() } else { tf("items", count) }, style::faint()),
        };
        let filter_chip = (!self.filter.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(8.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge_lit())
                .child(label(t("filter"), style::muted()))
                .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(self.filter.clone()))
                .child(div().w(px(6.0)).h(px(12.0)).bg(style::red()))
        });
        let keycap = |id: &'static str, text: &'static str, active: bool, view: View| {
            div()
                .id(id)
                .h(px(24.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .rounded(px(8.0))
                .border_1()
                .border_color(if active { style::edge_lit() } else { style::edge() })
                .bg(if active { style::key_hover() } else { style::key() })
                .font_family(style::mono())
                .text_size(px(style::size::LABEL))
                .text_color(if active { style::text() } else { style::faint() })
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .active(|s| s.bg(style::faint()))
                .child(text)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.view = view;
                        this.reveal();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        };

        div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(PAD + 2.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .border_b_1()
            .border_color(style::edge())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .min_w_0()
                    .flex_1()
                    .child(div().flex_none().size(px(6.0)).rounded_full().bg(if focused { style::red() } else { style::faint() }))
                    .child(div().flex_none().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(t("files")))
                    .child(path_el),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .children(filter_chip)
                    .child(right_text.mr(px(6.0)))
                    .child(keycap("view-list", t("list"), self.view == View::List, View::List))
                    .child(keycap("view-grid", t("grid"), self.view == View::Grid, View::Grid))
                    .child(chrome::window_controls()),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.places.iter().enumerate().map(|(i, (key, path))| {
            let active = &self.cwd == path;
            let path = path.clone();
            div()
                .id(SharedString::from(format!("place-{i}")))
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(10.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .cursor_pointer()
                .when(active, |d| d.bg(style::key()))
                .hover(|s| s.bg(style::key_hover()))
                .active(|s| s.bg(style::faint()))
                .child(label(format!("{:02}", i + 1), if active { style::muted() } else { style::faint() }).flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(style::mono())
                        .text_size(px(11.0))
                        .text_color(if active { style::text() } else { style::muted() })
                        .when(active, |d| d.font_weight(FontWeight::BOLD))
                        .child(t(key)),
                )
                .when(active, |d| d.child(div().flex_none().size(px(4.0)).rounded_full().bg(style::text())))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.navigate(path.clone(), None);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });
        let hidden = self.show_hidden;
        module()
            .w(px(SIDEBAR_W))
            .flex_none()
            .flex()
            .flex_col()
            .p(px(INNER))
            .child(label(t("places"), style::faint()).px(px(10.0)).pt(px(8.0)).pb(px(8.0)))
            .children(rows)
            .child(div().flex_1())
            .child(
                div()
                    .id("hidden-toggle")
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key_hover()))
                    .child(label(format!("CTRL+H · {}", t("hidden")), style::faint()))
                    .child(label(if hidden { t("on") } else { t("off") }, if hidden { style::text() } else { style::faint() }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.show_hidden = !this.show_hidden;
                            let keep = this.selected_name();
                            this.refilter(keep);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
    }

    /// The name, or the inline rename field when this entry is being renamed.
    fn name_el(&self, e: &Entry, size_px: f32, center: bool) -> AnyElement {
        if let Some(r) = self.rename.as_ref().filter(|r| r.path == e.path) {
            return div()
                .flex()
                .items_center()
                .when(center, |d| d.justify_center())
                .min_w_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(5.0))
                .bg(style::bg())
                .border_1()
                .border_color(style::edge_lit())
                .font_family(style::sans())
                .text_size(px(size_px))
                .text_color(style::text())
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().when(r.fresh, |d| d.bg(style::faint())).child(r.text.clone()))
                .child(div().flex_none().w(px(2.0)).h(px(size_px + 2.0)).bg(style::red()))
                .into_any_element();
        }
        div()
            .min_w_0()
            .truncate()
            .when(center, |d| d.text_center())
            .font_family(style::sans())
            .text_size(px(size_px))
            .text_color(if e.hidden { style::muted() } else { style::text() })
            .child(e.name.clone())
            .into_any_element()
    }

    fn list_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        range
            .filter_map(|vis| {
                let e = self.entry_at(vis)?.clone();
                let selected = self.sel == Some(vis);
                let size = if e.is_dir { "—".to_string() } else { fsops::human_size(e.size) };
                let modified = e.modified.map(fsops::format_time).unwrap_or_else(|| "—".into());
                Some(
                    div()
                        .id(SharedString::from(format!("row-{vis}")))
                        .w_full()
                        .h(px(ROW_H))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(if selected { style::edge_lit() } else { transparent() })
                        .when(selected, |d| d.bg(style::key_hover()))
                        .when(!selected, |d| d.hover(|s| s.bg(style::key())))
                        .child(div().flex_none().w(px(22.0)).flex().justify_center().child(icons::icon(
                            e.kind,
                            2.0,
                            if selected || e.is_dir { style::text() } else { style::muted() },
                            transparent(),
                        )))
                        .child(div().flex_1().min_w_0().child(self.name_el(&e, 13.0, false)))
                        .child(label(size, style::muted()).flex_none().w(px(76.0)).text_right())
                        .child(label(modified, style::faint()).flex_none().w(px(120.0)).text_right())
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _w, cx| this.item_mouse(vis, ev, cx)))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _w, cx| this.item_mouse(vis, ev, cx)))
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn grid_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cols = self.grid_cols.max(1);
        range
            .map(|row| {
                let cells: Vec<AnyElement> = (row * cols..((row + 1) * cols).min(self.visible.len()))
                    .filter_map(|vis| {
                        let e = self.entry_at(vis)?.clone();
                        let selected = self.sel == Some(vis);
                        Some(
                            div()
                                .id(SharedString::from(format!("cell-{vis}")))
                                .w(px(CELL_W - 6.0))
                                .h(px(CELL_H - 6.0))
                                .relative()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(12.0))
                                .px(px(8.0))
                                .rounded(px(style::RADIUS))
                                .border_1()
                                .border_color(if selected { style::edge_lit() } else { transparent() })
                                .when(selected, |d| {
                                    d.bg(style::key_hover()).child(
                                        div().absolute().top(px(-1.0)).left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(style::bevel()),
                                    )
                                })
                                .when(!selected, |d| d.hover(|s| s.bg(style::key())))
                                .child(icons::icon(
                                    e.kind,
                                    4.0,
                                    if selected || e.is_dir { style::text() } else { style::muted() },
                                    style::dot_off_tile(),
                                ))
                                .child(div().w_full().min_w_0().flex().justify_center().child(self.name_el(&e, 12.0, true)))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _w, cx| this.item_mouse(vis, ev, cx)))
                                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _w, cx| this.item_mouse(vis, ev, cx)))
                                .into_any_element(),
                        )
                    })
                    .collect();
                div().w_full().h(px(CELL_H)).flex().gap(px(6.0)).children(cells).into_any_element()
            })
            .collect()
    }

    fn render_main(&mut self, cx: &mut Context<Self>) -> Div {
        let body: AnyElement = if let Some(err) = &self.error {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(label(t("cant_read"), style::red()))
                .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::faint()).child(err.clone()))
                .into_any_element()
        } else if self.visible.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(label(if self.filter.is_empty() { t("empty") } else { t("no_match") }, style::faint()))
                .into_any_element()
        } else if self.view == View::List {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(COLS_H))
                        .flex_none()
                        .px(px(11.0))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .border_b_1()
                        .border_color(style::edge())
                        .child(div().w(px(22.0)).flex_none())
                        .child(label(t("name"), style::faint()).flex_1())
                        .child(label(t("size"), style::faint()).flex_none().w(px(76.0)).text_right())
                        .child(label(t("modified"), style::faint()).flex_none().w(px(120.0)).text_right()),
                )
                .child(
                    uniform_list("list", self.visible.len(), cx.processor(|this, range: Range<usize>, _w, cx| this.list_rows(range, cx)))
                        .track_scroll(&self.scroll)
                        .flex_1()
                        .pt(px(4.0)),
                )
                .into_any_element()
        } else {
            let rows = self.visible.len().div_ceil(self.grid_cols.max(1));
            uniform_list("grid", rows, cx.processor(|this, range: Range<usize>, _w, cx| this.grid_rows(range, cx)))
                .track_scroll(&self.scroll)
                .flex_1()
                .pt(px(4.0))
                .into_any_element()
        };
        module()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .p(px(INNER))
            .child(body)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                    this.open_menu(None, f32::from(ev.position.x), f32::from(ev.position.y));
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev, _w, cx| {
                    this.menu = None;
                    if this.rename.is_some() {
                        this.commit_rename();
                    } else {
                        this.hide_panel();
                    }
                    cx.notify();
                }),
            )
    }

    fn render_menu(&self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.menu.as_ref()?;
        let h = 12.0 + MENU_HEAD_H + m.items.iter().map(|i| if i.act.is_some() { MENU_ITEM_H } else { MENU_SEP_H }).sum::<f32>();
        let x = m.x.min(vw - MENU_W - 8.0).max(8.0);
        let y = if m.y + h + 8.0 < vh { m.y } else { (m.y - h).max(8.0) };
        let mut n = 0;
        let rows: Vec<AnyElement> = m
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let Some(act) = it.act.clone() else {
                    return div().h(px(MENU_SEP_H)).flex().items_center().px(px(10.0)).child(div().h(px(1.0)).w_full().bg(style::edge())).into_any_element();
                };
                n += 1;
                div()
                    .id(SharedString::from(format!("menu-{i}")))
                    .h(px(MENU_ITEM_H))
                    .px(px(10.0))
                    .rounded(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key_hover()))
                    .active(|s| s.bg(style::faint()))
                    .child(label(format!("{n:02}"), style::faint()).flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(style::mono())
                            .text_size(px(11.0))
                            .text_color(if it.danger { style::red() } else { style::text() })
                            .child(t(it.label)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.run(act.clone(), cx);
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .id("menu-catcher")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _e, _w, cx| {
                        this.menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("context-menu")
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(MENU_W))
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .rounded(px(style::RADIUS))
                        .bg(style::tile())
                        .border_1()
                        .border_color(rgba(0x3a3a3aff))
                        .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                        .on_mouse_down(MouseButton::Right, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                        .child(div().absolute().top(px(-1.0)).left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(style::bevel()))
                        .child(
                            div()
                                .h(px(MENU_HEAD_H))
                                .px(px(10.0))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(div().flex_none().size(px(5.0)).rounded_full().bg(style::red()))
                                .child(label(m.title.upper(), style::muted()).min_w_0().truncate()),
                        )
                        .children(rows),
                )
                .into_any_element(),
        )
    }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        self.panel_frame(window);
        let shift = self.panel_shift();
        // Grid columns follow the main module width (minus padding, borders and the panel's share).
        let main_w = vw - PAD * 2.0 - SIDEBAR_W - GAP - 2.0 - INNER * 2.0 - shift;
        let cols = ((main_w + 6.0) / CELL_W).floor().max(1.0) as usize;
        if cols != self.grid_cols {
            self.grid_cols = cols;
            self.reveal();
        }
        let focused = self.focus.is_focused(window);
        let header = self.render_header(focused, cx);
        let sidebar = self.render_sidebar(cx);
        let main = self.render_main(cx).mr(px(shift));
        let detail = self.render_panel(vw, vh - HEADER_H, cx);
        let hint = self.rename.as_ref().map(|_| {
            div()
                .absolute()
                .bottom(px(PAD + 8.0))
                .right(px(PAD + 12.0))
                .child(label(t("rename_hint"), style::muted()))
        });
        let menu = self.render_menu(vw, vh, cx);
        div()
            .id("os-files")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(style::bg())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| this.on_key(ev, cx)))
            .child(header)
            .child(div().relative().flex_1().min_h_0().flex().gap(px(GAP)).p(px(PAD)).child(sidebar).child(main).children(detail))
            .children(hint)
            .children(menu)
    }
}

/// Start directory from the first CLI argument (a file selects it in its folder); default $HOME.
fn start_location() -> (PathBuf, Option<String>) {
    let arg = std::env::args().skip(1).find(|a| !a.starts_with("--"));
    if let Some(a) = arg {
        let p = PathBuf::from(&a);
        let p = if p.is_absolute() { p } else { std::env::current_dir().unwrap_or_else(|_| fsops::home()).join(p) };
        let p = std::fs::canonicalize(&p).unwrap_or(p);
        if p.is_dir() {
            return (p, None);
        }
        if p.exists() {
            if let (Some(parent), Some(name)) = (p.parent(), p.file_name()) {
                return (parent.to_path_buf(), Some(name.to_string_lossy().into_owned()));
            }
        }
        eprintln!("os-files: no such directory: {a}");
    }
    (fsops::home(), None)
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("usage: os-files [DIRECTORY | FILE]\n  Opens the file manager at DIRECTORY (default: $HOME); a FILE is selected in its folder.");
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let (start, select) = start_location();
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1040.0), px(660.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Files".into()), ..Default::default() }),
            app_id: Some("os-files".into()),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| Files::new(start.clone(), select.clone(), cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            // Repaint the focus dot when the window gains or loses activation.
            view.update(cx, |_, cx| {
                cx.observe_window_activation(window, |_, _, cx| cx.notify()).detach();
            });
            view
        })
        .expect("could not open the files window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
