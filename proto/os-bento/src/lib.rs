//! The desktop's bento layout, one deterministic pass shared by the shell (which draws it) and os-mcp
//! (which shows it to the agent as a map). Tiles keep the desktop order; the pass
//! - fits tiles wider than the grid (a workspace's narrow tile column) to it: they narrow and lose rows in
//!   proportion, as far as their content allows (`fitted`),
//! - places tiles the user dropped somewhere (edit mode) on that cell first,
//! - shrinks tiles down their size ladder when the desktop would not fit one screen, one step at a time:
//!   lowest priority and least shrunk first, the step that packs best, the least recently updated tile;
//!   never the hero (the most important, then largest tile), the tile written last nor a size the user
//!   set, and only when shrinking can make it fit (a desktop that scrolls anyway keeps its sizes),
//! - packs the rest densely, the hero first and then in order (each tile in the first free cell where it
//!   fits), or largest first when that does not fit one screen,
//! - closes the holes that remain: a shrunk tile takes back a step, or a tile widens by one column.
//! `place_new` picks where a new tile goes in the order: where it fits best, not always first.

/// Columns of the full desktop grid.
pub const COLS: u32 = 6;
/// Tallest tile, in rows.
pub const MAX_H: u32 = 3;

/// (columns, rows).
pub type Size = (u32, u32);

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub id: String,
    /// The size the agent designed, or the one the user set.
    pub size: Size,
    /// The user set the size by hand (edit mode, the tile menu, or arrange): never shrunk or widened.
    pub fixed: bool,
    /// The cell the user dropped the tile on in edit mode: it stays there.
    pub at: Option<(u32, u32)>,
    /// Smaller sizes the tile's content also fits, largest first (a prefix of `ladder(size)`).
    pub smaller: Vec<Size>,
    /// 1 notable (the hero candidates), 0 normal, -1 ambient (shrinks first).
    pub priority: i8,
    /// When the tile was last written (Unix seconds): among equals the least recent shrinks first.
    pub updated: u64,
}

