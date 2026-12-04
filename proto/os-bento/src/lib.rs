//! The desktop's bento grid, shared by the shell (which draws it and lets the user move tiles) and os-mcp
//! (which shows it to the agent as a map). Placement is free: every tile has its own cell on each workspace
//! (column, row, width, height), stored with the layout; nothing packs or compacts, holes stay where the
//! user leaves them.
//! - `place` lays out what a workspace shows from its stored cells: a tile whose size changed keeps its
//!   top-left corner, a tile that no longer fits the grid is clamped into it, tiles that then overlap are
//!   pushed down, and tiles without a cell go to the first free hole that fits them.
//! - `drop` puts a tile on a cell: when it covers one tile of its own size (at least half of it), the two
//!   swap places; otherwise the tiles it covers are pushed down.
//! - `swap` exchanges two tiles' corners; `insert` puts a tile on a cell and pushes the others down.
//! - `legacy` is the order-based packer of the layouts before free placement: a workspace without stored
//!   cells starts from what it drew, so nothing moves on the upgrade.
use std::collections::HashMap;

pub mod legacy;

/// Columns of the full desktop grid.
pub const COLS: u32 = 6;
/// Tallest tile, in rows.
pub const MAX_H: u32 = 3;

/// (columns, rows).
pub type Size = (u32, u32);

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub id: String,
    pub col: u32,
    pub row: u32,
    pub w: u32,
    pub h: u32,
}

impl Placed {
    pub fn new(id: &str, (col, row): (u32, u32), (w, h): Size) -> Self {
        Self { id: id.to_string(), col, row, w, h }
    }

    pub fn size(&self) -> Size {
        (self.w, self.h)
    }

    pub fn cell(&self) -> (u32, u32) {
        (self.col, self.row)
    }

    fn bottom(&self) -> u32 {
        self.row + self.h
    }

    /// Cells the two rects share.
    fn shared(&self, o: &Placed) -> u32 {
        let w = (self.col + self.w).min(o.col + o.w).saturating_sub(self.col.max(o.col));
        let h = self.bottom().min(o.bottom()).saturating_sub(self.row.max(o.row));
        w * h
    }

    fn overlaps(&self, o: &Placed) -> bool {
        self.shared(o) > 0
    }
}

/// A tile's stored cell on one workspace, and the size the tile asked for when it was placed (a tile the
/// old packer drew shrunk or widened keeps that size until it asks for another one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub col: u32,
    pub row: u32,
    pub w: u32,
    pub h: u32,
    pub asked: Size,
}

impl Cell {
    pub fn of(p: &Placed, asked: Size) -> Self {
        Self { col: p.col, row: p.row, w: p.w, h: p.h, asked }
    }

    /// `[col, row, w, h]`, with the asked size appended when it differs: `[col, row, w, h, aw, ah]`.
    pub fn encode(&self) -> Vec<u32> {
        let mut v = vec![self.col, self.row, self.w, self.h];
        if self.asked != (self.w, self.h) {
            v.extend([self.asked.0, self.asked.1]);
        }
        v
    }

    pub fn decode(v: &[u64]) -> Option<Self> {
        let n = |i: usize, max: u64| v.get(i).map(|x| (*x).min(max) as u32);
        let (col, row) = (n(0, COLS as u64 - 1)?, n(1, 999)?);
        let (w, h) = (n(2, COLS as u64)?.max(1), n(3, MAX_H as u64)?.max(1));
        let asked = match (n(4, COLS as u64), n(5, MAX_H as u64)) {
            (Some(aw), Some(ah)) => (aw.max(1), ah.max(1)),
            _ => (w, h),
        };
        Some(Self { col, row, w, h, asked })
    }
}

/// "3x2" -> (3, 2).
pub fn parse_size(s: &str) -> Option<Size> {
    let (w, h) = s.split_once('x')?;
    let (w, h) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    ((1..=COLS).contains(&w) && (1..=MAX_H).contains(&h)).then_some((w, h))
}

