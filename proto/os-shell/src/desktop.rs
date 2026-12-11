//! Desktop: the vertically scrolling bento grid (its crop marks are drawn by os-backdrop underneath, see
//! backdrop_client.rs; its registration marks, the column ticks under the bar and the row letters in the
//! margin, are drawn here: `grid_marks`), the ghost of a tile being built (its skeleton, live.rs) and the edge light on
//! what the agent works on (presence.rs),
//! the empty-desktop placeholders, edit-mode dragging and scrolling. A desktop holds any number of
//! tiles: all are laid out, but only those in the band (the viewport and a screen each way,
//! deskmotion.rs `band`) have springs and fetch their data, and only those on screen are built as
//! elements; tiles crossing the viewport's edges ease in and out (`scroll_morph`). Tiles are drawn by tile.rs, the
//! focus view by expanded.rs, the dock layer by dock.rs; the status strip is its own view (topbar.rs).
//! Under Hyprland the desktop and the dock live in separate layer-shell surfaces (os-desktop, os-dock);
//! elsewhere (e.g. Windows during development) everything renders in one window.
use crate::expanded::Expanded;
use crate::fx::{Fx, FxEvent};
use crate::i18n::Sentence;
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, ScrollEvent, Window};
use std::collections::HashMap;
use std::time::Instant;

pub const COLS: u32 = os_bento::COLS;
pub const ROW_H: f32 = 168.0;
pub const GAP: f32 = 14.0;
pub(crate) const TOP: f32 = 76.0;
pub(crate) const BOTTOM_RESERVE: f32 = 150.0;

/// What the desktop grid keeps clear above the screen's bottom edge: `BOTTOM_RESERVE` at the dock's
/// default size, more or less as the dock's band grows or shrinks (dockscale.rs).
pub(crate) fn bottom_reserve() -> f32 {
    BOTTOM_RESERVE + crate::dockscale::band_extra(crate::dockscale::shown())
}
/// Ghost module holding the place of a tile the agent is building.
pub(crate) const GHOST: &str = "~building";
/// The place a widget dragged out of the catalog would take (its preview follows the pointer).
pub(crate) const PLACING: &str = "~placing";
/// How long a widget dropped from the catalog waits for its tile to show before the drop is forgotten
/// (the tile then goes to the first free hole like any new one).
pub(crate) const LANDING_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
/// Crop marks start below the top bar.
pub(crate) const MARKS_TOP: f32 = 60.0;
/// The workspace seam (deskmotion.rs `Seam`): its top and thickness.
const SEAM_TOP: f32 = 62.0;
const SEAM_H: f32 = 3.0;
/// The column ticks: their top (under the seam) and length.
const TICK_TOP: f32 = SEAM_TOP + SEAM_H + 3.0;
const TICK_H: f32 = 5.0;
/// The row letters: their distance left of the grid, and how far below a row's top they sit (centred
/// on the tile header strip).
const LETTER_X: f32 = 22.0;
const LETTER_DY: f32 = (crate::tile::HEADER_H - 10.0) / 2.0;

/// The x of every column edge (the left and right side of each column), left to right: where the ticks go.
pub(crate) fn grid_ticks(left: f32, col_w: f32, gap: f32, cols: u32) -> Vec<f32> {
    (0..cols).flat_map(|c| {
        let x = left + c as f32 * (col_w + gap);
        [x, x + col_w]
    }).collect()
}