impl Tile {
    pub fn new(id: &str, size: Size) -> Self {
        Self { id: id.to_string(), size, fixed: false, at: None, smaller: Vec::new(), priority: 0, updated: 0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub id: String,
    pub col: u32,
    pub row: u32,
    pub w: u32,
    pub h: u32,
}

impl Placed {
    pub fn size(&self) -> Size {
        (self.w, self.h)
    }

    fn bottom(&self) -> u32 {
        self.row + self.h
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

/// The size a tile is drawn at on a grid of `cols` columns, and the smaller sizes it can step down to there
/// (largest first, without repeats). A tile wider than the grid narrows to it and keeps its aspect: it asks
/// for the rows its width lost in proportion (a 3x2 or 4x2 on 2 columns asks for 2x1), the smallest of its
/// smaller sizes that is still that tall, so content that needs the height keeps it. A size the user set
/// only narrows.
pub fn fitted(t: &Tile, cols: u32) -> (Size, Vec<Size>) {
    let cols = cols.clamp(1, COLS);
    let fit = |(w, h): Size| (w.clamp(1, cols), h.clamp(1, MAX_H));
    let mut size = fit(t.size);
    let mut lower: Vec<Size> = t.smaller.iter().map(|s| fit(*s)).collect();
    if t.size.0 > cols && !t.fixed {
        let tall = ((t.size.1 * cols + t.size.0 / 2) / t.size.0).max(1);
        if let Some(at) = lower.iter().rposition(|s| s.1 >= tall) {
            size = lower[at];
            lower.drain(..=at);
        }
    }
    lower.dedup();
    lower.retain(|s| *s != size);
    (size, lower)
}

/// Every smaller size of a tile, largest first.
pub fn ladder(size: Size) -> Vec<Size> {
    std::iter::successors(step(size), |s| step(*s)).collect()
}

fn area((w, h): Size) -> u32 {
    w * h
}

/// Occupied cells, `cols` wide, growing downwards.
struct Grid {
    cols: u32,
    rows: Vec<[bool; COLS as usize]>,
}

impl Grid {
    fn new(cols: u32) -> Self {
        Self { cols, rows: Vec::new() }
    }

    fn free(&mut self, col: u32, row: u32, (w, h): Size) -> bool {
        if col + w > self.cols {
            return false;
        }
        while self.rows.len() < (row + h) as usize {
            self.rows.push([false; COLS as usize]);
        }
        (row..row + h).all(|r| (col..col + w).all(|c| !self.rows[r as usize][c as usize]))
    }

    fn take(&mut self, col: u32, row: u32, (w, h): Size) {
        for r in row..row + h {
            for c in col..col + w {
                self.rows[r as usize][c as usize] = true;
            }
        }
    }
}

/// Pinned tiles on their cells, then every other tile, in the order `seq` gives (indices into `tiles`), in
/// the first free cell where it fits. The result keeps the order of `tiles`.
fn pack(tiles: &[Tile], sizes: &[Size], cols: u32, seq: &[usize]) -> Vec<Placed> {
    let mut grid = Grid::new(cols);
    let mut cells: Vec<Option<(u32, u32)>> = vec![None; tiles.len()];
    for (i, t) in tiles.iter().enumerate() {
        if let Some((c, r)) = t.at {
            if grid.free(c, r, sizes[i]) {
                grid.take(c, r, sizes[i]);
                cells[i] = Some((c, r));
            }
        }
    }
    for &i in seq {
        if cells[i].is_some() {
            continue;
        }
        let size = sizes[i];
        let mut row = 0;
        cells[i] = loop {
            if let Some(c) = (0..=cols - size.0).find(|c| grid.free(*c, row, size)) {
                grid.take(c, row, size);
                break Some((c, row));
            }
            row += 1;
        };
    }
    tiles
        .iter()
        .zip(sizes)
        .zip(cells)
        .map(|((t, (w, h)), cell)| {
            let (col, row) = cell.unwrap_or((0, 0));
            Placed { id: t.id.clone(), col, row, w: *w, h: *h }
        })
        .collect()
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

/// Empty cells above the last used row's bottom edge.
pub fn holes(placed: &[Placed], cols: u32) -> u32 {
    empty_in(placed, cols, used_rows(placed))
}

/// Free cells on one screen of `rows` rows.
pub fn free_on_screen(placed: &[Placed], cols: u32, rows: u32) -> u32 {
    empty_in(placed, cols, rows)
}

/// The most important tile: highest priority, then largest, then first in order.
fn hero(tiles: &[Tile], sizes: &[Size]) -> Option<usize> {
    (0..tiles.len()).max_by_key(|&i| (tiles[i].priority, area(sizes[i]), std::cmp::Reverse(i)))
}

/// Packs in the order `lead` gives; when that takes more than `rows` rows (0: no limit), largest first if
/// that packs into fewer.
fn pack_within(tiles: &[Tile], sizes: &[Size], cols: u32, lead: &[usize], rows: u32) -> Vec<Placed> {
    let direct = pack(tiles, sizes, cols, lead);
    if rows == 0 || used_rows(&direct) <= rows {
        return direct;
    }
    let mut largest = lead.to_vec();
    largest.sort_by_key(|&i| std::cmp::Reverse(area(sizes[i])));
    let largest = pack(tiles, sizes, cols, &largest);
    if used_rows(&largest) < used_rows(&direct) {
        largest
    } else {
        direct
    }
}

/// Lays the tiles out on a grid of `cols` columns where `rows` rows fit the screen (0: unknown, never
/// shrink). The result is in the order of `tiles`.
pub fn arrange(tiles: &[Tile], cols: u32, rows: u32) -> Vec<Placed> {
    let cols = cols.clamp(1, COLS);
    let (asked, lower): (Vec<Size>, Vec<Vec<Size>>) = tiles.iter().map(|t| fitted(t, cols)).unzip();
    let mut sizes = asked.clone();
    // Kept at their size: the hero, the tile written last (what the user just asked for) and sizes the user set.
    let hero = hero(tiles, &sizes);
    // The hero leads, then the desktop order; when that does not fit one screen, largest first if it packs
    // into fewer rows.
    let lead: Vec<usize> = hero.into_iter().chain((0..tiles.len()).filter(|&i| Some(i) != hero)).collect();
    let packed = |sizes: &[Size]| pack_within(tiles, sizes, cols, &lead, rows);
    let newest = tiles.iter().map(|t| t.updated).max().filter(|&u| u > 0 && tiles.iter().filter(|t| t.updated == u).count() == 1);
    let shrinkable = |i: usize| Some(i) != hero && Some(tiles[i].updated) != newest && !tiles[i].fixed;
    let mut steps = vec![0usize; tiles.len()];
    if rows > 0 && used_rows(&packed(&sizes)) > rows {
        let floor: Vec<Size> = (0..tiles.len()).map(|i| if shrinkable(i) { lower[i].last().copied().unwrap_or(sizes[i]) } else { sizes[i] }).collect();
        if used_rows(&packed(&floor)) <= rows {
            // One step at a time, among the lowest priority and least shrunk tiles: the step that packs
            // best, then the least recently updated tile, then the largest.
            while used_rows(&packed(&sizes)) > rows {
                let candidates: Vec<usize> = (0..tiles.len()).filter(|&i| shrinkable(i) && steps[i] < lower[i].len()).collect();
                let Some(tier) = candidates.iter().map(|&i| (std::cmp::Reverse(tiles[i].priority), std::cmp::Reverse(steps[i]))).max() else { break };
                let pick = candidates
                    .into_iter()
                    .filter(|&i| (std::cmp::Reverse(tiles[i].priority), std::cmp::Reverse(steps[i])) == tier)
                    .min_by_key(|&i| {
                        let mut trial = sizes.clone();
                        trial[i] = lower[i][steps[i]];
                        let p = packed(&trial);
                        (used_rows(&p), holes(&p, cols), tiles[i].updated, std::cmp::Reverse(area(sizes[i])), std::cmp::Reverse(i))
                    });
                let Some(i) = pick else { break };
                sizes[i] = lower[i][steps[i]];
                steps[i] += 1;
            }
        }
    }
    let mut placed = packed(&sizes);
    // Close holes: a shrunk tile takes back a step, else a tile widens by one column (narrowest first);
    // kept only when it leaves fewer holes in no more rows.
    let shrunk = sizes.clone();
    loop {
        let (now_holes, now_rows) = (holes(&placed, cols), used_rows(&placed));
        if now_holes == 0 {
            break;
        }
        let back = (0..tiles.len()).filter(|&i| steps[i] > 0 && sizes[i] == shrunk[i]).map(|i| {
            let s = if steps[i] == 1 { asked[i] } else { lower[i][steps[i] - 2] };
            (i, s)
        });
        let mut wide: Vec<usize> = (0..tiles.len()).filter(|&i| !tiles[i].fixed && sizes[i].0 < cols.min(shrunk[i].0 + 1)).collect();
        wide.sort_by_key(|&i| (sizes[i].0, i));
        let better = back.chain(wide.into_iter().map(|i| (i, (sizes[i].0 + 1, sizes[i].1)))).find_map(|(i, s)| {
            let mut trial = sizes.clone();
            trial[i] = s;
            let p = packed(&trial);
            (holes(&p, cols) < now_holes && used_rows(&p) <= now_rows).then_some((trial, p))
        });
        let Some((trial, p)) = better else { break };
        sizes = trial;
        placed = p;
    }
    placed
}

/// Units per grid row in a docked column: a tile drawn whole takes two per row, a card one.
pub const UNITS: u32 = 2;
/// Id of the "+N more" stack in a docked column.
pub const STACK: &str = "~more";

/// How a tile shows in a docked column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// Its spec (or the variant for its size).
    Full,
    /// Its title and one line: the most important value of its content.
    Card,
}

/// A workspace's tiles docked in its tile column while windows take the rest of the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Docked {
    /// The tiles drawn, in the order given (rows and heights in units, `UNITS` per grid row), and their form.
    pub placed: Vec<(Placed, Form)>,
    /// Tiles that do not fit even as small cards, in order: the "+N more" stack holds them.
    pub stacked: Vec<String>,
    /// Where the stack is drawn (id `STACK`), when tiles are stacked.
    pub stack: Option<Placed>,
}

/// Fits tiles into a docked column of `cols` columns and `rows` grid rows so that all of them show on its
/// one screen, nothing scrolls and nothing is cut: tiles first step down to the smaller sizes their content
/// fits or has a variant for (lower priority, then later in the order, first), then become cards (title and
/// one line, half a row tall), first column-wide and then one column wide, and only when even that does not
/// fit, the least important wait in a "+N more" stack at the end. What is left over is handed back: the most
/// important tiles take back their larger forms, and tiles widen into holes. `open`: the stack was opened;
/// its tiles follow as column-wide cards below the others (the column scrolls) and the stack, now closing, last.
/// `whole(tile, size)`: the tile's content shows whole at that size (as the column draws it), else it never
/// shows there at that size. Sizes the user set and cells the user dropped tiles on belong to the full
/// desktop: pass tiles without them.
pub fn dock(tiles: &[Tile], cols: u32, rows: u32, open: bool, whole: impl Fn(&Tile, Size) -> bool) -> Docked {
    let cols = cols.clamp(1, COLS);
    let budget = rows.max(1) * UNITS;
    let n = tiles.len();
    let mut cards = vec![(cols.min(2), 1), (1, 1)];
    cards.dedup();
    let options: Vec<Vec<(Size, Form)>> = tiles
        .iter()
        .map(|t| {
            let (size, lower) = fitted(t, cols);
            std::iter::once(size)
                .chain(lower)
                .filter(|s| s.1 <= rows.max(1) && whole(t, *s))
                .map(|(w, h)| ((w, h * UNITS), Form::Full))
                .chain(cards.iter().map(|c| (*c, Form::Card)))
                .collect()
        })
        .collect();
    // The stack is a column-wide card after the tiles.
    let mut all: Vec<Tile> = tiles.to_vec();
    all.push(Tile::new(STACK, (cols, 1)));
    let mut level = vec![0usize; n];
    let mut kept = vec![true; n];
    let sizes = |level: &[usize]| -> Vec<Size> { (0..=n).map(|i| if i < n { options[i][level[i]].0 } else { (cols, 1) }).collect() };
    let seq = |kept: &[bool]| -> Vec<usize> {
        let stacked = kept.iter().any(|k| !k);
        (0..n).filter(|&i| kept[i]).chain(stacked.then_some(n)).collect()
    };
    // The tiles drawn (and the stack, when tiles wait in it), in that order.
    let packed = |sizes: &[Size], kept: &[bool]| {
        let lead = seq(kept);
        let some: Vec<Tile> = lead.iter().map(|&i| all[i].clone()).collect();
        let some_sizes: Vec<Size> = lead.iter().map(|&i| sizes[i]).collect();
        pack_within(&some, &some_sizes, cols, &(0..lead.len()).collect::<Vec<usize>>(), budget)
    };
    let fits = |sizes: &[Size], kept: &[bool]| used_rows(&packed(sizes, kept)) <= budget;
    // Step down, one tile and one step at a time: smaller whole sizes before any card, cards before smaller
    // cards; among those the lowest priority, a step that saves rows, the tile latest in the order (the top
    // of the column stays the richest).
    let phase = |i: usize, l: usize| match (options[i][l].1, options[i][l + 1].1) {
        (Form::Full, Form::Full) => 0,
        (Form::Full, Form::Card) => 1,
        _ => 2,
    };
    while !fits(&sizes(&level), &kept) {
        let now = used_rows(&packed(&sizes(&level), &kept));
        let pick = (0..n).filter(|&i| level[i] + 1 < options[i].len()).min_by_key(|&i| {
            let mut trial = level.clone();
            trial[i] += 1;
            let saves = used_rows(&packed(&sizes(&trial), &kept)) < now;
            (phase(i, level[i]), tiles[i].priority, !saves, std::cmp::Reverse(i))
        });
        match pick {
            Some(i) => level[i] += 1,
            None => break,
        }
    }
    // Still too many: the least important tiles, latest first, wait in the stack.
    let mut rank: Vec<usize> = (0..n).collect();
    rank.sort_by_key(|&i| (tiles[i].priority, std::cmp::Reverse(i)));
    let mut rank = rank.into_iter();
    while !fits(&sizes(&level), &kept) {
        let Some(i) = rank.next() else { break };
        kept[i] = false;
    }
    // Hand back what is left over: the most important tile first takes back a step while all still fit.
    let mut back: Vec<usize> = (0..n).collect();
    back.sort_by_key(|&i| (std::cmp::Reverse(tiles[i].priority), i));
    while let Some(i) = back.iter().copied().find(|&i| {
        kept[i] && level[i] > 0 && {
            let mut trial = level.clone();
            trial[i] -= 1;
            fits(&sizes(&trial), &kept)
        }
    }) {
        level[i] -= 1;
    }
    // Close holes: a tile narrower than the column widens by one when that leaves fewer holes in no more rows.
    let mut sized = sizes(&level);
    loop {
        let p = packed(&sized, &kept);
        let (now_holes, now_rows) = (holes(&p, cols), used_rows(&p));
        let wider = (0..n).filter(|&i| kept[i] && sized[i].0 < cols).find_map(|i| {
            let mut trial = sized.clone();
            trial[i].0 += 1;
            let q = packed(&trial, &kept);
            (holes(&q, cols) < now_holes && used_rows(&q) <= now_rows).then_some(trial)
        });
        match wider {
            Some(trial) => sized = trial,
            None => break,
        }
    }
    let stacked: Vec<String> = (0..n).filter(|&i| !kept[i]).map(|i| tiles[i].id.clone()).collect();
    let form = |i: usize| options[i][level[i]].1;
    if stacked.is_empty() {
        let placed = packed(&sized, &kept);
        return Docked { placed: placed.into_iter().enumerate().map(|(i, p)| (p, form(i))).collect(), stacked, stack: None };
    }
    let mut placed = packed(&sized, &kept);
    let mut stack = placed.pop();
    let mut drawn: Vec<(Placed, Form)> = (0..n).filter(|&i| kept[i]).zip(placed).map(|(i, p)| (p, form(i))).collect();
    if open {
        // The stacked tiles as column-wide cards below the others, then the stack.
        let mut row = used_rows(&drawn.iter().map(|(p, _)| p.clone()).collect::<Vec<Placed>>());
        for i in (0..n).filter(|&i| !kept[i]) {
            drawn.push((Placed { id: tiles[i].id.clone(), col: 0, row, w: cols, h: 1 }, Form::Card));
            row += 1;
        }
        stack = Some(Placed { id: STACK.into(), col: 0, row, w: cols, h: 1 });
        // Back in the order of `tiles`.
        drawn.sort_by_key(|(p, _)| tiles.iter().position(|t| t.id == p.id));
    }
    Docked { placed: drawn, stacked, stack }
}

/// Where a new tile goes in the order (an index into `tiles`): a new hero (larger than every tile) leads;
/// otherwise the place where it shows on the first screen, shrinks the fewest tiles, leaves the fewest holes
/// and rows, and moves the fewest tiles, the earliest such place.
pub fn place_new(tiles: &[Tile], new: &Tile, cols: u32, rows: u32) -> usize {
    let cols = cols.clamp(1, COLS);
    let fit = |t: &Tile| area(fitted(t, cols).0);
    if tiles.iter().all(|t| fit(new) > fit(t)) {
        return 0;
    }
    let before = arrange(tiles, cols, rows);
    let score = |at: usize| {
        let mut all = tiles.to_vec();
        all.insert(at, new.clone());
        let placed = arrange(&all, cols, rows);
        let shown = placed.iter().find(|p| p.id == new.id).map_or(false, |p| rows == 0 || p.bottom() <= rows);
        let shrunk = placed.iter().zip(&all).filter(|(p, t)| area(p.size()) < fit(t)).count();
        let moved = before.iter().filter(|b| placed.iter().find(|p| p.id == b.id) != Some(*b)).count();
        (!shown, shrunk, holes(&placed, cols), used_rows(&placed), moved, at)
    };
    (0..=tiles.len()).min_by_key(|&at| score(at)).unwrap_or(0)
}

/// The layout as a small map for the agent: one letter per tile, `.` for a free cell, a fold line where
/// the screen ends, and a legend with each tile's size and why it differs from the one it asked for.
pub fn map(tiles: &[Tile], placed: &[Placed], cols: u32, rows: u32) -> String {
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
        let mut item = format!("{mark} {} {}", p.id, size_text(p.size()));
        if let Some(t) = tiles.iter().find(|t| t.id == p.id) {
            let asked = fitted(t, cols).0;
            if area(p.size()) < area(asked) {
                item.push_str(&format!(" (shrunk from {})", size_text(t.size)));
            } else if p.size() != asked {
                item.push_str(&format!(" (widened from {})", size_text(t.size)));
            } else if asked != t.size {
                item.push_str(&format!(" (fitted to {cols} columns from {})", size_text(t.size)));
            }
            if t.fixed {
                item.push_str(" (size set by the user)");
            }
            if t.at.is_some() {
                item.push_str(" (placed by the user)");
            }
        }
        legend.push(item);
    }
    let screen = if rows > 0 { format!("{rows} rows fit the screen, {} cells free on it", free_on_screen(placed, cols, rows)) } else { "screen size unknown".into() };
    let mut out = format!("Desktop map ({cols} columns, {screen}):\n");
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

    fn t(id: &str, w: u32, h: u32) -> Tile {
        let mut t = Tile::new(id, (w, h));
        t.smaller = ladder((w, h));
        t
    }

    fn at<'a>(p: &'a [Placed], id: &str) -> &'a Placed {
        p.iter().find(|p| p.id == id).unwrap()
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
    fn widens_into_holes_evenly() {
        let tiles = [t("a", 2, 1), t("b", 2, 1)];
        let p = arrange(&tiles, 6, 4);
        assert_eq!((at(&p, "a").w, at(&p, "b").w), (3, 3));
        assert_eq!(holes(&p, 6), 0);
        // A hero with two small tiles beside it: the small ones widen to close the right column.
        let tiles = [t("hero", 3, 2), t("x", 2, 1), t("y", 2, 1)];
        let p = arrange(&tiles, 6, 4);
        assert_eq!(holes(&p, 6), 0);
        assert_eq!((at(&p, "x").w, at(&p, "y").w), (3, 3));
    }

    #[test]
    fn shrinks_to_fit_one_screen_but_keeps_the_hero_and_user_sizes() {
        // 4 x 3x2 on 6x4 fit exactly; a fifth 3x2 does not.
        let mut tiles: Vec<Tile> = (0..5).map(|i| t(&format!("t{i}"), 3, 2)).collect();
        tiles[2].fixed = true;
        let p = arrange(&tiles, 6, 4);
        assert!(used_rows(&p) <= 4, "{p:?}");
        assert_eq!(at(&p, "t0").size(), (3, 2), "the hero keeps its size");
        assert_eq!(at(&p, "t2").size(), (3, 2), "the user's size stays");
        assert!(area(at(&p, "t3").size()) < 6 && area(at(&p, "t4").size()) < 6, "{}", map(&tiles, &p, 6, 4));
    }

    #[test]
    fn largest_first_packs_a_full_screen_without_shrinking() {
        // In this order the first-fit pass leaves the 3x2 tiles no room; largest first fills 6x4 exactly.
        let tiles = [t("odak", 2, 2), t("saat", 2, 1), t("sistem", 2, 1), t("todo", 2, 2), t("hava", 3, 2), t("pokemon", 3, 2)];
        let p = arrange(&tiles, 6, 4);
        assert!(p.iter().zip(&tiles).all(|(p, t)| p.size() == t.size), "{}", map(&tiles, &p, 6, 4));
        assert_eq!((used_rows(&p), holes(&p, 6)), (4, 0));
        assert_eq!(p.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["odak", "saat", "sistem", "todo", "hava", "pokemon"]);
    }

    #[test]
    fn older_tiles_shrink_before_the_new_one_and_one_step_each() {
        // Hero, three 2x2 tiles and a 3x2 just added: 22 cells of tiles plus 6 do not fit 6x4.
        let mut tiles = vec![t("hero", 3, 2), t("a", 2, 2), t("b", 2, 2), t("c", 2, 2), t("new", 3, 2)];
        for (i, t) in tiles.iter_mut().enumerate() {
            t.updated = 100 + i as u64;
        }
        let p = arrange(&tiles, 6, 4);
        assert!(used_rows(&p) <= 4, "{}", map(&tiles, &p, 6, 4));
        assert_eq!(at(&p, "new").size(), (3, 2), "{}", map(&tiles, &p, 6, 4));
        assert_eq!(at(&p, "hero").size(), (3, 2));
    }

    #[test]
    fn ambient_tiles_shrink_first() {
        let mut tiles: Vec<Tile> = (0..5).map(|i| t(&format!("t{i}"), 3, 2)).collect();
        tiles[1].priority = -1;
        let p = arrange(&tiles, 6, 4);
        assert!(area(at(&p, "t1").size()) < 6);
    }

    #[test]
    fn a_desktop_that_scrolls_anyway_keeps_its_sizes() {
        let tiles: Vec<Tile> = (0..20).map(|i| t(&format!("t{i}"), 3, 2)).collect();
        let p = arrange(&tiles, 6, 4);
        assert!(p.iter().all(|p| p.size() == (3, 2)));
    }

    #[test]
    fn pinned_tiles_stay_on_their_cell() {
        let mut tiles = vec![t("a", 2, 1), t("b", 2, 1), t("c", 2, 1)];
        tiles[2].at = Some((0, 0));
        tiles[2].fixed = true;
        let p = arrange(&tiles, 6, 4);
        assert_eq!((at(&p, "c").col, at(&p, "c").row), (0, 0));
    }

    #[test]
    fn new_tiles_fill_a_gap_and_a_new_hero_leads() {
        // A hero and one small tile leave room on the right: a new small tile goes there, nothing moves.
        let tiles = vec![t("hero", 3, 2), t("todo", 3, 1)];
        let i = place_new(&tiles, &t("new", 2, 1), 6, 4);
        let mut all = tiles.clone();
        all.insert(i, t("new", 2, 1));
        let p = arrange(&all, 6, 4);
        assert_eq!((at(&p, "hero").col, at(&p, "hero").row), (0, 0));
        assert_eq!(at(&p, "new").row, 1);
        assert_eq!(holes(&p, 6), 0);
        // Bigger than everything: first.
        assert_eq!(place_new(&tiles, &t("big", 4, 2), 6, 4), 0);
        assert_eq!(place_new(&[], &t("first", 2, 1), 6, 4), 0);
    }

    #[test]
    fn narrow_grids_keep_the_aspect_as_far_as_content_allows() {
        // On 2 columns a 3x2 or 4x2 that also shows at 2x1 asks for 2x1; on 1 column for 1x1.
        assert_eq!(fitted(&t("a", 3, 2), 2), ((2, 1), vec![]));
        assert_eq!(fitted(&t("a", 4, 2), 2), ((2, 1), vec![]));
        assert_eq!(fitted(&t("a", 3, 2), 1), ((1, 1), vec![]));
        assert_eq!(fitted(&t("a", 3, 3), 2), ((2, 2), vec![(2, 1)]));
        // Content that needs the height keeps it (2x2 is the smallest size it shows at).
        let mut tall = t("music", 3, 2);
        tall.smaller = vec![(2, 2)];
        assert_eq!(fitted(&tall, 2), ((2, 2), vec![]));
        // A size the user set only narrows; tiles that fit the grid are unchanged.
        let mut fixed = Tile::new("f", (3, 2));
        fixed.fixed = true;
        assert_eq!(fitted(&fixed, 2).0, (2, 2));
        assert_eq!(fitted(&t("a", 3, 2), 6), ((3, 2), vec![(2, 2), (2, 1)]));
        // Four wide tiles in a 2-column, 4-row region: one screen, no slabs.
        let tiles = [t("hn", 3, 2), t("music", 3, 2), t("keys", 4, 2), t("sys", 2, 1)];
        let p = arrange(&tiles, 2, 4);
        assert!(p.iter().all(|p| p.size() == (2, 1)), "{}", map(&tiles, &p, 2, 4));
        assert!(map(&tiles, &p, 2, 4).contains("fitted to 2 columns from 4x2"));
    }

    fn docked_rows(d: &Docked) -> u32 {
        let mut all: Vec<Placed> = d.placed.iter().map(|(p, _)| p.clone()).collect();
        all.extend(d.stack.clone());
        used_rows(&all)
    }

    fn form<'a>(d: &'a Docked, id: &str) -> (&'a Placed, Form) {
        d.placed.iter().find(|(p, _)| p.id == id).map(|(p, f)| (p, *f)).unwrap()
    }

