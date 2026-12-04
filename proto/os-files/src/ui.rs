//! The window's layout: header (history keys, breadcrumb path bar, icon toolbar), places sidebar,
//! the list or grid (virtualized with `uniform_list`), the status line, the ask bar, and drag and
//! drop (between folders, onto places, out to other apps, and files dropped in from them).
use crate::config::{FolderView, View};
use crate::fsops::{self, Entry, SortKey};
use crate::i18n::{t, tf, Upper};
use crate::menu::Act;
use crate::places::Location;
use crate::{jobs, thumbs, Edit, Files};
use gpui::{
    div, img, prelude::*, px, rgba, AnyElement, ClickEvent, Context, Div, ExternalDragPayload, ExternalPaths, FileDragPaths, FontWeight,
    MouseButton, MouseDownEvent, ObjectFit, Rgba, SharedString, StyledImage, Window,
};
use os_ui::icons::{icon, tip, tip_keys, Icon};
use os_ui::{chrome, style};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const HEADER_H: f32 = 48.0;
pub const STATUS_H: f32 = 30.0;
pub const PAD: f32 = 12.0;
pub const GAP: f32 = 10.0;
pub const SIDEBAR_W: f32 = 196.0;
pub const ROW_H: f32 = 30.0;
pub const COLS_H: f32 = 28.0;
pub const CELL_W: f32 = 132.0;
pub const CELL_H: f32 = 158.0;
const INNER: f32 = 6.0;
const THUMB: f32 = 96.0;

pub fn label(text: impl Into<SharedString>, color: Rgba) -> Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

pub fn transparent() -> Rgba {
    rgba(0x00000000)
}

/// What an item drag carries: the paths (the selection when the item is part of it).
#[derive(Clone)]
pub struct Dragged {
    pub paths: Arc<Vec<PathBuf>>,
    pub icon: Icon,
    pub name: String,
}

/// The chip that follows the pointer while dragging.
struct DragChip {
    icon: Icon,
    text: String,
}

impl Render for DragChip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(10.0))
            .bg(style::key_hover())
            .border_1()
            .border_color(style::edge_lit())
            .child(icon(self.icon, 16.0, style::text()))
            .child(div().max_w(px(220.0)).truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::text()).child(self.text.clone()))
    }
}

