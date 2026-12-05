//! Geometry with no drawing: the squarified treemap (Bruls, Huizing and van Wijk) and the rings of
//! the sunburst. Rects are (x, y, w, h) in any unit; the view maps them to pixels.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }

    /// Shrunk by `d` on every side (never below nothing).
    pub fn inset(&self, d: f32) -> Rect {
        let dx = d.min(self.w / 2.0);
        let dy = d.min(self.h / 2.0);
        Rect::new(self.x + dx, self.y + dy, self.w - 2.0 * dx, self.h - 2.0 * dy)
    }

    /// The part of the rect below a strip of `h` at its top.
    pub fn below(&self, h: f32) -> Rect {
        let h = h.min(self.h);
        Rect::new(self.x, self.y + h, self.w, self.h - h)
    }

    /// This rect seen through a camera: `from` (in the same space) is stretched to fill `to`.
    pub fn through(&self, from: Rect, to: Rect) -> Rect {
        let sx = to.w / from.w.max(1e-6);
        let sy = to.h / from.h.max(1e-6);
        Rect::new(to.x + (self.x - from.x) * sx, to.y + (self.y - from.y) * sy, self.w * sx, self.h * sy)
    }

    pub fn lerp(a: Rect, b: Rect, t: f32) -> Rect {
        let m = |p: f32, q: f32| p + (q - p) * t;
        Rect::new(m(a.x, b.x), m(a.y, b.y), m(a.w, b.w), m(a.h, b.h))
    }
}

/// The worst aspect ratio of a row of `areas` laid along a side of length `side`.
fn worst(row: &[f64], side: f64) -> f64 {
    let sum: f64 = row.iter().sum();
    if sum <= 0.0 || side <= 0.0 {
        return f64::INFINITY;
    }
    let (min, max) = row.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), &a| (lo.min(a), hi.max(a)));
    let s2 = side * side;
    let sum2 = sum * sum;
    (s2 * max / sum2).max(sum2 / (s2 * min.max(1e-12)))
}

/// A rect from its edges, each rounded to f32 once, so neighbours share an edge exactly.
fn edges(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
    let (x0, y0, x1, y1) = (x0 as f32, y0 as f32, x1 as f32, y1 as f32);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Lays out `sizes` (largest first for the best shapes; any order works) in `r`. Each rect's area is
/// its share of the total; zero sizes get empty rects. The rects tile `r` without overlap.
pub fn squarify(sizes: &[u64], r: Rect) -> Vec<Rect> {
    let mut out = vec![Rect::new(r.x, r.y, 0.0, 0.0); sizes.len()];
    let total: f64 = sizes.iter().map(|s| *s as f64).sum();
    if total <= 0.0 || r.area() <= 0.0 {
        return out;
    }
    let scale = r.area() as f64 / total;
    // Indices of the non-zero sizes, in the order given.
    let items: Vec<(usize, f64)> = sizes.iter().enumerate().filter(|(_, s)| **s > 0).map(|(i, s)| (i, *s as f64 * scale)).collect();
    let (mut x, mut y, mut w, mut h) = (r.x as f64, r.y as f64, r.w as f64, r.h as f64);
    let mut start = 0;
    while start < items.len() {
        let side = w.min(h);
        let mut end = start + 1;
        let mut row: Vec<f64> = vec![items[start].1];
        while end < items.len() {
            let mut next = row.clone();
            next.push(items[end].1);
            if worst(&next, side) > worst(&row, side) {
                break;
            }
            row = next;
            end += 1;
        }
        let sum: f64 = row.iter().sum();
        let last = end == items.len();
        if w >= h {
            // A column at the left, as wide as the row's area over the height.
            let cw = if last { w } else { sum / h };
            let mut cy = y;
            for (k, (i, a)) in items[start..end].iter().enumerate() {
                let ch = if k + 1 == end - start { y + h - cy } else { a / cw };
                out[*i] = edges(x, cy, x + cw, cy + ch);
                cy += ch;
            }
            x += cw;
            w -= cw;
        } else {
            let rh = if last { h } else { sum / w };
            let mut cx = x;
            for (k, (i, a)) in items[start..end].iter().enumerate() {
                let cw = if k + 1 == end - start { x + w - cx } else { a / rh };
                out[*i] = edges(cx, y, cx + cw, y + rh);
                cx += cw;
            }
            y += rh;
            h -= rh;
        }
        start = end;
    }
    out
}

/// One arc of the sunburst: a ring from `r0` to `r1` (0..1 of the radius), angles in turns (0..1,
/// clockwise from the top).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arc {
    pub r0: f32,
    pub r1: f32,
    pub a0: f32,
    pub a1: f32,
}

impl Arc {
    pub fn contains(&self, radius: f32, turn: f32) -> bool {
        radius >= self.r0 && radius < self.r1 && turn >= self.a0 && turn < self.a1
    }
}

