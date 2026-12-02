//! Desktop: vertically scrolling bento grid with crop marks, top status strip, edit mode; plus the
//! dock layer (orb, app keys, caption ticker strip, chip tray, @mention picker, settings panel).
//! Under Hyprland the two halves live in separate layer-shell surfaces (os-desktop, os-dock);
//! elsewhere (e.g. Windows during development) everything renders in one window.
use crate::i18n::Upper;
use crate::canvas::{Palette, SIZE_CYCLE};
use crate::{apps, i18n, orb, style, AgentState, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, MouseDownEvent, ScrollWheelEvent, Window};
use std::collections::HashMap;
use std::time::Instant;

pub const COLS: u32 = 6;
pub const ROW_H: f32 = 168.0;
pub const GAP: f32 = 14.0;
const TOP: f32 = 76.0;
const BOTTOM_RESERVE: f32 = 150.0;
const ORB: f32 = 76.0;
const TRAY_H: f32 = 40.0;
/// Caption ticker strip above the dock.
const STRIP_H: f32 = 36.0;
/// Ghost module holding the place of a tile the agent is building.
const GHOST: &str = "~building";
/// Placeholder modules on an empty desktop.
const EMPTY: &str = "~empty-";
/// Print-in of a new tile: 6 steps of 30 ms.
const PRINT_STEPS: usize = 6;
const PRINT_STEP_S: f32 = 0.03;
/// Crop marks at the grid's gutter intersections (brighter in edit mode).
fn crop_color(edit: bool) -> gpui::Rgba {
    gpui::rgb(if edit { 0x3a3a3a } else { 0x232323 })
}

/// Which part of the UI a window renders.
#[derive(Clone, Copy, PartialEq)]
pub enum Part {
    All,
    Desktop,
    Dock,
}

#[derive(Clone, Copy)]
pub struct Anim {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

pub struct Desktop {
    pub anims: HashMap<String, Anim>,
    pub scroll: f32,
    pub target_scroll: f32,
    pub edit: bool,
    pub selected: Option<String>,
    pub typing: bool,
    pub dock_w: f32,
    pub listening_until: Option<Instant>,
    /// Areas of the dock surface that accept pointer input (x, y, w, h); the rest is click-through.
    pub hit: Vec<(f32, f32, f32, f32)>,
    /// Tile under the pointer and per-tile hover lift (0..1, animated).
    pub hovered: Option<String>,
    /// Size of the tile body being rendered (content scales to it) and memory for the changed-dots flash.
    pub body: std::cell::Cell<(f32, f32)>,
    pub dot_memory: std::cell::RefCell<HashMap<String, (String, Option<String>, Instant)>>,
    pub flash_live: std::cell::Cell<bool>,
    /// Backspace on an empty input arms the last chip; a second one removes it.
    pub armed_ref: bool,
    /// A shell surface has keyboard focus (desktop / dock), for the caret.
    pub desktop_focused: bool,
    pub dock_focused: bool,
    pub orb: crate::orb::Orb,
    /// Tile opened in the detail view (morphs from its grid rect to the center).
    pub expanded: Option<Expanded>,
    last_desktop_frame: Instant,
    last_dock_frame: Instant,
    /// Open context menu, and items that inner elements contributed to the next one (innermost first).
    pub menu: Option<crate::menu::Menu>,
    pub menu_extra: Vec<crate::menu::Item>,
    /// Edit mode drag (move or corner resize), pointer position and this frame's target tile rects.
    pub drag: Option<Drag>,
    pub pointer: (f32, f32),
    /// Something on the desktop is moving this frame (keep requesting frames).
    pub busy: bool,
    /// The dock is morphing between its closed and open widths.
    dock_anim: bool,
    rects: Vec<(String, f32, f32, f32, f32)>,
    col_w: f32,
    drag_over: Option<String>,
    /// The agent is building a tile (a render_ui call is running): a ghost module holds index 00.
    pub building: Option<Building>,
    /// Tiles that just arrived (print-in).
    pub born: HashMap<String, Instant>,
    /// How many caption characters fit the ticker strip (for the typewriter's pacing).
    pub caption_window: usize,
    dock_closed_w: f32,
    dock_full_w: f32,
}

pub struct Building {
    pub since: Instant,
    pub size: (u32, u32),
}

pub struct Drag {
    pub id: String,
    pub resize: bool,
    start: (f32, f32),
    /// Pointer offset inside the tile when the drag started.
    grab: (f32, f32),
    pub moved: bool,
}

pub struct Expanded {
    pub id: String,
    from: (f32, f32, f32, f32),
    t: f32,
    pub closing: bool,
}

impl Desktop {
    pub fn new() -> Self {
        Self {
            anims: HashMap::new(),
            scroll: 0.0,
            target_scroll: 0.0,
            edit: false,
            selected: None,
            typing: false,
            dock_w: 0.0,
            listening_until: None,
            hit: Vec::new(),
            hovered: None,
            body: std::cell::Cell::new((400.0, 200.0)),
            dot_memory: std::cell::RefCell::new(HashMap::new()),
            flash_live: std::cell::Cell::new(false),
            armed_ref: false,
            desktop_focused: false,
            dock_focused: false,
            orb: crate::orb::Orb::new(),
            expanded: None,
            last_desktop_frame: Instant::now(),
            last_dock_frame: Instant::now(),
            menu: None,
            menu_extra: Vec::new(),
            drag: None,
            pointer: (0.0, 0.0),
            busy: true,
            dock_anim: true,
            rects: Vec::new(),
            col_w: 100.0,
            drag_over: None,
            building: None,
            born: HashMap::new(),
            caption_window: 40,
            dock_closed_w: 0.0,
            dock_full_w: 0.0,
        }
    }
}

impl Desktop {
    /// Step of the build scanner (8 per second) while a tile is being built.
    pub fn scanner_step(&self) -> Option<u64> {
        self.building.as_ref().map(|b| (b.since.elapsed().as_secs_f32() * 8.0) as u64)
    }

    /// Center of a tile's on-screen rect (this frame).
    pub fn tile_center(&self, id: &str) -> Option<(f32, f32)> {
        self.rects.iter().find(|r| r.0 == id).map(|r| (r.1 + r.3 / 2.0, r.2 + r.4 / 2.0))
    }

