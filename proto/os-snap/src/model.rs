//! The annotation model: what is drawn on a shot (in image pixels), the crop, and the history that
//! undo and redo walk. Pure data and math; render.rs draws it, the editor edits it.

/// A point in image pixels.
pub type Pt = (f32, f32);

/// A rect in whole image pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Px {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Px {
    pub fn new(x: u32, y: u32, w: u32, h: u32) -> Px {
        Px { x, y, w, h }
    }

    pub fn full(w: u32, h: u32) -> Px {
        Px::new(0, 0, w, h)
    }

    pub fn right(&self) -> u32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> u32 {
        self.y + self.h
    }

    /// The whole pixels two corners cover, inside `bounds` (the outer edges rounded outward). None when
    /// less than `min` pixels are left on either side.
    pub fn span(a: Pt, b: Pt, bounds: Px, min: u32) -> Option<Px> {
        let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
        let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
        let clamp_x = |v: f32| v.clamp(bounds.x as f32, bounds.right() as f32);
        let clamp_y = |v: f32| v.clamp(bounds.y as f32, bounds.bottom() as f32);
        let (x0, x1) = (clamp_x(x0.floor()) as u32, clamp_x(x1.ceil()) as u32);
        let (y0, y1) = (clamp_y(y0.floor()) as u32, clamp_y(y1.ceil()) as u32);
        (x1 >= x0 + min.max(1) && y1 >= y0 + min.max(1)).then(|| Px::new(x0, y0, x1 - x0, y1 - y0))
    }
}

/// The functional palette: the agent's blue, the action orange, the alert red and the ink.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ink {
    Action,
    Agent,
    Alert,
    Ink,
}

impl Ink {
    pub const ALL: [Ink; 4] = [Ink::Action, Ink::Agent, Ink::Alert, Ink::Ink];
}

#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    Arrow { from: Pt, to: Pt },
    Rect { a: Pt, b: Pt },
    Ellipse { a: Pt, b: Pt },
    Pen { points: Vec<Pt> },
    Text { at: Pt, text: String },
    Highlight { a: Pt, b: Pt },
    /// Redaction: the pixels under it are replaced by large blocks of their average.
    Pixelate { a: Pt, b: Pt },
    /// A numbered marker (1, 2, 3...) for a sequence of steps.
    Step { at: Pt, n: u32 },
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub shape: Shape,
    pub ink: Ink,
    /// Stroke width in image pixels (text and markers scale from it).
    pub width: f32,
}

impl Item {
    /// Too small to keep (a click instead of a drag): a box under 3 px, an arrow under 6 px, a single
    /// point of a pen, empty text.
    pub fn is_degenerate(&self) -> bool {
        let tiny = |a: Pt, b: Pt, min: f32| (a.0 - b.0).abs() < min && (a.1 - b.1).abs() < min;
        match &self.shape {
            Shape::Arrow { from, to } => tiny(*from, *to, 6.0),
            Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b } | Shape::Pixelate { a, b } => (a.0 - b.0).abs() < 3.0 || (a.1 - b.1).abs() < 3.0,
            Shape::Pen { points } => points.len() < 2,
            Shape::Text { text, .. } => text.trim().is_empty(),
            Shape::Step { .. } => false,
        }
    }
}

/// What is on the shot: the items in drawing order and the crop (None: the whole shot).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Doc {
    pub items: Vec<Item>,
    pub crop: Option<Px>,
}

impl Doc {
    /// The part of a `w`×`h` shot that is kept.
    pub fn visible(&self, w: u32, h: u32) -> Px {
        self.crop.unwrap_or(Px::full(w, h))
    }

    /// The next step marker's number: one past the highest so far.
    pub fn next_step(&self) -> u32 {
        self.items.iter().filter_map(|i| if let Shape::Step { n, .. } = i.shape { Some(n) } else { None }).max().unwrap_or(0) + 1
    }

    /// The redacted rects, in drawing order, in whole pixels inside a `w`×`h` shot.
    pub fn pixelated(&self, w: u32, h: u32) -> Vec<Px> {
        self.items
            .iter()
            .filter_map(|i| match i.shape {
                Shape::Pixelate { a, b } => Px::span(a, b, Px::full(w, h), 1),
                _ => None,
            })
            .collect()
    }

    /// A crop dragged from `a` to `b` over what is visible now (a crop inside a crop): None when it is
    /// too small (under 8 px) to keep.
    pub fn crop_to(&self, a: Pt, b: Pt, w: u32, h: u32) -> Option<Px> {
        Px::span(a, b, self.visible(w, h), 8)
    }
}

/// The edits, undoable: every change pushes the state before it.
pub struct History {
    past: Vec<Doc>,
    now: Doc,
    future: Vec<Doc>,
}

/// The most undo steps kept.
const DEPTH: usize = 200;

impl History {
    pub fn new() -> Self {
        History { past: Vec::new(), now: Doc::default(), future: Vec::new() }
    }

    pub fn doc(&self) -> &Doc {
        &self.now
    }

