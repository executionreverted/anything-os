//! A tile's error and empty states: one dot-matrix glyph, one line, and (for a broken source) a retry
//! key the host adds. The same face everywhere a tile has nothing to show, so a broken or empty tile
//! reads as designed, not as a failure of the layout.
use crate::paint;
use crate::Palette;
use gpui::{canvas, div, prelude::*, px, AnyElement, Div};
use os_ui::style;

/// What a tile cannot show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Its data source failed and there is no earlier data.
    Error,
    /// The data or the records are there, and empty.
    Empty,
    /// Waiting for the first data.
    Waiting,
}

impl Notice {
    /// The glyph, 7 × 7, `#` lit.
    pub fn bitmap(self) -> [&'static str; 7] {
        match self {
            // An exclamation inside a ring.
            Notice::Error => ["..###..", ".#.#.#.", "#..#..#", "#..#..#", "#.....#", ".#.#.#.", "..###.."],
            // An open tray.
            Notice::Empty => ["#.....#", ".......", "#.....#", ".......", "#.....#", ".......", "#.#.#.#"],
            // Three dots, waiting.
            Notice::Waiting => [".......", ".......", ".......", "#..#..#", ".......", ".......", "......."],
        }
    }
}

/// Dot diameter and pitch of the glyph.
const DOT: f32 = 3.0;
const PITCH: f32 = 5.0;

/// The glyph: lit dots in the muted ink, the rest of the matrix in the unlit dot tone.
pub fn glyph(pal: &Palette, kind: Notice) -> AnyElement {
    let rows = kind.bitmap();
    let (on, off) = (pal.muted, pal.off);
    let side = 7.0 * PITCH;
    canvas(
        |_, _, _| (),
        move |b, (), window, _| {
            for (j, row) in rows.iter().enumerate() {
                for (i, c) in row.chars().enumerate() {
                    let (x, y) = ((i as f32 + 0.5) * PITCH, (j as f32 + 0.5) * PITCH);
                    paint::dot(window, &b, x, y, DOT, if c == '#' { on } else { off });
                }
            }
        },
    )
    .w(px(side))
    .h(px(side))
    .flex_none()
    .into_any_element()
}

/// The state, centred in the box it gets: the glyph over one line of text. `short`: a one-row
/// tile, where the glyph stands beside the line. Hosts append their own key (retry) with `.child`.
pub fn notice(pal: &Palette, kind: Notice, line: &str, short: bool) -> Div {
    let text = div().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(pal.muted).child(line.to_string());
    let d = div().size_full().flex().items_center().justify_center().gap(px(if short { 12.0 } else { 8.0 }));
    let d = if short { d.flex_row() } else { d.flex_col() };
    d.child(glyph(pal, kind)).child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_are_seven_by_seven() {
        for kind in [Notice::Error, Notice::Empty, Notice::Waiting] {
            let rows = kind.bitmap();
            assert!(rows.iter().all(|r| r.chars().count() == 7), "{kind:?}");
            assert!(rows.iter().flat_map(|r| r.chars()).filter(|&c| c == '#').count() >= 3, "{kind:?}");
        }
        // The error glyph is symmetric, so it reads the same at any size.
        for r in Notice::Error.bitmap() {
            assert_eq!(r, r.chars().rev().collect::<String>());
        }
    }
}
