//! Desktop: the vertically scrolling bento grid (its crop marks are drawn by os-backdrop underneath, see
//! backdrop_client.rs), the ghost module of a tile being built,
//! the empty-desktop placeholders, edit-mode dragging and scrolling. Tiles are drawn by tile.rs, the
//! focus view by expanded.rs, the dock layer by dock.rs; the status strip is its own view (topbar.rs).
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
/// Crop marks start below the top bar.
const MARKS_TOP: f32 = 60.0;

/// Which part of the UI a window renders.
#[derive(Clone, Copy, PartialEq)]
pub enum Part {
    All,
    Desktop,
    Dock,
}

pub struct Desktop {
    /// Every tile's springs, the scroll, the recede and the frame policy (deskmotion.rs).
    pub(crate) motion: crate::deskmotion::DeskMotion,
    /// A desktop spring moved or was retargeted this frame.
    pub(crate) moving: bool,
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
    /// Open context menu, and items that inner elements contributed to the next one (innermost first).
    pub menu: Option<crate::menu::Menu>,
    pub menu_extra: Vec<crate::menu::Item>,
    /// Edit mode drag (move or corner resize), pointer position and this frame's target tile rects.
    pub drag: Option<Drag>,
    pub pointer: (f32, f32),
    /// Something on the desktop is moving this frame (keep requesting frames).
    pub busy: bool,
    pub(crate) rects: Vec<(String, f32, f32, f32, f32)>,
    /// Height of the desktop viewport at the last frame (which tile rects are on screen).
    pub(crate) view_h: f32,
    col_w: f32,
    /// Grid columns and the grid's top edge at the last frame (a workspace's tile region narrows them).
    pub(crate) cols: u32,
    grid_top: f32,
    drag_over: Option<String>,
    /// The agent is building a tile (a render_ui call is running): a ghost module holds index 00.
    pub building: Option<Building>,
    /// Tiles that just arrived (print-in).
    pub born: HashMap<String, Instant>,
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
            motion: crate::deskmotion::DeskMotion::new(),
            moving: false,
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
            menu: None,
            menu_extra: Vec::new(),
            drag: None,
            pointer: (0.0, 0.0),
            busy: true,
            rects: Vec::new(),
            view_h: 0.0,
            col_w: 100.0,
            cols: COLS,
            grid_top: TOP,
            drag_over: None,
            building: None,
            born: HashMap::new(),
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

    /// The desktop surface wants vsync frames (Full motion, a drag, the menu, a dot flash). The grid's
    /// springs step at the top of each desktop frame on their own clock (deskmotion.rs), because Lean
    /// keyframes are farther apart than the frame stats' dt clamp; on Lean they pace themselves.
    pub fn animating(&mut self, _dt: f32) -> bool {
        self.busy
    }
}

