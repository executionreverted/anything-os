//! The two pictures of the tree, painted on a canvas: the cushion-shaded treemap and the ring
//! (sunburst). Both are laid out here from the tree at rest (`map_cells`, `ring_arcs`) and drawn
//! through a camera that the zoom spring moves, so a zoom grows the clicked block (or arc) into the
//! whole view. Colours are one calm ramp between two palette tokens (the well and the secondary
//! ink); a kind is a step on it, never a hue. Orange (the action colour) marks only the hovered and
//! selected item.
use crate::kinds::Kind;
use crate::layout::{self, Arc, Rect};
use crate::scan::{Tree, DENIED, MOUNT};
use gpui::{fill, linear_color_stop, linear_gradient, outline, point, px, size, BorderStyle, Bounds, ContentMask, Hsla, PathBuilder, Pixels, Rgba, Window};
use os_ui::style;

/// Folder levels drawn inside one view of the treemap.
const MAP_DEPTH: u8 = 10;
/// A folder's name strip.
pub const HEAD: f32 = 16.0;
/// Cells drawn at most (the smallest are left out first: they are under a pixel anyway).
const MAX_CELLS: usize = 6000;
/// Rings of the sunburst around its centre.
pub const RINGS: usize = 4;
/// The hole in the middle (share of the radius), where the focus's size is printed.
pub const HOLE: f32 = 0.30;

/// Where on the ramp a kind sits (0 = the well, 1 = the secondary ink).
pub fn tone(k: Kind) -> f32 {
    match k {
        Kind::Video => 0.74,
        Kind::Package => 0.66,
        Kind::Archive => 0.58,
        Kind::Image => 0.50,
        Kind::Audio => 0.44,
        Kind::Document => 0.38,
        Kind::Code => 0.32,
        Kind::Cache => 0.26,
        Kind::Other => 0.18,
    }
}

pub fn ramp(t: f32) -> Rgba {
    style::blend(style::key(), style::muted(), t)
}

pub fn kind_color(k: Kind) -> Rgba {
    ramp(tone(k))
}

/// A folder's frame: the well, a little darker for each level down.
pub fn frame_color(depth: u8) -> Rgba {
    ramp(0.03 + 0.035 * depth.min(6) as f32)
}

/// A folder too small to open: its contents as one block, between the kinds.
pub const CLOSED: f32 = 0.40;

/// Ink that reads on a cell of the ramp: the body ink or the panel colour, whichever stands
/// further from the fill (the ramp runs the other way in the dark themes).
pub fn ink_on(t: f32) -> Rgba {
    let lum = |c: Rgba| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    let fill = lum(ramp(t));
    let (a, b) = (style::text(), style::tile());
    if (lum(a) - fill).abs() >= (lum(b) - fill).abs() {
        a
    } else {
        b
    }
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub id: u32,
    pub r: Rect,
    pub depth: u8,
    pub dir: bool,
    pub kind: Kind,
    /// A folder with its name strip (its children sit below it).
    pub head: bool,
    /// A folder drawn with its children inside.
    pub open: bool,
    pub flags: u8,
}

/// The treemap of `focus` in `area`: folders three levels down, each with a name strip when there is
/// room, children after their parent (so the last cell under a point is the deepest).
pub fn map_cells(tree: &Tree, focus: u32, area: Rect) -> Vec<Cell> {
    let mut out = Vec::new();
    fn rec(tree: &Tree, node: u32, area: Rect, depth: u8, out: &mut Vec<Cell>) {
        let kids: Vec<u32> = tree.children(node).into_iter().filter(|c| tree.get(*c).size > 0).collect();
        let sizes: Vec<u64> = kids.iter().map(|c| tree.get(*c).size).collect();
        let rects = layout::squarify(&sizes, area);
        for (k, r) in kids.into_iter().zip(rects) {
            if r.w < 1.0 || r.h < 1.0 || out.len() >= MAX_CELLS {
                continue;
            }
            let n = tree.get(k);
            let dir = n.is_dir();
            let open = dir && depth < MAP_DEPTH && r.w > 24.0 && r.h > 24.0 && n.first != crate::scan::NONE;
            let head = open && r.w > 64.0 && r.h > 40.0;
            out.push(Cell { id: k, r, depth, dir, kind: n.kind, head, open, flags: n.flags });
            if open {
                let inner = r.inset(2.0);
                let inner = if head { inner.below(HEAD) } else { inner };
                rec(tree, k, inner, depth + 1, out);
            }
        }
    }
    rec(tree, focus, area, 0, &mut out);
    out
}