    fn no_overlap(d: &Docked, cols: u32) {
        let mut all: Vec<Placed> = d.placed.iter().map(|(p, _)| p.clone()).collect();
        all.extend(d.stack.clone());
        let mut grid = Grid::new(cols);
        for p in &all {
            assert!(grid.free(p.col, p.row, p.size()), "{all:?}");
            grid.take(p.col, p.row, p.size());
        }
    }

    #[test]
    fn docked_tiles_that_fit_keep_their_fitted_size() {
        let tiles = [t("a", 2, 1), t("b", 2, 1)];
        let d = dock(&tiles, 2, 4, false, |_, _| true);
        assert_eq!(form(&d, "a"), (&Placed { id: "a".into(), col: 0, row: 0, w: 2, h: 2 }, Form::Full));
        assert_eq!(form(&d, "b").0.row, 2);
        assert!(d.stacked.is_empty() && d.stack.is_none());
    }

    #[test]
    fn the_owners_work_column_fits_without_scrolling() {
        // Work on 1920 px: a 2-column, 4-row column. Todo has a 2x1 form; music, Hacker News and system
        // only show whole at their own size.
        let mut todo = Tile::new("todo", (2, 2));
        todo.smaller = vec![(2, 1)];
        let mut music = Tile::new("music", (3, 2));
        music.smaller = vec![(2, 2)];
        music.priority = 1;
        let hn = Tile::new("hn", (3, 2));
        let mut system = Tile::new("system", (2, 1));
        system.priority = -1;
        let tiles = [todo, music, hn, system];
        let d = dock(&tiles, 2, 4, false, |_, _| true);
        assert!(docked_rows(&d) <= 4 * UNITS, "{d:?}");
        assert!(d.stacked.is_empty(), "{d:?}");
        no_overlap(&d, 2);
        // The notable tile stays whole; the ambient one is the first to become a card.
        assert_eq!(form(&d, "music").1, Form::Full, "{d:?}");
        assert_eq!(form(&d, "system").1, Form::Card, "{d:?}");
        // The column is filled: no holes above the last row used.
        let all: Vec<Placed> = d.placed.iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(holes(&all, 2), 0, "{d:?}");
    }