/// A row's letter in the margin: A to Z, then AA, AB and on.
pub(crate) fn row_label(row: u32) -> String {
    let mut n = row as usize + 1;
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push((b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    out.iter().rev().collect()
}

/// Each tile's index on its workspace (0 for the first): reading order, row by row and left to right.
/// The ghost and a held catalog widget (ids starting with `~`) take none.
pub(crate) fn tile_order(placed: &[os_bento::Placed]) -> HashMap<String, usize> {
    let mut cells: Vec<(u32, u32, &str)> = placed.iter().filter(|p| !p.id.starts_with('~')).map(|p| (p.row, p.col, p.id.as_str())).collect();
    cells.sort_unstable();
    cells.into_iter().enumerate().map(|(i, (_, _, id))| (id.to_string(), i)).collect()
}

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
    /// The layout pass's last result and caches (layout.rs).
    pub(crate) layout: crate::layout::Layout,
    /// The desktop's cells at the last frame (where tiles go, and what desk.json describes).
    pub(crate) full: crate::layout::Cells,
    /// The grid's left edge and top (content coordinates) at the last frame.
    grid: (f32, f32),
    /// The cell a held tile would land on (its top-left corner), while it is dragged.
    drop_cell: Option<(u32, u32)>,
    /// The workspace cartridge a held tile is over (its number), where letting go moves it (tilews.rs);
    /// the bar lights it.
    pub(crate) ws_drop: Option<i64>,
    /// The cartridges' seats as the bar last laid them out, shared with the bar (tilews.rs).
    pub(crate) bar_tabs: crate::tilews::TabRects,
    /// The size a tile resized from its grip would snap to, while the grip is dragged.
    resize_to: Option<os_bento::Size>,
    /// The tile pressed last: Super+Alt+arrows move it (or the tile selected in edit mode).
    pub(crate) last_tile: Option<String>,
    /// Each tile's index on the workspace at the last frame (`tile_order`).
    pub(crate) index: HashMap<String, usize>,
    /// The agent is building a tile (a render_ui call is running): a ghost module holds the place the
    /// layout pass will give it.
    pub building: Option<Building>,
    /// A tile adopted from its ghost whose skeleton waits for its first data, and since when (live.rs).
    pub(crate) awaiting: Option<(String, Instant)>,
    /// What the agent's running tool calls work on (presence.rs).
    pub agent: crate::presence::Presence,
    /// Tiles that just arrived (print-in).
    pub born: HashMap<String, Instant>,
    /// Live tiles whose data just changed: the change bloom (bloom.rs).
    pub(crate) blooms: crate::bloom::Blooms,
    /// The attention cues playing, and what they follow (cue.rs).
    pub(crate) cues: crate::cue::Cues,
    pub(crate) dock_closed_w: f32,
    /// The open dock's width: the column's (dock.rs `column`), which the conversation panel, the Plan
    /// Strip and the picker share.
    pub(crate) dock_full_w: f32,
    /// The open input's own width (the column without a strip): where the dock counts as fully open.
    pub(crate) dock_input_w: f32,
    /// The pointer is over the dock, or over the window shelf above it (the shelf shows while either is).
    pub(crate) dock_hover: bool,
    /// The pointer as the dock last heard of it, with the grace a leave gets (dock.rs `HoverGrace`).
    pub(crate) dock_pointer: crate::dock::HoverGrace,
    /// The dock surface's input region as last sent (it is sent again only when it changes).
    pub(crate) dock_region: Option<Vec<[i32; 4]>>,
    /// The dock's resize handles: Alt held, the pointer on a handle, a drag (dockscale.rs).
    pub(crate) dock_resize: crate::dockscale::Resize,
    /// The dock scale the dock surface's exclusive zone and height were last set for (dockscale.rs).
    pub(crate) dock_applied: Option<u8>,
    pub(crate) shelf_hover: bool,
    /// The window shelf rising out of the Island and sinking back (dock.rs).
    pub(crate) shelf: os_ui::motion::Presence,
    /// The tile edit sheet coming and going (os_ui::reveal), and where it was last drawn (x, height,
    /// on the right edge): a closed sheet's glass tucks away there.
    pub(crate) sheet: os_ui::reveal::Reveal,
    pub(crate) sheet_at: (f32, f32, bool),
    /// The fx bus (fx.rs): events that visuals and sounds read, drained by the shared ticker.
    pub fx_queue: Vec<FxEvent>,
    /// A widget dragged out of the catalog onto the desktop, and one dropped there whose tile is on its way.
    pub(crate) placing: Option<Placing>,
    pub(crate) landing: Option<Landing>,
    /// The Gravity rail was drawn at the last frame instead of the grid (rail.rs): its tiles are on
    /// screen beside the windows even though they cover the rest of the desktop.
    pub(crate) rail: bool,
}

/// A widget dragged out of the catalog (catalog.rs): its preview follows the pointer over the desktop and
/// the tiles make room on the cell it would land on.
pub(crate) struct Placing {
    pub entry: crate::catalog::Entry,
    /// The size picked ("2x1") and in cells.
    pub size: String,
    pub cells: os_bento::Size,
    /// Pointer offset inside the preview when it was picked up.
    pub grab: (f32, f32),
    /// The cell it would land on (None: over the dock, where letting go adds nothing).
    pub cell: Option<(u32, u32)>,
}

/// A widget dropped on the desktop: tile_kit is adding it. Its preview holds its cell until the tile shows;
/// the layout pass then stores the tile there (layout.rs `land_new_tile`). The new tile is the first one
/// shown on `ws` that was not `known` when it was dropped.
pub(crate) struct Landing {
    pub entry: crate::catalog::Entry,
    pub size: String,
    pub cells: os_bento::Size,
    pub cell: (u32, u32),
    pub ws: String,
    pub known: std::collections::HashSet<String>,
    pub since: Instant,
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
    /// Pressed outside edit mode: a tap opens the tile, a move past `CASUAL_SLOP` drags it.
    pub(crate) casual: bool,
}

/// How far a press travels (|dx| + |dy|, px) before it drags the tile: in edit mode, where every press is
/// for arranging, and outside it, where a tap opens the tile and a hand's tremble must stay a tap.
pub(crate) const EDIT_SLOP: f32 = 5.0;
pub(crate) const CASUAL_SLOP: f32 = 10.0;

/// The press that started at `start` drags its tile once the pointer is at `at`.
pub(crate) fn press_drags(start: (f32, f32), at: (f32, f32), casual: bool) -> bool {
    let slop = if casual { CASUAL_SLOP } else { EDIT_SLOP };
    (at.0 - start.0).abs() + (at.1 - start.1).abs() > slop
}

/// What letting go of a press on a tile does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Release {
    /// Over another workspace's cartridge: the tile moves there (tilews.rs).
    ToWorkspace,
    /// Dragged on the grid: it lands on its cell (a tile history event).
    Land,
    /// The corner grip let go without a move.
    Nothing,
    /// A tap in edit mode: select, or swap with the selected tile.
    Select,
    /// A tap outside edit mode: the tile opens.
    Open,
}