pub fn size_text((w, h): Size) -> String {
    format!("{w}x{h}")
}

/// The next smaller size a tile can take: a tall tile loses a row, a wide one narrows to 3, a 3x2 becomes
/// 2x2. 2x1 and 1x1 are the floor (tiles are designed for 1x1..3x2; a 2x1 squeezed to 1x1 loses too much).
fn step((w, h): Size) -> Option<Size> {
    match (w, h) {
        (1, 1) | (2, 1) => None,
        (1, _) => Some((1, 1)),
        (3, 1) => Some((2, 1)),
        (_, 1) => Some((3, 1)),
        (_, h) if h > 2 => Some((w, 2)),
        (2, 2) => Some((2, 1)),
        (3, 2) => Some((2, 2)),
        (_, _) => Some((3, 2)),
    }
}

/// Every smaller size of a tile, largest first.
pub fn ladder(size: Size) -> Vec<Size> {
    std::iter::successors(step(size), |s| step(*s)).collect()
}

fn area((w, h): Size) -> u32 {
    w * h
}

/// A size on a grid of `cols` columns.
fn fit((w, h): Size, cols: u32) -> Size {
    (w.clamp(1, cols), h.clamp(1, MAX_H))
}

/// Rows the placed tiles take.
pub fn used_rows(placed: &[Placed]) -> u32 {
    placed.iter().map(Placed::bottom).max().unwrap_or(0)
}

/// Empty cells in the first `rows` rows.
fn empty_in(placed: &[Placed], cols: u32, rows: u32) -> u32 {
    let taken: u32 = placed.iter().filter(|p| p.row < rows).map(|p| p.w * (p.bottom().min(rows) - p.row)).sum();
    (cols * rows).saturating_sub(taken)
}

/// The first cell, reading row by row, where a tile of `size` overlaps none of `placed`.
pub fn first_free(placed: &[Placed], size: Size, cols: u32) -> (u32, u32) {
    let (w, h) = fit(size, cols.clamp(1, COLS));
    (0..=used_rows(placed))
        .flat_map(|row| (0..=cols.clamp(1, COLS) - w).map(move |col| (col, row)))
        .find(|&cell| !placed.iter().any(|p| p.overlaps(&Placed::new("", cell, (w, h)))))
        .unwrap_or((0, used_rows(placed)))
}

/// Resolves overlaps: the first anchor stays where it is; the other anchors (in their order), then every
/// other tile in reading order, keep their cell when it is free, else move down their column to the first
/// row where they overlap nothing settled before them.
fn settle(placed: &mut [Placed], anchors: &[&str]) {
    let mut seq: Vec<usize> = anchors.iter().filter_map(|a| placed.iter().position(|p| p.id == *a)).collect();
    let mut rest: Vec<usize> = (0..placed.len()).filter(|i| !seq.contains(i)).collect();
    rest.sort_by_key(|&i| (placed[i].row, placed[i].col, i));
    seq.extend(rest);
    for (n, &i) in seq.iter().enumerate() {
        while seq[..n].iter().any(|&j| placed[j].overlaps(&placed[i])) {
            placed[i].row += 1;
        }
    }
}

/// A tile clamped into a grid of `cols` columns: narrowed to it, then moved left until it fits.
fn clamp(p: &mut Placed, cols: u32) {
    p.w = p.w.clamp(1, cols);
    p.h = p.h.clamp(1, MAX_H);
    p.col = p.col.min(cols - p.w);
}