    #[test]
    fn a_tile_whose_content_does_not_fit_the_column_is_a_card() {
        // Narrowed to one column, the system tile's three metrics no longer fit: never drawn cut, a card.
        let tiles = [Tile::new("todo", (2, 1)), Tile::new("system", (2, 1))];
        let d = dock(&tiles, 1, 3, false, |t, _| t.id != "system");
        assert_eq!(form(&d, "system").1, Form::Card, "{d:?}");
        assert_eq!(form(&d, "todo").1, Form::Full, "{d:?}");
    }

    #[test]
    fn smaller_forms_come_before_cards() {
        // Two 2x2 tiles that also show at 2x1, and a 2x1: stepping both to 2x1 fits 2x3 without any card.
        let tiles = [t("a", 2, 2), t("b", 2, 2), Tile::new("c", (2, 1))];
        let d = dock(&tiles, 2, 3, false, |_, _| true);
        assert!(d.placed.iter().all(|(_, f)| *f == Form::Full), "{d:?}");
        assert!(docked_rows(&d) <= 3 * UNITS);
        // Without smaller forms the later, lower tiles become cards instead.
        let tiles = [Tile::new("a", (2, 2)), Tile::new("b", (2, 2)), Tile::new("c", (2, 1))];
        let d = dock(&tiles, 2, 3, false, |_, _| true);
        assert_eq!(form(&d, "a").1, Form::Full, "{d:?}");
        assert!(docked_rows(&d) <= 3 * UNITS);
        no_overlap(&d, 2);
    }

