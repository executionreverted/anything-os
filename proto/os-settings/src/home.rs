//! The home view's geometry per window size (pure). A full window shows a grid of keys; a quarter
//! of a screen shows two or three narrower keys per row; an eighth shows one row per section, so
//! titles never break inside a word. The grid scrolls when the window is shorter than it.
use os_ui::fit::Width;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Home {
    pub width: Width,
    /// Side padding of the search field and the grid.
    pub pad: f32,
    pub search_top: f32,
    pub search_h: f32,
    /// Where the grid starts, under the search field.
    pub grid_y: f32,
    pub cols: usize,
    pub tile_h: f32,
    pub gap: f32,
    /// One row per section (icon, title, summary on one line) instead of keys.
    pub rows: bool,
    /// The section page's side padding.
    pub page_pad: f32,
}

impl Home {
    /// A key's rectangle inside the grid's own scroll area.
    pub fn tile(&self, vw: f32, i: usize) -> (f32, f32, f32, f32) {
        let cols = self.cols.max(1);
        let w = ((vw - self.pad * 2.0 - self.gap * (cols as f32 - 1.0)) / cols as f32).max(1.0);
        let (r, c) = (i / cols, i % cols);
        (self.pad + c as f32 * (w + self.gap), r as f32 * (self.tile_h + self.gap), w, self.tile_h)
    }

    /// The grid's full height for `n` sections (its bottom padding included).
    pub fn grid_h(&self, n: usize) -> f32 {
        let rows = n.div_ceil(self.cols.max(1)) as f32;
        rows * (self.tile_h + self.gap) - self.gap + self.pad
    }
}

/// Keys of a full window are never narrower than this; a quarter-screen's than the second.
const TILE_MIN_W: f32 = 168.0;
const TILE_MIN_W_NARROW: f32 = 132.0;

pub fn home(vw: f32) -> Home {
    let width = Width::of(vw);
    match width {
        Width::Tiny => Home { width, pad: 8.0, search_top: 8.0, search_h: 40.0, grid_y: 8.0 + 40.0 + 8.0, cols: 1, tile_h: 44.0, gap: 4.0, rows: true, page_pad: 12.0 },
        Width::Narrow => {
            let (pad, gap) = (12.0, 8.0);
            let cols = (((vw - pad * 2.0 + gap) / (TILE_MIN_W_NARROW + gap)).floor() as usize).clamp(2, 3);
            Home { width, pad, search_top: 12.0, search_h: 44.0, grid_y: 12.0 + 44.0 + 12.0, cols, tile_h: 80.0, gap, rows: false, page_pad: 16.0 }
        }
        _ => {
            let (pad, gap) = (24.0, 10.0);
            let cols = (((vw - pad * 2.0 + gap) / (TILE_MIN_W + gap)).floor() as usize).clamp(3, 6);
            Home { width, pad, search_top: 20.0, search_h: 52.0, grid_y: 20.0 + 52.0 + 20.0, cols, tile_h: 92.0, gap, rows: false, page_pad: 28.0 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_window_keeps_its_grid() {
        let h = home(1040.0);
        assert_eq!(h.cols, 5);
        assert_eq!((h.pad, h.tile_h, h.grid_y), (24.0, 92.0, 92.0));
        assert!(!h.rows);
        assert_eq!(home(1400.0).cols, 6);
        assert_eq!(home(600.0).cols, 3);
    }

    #[test]
    fn a_quarter_screen_has_two_or_three_keys_a_row() {
        assert_eq!(home(360.0).cols, 2);
        assert_eq!(home(420.0).cols, 2);
        assert_eq!(home(480.0).cols, 3);
        for vw in (360..600).step_by(10) {
            let h = home(vw as f32);
            let (_, _, w, _) = h.tile(vw as f32, 0);
            // Wide enough for a title on one line.
            assert!(w >= 120.0, "{vw}: {w}");
        }
    }

    #[test]
    fn an_eighth_lists_rows() {
        let h = home(300.0);
        assert!(h.rows);
        assert_eq!(h.cols, 1);
        let (x, y, w, _) = h.tile(300.0, 3);
        assert_eq!((x, w), (8.0, 284.0));
        assert_eq!(y, 3.0 * (44.0 + 4.0));
    }

    #[test]
    fn keys_fill_the_row_and_the_grid_height_counts_every_row() {
        for vw in [300.0, 420.0, 700.0, 1040.0] {
            let h = home(vw);
            let (x, _, w, _) = h.tile(vw, h.cols - 1);
            assert!((x + w - (vw - h.pad)).abs() < 0.5, "{vw}");
            let n = 25;
            let last = h.tile(vw, n - 1);
            assert!((h.grid_h(n) - (last.1 + last.3 + h.pad)).abs() < 0.01, "{vw}");
        }
    }
}