/// Dense bento packing into `cols` (at most `COLS`) columns: each tile goes into the first free cell
/// where it fits.
fn pack(items: &[(String, (u32, u32))], cols: u32) -> Vec<(String, u32, u32, u32, u32)> {
    let cols = cols.clamp(1, COLS);
    let mut occ: Vec<[bool; COLS as usize]> = Vec::new();
    let mut out = Vec::new();
    for (id, (w, h)) in items {
        let (w, h) = ((*w).min(cols), *h);
        let mut row = 0u32;
        'search: loop {
            while occ.len() < (row + h) as usize {
                occ.push([false; COLS as usize]);
            }
            for col in 0..=(cols - w) {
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

impl Shell {
    pub(crate) fn render_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let vp = window.viewport_size();
        let (vw, vh) = (pixels(vp.width), pixels(vp.height));
        let t = self.start.elapsed().as_secs_f32();

        if part == Part::Dock {
            // Dock menus are the Island's top segment.
            return self.render_dock_layer(vw, vh, t, cx);
        }

        self.desk.busy = self.desk.drag.is_some();
        self.desk.motion.surface = Some(window.window_handle());
        self.motion_begin_frame();
        let mut out = self.render_grid(vw, vh, cx);
        self.motion_end_frame(cx);
        out.extend(self.embedded_bar(part));
        // While the input is open, a click anywhere on the desktop closes it (the draft is kept).
        // It sits under the dock, so clicks on the dock itself still reach it.
        out.extend(self.render_input_catcher(cx));
        if part == Part::All {
            out.extend(self.render_dock_layer(vw, vh, t, cx));
        }
        // The catcher lives on the desktop even for dock menus, so clicking anywhere else closes them.
        out.extend(self.render_menu_catcher(cx));
        if let Some(menu) = self.render_menu(part, vw, vh, cx) {
            out.push(menu);
        }
        out
    }

    fn render_grid(&mut self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // The active intent workspace decides which tiles show, and may confine them to its tile region
        // (a column of its layout); stored sizes stay, the display clamps them to the region's columns.
        let (shown, region) = self.ws_tiles();
        let (left, grid_w, cols, top, bottom) = match region {
            Some(r) => (r.x, r.w, crate::workspaces::region_cols(r.w), r.y.max(TOP), r.y + r.h),
            None => {
                let grid_w = (vw - 96.0).min(1320.0).max(600.0);
                ((vw - grid_w) / 2.0, grid_w, COLS, TOP, vh - BOTTOM_RESERVE)
            }
        };
        let col_w = (grid_w - GAP * (cols as f32 - 1.0)) / cols as f32;
        self.desk.cols = cols;
        self.desk.grid_top = top;
        let composing = self.ws_composing().map(String::from);

        let mut items: Vec<(String, (u32, u32))> = shown
            .into_iter()
            .map(|id| {
                let (w, h) = self.canvas.size_of(&id);
                (id, (w.min(cols), h))
            })
            .collect();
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
        let placed = pack(&items, cols);
        let rows = placed.iter().map(|(_, _, r, _, h)| r + h).max().unwrap_or(0);
        let content_h = top + rows as f32 * (ROW_H + GAP);
        let max_scroll = (content_h - bottom).max(0.0);
        self.desk.target_scroll = self.desk.target_scroll.clamp(0.0, max_scroll);
        if self.desk.motion.scroll.target() != self.desk.target_scroll {
            // Each wheel notch retargets the SCROLL spring; its velocity carries over.
            self.desk.motion.scroll.to(self.desk.target_scroll);
            self.desk.moving = true;
        }
        self.desk.scroll = self.desk.motion.scroll.get();

        let mut out: Vec<AnyElement> = Vec::new();
        self.desk.col_w = col_w;
        self.desk.rects.clear();
        self.desk.view_h = vh;
        let dragging = self.desk.drag.as_ref().filter(|d| d.moved && !d.resize).map(|d| (d.id.clone(), d.grab));
        let mut on_top: Vec<AnyElement> = Vec::new();

        // y in whole px: rows are a whole number of px apart, so each mark lands where rounding it alone
        // would put it, and the scroll's sub-px settling never costs the backdrop a frame.
        self.backdrop.grid(crate::backdrop_client::Grid {
            x: left - GAP / 2.0,
            y: (top - GAP / 2.0 - self.desk.scroll).round(),
            dx: col_w + GAP,
            dy: ROW_H + GAP,
            cols,
            top: MARKS_TOP,
            edit: self.desk.edit,
        });
        if self.desk.edit {
            out.extend(self.render_column_numbers(left, col_w));
        }
        let mut ghost_rect = None;

        let ghost_shift = usize::from(building.is_some());
        // Tiles that are no longer placed shrink and fade where they were, under the grid.
        self.motion_prune(&placed);
        for (d, title, inverse) in self.motion_leaving() {
            out.push(Self::render_leaving(&d, title, inverse));
        }
        let origin = (left, top);
        let held_lift = dragging.as_ref().and_then(|(d, _)| self.desk.motion.tiles.get(d)).map_or(0.0, |m| m.lift.get());
        for (idx, (id, col, row, w, h)) in placed.iter().enumerate() {
            let tx = left + *col as f32 * (col_w + GAP);
            let ty = top + *row as f32 * (ROW_H + GAP);
            let tw = *w as f32 * col_w + (*w as f32 - 1.0) * GAP;
            let th = *h as f32 * ROW_H + (*h as f32 - 1.0) * GAP;
            let held = dragging.as_ref().filter(|(d, _)| d == id).map(|(_, g)| *g);
            let mut d = self.motion_place(id, (tx, ty, tw, th), held, origin);
            if id == GHOST {
                ghost_rect = Some((tx, ty - self.desk.scroll, tw, th));
                out.push(self.render_ghost(d.x, d.y, d.w, d.h));
                continue;
            }
            if id.starts_with(EMPTY) {
                out.push(self.render_empty_slot(id, d.x, d.y, d.w, d.h, cx));
                continue;
            }
            let num = idx + 1 - ghost_shift;
            self.desk.rects.push((id.clone(), tx, ty - self.desk.scroll, tw, th));
            if held.is_some() {
                // The slot the held tile will drop into.
                out.push(
                    div()
                        .absolute()
                        .left(px(tx))
                        .top(px(ty - self.desk.scroll))
                        .w(px(tw))
                        .h(px(th))
                        .rounded(px(style::RADIUS))
                        .border_1()
                        .border_color(style::faint())
                        .bg(gpui::rgba(0xffffff06))
                        .into_any_element(),
                );
                on_top.push(self.render_tile(num, id, &d, cx));
                continue;
            }
            self.motion_ambient(id, &mut d, held_lift);
            if d.opacity <= 0.001 || d.y > vh || d.y + d.h < 0.0 {
                continue;
            }
            out.push(self.render_tile(num, id, &d, cx));
            // The composer is preparing this tile's workspace: its edge breathes once a second.
            if composing.is_some() && self.tile_ws(id) == composing {
                let lit = chrono::Utc::now().timestamp() % 2 == 0;
                out.push(
                    div()
                        .absolute()
                        .left(px(d.x))
                        .top(px(d.y))
                        .w(px(d.w))
                        .h(px(d.h))
                        .rounded(px(style::RADIUS))
                        .border_1()
                        .border_color(if lit { style::edge_lit() } else { style::cap() })
                        .into_any_element(),
                );
            }
        }
        out.extend(on_top);
        self.send_focus(ghost_rect, (vw, vh));
        // A changed number: Full flashes and rolls on vsync; Lean draws its one dot-off step and
        // then the new value, nothing in between.
        if self.desk.flash_live.replace(false) {
            if self.desk.motion.mode.lean {
                self.desk.motion.wake_in(0.12);
            } else {
                self.desk.busy = true;
            }
        }

        if self.desk.expanded.is_some() {
            out.extend(self.render_expanded(vw, vh, cx));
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

    /// Column numbers 01-06 above the grid in edit mode (the crop marks brighten in os-backdrop).
    fn render_column_numbers(&self, left: f32, col_w: f32) -> Option<AnyElement> {
        let y = self.desk.grid_top - GAP / 2.0 - 18.0 - self.desk.scroll;
        if y <= 40.0 {
            return None;
        }
        let numbers = (0..self.desk.cols).map(|c| {
            div()
                .absolute()
                .left(px(left + c as f32 * (col_w + GAP)))
                .top(px(y))
                .font_family(style::mono())
                .text_size(px(9.0))
                .text_color(style::faint())
                .child(format!("{:02}", c + 1))
        });
        Some(div().absolute().top_0().left_0().size_full().children(numbers).into_any_element())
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
        self.desk.motion.pointer(x, y);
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
                let cols = ((x - rx + GAP) / (self.desk.col_w + GAP)).round().clamp(1.0, self.desk.cols as f32) as u32;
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
        let released = self.desk.motion.release();
        let Some(d) = self.desk.drag.take() else { return released };
        self.desk.drag_over = None;
        if d.moved {
            if !d.resize {
                self.desk.motion.throw(&d.id);
            }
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
