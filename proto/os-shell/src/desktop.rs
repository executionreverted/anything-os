//! Desktop: the vertically scrolling bento grid with crop marks, the ghost module of a tile being built,
//! the empty-desktop placeholders, edit-mode dragging and scrolling. Tiles are drawn by tile.rs, the
//! focus view by expanded.rs, the status strip by topbar.rs and the dock layer by dock.rs.
//! Under Hyprland the desktop and the dock live in separate layer-shell surfaces (os-desktop, os-dock);
//! elsewhere (e.g. Windows during development) everything renders in one window.
use crate::expanded::Expanded;
use crate::fx::{Fx, FxEvent};
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, ScrollEvent, Window};
use std::collections::HashMap;
use std::time::Instant;

pub const COLS: u32 = 6;
pub const ROW_H: f32 = 168.0;
pub const GAP: f32 = 14.0;
const TOP: f32 = 76.0;
const BOTTOM_RESERVE: f32 = 150.0;
/// Ghost module holding the place of a tile the agent is building.
const GHOST: &str = "~building";
/// Placeholder modules on an empty desktop.
const EMPTY: &str = "~empty-";
/// Print-in of a new tile: 6 steps of 30 ms.
pub(crate) const PRINT_STEPS: usize = 6;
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
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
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
    /// Size of the tile body being rendered (content scales to it) and memory for the changed-dots flash.
    pub body: std::cell::Cell<(f32, f32)>,
    pub dot_memory: std::cell::RefCell<HashMap<String, (String, Option<String>, Instant)>>,
    pub flash_live: std::cell::Cell<bool>,
    /// Backspace on an empty input arms the last chip; a second one removes it.
    pub armed_ref: bool,
    /// Keyboard focus to move at the next frame of the input's surface: to the input (true) or back to
    /// the surface (false, so keys keep arriving once the input is gone).
    pub focus_input: Option<bool>,
    /// The input was drawn in the last dock frame (it is hidden while the dock morphs).
    pub input_shown: bool,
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
    pub(crate) dock_anim: bool,
    pub(crate) rects: Vec<(String, f32, f32, f32, f32)>,
    /// Height of the desktop viewport at the last frame (which tile rects are on screen).
    pub(crate) view_h: f32,
    col_w: f32,
    drag_over: Option<String>,
    /// The agent is building a tile (a render_ui call is running): a ghost module holds index 00.
    pub building: Option<Building>,
    /// Tiles that just arrived (print-in).
    pub born: HashMap<String, Instant>,
    /// How many caption characters fit the ticker strip (for the typewriter's pacing).
    pub caption_window: usize,
    /// The trail as last drawn (to notice the line that scrolls out of the top) and the lines shredding away.
    pub(crate) trail_prev: Vec<crate::dock::TrailLine>,
    pub(crate) trail_prev_top: f32,
    pub(crate) shreds: Vec<crate::dock::Shred>,
    pub(crate) dock_closed_w: f32,
    pub(crate) dock_full_w: f32,
    /// The pointer is over the dock, or over the window shelf above it (the shelf shows while either is).
    pub(crate) dock_hover: bool,
    pub(crate) shelf_hover: bool,
    /// The fx bus (fx.rs): events that visuals and sounds read, drained by the shared ticker.
    pub fx_queue: Vec<FxEvent>,
}

pub struct Building {
    pub since: Instant,
    pub size: (u32, u32),
}

pub struct Drag {
    pub id: String,
    pub resize: bool,
    pub(crate) start: (f32, f32),
    /// Pointer offset inside the tile when the drag started.
    pub(crate) grab: (f32, f32),
    pub moved: bool,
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
            body: std::cell::Cell::new((400.0, 200.0)),
            dot_memory: std::cell::RefCell::new(HashMap::new()),
            flash_live: std::cell::Cell::new(false),
            armed_ref: false,
            focus_input: None,
            input_shown: false,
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
            view_h: 0.0,
            col_w: 100.0,
            drag_over: None,
            building: None,
            born: HashMap::new(),
            caption_window: 40,
            trail_prev: Vec::new(),
            trail_prev_top: 0.0,
            shreds: Vec::new(),
            dock_closed_w: 0.0,
            dock_full_w: 0.0,
            dock_hover: false,
            shelf_hover: false,
            fx_queue: Vec::new(),
        }
    }

    /// Step of the build scanner (8 per second) while a tile is being built.
    pub fn scanner_step(&self) -> Option<u64> {
        self.building.as_ref().map(|b| (b.since.elapsed().as_secs_f32() * 8.0) as u64)
    }

    /// Tiles on screen at the last frame: their rect meets the viewport, or they are open in the
    /// focus view. Nothing is on screen while windows cover the desktop.
    pub fn on_screen(&self, covered: bool) -> std::collections::HashSet<String> {
        if covered {
            return Default::default();
        }
        let mut ids: std::collections::HashSet<String> =
            self.rects.iter().filter(|(_, _, y, _, h)| y + h > 0.0 && *y < self.view_h).map(|r| r.0.clone()).collect();
        ids.extend(self.expanded.as_ref().map(|e| e.id.clone()));
        ids
    }

    /// Center of a tile's on-screen rect (this frame).
    pub fn tile_center(&self, id: &str) -> Option<(f32, f32)> {
        self.rects.iter().find(|r| r.0 == id).map(|r| (r.1 + r.3 / 2.0, r.2 + r.4 / 2.0))
    }

    /// The desktop surface still moves (scroll, reflow, print-in, focus view, drag). `dt` is the frame step
    /// in seconds; the grid's springs (W12) will step here.
    pub fn animating(&mut self, _dt: f32) -> bool {
        self.busy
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
        let mut out = self.render_grid(vw, vh, k, cx);
        out.push(self.render_topbar(cx));
        // While the input is open, a click anywhere on the desktop closes it (the draft is kept).
        // It sits under the dock, so clicks on the dock itself still reach it.
        out.extend(self.render_input_catcher(cx));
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

    fn render_grid(&mut self, vw: f32, vh: f32, k: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
        self.desk.view_h = vh;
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
    /// and an 8-dot scanner whose lit dot steps at 8 fps (driven by the shared ticker, not frames).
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
                    .children((0..8).map(|i| div().size(px(6.0)).rounded_full().bg(if i == lit { style::text() } else { style::dot_off() }))),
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
                    this.open_input();
                    this.with_input(cx, |input, window, cx| input.set_text(i18n::t("m_new_tile_prefill"), window, cx));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// Pointer moved (desktop window). Returns true while a drag is in progress.
    pub(crate) fn drag_move(&mut self, x: f32, y: f32) -> bool {
        self.desk.pointer = (x, y);
        let Some(d) = self.desk.drag.as_mut() else { return false };
        if !d.moved && (x - d.start.0).abs() + (y - d.start.1).abs() > 5.0 {
            d.moved = true;
            self.desk.selected = None;
            self.fx(Fx::DragLift, Some((x, y)));
        }
        let Some(d) = self.desk.drag.as_ref() else { return false };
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
                    self.fx(Fx::DragSnap, Some((x, y)));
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
                        self.fx(Fx::DragSnap, Some((x, y)));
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
            self.fx(Fx::DragDrop, Some(self.desk.pointer));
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

    /// Enters or leaves edit mode (clearing the tap selection).
    pub(crate) fn toggle_edit(&mut self) {
        self.desk.edit = !self.desk.edit;
        self.desk.selected = None;
    }

    pub(crate) fn on_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(40.0));
        self.desk.target_scroll -= pixels(d.y);
        cx.notify();
    }
}
