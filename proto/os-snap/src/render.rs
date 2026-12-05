//! Drawing the annotations: one SVG of the items (image pixels), rendered by resvg both for the
//! screen (an overlay at the view's size) and into the saved shot (over the pixels, then cropped), so
//! what is seen is what is saved. Redaction is not SVG: its pixels are replaced in the shot itself.
use crate::model::{block_for, pixelate, step_radius, text_size, Doc, Ink, Item, Pt, Px, Shape};
use resvg::{tiny_skia, usvg};
use std::fmt::Write;
use std::sync::{Arc, OnceLock};

/// The palette's colours (RGB), from the OS tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub action: u32,
    pub agent: u32,
    pub alert: u32,
    pub ink: u32,
    /// What ink stands on (the halo around text).
    pub paper: u32,
}

impl Palette {
    /// The current theme's.
    pub fn current() -> Palette {
        let t = os_ui::style::tokens();
        Palette { action: t.action, agent: t.agent, alert: t.needs, ink: t.ink, paper: t.desk }
    }

    pub fn of(&self, ink: Ink) -> u32 {
        match ink {
            Ink::Action => self.action,
            Ink::Agent => self.agent,
            Ink::Alert => self.alert,
            Ink::Ink => self.ink,
        }
    }
}

fn hex(c: u32) -> String {
    format!("#{:06X}", c & 0xFF_FFFF)
}

/// Light colours take dark text on them.
fn is_light(c: u32) -> bool {
    let (r, g, b) = (((c >> 16) & 0xFF) as f32, ((c >> 8) & 0xFF) as f32, (c & 0xFF) as f32);
    0.299 * r + 0.587 * g + 0.114 * b > 160.0
}

/// Text for an SVG text node.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn span(a: Pt, b: Pt) -> (f32, f32, f32, f32) {
    (a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
}

/// The arrow's head: its tip, and the two back corners; the shaft ends at the head's base.
pub fn arrow_head(from: Pt, to: Pt, width: f32) -> (Pt, Pt, Pt) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = dx.hypot(dy).max(0.001);
    let (ux, uy) = (dx / len, dy / len);
    let head = (width * 4.5).min(len * 0.6);
    let half = head * 0.55;
    let base = (to.0 - ux * head, to.1 - uy * head);
    ((base.0, base.1), (base.0 - uy * half, base.1 + ux * half), (base.0 + uy * half, base.1 - ux * half))
}

/// A pen stroke smoothed through the midpoints.
fn pen_path(points: &[Pt]) -> String {
    let mut d = String::new();
    let Some(first) = points.first() else { return d };
    let _ = write!(d, "M{:.1} {:.1}", first.0, first.1);
    if points.len() == 2 {
        let _ = write!(d, " L{:.1} {:.1}", points[1].0, points[1].1);
        return d;
    }
    for w in points.windows(2).skip(1) {
        let mid = ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0);
        let _ = write!(d, " Q{:.1} {:.1} {:.1} {:.1}", w[0].0, w[0].1, mid.0, mid.1);
    }
    let last = points[points.len() - 1];
    let _ = write!(d, " L{:.1} {:.1}", last.0, last.1);
    d
}

