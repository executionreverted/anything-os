//! The vault's link graph, laid out on a small dot grid for the graph tile: each note a lit dot, each
//! link a run of faint dots between them. The layout is a few hundred steps of a plain spring model,
//! seeded from the note names, so the same vault draws the same picture every time.
use std::collections::HashMap;

/// Notes drawn at most: the most linked, then the newest.
pub const NODES_MAX: usize = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    /// Vault-relative note paths.
    pub nodes: Vec<String>,
    /// Links between nodes (indexes, the smaller first, each once).
    pub edges: Vec<(usize, usize)>,
}

/// The graph of `notes` (vault-relative path and text), newest first: a link counts when its target
/// resolves (`find`) to another drawn note.
pub fn build(notes: &[(String, String)], find: impl Fn(&str) -> Option<String>) -> Graph {
    let mut raw: Vec<(usize, usize)> = Vec::new();
    let index: HashMap<&str, usize> = notes.iter().enumerate().map(|(i, (r, _))| (r.as_str(), i)).collect();
    for (i, (_, text)) in notes.iter().enumerate() {
        for t in crate::parse::links(text) {
            if let Some(j) = find(&t).and_then(|r| index.get(r.as_str()).copied()) {
                if i != j {
                    let e = (i.min(j), i.max(j));
                    if !raw.contains(&e) {
                        raw.push(e);
                    }
                }
            }
        }
    }
    let mut degree = vec![0usize; notes.len()];
    for (a, b) in &raw {
        degree[*a] += 1;
        degree[*b] += 1;
    }
    let mut order: Vec<usize> = (0..notes.len()).collect();
    // Most linked first; ties keep the newest-first order.
    order.sort_by(|a, b| degree[*b].cmp(&degree[*a]).then(a.cmp(b)));
    order.truncate(NODES_MAX);
    let keep: HashMap<usize, usize> = order.iter().enumerate().map(|(new, old)| (*old, new)).collect();
    let edges = raw.iter().filter_map(|(a, b)| Some((keep.get(a).copied()?, keep.get(b).copied()?))).map(|(a, b)| (a.min(b), a.max(b))).collect();
    Graph { nodes: order.iter().map(|i| notes[*i].0.clone()).collect(), edges }
}