/// The tiles a workspace shows (`tiles`: id and the size it asks for, in the desktop order) on a grid of
/// `cols` columns, from the cells stored for that workspace (see the module comment). The result is in the
/// order of `tiles`.
pub fn place(tiles: &[(String, Size)], stored: &HashMap<String, Cell>, cols: u32) -> Vec<Placed> {
    let cols = cols.clamp(1, COLS);
    // Settled first: tiles that changed size (they keep their corner), then the ones that stay as stored,
    // then the ones clamped into a narrower grid.
    let (mut resized, mut kept, mut clamped) = (Vec::new(), Vec::new(), Vec::new());
    for (id, size) in tiles {
        let Some(c) = stored.get(id) else { continue };
        let size = fit(*size, cols);
        let mut p = Placed::new(id, (c.col, c.row), (c.w, c.h));
        let grows = fit(c.asked, cols) != size;
        if grows {
            (p.w, p.h) = size;
        }
        let before = p.clone();
        clamp(&mut p, cols);
        match (grows, p == before) {
            (true, _) => resized.push(p),
            (false, true) => kept.push(p),
            (false, false) => clamped.push(p),
        }
    }
    kept.sort_by_key(|p| (p.row, p.col));
    clamped.sort_by_key(|p| (p.row, p.col));
    let mut placed: Vec<Placed> = resized.into_iter().chain(kept).chain(clamped).collect();
    let seq: Vec<String> = placed.iter().map(|p| p.id.clone()).collect();
    settle(&mut placed, &seq.iter().map(String::as_str).collect::<Vec<_>>());
    for (id, size) in tiles.iter().filter(|(id, _)| !stored.contains_key(id)) {
        let size = fit(*size, cols);
        let cell = first_free(&placed, size, cols);
        placed.push(Placed::new(id, cell, size));
    }
    tiles.iter().filter_map(|(id, _)| placed.iter().find(|p| &p.id == id).cloned()).collect()
}

/// Tile `id` dropped with its top-left corner on `cell` (see the module comment). Unknown ids change nothing.
pub fn drop(placed: &[Placed], id: &str, cell: (u32, u32), cols: u32) -> Vec<Placed> {
    let Some(me) = placed.iter().find(|p| p.id == id) else { return placed.to_vec() };
    let mut at = me.clone();
    (at.col, at.row) = cell;
    clamp(&mut at, cols.clamp(1, COLS));
    let under: Vec<&Placed> = placed.iter().filter(|p| p.id != id && p.overlaps(&at)).collect();
    if let [o] = under[..] {
        if o.size() == me.size() && 2 * o.shared(&at) >= area(o.size()) {
            return swap(placed, id, &o.id, cols);
        }
    }
    let moved = insert(placed, at, cols);
    placed.iter().filter_map(|o| moved.iter().find(|p| p.id == o.id).cloned()).collect()
}

/// Tile `id` at `size` with its top-left corner kept (clamped into the grid); the tiles it then covers are
/// pushed down. Unknown ids change nothing.
pub fn resize(placed: &[Placed], id: &str, size: Size, cols: u32) -> Vec<Placed> {
    let Some(me) = placed.iter().find(|p| p.id == id) else { return placed.to_vec() };
    let moved = insert(placed, Placed::new(id, me.cell(), size), cols);
    placed.iter().filter_map(|o| moved.iter().find(|p| p.id == o.id).cloned()).collect()
}

/// How far past the half-cell between two counts a dragged edge must go before the snap changes (cells).
pub const HYSTERESIS: f32 = 0.15;

/// The whole count of cells a drag of `raw` cells (fractional: a position or a span measured in cells)
/// snaps to, within `lo..=hi`: the nearest one, except that the `current` count holds until the drag is
/// `HYSTERESIS` past the half-cell, so an edge resting on the boundary does not flicker.
pub fn snap(raw: f32, current: Option<u32>, lo: u32, hi: u32) -> u32 {
    let near = raw.round().clamp(lo as f32, hi.max(lo) as f32) as u32;
    match current {
        Some(c) if (raw - c as f32).abs() < 0.5 + HYSTERESIS => c.clamp(lo, hi.max(lo)),
        _ => near,
    }
}

/// Tile `tile` put on its cell (clamped into the grid) among `placed`, which are pushed down where it
/// covers them. The result is `placed` in its order with `tile` last.
pub fn insert(placed: &[Placed], mut tile: Placed, cols: u32) -> Vec<Placed> {
    clamp(&mut tile, cols.clamp(1, COLS));
    let id = tile.id.clone();
    let mut out: Vec<Placed> = placed.iter().filter(|p| p.id != id).cloned().collect();
    out.push(tile);
    settle(&mut out, &[&id]);
    out
}