    /// Opens a tile in the detail view, morphing from where it currently is on the grid.
    /// Callers check `Shell::can_expand` first (use `Shell::open_tile`).
    fn open_tile(&mut self, id: &str) {
        let Some(a) = self.anims.get(id) else { return };
        let from = (a.x, a.y - self.scroll, a.w, a.h);
        self.expanded = Some(Expanded { id: id.to_string(), from, t: 0.0, closing: false });
    }
}

/// Dense bento packing: each tile goes into the first free cell where it fits.
fn pack(items: &[(String, (u32, u32))]) -> Vec<(String, u32, u32, u32, u32)> {
    let mut occ: Vec<[bool; COLS as usize]> = Vec::new();
    let mut out = Vec::new();
    for (id, (w, h)) in items {
        let (w, h) = ((*w).min(COLS), *h);
        let mut row = 0u32;
        'search: loop {
            while occ.len() < (row + h) as usize {
                occ.push([false; COLS as usize]);
            }
            for col in 0..=(COLS - w) {
                let free = (row..row + h).all(|r| (col..col + w).all(|c| !occ[r as usize][c as usize]));
                if free {
                    for r in row..row + h {
                        for c in col..col + w {
                            occ[r as usize][c as usize] = true;
                        }
                    }
                    out.push((id.clone(), col, row, w, h));
                    break 'search;
                }
            }
            row += 1;
        }
    }
    out
}

pub(crate) fn pixels(p: gpui::Pixels) -> f32 {
    f32::from(p)
}

/// Frame-rate independent smoothing factor (spring-like approach).
fn smoothing(last: &mut Instant) -> f32 {
    let now = Instant::now();
    let dt = (now - *last).as_secs_f32().min(0.1);
    *last = now;
    1.0 - (-dt * 18.0).exp()
}

impl Shell {
    /// A tile opens into the focus view only when there is more to see: it has a `detail` spec, or
    /// its content is clipped in the tile (estimated). Native tiles show everything already.
    pub(crate) fn can_expand(&self, id: &str) -> bool {
        let Some(v) = self.canvas.views.get(id) else { return false };
        if v.detail.is_some() {
            return true;
        }
        if v.native {
            return false;
        }
        let Some(r) = self.desk.rects.iter().find(|r| r.0 == id) else { return false };
        // Body box as in render_tile: padding 20, header 14, footer 14, two 12 px gaps.
        let (bw, bh) = (r.3 - 40.0, r.4 - 40.0 - 14.0 - 14.0 - 24.0);
        let e = crate::canvas::estimate(&self.bound_spec(id), bw, true);
        e.cut || e.h > bh + 2.0
    }

    /// Opens a tile's focus view if it has one (see `can_expand`); otherwise does nothing.
    pub(crate) fn open_tile(&mut self, id: &str) -> bool {
        if !self.can_expand(id) {
            return false;
        }
        self.desk.open_tile(id);
        true
    }

    pub(crate) fn render_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let vp = window.viewport_size();
        let (vw, vh) = (pixels(vp.width), pixels(vp.height));
        let t = self.start.elapsed().as_secs_f32();

        if part == Part::Dock {
            let k = smoothing(&mut self.desk.last_dock_frame);
            let mut out = self.render_dock_layer(vw, vh, t, k, cx);
            if let Some((menu, rect)) = self.render_menu(Part::Dock, vw, vh, k, cx) {
                self.desk.hit.push(rect);
                out.push(menu);
            }
            return out;
        }

