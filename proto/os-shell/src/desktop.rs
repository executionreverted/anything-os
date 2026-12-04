//! Desktop: the vertically scrolling bento grid (its crop marks are drawn by os-backdrop underneath, see
//! backdrop_client.rs), the ghost of a tile being built (its skeleton, live.rs) and the edge light on
//! what the agent works on (presence.rs),
//! the empty-desktop placeholders, edit-mode dragging and scrolling. Tiles are drawn by tile.rs, the
//! focus view by expanded.rs, the dock layer by dock.rs; the status strip is its own view (topbar.rs).
//! Under Hyprland the desktop and the dock live in separate layer-shell surfaces (os-desktop, os-dock);
//! elsewhere (e.g. Windows during development) everything renders in one window.
use crate::expanded::Expanded;
use crate::fx::{Fx, FxEvent};
use crate::i18n::Upper;
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, ScrollEvent, Window};
use std::collections::HashMap;
use std::time::Instant;

pub const COLS: u32 = os_bento::COLS;
pub const ROW_H: f32 = 168.0;
pub const GAP: f32 = 14.0;
pub(crate) const TOP: f32 = 76.0;
pub(crate) const BOTTOM_RESERVE: f32 = 150.0;
/// Ghost module holding the place of a tile the agent is building.
pub(crate) const GHOST: &str = "~building";
/// Crop marks start below the top bar.
const MARKS_TOP: f32 = 60.0;
/// The workspace seam (deskmotion.rs `Seam`): its top and thickness.
const SEAM_TOP: f32 = 62.0;
const SEAM_H: f32 = 3.0;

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
    /// A running Timer was drawn: the ticker redraws once a second while one is.
    pub ticking: std::cell::Cell<bool>,
    /// Element motion clocks (marquee, rotate, typewriter) by element key, and the earliest next frame
    /// the elements drawn in this desktop frame asked for (canvas.rs).
    pub clocks: std::cell::RefCell<HashMap<String, crate::canvas::ElementClock>>,
    pub clock_wake: std::cell::Cell<Option<f32>>,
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
    /// The last desktop menu folding away after it closed.
    pub(crate) menu_trail: Option<crate::menu::MenuTrail>,
    pub menu_extra: Vec<crate::menu::Item>,
    /// Edit mode drag (move or corner resize), pointer position and this frame's target tile rects.
    pub drag: Option<Drag>,
    pub pointer: (f32, f32),
    /// Something on the desktop is moving this frame (keep requesting frames).
    pub busy: bool,
    pub(crate) rects: Vec<(String, f32, f32, f32, f32)>,
    /// Height of the desktop viewport at the last frame (which tile rects are on screen).
    pub(crate) view_h: f32,
    pub(crate) col_w: f32,
    /// The layout pass's last result and caches (layout.rs).
    pub(crate) layout: crate::layout::Layout,
    /// Grid columns and the grid's top edge at the last frame (a workspace's tile region narrows them).
    pub(crate) cols: u32,
    grid_top: f32,
    /// The full desktop's cells at the last frame (where tiles go, and what desk.json describes, also while
    /// they are docked).
    pub(crate) full: crate::layout::Cells,
    /// The tiles are docked in the active workspace's tile column (it has a tiled window), and the column
    /// they were last docked in (the wave that spreads them out again starts there).
    pub(crate) docked: bool,
    column: Option<crate::workspaces::Region>,
    /// The docked column's "+N more" stack is open.
    pub(crate) dock_more: bool,
    drag_over: Option<String>,
    /// The agent is building a tile (a render_ui call is running): a ghost module holds the place the
    /// layout pass will give it.
    pub building: Option<Building>,
    /// A tile adopted from its ghost whose skeleton waits for its first data, and since when (live.rs).
    pub(crate) awaiting: Option<(String, Instant)>,
    /// What the agent's running tool calls work on (presence.rs).
    pub agent: crate::presence::Presence,
    /// Tiles that just arrived (print-in).
    pub born: HashMap<String, Instant>,
    pub(crate) dock_closed_w: f32,
    pub(crate) dock_full_w: f32,
    /// The pointer is over the dock, or over the window shelf above it (the shelf shows while either is).
    pub(crate) dock_hover: bool,
    pub(crate) shelf_hover: bool,
    /// The window shelf rising out of the Island and sinking back (dock.rs).
    pub(crate) shelf: os_ui::motion::Presence,
    /// The fx bus (fx.rs): events that visuals and sounds read, drained by the shared ticker.
    pub fx_queue: Vec<FxEvent>,
}

