//! Low-level drawing for the canvas components (charts, gauges, patterns, glyphs, shapes).
//! Coordinates are local to the element's bounds, in px.
use gpui::{point, px, size, Bounds, Hsla, PathBuilder, Pixels, Point, Rgba, Window};

pub(crate) fn width(b: &Bounds<Pixels>) -> f32 {
    b.size.width / px(1.0)
}

pub(crate) fn height(b: &Bounds<Pixels>) -> f32 {
    b.size.height / px(1.0)
}

fn at(b: &Bounds<Pixels>, x: f32, y: f32) -> Point<Pixels> {
    point(b.origin.x + px(x), b.origin.y + px(y))
}

pub(crate) fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a: c.a * a.clamp(0.0, 1.0), ..c }
}

/// A round dot of diameter `d` centred at (x, y).
pub(crate) fn dot(window: &mut Window, b: &Bounds<Pixels>, x: f32, y: f32, d: f32, color: Rgba) {
    let r = d / 2.0;
    let rect = Bounds { origin: at(b, x - r, y - r), size: size(px(d), px(d)) };
    window.paint_quad(gpui::fill(rect, color).corner_radii(px(r)));
}

/// A filled rectangle.
pub(crate) fn rect(window: &mut Window, b: &Bounds<Pixels>, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgba) {
    let r = Bounds { origin: at(b, x, y), size: size(px(w.max(0.0)), px(h.max(0.0))) };
    window.paint_quad(gpui::fill(r, color).corner_radii(px(radius)));
}

/// Builds and paints a path; each inner Vec is one polyline.
pub(crate) fn polylines(window: &mut Window, b: &Bounds<Pixels>, lines: &[Vec<(f32, f32)>], weight: f32, color: Rgba) {
    let mut pb = PathBuilder::stroke(px(weight));
    let mut any = false;
    for line in lines.iter().filter(|l| l.len() > 1) {
        pb.move_to(at(b, line[0].0, line[0].1));
        for &(x, y) in &line[1..] {
            pb.line_to(at(b, x, y));
        }
        any = true;
    }
    if any {
        if let Ok(path) = pb.build() {
            window.paint_path(path, Hsla::from(color));
        }
    }
}

/// A filled polygon.
pub(crate) fn polygon(window: &mut Window, b: &Bounds<Pixels>, pts: &[(f32, f32)], color: Rgba) {
    if pts.len() < 3 {
        return;
    }
    let mut pb = PathBuilder::fill();
    pb.move_to(at(b, pts[0].0, pts[0].1));
    for &(x, y) in &pts[1..] {
        pb.line_to(at(b, x, y));
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, Hsla::from(color));
    }
}

/// A circular arc from `a0` to `a1` degrees (0 = right, clockwise on screen). A full turn is a ring.
pub(crate) fn arc(window: &mut Window, b: &Bounds<Pixels>, c: (f32, f32), r: f32, a0: f32, a1: f32, weight: f32, color: Rgba) {
    if r <= 0.0 {
        return;
    }
    let pt = |deg: f32| {
        let t = deg.to_radians();
        at(b, c.0 + r * t.cos(), c.1 + r * t.sin())
    };
    let radii = point(px(r), px(r));
    let sweep = a1 - a0;
    let mut pb = PathBuilder::stroke(px(weight));
    pb.move_to(pt(a0));
    if sweep.abs() >= 359.9 {
        pb.arc_to(radii, px(0.0), false, true, pt(a0 + 180.0));
        pb.arc_to(radii, px(0.0), false, true, pt(a0 + 360.0));
    } else {
        pb.arc_to(radii, px(0.0), sweep.abs() > 180.0, sweep > 0.0, pt(a1));
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, Hsla::from(color));
    }
}