/// Tiles `a` and `b` exchange their top-left corners; tiles they then cover are pushed down (and the lower
/// of the two below the other when they overlap there).
pub fn swap(placed: &[Placed], a: &str, b: &str, cols: u32) -> Vec<Placed> {
    let mut out = placed.to_vec();
    let (Some(i), Some(j)) = (out.iter().position(|p| p.id == a), out.iter().position(|p| p.id == b)) else { return out };
    let (ci, cj) = (out[i].cell(), out[j].cell());
    (out[i].col, out[i].row) = cj;
    (out[j].col, out[j].row) = ci;
    clamp(&mut out[i], cols.clamp(1, COLS));
    clamp(&mut out[j], cols.clamp(1, COLS));
    // The one that lands higher keeps its cell when the two overlap there.
    let first = if (out[j].row, out[j].col) < (out[i].row, out[i].col) { [b, a] } else { [a, b] };
    settle(&mut out, &first);
    out
}

/// The layout as a small map for the agent: one letter per tile, `.` for a free cell, a fold line where
/// the screen ends, and a legend with each tile's id, size and cell.
pub fn map(placed: &[Placed], cols: u32, rows: u32) -> String {
    const MARKS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let cols = cols.clamp(1, COLS);
    let used = used_rows(placed);
    let mut cells = vec![vec!['.'; cols as usize]; used as usize];
    let mut legend = Vec::new();
    let mut reading: Vec<&Placed> = placed.iter().collect();
    reading.sort_by_key(|p| (p.row, p.col));
    for (n, p) in reading.into_iter().enumerate() {
        let mark = MARKS.get(n).map_or('#', |m| *m as char);
        for r in p.row..p.bottom() {
            for c in p.col..(p.col + p.w).min(cols) {
                cells[r as usize][c as usize] = mark;
            }
        }
        legend.push(format!("{mark} {} {} at [{}, {}]", p.id, size_text(p.size()), p.col, p.row));
    }
    let screen = if rows > 0 { format!("{rows} rows fit the screen, {} cells free on it", empty_in(placed, cols, rows)) } else { "screen size unknown".into() };
    let mut out = format!("Desktop map ({cols} columns, cells [col, row] from the top-left, {screen}):\n");
    for (r, line) in cells.iter().enumerate() {
        if rows > 0 && r as u32 == rows {
            out.push_str("~~ fold: below needs scrolling ~~\n");
        }
        out.extend(line.iter());
        out.push('\n');
    }
    if placed.is_empty() {
        out.push_str("(empty)\n");
    }
    out.push_str(&legend.join("; "));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, col: u32, row: u32, w: u32, h: u32) -> Placed {
        Placed::new(id, (col, row), (w, h))
    }

    fn at<'a>(p: &'a [Placed], id: &str) -> (u32, u32, u32, u32) {
        let p = p.iter().find(|p| p.id == id).unwrap();
        (p.col, p.row, p.w, p.h)
    }

    fn no_overlaps(placed: &[Placed]) -> bool {
        placed.iter().enumerate().all(|(i, a)| placed[i + 1..].iter().all(|b| !a.overlaps(b)))
    }

    fn stored(placed: &[Placed]) -> HashMap<String, Cell> {
        placed.iter().map(|p| (p.id.clone(), Cell::of(p, p.size()))).collect()
    }

    /// The owner's desktop: Hacker News 2x2, music and system 2x1 on the first row, the to-do 2x2 under
    /// music; a hole under Hacker News.
    fn owner() -> Vec<Placed> {
        vec![p("hn", 0, 0, 2, 2), p("music", 2, 0, 2, 1), p("sys", 4, 0, 2, 1), p("todo", 2, 1, 2, 2)]
    }

    #[test]
    fn ladders_end_at_the_floor() {
        assert_eq!(ladder((3, 2)), vec![(2, 2), (2, 1)]);
        assert_eq!(ladder((6, 1)), vec![(3, 1), (2, 1)]);
        assert_eq!(ladder((4, 2)), vec![(3, 2), (2, 2), (2, 1)]);
        assert_eq!(ladder((1, 2)), vec![(1, 1)]);
        assert!(ladder((2, 1)).is_empty() && ladder((1, 1)).is_empty());
        assert_eq!(parse_size("3x2"), Some((3, 2)));
        assert_eq!(parse_size("9x1"), None);
    }

    #[test]
    fn a_drop_into_a_hole_moves_only_the_dropped_tile() {
        let after = drop(&owner(), "todo", (0, 2), 6);
        assert_eq!(at(&after, "todo"), (0, 2, 2, 2));
        for id in ["hn", "music", "sys"] {
            assert_eq!(at(&after, id), at(&owner(), id), "{id} stays");
        }
        // The hole it left stays a hole: nothing compacts.
        assert!(!after.iter().any(|t| t.overlaps(&p("", 2, 1, 2, 2))));
    }

    #[test]
    fn a_drop_on_tiles_pushes_them_down() {
        // A 2x1 dropped on the left half of Hacker News: it is not the same size, so Hacker News moves down.
        let after = drop(&owner(), "sys", (0, 0), 6);
        assert_eq!(at(&after, "sys"), (0, 0, 2, 1));
        assert_eq!(at(&after, "hn"), (0, 1, 2, 2));
        assert_eq!(at(&after, "music"), (2, 0, 2, 1));
        assert!(no_overlaps(&after));
        // A pushed tile pushes the ones under it in turn.
        let col = vec![p("a", 0, 0, 1, 1), p("b", 0, 1, 1, 1), p("c", 0, 2, 1, 1), p("big", 2, 0, 1, 2)];
        let after = drop(&col, "big", (0, 0), 6);
        assert_eq!((at(&after, "a").1, at(&after, "b").1, at(&after, "c").1), (2, 3, 4));
        assert!(no_overlaps(&after));
    }

    #[test]
    fn same_sizes_swap() {
        let after = drop(&owner(), "sys", (2, 0), 6);
        assert_eq!(at(&after, "sys"), (2, 0, 2, 1));
        assert_eq!(at(&after, "music"), (4, 0, 2, 1));
        // Half covered is enough: the dropped tile lands on the other's cell, which takes its place.
        let after = drop(&owner(), "music", (3, 0), 6);
        assert_eq!((at(&after, "music").0, at(&after, "sys").0), (4, 2));
        let after = drop(&owner(), "todo", (0, 1), 6);
        assert_eq!((at(&after, "todo"), at(&after, "hn")), ((0, 0, 2, 2), (2, 1, 2, 2)));
        assert!(no_overlaps(&after));
        // Less than half: pushed down instead.
        let row = vec![p("a", 0, 0, 3, 1), p("b", 3, 0, 3, 1)];
        let after = drop(&row, "a", (1, 0), 6);
        assert_eq!((at(&after, "a"), at(&after, "b")), ((1, 0, 3, 1), (3, 1, 3, 1)));
    }

    #[test]
    fn drops_are_clamped_into_the_grid() {
        let after = drop(&owner(), "music", (5, 4), 6);
        assert_eq!(at(&after, "music"), (4, 4, 2, 1));
        assert_eq!(drop(&owner(), "nobody", (0, 0), 6), owner());
    }

    #[test]
    fn new_tiles_take_the_first_hole_that_fits() {
        // Reading row by row: right of the to-do for a 2x1 and a 2x2 (columns 4-5 are free from row 1), the
        // row under everything for a 3x1; with that hole filled, the one under Hacker News.
        assert_eq!(first_free(&owner(), (2, 1), 6), (4, 1));
        assert_eq!(first_free(&owner(), (2, 2), 6), (4, 1));
        assert_eq!(first_free(&owner(), (3, 1), 6), (0, 3));
        let mut full = owner();
        full.push(p("x", 4, 1, 2, 2));
        assert_eq!(first_free(&full, (2, 1), 6), (0, 2));
        assert_eq!(first_free(&[], (6, 1), 6), (0, 0));
        // `place` puts tiles without a cell there and keeps the rest.
        let mut tiles: Vec<(String, Size)> = owner().iter().map(|t| (t.id.clone(), t.size())).collect();
        tiles.insert(1, ("new".into(), (2, 1)));
        let placed = place(&tiles, &stored(&owner()), 6);
        assert_eq!(placed.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["hn", "new", "music", "sys", "todo"]);
        assert_eq!(at(&placed, "new"), (4, 1, 2, 1));
        for t in owner() {
            assert_eq!(at(&placed, &t.id), at(&owner(), &t.id));
        }
    }

    #[test]
    fn a_resized_tile_keeps_its_corner_and_pushes_down() {
        let mut tiles: Vec<(String, Size)> = owner().iter().map(|t| (t.id.clone(), t.size())).collect();
        tiles[1].1 = (2, 2); // music grows a row: the to-do under it moves down
        let placed = place(&tiles, &stored(&owner()), 6);
        assert_eq!(at(&placed, "music"), (2, 0, 2, 2));
        assert_eq!(at(&placed, "todo"), (2, 2, 2, 2));
        assert_eq!(at(&placed, "hn"), (0, 0, 2, 2));
        assert!(no_overlaps(&placed));
        // Growing past the right edge: clamped into the grid, still on its row.
        tiles[1].1 = (2, 1);
        tiles[2].1 = (3, 1);
        let placed = place(&tiles, &stored(&owner()), 6);
        assert_eq!(at(&placed, "sys"), (3, 0, 3, 1));
        assert!(no_overlaps(&placed));
    }

    #[test]
    fn a_kept_size_differs_from_the_asked_one_until_it_asks_again() {
        // Migrated from the old packer drawn shrunk to 2x1 while it asks for 3x2: it stays 2x1.
        let mut s = stored(&owner());
        s.get_mut("sys").unwrap().asked = (3, 2);
        let tiles: Vec<(String, Size)> = owner().iter().map(|t| (t.id.clone(), if t.id == "sys" { (3, 2) } else { t.size() })).collect();
        assert_eq!(place(&tiles, &s, 6), owner());
        assert_eq!(s["sys"].encode(), vec![4, 0, 2, 1, 3, 2]);
        assert_eq!(Cell::decode(&[4, 0, 2, 1, 3, 2]), Some(s["sys"]));
        assert_eq!(Cell::decode(&[0, 1, 2, 2]), Some(Cell { col: 0, row: 1, w: 2, h: 2, asked: (2, 2) }));
        assert_eq!(Cell::decode(&[9, 0, 9, 9]).map(|c| (c.col, c.w, c.h)), Some((5, 6, 3)));
        assert_eq!(Cell::decode(&[0, 1]), None);
    }

    #[test]
    fn narrower_grids_clamp_and_push_only_what_no_longer_fits() {
        let tiles: Vec<(String, Size)> = owner().iter().map(|t| (t.id.clone(), t.size())).collect();
        let placed = place(&tiles, &stored(&owner()), 4);
        // Hacker News, music and the to-do fit 4 columns and stay; system is clamped onto music's row
        // and pushed under it.
        assert_eq!(at(&placed, "hn"), (0, 0, 2, 2));
        assert_eq!(at(&placed, "music"), (2, 0, 2, 1));
        assert_eq!(at(&placed, "todo"), (2, 1, 2, 2));
        assert_eq!(at(&placed, "sys"), (2, 3, 2, 1));
        assert!(no_overlaps(&placed));
        // A 6-wide tile narrows to the grid.
        let wide = place(&[("w".into(), (6, 1))], &HashMap::new(), 4);
        assert_eq!(at(&wide, "w"), (0, 0, 4, 1));
    }

    #[test]
    fn migration_keeps_what_the_old_packer_drew() {
        // The order-based pass drew these; stored as cells, the free layout draws exactly the same.
        let old: Vec<legacy::Tile> = ["hn:2x2", "music:2x1", "sys:2x1", "todo:2x2", "clock:1x1"]
            .iter()
            .map(|s| {
                let (id, size) = s.split_once(':').unwrap();
                legacy::Tile::new(id, parse_size(size).unwrap())
            })
            .collect();
        let drawn = legacy::arrange(&old, 6, 4);
        let s: HashMap<String, Cell> = drawn.iter().zip(&old).map(|(p, t)| (p.id.clone(), Cell::of(p, t.size))).collect();
        let tiles: Vec<(String, Size)> = old.iter().map(|t| (t.id.clone(), t.size)).collect();
        assert_eq!(place(&tiles, &s, 6), drawn);
    }

    #[test]
    fn swap_exchanges_corners_and_pushes_what_they_cover() {
        let after = swap(&owner(), "sys", "hn", 6);
        assert_eq!((at(&after, "sys"), at(&after, "hn")), ((0, 0, 2, 1), (4, 0, 2, 2)));
        assert!(no_overlaps(&after));
        let after = swap(&owner(), "music", "todo", 6);
        // Stacked: the to-do goes up, music lands under it.
        assert_eq!((at(&after, "music"), at(&after, "todo")), ((2, 2, 2, 1), (2, 0, 2, 2)));
        assert!(no_overlaps(&after));
    }

    #[test]
    fn snapping_takes_the_nearest_cell_and_holds_at_the_boundary() {
        assert_eq!(snap(2.3, None, 1, 6), 2);
        assert_eq!(snap(2.6, None, 1, 6), 3);
        // From 2, the half-cell boundary at 2.5 is not enough: it takes 2.65.
        assert_eq!(snap(2.55, Some(2), 1, 6), 2);
        assert_eq!(snap(2.64, Some(2), 1, 6), 2);
        assert_eq!(snap(2.66, Some(2), 1, 6), 3);
        // And back: 3 holds down to 2.35.
        assert_eq!(snap(2.45, Some(3), 1, 6), 3);
        assert_eq!(snap(2.34, Some(3), 1, 6), 2);
        // A fast drag jumps several cells at once; the range clamps.
        assert_eq!(snap(5.2, Some(2), 1, 6), 5);
        assert_eq!(snap(9.0, Some(2), 1, 6), 6);
        assert_eq!(snap(-1.0, None, 1, 3), 1);
        assert_eq!(snap(0.4, Some(4), 0, 4), 0);
    }

    #[test]
    fn a_resize_keeps_the_corner_and_pushes_down() {
        let after = resize(&owner(), "music", (2, 2), 6);
        assert_eq!((at(&after, "music"), at(&after, "todo")), ((2, 0, 2, 2), (2, 2, 2, 2)));
        assert_eq!(after.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["hn", "music", "sys", "todo"]);
        let after = resize(&owner(), "sys", (4, 1), 6);
        assert_eq!(at(&after, "sys"), (2, 0, 4, 1));
        assert!(no_overlaps(&after));
    }

    #[test]
    fn insert_pushes_down() {
        let after = insert(&owner(), p("new", 0, 0, 6, 1), 6);
        assert_eq!(at(&after, "new"), (0, 0, 6, 1));
        assert_eq!((at(&after, "hn").1, at(&after, "music").1, at(&after, "sys").1, at(&after, "todo").1), (1, 1, 1, 2));
        assert!(no_overlaps(&after));
        assert_eq!(after.last().unwrap().id, "new");
    }

    #[test]
    fn map_draws_letters_fold_and_legend() {
        let m = map(&owner(), 6, 2);
        assert!(m.starts_with("Desktop map (6 columns, cells [col, row] from the top-left, 2 rows fit the screen, 2 cells free on it)"), "{m}");
        assert!(m.contains("AABBCC\nAADD..\n~~ fold"), "{m}");
        assert!(m.contains("D todo 2x2 at [2, 1]"), "{m}");
        assert!(map(&[], 6, 4).contains("(empty)"));
    }
}
