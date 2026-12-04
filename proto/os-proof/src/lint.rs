//! Measured lint (§8.3): what only a real layout can tell — TRUNCATED, AUTO-SHRUNK, CONTRAST,
//! DOTS FALLBACK, IMAGE FAILED, FILL and BALANCE.
use crate::page::{Ink, Item, Page, Paint, Rect, Role};

/// Coverage is sampled on this grid (px).
const CELL: f32 = 8.0;

/// Fraction of the content rect covered by content elements (chrome excluded).
pub fn fill(page: &Page) -> f32 {
    let r = page.content;
    let (cols, rows) = ((r.w / CELL).ceil() as usize, (r.h / CELL).ceil() as usize);
    if cols == 0 || rows == 0 {
        return 0.0;
    }
    let rects: Vec<Rect> = page.content_items().map(|i| i.rect).collect();
    let mut covered = 0usize;
    for row in 0..rows {
        for col in 0..cols {
            let (x, y) = (r.x + (col as f32 + 0.5) * CELL, r.y + (row as f32 + 0.5) * CELL);
            if rects.iter().any(|q| x >= q.x && x < q.right() && y >= q.y && y < q.bottom()) {
                covered += 1;
            }
        }
    }
    covered as f32 / (cols * rows) as f32
}

/// Area-weighted centroid of the content, as an offset from the content centre in -1..1 units.
pub fn centroid_offset(page: &Page) -> (f32, f32) {
    let r = page.content;
    let (mut sx, mut sy, mut sa) = (0.0, 0.0, 0.0);
    for i in page.content_items() {
        let a = i.rect.area();
        sx += (i.rect.x + i.rect.w / 2.0) * a;
        sy += (i.rect.y + i.rect.h / 2.0) * a;
        sa += a;
    }
    if sa <= 0.0 {
        return (0.0, 0.0);
    }
    ((sx / sa - (r.x + r.w / 2.0)) / (r.w / 2.0), (sy / sa - (r.y + r.h / 2.0)) / (r.h / 2.0))
}