/// A tile the agent is building (live.rs): what its render_ui call and os-mcp's draft said so far.
pub struct Building {
    pub since: Instant,
    pub size: (u32, u32),
    /// The ACP tool call that builds it.
    pub call: Option<String>,
    pub id: Option<String>,
    pub title: Option<String>,
    /// Its layout, drawn as a skeleton.
    pub spec: Option<serde_json::Value>,
    /// When the draft last read was written.
    pub drafted: Option<std::time::SystemTime>,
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
            ticking: std::cell::Cell::new(false),
            clocks: std::cell::RefCell::new(HashMap::new()),
            clock_wake: std::cell::Cell::new(None),
            armed_ref: false,
            focus_input: None,
            input_shown: false,
            orb: crate::orb::Orb::new(),
            expanded: None,
            menu: None,
            menu_trail: None,
            menu_extra: Vec::new(),
            drag: None,
            pointer: (0.0, 0.0),
            busy: true,
            rects: Vec::new(),
            view_h: 0.0,
            col_w: 100.0,
            layout: crate::layout::Layout::default(),
            cols: COLS,
            grid_top: TOP,
            full: crate::layout::Cells { cols: COLS, col_w: 100.0, row_h: ROW_H },
            docked: false,
            column: None,
            dock_more: false,
            drag_over: None,
            building: None,
            awaiting: None,
            agent: Default::default(),
            born: HashMap::new(),
            dock_closed_w: 0.0,
            dock_full_w: 0.0,
            dock_hover: false,
            shelf_hover: false,
            shelf: os_ui::motion::Presence::new(os_ui::motion::Preset::Pop),
            fx_queue: Vec::new(),
        }
    }

    /// Step (8 per second) of the build scanner and the edge light while the agent builds or edits a
    /// tile: the shared ticker redraws on each new step.
    pub fn agent_step(&self) -> Option<u64> {
        self.building.as_ref().map(|b| (b.since.elapsed().as_secs_f32() * 8.0) as u64).or_else(|| self.agent.step())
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
        // While the input is open, a click anywhere on the desktop closes it (the draft is kept).
        // It sits under the dock, so clicks on the dock itself still reach it.
        out.extend(self.render_input_catcher(cx));
        if part == Part::All {
            out.extend(self.render_dock_layer(vw, vh, t, cx));
        }
        // Over the dock, as os-bar is over os-dock with layer-shell (surfaces.rs "Stacking").
        out.extend(self.embedded_bar(part));
        // The catcher lives on the desktop even for dock menus, so clicking anywhere else closes them.
        out.extend(self.render_menu_catcher(cx));
        if let Some(menu) = self.render_menu(part, vw, vh, cx) {
            out.push(menu);
        }
        out.extend(self.render_menu_trail(part));
        // Without layer-shell the workspace overview and the ambient face are the single window's top layers.
        if part == Part::All {
            out.extend(self.render_overview_inline(vw, vh, cx));
            out.extend(self.render_ambient_inline(vw, vh, cx));
        }
        out
    }

    fn render_grid(&mut self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::layout::Cells;
        use os_bento::{Form, Tile, UNITS};
        // The active intent workspace decides which tiles show. The full desktop's layout is always
        // computed: it is what desk.json describes and what docked tiles spread back to.
        let (shown, region) = self.ws_tiles();
        let full_w = (vw - 96.0).min(1320.0).max(600.0);
        let full = Cells { cols: COLS, col_w: (full_w - GAP * (COLS as f32 - 1.0)) / COLS as f32, row_h: ROW_H };
        let (full_left, full_bottom) = ((vw - full_w) / 2.0, vh - BOTTOM_RESERVE);
        self.desk.full = full;
        let composing = self.ws_composing().map(String::from);

        // The layout pass (layout.rs): rows that fit the screen decide when tiles shrink.
        let rows_fit = ((full_bottom - TOP + GAP) / (ROW_H + GAP)).floor().max(1.0) as u32;
        let mut tiles = self.bento_tiles(&shown, full, false);
        // The tile being built: a ghost module where the layout will put it.
        let ghost = self.desk.building.as_ref().map(|b| b.size).map(|size| {
            let ghost = Tile::new(GHOST, size);
            let at = self.desk.layout.place_new(&tiles, &ghost, COLS, rows_fit);
            tiles.insert(at, ghost.clone());
            (at, ghost)
        });
        // Nothing on this desktop (or this workspace's region): one quiet invitation at its center.
        let empty = tiles.is_empty();
        let full_placed = self.desk.layout.arrange(&tiles, COLS, rows_fit);
        self.publish_layout(&tiles, &full_placed, COLS, rows_fit);

        // While the workspace has a tiled window its tiles dock in its tile column, on one screen of it
        // (os_bento::dock: smaller forms, then cards, then a "+N more" stack). Rows there are split into
        // units (a card is one); the full desktop has one unit per row.
        let (left, grid_w, cols, top, bottom, unit_h, placed, stack) = match region {
            Some(r) => {
                let cols = crate::workspaces::region_cols(r.w);
                let col_w = (r.w - GAP * (cols as f32 - 1.0)) / cols as f32;
                let (top, bottom) = (r.y.max(TOP), r.y + r.h);
                let rows = ((bottom - top + GAP) / (ROW_H + GAP)).floor().max(1.0) as u32;
                let units = rows * UNITS;
                // The units fill the column to its bottom edge: the tiles line up with the windows beside it.
                let unit_h = (bottom - top - GAP * (units as f32 - 1.0)) / units as f32;
                let cells = Cells { cols, col_w, row_h: UNITS as f32 * unit_h + (UNITS - 1) as f32 * GAP };
                let mut docked = self.bento_tiles(&shown, cells, true);
                if let Some((at, ghost)) = ghost {
                    docked.insert(at, ghost);
                }
                let d = self.desk.layout.dock(&docked, cells, rows, self.desk.dock_more, |t, size| t.id == GHOST || self.shows_whole(&t.id, size, cells));
                (r.x, r.w, cols, top, bottom, unit_h, d.placed, d.stack.map(|s| (s, d.stacked)))
            }
            None => (full_left, full_w, COLS, TOP, full_bottom, ROW_H, full_placed.into_iter().map(|p| (p, Form::Full)).collect(), None),
        };
        let col_w = (grid_w - GAP * (cols as f32 - 1.0)) / cols as f32;
        self.desk.cols = cols;
        self.desk.grid_top = top;
        self.desk.col_w = col_w;
        if stack.is_none() {
            self.desk.dock_more = false;
        }
        if region.is_some() != self.desk.docked {
            // The tiles dock (from the window's side of the desktop) or spread out (from the column).
            let column = region.or(self.desk.column);
            let origin = match (region, column) {
                (Some(r), _) if r.x + r.w / 2.0 < vw / 2.0 => (full_left + full_w, TOP),
                (Some(_), _) => (full_left, TOP),
                (None, Some(c)) => (c.x + c.w / 2.0, c.y),
                (None, None) => (full_left, TOP),
            };
            self.desk.motion.dock_change(origin);
            self.desk.moving = true;
            self.desk.docked = region.is_some();
        }
        if region.is_some() {
            self.desk.column = region;
        }
        let per_row = if region.is_some() { UNITS } else { 1 };
        self.desk.layout.drawn = placed.iter().map(|(p, f)| (p.id.clone(), ((p.w, (p.h / per_row).max(1)), *f))).collect();
        let mut all: Vec<os_bento::Placed> = placed.iter().map(|(p, _)| p.clone()).collect();
        all.extend(stack.as_ref().map(|s| s.0.clone()));
        let rows = os_bento::used_rows(&all);
        let content_h = top + rows as f32 * (unit_h + GAP) - GAP;
        let max_scroll = (content_h - bottom).max(0.0);
        self.desk.target_scroll = self.desk.target_scroll.clamp(0.0, max_scroll);
        if self.desk.motion.scroll.target() != self.desk.target_scroll {
            // Each wheel notch retargets the SCROLL spring; its velocity carries over.
            self.desk.motion.scroll.to(self.desk.target_scroll);
            self.desk.moving = true;
        }
        self.desk.scroll = self.desk.motion.scroll.get();

        let mut out: Vec<AnyElement> = Vec::new();
        self.desk.rects.clear();
        self.desk.view_h = vh;
        let dragging = self.desk.drag.as_ref().filter(|d| d.moved && !d.resize).map(|d| (d.id.clone(), d.grab));
        let mut on_top: Vec<AnyElement> = Vec::new();
        // Edit mode outlines the tile column, so it is clear where this workspace's tiles live.
        let edit = self.desk.motion.edit.get();
        if region.is_some() && edit > 0.01 {
            let pad = GAP / 2.0;
            out.push(
                div()
                    .absolute()
                    .left(px(left - pad))
                    .top(px(top - pad))
                    .w(px(grid_w + 2.0 * pad))
                    .h(px(bottom - top + 2.0 * pad))
                    .rounded(px(style::RADIUS + pad))
                    .border_1()
                    .border_color(style::faint())
                    .opacity(edit * 0.45)
                    .into_any_element(),
            );
        }

        // y in whole px: rows are a whole number of px apart, so each mark lands where rounding it alone
        // would put it, and the scroll's sub-px settling never costs the backdrop a frame.
        self.backdrop.grid(crate::backdrop_client::Grid {
            x: left - GAP / 2.0,
            y: (top - GAP / 2.0 - self.desk.scroll).round(),
            dx: col_w + GAP,
            dy: unit_h + GAP,
            cols,
            top: MARKS_TOP,
            edit: self.desk.edit,
        });
        let mut ghost_rect = None;

        // Tiles that are no longer placed shrink and fade where they were, under the grid.
        let slot = |col: u32, row: u32, w: u32, h: u32| {
            let (col, row, w, h) = (col as f32, row as f32, w as f32, h as f32);
            (left + col * (col_w + GAP), top + row * (unit_h + GAP), w * col_w + (w - 1.0) * GAP, h * unit_h + (h - 1.0) * GAP)
        };
        let targets: Vec<(&str, (f32, f32, f32, f32))> = all.iter().map(|p| (p.id.as_str(), slot(p.col, p.row, p.w, p.h))).collect();
        self.motion_prune(&targets, vw);
        // The seam: the active workspace's plate hue as a rule under the bar, sliding with its scene (at
        // rest it follows the definition, a hue changed in Settings included).
        let hue = self.ws.hue_of(self.ws.active.id);
        if self.desk.motion.seam.progress.at_rest() {
            self.desk.motion.seam.to = hue;
        }
        for (hue, shift) in self.desk.motion.seam.parts() {
            out.push(div().absolute().left(px(full_left + shift * vw)).top(px(SEAM_TOP)).w(px(full_w)).h(px(SEAM_H)).rounded(px(SEAM_H / 2.0)).bg(hue.fill()).into_any_element());
        }
        for (d, title, paper, live) in self.motion_leaving() {
            out.push(match live {
                Some(id) => self.render_tile(&id, &d, cx),
                None => Self::render_leaving(&d, title, &paper),
            });
        }
        let origin = (left, top);
        let ghost_title = self.desk.building.as_ref().and_then(|b| b.title.clone());
        if let (Some(t), Some(m)) = (ghost_title, self.desk.motion.tiles.get_mut(GHOST)) {
            // A ghost that is not built leaves with its title (deskmotion.rs).
            m.title = gpui::SharedString::from(t);
        }
        let glowing: Vec<String> = self.desk.agent.tiles().map(String::from).collect();
        let glow_phase = self.desk.agent.since().map(|s| self.edge_phase(s));
        let held_lift = dragging.as_ref().and_then(|(d, _)| self.desk.motion.tiles.get(d)).map_or(0.0, |m| m.lift.get());
        for (p, form) in placed.iter() {
            let id = &p.id;
            let (tx, ty, tw, th) = slot(p.col, p.row, p.w, p.h);
            let held = dragging.as_ref().filter(|(d, _)| d == id).map(|(_, g)| *g);
            let mut d = self.motion_place(id, (tx, ty, tw, th), held, origin, *form == Form::Card);
            if id == GHOST {
                ghost_rect = Some((tx, ty - self.desk.scroll, tw, th));
                out.push(self.render_ghost(&d, cx));
                if let Some(b) = self.desk.building.as_ref() {
                    out.extend(crate::presence::edge_light((d.x, d.y, d.w, d.h), self.edge_phase(b.since), style::text()));
                }
                continue;
            }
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
                        .bg(style::ink_alpha(0.03))
                        .into_any_element(),
                );
                on_top.push(self.render_tile(id, &d, cx));
                continue;
            }
            self.motion_ambient(id, &mut d, held_lift);
            if d.opacity <= 0.001 || d.y > vh || d.y + d.h < 0.0 {
                continue;
            }
            out.push(self.render_tile(id, &d, cx));
            if let Some(phase) = glow_phase.filter(|_| glowing.contains(id)) {
                out.extend(crate::presence::edge_light((d.x, d.y, d.w, d.h), phase, style::text()));
            }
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
        if let Some((p, stacked)) = stack {
            let d = self.motion_place(os_bento::STACK, slot(p.col, p.row, p.w, p.h), None, origin, false);
            out.push(self.render_stack(&d, &stacked, cx));
        }
        out.extend(on_top);
        // Full moves the edge light on vsync; Lean steps it on the shared ticker (agent_step).
        if !self.desk.motion.mode.lean && (ghost_rect.is_some() || glowing.iter().any(|id| self.desk.rects.iter().any(|r| &r.0 == id))) {
            self.desk.busy = true;
        }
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
        // Element motion drawn this frame (a marquee pass, a rotation's switch) asked for its next frame.
        if let Some(secs) = self.desk.clock_wake.take() {
            self.desk.motion.wake_in(secs);
        }

        if empty {
            out.push(self.render_empty(left, grid_w, (top + bottom) / 2.0, cx));
        }
        out
    }

    /// The ghost of a tile the agent is building: the tile's frame and title, its layout as a skeleton
    /// once the call or os-mcp's draft gives it (live.rs), and BUILDING with an 8-dot scanner whose lit
    /// dot steps at 8 fps (on the shared ticker, not frames). Same geometry as tile.rs, so the tile
    /// that replaces it lands on it exactly.
    fn render_ghost(&self, d: &crate::deskmotion::TileDraw, cx: &mut Context<Self>) -> AnyElement {
        let pal = crate::canvas::Palette::for_tile(false);
        let grow = d.grow.max(-19.0);
        let b = self.desk.building.as_ref();
        let step = self.desk.agent_step().unwrap_or(0) as usize % 14;
        let lit = if step < 8 { step } else { 14 - step };
        let title = b.and_then(|b| b.title.as_deref()).map(|t| t.upper());
        let body = b.and_then(|b| b.spec.as_ref()).map(|spec| {
            self.desk.body.set((d.w - 42.0, d.h - 42.0 - 14.0 - 14.0 - 2.0 * 12.0));
            let spec = crate::datasrc::bind(spec, None, None);
            let path = b.and_then(|b| b.id.as_deref()).unwrap_or(GHOST);
            self.render_staged(&spec, path, true, &pal, os_genui::Stage::Skeleton, cx)
        });
        let label = |text: String, color: gpui::Rgba| {
            div().min_w_0().truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text)
        };
        div()
            .absolute()
            .left(px(d.x - grow))
            .top(px(d.y - grow))
            .w(px(d.w + 2.0 * grow))
            .h(px(d.h + 2.0 * grow))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(20.0 + grow))
            .rounded(px(style::RADIUS))
            .bg(pal.bg)
            .border_1()
            .border_color(style::edge_lit())
            .overflow_hidden()
            .when(d.opacity < 1.0, |e| e.opacity(d.opacity.max(0.0)))
            .child(div().flex_none().h(px(14.0)).flex().items_center().children(title.map(|t| label(t, pal.muted))))
            .child(div().flex_1().min_h_0().overflow_hidden().children(body))
            .child(
                div()
                    .flex_none()
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(os_ui::icons::icon(os_ui::icons::Icon::Sparkles, 12.0, style::muted()))
                    .child(label(i18n::t("new_building").to_string(), pal.faint))
                    .child(div().flex().gap(px(4.0)).children((0..8).map(|i| div().size(px(4.0)).rounded_full().bg(if i == lit { style::text() } else { style::dot_off() })))),
            )
            .into_any_element()
    }

    /// The docked column's "+N more" stack: what waits in it (their titles), as a card; a click opens it
    /// (its tiles follow as cards and the column scrolls) and closes it again.
    fn render_stack(&self, d: &crate::deskmotion::TileDraw, stacked: &[String], cx: &mut Context<Self>) -> AnyElement {
        let pal = crate::canvas::Palette::for_tile(false);
        let open = self.desk.dock_more;
        let head = if open { i18n::t("dock_less").to_string() } else { i18n::tf("dock_more", stacked.len()) };
        let titles: Vec<String> = stacked.iter().filter_map(|id| self.canvas.views.get(id)).map(|v| v.title.upper()).collect();
        let grow = d.grow.max(-19.0);
        div()
            .id("dock-stack")
            .absolute()
            .left(px(d.x - grow))
            .top(px(d.y - grow))
            .w(px(d.w + 2.0 * grow))
            .h(px(d.h + 2.0 * grow))
            .px(px(18.0 + grow))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(6.0))
            .rounded(px(style::RADIUS))
            .bg(pal.bg)
            .border_1()
            .border_color(pal.edge)
            .overflow_hidden()
            .cursor_pointer()
            .hover(move |s| s.border_color(pal.edge_lit))
            .when(d.opacity < 1.0, |e| e.opacity(d.opacity.max(0.0)))
            .child(div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.fg).child(head))
            .when(!open, |e| {
                e.child(div().truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.faint).child(titles.join(" · ")))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.desk.dock_more = !this.desk.dock_more;
                    if !this.desk.dock_more {
                        this.desk.target_scroll = 0.0;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// The empty desktop: a sparkles key and one line centered in the tile area; clicking opens the input
    /// with a "make a tile" prefill.
    fn render_empty(&self, left: f32, width: f32, center_y: f32, cx: &mut Context<Self>) -> AnyElement {
        use os_ui::icons::{icon, Icon};
        div()
            .absolute()
            .left(px(left))
            .w(px(width))
            .top(px(center_y - 40.0))
            .h(px(80.0))
            .flex()
            .justify_center()
            .items_center()
            .child(
                div()
                    .id("desk-empty")
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.0))
                    .px(px(20.0))
                    .py(px(12.0))
                    .rounded(px(style::RADIUS))
                    .cursor_pointer()
                    .text_color(style::faint())
                    .hover(|s| s.text_color(style::muted()))
                    .child(icon(Icon::Sparkles, 20.0, gpui::Hsla::from(style::faint())))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).child(i18n::t("empty_line")))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.open_input();
                            this.with_input(cx, |input, window, cx| input.set_text(i18n::t("m_new_tile_prefill"), window, cx));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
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
            // A held tile follows the order while it moves; it is pinned again where it is dropped (not
            // while docked: there it only moves in the order and keeps its cell on the full desktop).
            if !d.resize && !self.desk.docked {
                let id = d.id.clone();
                self.canvas.pins.remove(&id);
            }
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
                // Moves by hand are sticky: the layout pass keeps the tile on this cell. Docked, a move
                // only changes the order: the column's cells are not the desktop's.
                if let Some(cell) = self.desk.layout.cell(&d.id).filter(|_| !self.desk.docked) {
                    self.canvas.pins.insert(d.id.clone(), cell);
                }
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
                        // Both tiles stay where the swap put them (docked, the swap is only of their order).
                        let cells = (self.desk.layout.cell(&sel), self.desk.layout.cell(&d.id));
                        if let (false, (Some(ca), Some(cb))) = (self.desk.docked, cells) {
                            self.canvas.pins.insert(sel, cb);
                            self.canvas.pins.insert(d.id, ca);
                        }
                        self.canvas.save_layout();
                    }
                }
                Some(_) => {}
                None => self.desk.selected = Some(d.id),
            }
        }
        true
    }

    /// Enters or leaves edit mode (clearing the tap selection). Its chrome fades and slides in (SNAP;
    /// on Lean in 3 keys) and out the same way.
    pub(crate) fn toggle_edit(&mut self) {
        self.desk.edit = !self.desk.edit;
        self.desk.motion.edit.to(if self.desk.edit { 1.0 } else { 0.0 });
        self.desk.motion.begin(os_ui::motion::Preset::Snap, 3, 0.2);
        self.desk.selected = None;
    }

    pub(crate) fn on_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(40.0));
        self.desk.target_scroll -= pixels(d.y);
        cx.notify();
    }
}