/// The deepest cell under a point.
pub fn hit(cells: &[Cell], x: f32, y: f32) -> Option<&Cell> {
    cells.iter().rev().find(|c| c.r.contains(x, y))
}

fn bounds_of(origin: gpui::Point<Pixels>, r: Rect) -> Bounds<Pixels> {
    Bounds { origin: point(origin.x + px(r.x), origin.y + px(r.y)), size: size(px(r.w.max(0.0)), px(r.h.max(0.0))) }
}

/// Paints the treemap. `view` is the camera: the area the cells were laid out in (0,0,w,h) is drawn
/// into `view` (the zoom spring moves it from the clicked block to the whole canvas).
pub fn paint_map(window: &mut Window, b: Bounds<Pixels>, cells: &[Cell], view: Rect, hover: Option<u32>, selected: Option<u32>) {
    let full = Rect::new(0.0, 0.0, b.size.width / px(1.0), b.size.height / px(1.0));
    let accent = style::accent();
    window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
        for c in cells {
            let r = c.r.through(full, view);
            if r.w < 0.5 || r.h < 0.5 || r.x > full.w || r.y > full.h || r.x + r.w < 0.0 || r.y + r.h < 0.0 {
                continue;
            }
            let framed = c.dir && (c.head || c.open);
            let base = if c.dir && c.flags & (MOUNT | DENIED) != 0 {
                style::blend(style::tile(), style::key(), 0.35)
            } else if framed {
                frame_color(c.depth)
            } else if c.dir {
                ramp(CLOSED)
            } else {
                kind_color(c.kind)
            };
            let base = if hover == Some(c.id) { style::blend(base, accent, 0.28) } else { base };
            let q = bounds_of(b.origin, r.inset(0.5));
            if framed || c.flags & (MOUNT | DENIED) != 0 {
                window.paint_quad(fill(q, base).corner_radii(px(2.0)));
            } else {
                // The cushion: lit from the top left, a few percent each way, so blocks read as
                // shapes without a border.
                let lit = style::blend(base, style::tile(), 0.20);
                let shade = style::blend(base, style::text(), 0.07);
                window.paint_quad(fill(q, linear_gradient(135.0, linear_color_stop(lit, 0.0), linear_color_stop(shade, 1.0))).corner_radii(px(2.0)));
            }
            if selected == Some(c.id) {
                window.paint_quad(outline(bounds_of(b.origin, r.inset(1.0)), Hsla::from(accent), BorderStyle::Solid).corner_radii(px(2.0)));
            }
        }
        if let Some(c) = hover.and_then(|h| cells.iter().find(|c| c.id == h)) {
            let r = c.r.through(full, view);
            window.paint_quad(outline(bounds_of(b.origin, r.inset(0.5)), Hsla::from(accent), BorderStyle::Solid).corner_radii(px(2.0)));
        }
    });
}

// ------------------------------------------------------------------------------------- the ring

#[derive(Clone, Debug)]
pub struct Seg {
    pub id: u32,
    pub arc: Arc,
    pub depth: u8,
    pub dir: bool,
    pub kind: Kind,
}

