//! Workspace logos in the bar's dot-matrix style. A line icon of the OS set or a workspace's own SVG
//! (drawn by the user or the agent) is rasterised once into the 7×7 glyph grid the hand-drawn glyphs use
//! (bar/ui.rs `glyph`): the drawing is fitted to the grid by its painted bounds, and a cell is lit when
//! enough of it is covered. A few icons read poorly at seven dots; they have hand-drawn glyphs
//! (`HAND`). Results are cached per icon and per SVG's bytes, so a frame never rasterises.
use super::ui::Rows;
use os_ui::icons::Icon;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// Dots per side.
const N: usize = 7;
/// Pixels per dot when rasterising (coverage is sampled over this square).
const SUB: usize = 8;
/// Share of a dot's square the drawing must cover to light it.
const LIT: f32 = 0.35;

/// Glyphs drawn by hand where the rasterised icon reads poorly at seven dots.
const HAND: &[(&str, Rows)] = &[
    // `</>`.
    ("code", [0b0000100, 0b0000100, 0b0101010, 0b1001001, 0b0101010, 0b0010000, 0b0010000]),
    // `>_`: the prompt and its cursor.
    ("terminal", [0b0000000, 0b1000000, 0b0100000, 0b0010000, 0b0100000, 0b1001111, 0b0000000]),
    // A palette with its paint and the thumb's notch.
    ("palette", [0b0111110, 0b1000001, 0b1010101, 0b1000001, 0b1010011, 0b1000110, 0b0111000]),
    // Two beamed notes.
    ("music", [0b0011111, 0b0010001, 0b0010001, 0b0010001, 0b0110011, 0b1110111, 0b0100010]),
    // A scroll: the curl, the lines.
    ("scroll-text", [0b0111110, 0b1010001, 0b0110101, 0b0100001, 0b0101101, 0b0100001, 0b0111111]),
    // A page with a folded corner and two lines.
    ("file-text", [0b1111100, 0b1000110, 0b1000011, 0b1011101, 0b1000001, 0b1011101, 0b1111111]),
    // A frame with the sun and a hill.
    ("image", [0b1111111, 0b1000001, 0b1000101, 0b1010001, 0b1101001, 0b1000101, 0b1111111]),
    // A solid star (the disc's weight).
    ("star", [0b0001000, 0b0011100, 0b1111111, 0b0111110, 0b0011100, 0b0110110, 0b0100010]),
    // An envelope and its flap.
    ("mail", [0b1111111, 0b1100011, 0b1010101, 0b1001001, 0b1000001, 0b1000001, 0b1111111]),
    // A globe: its rim, the equator and two meridians (the browser's dock key; no line icon has it).
    ("globe", [0b0011100, 0b0101010, 0b1111111, 0b1010101, 0b1111111, 0b0101010, 0b0011100]),
    // A gear: teeth round a hub (the rasterised one is a lattice at seven dots).
    ("settings", [0b0010100, 0b0111110, 0b1100011, 0b1101011, 0b1100011, 0b0111110, 0b0010100]),
    // A robot's head: the antenna, two eyes, the jaw.
    ("bot", [0b0001000, 0b0111110, 0b1000001, 0b1010101, 0b1000001, 0b0111110, 0b0100010]),
];

/// The hand-drawn glyph of an icon name, if it has one.
pub(crate) fn hand(name: &str) -> Option<Rows> {
    HAND.iter().find(|(n, _)| *n == name).map(|(_, r)| *r)
}

/// Rasterises an SVG into the dot grid. None: it does not parse, or nothing on it is painted.
pub(crate) fn rasterise(svg: &[u8]) -> Option<Rows> {
    use resvg::{tiny_skia, usvg};
    RASTERS.with(|n| n.set(n.get() + 1));
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default()).ok()?;
    let b = tree.root().abs_stroke_bounding_box();
    let (w, h) = (b.width(), b.height());
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let side = (N * SUB) as f32;
    // Fit the painted bounds into the grid, aspect kept, centred.
    let s = side / w.max(h);
    let (dx, dy) = ((side - w * s) / 2.0 - b.x() * s, (side - h * s) / 2.0 - b.y() * s);
    let mut pixmap = tiny_skia::Pixmap::new(side as u32, side as u32)?;
    resvg::render(&tree, tiny_skia::Transform::from_row(s, 0.0, 0.0, s, dx, dy), &mut pixmap.as_mut());
    let alpha: Vec<u8> = pixmap.pixels().iter().map(|p| p.alpha()).collect();
    Some(grid(&alpha, N * SUB))
}