impl Files {
    /// Drops `paths` into `dest`: a move, or a copy with Ctrl held (or across apps).
    pub fn drop_into(&mut self, paths: Vec<PathBuf>, dest: PathBuf, copy: bool, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p != &dest && p.parent() != Some(dest.as_path()) || copy).collect();
        if paths.is_empty() || paths.iter().any(|p| dest.starts_with(p)) {
            return;
        }
        self.transfer(if copy { jobs::Kind::Copy } else { jobs::Kind::Move }, paths, dest, cx);
    }

    fn drop_target<E: InteractiveElement + 'static>(&self, el: E, dest: Location, cx: &mut Context<Self>) -> E {
        let d2 = dest.clone();
        el.drag_over::<Dragged>(|s, _, _, _| s.bg(style::key_hover()).border_color(style::text()))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(style::key_hover()).border_color(style::text()))
            .on_drop(cx.listener(move |this, d: &Dragged, window, cx| {
                let copy = window.modifiers().control;
                match &dest {
                    Location::Dir(p) => this.drop_into(d.paths.to_vec(), p.clone(), copy, cx),
                    Location::Trash => this.trash_paths(d.paths.to_vec(), cx),
                    Location::Recent => {}
                }
            }))
            .on_drop(cx.listener(move |this, ext: &ExternalPaths, _w, cx| {
                if let Location::Dir(p) = &d2 {
                    this.drop_into(ext.paths().to_vec(), p.clone(), true, cx);
                }
            }))
    }

    fn tool(&self, id: &'static str, ic: Icon, tip_key: &'static str, on: bool, enabled: bool) -> gpui::Stateful<Div> {
        div()
            .id(id)
            .flex_none()
            .size(px(30.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.0))
            .when(on, |d| d.bg(style::key()).border_1().border_color(style::edge_lit()))
            .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
            .tooltip(tip_keys(t(tip_key), shortcut(tip_key)))
            .child(icon(ic, 16.0, if !enabled { style::faint() } else if on { style::text() } else { style::muted() }))
    }

    fn render_crumbs(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.edit == Some(Edit::Path) {
            return div()
                .flex_1()
                .min_w_0()
                .h(px(32.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(10.0))
                .bg(style::bg())
                .border_1()
                .border_color(style::edge_lit())
                .child(icon(Icon::FolderInput, 14.0, style::muted()))
                .child(div().flex_1().min_w_0().child(self.inputs.path.clone()))
                .into_any_element();
        }
        if let Some(s) = &self.search {
            let content = s.content;
            let running = s.running;
            let editing = self.edit == Some(Edit::Search);
            return div()
                .flex_1()
                .min_w_0()
                .h(px(32.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(10.0))
                .bg(style::bg())
                .border_1()
                .border_color(if editing { style::edge_lit() } else { style::edge() })
                .child(icon(if running { Icon::Loader } else { Icon::Search }, 14.0, style::muted()))
                .child(div().id("search-field").flex_1().min_w_0().child(self.inputs.search.clone()).on_click(cx.listener(|this, _e, window, cx| this.open_search(window, cx))))
                .child(label(format!("{} {}", t("in"), fsops::display_path(&s.root)).upper(), style::faint()).flex_none().max_w(px(220.0)).truncate())
                .child(
                    self.tool("search-mode", if content { Icon::TextSearch } else { Icon::FileSearch }, if content { "search_content" } else { "search_names" }, true, true)
                        .size(px(24.0))
                        .on_click(cx.listener(|this, _e, _w, cx| {
                            this.toggle_search_content(cx);
                            cx.notify();
                        })),
                )
                .child(self.tool("search-close", Icon::Close, "close_search", false, true).size(px(24.0)).on_click(cx.listener(|this, _e, window, cx| {
                    this.end_edit(window, cx);
                    this.close_search(cx);
                })))
                .into_any_element();
        }

        let mut path_el = div().id("crumbs").flex_1().min_w_0().h(px(32.0)).px(px(4.0)).flex().items_center().gap(px(1.0)).overflow_hidden().rounded(px(10.0)).cursor_text().hover(|s| s.bg(style::bg()));
        match &self.loc {
            Location::Dir(cwd) => {
                // "~" for home, then the remaining components; long paths keep the last segments.
                let home = fsops::home();
                let mut crumbs: Vec<(String, PathBuf, Option<Icon>)> = Vec::new();
                let rest = if let Ok(rel) = cwd.strip_prefix(&home) {
                    crumbs.push((String::new(), home.clone(), Some(Icon::Home)));
                    rel.to_path_buf()
                } else {
                    crumbs.push((String::new(), PathBuf::from("/"), Some(Icon::HardDrive)));
                    cwd.strip_prefix("/").map(Path::to_path_buf).unwrap_or_default()
                };
                let mut acc = crumbs[0].1.clone();
                for c in rest.components() {
                    acc.push(c);
                    crumbs.push((c.as_os_str().to_string_lossy().into_owned(), acc.clone(), None));
                }
                let skip = crumbs.len().saturating_sub(6);
                let last = crumbs.len() - 1;
                for (i, (name, path, ic)) in crumbs.into_iter().enumerate() {
                    if i > 0 && i < skip {
                        continue;
                    }
                    if i > 0 {
                        path_el = path_el.child(icon(Icon::ChevronRight, 14.0, style::faint()));
                    }
                    if i > 0 && i == skip && skip > 1 {
                        path_el = path_el.child(label("…", style::faint())).child(icon(Icon::ChevronRight, 14.0, style::faint()));
                    }
                    let is_last = i == last;
                    let crumb = div()
                        .id(SharedString::from(format!("crumb-{i}")))
                        .flex_none()
                        .h(px(26.0))
                        .px(px(7.0))
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(transparent())
                        .cursor_pointer()
                        .hover(|s| s.bg(style::key_hover()))
                        .when_some(ic, |d, ic| d.child(icon(ic, 14.0, if is_last { style::text() } else { style::muted() })))
                        .when(!name.is_empty(), |d| {
                            d.child(
                                div()
                                    .font_family(style::sans())
                                    .text_size(px(13.0))
                                    .text_color(if is_last { style::text() } else { style::muted() })
                                    .when(is_last, |d| d.font_weight(FontWeight::MEDIUM))
                                    .max_w(px(200.0))
                                    .truncate()
                                    .child(name),
                            )
                        });
                    let p2 = path.clone();
                    path_el = path_el.child(self.drop_target(crumb, Location::Dir(path), cx).on_click(cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                        this.navigate(Location::Dir(p2.clone()), None, cx);
                        cx.stop_propagation();
                        cx.notify();
                    })));
                }
            }
            Location::Recent | Location::Trash => {
                let (ic, key) = if self.loc == Location::Trash { (Icon::Trash, "trash") } else { (Icon::Clock, "recent") };
                path_el = path_el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(7.0))
                        .child(icon(ic, 14.0, style::text()))
                        .child(div().font_family(style::sans()).text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(style::text()).child(t(key).to_string())),
                );
            }
        }
        // A click on the free part of the bar edits the path as text.
        path_el = path_el.child(div().flex_1().h_full()).on_click(cx.listener(|this, _e, window, cx| {
            let text = this.cwd().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| fsops::home().to_string_lossy().into_owned());
            let len = text.len();
            this.begin_edit(Edit::Path, text, Some(0..len), window, cx);
        }));
        path_el.into_any_element()
    }

    fn render_header(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let filter_chip = self.filtering.then(|| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(8.0))
                .rounded(px(8.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge_lit())
                .child(icon(Icon::Search, 14.0, style::muted()))
                .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(self.filter.clone()))
                .child(div().w(px(2.0)).h(px(13.0)).bg(style::text()))
        });
        let grid = self.fv.view == View::Grid;
        let fv = self.fv;
        let in_dir = self.cwd().is_some();
        div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(PAD))
            .flex()
            .items_center()
            .gap(px(6.0))
            .border_b_1()
            .border_color(style::edge())
            .child(div().flex_none().size(px(6.0)).mr(px(4.0)).rounded_full().bg(if focused { style::text() } else { style::faint() }))
            .child(self.tool("nav-back", Icon::ChevronLeft, "back", false, self.can_back()).on_click(cx.listener(|this, _e, _w, cx| {
                this.go_back(cx);
                cx.notify();
            })))
            .child(self.tool("nav-fwd", Icon::ChevronRight, "forward", false, self.can_forward()).on_click(cx.listener(|this, _e, _w, cx| {
                this.go_forward(cx);
                cx.notify();
            })))
            .child(self.tool("nav-up", Icon::ArrowUp, "up", false, self.loc != Location::Dir(PathBuf::from("/"))).on_click(cx.listener(|this, _e, _w, cx| {
                this.go_up(cx);
                cx.notify();
            })))
            .child(self.render_crumbs(cx))
            .children(filter_chip)
            .child(self.tool("t-search", Icon::Search, "search", self.search.is_some(), true).on_click(cx.listener(|this, _e, window, cx| this.open_search(window, cx))))
            .child(self.tool("t-view", if grid { Icon::List } else { Icon::Grid }, if grid { "view_list" } else { "view_grid" }, false, true).on_click(cx.listener(move |this, _e, _w, cx| {
                this.set_view(FolderView { view: if grid { View::List } else { View::Grid }, ..fv });
                cx.notify();
            })))
            .child(self.tool("t-sort", if self.fv.desc { Icon::SortDesc } else { Icon::SortAsc }, "sort", false, true).on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                this.sort_menu(f32::from(ev.position.x) - 200.0, f32::from(ev.position.y) + 16.0);
                cx.stop_propagation();
                cx.notify();
            })))
            .child(self.tool("t-hidden", if self.prefs.hidden { Icon::Eye } else { Icon::EyeOff }, "hidden_files", self.prefs.hidden, true).on_click(cx.listener(|this, _e, _w, cx| {
                this.toggle_hidden();
                cx.notify();
            })))
            .child(self.tool("t-new", Icon::FolderPlus, "m_new_folder", false, in_dir).on_click(cx.listener(move |this, _e, window, cx| {
                if in_dir {
                    this.create(true, window, cx);
                }
            })))
            .child(self.tool("t-panel", Icon::PanelRight, "preview", self.panel.open, true).on_click(cx.listener(|this, _e, _w, cx| {
                this.toggle_panel();
                cx.notify();
            })))
            .child(self.tool("t-agent", Icon::Sparkles, "agent", false, true).on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                this.ai_menu(f32::from(ev.position.x) - 220.0, f32::from(ev.position.y) + 16.0);
                cx.stop_propagation();
                cx.notify();
            })))
            .child(div().w(px(6.0)))
            .child(chrome::window_controls())
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let row = |id: SharedString, ic: Icon, text: String, active: bool| {
            div()
                .id(id)
                .h(px(30.0))
                .px(px(10.0))
                .rounded(px(9.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .border_1()
                .border_color(transparent())
                .cursor_pointer()
                .when(active, |d| d.bg(style::key()))
                .hover(|s| s.bg(style::key_hover()))
                .child(icon(ic, 16.0, if active { style::text() } else { style::muted() }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(style::sans())
                        .text_size(px(13.0))
                        .text_color(if active { style::text() } else { style::muted() })
                        .when(active, |d| d.font_weight(FontWeight::MEDIUM))
                        .child(text),
                )
        };
        let places: Vec<_> = self.places.iter().enumerate().map(|(i, pl)| {
            let active = self.search.is_none() && self.loc == pl.location;
            let text = t(pl.key).to_string();
            let loc = pl.location.clone();
            let el = row(SharedString::from(format!("place-{i}")), pl.icon, text, active);
            self.drop_target(el, loc.clone(), cx).on_click(cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                this.navigate(loc.clone(), None, cx);
                cx.notify();
            }))
        }).collect();
        let drives = self.drives.iter().enumerate().map(|(i, d)| {
            let active = self.search.is_none() && d.mount.as_ref().map_or(false, |m| self.loc == Location::Dir(m.clone()));
            let ic = if d.removable { Icon::Usb } else { Icon::HardDrive };
            let el = row(SharedString::from(format!("drive-{i}")), ic, d.label.clone(), active)
                .tooltip(tip(d.device.clone()))
                .child(label(d.size.clone(), style::faint()));
            let (mount, dev) = (d.mount.clone(), d.device.clone());
            let el = match &mount {
                Some(m) => self.drop_target(el, Location::Dir(m.clone()), cx),
                None => el.opacity(0.7),
            };
            el.on_click(cx.listener(move |this, _e: &ClickEvent, window, cx| {
                match &mount {
                    Some(m) => this.navigate(Location::Dir(m.clone()), None, cx),
                    None => this.run(Act::Mount(dev.clone()), window, cx),
                }
                cx.notify();
            }))
        });
        let has_drives = !self.drives.is_empty();
        div()
            .id("sidebar")
            .w(px(SIDEBAR_W))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .overflow_y_scroll()
            .child(label(t("places"), style::faint()).px(px(10.0)).pt(px(4.0)).pb(px(6.0)))
            .children(places)
            .when(has_drives, |d| d.child(label(t("drives"), style::faint()).px(px(10.0)).pt(px(14.0)).pb(px(6.0))))
            .children(drives)
    }

    /// The name, or the rename field while this entry is being renamed.
    fn name_el(&self, e: &Entry, size_px: f32, center: bool) -> AnyElement {
        if matches!(&self.edit, Some(Edit::Rename(p)) if *p == e.path) {
            return div()
                .flex_1()
                .min_w_0()
                .h(px(26.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .rounded(px(6.0))
                .bg(style::bg())
                .border_1()
                .border_color(style::edge_lit())
                .child(self.inputs.rename.clone())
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

    /// Wires one item: click selects (Ctrl toggles, Shift extends), double click opens, right click
    /// opens the menu; it can be dragged, and folders take drops.
    fn item<E: StatefulInteractiveElement + InteractiveElement + 'static>(&self, el: E, vis: usize, e: &Entry, sel_paths: &Arc<Vec<PathBuf>>, cx: &mut Context<Self>) -> E {
        let selected = self.selected.contains(&e.path);
        let paths = if selected && sel_paths.len() > 1 { sel_paths.clone() } else { Arc::new(vec![e.path.clone()]) };
        let drag = Dragged { name: if paths.len() > 1 { tf("n_items", paths.len()) } else { e.name.clone() }, icon: e.kind.icon(), paths };
        let el = el
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _e, _w, _cx| this.pressed_item = true))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                let m = ev.modifiers();
                if this.edit.is_some() {
                    this.end_edit(window, cx);
                }
                this.menu = None;
                this.set_cursor(vis, m.shift, m.control);
                if ev.click_count() >= 2 && !m.shift && !m.control {
                    this.open_targets(cx);
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                let Some(path) = this.entry_at(vis).map(|e| e.path.clone()) else { return };
                if !this.selected.contains(&path) {
                    this.set_cursor(vis, false, false);
                } else {
                    this.cursor = Some(vis);
                }
                let e = this.entry_at(vis).cloned();
                this.open_menu(e, f32::from(ev.position.x), f32::from(ev.position.y));
                cx.stop_propagation();
                cx.notify();
            }))
            .on_drag(drag, |d: &Dragged, _offset, _window, cx| cx.new(|_| DragChip { icon: d.icon, text: d.name.clone() }))
            .external_drag_payload(|d: &Dragged, _w, _cx| Some(ExternalDragPayload::Files(FileDragPaths::new(d.paths.iter().map(|p| (p.clone(), p.is_dir()))))));
        if e.is_dir && e.trash_id.is_none() {
            self.drop_target(el, Location::Dir(e.path.clone()), cx)
        } else {
            el
        }
    }

    fn selection_arc(&self) -> Arc<Vec<PathBuf>> {
        if self.selected.len() > 1 {
            Arc::new(self.target_paths())
        } else {
            Arc::new(Vec::new())
        }
    }

    fn list_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sel_paths = self.selection_arc();
        let cut: std::collections::HashSet<PathBuf> = self.clip.as_ref().filter(|c| c.cut).map(|c| c.paths.iter().cloned().collect()).unwrap_or_default();
        range
            .filter_map(|vis| {
                let e = self.entry_at(vis)?.clone();
                let selected = self.selected.contains(&e.path);
                let cursor = self.cursor == Some(vis);
                let size = match (e.is_dir, e.items) {
                    (true, Some(n)) => tf("n_items_short", n),
                    (true, None) => String::new(),
                    _ => fsops::human_size(e.size),
                };
                let modified = e.modified.map(fsops::format_time).unwrap_or_default();
                let row = div()
                    .id(SharedString::from(format!("row-{vis}")))
                    .w_full()
                    .h(px(ROW_H))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(if cursor { style::edge_lit() } else { transparent() })
                    .when(selected, |d| d.bg(style::key_hover()))
                    .when(!selected, |d| d.hover(|s| s.bg(style::key())))
                    .when(cut.contains(&e.path), |d| d.opacity(0.45))
                    .child(icon(e.kind.icon(), 16.0, if selected || e.is_dir { style::text() } else { style::muted() }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(self.name_el(&e, 13.0, false))
                            .when(e.is_link, |d| d.child(icon(Icon::Link, 14.0, style::faint())))
                            .when_some(e.note.clone(), |d, n| d.child(label(n, style::faint()).min_w_0().truncate())),
                    )
                    .child(label(size, style::muted()).flex_none().w(px(76.0)).text_right())
                    .child(label(modified, style::faint()).flex_none().w(px(116.0)).text_right())
                    .child(label(t(e.kind.key()), style::faint()).flex_none().w(px(84.0)).text_right());
                Some(self.item(row, vis, &e, &sel_paths, cx).into_any_element())
            })
            .collect()
    }

    fn grid_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cols = self.grid_cols.max(1);
        let sel_paths = self.selection_arc();
        let cut: std::collections::HashSet<PathBuf> = self.clip.as_ref().filter(|c| c.cut).map(|c| c.paths.iter().cloned().collect()).unwrap_or_default();
        range
            .map(|row| {
                let cells: Vec<AnyElement> = (row * cols..((row + 1) * cols).min(self.visible.len()))
                    .filter_map(|vis| {
                        let e = self.entry_at(vis)?.clone();
                        let selected = self.selected.contains(&e.path);
                        let cursor = self.cursor == Some(vis);
                        let thumb = self.thumbs.get(&e, thumbs::LARGE);
                        let picture: AnyElement = match thumb {
                            Some(p) => div()
                                .size(px(THUMB))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(img(p).max_w(px(THUMB)).max_h(px(THUMB)).object_fit(ObjectFit::Contain).rounded(px(6.0)))
                                .into_any_element(),
                            None => div()
                                .size(px(THUMB))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(e.kind.icon(), 40.0, if selected || e.is_dir { style::text() } else { style::muted() }))
                                .into_any_element(),
                        };
                        let sub = match (e.is_dir, e.items) {
                            (true, Some(n)) => Some(tf("n_items_short", n)),
                            (false, _) if e.trash_id.is_none() => Some(fsops::human_size(e.size)),
                            _ => None,
                        };
                        let cell = div()
                            .id(SharedString::from(format!("cell-{vis}")))
                            .w(px(CELL_W - 8.0))
                            .h(px(CELL_H - 8.0))
                            .relative()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.0))
                            .pt(px(6.0))
                            .px(px(6.0))
                            .rounded(px(style::RADIUS))
                            .border_1()
                            .border_color(if cursor { style::edge_lit() } else { transparent() })
                            .when(selected, |d| d.bg(style::key_hover()))
                            .when(!selected, |d| d.hover(|s| s.bg(style::key())))
                            .when(cut.contains(&e.path), |d| d.opacity(0.45))
                            .child(picture)
                            .child(div().w_full().min_w_0().flex().justify_center().child(self.name_el(&e, 12.0, true)))
                            .when_some(sub, |d, s| d.child(label(s, style::faint())));
                        Some(self.item(cell, vis, &e, &sel_paths, cx).into_any_element())
                    })
                    .collect();
                div().w_full().h(px(CELL_H)).flex().gap(px(8.0)).children(cells).into_any_element()
            })
            .collect()
    }

    fn empty_state(&self) -> AnyElement {
        let (ic, key, ink) = if let Some(s) = &self.search {
            if s.query.trim().is_empty() {
                (Icon::Search, "search_hint", style::faint())
            } else if s.running {
                (Icon::Loader, "searching", style::faint())
            } else {
                (Icon::Search, "no_results", style::faint())
            }
        } else if self.error.is_some() {
            (Icon::Lock, "cant_read", style::red()) // red: NEEDS-YOU (the folder can't be read)
        } else if self.loading {
            (Icon::Loader, "loading", style::faint())
        } else if self.filtering {
            (Icon::Search, "no_match", style::faint())
        } else if self.loc == Location::Trash {
            (Icon::Trash, "trash_empty", style::faint())
        } else {
            (Icon::FolderOpen, "empty", style::faint())
        };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .child(icon(ic, 20.0, ink))
            .child(label(t(key), ink))
            .when_some(self.error.clone(), |d, e| d.child(label(e, style::faint())))
            .into_any_element()
    }

    fn render_main(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let body: AnyElement = if self.visible.is_empty() {
            self.empty_state()
        } else if self.fv.view == View::List {
            let fv = self.fv;
            let col = |id: &'static str, key: &'static str, k: SortKey, w: Option<f32>, cx: &mut Context<Self>| {
                let on = fv.sort == k;
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .when_some(w, |d, w| d.flex_none().w(px(w)).justify_end())
                    .when(w.is_none(), |d| d.flex_1())
                    .cursor_pointer()
                    .child(label(t(key), if on { style::text() } else { style::faint() }))
                    .when(on, |d| d.child(icon(if fv.desc { Icon::ArrowDown } else { Icon::ArrowUp }, 12.0, style::text())))
                    .on_click(cx.listener(move |this, _e, _w, cx| {
                        this.sort_by(k);
                        cx.notify();
                    }))
            };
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
                        .child(div().w(px(16.0)).flex_none())
                        .child(col("col-name", "name", SortKey::Name, None, cx))
                        .child(col("col-size", "size", SortKey::Size, Some(76.0), cx))
                        .child(col("col-mod", "modified", SortKey::Modified, Some(116.0), cx))
                        .child(col("col-kind", "kind", SortKey::Kind, Some(84.0), cx)),
                )
                .child(
                    gpui::uniform_list("list", self.visible.len(), cx.processor(|this, range: Range<usize>, _w, cx| this.list_rows(range, cx)))
                        .track_scroll(&self.scroll)
                        .flex_1()
                        .pt(px(4.0)),
                )
                .into_any_element()
        } else {
            let rows = self.visible.len().div_ceil(self.grid_cols.max(1));
            gpui::uniform_list("grid", rows, cx.processor(|this, range: Range<usize>, _w, cx| this.grid_rows(range, cx)))
                .track_scroll(&self.scroll)
                .flex_1()
                .pt(px(4.0))
                .into_any_element()
        };
        let here = self.loc.clone();
        let main = div()
            .id("main")
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .p(px(INNER))
            .rounded(px(style::RADIUS))
            .bg(style::card())
            .border_1()
            .border_color(style::edge())
            .child(div().absolute().top_0().left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(style::bevel()))
            .child(body)
            .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                this.open_menu(None, f32::from(ev.position.x), f32::from(ev.position.y));
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _ev, window, cx| {
                // A press on empty space clears the selection (items mark their own presses).
                if std::mem::take(&mut this.pressed_item) {
                    return;
                }
                this.menu = None;
                if this.edit.is_some() {
                    this.end_edit(window, cx);
                } else {
                    this.selected.clear();
                }
                cx.notify();
            }));
        match here {
            Location::Dir(_) if self.search.is_none() => self.drop_target(main, here, cx),
            _ => main,
        }
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.visible.len();
        let sel = self.selected.len();
        let left = if sel > 1 {
            let bytes: u64 = self.entries.iter().filter(|e| !e.is_dir && self.selected.contains(&e.path)).map(|e| e.size).sum();
            format!("{}, {}", tf("n_of_m_selected", format!("{sel}/{n}")), fsops::human_size(bytes))
        } else {
            tf("n_items", n)
        };
        let left = match &self.search {
            Some(s) if s.truncated => format!("{left}, {}", tf("limit", crate::search::LIMIT)),
            _ => left,
        };
        let job = self.job.as_ref().map(|j| {
            let f = j.bar.get().clamp(0.0, 1.0);
            let key = if j.kind == jobs::Kind::Copy { "copying_n" } else { "moving_n" };
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon(if j.kind == jobs::Kind::Copy { Icon::Copy } else { Icon::FolderInput }, 14.0, style::text()))
                .child(label(tf(key, j.count), style::text()))
                .child(div().relative().w(px(160.0)).h(px(3.0)).rounded_full().bg(style::key()).child(div().absolute().left_0().top_0().h_full().w(px(160.0 * f)).rounded_full().bg(style::glyph())))
                .child(label(format!("{:>3}%", (j.progress.fraction() * 100.0).round() as u32), style::muted()))
                .child(
                    div()
                        .id("job-cancel")
                        .size(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(style::key_hover()))
                        .tooltip(tip(t("cancel")))
                        .child(icon(Icon::Close, 14.0, style::muted()))
                        .on_click(cx.listener(|this, _e, _w, cx| {
                            this.cancel_job();
                            cx.notify();
                        })),
                )
        });
        let clip = self.clip.as_ref().filter(|_| self.job.is_none()).map(|c| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon(if c.cut { Icon::Cut } else { Icon::Copy }, 14.0, style::faint()))
                .child(label(tf("in_clipboard", c.paths.len()), style::faint()))
        });
        let status = self.status.as_ref().map(|s| {
            let ink = if s.bad { style::red() } else { style::text() }; // red: NEEDS-YOU (an operation failed)
            div().flex().items_center().gap(px(6.0)).child(icon(if s.bad { Icon::Info } else { Icon::Check }, 14.0, ink)).child(label(s.text.clone(), ink))
        });
        let busy = self.loading || self.search.as_ref().map_or(false, |s| s.running);
        div()
            .h(px(STATUS_H))
            .flex_none()
            .px(px(PAD + 4.0))
            .flex()
            .items_center()
            .gap(px(14.0))
            .border_t_1()
            .border_color(style::edge())
            .when(busy, |d| d.child(icon(Icon::Loader, 14.0, style::faint())))
            .child(label(left, style::faint()))
            .children(clip)
            .child(div().flex_1())
            .children(job)
            .children(status)
    }

    fn render_ask(&self) -> Option<impl IntoElement> {
        let Some(Edit::Ask(paths)) = &self.edit else { return None };
        let what = match paths.as_slice() {
            [one] => one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| one.display().to_string()),
            many => tf("n_items", many.len()),
        };
        let g = style::g2(os_ui::look::look().tier, true);
        Some(
            div()
                .absolute()
                .bottom(px(STATUS_H + PAD))
                .left(px(PAD + SIDEBAR_W + PAD + 40.0))
                .right(px(PAD + 40.0))
                .flex()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .max_w(px(640.0))
                        .min_h(px(48.0))
                        .px(px(14.0))
                        .py(px(8.0))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .rounded(px(style::RADIUS))
                        .bg(g.fill)
                        .border_1()
                        .border_color(g.edge_lit)
                        .child(div().absolute().top_0().left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(g.bevel_l))
                        .child(icon(Icon::Sparkles, 16.0, style::text()))
                        .child(label(format!("{} {}", t("ask_about"), what).upper(), style::muted()).flex_none().max_w(px(200.0)).truncate())
                        .child(div().flex_1().min_w_0().child(self.inputs.ask.clone()))
                        .child(label("ENTER", style::faint())),
                ),
        )
    }

    pub fn render_root(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let shift = self.panel_shift(vw);
        // Grid columns follow the main view's width (minus padding, borders and the pane's share).
        let main_w = vw - PAD * 3.0 - SIDEBAR_W - INNER * 2.0 - 2.0 - shift;
        let cols = (main_w / CELL_W).floor().max(1.0) as usize;
        if cols != self.grid_cols {
            self.grid_cols = cols;
            self.reveal();
        }
        let focused = window.is_window_active();
        let header = self.render_header(focused, cx);
        let sidebar = self.render_sidebar(cx);
        let main = self.render_main(cx);
        let panel = self.render_panel(vw, vh - HEADER_H - STATUS_H, cx);
        let status = self.render_status(cx);
        let ask = self.render_ask();
        let menu = self.render_menu(vw, vh, cx);
        let dialog = self.render_dialog(cx);
        div()
            .id("os-files")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, window, cx| {
                if this.panel.grip.is_some() {
                    if e.pressed_button == Some(gpui::MouseButton::Left) {
                        this.drag_panel(f32::from(e.position.x), f32::from(window.viewport_size().width));
                    } else {
                        this.drop_panel();
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _e, _w, cx| {
                this.drop_panel();
                cx.notify();
            }))
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(PAD))
                    .p(px(PAD))
                    .child(sidebar)
                    .child(div().flex_1().min_w_0().flex().mr(px(shift)).child(main))
                    .children(panel),
            )
            .child(status)
            .children(ask)
            .children(menu)
            .children(dialog)
    }
}

/// The shortcut shown beside a toolbar key's words in its tooltip.
fn shortcut(tip_key: &str) -> &'static str {
    match tip_key {
        "back" => "ALT ←",
        "forward" => "ALT →",
        "up" => "ALT ↑",
        "search" => "CTRL F",
        "view_list" => "CTRL 1",
        "view_grid" => "CTRL 2",
        "hidden_files" => "CTRL H",
        "m_new_folder" => "CTRL ⇧ N",
        "preview" => t("key_space"),
        "close_search" => "ESC",
        _ => "",
    }
}