/// The rings of `focus`: its children on the first ring, theirs on the next, up to `RINGS`.
pub fn ring_arcs(tree: &Tree, focus: u32) -> Vec<Seg> {
    let mut out = Vec::new();
    let band = (1.0 - HOLE) / RINGS as f32;
    fn rec(tree: &Tree, node: u32, a0: f32, a1: f32, depth: usize, band: f32, out: &mut Vec<Seg>) {
        if depth >= RINGS || out.len() >= MAX_CELLS {
            return;
        }
        let kids: Vec<u32> = tree.children(node).into_iter().filter(|c| tree.get(*c).size > 0).collect();
        let sizes: Vec<u64> = kids.iter().map(|c| tree.get(*c).size).collect();
        let parent = tree.get(node).size.max(1) as f64;
        let total: u64 = sizes.iter().sum();
        // The children share the parent's span in proportion to the parent (a folder's own files
        // are all children here, so the ring closes).
        let span = (a1 - a0) * (total as f64 / parent).min(1.0) as f32;
        for (k, (s0, s1)) in kids.into_iter().zip(layout::split(&sizes, a0, a0 + span)) {
            if s1 - s0 < 0.0015 {
                continue;
            }
            let n = tree.get(k);
            let r0 = HOLE + band * depth as f32;
            out.push(Seg { id: k, arc: Arc { r0, r1: r0 + band, a0: s0, a1: s1 }, depth: depth as u8, dir: n.is_dir(), kind: n.kind });
            if n.is_dir() {
                rec(tree, k, s0, s1, depth + 1, band, out);
            }
        }
    }
    rec(tree, focus, 0.0, 1.0, 0, band, &mut out);
    out
}

/// The arc under (radius share, turn).
pub fn ring_hit(segs: &[Seg], r: f32, turn: f32) -> Option<&Seg> {
    segs.iter().find(|s| s.arc.contains(r, turn))
}

/// One annular sector, `a0..a1` in turns clockwise from the top.
fn sector(window: &mut Window, c: gpui::Point<Pixels>, r0: f32, r1: f32, a0: f32, a1: f32, color: Rgba) {
    if a1 - a0 > 0.49 {
        // arc_to can't draw a half turn or more in one piece.
        let mid = (a0 + a1) / 2.0;
        sector(window, c, r0, r1, a0, mid, color);
        sector(window, c, r0, r1, mid, a1, color);
        return;
    }
    let at = |r: f32, turn: f32| {
        let a = turn * std::f32::consts::TAU;
        point(c.x + px(r * a.sin()), c.y - px(r * a.cos()))
    };
    let mut pb = PathBuilder::fill();
    pb.move_to(at(r1, a0));
    pb.arc_to(point(px(r1), px(r1)), px(0.0), false, true, at(r1, a1));
    pb.line_to(at(r0, a1));
    if r0 > 0.5 {
        pb.arc_to(point(px(r0), px(r0)), px(0.0), false, false, at(r0, a0));
    } else {
        pb.line_to(c);
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, Hsla::from(color));
    }
}

/// Paints the ring. `map` turns a laid-out turn into the drawn one (the zoom camera).
pub fn paint_ring(window: &mut Window, b: Bounds<Pixels>, segs: &[Seg], map: impl Fn(f32) -> f32, hover: Option<u32>, selected: Option<u32>) {
    let (w, h) = (b.size.width / px(1.0), b.size.height / px(1.0));
    let radius = (w.min(h) / 2.0 - 6.0).max(10.0);
    let c = point(b.origin.x + px(w / 2.0), b.origin.y + px(h / 2.0));
    let accent = style::accent();
    // The hole: the focus itself, a quiet disc.
    sector(window, c, 0.0, radius * (HOLE - 0.02), 0.0, 1.0, style::blend(style::tile(), style::key(), 0.6));
    for s in segs {
        let (a0, a1) = (map(s.arc.a0).clamp(0.0, 1.0), map(s.arc.a1).clamp(0.0, 1.0));
        // A pixel of air between arcs and rings.
        let (r0, r1) = (s.arc.r0 * radius + 0.75, s.arc.r1 * radius - 0.75);
        let gap = 0.75 / (std::f32::consts::TAU * r1.max(1.0));
        if a1 - a0 <= 2.0 * gap {
            continue;
        }
        let base = if s.dir { ramp(0.10 + 0.06 * s.depth as f32) } else { kind_color(s.kind) };
        let ink = if hover == Some(s.id) {
            style::blend(base, accent, 0.45)
        } else if selected == Some(s.id) {
            style::blend(base, accent, 0.7)
        } else {
            base
        };
        sector(window, c, r0, r1, a0 + gap, a1 - gap, ink);
    }
}

/// The ring's centre and radius in a canvas of `w` × `h`.
pub fn ring_geometry(w: f32, h: f32) -> (f32, f32, f32) {
    (w / 2.0, h / 2.0, (w.min(h) / 2.0 - 6.0).max(10.0))
}