/// Splits the turn range [a0, a1) among `sizes` in proportion.
pub fn split(sizes: &[u64], a0: f32, a1: f32) -> Vec<(f32, f32)> {
    let total: f64 = sizes.iter().map(|s| *s as f64).sum();
    let mut at = a0 as f64;
    sizes
        .iter()
        .map(|s| {
            let span = if total > 0.0 { (a1 - a0) as f64 * *s as f64 / total } else { 0.0 };
            let r = (at as f32, (at + span) as f32);
            at += span;
            r
        })
        .collect()
}

/// The polar position of (x, y) around a centre: (radius over `radius`, turn clockwise from the top).
pub fn polar(x: f32, y: f32, cx: f32, cy: f32, radius: f32) -> (f32, f32) {
    let (dx, dy) = (x - cx, y - cy);
    let r = (dx * dx + dy * dy).sqrt() / radius.max(1e-6);
    let mut turn = dx.atan2(-dy) / std::f32::consts::TAU;
    if turn < 0.0 {
        turn += 1.0;
    }
    (r, turn)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: &Rect, b: &Rect) -> f32 {
        let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
        let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
        w.max(0.0) * h.max(0.0)
    }

    fn check(sizes: &[u64], r: Rect) {
        let rects = squarify(sizes, r);
        let total: f64 = sizes.iter().map(|s| *s as f64).sum();
        for (i, (s, q)) in sizes.iter().zip(&rects).enumerate() {
            let want = *s as f64 / total * r.area() as f64;
            assert!((q.area() as f64 - want).abs() <= want * 1e-3 + 1e-2, "rect {i}: area {} for {want}", q.area());
            assert!(q.x >= r.x - 1e-3 && q.y >= r.y - 1e-3 && q.x + q.w <= r.x + r.w + 1e-2 && q.y + q.h <= r.y + r.h + 1e-2, "rect {i} {q:?} inside {r:?}");
        }
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                assert!(overlap(&rects[i], &rects[j]) < 0.05, "{i} and {j} overlap: {:?} {:?}", rects[i], rects[j]);
            }
        }
        let covered: f32 = rects.iter().map(Rect::area).sum();
        assert!((covered - r.area()).abs() < r.area() * 1e-3, "the rects fill the area");
    }

    #[test]
    fn areas_are_proportional_and_nothing_overlaps() {
        check(&[6, 6, 4, 3, 2, 2, 1], Rect::new(0.0, 0.0, 6.0, 4.0));
        check(&[500, 250, 125, 60, 30, 15, 8, 4, 2, 1], Rect::new(10.0, 20.0, 900.0, 300.0));
        check(&[1], Rect::new(0.0, 0.0, 50.0, 80.0));
        check(&[7, 7, 7, 7, 7, 7, 7, 7, 7], Rect::new(0.0, 0.0, 120.0, 900.0));
        let many: Vec<u64> = (1..400u64).rev().map(|i| i * i).collect();
        check(&many, Rect::new(0.0, 0.0, 1600.0, 1000.0));
    }

    #[test]
    fn shapes_are_squarish() {
        let rects = squarify(&[6, 6, 4, 3, 2, 2, 1], Rect::new(0.0, 0.0, 6.0, 4.0));
        for r in &rects {
            let ratio = (r.w / r.h).max(r.h / r.w);
            assert!(ratio < 3.0, "{r:?}");
        }
    }

    #[test]
    fn zero_sizes_get_empty_rects() {
        let rects = squarify(&[5, 0, 5], Rect::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(rects[1].area(), 0.0);
        assert!((rects[0].area() - 50.0).abs() < 1e-3 && (rects[2].area() - 50.0).abs() < 1e-3);
        assert!(squarify(&[0, 0], Rect::new(0.0, 0.0, 1.0, 1.0)).iter().all(|r| r.area() == 0.0));
    }

    #[test]
    fn camera_maps_a_rect_onto_another() {
        let from = Rect::new(10.0, 10.0, 20.0, 10.0);
        let to = Rect::new(0.0, 0.0, 200.0, 100.0);
        assert_eq!(from.through(from, to), to);
        let inner = Rect::new(20.0, 15.0, 5.0, 5.0);
        assert_eq!(inner.through(from, to), Rect::new(100.0, 50.0, 50.0, 50.0));
    }

    #[test]
    fn arcs_split_in_proportion_and_polar_reads_clockwise_from_the_top() {
        let s = split(&[1, 3], 0.0, 1.0);
        assert!((s[0].1 - 0.25).abs() < 1e-6 && (s[1].1 - 1.0).abs() < 1e-6);
        let (r, t) = polar(10.0, 0.0, 0.0, 0.0, 10.0);
        assert!((r - 1.0).abs() < 1e-6 && (t - 0.25).abs() < 1e-6, "right is a quarter turn");
        let (_, t) = polar(0.0, -5.0, 0.0, 0.0, 10.0);
        assert!(t.abs() < 1e-6, "up is zero");
    }
}