/// The dot grid of a `side`×`side` alpha raster: each dot lit when its square is covered enough.
fn grid(alpha: &[u8], side: usize) -> Rows {
    let sub = side / N;
    let mut rows = [0u8; N];
    for (r, row) in rows.iter_mut().enumerate() {
        for c in 0..N {
            let mut sum = 0u32;
            for y in r * sub..(r + 1) * sub {
                for x in c * sub..(c + 1) * sub {
                    sum += alpha[y * side + x] as u32;
                }
            }
            let cover = sum as f32 / (255.0 * (sub * sub) as f32);
            if cover >= LIT {
                *row |= 1 << (N - 1 - c);
            }
        }
    }
    rows
}

thread_local! {
    /// Rasterised SVGs by their bytes' hash (None: it did not rasterise).
    static CACHE: RefCell<HashMap<u64, Option<Rows>>> = Default::default();
    /// Rasterisations run (the cache's test).
    static RASTERS: Cell<usize> = const { Cell::new(0) };
}

/// An SVG's glyph, rasterised the first time these bytes are seen.
pub(crate) fn cached(svg: &[u8]) -> Option<Rows> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    svg.hash(&mut h);
    let key = h.finish();
    if let Some(r) = CACHE.with(|c| c.borrow().get(&key).copied()) {
        return r;
    }
    let r = rasterise(svg);
    CACHE.with(|c| c.borrow_mut().insert(key, r));
    r
}

/// A line icon's glyph: its hand-drawn one, else its SVG rasterised.
pub(crate) fn of_icon(i: Icon) -> Option<Rows> {
    hand(i.name()).or_else(|| cached(i.source().as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(r: &Rows) -> String {
        r.iter().map(|row| (0..N).map(|c| if row & (1 << (N - 1 - c)) != 0 { '#' } else { '.' }).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_square_outline_is_the_grids_border() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 70 70"><rect x="0" y="0" width="70" height="70" fill="none" stroke="black" stroke-width="10"/></svg>"#;
        let r = rasterise(svg).unwrap();
        assert_eq!(r, [0b1111111, 0b1000001, 0b1000001, 0b1000001, 0b1000001, 0b1000001, 0b1111111], "\n{}", show(&r));
        let dot = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect x="4" y="4" width="2" height="2"/></svg>"#;
        assert_eq!(rasterise(dot).unwrap(), [0b1111111; 7], "the painted bounds fill the grid");
        assert_eq!(rasterise(b"not svg"), None);
    }

    #[test]
    fn the_cache_rasterises_once() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 7 7"><rect x="0" y="3" width="7" height="1"/></svg>"#;
        let before = RASTERS.with(Cell::get);
        let a = cached(svg);
        let b = cached(svg);
        assert_eq!(a, b);
        assert_eq!(a, Some([0, 0, 0, 0b1111111, 0, 0, 0]), "a bar fitted by its bounds: its width, centred");
        assert_eq!(RASTERS.with(Cell::get) - before, 1);
    }

    #[test]
    fn every_picker_logo_is_a_glyph() {
        for name in os_wsfiles::logo::LOGOS.iter().filter(|l| **l != os_wsfiles::logo::DOT) {
            let i = crate::bar::wstabs::line_icon(name).unwrap_or_else(|| panic!("{name} is a line icon"));
            let r = of_icon(i).unwrap_or_else(|| panic!("{name} rasterises"));
            let lit: u32 = r.iter().map(|row| row.count_ones()).sum();
            assert!((5..=40).contains(&lit), "{name}: {lit} dots\n{}", show(&r));
            println!("{name}\n{}\n", show(&r));
        }
    }
}
