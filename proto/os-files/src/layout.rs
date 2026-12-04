//! The window's view per size (pure: from the viewport to what is shown and how wide). Tiling
//! makes Files a quarter or an eighth of a screen, so the chrome steps down before names do:
//! the sidebar becomes a rail and then a places key, secondary columns leave the list, the grid's
//! icons shrink so names keep their width, toolbar keys move into one More menu, and the
//! breadcrumb keeps only its last segments.
use os_ui::fit::{self, Height, Width};

/// The full places sidebar.
pub const SIDEBAR_W: f32 = 196.0;
/// The icon rail that stands in for it in a half-screen window.
pub const RAIL_W: f32 = 40.0;
/// The view's inner padding and its border.
pub const INNER: f32 = 6.0;
/// List rows: side padding + border, the kind icon and the gap after it.
const ROW_CHROME: f32 = 10.0 * 2.0 + 2.0 + 16.0 + 12.0;
/// A list name never gets narrower than this for a secondary column's sake.
pub const MIN_NAME: f32 = 200.0;
/// The gap between list columns.
pub const COL_GAP: f32 = 12.0;
pub const SIZE_W: f32 = 76.0;
pub const MODIFIED_W: f32 = 116.0;
pub const KIND_W: f32 = 84.0;
/// Space between grid cells.
pub const CELL_GAP: f32 = 8.0;
/// One line of a grid name (two at most).
pub const NAME_LINE: f32 = 15.0;
/// Below this the breadcrumb's fold key gives its room to the folder's name.
const FOLD_MIN_VW: f32 = 420.0;
/// The pane needs this much window, and a body tall enough for its preview.
const PANEL_MIN_VW: f32 = 760.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sidebar {
    Full,
    Rail,
    /// No sidebar: a places key in the header opens them as a menu.
    Key,
}

/// Which header keys are shown; the rest live in the More menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Toolbar {
    /// Places, the last crumb, More.
    Tiny,
    /// Back, crumbs, search, More.
    Narrow,
    /// Back, up, crumbs, search, view, agent, More.
    Medium,
    /// Every key.
    Full,
}

/// The list's secondary columns, added while the name keeps MIN_NAME: size, then modified, then kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Cols {
    pub size: bool,
    pub modified: bool,
    pub kind: bool,
}

impl Cols {
    pub fn any(self) -> bool {
        self.size || self.modified || self.kind
    }

    /// Width the shown columns take, gaps included.
    pub fn width(self) -> f32 {
        [(self.size, SIZE_W), (self.modified, MODIFIED_W), (self.kind, KIND_W)].iter().filter(|c| c.0).map(|c| c.1 + COL_GAP).sum()
    }
}

/// The grid at this width: columns, cell size and the thumbnail inside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub cols: usize,
    pub cell_w: f32,
    /// A cell's height; the row adds CELL_GAP below it.
    pub cell_h: f32,
    pub thumb: f32,
    pub icon: f32,
    /// The size line under the name (dropped in the tiniest grid).
    pub sub: bool,
}

impl Grid {
    pub fn row_h(&self) -> f32 {
        self.cell_h + CELL_GAP
    }