/// The release of a press (`moved`: it went past its slop; `over_ws`: over a target cartridge).
pub(crate) fn release_of(moved: bool, resize: bool, casual: bool, over_ws: bool) -> Release {
    match (moved, resize) {
        (true, false) if over_ws => Release::ToWorkspace,
        (true, _) => Release::Land,
        (false, true) => Release::Nothing,
        (false, false) if casual => Release::Open,
        (false, false) => Release::Select,
    }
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
            layout: crate::layout::Layout::default(),
            full: crate::layout::Cells { cols: COLS, col_w: 100.0, row_h: ROW_H },
            grid: (0.0, TOP),
            drop_cell: None,
            ws_drop: None,
            bar_tabs: Default::default(),
            resize_to: None,
            last_tile: None,
            index: HashMap::new(),
            building: None,
            awaiting: None,
            agent: Default::default(),
            born: HashMap::new(),
            blooms: Default::default(),
            cues: Default::default(),
            dock_closed_w: 0.0,
            dock_full_w: 0.0,
            dock_input_w: 0.0,
            dock_hover: false,
            dock_pointer: Default::default(),
            dock_region: None,
            dock_resize: Default::default(),
            dock_applied: None,
            shelf_hover: false,
            shelf: os_ui::motion::Presence::new(os_ui::motion::Preset::Pop),
            sheet: os_ui::reveal::Reveal::new(),
            sheet_at: (0.0, 0.0, true),
            fx_queue: Vec::new(),
            placing: None,
            landing: None,
            rail: false,
        }
    }

    /// Step (8 per second) of the build scanner and the edge light while the agent builds or edits a
    /// tile: the shared ticker redraws on each new step.
    pub fn agent_step(&self) -> Option<u64> {
        // Turbo: the scanner and the edge light stand still, so nothing to step (no 8 Hz redraws).
        if os_ui::look::look().turbo {
            return None;
        }
        self.building.as_ref().map(|b| (b.since.elapsed().as_secs_f32() * 8.0) as u64).or_else(|| self.agent.step())
    }

    /// Tiles on screen at the last frame: their rect meets the viewport, or they are open in the
    /// focus view. Nothing is on screen while windows cover the desktop.
    pub fn on_screen(&self, covered: bool) -> std::collections::HashSet<String> {
        self.within(covered, 0.0)
    }

    /// Tiles in the band at the last frame (the viewport and a screen above and below it, see
    /// deskmotion.rs `band`): their data sources run at their own pace, the others' wait.
    pub fn near(&self, covered: bool) -> std::collections::HashSet<String> {
        self.within(covered, self.view_h * crate::deskmotion::BAND_SCREENS)
    }

    /// Tiles whose rect meets the viewport grown by `margin` px above and below (screen coordinates),
    /// and the one open in the focus view.
    fn within(&self, covered: bool, margin: f32) -> std::collections::HashSet<String> {
        if covered && !self.rail {
            return Default::default();
        }
        let mut ids: std::collections::HashSet<String> =
            self.rects.iter().filter(|(_, _, y, _, h)| y + h > -margin && *y < self.view_h + margin).map(|r| r.0.clone()).collect();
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

        self.desk.busy = self.desk.drag.is_some() || self.desk.placing.is_some();
        self.desk.motion.surface = Some(window.window_handle());
        self.motion_begin_frame();
        let mut out = self.render_grid(vw, vh, cx);
        self.motion_end_frame(cx);
        // While the input is open, a click anywhere on the desktop closes it (the draft is kept).
        // It sits under the dock, so clicks on the dock itself still reach it.
        out.extend(self.render_input_catcher(cx));
        // The Tape's REWIND stamp while the desktop shows the past (tape_ui.rs).
        out.extend(self.render_tape_stamp(vw));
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
            out.extend(self.render_grab_inline(cx));
        }
        out
    }

    fn render_grid(&mut self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::layout::Cells;
        // Gravity: while a window has focus the desktop is the rail beside it (rail.rs).
        self.desk.rail = self.gravity_active();
        if self.desk.rail {
            return self.render_rail(vw, vh, cx);
        }
        self.desk.motion.rail = false;
        // The active intent workspace decides which tiles show; they always lay out on the full desktop
        // grid, a layer under the windows.
        let shown = self.ws_shown(&self.canvas.order);
        let grid_w = (vw - 96.0).min(1320.0).max(600.0);
        let col_w = (grid_w - GAP * (COLS as f32 - 1.0)) / COLS as f32;
        let (left, top, bottom) = ((vw - grid_w) / 2.0, TOP, vh - bottom_reserve());
        let full = Cells { cols: COLS, col_w, row_h: ROW_H };
        self.desk.full = full;
        let composing = self.ws_composing().map(String::from);

        self.desk.grid = (left, top);
        // The layout pass (layout.rs): every tile on its cell of this workspace.
        let rows_fit = ((bottom - top + GAP) / (ROW_H + GAP)).floor().max(1.0) as u32;
        let mut placed = self.lay_out(&shown, rows_fit);
        self.publish_layout(&placed, COLS, rows_fit);
        // The tile being built: a ghost module in the first free hole, where the tile will land.
        if let Some(size) = self.desk.building.as_ref().map(|b| b.size) {
            placed.push(os_bento::Placed::new(GHOST, os_bento::first_free(&placed, size, COLS), size));
        }
        // A held tile: the others make room where it would land, or for the size it would snap to (nothing
        // is stored before the release).
        if let Some(d) = self.desk.drag.as_ref() {
            if let Some(cell) = self.desk.drop_cell {
                placed = os_bento::drop(&placed, &d.id, cell, COLS);
            } else if let Some(size) = self.desk.resize_to {
                placed = os_bento::resize(&placed, &d.id, size, COLS);
            }
        }
        // A widget held over the desktop, or dropped and on its way: the tiles make room on its cell.
        let ws_key = self.ws_key();
        let placing = match (self.desk.placing.as_ref(), self.desk.landing.as_ref()) {
            (Some(p), _) => p.cell.map(|c| (c, p.cells)),
            (None, Some(l)) if l.ws == ws_key => Some((l.cell, l.cells)),
            _ => None,
        };
        if let Some((cell, size)) = placing {
            placed = crate::layout::put_new(&placed, PLACING, cell, size);
        }
        // Nothing on this desktop: one quiet invitation at its center. An app workspace (wstype.rs) shows
        // no tiles at all: only the backdrop, without the invitation or the grid's marks.
        let empty = placed.is_empty();
        let bare = !self.ws_shows_tiles();
        self.desk.layout.drawn = placed.iter().map(|p| (p.id.clone(), p.size())).collect();
        self.desk.index = tile_order(&placed);
        let rows = os_bento::used_rows(&placed);
        let content_h = top + rows as f32 * (ROW_H + GAP) - GAP;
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
        // The held tile follows the pointer: moved by its grab point, or resized from its grip (its frame
        // follows continuously, between one cell and the grid's edges, while its content takes the snapped size).
        let dragging = self.desk.drag.as_ref().filter(|d| d.moved).map(|d| (d.id.clone(), d.resize, d.grab));
        let pointer = self.desk.pointer;
        let held_rect = |(tx, ty, _, _): (f32, f32, f32, f32), (tw, th): (f32, f32), resize: bool, grab: (f32, f32), scroll: f32| {
            if resize {
                let (y, max_h) = (ty - scroll, os_bento::MAX_H as f32 * (ROW_H + GAP) - GAP);
                (tx, y, (pointer.0 - tx).clamp(col_w, left + grid_w - tx), (pointer.1 - y).clamp(ROW_H, max_h))
            } else {
                (pointer.0 - grab.0, pointer.1 - grab.1, tw, th)
            }
        };
        let mut on_top: Vec<AnyElement> = Vec::new();

        // y in whole px: rows are a whole number of px apart, so each mark lands where rounding it alone
        // would put it, and the scroll's sub-px settling never costs the backdrop a frame.
        self.backdrop.grid(crate::backdrop_client::Grid {
            x: left - GAP / 2.0,
            y: (top - GAP / 2.0 - self.desk.scroll).round(),
            dx: col_w + GAP,
            dy: ROW_H + GAP,
            cols: COLS,
            top: MARKS_TOP,
            // Its cells show in edit mode, and while a tile is dragged outside it, where it could land.
            edit: self.desk.edit || dragging.as_ref().is_some_and(|(_, resize, _)| !resize),
        });
        let mut ghost_rect = None;

        // Tiles that are no longer placed shrink and fade where they were, under the grid.
        let slot = |col: u32, row: u32, w: u32, h: u32| {
            let (col, row, w, h) = (col as f32, row as f32, w as f32, h as f32);
            (left + col * (col_w + GAP), top + row * (ROW_H + GAP), w * col_w + (w - 1.0) * GAP, h * ROW_H + (h - 1.0) * GAP)
        };
        let targets: Vec<(&str, (f32, f32, f32, f32))> =
            placed.iter().filter(|p| p.id != PLACING).map(|p| (p.id.as_str(), slot(p.col, p.row, p.w, p.h))).collect();
        self.motion_prune(&targets);
        // The seam: the active workspace's plate hue as a rule under the bar, crossfading with its scene (at
        // rest it follows the definition, a hue changed in Settings included).
        let hue = self.ws.hue_of(self.ws.active.id);
        if !self.desk.motion.switching() {
            self.desk.motion.seam.to = hue;
        }
        for (hue, drift, alpha) in self.desk.motion.seam_parts() {
            out.push(
                div()
                    .absolute()
                    .left(px(left + drift))
                    .top(px(SEAM_TOP))
                    .w(px(grid_w))
                    .h(px(SEAM_H))
                    .rounded(px(SEAM_H / 2.0))
                    .bg(hue.fill())
                    .when(alpha < 1.0, |e| e.opacity(alpha))
                    .into_any_element(),
            );
        }
        if !bare {
            out.extend(self.grid_marks(left, col_w, top, rows.max(rows_fit), vh));
        }
        for (d, title, hue, live) in self.motion_leaving() {
            out.push(match live {
                Some(id) => self.render_tile(&id, &d, cx),
                None => Self::render_leaving(&d, title, hue),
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
        // Virtualised: tiles outside the band are laid out (their rects stay known) but get no springs,
        // no element and no data until they come near.
        let band = crate::deskmotion::band(self.desk.scroll, vh);
        let open = self.desk.expanded.as_ref().map(|e| e.id.clone());
        let mode = self.desk.motion.mode;
        let held_lift = dragging.as_ref().and_then(|(d, _, _)| self.desk.motion.tiles.get(d)).map_or(0.0, |m| m.lift.get());
        for p in placed.iter() {
            let id = &p.id;
            let (tx, ty, tw, th) = slot(p.col, p.row, p.w, p.h);
            let held = dragging.as_ref().filter(|(d, _, _)| d == id).map(|(_, resize, grab)| held_rect((tx, ty, tw, th), (tw, th), *resize, *grab, self.desk.scroll));
            if id == PLACING {
                // The cell it lands on, and (once dropped) its preview there until the tile shows.
                let (x, y) = (tx, ty - self.desk.scroll);
                out.push(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(tw))
                        .h(px(th))
                        .rounded(px(style::RADIUS))
                        .border_1()
                        .border_color(style::faint())
                        .bg(style::ink_alpha(0.03))
                        .into_any_element(),
                );
                if let Some(l) = self.desk.landing.as_ref().filter(|_| self.desk.placing.is_none()) {
                    let (entry, size) = (l.entry.clone(), l.size.clone());
                    out.extend(self.render_preview(&entry, &size, false, cx).map(|f| f.absolute().left(px(x)).top(px(y)).opacity(0.6).into_any_element()));
                }
                continue;
            }
            if held.is_none() && id != GHOST && open.as_ref() != Some(id) && !crate::deskmotion::in_band(ty, th, band) {
                self.desk.rects.push((id.clone(), tx, ty - self.desk.scroll, tw, th));
                self.desk.motion.park(id);
                continue;
            }
            let mut d = self.motion_place(id, (tx, ty, tw, th), held, origin);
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
                // The cell rect the held tile will land on; resized, the ghost of the layout it snaps to, named.
                let resizing = dragging.as_ref().is_some_and(|(_, r, _)| *r);
                out.push(
                    div()
                        .absolute()
                        .left(px(tx))
                        .top(px(ty - self.desk.scroll))
                        .w(px(tw))
                        .h(px(th))
                        .rounded(px(style::RADIUS))
                        .border_1()
                        .border_color(if resizing { style::cap() } else { style::faint() })
                        .bg(style::ink_alpha(0.03))
                        .when(resizing, |e| e.child(crate::views::ghost_label((p.w, p.h))))
                        .into_any_element(),
                );
                on_top.push(self.render_tile(id, &d, cx));
                continue;
            }
            self.motion_ambient(id, &mut d, held_lift);
            if open.as_ref() != Some(id) {
                // Easing in or out at the viewport's edges (a function of the scroll: no frames of its own).
                let m = crate::deskmotion::scroll_morph(d.y, d.h, vh, mode);
                d.grow -= m.inset;
                d.y += m.dy;
                d.opacity *= m.alpha;
            }
            if d.opacity <= 0.001 || d.y > vh || d.y + d.h < 0.0 {
                continue;
            }
            out.push(self.render_tile(id, &d, cx));
            if let Some(phase) = glow_phase.filter(|_| glowing.contains(id)) {
                out.extend(crate::presence::edge_light((d.x, d.y, d.w, d.h), phase, style::text()));
            }
            // The composer is preparing this tile's workspace: its edge breathes once a second.
            if composing.is_some() && self.tile_ws(id) == composing {
                let lit = os_ui::look::look().turbo || chrono::Utc::now().timestamp() % 2 == 0;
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
        // The widget held out of the catalog: its preview under the pointer, over everything.
        if let Some(p) = self.desk.placing.as_ref() {
            let (entry, size, grab, over) = (p.entry.clone(), p.size.clone(), p.grab, p.cell.is_some());
            let (x, y) = (pointer.0 - grab.0, pointer.1 - grab.1);
            if let Some(frame) = self.render_preview(&entry, &size, true, cx) {
                out.push(frame.absolute().left(px(x)).top(px(y)).when(!over, |f| f.opacity(0.5)).shadow_lg().into_any_element());
            }
        }
        // Full moves the edge light on vsync; Lean steps it on the shared ticker (agent_step).
        let shown = |r: &(String, f32, f32, f32, f32)| r.2 + r.4 > 0.0 && r.2 < vh;
        if !self.desk.motion.mode.lean && (ghost_rect.is_some() || glowing.iter().any(|id| self.desk.rects.iter().any(|r| &r.0 == id && shown(r)))) {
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
        // The edit sheet beside the tile it edits (tileedit.rs).
        out.extend(self.render_tile_edit(vw, vh, cx));
        // Element motion drawn this frame (a marquee pass, a rotation's switch) asked for its next frame.
        if let Some(secs) = self.desk.clock_wake.take() {
            self.desk.motion.wake_in(secs);
        }

        if empty && !bare {
            out.push(self.render_empty(left, grid_w, (top + bottom) / 2.0, cx));
        }
        out
    }

    /// The grid's registration marks, printed in the faintest ink under everything: a hairline tick under
    /// the bar at every column edge, and each row's letter in the left margin at the height of its tiles'
    /// header strips (the letters scroll with the grid; those under the bar are not drawn).
    fn grid_marks(&self, left: f32, col_w: f32, top: f32, rows: u32, vh: f32) -> Vec<AnyElement> {
        let ink = style::faint();
        let ticks = grid_ticks(left, col_w, GAP, COLS).into_iter().map(|x| div().absolute().left(px(x)).top(px(TICK_TOP)).w(px(1.0)).h(px(TICK_H)).bg(ink).into_any_element());
        let pitch = ROW_H + GAP;
        let letters = (0..rows).filter_map(|r| {
            let y = (top + r as f32 * pitch - self.desk.scroll + LETTER_DY).round();
            (y >= TICK_TOP + TICK_H && y < vh).then(|| {
                div()
                    .absolute()
                    .left(px(left - LETTER_X))
                    .top(px(y))
                    .font_family(style::mono())
                    .text_size(px(style::size::LABEL))
                    .line_height(px(10.0))
                    .text_color(ink)
                    .child(row_label(r))
                    .into_any_element()
            })
        });
        ticks.chain(letters).collect()
    }

    /// The ghost of a tile the agent is building: the tile's frame and title, its layout as a skeleton
    /// once the call or os-mcp's draft gives it (live.rs), and BUILDING with an 8-dot scanner whose lit
    /// dot steps at 8 fps (on the shared ticker, not frames). Same geometry as tile.rs, so the tile
    /// that replaces it lands on it exactly.
    fn render_ghost(&self, d: &crate::deskmotion::TileDraw, cx: &mut Context<Self>) -> AnyElement {
        let pal = crate::canvas::Palette::tile();
        let grow = d.grow.max(-19.0);
        let b = self.desk.building.as_ref();
        let step = self.desk.agent_step().unwrap_or(0) as usize % 14;
        let lit = if step < 8 { step } else { 14 - step };
        let title = b.and_then(|b| b.title.as_deref()).map(|t| t.sentence());
        let body = b.and_then(|b| b.spec.as_ref()).map(|spec| {
            self.desk.body.set(crate::tile::body_box(d.w, d.h));
            let spec = crate::datasrc::bind(spec, None, None);
            let path = b.and_then(|b| b.id.as_deref()).unwrap_or(GHOST);
            self.render_staged(&spec, path, true, &pal, os_genui::Stage::Skeleton, cx)
        });
        let label = |text: String, color: gpui::Rgba| {
            div().min_w_0().truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text)
        };
        // The tile's own chrome (tile.rs): the header strip with the name once the call gives it, the seam.
        div()
            .absolute()
            .left(px(d.x - grow))
            .top(px(d.y - grow))
            .w(px(d.w + 2.0 * grow))
            .h(px(d.h + 2.0 * grow))
            .flex()
            .flex_col()
            .rounded(px(style::RADIUS))
            .bg(pal.bg)
            .border_1()
            .border_color(style::edge_lit())
            .overflow_hidden()
            .when(d.opacity < 1.0, |e| e.opacity(d.opacity.max(0.0)))
            .child(
                div()
                    .flex_none()
                    .h(px(crate::tile::HEADER_H + grow))
                    .px(px(20.0 + grow))
                    .flex()
                    .items_center()
                    .children(title.map(|t| crate::tile::header_name(&t, d.w - 58.0, &pal))),
            )
            .child(div().flex_none().h(px(1.0)).bg(pal.rule))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .pt(px(14.0))
                    .px(px(20.0 + grow))
                    .pb(px((17.0 + grow).max(0.0)))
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
                    ),
            )
            .into_any_element()
    }

    /// The empty desktop: a sparkles key and one line centered in the tile area; clicking opens the tile
    /// catalog.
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
                    .child(icon(Icon::Plus, 20.0, gpui::Hsla::from(style::faint())))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).child(i18n::t("empty_line")))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.open_catalog();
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
        if !d.moved && press_drags(d.start, (x, y), d.casual) {
            d.moved = true;
            self.desk.selected = None;
            self.fx(Fx::DragLift, Some((x, y)));
        }
        let Some(d) = self.desk.drag.as_ref() else { return false };
        if !d.moved {
            return true;
        }
        let (id, resize, grab) = (d.id.clone(), d.resize, d.grab);
        let pitch = (self.desk.full.col_w + GAP, ROW_H + GAP);
        let (left, top) = self.desk.grid;
        if resize {
            // The grip keeps the tile's top-left corner; the layout pass moves what it then covers down.
            if let Some(p) = self.desk.layout.placed().iter().find(|p| p.id == id) {
                let (rx, ry) = (left + p.col as f32 * pitch.0, top + p.row as f32 * pitch.1 - self.desk.scroll);
                let now = self.desk.resize_to.unwrap_or(p.size());
                let raw = ((x - rx + GAP) / pitch.0, (y - ry + GAP) / pitch.1);
                // A tile with layouts (views.rs) snaps between them; another between the sizes it still fits.
                let size = match self.canvas.views.get(&id).filter(|v| !v.variants.is_empty()) {
                    Some(v) => crate::views::snap_layout(raw, &crate::views::layouts(v.size, &v.variants, COLS - p.col), now),
                    None => (os_bento::snap(raw.0, Some(now.0), 1, COLS - p.col), os_bento::snap(raw.1, Some(now.1), 1, os_bento::MAX_H)),
                };
                // A size the tile has no honest view for is passed over: the grip keeps the last one.
                let size = if self.resizes_to(&id, size) { size } else { now };
                if self.desk.resize_to != Some(size) {
                    if size != now {
                        self.fx(Fx::DragSnap, Some((x, y)));
                    }
                    self.desk.resize_to = Some(size);
                }
            }
        } else {
            // Up in the bar's strip over another workspace's cartridge: letting go moves it there
            // (tilews.rs); the grid keeps its tiles where they are meanwhile.
            let over = self.tile_ws_target(&id, (x, y));
            if over != self.desk.ws_drop {
                if over.is_some() {
                    self.fx(Fx::DragSnap, Some((x, y)));
                }
                self.desk.ws_drop = over;
            }
            if over.is_some() {
                self.desk.drop_cell = None;
                return true;
            }
            // The cell under the held tile's top-left corner: the others make room there (render_grid).
            let w =self.desk.layout.placed().iter().find(|p| p.id == id).map_or(1, |p| p.w);
            let cell = Some(crate::layout::cell_under((x, y), grab, (left, top), self.desk.scroll, pitch, w, self.desk.drop_cell));
            if cell != self.desk.drop_cell {
                if self.desk.drop_cell.is_some() {
                    self.fx(Fx::DragSnap, Some((x, y)));
                }
                self.desk.drop_cell = cell;
            }
        }
        true
    }

    /// Mouse released: a held tile lands on its cell. A press without movement is a tap: select, then
    /// tap another tile to swap the two.
    pub(crate) fn drag_end(&mut self) -> bool {
        let released = self.desk.motion.release();
        let Some(d) = self.desk.drag.take() else { return released };
        let (cell, size) = (self.desk.drop_cell.take(), self.desk.resize_to.take());
        let to_ws = self.desk.ws_drop.take();
        let release = release_of(d.moved, d.resize, d.casual, to_ws.is_some());
        if let (Release::ToWorkspace, Some(ws)) = (release, to_ws) {
            // Let go over another workspace's cartridge: the tile goes there (tilews.rs).
            if self.move_tile_to_ws(&d.id, ws) {
                self.fx(Fx::DragDrop, Some(self.desk.pointer));
            } else {
                // Not written: it springs back to its cell.
                self.desk.motion.throw(&d.id);
            }
        } else if release == Release::Open {
            self.open_tapped(&d.id);
        } else if d.moved {
            // It springs from where the pointer left it into its cell. The move is a tile history event.
            self.desk.motion.throw(&d.id);
            self.hist_mark(&d.id);
            if let Some(cell) = cell {
                self.drop_tile(&d.id, cell);
            }
            if let Some(size) = size.filter(|s| *s != self.canvas.size_of(&d.id)) {
                // The size is the user's from now on; the layout pass keeps the corner and moves what it covers.
                self.canvas.user_sizes.insert(d.id.clone(), size);
            }
            self.canvas.save_layout();
            self.hist_moved();
            self.fx(Fx::DragDrop, Some(self.desk.pointer));
        } else if !d.resize {
            match self.desk.selected.take() {
                Some(sel) if sel != d.id => {
                    self.hist_mark(&d.id);
                    let swapped = os_bento::swap(self.desk.layout.placed(), &sel, &d.id, COLS);
                    self.store_cells(&swapped);
                    self.hist_moved();
                }
                Some(_) => {}
                None => self.desk.selected = Some(d.id),
            }
        }
        true
    }

    /// A tap on a tile outside edit mode: the focus view opens (morphing from the tile's rect) when there
    /// is more to see; otherwise the press travel was all that happens.
    pub(crate) fn open_tapped(&mut self, id: &str) {
        if self.desk.expanded.is_none() && self.can_expand(id) {
            self.desk.open_tile(id);
        }
    }

    /// The pointer moved while a widget from the catalog is held (desktop coordinates): its preview
    /// follows, and the cell under its top-left corner is where the others make room. Over the dock it
    /// has no cell. False when nothing is held.
    pub(crate) fn place_move(&mut self, x: f32, y: f32) -> bool {
        let Some(p) = self.desk.placing.as_ref() else { return false };
        self.desk.pointer = (x, y);
        let over_dock = self.desk.view_h > 0.0 && y > self.desk.view_h - crate::dockscale::zone_now();
        let pitch = (self.desk.full.col_w + GAP, ROW_H + GAP);
        let cell = (!over_dock).then(|| crate::layout::cell_under((x, y), p.grab, self.desk.grid, self.desk.scroll, pitch, p.cells.0, p.cell));
        if cell != p.cell {
            if cell.is_some() && p.cell.is_some() {
                self.fx(Fx::DragSnap, Some((x, y)));
            }
            if let Some(p) = self.desk.placing.as_mut() {
                p.cell = cell;
            }
        }
        true
    }

    /// The held widget is let go: on a cell it is added there (on the workspace the user is on), over the
    /// dock nothing is added. False when nothing was held.
    pub(crate) fn place_drop(&mut self) -> bool {
        let Some(p) = self.desk.placing.take() else { return false };
        let Some(cell) = p.cell else { return true };
        let ws = self.ws.current().map(|d| d.name.clone());
        if self.island.catalog.add(&p.entry, &p.size, ws) {
            self.hist.user_add = Some(Instant::now());
            let known = self.canvas.views.keys().chain(self.canvas.order.iter()).cloned().collect();
            let ws = self.ws_key();
            self.desk.landing = Some(Landing { entry: p.entry, size: p.size, cells: p.cells, cell, ws, known, since: Instant::now() });
        }
        self.fx(Fx::DragDrop, Some(self.desk.pointer));
        true
    }

    /// Esc while a widget from the catalog is held: it is put back, nothing is added.
    pub(crate) fn place_cancel(&mut self) -> bool {
        self.desk.placing.take().is_some()
    }

    /// Super+Alt+arrows: the tile selected in edit mode, else the one pressed last, moves one cell (a tile
    /// of its size there swaps with it, others move down). True when a tile moved.
    pub(crate) fn nudge_tile(&mut self, dx: i32, dy: i32) -> bool {
        let Some(id) = self.desk.selected.clone().or_else(|| self.desk.last_tile.clone()) else { return false };
        let Some(p) = self.desk.layout.placed().iter().find(|p| p.id == id) else { return false };
        let cell = ((p.col as i32 + dx).max(0) as u32, (p.row as i32 + dy).max(0) as u32);
        if cell == p.cell() {
            return false;
        }
        self.hist_mark(&id);
        if !self.drop_tile(&id, cell) {
            self.hist.mark_clear();
            return false;
        }
        self.hist_moved();
        self.fx(Fx::DragSnap, self.desk.tile_center(&id));
        true
    }

    /// The tile's size key (and its menu's Resize): the next size of the cycle, set by hand from now on.
    pub(crate) fn cycle_size(&mut self, id: &str) {
        self.hist_mark(id);
        // Only sizes the tile has a design for (layout.rs `next_size`).
        let next = self.next_size(id);
        self.canvas.user_sizes.insert(id.to_string(), next);
        self.canvas.save_layout();
        self.hist_moved();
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
        // The rail does not scroll; the grid keeps its place for when it returns.
        if self.desk.rail {
            return;
        }
        let d = ev.delta.pixel_delta(px(40.0));
        self.desk.target_scroll -= pixels(d.y);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_mark_both_edges_of_every_column() {
        let t = grid_ticks(300.0, 100.0, GAP, 3);
        assert_eq!(t, vec![300.0, 400.0, 414.0, 514.0, 528.0, 628.0]);
        // On the shell's grid: twelve ticks, the last at the grid's right edge.
        let (left, col_w) = (300.0, (1320.0 - GAP * (COLS as f32 - 1.0)) / COLS as f32);
        let t = grid_ticks(left, col_w, GAP, COLS);
        assert_eq!(t.len(), 2 * COLS as usize);
        assert!((t[t.len() - 1] - (left + 1320.0)).abs() < 1e-3);
        assert!(t.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_press_outside_edit_mode_is_a_tap_until_it_moves_past_its_slop() {
        let start = (400.0, 300.0);
        // A tremble while clicking stays a tap: the tile opens on the release.
        for at in [(400.0, 300.0), (403.0, 302.0), (405.0, 305.0)] {
            assert!(!press_drags(start, at, true), "{at:?}");
            assert_eq!(release_of(false, false, true, false), Release::Open);
        }
        // Past the slop it drags: no open; on the grid it lands, over a cartridge it moves workspaces.
        assert!(press_drags(start, (412.0, 300.0), true));
        assert!(press_drags(start, (400.0, 280.0), true));
        assert_eq!(release_of(true, false, true, false), Release::Land);
        assert_eq!(release_of(true, false, true, true), Release::ToWorkspace);
        // Edit mode keeps its shorter slop and its taps select.
        assert!(press_drags(start, (403.0, 303.0), false));
        assert!(!press_drags(start, (403.0, 303.0), true));
        assert_eq!(release_of(false, false, false, false), Release::Select);
        assert_eq!(release_of(true, false, false, true), Release::ToWorkspace);
        // The grip resizes: never a workspace move, never an open.
        assert_eq!(release_of(true, true, false, true), Release::Land);
        assert_eq!(release_of(false, true, false, false), Release::Nothing);
    }

    #[test]
    fn rows_are_lettered() {
        assert_eq!([0, 1, 2, 25].map(row_label), ["A", "B", "C", "Z"]);
        assert_eq!([26, 27, 51, 52].map(row_label), ["AA", "AB", "AZ", "BA"]);
    }

    #[test]
    fn tiles_are_indexed_in_reading_order() {
        let placed = vec![
            os_bento::Placed::new("todo", (0, 2), (2, 2)),
            os_bento::Placed::new("ci", (4, 0), (2, 1)),
            os_bento::Placed::new("hn", (0, 0), (2, 2)),
            os_bento::Placed::new(GHOST, (2, 1), (2, 1)),
            os_bento::Placed::new("sys", (2, 0), (2, 1)),
            os_bento::Placed::new("stars", (2, 1), (2, 2)),
        ];
        let order = tile_order(&placed);
        let idx = |id: &str| order.get(id).copied();
        assert_eq!([idx("hn"), idx("sys"), idx("ci"), idx("stars"), idx("todo")], [Some(0), Some(1), Some(2), Some(3), Some(4)]);
        assert_eq!(idx(GHOST), None, "the ghost takes no index");
    }
}