    #[test]
    fn too_many_tiles_wait_in_a_stack_that_opens() {
        let tiles: Vec<Tile> = (0..20).map(|i| Tile::new(&format!("t{i}"), (2, 2))).collect();
        let d = dock(&tiles, 2, 4, false, |_, _| true);
        assert!(docked_rows(&d) <= 4 * UNITS, "{d:?}");
        assert!(!d.stacked.is_empty() && d.stack.is_some());
        assert_eq!(d.placed.len() + d.stacked.len(), 20);
        assert!(d.placed.iter().all(|(_, f)| *f == Form::Card));
        // The first tiles stay; the latest wait.
        assert!(d.placed.iter().any(|(p, _)| p.id == "t0") && d.stacked.contains(&"t19".to_string()));
        no_overlap(&d, 2);
        let open = dock(&tiles, 2, 4, true, |_, _| true);
        assert_eq!(open.placed.len(), 20);
        assert_eq!(open.stack.as_ref().unwrap().row, docked_rows(&open) - 1, "the stack comes last");
        no_overlap(&open, 2);
        // What showed on the screen stays where it was.
        for (p, f) in &d.placed {
            assert_eq!(form(&open, &p.id), (p, *f));
        }
    }

    #[test]
    fn docking_never_overflows_the_column() {
        let shapes = [(1, 1), (2, 1), (2, 2), (3, 1), (3, 2), (1, 2), (4, 2), (6, 1), (3, 3)];
        for cols in 1..=3 {
            for rows in 1..=5 {
                for count in 0..=12 {
                    let tiles: Vec<Tile> = (0..count)
                        .map(|i| {
                            let (w, h) = shapes[(i * 7 + cols as usize + rows as usize) % shapes.len()];
                            let mut tile = if i % 2 == 0 { t(&format!("t{i}"), w, h) } else { Tile::new(&format!("t{i}"), (w, h)) };
                            tile.priority = (i % 3) as i8 - 1;
                            tile
                        })
                        .collect();
                    let d = dock(&tiles, cols, rows, false, |t, s| t.id.len() % 2 == 0 || s.1 < 2);
                    assert!(docked_rows(&d) <= rows * UNITS, "{cols}x{rows} {count}: {d:?}");
                    assert_eq!(d.placed.len() + d.stacked.len(), count);
                    assert_eq!(d.stack.is_some(), !d.stacked.is_empty());
                    no_overlap(&d, cols);
                }
            }
        }
    }

    #[test]
    fn map_draws_letters_fold_and_legend() {
        let tiles: Vec<Tile> = (0..5).map(|i| t(&format!("t{i}"), 3, 2)).collect();
        let p = arrange(&tiles, 6, 4);
        let m = map(&tiles, &p, 6, 4);
        assert!(m.starts_with("Desktop map (6 columns, 4 rows fit the screen"), "{m}");
        assert!(m.contains("AAA"), "{m}");
        assert!(m.contains("shrunk from 3x2"), "{m}");
        let m = map(&[], &[], 6, 4);
        assert!(m.contains("(empty)"));
    }
}