fn seed(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Each node's cell on a `cols` × `rows` grid (distinct cells, a one-cell margin where there is room).
pub fn layout(g: &Graph, cols: usize, rows: usize) -> Vec<(usize, usize)> {
    let n = g.nodes.len();
    if n == 0 || cols == 0 || rows == 0 {
        return Vec::new();
    }
    let (w, h) = (cols as f32, rows as f32);
    let mut pos: Vec<(f32, f32)> = g
        .nodes
        .iter()
        .map(|r| {
            let s = seed(r);
            ((s & 0xffff) as f32 / 65535.0 * w, ((s >> 16) & 0xffff) as f32 / 65535.0 * h)
        })
        .collect();
    let k = ((w * h) / n as f32).sqrt().max(1.0);
    let mut temp = w.max(h) / 4.0;
    for _ in 0..240 {
        let mut disp = vec![(0.0f32, 0.0f32); n];
        for i in 0..n {
            for j in (i + 1)..n {
                let (dx, dy) = (pos[i].0 - pos[j].0, pos[i].1 - pos[j].1);
                let d = (dx * dx + dy * dy).sqrt().max(0.01);
                let f = k * k / d;
                disp[i].0 += dx / d * f;
                disp[i].1 += dy / d * f;
                disp[j].0 -= dx / d * f;
                disp[j].1 -= dy / d * f;
            }
        }
        for (a, b) in &g.edges {
            let (dx, dy) = (pos[*a].0 - pos[*b].0, pos[*a].1 - pos[*b].1);
            let d = (dx * dx + dy * dy).sqrt().max(0.01);
            let f = d * d / k;
            disp[*a].0 -= dx / d * f;
            disp[*a].1 -= dy / d * f;
            disp[*b].0 += dx / d * f;
            disp[*b].1 += dy / d * f;
        }
        for i in 0..n {
            // A pull to the middle keeps loose notes on the grid.
            disp[i].0 += (w / 2.0 - pos[i].0) * 0.05 * k;
            disp[i].1 += (h / 2.0 - pos[i].1) * 0.05 * k;
            let d = (disp[i].0 * disp[i].0 + disp[i].1 * disp[i].1).sqrt().max(0.01);
            let step = d.min(temp);
            pos[i].0 = (pos[i].0 + disp[i].0 / d * step).clamp(0.0, w - 1.0);
            pos[i].1 = (pos[i].1 + disp[i].1 / d * step).clamp(0.0, h - 1.0);
        }
        temp = (temp * 0.97).max(0.05);
    }
    // Fit the cloud to the grid, then give each node the nearest free cell.
    let (minx, maxx) = pos.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (miny, maxy) = pos.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
    let margin = |len: usize| if len >= 6 { 1.0 } else { 0.0 };
    let span = |lo: f32, hi: f32, len: usize| {
        let room = len as f32 - 1.0 - 2.0 * margin(len);
        move |v: f32| if hi - lo < 0.01 { (len as f32 - 1.0) / 2.0 } else { margin(len) + (v - lo) / (hi - lo) * room }
    };
    let (fx, fy) = (span(minx, maxx, cols), span(miny, maxy, rows));
    let mut taken = vec![false; cols * rows];
    let mut out = Vec::with_capacity(n);
    for p in &pos {
        let want = (fx(p.0).round() as i64, fy(p.1).round() as i64);
        let mut best: Option<(i64, usize, usize)> = None;
        for y in 0..rows {
            for x in 0..cols {
                if taken[y * cols + x] {
                    continue;
                }
                let d = (x as i64 - want.0).pow(2) + (y as i64 - want.1).pow(2);
                if best.map_or(true, |b| d < b.0) {
                    best = Some((d, x, y));
                }
            }
        }
        let Some((_, x, y)) = best else { break };
        taken[y * cols + x] = true;
        out.push((x, y));
    }
    out
}

/// The cells of a straight run of dots from `a` to `b`, without its ends (Bresenham).
pub fn line(a: (usize, usize), b: (usize, usize)) -> Vec<(usize, usize)> {
    let (mut x, mut y) = (a.0 as i64, a.1 as i64);
    let (x1, y1) = (b.0 as i64, b.1 as i64);
    let (dx, dy) = ((x1 - x).abs(), -(y1 - y).abs());
    let (sx, sy) = (if x < x1 { 1 } else { -1 }, if y < y1 { 1 } else { -1 });
    let mut err = dx + dy;
    let mut out = Vec::new();
    loop {
        if (x, y) != (a.0 as i64, a.1 as i64) && (x, y) != (x1, y1) {
            out.push((x as usize, y as usize));
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn links_become_edges_between_drawn_notes() {
        let n = notes(&[("A.md", "[[B]] [[C]] [[Nowhere]] [[A]]"), ("B.md", "[[A]]"), ("C.md", ""), ("Lone.md", "")]);
        let g = build(&n, |t| Some(format!("{t}.md")).filter(|r| n.iter().any(|x| &x.0 == r)));
        assert_eq!(g.nodes, vec!["A.md", "B.md", "C.md", "Lone.md"], "most linked first");
        assert_eq!(g.edges, vec![(0, 1), (0, 2)], "each link once, no self link");
    }

    #[test]
    fn the_layout_is_stable_and_every_node_has_its_own_cell() {
        let n: Vec<(String, String)> = (0..30).map(|i| (format!("N{i}.md"), format!("[[N{}]]", (i + 1) % 30))).collect();
        let g = build(&n, |t| Some(format!("{t}.md")));
        let a = layout(&g, 32, 16);
        assert_eq!(a, layout(&g, 32, 16), "same vault, same picture");
        assert_eq!(a.len(), 30);
        let mut cells = a.clone();
        cells.sort();
        cells.dedup();
        assert_eq!(cells.len(), 30);
        assert!(a.iter().all(|(x, y)| *x < 32 && *y < 16));
        assert_eq!(layout(&Graph { nodes: vec!["x".into()], edges: vec![] }, 8, 8).len(), 1);
    }

    #[test]
    fn lines_skip_their_ends() {
        assert_eq!(line((0, 0), (3, 0)), vec![(1, 0), (2, 0)]);
        assert_eq!(line((0, 0), (2, 2)), vec![(1, 1)]);
        assert!(line((4, 4), (5, 5)).is_empty());
    }
}