fn luminance(rgb: u32) -> f32 {
    let ch = |v: u32| {
        let c = v as f32 / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(rgb >> 16 & 0xff) + 0.7152 * ch(rgb >> 8 & 0xff) + 0.0722 * ch(rgb & 0xff)
}

pub fn contrast(a: u32, b: u32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The colour behind the text item at `idx`: the topmost image (its mean under the text) or
/// panel painted before it that covers the text, otherwise the page background.
fn backdrop(page: &Page, idx: usize) -> u32 {
    let rect = page.items[idx].rect;
    let (cx, cy) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    for under in page.items[..idx].iter().rev() {
        let u = under.rect;
        if cx < u.x || cy < u.y || cx >= u.right() || cy >= u.bottom() {
            continue;
        }
        match &under.paint {
            Paint::Panel => return page.bg,
            Paint::Image { w, h, luma } => {
                let (sx, sy) = (*w as f32 / u.w, *h as f32 / u.h);
                let (x0, y0) = (((rect.x - u.x).max(0.0) * sx) as u32, ((rect.y - u.y).max(0.0) * sy) as u32);
                let (x1, y1) = (((rect.right() - u.x) * sx).min(*w as f32) as u32, ((rect.bottom() - u.y) * sy).min(*h as f32) as u32);
                let (mut sum, mut n) = (0u64, 0u64);
                for y in y0..y1.max(y0 + 1).min(*h) {
                    for x in x0..x1.max(x0 + 1).min(*w) {
                        sum += luma[(y * w + x) as usize] as u64;
                        n += 1;
                    }
                }
                if let Some(v) = sum.checked_div(n) {
                    let v = v as u32;
                    return v << 16 | v << 8 | v;
                }
            }
            _ => {}
        }
    }
    page.bg
}

fn quote(item: &Item) -> String {
    let t = item.plain().unwrap_or_default();
    let short: String = t.chars().take(32).collect();
    if t.chars().count() > 32 { format!("\"{short}…\"") } else { format!("\"{short}\"") }
}

/// Every measured lint line for a page.
pub fn lint(page: &Page) -> Vec<String> {
    let mut out = Vec::new();
    for (idx, item) in page.items.iter().enumerate() {
        let Some(f) = item.text() else { continue };
        if f.truncated {
            out.push(format!("TRUNCATED {} {}", item.role.name(), quote(item)));
        } else if f.shrunk() {
            out.push(format!("AUTO-SHRUNK {} {}→{}", item.role.name(), f.want.round(), f.size.round()));
        }
        // Faint ink is decorative by definition (indices, axis ends): it never carries the only copy
        // of information, so it is not held to a reading contrast.
        if item.ink == Ink::Faint {
            continue;
        }
        let need = if f.size >= 24.0 || (f.size >= 18.0 && f.weight >= 600) { 3.0 } else { 4.5 };
        let ratio = contrast(item.ink.rgb(page.inverse), backdrop(page, idx));
        if ratio < need - 0.05 {
            out.push(format!("CONTRAST {} {:.1}:1 (min {need}:1) {}", item.role.name(), ratio, quote(item)));
        }
    }
    out.extend(page.faults.iter().cloned());

    let fill = fill(page);
    let full_bleed = page.items.iter().any(|i| i.role == Role::Image && i.rect.area() >= page.content.area() * 0.8);
    // A big title alone is a valid slide (about 5% ink); below 3% the page reads empty.
    if fill < 0.03 {
        out.push(format!("FILL {:.0}% (sparse: the page reads empty)", fill * 100.0));
    } else if fill > 0.7 && !full_bleed {
        out.push(format!("FILL {:.0}% (dense: no breathing room)", fill * 100.0));
    }
    if !page.balanced {
        return out;
    }
    let (dx, dy) = centroid_offset(page);
    if dy.abs() > 0.5 {
        out.push(format!("BALANCE content sits at the {} ({:+.0}%)", if dy < 0.0 { "top" } else { "bottom" }, dy * 100.0));
    } else if dx > 0.75 {
        // Layouts hang from the left columns, so only a page that leans right is off balance.
        out.push(format!("BALANCE content leans right ({:+.0}%)", dx * 100.0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::Fitted;

    fn text_item(rect: Rect, ink: Ink, size: f32, truncated: bool) -> Item {
        let f = Fitted { lines: vec!["hello world".into()], size, want: size, line_h: size * 1.2, weight: 400, mono: false, truncated };
        Item { role: Role::Body, rect, ink, paint: Paint::Text(f) }
    }

    /// A slide-like page: held to BALANCE.
    fn page(items: Vec<Item>) -> Page {
        let mut p = Page::new(1000.0, 1000.0, crate::page::plate(), Rect::new(0.0, 0.0, 1000.0, 1000.0));
        p.balanced = true;
        p.items = items;
        p
    }

    #[test]
    fn muted_and_fg_pass_contrast_and_faint_is_decorative() {
        for ink in [Ink::Fg, Ink::Muted, Ink::Faint] {
            let lints = lint(&page(vec![text_item(Rect::new(0.0, 400.0, 900.0, 300.0), ink, 14.0, false)]));
            assert!(!lints.iter().any(|l| l.starts_with("CONTRAST")), "{ink:?} {lints:?}");
        }
    }

    #[test]
    fn red_on_the_plate_is_readable() {
        assert!(contrast(Ink::Red.rgb(false), crate::page::plate()) >= 4.5);
    }

    #[test]
    fn inks_are_the_os_ui_tokens() {
        // Proofs render in the user's theme: the inks are whatever os-ui's tokens say.
        let t = os_ui::style::tokens();
        assert_eq!(Ink::Fg.rgb(false), t.ink);
        assert_eq!(Ink::Muted.rgb(false), t.ink2);
        assert_eq!(Ink::Red.rgb(true), t.needs);
        assert_eq!(crate::page::plate(), t.panel);
        assert_eq!(crate::page::tile_bg(false), t.panel);
    }

    /// Tiles flow from the top by design: a plain 2x1 Metric is not off balance.
    #[test]
    fn a_plain_metric_tile_has_no_balance_lint() {
        use crate::compose::Source;
        use crate::picture::Pictures;
        use os_genui::{FixedMeasure, Lang};
        let pictures = Pictures::new();
        let src = Source { artifact: "test", dir: std::path::Path::new("/nonexistent"), lang: Lang::En, pictures: &pictures };
        let spec = serde_json::json!({"type": "Metric", "props": {"label": "CPU", "value": "42%"}});
        let mut top_heavy = false;
        for size in [(2, 1), (2, 2), (3, 2)] {
            let tile = crate::flow::tile_page(&FixedMeasure::default(), &src, "System", &spec, size, false);
            assert!(!tile.balanced);
            let lints = lint(&tile);
            assert!(!lints.iter().any(|l| l.starts_with("BALANCE")), "{size:?}: {lints:?}");
            top_heavy |= centroid_offset(&tile).1 < -0.5;
        }
        // The content does sit at the top: a slide-style BALANCE check would have fired.
        assert!(top_heavy);
    }

    #[test]
    fn sparse_and_top_heavy_pages_are_flagged() {
        let lints = lint(&page(vec![text_item(Rect::new(0.0, 0.0, 200.0, 40.0), Ink::Fg, 36.0, false)]));
        assert!(lints.iter().any(|l| l.starts_with("FILL")), "{lints:?}");
        assert!(lints.iter().any(|l| l.starts_with("BALANCE content sits at the top")), "{lints:?}");
    }

    #[test]
    fn truncation_is_reported() {
        let lints = lint(&page(vec![text_item(Rect::new(0.0, 300.0, 900.0, 400.0), Ink::Fg, 36.0, true)]));
        assert!(lints.iter().any(|l| l.starts_with("TRUNCATED body")), "{lints:?}");
    }

    #[test]
    fn text_over_a_bright_image_measures_against_the_image() {
        // An image as light as the ink (whatever the theme): the text on it cannot be read.
        let ink = Ink::Fg.rgb(false);
        let luma = (((ink >> 16 & 0xff) + (ink >> 8 & 0xff) + (ink & 0xff)) / 3) as u8;
        let img = Item { role: Role::Image, rect: Rect::new(0.0, 0.0, 1000.0, 1000.0), ink: Ink::Fg, paint: Paint::Image { w: 10, h: 10, luma: vec![luma; 100] } };
        let lints = lint(&page(vec![img, text_item(Rect::new(100.0, 400.0, 400.0, 100.0), Ink::Fg, 36.0, false)]));
        assert!(lints.iter().any(|l| l.starts_with("CONTRAST")), "{lints:?}");
    }
}