    /// One undoable change.
    pub fn change(&mut self, f: impl FnOnce(&mut Doc)) {
        let before = self.now.clone();
        f(&mut self.now);
        if self.now == before {
            return;
        }
        self.past.push(before);
        if self.past.len() > DEPTH {
            self.past.remove(0);
        }
        self.future.clear();
    }

    pub fn push(&mut self, item: Item) {
        if !item.is_degenerate() {
            self.change(|d| d.items.push(item));
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.past.pop() else { return false };
        self.future.push(std::mem::replace(&mut self.now, prev));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.future.pop() else { return false };
        self.past.push(std::mem::replace(&mut self.now, next));
        true
    }
}

/// The stroke width for a shot of this size: about 1/320 of its long side, 3 to 12 px.
pub fn stroke_for(w: u32, h: u32) -> f32 {
    (w.max(h) as f32 / 320.0).clamp(3.0, 12.0).round()
}

/// Text size for a stroke width (px).
pub fn text_size(width: f32) -> f32 {
    (width * 5.5).max(16.0)
}

/// A step marker's radius for a stroke width (px).
pub fn step_radius(width: f32) -> f32 {
    text_size(width) * 0.72
}

/// The redaction's block size for a shot: about 1/90 of its long side, at least 10 px, so text under
/// it cannot be read back.
pub fn block_for(w: u32, h: u32) -> u32 {
    (w.max(h) / 90).max(10)
}

/// Replaces `r` (clipped to the image) by blocks of `block`×`block` pixels, each the average of what
/// it covers. The blocks are aligned to the rect's corner. `rgba` is `w`×`h` RGBA.
pub fn pixelate(rgba: &mut [u8], w: u32, h: u32, r: Px, block: u32) {
    let block = block.max(1);
    let (x1, y1) = (r.right().min(w), r.bottom().min(h));
    let mut by = r.y;
    while by < y1 {
        let ey = (by + block).min(y1);
        let mut bx = r.x;
        while bx < x1 {
            let ex = (bx + block).min(x1);
            let mut sum = [0u64; 4];
            for y in by..ey {
                for x in bx..ex {
                    let i = ((y * w + x) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += rgba[i + c] as u64;
                    }
                }
            }
            let n = ((ey - by) * (ex - bx)) as u64;
            let avg = [0, 1, 2, 3].map(|c| ((sum[c] + n / 2) / n) as u8);
            for y in by..ey {
                for x in bx..ex {
                    let i = ((y * w + x) * 4) as usize;
                    rgba[i..i + 4].copy_from_slice(&avg);
                }
            }
            bx = ex;
        }
        by = ey;
    }
}

/// `rgba` (`w`×`h`) cut to `r`: a new buffer of `r.w`×`r.h`.
pub fn cut(rgba: &[u8], w: u32, r: Px) -> Vec<u8> {
    let mut out = Vec::with_capacity((r.w * r.h * 4) as usize);
    for y in r.y..r.bottom() {
        let i = ((y * w + r.x) * 4) as usize;
        out.extend_from_slice(&rgba[i..i + (r.w * 4) as usize]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(a: Pt, b: Pt) -> Item {
        Item { shape: Shape::Rect { a, b }, ink: Ink::Action, width: 4.0 }
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let mut h = History::new();
        assert!(!h.can_undo() && !h.can_redo());
        h.push(rect((0.0, 0.0), (10.0, 10.0)));
        h.push(rect((5.0, 5.0), (20.0, 20.0)));
        assert_eq!(h.doc().items.len(), 2);
        assert!(h.undo());
        assert_eq!(h.doc().items.len(), 1);
        assert!(h.undo());
        assert!(h.doc().items.is_empty());
        assert!(!h.undo());
        assert!(h.redo());
        assert_eq!(h.doc().items.len(), 1);
        // A new change drops what could be redone.
        h.push(rect((1.0, 1.0), (9.0, 9.0)));
        assert!(!h.can_redo());
        assert_eq!(h.doc().items.len(), 2);
        assert_eq!(h.doc().items[1], rect((1.0, 1.0), (9.0, 9.0)));
    }

    #[test]
    fn crop_is_undoable_like_any_change() {
        let mut h = History::new();
        let c = h.doc().crop_to((10.0, 20.0), (110.0, 70.0), 400, 300);
        h.change(|d| d.crop = c);
        assert_eq!(h.doc().crop, Some(Px::new(10, 20, 100, 50)));
        h.undo();
        assert_eq!(h.doc().crop, None);
        h.redo();
        assert_eq!(h.doc().crop, Some(Px::new(10, 20, 100, 50)));
    }

    #[test]
    fn nothing_changed_is_not_a_step() {
        let mut h = History::new();
        h.change(|_| {});
        assert!(!h.can_undo());
        // A click (no drag) is not an item.
        h.push(rect((3.0, 3.0), (4.0, 4.0)));
        assert!(!h.can_undo());
    }

    #[test]
    fn history_is_bounded() {
        let mut h = History::new();
        for i in 0..(DEPTH + 30) {
            h.push(rect((0.0, 0.0), (10.0 + i as f32, 10.0)));
        }
        let mut n = 0;
        while h.undo() {
            n += 1;
        }
        assert_eq!(n, DEPTH);
        assert_eq!(h.doc().items.len(), 30);
    }

    #[test]
    fn crop_math() {
        let d = Doc::default();
        // Either corner first; fractions round outward.
        assert_eq!(d.crop_to((110.4, 70.2), (10.6, 20.9), 400, 300), Some(Px::new(10, 20, 101, 51)));
        // Clamped to the shot.
        assert_eq!(d.crop_to((-50.0, -5.0), (900.0, 40.0), 400, 300), Some(Px::new(0, 0, 400, 40)));
        // Too small.
        assert_eq!(d.crop_to((10.0, 10.0), (15.0, 100.0), 400, 300), None);
        // Outside the shot entirely.
        assert_eq!(d.crop_to((500.0, 10.0), (600.0, 100.0), 400, 300), None);
        // A crop inside a crop stays inside the first.
        let d = Doc { items: Vec::new(), crop: Some(Px::new(100, 100, 50, 50)) };
        assert_eq!(d.crop_to((0.0, 0.0), (130.0, 400.0), 400, 300), Some(Px::new(100, 100, 30, 50)));
        assert_eq!(d.visible(400, 300), Px::new(100, 100, 50, 50));
    }

    #[test]
    fn steps_count_on() {
        let mut d = Doc::default();
        assert_eq!(d.next_step(), 1);
        d.items.push(Item { shape: Shape::Step { at: (0.0, 0.0), n: 1 }, ink: Ink::Action, width: 4.0 });
        d.items.push(Item { shape: Shape::Step { at: (0.0, 0.0), n: 2 }, ink: Ink::Action, width: 4.0 });
        assert_eq!(d.next_step(), 3);
    }

    #[test]
    fn pixelate_averages_blocks_and_keeps_the_rest() {
        let (w, h) = (8u32, 6u32);
        // A gradient: every pixel differs.
        let mut img: Vec<u8> = (0..w * h).flat_map(|i| [(i * 5) as u8, (i * 3) as u8, 200, 255]).collect();
        let before = img.clone();
        let r = Px::new(2, 1, 4, 4);
        pixelate(&mut img, w, h, r, 2);
        let px = |img: &[u8], x: u32, y: u32| img[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize].to_vec();
        for y in 0..h {
            for x in 0..w {
                let inside = (2..6).contains(&x) && (1..5).contains(&y);
                if !inside {
                    assert_eq!(px(&img, x, y), px(&before, x, y), "outside changed at {x},{y}");
                }
            }
        }
        // Each 2×2 block is one colour: the average of its four pixels.
        for (bx, by) in [(2, 1), (4, 1), (2, 3), (4, 3)] {
            let block: Vec<Vec<u8>> = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(dx, dy)| px(&img, bx + dx, by + dy)).collect();
            assert!(block.iter().all(|p| *p == block[0]), "block {bx},{by} not uniform");
            let avg_r = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(dx, dy)| px(&before, bx + dx, by + dy)[0] as u32).sum::<u32>() as f32 / 4.0;
            assert!((block[0][0] as f32 - avg_r).abs() <= 0.5);
        }
    }

    #[test]
    fn pixelate_clips_to_the_image_and_ragged_edges() {
        let (w, h) = (5u32, 5u32);
        let mut img: Vec<u8> = (0..w * h).flat_map(|i| [i as u8 * 10, 0, 0, 255]).collect();
        // Runs past the image; a 3 px block leaves a 2 px ragged block at the edge.
        pixelate(&mut img, w, h, Px::new(0, 0, 9, 9), 3);
        let r = |x: u32, y: u32| img[((y * w + x) * 4) as usize];
        assert_eq!(r(0, 0), r(2, 2));
        assert_eq!(r(3, 0), r(4, 2));
        assert_ne!(r(0, 0), r(3, 0));
    }

    #[test]
    fn pixelated_rects_follow_the_items() {
        let mut d = Doc::default();
        d.items.push(Item { shape: Shape::Pixelate { a: (50.5, 10.0), b: (10.0, 30.2) }, ink: Ink::Ink, width: 4.0 });
        d.items.push(rect((0.0, 0.0), (5.0, 5.0)));
        assert_eq!(d.pixelated(40, 40), vec![Px::new(10, 10, 30, 21)]);
    }

    #[test]
    fn cut_takes_the_rect() {
        let img: Vec<u8> = (0..16u8).flat_map(|i| [i, i, i, 255]).collect();
        let out = cut(&img, 4, Px::new(1, 2, 2, 2));
        assert_eq!(out.chunks(4).map(|p| p[0]).collect::<Vec<_>>(), vec![9, 10, 13, 14]);
    }

    #[test]
    fn sizes_scale_with_the_shot() {
        assert_eq!(stroke_for(800, 600), 3.0);
        assert_eq!(stroke_for(1920, 1080), 6.0);
        assert_eq!(stroke_for(7680, 4320), 12.0);
        assert!(block_for(1920, 1080) >= 10);
    }
}
