//! Paints a laid-out `Page` with GPUI elements, so a proof is rendered by the same engine, fonts
//! and dot-matrix code as the shell.
use crate::page::{Fitted, Ink, Item, Mark, Page, Paint};
use gpui::{canvas, div, img, point, prelude::*, px, rgb, size, Bounds, FontWeight, Hsla, ImageSource, PathBuilder, Pixels, RenderImage, Rgba, Window};
use os_ui::{dotmatrix, style};
use std::sync::Arc;

pub struct PageView {
    pub page: Page,
}

fn color(page: &Page, ink: Ink) -> Rgba {
    ink.color(page.inverse)
}

fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a: c.a * a.clamp(0.0, 1.0), ..c }
}

fn at(item: &Item) -> gpui::Div {
    let r = item.rect;
    div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h))
}

fn text(f: &Fitted, color: Rgba) -> gpui::Div {
    div().children(f.lines.iter().map(|line| {
        div()
            .h(px(f.line_h))
            .line_height(px(f.line_h))
            .whitespace_nowrap()
            .font_family(if f.mono { style::mono() } else { style::sans() })
            .font_weight(FontWeight(f.weight as f32))
            .text_size(px(f.size))
            .text_color(color)
            .child(line.clone())
    }))
}

fn luma_image(w: u32, h: u32, luma: &[u8]) -> Arc<RenderImage> {
    // RenderImage frames are BGRA; gray needs no channel swap.
    let buffer = image::RgbaImage::from_fn(w, h, |x, y| {
        let v = luma[(y * w + x) as usize];
        image::Rgba([v, v, v, 0xff])
    });
    Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
}

fn local(b: &Bounds<Pixels>, x: f32, y: f32) -> gpui::Point<Pixels> {
    point(b.origin.x + px(x), b.origin.y + px(y))
}

fn paint_mark(window: &mut Window, b: &Bounds<Pixels>, mark: &Mark, ink: impl Fn(Ink) -> Rgba) {
    match mark {
        Mark::Dot { x, y, d, a, ink: i } => {
            let r = d / 2.0;
            let rect = Bounds { origin: local(b, x - r, y - r), size: size(px(*d), px(*d)) };
            window.paint_quad(gpui::fill(rect, alpha(ink(*i), *a)).corner_radii(px(r)));
        }
        Mark::Block { x, y, w, h, radius, ink: i } => {
            let rect = Bounds { origin: local(b, *x, *y), size: size(px(w.max(0.0)), px(h.max(0.0))) };
            window.paint_quad(gpui::fill(rect, ink(*i)).corner_radii(px(*radius)));
        }
        Mark::Line { pts, weight, a, ink: i } if pts.len() > 1 => {
            let mut pb = PathBuilder::stroke(px(*weight));
            pb.move_to(local(b, pts[0].0, pts[0].1));
            for &(x, y) in &pts[1..] {
                pb.line_to(local(b, x, y));
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, Hsla::from(alpha(ink(*i), *a)));
            }
        }
        Mark::Area { pts, a, ink: i } if pts.len() > 2 => {
            let mut pb = PathBuilder::fill();
            pb.move_to(local(b, pts[0].0, pts[0].1));
            for &(x, y) in &pts[1..] {
                pb.line_to(local(b, x, y));
            }
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, Hsla::from(alpha(ink(*i), *a)));
            }
        }
        Mark::Arc { c, r, from, to, weight, a, ink: i } if *r > 0.0 => {
            let pt = |deg: f32| {
                let t = deg.to_radians();
                local(b, c.0 + r * t.cos(), c.1 + r * t.sin())
            };
            let radii = point(px(*r), px(*r));
            let sweep = to - from;
            let mut pb = PathBuilder::stroke(px(*weight));
            pb.move_to(pt(*from));
            if sweep.abs() >= 359.9 {
                pb.arc_to(radii, px(0.0), false, true, pt(from + 180.0));
                pb.arc_to(radii, px(0.0), false, true, pt(from + 360.0));
            } else {
                pb.arc_to(radii, px(0.0), sweep.abs() > 180.0, sweep > 0.0, pt(*to));
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, Hsla::from(alpha(ink(*i), *a)));
            }
        }
        _ => {}
    }
}

fn paint(page: &Page, item: &Item) -> gpui::AnyElement {
    let ink = color(page, item.ink);
    match &item.paint {
        Paint::Text(f) => at(item).child(text(f, ink)).into_any_element(),
        Paint::Dots { text, dot } => at(item).child(dotmatrix::dot_text(text, *dot, ink, color(page, Ink::Off))).into_any_element(),
        Paint::Marks(marks) => {
            let marks = marks.clone();
            let inverse = page.inverse;
            at(item)
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, (), window, _| {
                            for m in &marks {
                                paint_mark(window, &b, m, |i| i.color(inverse));
                            }
                        },
                    )
                    .size_full(),
                )
                .into_any_element()
        }
        Paint::Image { w, h, luma } => at(item).child(img(ImageSource::from(luma_image(*w, *h, luma))).size_full()).into_any_element(),
        Paint::Missing => at(item)
            .rounded(px(10.0))
            .border_1()
            .border_color(color(page, Ink::Faint))
            .flex()
            .items_center()
            .justify_center()
            .child(div().font_family(style::mono()).text_size(px(18.0)).text_color(color(page, Ink::Faint)).child("×"))
            .into_any_element(),
        Paint::Segments { count, lit } => {
            let seg = (item.rect.w - 8.0 * (*count as f32 - 1.0)) / *count as f32;
            at(item)
                .flex()
                .gap(px(8.0))
                .children((0..*count).map(|i| {
                    let c = match i.cmp(lit) {
                        std::cmp::Ordering::Less => style::segment_past(),
                        std::cmp::Ordering::Equal => style::segment_current(),
                        std::cmp::Ordering::Greater => style::segment_future(),
                    };
                    div().w(px(seg)).h_full().rounded_full().bg(c)
                }))
                .into_any_element()
        }
        Paint::Line => at(item).bg(ink).into_any_element(),
        Paint::Panel => at(item).rounded(px(16.0)).bg(rgb(page.bg)).into_any_element(),
    }
}

impl Render for PageView {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let page = &self.page;
        div()
            .relative()
            .w(px(page.w))
            .h(px(page.h))
            .bg(rgb(page.bg))
            .overflow_hidden()
            .children(page.items.iter().map(|item| paint(page, item)))
    }
}