fn item_svg(out: &mut String, item: &Item, pal: &Palette, sans: &str, draft: bool) {
    let c = hex(pal.of(item.ink));
    let w = item.width;
    let stroke = format!(r#"fill="none" stroke="{c}" stroke-width="{w:.1}" stroke-linecap="round" stroke-linejoin="round""#);
    match &item.shape {
        Shape::Arrow { from, to } => {
            let (base, l, r) = arrow_head(*from, *to, w);
            let _ = write!(out, r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" {stroke}/>"#, from.0, from.1, base.0, base.1);
            let _ = write!(out, r#"<path d="M{:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} Z" fill="{c}" stroke="{c}" stroke-width="{:.1}" stroke-linejoin="round"/>"#, to.0, to.1, l.0, l.1, r.0, r.1, w * 0.5);
        }
        Shape::Rect { a, b } => {
            let (x, y, ww, hh) = span(*a, *b);
            let _ = write!(out, r#"<rect x="{x:.1}" y="{y:.1}" width="{ww:.1}" height="{hh:.1}" rx="{:.1}" {stroke}/>"#, w * 0.75);
        }
        Shape::Ellipse { a, b } => {
            let (x, y, ww, hh) = span(*a, *b);
            let _ = write!(out, r#"<ellipse cx="{:.1}" cy="{:.1}" rx="{:.1}" ry="{:.1}" {stroke}/>"#, x + ww / 2.0, y + hh / 2.0, ww / 2.0, hh / 2.0);
        }
        Shape::Pen { points } => {
            let _ = write!(out, r#"<path d="{}" {stroke}/>"#, pen_path(points));
        }
        Shape::Highlight { a, b } => {
            let (x, y, ww, hh) = span(*a, *b);
            let _ = write!(out, r#"<rect x="{x:.1}" y="{y:.1}" width="{ww:.1}" height="{hh:.1}" fill="{c}" fill-opacity="0.34"/>"#);
        }
        Shape::Pixelate { a, b } => {
            // Only while it is drawn: the redaction itself is in the pixels.
            if draft {
                let (x, y, ww, hh) = span(*a, *b);
                let _ = write!(out, r#"<rect x="{x:.1}" y="{y:.1}" width="{ww:.1}" height="{hh:.1}" fill="{c}" fill-opacity="0.18" stroke="{c}" stroke-width="{:.1}" stroke-dasharray="{:.1} {:.1}"/>"#, w * 0.5, w * 2.0, w * 1.5);
            }
        }
        Shape::Text { at, text } => {
            let size = text_size(w);
            let halo = hex(if is_light(pal.of(item.ink)) { 0x151513 } else { 0xFFFFFF });
            let _ = write!(
                out,
                r#"<text x="{:.1}" y="{:.1}" font-family="{sans}, sans-serif" font-size="{size:.1}" font-weight="600" fill="{c}" stroke="{halo}" stroke-width="{:.1}" stroke-linejoin="round" paint-order="stroke">"#,
                at.0,
                at.1,
                size * 0.16
            );
            for (i, line) in text.lines().enumerate() {
                let _ = write!(out, r#"<tspan x="{:.1}" dy="{}">{}</tspan>"#, at.0, if i == 0 { format!("{:.1}", size * 0.9) } else { format!("{:.1}", size * 1.25) }, escape(line));
            }
            out.push_str("</text>");
        }
        Shape::Step { at, n } => {
            let r = step_radius(w);
            let fg = hex(if is_light(pal.of(item.ink)) { 0x151513 } else { 0xFFFFFF });
            let _ = write!(out, r#"<circle cx="{:.1}" cy="{:.1}" r="{r:.1}" fill="{c}"/>"#, at.0, at.1);
            let _ = write!(
                out,
                r#"<text x="{:.1}" y="{:.1}" font-family="{sans}, sans-serif" font-size="{:.1}" font-weight="700" fill="{fg}" text-anchor="middle">{n}</text>"#,
                at.0,
                at.1 + r * 0.36,
                r * 1.05
            );
        }
    }
}

/// The SVG of the items (and the one being drawn) over a `w`×`h` shot, in image pixels. `crop_draft`:
/// a crop being dragged (the rest dimmed, `hair` px lines: image pixels per screen pixel).
pub fn svg(items: &[Item], draft: Option<&Item>, crop_draft: Option<Px>, w: u32, h: u32, pal: &Palette, sans: &str, hair: f32) -> String {
    let mut out = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#);
    for i in items {
        item_svg(&mut out, i, pal, sans, false);
    }
    if let Some(d) = draft {
        item_svg(&mut out, d, pal, sans, true);
    }
    if let Some(c) = crop_draft {
        let _ = write!(
            out,
            r##"<path d="M0 0 H{w} V{h} H0 Z M{} {} V{} H{} V{} Z" fill="#000000" fill-opacity="0.5" fill-rule="evenodd"/><rect x="{}" y="{}" width="{}" height="{}" fill="none" stroke="#FFFFFF" stroke-width="{:.2}"/>"##,
            c.x,
            c.y,
            c.bottom(),
            c.right(),
            c.y,
            c.x,
            c.y,
            c.w,
            c.h,
            hair
        );
    }
    out.push_str("</svg>");
    out
}

/// The system fonts, loaded once (text and step numbers).
pub fn fonts() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        if let Some(home) = std::env::var_os("HOME") {
            db.load_fonts_dir(std::path::Path::new(&home).join(".local/share/fonts"));
        }
        // The OS sans when it is installed, else a common one (text never drops for want of a face).
        let present = |f: &str| db.faces().any(|face| face.families.iter().any(|(n, _)| n == f));
        if let Some(f) = [os_ui::style::sans(), "Inter", "Geist", "Noto Sans", "DejaVu Sans", "Liberation Sans", "Cantarell"].into_iter().find(|f| present(f)) {
            db.set_sans_serif_family(f);
        }
        Arc::new(db)
    })
    .clone()
}

/// Draws an SVG onto `pixmap` with `transform` (image pixels to the pixmap's).
fn draw(svg: &str, pixmap: &mut tiny_skia::PixmapMut, transform: tiny_skia::Transform) {
    let mut opt = usvg::Options::default();
    opt.fontdb = fonts();
    match usvg::Tree::from_str(svg, &opt) {
        Ok(tree) => resvg::render(&tree, transform, pixmap),
        Err(e) => log::warn!("[snap] svg: {e}"),
    }
}

/// Premultiplied RGBA → straight BGRA (what GPUI draws), in place.
pub fn to_bgra(buf: &mut [u8]) {
    for p in buf.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
        p.swap(0, 2);
    }
}

/// Premultiplied RGBA → straight RGBA, in place.
fn demultiply(buf: &mut [u8]) {
    for p in buf.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

fn premultiply(buf: &mut [u8]) {
    for p in buf.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

/// The shot with its redactions applied (straight RGBA, `w`×`h`).
pub fn redacted(rgba: &[u8], w: u32, h: u32, doc: &Doc) -> Vec<u8> {
    let mut out = rgba.to_vec();
    let block = block_for(w, h);
    for r in doc.pixelated(w, h) {
        pixelate(&mut out, w, h, r, block);
    }
    out
}

/// The overlay for the screen: the items drawn over the visible part `src` at `scale` device pixels
/// per image pixel, as straight BGRA. Returns (width, height, pixels).
pub fn overlay(items: &[Item], draft: Option<&Item>, crop_draft: Option<Px>, w: u32, h: u32, src: Px, scale: f32, pal: &Palette) -> Option<(u32, u32, Vec<u8>)> {
    let (ow, oh) = (((src.w as f32 * scale).ceil() as u32).max(1), ((src.h as f32 * scale).ceil() as u32).max(1));
    let mut pixmap = tiny_skia::Pixmap::new(ow, oh)?;
    if !items.is_empty() || draft.is_some() || crop_draft.is_some() {
        let doc = svg(items, draft, crop_draft, w, h, pal, os_ui::style::sans(), 1.0 / scale.max(0.01));
        let t = tiny_skia::Transform::from_translate(-(src.x as f32), -(src.y as f32)).post_scale(scale, scale);
        draw(&doc, &mut pixmap.as_mut(), t);
    }
    let mut buf = pixmap.take();
    to_bgra(&mut buf);
    Some((ow, oh, buf))
}

/// The finished shot: redactions, the items, then the crop. Straight RGBA with its size.
pub fn flatten(rgba: &[u8], w: u32, h: u32, doc: &Doc, pal: &Palette) -> Option<(u32, u32, Vec<u8>)> {
    let mut buf = redacted(rgba, w, h, doc);
    premultiply(&mut buf);
    let size = tiny_skia::IntSize::from_wh(w, h)?;
    let mut pixmap = tiny_skia::Pixmap::from_vec(buf, size)?;
    if doc.items.iter().any(|i| !matches!(i.shape, Shape::Pixelate { .. })) {
        let s = svg(&doc.items, None, None, w, h, pal, os_ui::style::sans(), 1.0);
        draw(&s, &mut pixmap.as_mut(), tiny_skia::Transform::identity());
    }
    let mut buf = pixmap.take();
    demultiply(&mut buf);
    let v = doc.visible(w, h);
    Some((v.w, v.h, crate::model::cut(&buf, w, v)))
}

/// PNG bytes of straight RGBA.
pub fn png(w: u32, h: u32, rgba: Vec<u8>) -> Result<Vec<u8>, String> {
    let img = image::RgbaImage::from_raw(w, h, rgba).ok_or("bad image size")?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAL: Palette = Palette { action: 0xFF6A2B, agent: 0x5C83FF, alert: 0xFF5A4A, ink: 0xECEAE4, paper: 0x151513 };

    fn item(shape: Shape, ink: Ink) -> Item {
        Item { shape, ink, width: 4.0 }
    }

    #[test]
    fn svg_has_one_element_per_item_in_its_colour() {
        let items = vec![
            item(Shape::Rect { a: (10.0, 10.0), b: (50.0, 40.0) }, Ink::Alert),
            item(Shape::Ellipse { a: (60.0, 10.0), b: (90.0, 40.0) }, Ink::Agent),
            item(Shape::Text { at: (5.0, 60.0), text: "a < b & \"c\"\nsecond".into() }, Ink::Action),
        ];
        let s = svg(&items, None, None, 100, 80, &PAL, "Inter", 1.0);
        assert!(s.contains(r#"<rect x="10.0" y="10.0" width="40.0" height="30.0""#));
        assert!(s.contains("#FF5A4A") && s.contains("#5C83FF") && s.contains("#FF6A2B"));
        assert!(s.contains("a &lt; b &amp; &quot;c&quot;"));
        assert_eq!(s.matches("<tspan").count(), 2);
        assert!(usvg::Tree::from_str(&s, &usvg::Options::default()).is_ok());
    }

    #[test]
    fn redaction_is_never_drawn_as_a_shape_once_done() {
        let p = item(Shape::Pixelate { a: (0.0, 0.0), b: (20.0, 20.0) }, Ink::Ink);
        assert!(!svg(std::slice::from_ref(&p), None, None, 40, 40, &PAL, "Inter", 1.0).contains("<rect"));
        assert!(svg(&[], Some(&p), None, 40, 40, &PAL, "Inter", 1.0).contains("stroke-dasharray"));
    }

    #[test]
    fn arrow_head_points_at_the_tip() {
        let (base, l, r) = arrow_head((0.0, 0.0), (100.0, 0.0), 4.0);
        assert!((base.0 - 82.0).abs() < 0.01 && base.1 == 0.0);
        assert!(l.1 > 0.0 && r.1 < 0.0 && (l.0 - base.0).abs() < 0.01);
    }

    #[test]
    fn flatten_redacts_draws_and_crops() {
        let (w, h) = (60u32, 40u32);
        let base: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, (i % 7 * 30) as u8, 90, 255]).collect();
        let doc = Doc {
            items: vec![
                item(Shape::Pixelate { a: (0.0, 0.0), b: (30.0, 20.0) }, Ink::Ink),
                item(Shape::Rect { a: (35.0, 5.0), b: (55.0, 35.0) }, Ink::Alert),
            ],
            crop: Some(Px::new(0, 0, 58, 38)),
        };
        let (ow, oh, out) = flatten(&base, w, h, &doc, &PAL).unwrap();
        assert_eq!((ow, oh), (58, 38));
        assert_eq!(out.len(), (58 * 38 * 4) as usize);
        let at = |x: u32, y: u32| &out[((y * ow + x) * 4) as usize..((y * ow + x) * 4 + 4) as usize];
        // Redacted: the block is one colour (the block is 10 px for a small shot).
        assert_eq!(at(0, 0), at(9, 9));
        // The box's edge is the alert red.
        assert_eq!(&at(35, 20)[..3], &[0xFF, 0x5A, 0x4A]);
        // Untouched pixels stay.
        let src = |x: u32, y: u32| &base[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
        assert_eq!(at(45, 20), src(45, 20));
    }

    #[test]
    fn overlay_has_the_view_size() {
        let (ow, oh, buf) = overlay(&[], None, None, 400, 300, Px::new(100, 50, 200, 100), 1.5, &PAL).unwrap();
        assert_eq!((ow, oh), (300, 150));
        assert!(buf.iter().all(|&b| b == 0));
    }
}