    /// Width a name has on one line inside a cell.
    pub fn name_w(&self) -> f32 {
        self.cell_w - 2.0 * 6.0 - 2.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub vw: f32,
    pub vh: f32,
    pub width: Width,
    pub height: Height,
    /// Too small for a working view: a calm summary instead.
    pub cramped: bool,
    pub pad: f32,
    pub sidebar: Sidebar,
    /// The sidebar's width, 0 when it is a key.
    pub sidebar_w: f32,
    /// The preview pane may show.
    pub panel: bool,
    pub toolbar: Toolbar,
    /// Breadcrumb segments shown before the rest fold into a menu key.
    pub crumbs: usize,
    /// The folded segments get a menu key (a tiny header gives its room to the last segment).
    pub fold: bool,
    pub status: bool,
    /// The list's column header row.
    pub col_header: bool,
    /// Width inside the view's card (list rows and grid rows).
    pub main_w: f32,
    pub cols: Cols,
    /// Width a list name has.
    pub name_w: f32,
    pub grid: Grid,
}

impl Default for Layout {
    fn default() -> Self {
        layout(1120.0, 700.0, 0.0)
    }
}

/// The view for a `vw`×`vh` window whose preview pane takes `shift` px of the view's width.
pub fn layout(vw: f32, vh: f32, shift: f32) -> Layout {
    let width = Width::of(vw);
    let height = Height::of(vh);
    let small = width <= Width::Narrow || height == Height::Short;
    let pad = if small { 8.0 } else { 12.0 };
    let (sidebar, sidebar_w) = match width {
        Width::Wide => (Sidebar::Full, SIDEBAR_W),
        Width::Medium => (Sidebar::Rail, RAIL_W),
        _ => (Sidebar::Key, 0.0),
    };
    let panel = vw >= PANEL_MIN_VW && height == Height::Regular;
    let shift = if panel { shift } else { 0.0 };
    let toolbar = match width {
        Width::Tiny => Toolbar::Tiny,
        Width::Narrow => Toolbar::Narrow,
        Width::Medium => Toolbar::Medium,
        Width::Wide => Toolbar::Full,
    };
    let crumbs = match width {
        Width::Wide => 6,
        Width::Medium => 3,
        _ => 1,
    };
    let side = if sidebar_w > 0.0 { sidebar_w + pad } else { 0.0 };
    let main_w = (vw - pad * 2.0 - side - shift - INNER * 2.0 - 2.0).max(0.0);
    let cols = columns(main_w);
    let name_w = (main_w - ROW_CHROME - cols.width()).max(0.0);
    Layout {
        vw,
        vh,
        width,
        height,
        cramped: fit::cramped(vw, vh),
        pad,
        sidebar,
        sidebar_w,
        panel,
        toolbar,
        crumbs,
        fold: vw >= FOLD_MIN_VW,
        status: height == Height::Regular,
        col_header: height == Height::Regular || cols.any(),
        main_w,
        cols,
        name_w,
        grid: grid(main_w, width),
    }
}

/// Secondary list columns for a view `main_w` wide.
pub fn columns(main_w: f32) -> Cols {
    let mut name = main_w - ROW_CHROME;
    let mut take = |w: f32| {
        let ok = name - (w + COL_GAP) >= MIN_NAME;
        if ok {
            name -= w + COL_GAP;
        }
        ok
    };
    let size = take(SIZE_W);
    let modified = size && take(MODIFIED_W);
    let kind = modified && take(KIND_W);
    Cols { size, modified, kind }
}

/// The grid for a view `main_w` wide: smaller pictures in a smaller window, and cells stretched
/// to the full width so names get every pixel.
pub fn grid(main_w: f32, width: Width) -> Grid {
    let (min_cell, thumb, icon, sub) = match width {
        Width::Wide => (124.0, 96.0, 40.0, true),
        Width::Medium => (112.0, 80.0, 36.0, true),
        Width::Narrow => (100.0, 64.0, 32.0, true),
        Width::Tiny => (88.0, 48.0, 28.0, false),
    };
    let cols = ((main_w + CELL_GAP) / (min_cell + CELL_GAP)).floor().max(1.0) as usize;
    let cell_w = ((main_w - CELL_GAP * (cols as f32 - 1.0)) / cols as f32).floor().max(min_cell.min(main_w)).max(1.0);
    let cell_h = 6.0 + thumb + 4.0 + NAME_LINE * 2.0 + if sub { 4.0 + 14.0 } else { 0.0 } + 6.0;
    Grid { cols, cell_w, cell_h, thumb, icon, sub }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_window_has_everything() {
        let l = layout(1120.0, 700.0, 0.0);
        assert_eq!(l.sidebar, Sidebar::Full);
        assert_eq!(l.toolbar, Toolbar::Full);
        assert!(l.panel && l.status && l.col_header && !l.cramped);
        assert_eq!(l.cols, Cols { size: true, modified: true, kind: true });
        assert!(l.name_w >= 400.0, "{}", l.name_w);
        assert_eq!(l.crumbs, 6);
    }

    #[test]
    fn half_a_screen_uses_a_rail() {
        let l = layout(960.0 / 1.25, 1040.0, 0.0);
        assert_eq!(l.width, Width::Medium);
        assert_eq!(l.sidebar, Sidebar::Rail);
        assert_eq!(l.sidebar_w, RAIL_W);
        assert_eq!(l.toolbar, Toolbar::Medium);
        assert!(l.panel);
        assert!(l.cols.size && l.cols.modified);
    }

    #[test]
    fn a_quarter_or_an_eighth_drops_the_sidebar_and_the_pane() {
        for (vw, vh) in [(480.0, 400.0), (420.0, 540.0), (360.0, 300.0)] {
            let l = layout(vw, vh, 300.0);
            assert_eq!(l.sidebar, Sidebar::Key, "{vw}");
            assert_eq!(l.sidebar_w, 0.0);
            assert!(!l.panel, "{vw}x{vh}");
            assert_eq!(l.crumbs, 1);
            assert!(l.toolbar <= Toolbar::Narrow);
            // The pane's shift is ignored when it can't show: names keep the width.
            assert!(l.name_w >= vw - 90.0 - l.cols.width(), "{vw}: {}", l.name_w);
        }
        assert_eq!(layout(300.0, 250.0, 0.0).toolbar, Toolbar::Tiny);
        assert_eq!(layout(480.0, 250.0, 0.0).toolbar, Toolbar::Narrow);
        assert!(layout(480.0, 400.0, 0.0).fold && !layout(380.0, 400.0, 0.0).fold);
    }

    #[test]
    fn short_windows_lose_the_status_line_and_the_pane() {
        let l = layout(960.0, 270.0, 300.0);
        assert_eq!(l.height, Height::Short);
        assert!(!l.status && !l.panel);
        assert_eq!(l.pad, 8.0);
        // A wide strip keeps its sortable column header.
        assert!(l.col_header);
        // A small one with no secondary columns doesn't need one.
        let l = layout(300.0, 250.0, 0.0);
        assert!(!l.cols.any() && !l.col_header);
    }

    #[test]
    fn extremely_small_windows_are_cramped() {
        assert!(layout(200.0, 400.0, 0.0).cramped);
        assert!(layout(500.0, 150.0, 0.0).cramped);
        assert!(!layout(300.0, 250.0, 0.0).cramped);
    }

    #[test]
    fn columns_leave_in_order_and_never_starve_the_name() {
        let full = columns(2000.0);
        assert_eq!(full, Cols { size: true, modified: true, kind: true });
        assert_eq!(columns(ROW_CHROME + MIN_NAME + SIZE_W + COL_GAP + MODIFIED_W + COL_GAP), Cols { size: true, modified: true, kind: false });
        assert_eq!(columns(ROW_CHROME + MIN_NAME + SIZE_W + COL_GAP), Cols { size: true, modified: false, kind: false });
        assert_eq!(columns(ROW_CHROME + MIN_NAME + SIZE_W + COL_GAP - 1.0), Cols::default());
        assert_eq!(columns(0.0), Cols::default());
        for w in (0..2000).step_by(7) {
            let w = w as f32;
            let c = columns(w);
            if c.any() {
                assert!(w - ROW_CHROME - c.width() >= MIN_NAME, "{w}");
            }
            // Order: kind only with modified, modified only with size.
            assert!(!c.kind || c.modified);
            assert!(!c.modified || c.size);
        }
        // 480 px window: the name and its size, nothing else.
        let l = layout(480.0, 400.0, 0.0);
        assert_eq!(l.cols, Cols { size: true, modified: false, kind: false });
        assert_eq!(layout(320.0, 400.0, 0.0).cols, Cols::default());
    }

    #[test]
    fn the_grid_shrinks_its_pictures_before_its_names() {
        let wide = grid(874.0, Width::Wide);
        assert_eq!(wide.thumb, 96.0);
        assert!(wide.cols >= 6);
        let narrow = layout(420.0, 400.0, 0.0).grid;
        assert_eq!(narrow.thumb, 64.0);
        assert!(narrow.cols >= 3, "{narrow:?}");
        let tiny = layout(300.0, 250.0, 0.0).grid;
        assert_eq!(tiny.thumb, 48.0);
        assert!(!tiny.sub);
        assert!(tiny.cols >= 2, "{tiny:?}");
        for vw in (240..1400).step_by(13) {
            let l = layout(vw as f32, 500.0, 0.0);
            let g = l.grid;
            // Cells fill the row exactly and never overflow it.
            let used = g.cell_w * g.cols as f32 + CELL_GAP * (g.cols as f32 - 1.0);
            assert!(used <= l.main_w + 0.5, "{vw}: {used} > {}", l.main_w);
            assert!(l.main_w - used < g.cols as f32 + 1.0 || g.cols == 1, "{vw}: slack {}", l.main_w - used);
            // A name line is never narrower than the picture above it.
            assert!(g.name_w() >= g.thumb - 12.0, "{vw}: {g:?}");
        }
    }
}