        let k = smoothing(&mut self.desk.last_desktop_frame);
        self.desk.busy = self.desk.drag.is_some();
        let mut out = self.render_grid(vw, vh, t, k, cx);
        out.push(self.render_topbar(cx));
        if part == Part::All {
            out.extend(self.render_dock_layer(vw, vh, t, k, cx));
        }
        // The catcher lives on the desktop even for dock menus, so clicking anywhere else closes them.
        out.extend(self.render_menu_catcher(cx));
        if let Some((menu, _)) = self.render_menu(part, vw, vh, k, cx) {
            out.push(menu);
        }
        out
    }

    fn render_grid(&mut self, vw: f32, vh: f32, t: f32, k: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let grid_w = (vw - 96.0).min(1320.0).max(600.0);
        let left = (vw - grid_w) / 2.0;
        let col_w = (grid_w - GAP * (COLS as f32 - 1.0)) / COLS as f32;

        let mut items: Vec<(String, (u32, u32))> =
            self.canvas.order.iter().filter(|id| self.canvas.views.contains_key(*id)).map(|id| (id.clone(), self.canvas.size_of(id))).collect();
        // The tile being built takes slot 00 (new tiles land at the top).
        let building = self.desk.building.as_ref().map(|b| b.size);
        if let Some(size) = building {
            items.insert(0, (GHOST.to_string(), size));
        }
        // No agent tiles yet: three outlined placeholder modules invite the first one.
        let empty = building.is_none() && !self.canvas.views.values().any(|v| !v.native);
        if empty {
            items.extend((0..3).map(|i| (format!("{EMPTY}{i}"), (2, 1))));
        }
        let placed = pack(&items);
        let rows = placed.iter().map(|(_, _, r, _, h)| r + h).max().unwrap_or(0);
        let content_h = TOP + rows as f32 * (ROW_H + GAP);
        let max_scroll = (content_h - (vh - BOTTOM_RESERVE)).max(0.0);
        self.desk.target_scroll = self.desk.target_scroll.clamp(0.0, max_scroll);
        self.desk.scroll += (self.desk.target_scroll - self.desk.scroll) * k;
        if (self.desk.target_scroll - self.desk.scroll).abs() > 0.5 {
            self.desk.busy = true;
        }

        let mut out: Vec<AnyElement> = Vec::new();
        self.desk.col_w = col_w;
        self.desk.rects.clear();
        let dragging = self.desk.drag.as_ref().filter(|d| d.moved && !d.resize).map(|d| (d.id.clone(), d.grab));
        let mut on_top: Vec<AnyElement> = Vec::new();

        out.push(self.render_crop_marks(left, col_w, vh));

        let ghost_shift = usize::from(building.is_some());
        for (idx, (id, col, row, w, h)) in placed.iter().enumerate() {
            let tx = left + *col as f32 * (col_w + GAP);
            let ty = TOP + *row as f32 * (ROW_H + GAP);
            let tw = *w as f32 * col_w + (*w as f32 - 1.0) * GAP;
            let th = *h as f32 * ROW_H + (*h as f32 - 1.0) * GAP;
            if id == GHOST {
                out.push(self.render_ghost(tx, ty - self.desk.scroll, tw, th));
                continue;
            }
            if id.starts_with(EMPTY) {
                out.push(self.render_empty_slot(id, tx, ty - self.desk.scroll, tw, th, cx));
                continue;
            }
            let num = idx + 1 - ghost_shift;
            // Print-in: a new tile's frame is there at once; its body is printed top to bottom in 6 steps.
            let print = self.desk.born.get(id).map(|b| ((b.elapsed().as_secs_f32() / PRINT_STEP_S) as usize).min(PRINT_STEPS)).filter(|s| *s < PRINT_STEPS);
            if print.is_some() {
                self.desk.busy = true;
            }
            self.desk.rects.push((id.clone(), tx, ty - self.desk.scroll, tw, th));
            // New tiles start at their final rect (no grow); later moves (reorder, resize) glide.
            let a = self.desk.anims.entry(id.clone()).or_insert(Anim { x: tx, y: ty, w: tw, h: th });
            a.x += (tx - a.x) * k;
            a.y += (ty - a.y) * k;
            a.w += (tw - a.w) * k;
            a.h += (th - a.h) * k;
            if (tx - a.x).abs() + (ty - a.y).abs() + (tw - a.w).abs() + (th - a.h).abs() > 0.5 {
                self.desk.busy = true;
            }
            let held = dragging.as_ref().filter(|(d, _)| d == id).map(|(_, g)| *g);
            if let Some(grab) = held {
                // The held tile follows the pointer; the others flow around its slot.
                a.x = self.desk.pointer.0 - grab.0;
                a.y = self.desk.pointer.1 - grab.1 + self.desk.scroll;
            }
            let a = *a;
            // Only a held tile is lifted; hover is an instant edge highlight (no frames needed).
            let lift = if held.is_some() { 1.0 } else { 0.0 };
            if self.canvas.views.get(id).map_or(false, |v| v.changed_at.elapsed().as_secs_f32() < 0.5) {
                self.desk.busy = true;
            }
            let y = a.y - self.desk.scroll - 4.0 * lift;
            if held.is_some() {
                // Ghost of the slot the tile will drop into.
                out.push(
                    div()
                        .absolute()
                        .left(px(tx))
                        .top(px(ty - self.desk.scroll))
                        .w(px(tw))
                        .h(px(th))
                        .rounded(px(24.0))
                        .border_1()
                        .border_color(style::faint())
                        .bg(gpui::rgba(0xffffff06))
                        .into_any_element(),
                );
                on_top.push(self.render_tile(num, id, a.x, y, a.w, a.h, None, lift, cx));
                continue;
            }
            if y > vh || y + a.h < 0.0 {
                continue;
            }
            out.push(self.render_tile(num, id, a.x, y, a.w, a.h, print, lift, cx));
        }
        out.extend(on_top);
        if self.desk.flash_live.replace(false) {
            self.desk.busy = true;
        }
        self.desk.anims.retain(|id, _| placed.iter().any(|p| &p.0 == id));

        if self.desk.expanded.is_some() {
            out.extend(self.render_expanded(vw, vh, k, cx));
        }

        if empty {
            // One centered line under the placeholder modules.
            out.push(
                div()
                    .absolute()
                    .top(px(content_h + 10.0 - self.desk.scroll))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .font_family(style::mono())
                    .text_size(px(11.0))
                    .text_color(style::faint())
                    .child(i18n::t("empty_line"))
                    .into_any_element(),
            );
        }
        let _ = t;
        out
    }

    /// `+` crop marks at the grid's gutter intersections (one element, ~50 small bars), always on;
    /// in edit mode they brighten and column numbers 01-06 appear above the grid.
    fn render_crop_marks(&self, left: f32, col_w: f32, vh: f32) -> AnyElement {
        let color = crop_color(self.desk.edit);
        let step_y = ROW_H + GAP;
        let scroll = self.desk.scroll;
        let mut marks: Vec<gpui::Div> = Vec::new();
        let mut r = ((scroll - TOP) / step_y).floor().max(0.0) as i32;
        loop {
            let y = (TOP - GAP / 2.0 + r as f32 * step_y - scroll).round();
            if y > vh {
                break;
            }
            if y >= 60.0 {
                for c in 0..=COLS {
                    let x = (left - GAP / 2.0 + c as f32 * (col_w + GAP)).round();
                    marks.push(div().absolute().left(px(x - 3.0)).top(px(y)).w(px(7.0)).h(px(1.0)).bg(color));
                    marks.push(div().absolute().left(px(x)).top(px(y - 3.0)).w(px(1.0)).h(px(7.0)).bg(color));
                }
            }
            r += 1;
        }
        if self.desk.edit {
            let y = TOP - GAP / 2.0 - 18.0 - scroll;
            if y > 40.0 {
                for c in 0..COLS {
                    let x = left + c as f32 * (col_w + GAP);
                    marks.push(
                        div()
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .font_family(style::mono())
                            .text_size(px(9.0))
                            .text_color(style::faint())
                            .child(format!("{:02}", c + 1)),
                    );
                }
            }
        }
        div().absolute().top_0().left_0().size_full().children(marks).into_any_element()
    }

    /// Ghost module at index 00 while the agent builds a tile: outline only, NEW · BUILDING,
    /// and an 8-dot scanner whose red dot steps at 8 fps (driven by the shared ticker, not frames).
    fn render_ghost(&self, x: f32, y: f32, w: f32, h: f32) -> AnyElement {
        let step = self.desk.scanner_step().unwrap_or(0) as usize % 14;
        let lit = if step < 8 { step } else { 14 - step };
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(20.0))
            .rounded(px(style::RADIUS))
            .border_1()
            .border_color(style::cap())
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_none()
                            .h(px(14.0))
                            .min_w(px(20.0))
                            .px(px(3.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(style::cap())
                            .font_family(style::mono())
                            .text_size(px(9.0))
                            .text_color(style::faint())
                            .child("00"),
                    )
                    .child(div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(style::muted()).child(i18n::t("new_building"))),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .children((0..8).map(|i| div().size(px(6.0)).rounded_full().bg(if i == lit { style::red() } else { style::dot_off() }))),
            )
            .into_any_element()
    }

    /// Outlined placeholder on an empty desktop; clicking it opens the input with a "make a tile" prefill.
    fn render_empty_slot(&self, id: &str, x: f32, y: f32, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(gpui::SharedString::from(id.to_string()))
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .rounded(px(style::RADIUS))
            .border_1()
            .border_color(gpui::rgb(0x141414))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.border_color(style::cap()))
            .child(div().font_family(style::mono()).text_size(px(14.0)).text_color(gpui::rgb(0x2a2a2a)).child("+"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.desk.typing = true;
                    this.input = i18n::t("m_new_tile_prefill").to_string();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn key_label(text: &'static str, color: gpui::Rgba) -> gpui::Div {
        div().px(px(7.0)).py(px(2.0)).rounded(px(6.0)).bg(style::key()).font_family(style::mono()).text_size(px(10.0)).text_color(color).child(text)
    }

    /// `num`: the tile's 1-based position; `print`: print-in step (0..6) for a tile that just arrived.
    #[allow(clippy::too_many_arguments)]
    fn render_tile(&self, num: usize, id: &str, x: f32, y: f32, w: f32, h: f32, print: Option<usize>, lift: f32, cx: &mut Context<Self>) -> AnyElement {
        let id_open = id.to_string();
        let view = &self.canvas.views[id];
        let (src_error, stale) = self.source_health(id);
        let base = Palette::for_tile(view.inverse);
        let pal = if stale || src_error { base.stale() } else { base };
        // Data just changed: the header dot is red for one beat (450 ms), no sine blinking.
        let fresh = view.changed_at.elapsed().as_secs_f32() < 0.45;
        let selected = self.desk.selected.as_deref() == Some(id);
        let referenced = self.refs.iter().any(|r| r == id);
        let id_s = id.to_string();
        let id_menu = id.to_string();
        let id_resize = id.to_string();
        let id_size = id.to_string();
        let id_close = id.to_string();
        let id_retry = id.to_string();
        let group = gpui::SharedString::from(format!("tile-g-{id}"));
        // While printing in, the index counts up 00 -> NN.
        let shown_num = print.map_or(num, |s| num * s / PRINT_STEPS);

        // Index as a tiny keycap; it lights up on hover and turns red while the tile is referenced in chat.
        let index = div()
            .flex_none()
            .h(px(14.0))
            .min_w(px(20.0))
            .px(px(3.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(if referenced { style::red() } else { pal.cap })
            .font_family(style::mono())
            .text_size(px(9.0))
            .text_color(if referenced { style::red() } else { pal.faint })
            .group_hover(group.clone(), move |s| s.text_color(pal.fg))
            .child(format!("{shown_num:02}"));
        let mut header = div().flex_none().flex().items_center().justify_between().gap(px(10.0)).child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(index)
                .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(view.title.upper())),
        );
        if self.desk.edit {
            let (cw, ch) = self.canvas.size_of(id);
            header = header.child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("size-{id}")))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(pal.key)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.key_hover))
                            .font_family(style::mono())
                            .text_size(px(10.0))
                            .text_color(pal.fg)
                            .child(format!("{cw}×{ch}"))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    let cur = this.canvas.size_of(&id_size);
                                    let i = SIZE_CYCLE.iter().position(|s| *s == cur).unwrap_or(0);
                                    this.canvas.user_sizes.insert(id_size.clone(), SIZE_CYCLE[(i + 1) % SIZE_CYCLE.len()]);
                                    this.canvas.save_layout();
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        Self::key_label(i18n::t("delete"), style::red())
                            .bg(pal.key)
                            .id(gpui::SharedString::from(format!("del-{id}")))
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.key_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.canvas.remove(&id_close);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    ),
            );
        } else {
            header = header.child(
                div()
                    .flex_none()
                    .size(px(6.0))
                    .rounded_full()
                    .bg(if fresh { style::red() } else { pal.off })
                    .group_hover(group.clone(), move |s| s.bg(pal.muted)),
            );
        }

        // Footer: position on the desktop, data freshness, LIVE for data-bound tiles.
        let total = self.canvas.order.len();
        let mut footer = div()
            .flex_none()
            .h(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .font_family(style::mono())
            .text_size(px(style::size::LABEL))
            .text_color(pal.faint)
            .child(format!("{num:02}/{total:02}"));
        if let Some((text, bad)) = self.source_status(id) {
            footer = footer.child(div().text_color(if bad { style::red() } else { pal.faint }).child(text));
        }
        if src_error {
            // RETRY keycap: refetch now.
            footer = footer.child(div().flex_1()).child(
                div()
                    .id(gpui::SharedString::from(format!("retry-{id}")))
                    .h(px(14.0))
                    .px(px(5.0))
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(pal.cap)
                    .text_size(px(9.0))
                    .text_color(pal.fg)
                    .cursor_pointer()
                    .hover(move |s| s.border_color(pal.fg))
                    .active(|s| s.border_color(style::red()))
                    .child(i18n::t("retry"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.sources.refresh_now(&id_retry);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        } else if view.source.is_some() {
            footer = footer.child(div().flex_1()).child(div().text_color(pal.muted).child(i18n::t("live")));
        }

        let border = if selected { pal.fg } else if self.desk.edit { pal.faint } else { pal.edge };
        // Body size for content sizing (dot numerals scale to the module).
        self.desk.body.set((w - 40.0, h - 40.0 - 14.0 - 14.0 - 2.0 * 12.0));
        let body = if view.native { self.render_native(id, w - 40.0, &pal) } else { self.render_el(&self.bound_spec(id), id, true, &pal, cx) };
        // Print head: an overlay of paper whose top edge steps down, revealing the body.
        let head_top = 20.0 + 14.0 + 12.0;
        let print_cover = print.map(|s| head_top + (h - head_top) * s as f32 / PRINT_STEPS as f32);
        div()
            .id(gpui::SharedString::from(format!("tile-{id}")))
            .group(group)
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(20.0))
            .rounded(px(style::RADIUS))
            .bg(pal.bg)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .cursor_pointer()
            // Instant states, no tweens: the edge lights on hover, the module travels 2px when pressed.
            .when(!self.desk.edit && !selected, |d| d.hover(move |s| s.border_color(pal.edge_lit)))
            .when(!self.desk.edit, |d| d.active(move |s| s.top(px(y + 2.0))))
            .when(lift > 0.0, |d| {
                // Only a held tile (dragging) casts a shadow.
                d.shadow(vec![gpui::BoxShadow {
                    color: gpui::hsla(0.0, 0.0, 0.0, 0.6),
                    offset: gpui::point(px(0.0), px(12.0)),
                    blur_radius: px(24.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
            })
            // Lit top edge: light catching a machined surface.
            .child(div().absolute().top_0().left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(pal.bevel))
            .when(referenced, |d| d.child(div().absolute().top_0().left(px(20.0)).w(px(14.0)).h(px(2.0)).bg(style::red())))
            .child(header)
            // A broken source dims the body; the footer says why and offers RETRY.
            .child(div().flex_1().min_h_0().overflow_hidden().when(src_error, |d| d.opacity(0.4)).child(body))
            .child(footer)
            .when_some(print_cover, |d, top| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .top(px(top))
                        .bg(pal.bg)
                        .child(div().absolute().top_0().left(px(20.0)).right(px(20.0)).h(px(1.0)).bg(pal.faint)),
                )
            })
            .when(self.desk.edit, |d| {
                // Corner grip: drag to resize in grid cells.
                d.child(
                    div()
                        .id(gpui::SharedString::from(format!("grip-{id}")))
                        .absolute()
                        .right(px(8.0))
                        .bottom(px(8.0))
                        .size(px(22.0))
                        .rounded(px(7.0))
                        .cursor(gpui::CursorStyle::ResizeUpLeftDownRight)
                        .hover(|s| s.bg(style::key_hover()))
                        .flex()
                        .flex_col()
                        .items_end()
                        .justify_end()
                        .gap(px(2.0))
                        .p(px(5.0))
                        .child(div().flex().gap(px(2.0)).child(div().size(px(3.0)).rounded_full().bg(style::muted())))
                        .child(div().flex().gap(px(2.0)).children((0..2).map(|_| div().size(px(3.0)).rounded_full().bg(style::muted()))))
                        .child(div().flex().gap(px(2.0)).children((0..3).map(|_| div().size(px(3.0)).rounded_full().bg(style::muted()))))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                                let p = (pixels(e.position.x), pixels(e.position.y));
                                this.desk.pointer = p;
                                this.desk.drag = Some(Drag { id: id_resize.clone(), resize: true, start: p, grab: (0.0, 0.0), moved: false });
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    this.tile_menu(&id_menu, pixels(e.position.x), pixels(e.position.y));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    if this.desk.edit {
                        let p = (pixels(e.position.x), pixels(e.position.y));
                        this.desk.pointer = p;
                        this.desk.drag = Some(Drag { id: id_s.clone(), resize: false, start: p, grab: (p.0 - x, p.1 - y), moved: false });
                    }
                    if !this.desk.edit {
                        // Open the focus view (morphing from the tile's rect) only when there is more to see;
                        // otherwise the press travel is all that happens.
                        if this.desk.expanded.is_none() && this.can_expand(&id_open) {
                            this.desk.expanded = Some(Expanded { id: id_open.clone(), from: (x, y, w, h), t: 0.0, closing: false });
                        }
                        cx.notify();
                        return;
                    }
                    // Edit mode: the press started a drag above; a press without movement is a tap (drag_end).
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// Detail view: the backdrop dims, the tile morphs from its grid rect to a large centered panel
    /// with the full (unclamped, scrollable) content and ASK / REFRESH / CLOSE keys.
    fn render_expanded(&mut self, vw: f32, vh: f32, k: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(ex) = self.desk.expanded.as_mut() else { return Vec::new() };
        let target = if ex.closing { 0.0 } else { 1.0 };
        ex.t += (target - ex.t) * (k * 1.2).min(1.0);
        if (target - ex.t).abs() > 0.01 {
            self.desk.busy = true;
        }
        if ex.closing && ex.t < 0.02 {
            self.desk.expanded = None;
            return Vec::new();
        }
        let (id, from, t) = (ex.id.clone(), ex.from, ex.t);
        let Some(view) = self.canvas.views.get(&id) else {
            self.desk.expanded = None;
            return Vec::new();
        };
        let e = 1.0 - (1.0 - t).powi(3); // ease-out cubic
        // The focus view shows `detail` when the tile has one, else the full (unclamped) spec.
        let spec = if view.native { None } else { Some(self.bound_detail(&id).unwrap_or_else(|| self.bound_spec(&id))) };
        // Sized to its content: width follows the tile (1.8x, clamped), height the estimated content.
        let tw = (from.2 * 1.8).clamp(440.0_f32.min(vw - 80.0), (vw - 160.0).clamp(440.0, 980.0));
        let content_h = spec.as_ref().map_or(320.0, |s| crate::canvas::estimate(s, tw - 56.0, false).h);
        // Header row 32, divider 1, two 20 px gaps, padding 2x28, a little slack.
        let max_h = (vh - 56.0 - 150.0).max(240.0);
        let th = (content_h + 32.0 + 1.0 + 40.0 + 56.0 + 28.0).clamp(200.0, max_h);
        let (tx, ty) = ((vw - tw) / 2.0, 56.0 + ((max_h - th) / 2.0).max(0.0));
        let lerp = |a: f32, b: f32| a + (b - a) * e;
        let (x, y, w, h) = (lerp(from.0, tx), lerp(from.1, ty), lerp(from.2, tw), lerp(from.3, th));
        let title = view.title.clone();
        let index = self.canvas.order.iter().position(|o| *o == id).map(|i| i + 1).unwrap_or(0);

        let key = |label: &'static str, accent: bool| {
            div()
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(10.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()).border_color(style::faint()))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().size(px(6.0)).rounded_full().bg(if accent { style::red() } else { style::muted() }))
                .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(label))
        };
        let (id_ask, title_ask) = (id.clone(), title.clone());
        let (id_ref, title_ref) = (id.clone(), title.clone());
        let id_menu_x = id.clone();

        let backdrop = div()
            .id("expanded-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.72 * e))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    if let Some(ex) = this.desk.expanded.as_mut() {
                        ex.closing = true;
                    }
                    cx.notify();
                }),
            )
            .into_any_element();

        self.desk.body.set((w - 56.0, (h - 140.0).min(320.0)));
        let pal = Palette::for_tile(view.inverse);
        let inverse = view.inverse;
        let content = match &spec {
            None => self.render_native(&id, w - 56.0, &pal),
            Some(s) => self.render_el(s, &format!("x-{id}"), false, &pal, cx),
        };
        let panel = div()
            .id("expanded-panel")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .flex()
            .flex_col()
            .gap(px(20.0))
            .p(px(28.0))
            .rounded(px(20.0))
            .bg(pal.bg)
            .border_1()
            // Inverse: a slightly darker rim reads as the edge of a light machined plate.
            .border_color(if inverse { gpui::rgb(0xd2d2d2) } else { gpui::rgb(0x3a3a3a) })
            .overflow_hidden()
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.8 * e),
                offset: gpui::point(px(0.0), px(30.0)),
                blur_radius: px(80.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            // Clicks inside the panel must not reach the backdrop.
            .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    this.tile_menu(&id_menu_x, pixels(e.position.x), pixels(e.position.y));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            // Lit top edge (white on the light plate too, where it reads as a polished chamfer).
            .child(div().absolute().top_0().left(px(20.0)).right(px(20.0)).h(px(1.0)).bg(if inverse { gpui::rgb(0xffffff) } else { style::bevel() }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(div().font_family(style::mono()).text_size(px(12.0)).text_color(pal.faint).child(format!("{index:02}")))
                            .child(div().font_family(style::mono()).text_size(px(12.0)).text_color(pal.fg).child(title.upper())),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(key(i18n::t("ask"), true).id("x-ask").active(|s| s.bg(style::faint())).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.desk.typing = true;
                                    this.input = format!("[{title_ask} · {id_ask}] ");
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ))
                            .child(key(i18n::t("refresh"), false).id("x-refresh").active(|s| s.bg(style::faint())).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    // Data-bound tiles refetch on their own; only plain tiles need the agent.
                                    if !this.sources.refresh_now(&id_ref) {
                                        this.user_prompt(format!("Refresh the '{title_ref}' tile (id: {id_ref}) with up-to-date data."));
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ))
                            .child(key(i18n::t("close"), false).id("x-close").active(|s| s.bg(style::faint())).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _e, _w, cx| {
                                    if let Some(ex) = this.desk.expanded.as_mut() {
                                        ex.closing = true;
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(div().h(px(1.0)).w_full().bg(pal.rule))
            .child(div().id("expanded-scroll").flex_1().min_h_0().overflow_y_scroll().child(content))
            .into_any_element();
        vec![backdrop, panel]
    }

    fn render_topbar(&self, cx: &mut Context<Self>) -> AnyElement {
        use chrono::{Datelike, Timelike};
        let now = chrono::Local::now();
        let days = i18n::weekdays_short();
        let months = i18n::months_short();
        let date = format!("{} {:02} {}", days[now.weekday().num_days_from_monday() as usize], now.day(), months[now.month0() as usize]);
        let clock = format!("{:02}:{:02}", now.hour(), now.minute());
        // Agent state word; red only when it needs the user (a permission ask, or no agent at all).
        let (state_word, state_color) = match self.state {
            AgentState::Idle => (i18n::t("state_idle"), style::faint()),
            AgentState::Thinking => (i18n::t("state_thinking"), style::text()),
            AgentState::Connecting => (i18n::t("state_connecting"), style::muted()),
            AgentState::Permission => (i18n::t("state_alert"), style::red()),
            AgentState::Offline => (i18n::t("state_offline"), style::red()),
        };
        // The LIVE dot is red only for 2 s after a heartbeat finished.
        let beat = self.last_heartbeat_done.map_or(false, |i| i.elapsed().as_secs_f32() < 2.0);
        let live = match self.last_heartbeat_done.map(|i| i.elapsed().as_secs() / 60) {
            Some(0) => i18n::t("live_now").to_string(),
            Some(m) => i18n::tf("live_min", m),
            None => i18n::t("live").to_string(),
        };
        let edit_label = if self.desk.edit { i18n::t("done") } else { i18n::t("edit") };

        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(56.0))
            .px(px(28.0))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.0))
                    .child(div().font_family(style::mono()).text_size(px(15.0)).text_color(style::text()).child(clock))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(date))
                    .child(div().w(px(1.0)).h(px(10.0)).bg(style::edge()))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(state_color).child(state_word)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().size(px(6.0)).rounded_full().bg(if beat { style::red() } else { style::faint() }))
                            .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(live)),
                    )
                    .child(
                        div()
                            .id("edit-key")
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(10.0))
                            .bg(if self.desk.edit { style::text() } else { style::key() })
                            .border_1()
                            .border_color(style::edge())
                            .cursor_pointer()
                            .font_family(style::mono())
                            .text_size(px(11.0))
                            .text_color(if self.desk.edit { style::bg() } else { style::text() })
                            .child(edit_label)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _e, _w, cx| {
                                    this.desk.edit = !this.desk.edit;
                                    this.desk.selected = None;
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Caption ticker strip: a slim module attached above the dock, as wide as the dock. The label
    /// sits left (red when it is an alert); the text types out in steps (~60 chars/s, timer-driven on
    /// the dock surface) and, when longer than the strip, ticks on at reading speed showing its tail.
    fn render_caption(&mut self, x: f32, y: f32, w: f32) -> Option<AnyElement> {
        let c = self.caption.as_ref().filter(|c| c.visible())?;
        let label_color = if c.alert { style::red() } else { style::muted() };
        let label_w = c.label.chars().count() as f32 * 6.2 + 14.0;
        let text_w = (w - 28.0 - label_w - if c.progress { 30.0 } else { 0.0 }).max(40.0);
        // Characters that surely fit (Inter 14px averages ~7.4 px).
        let window = (text_w / 7.4).max(4.0) as usize;
        let chars: Vec<char> = c.text.chars().collect();
        let n = c.revealed(window);
        let overflow = n > window;
        // Overflowing: show a generous tail, right-aligned, clipped on the left (the newest words stay visible).
        let start = if overflow { n.saturating_sub(window * 3 / 2) } else { 0 };
        let shown: String = chars[start..n].iter().collect();
        let text = if c.progress {
            div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(shown)
        } else {
            div().flex_none().whitespace_nowrap().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(shown)
        };
        // Tool progress: three dots light one by one (4 steps per second), then start over.
        let lit = (c.since.elapsed().as_secs_f32() * 4.0) as usize % 4;
        let progress = c.progress;
        let label = c.label.clone();
        self.desk.caption_window = window;
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(STRIP_H))
                .px(px(14.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .overflow_hidden()
                .rounded(px(12.0))
                .bg(style::tile())
                .border_1()
                .border_color(style::edge())
                .child(div().absolute().top_0().left(px(12.0)).right(px(12.0)).h(px(1.0)).bg(style::bevel()))
                .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(label_color).child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .overflow_hidden()
                        .when(overflow, |d| d.justify_end())
                        .child(text)
                        .when(progress, |d| {
                            d.child(div().flex_none().flex().gap(px(4.0)).children(
                                (0..3).map(|i| div().size(px(4.0)).rounded_full().bg(if i < lit { style::text() } else { style::faint() })),
                            ))
                        }),
                )
                .into_any_element(),
        )
    }

    /// Updates the dock's morphing width (closed: keys + orb; open: text input). Returns it.
    fn update_dock_width(&mut self, vw: f32, k: f32) -> f32 {
        let n_apps = apps::APPS.len() as f32;
        let closed_w = n_apps * apps::KEY + n_apps * 12.0 + ORB + 6.0 + 32.0;
        let full_w = (vw - 120.0).min(640.0).max(closed_w + 40.0);
        let target_w = if self.desk.typing { full_w } else { closed_w };
        if self.desk.dock_w < 1.0 {
            self.desk.dock_w = closed_w;
        }
        self.desk.dock_w += (target_w - self.desk.dock_w) * k;
        if (self.desk.dock_w - target_w).abs() < 0.5 {
            self.desk.dock_w = target_w;
        }
        self.desk.dock_anim = self.desk.dock_w != target_w;
        self.desk.dock_closed_w = closed_w;
        self.desk.dock_full_w = full_w;
        self.desk.dock_w
    }

    /// Dock layer, stacked upwards from the dock: caption strip, chip tray, then the @mention picker
    /// or the settings panel. Records pointer-receiving areas in `desk.hit` (the layer-shell input
    /// region; transparent parts, and the caption strip, pass clicks through to windows below).
    fn render_dock_layer(&mut self, vw: f32, vh: f32, t: f32, k: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        self.desk.hit.clear();
        let dock_w = self.update_dock_width(vw, k);
        let dock_h = ORB + 16.0;
        // Top edge of the stack so far.
        let mut top = vh - 24.0 - dock_h;

        if self.caption.as_ref().map_or(false, |c| c.visible()) {
            top -= 6.0 + STRIP_H;
            if let Some(strip) = self.render_caption((vw - dock_w) / 2.0, top, dock_w) {
                out.push(strip);
            }
        }
        // Referenced tiles live in a tray above, so the input keeps its full width.
        if self.desk.typing && !self.refs.is_empty() {
            let w = (vw - 120.0).min(640.0);
            top -= 8.0 + TRAY_H;
            self.desk.hit.push(((vw - w) / 2.0, top, w, TRAY_H));
            out.push(self.render_ref_tray(w, top, cx));
        }
        if self.settings_open {
            let w = (vw - 120.0).min(560.0);
            self.desk.hit.push(((vw - w) / 2.0, top - 8.0 - 600.0, w, 600.0));
            out.push(
                div()
                    .absolute()
                    .bottom(px(vh - top + 8.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(self.render_settings(vw, cx))
                    .into_any_element(),
            );
        } else if !self.mention_matches().is_empty() {
            // @mention picker on top of the stack.
            let matches = self.mention_matches();
            let w = 380.0;
            let h = 44.0 + matches.len() as f32 * 36.0;
            self.desk.hit.push(((vw - w) / 2.0, top - 8.0 - h, w, h));
            let rows: Vec<AnyElement> = matches
                .into_iter()
                .enumerate()
                .map(|(i, (id, title))| {
                    let pick = id.clone();
                    div()
                        .id(gpui::SharedString::from(format!("mention-{id}")))
                        .h(px(36.0))
                        .px(px(12.0))
                        .rounded(px(10.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .cursor_pointer()
                        .when(i == 0, |d| d.bg(style::key()))
                        .hover(|s| s.bg(style::key_hover()))
                        .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(12.0)).text_color(style::text()).child(format!("@{}", title.upper())))
                        .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(id))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.pick_mention(&pick);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .into_any_element()
                })
                .collect();
            out.push(
                div()
                    .absolute()
                    .bottom(px(vh - top + 8.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w(px(w))
                            .p(px(6.0))
                            .flex()
                            .flex_col()
                            .rounded(px(16.0))
                            .bg(style::tile())
                            .border_1()
                            .border_color(gpui::rgb(0x3a3a3a))
                            .child(
                                div()
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .flex()
                                    .items_center()
                                    .font_family(style::mono())
                                    .text_size(px(10.0))
                                    .text_color(style::muted())
                                    .child(i18n::t("mention_hint")),
                            )
                            .children(rows),
                    )
                    .into_any_element(),
            );
        }
        out.push(self.render_dock(vw, vh, t, cx));
        out
    }

    /// A row of @chips for the tiles attached to the next message; overflow collapses into "+N".
    fn render_ref_tray(&self, w: f32, top: f32, cx: &mut Context<Self>) -> AnyElement {
        let max_chips = ((w - 120.0) / 150.0).floor().max(1.0) as usize;
        let n = self.refs.len();
        let shown: Vec<String> = self.refs.iter().take(if n > max_chips { max_chips - 1 } else { n }).cloned().collect();
        let hidden = n - shown.len();
        let chip = |label: String| {
            div()
                .flex_none()
                .max_w(px(150.0))
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(8.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .font_family(style::mono())
                .text_size(px(10.0))
                .text_color(style::text())
                .child(div().min_w_0().truncate().child(label))
        };
        let mut row = div()
            .w(px(w))
            .h(px(TRAY_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(14.0))
            .bg(style::tile())
            .border_1()
            .border_color(style::edge())
            .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(format!("{n:02}")));
        let armed_id = if self.desk.armed_ref { self.refs.last().cloned() } else { None };
        for id in shown {
            let armed = armed_id.as_deref() == Some(id.as_str());
            let title = self.canvas.views.get(&id).map(|v| v.title.clone()).unwrap_or_else(|| id.clone());
            let drop = id.clone();
            row = row.child(
                chip(format!("@{}", title.upper()))
                    .when(armed, |c| c.border_color(style::red()))
                    .id(gpui::SharedString::from(format!("ref-{id}")))
                    .cursor_pointer()
                    .hover(|s| s.border_color(style::red()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.refs.retain(|r| *r != drop);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        if hidden > 0 {
            row = row.child(chip(format!("+{hidden}")).text_color(style::muted()));
        }
        row = row.child(div().flex_1()).child(
            div()
                .id("ref-clear")
                .flex_none()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .font_family(style::mono())
                .text_size(px(10.0))
                .text_color(style::faint())
                .child(i18n::t("clear"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.refs.clear();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
        );
        div().absolute().top(px(top)).left_0().right_0().flex().justify_center().child(row).into_any_element()
    }

    fn render_dock(&mut self, vw: f32, vh: f32, t: f32, cx: &mut Context<Self>) -> AnyElement {
        let (w, closed_w, full_w) = (self.desk.dock_w, self.desk.dock_closed_w, self.desk.dock_full_w);
        // 0 = closed (apps + orb), 1 = fully open text input
        let openness = ((w - closed_w) / (full_w - closed_w)).clamp(0.0, 1.0);
        let listening = self.desk.listening_until.map_or(false, |u| Instant::now() < u);

        let tool = self.tool_until.map_or(false, |u| Instant::now() < u);
        let mode = if listening {
            orb::Mode::Listening
        } else {
            match self.state {
                AgentState::Thinking if tool => orb::Mode::Tool,
                AgentState::Thinking | AgentState::Connecting => orb::Mode::Thinking,
                AgentState::Permission => orb::Mode::Alert,
                AgentState::Offline => orb::Mode::Offline,
                AgentState::Idle => orb::Mode::Idle,
            }
        };
        let dock_h = ORB + 16.0;
        let focused = self.desk.dock_focused || self.desk.desktop_focused;
        let orb_size = ORB - (ORB - 44.0) * openness;
        let x = (vw - w) / 2.0;
        let y = vh - 24.0 - dock_h;
        self.desk.hit.push((x, y, w, dock_h));

        // The orb sits in a recessed well, like a grille set into the module.
        let orb_el = div()
            .flex_none()
            .size(px(orb_size + 6.0))
            .rounded_full()
            .bg(style::bg())
            .border_1()
            .border_color(style::edge())
            .flex()
            .items_center()
            .justify_center()
            .child(self.desk.orb.sphere(t, mode, orb_size))
            .id("orb")
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    if !this.desk.typing {
                        this.desk.typing = true;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                    this.orb_menu(pixels(e.position.x), pixels(e.position.y));
                    cx.stop_propagation();
                    cx.notify();
                }),
            );

        let mut dock = div()
            .id("dock")
            // Hovering the dock reveals the key legends.
            .group("dock")
            .absolute()
            .top(px(y))
            .left(px(x))
            .w(px(w))
            .h(px(dock_h))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(22.0))
            .bg(style::tile())
            .border_1()
            .border_color(if self.desk.typing && focused { gpui::rgb(0x3a3a3a) } else { style::edge() })
            .px(px(16.0))
            .child(div().absolute().top_0().left(px(22.0)).right(px(22.0)).h(px(1.0)).bg(style::bevel()));

        if openness < 0.05 {
            // Closed: a hardware strip, app keys with the orb in the middle.
            let half = apps::APPS.len() / 2;
            let left: Vec<AnyElement> = apps::APPS[..half].iter().map(|a| self.render_app_key(a, cx)).collect();
            let right: Vec<AnyElement> = apps::APPS[half..].iter().map(|a| self.render_app_key(a, cx)).collect();
            dock = dock.justify_center().gap(px(12.0)).children(left).child(orb_el).children(right);
        } else {
            dock = dock.gap(px(14.0)).child(orb_el);

            // Text only when nearly fully open; never wraps, overflow is clipped.
            if self.desk.typing && openness > 0.92 {
                // Red caret, 530 ms on / 530 ms off, only while a shell surface really has the keyboard.
                let caret_on = focused && (t / 0.53) as i64 % 2 == 0;
                let (text, color) = if self.input.is_empty() {
                    let hint = if focused { i18n::t("prompt_placeholder") } else { i18n::t("click_to_type") };
                    (hint.to_string(), style::faint())
                } else {
                    let chars: Vec<char> = self.input.chars().collect();
                    let tail: String = chars[chars.len().saturating_sub(60)..].iter().collect();
                    (tail, if focused { style::text() } else { style::muted() })
                };
                let caret = div().flex_none().w(px(2.0)).h(px(18.0)).bg(if caret_on { style::red() } else { gpui::rgba(0x00000000) });
                let field = div()
                    .flex_1()
                    .min_w_0()
                    .mr(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(style::mono())
                    .text_size(px(15.0))
                    .text_color(color);
                // An empty field shows the caret before the hint, a filled one after the text.
                dock = dock.child(if self.input.is_empty() {
                    field.child(caret).child(div().ml(px(8.0)).child(text))
                } else {
                    field.child(div().min_w_0().overflow_hidden().child(text)).child(caret)
                });
            }
        }
        // Clicking anywhere on the open dock means "I want to type": take keyboard focus.
        dock.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _e, window, cx| {
                if this.desk.typing {
                    let handle = if this.dock_window.is_some() { this.dock_focus.clone() } else { this.focus.clone() };
                    window.focus(&handle, cx);
                    cx.notify();
                }
            }),
        )
        .into_any_element()
    }

    /// The dock needs every frame (thinking/alert orb, morphing, menu fading in); otherwise idle_fps is enough.
    pub(crate) fn dock_busy(&self) -> bool {
        let listening = self.desk.listening_until.map_or(false, |u| Instant::now() < u);
        self.desk.dock_anim
            || listening
            || matches!(self.state, AgentState::Thinking | AgentState::Connecting | AgentState::Permission)
            || self.desk.menu.as_ref().map_or(false, |m| m.animating())
            || self.desk.orb.animating()
    }

    /// Pointer moved (desktop window). Returns true while a drag is in progress.
    pub(crate) fn drag_move(&mut self, x: f32, y: f32) -> bool {
        self.desk.pointer = (x, y);
        let Some(d) = self.desk.drag.as_mut() else { return false };
        if !d.moved && (x - d.start.0).abs() + (y - d.start.1).abs() > 5.0 {
            d.moved = true;
            self.desk.selected = None;
        }
        if !d.moved {
            return true;
        }
        let (id, resize) = (d.id.clone(), d.resize);
        if resize {
            if let Some((_, rx, ry, _, _)) = self.desk.rects.iter().find(|r| r.0 == id).cloned() {
                let cols = ((x - rx + GAP) / (self.desk.col_w + GAP)).round().clamp(1.0, COLS as f32) as u32;
                let rows = ((y - ry + GAP) / (ROW_H + GAP)).round().clamp(1.0, 3.0) as u32;
                if self.canvas.size_of(&id) != (cols, rows) {
                    self.canvas.user_sizes.insert(id, (cols, rows));
                }
            }
        } else {
            // Insert (not swap): the held tile takes the hovered tile's place and the rest shift along.
            let over = self
                .desk
                .rects
                .iter()
                .find(|r| r.0 != id && x >= r.1 && x <= r.1 + r.3 && y >= r.2 && y <= r.2 + r.4)
                .map(|r| r.0.clone());
            if over != self.desk.drag_over {
                if let Some(target) = &over {
                    let from = self.canvas.order.iter().position(|o| *o == id);
                    let to = self.canvas.order.iter().position(|o| o == target);
                    if let (Some(f), Some(t)) = (from, to) {
                        let item = self.canvas.order.remove(f);
                        self.canvas.order.insert(t, item);
                    }
                }
                self.desk.drag_over = over;
            }
        }
        true
    }

    /// Mouse released. A press without movement is a tap: select, then tap another tile to swap.
    pub(crate) fn drag_end(&mut self) -> bool {
        let Some(d) = self.desk.drag.take() else { return false };
        self.desk.drag_over = None;
        if d.moved {
            self.canvas.save_layout();
        } else if !d.resize {
            match self.desk.selected.take() {
                Some(sel) if sel != d.id => {
                    let a = self.canvas.order.iter().position(|x| *x == sel);
                    let b = self.canvas.order.iter().position(|x| *x == d.id);
                    if let (Some(a), Some(b)) = (a, b) {
                        self.canvas.order.swap(a, b);
                        self.canvas.save_layout();
                    }
                }
                Some(_) => {}
                None => self.desk.selected = Some(d.id),
            }
        }
        true
    }

    pub(crate) fn on_scroll(&mut self, ev: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(40.0));
        self.desk.target_scroll -= pixels(d.y);
        cx.notify();
    }
}
