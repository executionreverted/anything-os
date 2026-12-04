//! The paper sheet: a document's blocks set as a calm reading column. The sheet is paper in every
//! theme (a printed page on the instrument), warm off-white with graphite ink; colour only marks what a
//! new version brought (the action orange, fading).
use crate::md::{inline, Align, Block, Marker, Style};
use gpui::{div, font, prelude::*, px, rgb, rgba, Div, Font, FontStyle, FontWeight, Rgba, StrikethroughStyle, StyledText, TextRun, UnderlineStyle};
use os_ui::icons::{icon, Icon};
use os_ui::style;

/// The reading column's width and the sheet's margins.
const COLUMN: f32 = 620.0;
const BODY: f32 = 15.0;
const LEADING: f32 = 25.0;

pub fn paper() -> Rgba {
    rgb(0xF4F1E8)
}
pub fn seam() -> Rgba {
    rgb(0xD9D3C5)
}
fn ink() -> Rgba {
    rgb(0x151513)
}
fn ink2() -> Rgba {
    rgb(0x4E4C46)
}
fn ink3() -> Rgba {
    rgb(0x77746B)
}
fn well() -> Rgba {
    rgb(0xEAE5D8)
}
fn mark(a: f32) -> Rgba {
    let c = rgba(0xFF5F1F00);
    Rgba { a: a.clamp(0.0, 1.0), ..c }
}

/// One block's inline text as styled runs.
fn styled(src: &str, color: Rgba, size_weight: FontWeight) -> StyledText {
    let (text, runs) = inline(src);
    let sans = Font { weight: size_weight, ..font(style::sans()) };
    let runs = runs
        .into_iter()
        .map(|(len, st): (usize, Style)| {
            let mut f = if st.code { font(style::mono()) } else { sans.clone() };
            if st.bold {
                f.weight = FontWeight::BOLD;
            }
            if st.italic {
                f.style = FontStyle::Italic;
            }
            TextRun {
                len,
                font: f,
                color: if st.strike { ink3().into() } else { color.into() },
                background_color: st.code.then(|| well().into()),
                underline: st.link.then(|| UnderlineStyle { thickness: px(1.0), color: Some(ink3().into()), wavy: false }),
                strikethrough: st.strike.then(|| StrikethroughStyle { thickness: px(1.0), color: Some(ink3().into()) }),
            }
        })
        .collect::<Vec<_>>();
    StyledText::new(text).with_runs(runs)
}

fn text(src: &str, size: f32, leading: f32, color: Rgba, weight: FontWeight) -> Div {
    div().min_w_0().text_size(px(size)).line_height(px(leading)).text_color(color).child(styled(src, color, weight))
}

fn label(t: String, color: Rgba) -> Div {
    div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(color).child(t)
}

fn code_block(lang: &str, lines: &[String], n: usize) -> impl IntoElement {
    div()
        .relative()
        .rounded(px(6.0))
        .bg(well())
        .border_1()
        .border_color(seam())
        .child(
            div()
                .id(("code", n))
                .overflow_x_scroll()
                .p(px(12.0))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .font_family(style::mono())
                        .text_size(px(12.5))
                        .line_height(px(19.0))
                        .text_color(ink())
                        .children(lines.iter().map(|l| div().whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l.clone() }))),
                ),
        )
        .when(!lang.is_empty(), |d| d.child(div().absolute().top(px(6.0)).right(px(10.0)).child(label(lang.to_uppercase(), ink3()))))
}

fn table(head: &[String], align: &[Align], rows: &[Vec<String>]) -> Div {
    let cell = |s: &str, a: Align, headrow: bool| {
        let d = div().flex_1().min_w_0().px(px(10.0)).py(px(7.0)).flex();
        let d = match a {
            Align::Left => d,
            Align::Center => d.justify_center(),
            Align::Right => d.justify_end(),
        };
        if headrow {
            d.child(label(crate::md::inline(s).0.to_uppercase(), ink2()))
        } else {
            d.child(text(s, 13.5, 20.0, ink(), FontWeight::NORMAL))
        }
    };
    let row = |cells: &[String], headrow: bool, first: bool| {
        div()
            .flex()
            .when(headrow, |d| d.bg(well()))
            .when(!first, |d| d.border_t_1().border_color(seam()))
            .children(cells.iter().enumerate().map(|(i, c)| cell(c, align.get(i).copied().unwrap_or(Align::Left), headrow)))
    };
    div()
        .rounded(px(6.0))
        .overflow_hidden()
        .border_1()
        .border_color(seam())
        .flex()
        .flex_col()
        .child(row(head, true, true))
        .children(rows.iter().map(|r| row(r, false, false)))
}

fn block(b: &Block, n: usize) -> gpui::AnyElement {
    match b {
        Block::Heading(1, t) => div().pt(px(6.0)).child(text(t, 27.0, 34.0, ink(), FontWeight::SEMIBOLD)).into_any_element(),
        Block::Heading(2, t) => div().pt(px(14.0)).child(text(t, 20.0, 27.0, ink(), FontWeight::SEMIBOLD)).into_any_element(),
        // A third-level heading is a mono label, the instrument's voice.
        Block::Heading(3, t) => div()
            .pt(px(12.0))
            .font_family(style::mono())
            .text_size(px(11.0))
            .line_height(px(16.0))
            .text_color(ink2())
            .child(crate::md::inline(t).0.to_uppercase())
            .into_any_element(),
        Block::Heading(_, t) => div().pt(px(8.0)).child(text(t, BODY, LEADING, ink(), FontWeight::SEMIBOLD)).into_any_element(),
        Block::Para(t) => text(t, BODY, LEADING, ink(), FontWeight::NORMAL).into_any_element(),
        Block::Item { depth, marker, text: t } => {
            let lead = div().flex_none().w(px(22.0)).h(px(LEADING)).flex().items_center();
            let (lead, color) = match marker {
                Marker::Bullet => (lead.child(div().size(px(5.0)).bg(ink2())), ink()),
                Marker::Number(n) => (lead.child(label(n.clone(), ink3())), ink()),
                Marker::Task(done) => (
                    lead.child(
                        div()
                            .size(px(14.0))
                            .rounded(px(3.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_1()
                            .border_color(if *done { ink() } else { ink3() })
                            .when(*done, |d| d.bg(ink()).child(icon(Icon::Check, 10.0, paper()))),
                    ),
                    if *done { ink3() } else { ink() },
                ),
            };
            div().flex().pl(px(*depth as f32 * 22.0)).child(lead).child(div().flex_1().min_w_0().child(text(t, BODY, LEADING, color, FontWeight::NORMAL))).into_any_element()
        }
        Block::Quote(t) => div().flex().gap(px(14.0)).child(div().flex_none().w(px(2.0)).bg(ink3())).child(div().flex_1().min_w_0().py(px(2.0)).child(text(t, BODY, LEADING, ink2(), FontWeight::NORMAL))).into_any_element(),
        Block::Code { lang, lines } => code_block(lang, lines, n).into_any_element(),
        Block::Table { head, align, rows } => table(head, align, rows).into_any_element(),
        Block::Rule => div().py(px(8.0)).child(div().h(px(1.0)).bg(seam())).into_any_element(),
    }
}

/// The blocks in a column; `marks` (with strength `alpha`) are the ones a new version brought.
pub fn render(blocks: &[Block], marks: &[bool], alpha: f32) -> Div {
    let mut col = div().w_full().max_w(px(COLUMN)).px(px(44.0)).pt(px(36.0)).pb(px(56.0)).flex().flex_col().gap(px(12.0));
    for (n, b) in blocks.iter().enumerate() {
        let marked = alpha > 0.0 && marks.get(n).copied().unwrap_or(false);
        // Tight lists: an item follows the one before it closely.
        let tight = matches!(b, Block::Item { .. }) && n > 0 && matches!(blocks[n - 1], Block::Item { .. });
        let wrap = div().relative().when(tight, |d| d.mt(px(-8.0)));
        let wrap = if marked {
            wrap.child(div().absolute().top(px(-3.0)).bottom(px(-3.0)).left(px(-14.0)).right(px(-8.0)).rounded(px(4.0)).bg(mark(alpha * 0.14)))
                .child(div().absolute().top(px(-3.0)).bottom(px(-3.0)).left(px(-14.0)).w(px(3.0)).rounded(px(1.5)).bg(mark(alpha)))
        } else {
            wrap
        };
        col = col.child(wrap.child(block(b, n)));
    }
    if blocks.is_empty() {
        return col;
    }
    // The end of the document: a small square, as on a printed sheet.
    col.child(div().pt(px(20.0)).flex().justify_center().child(div().size(px(6.0)).bg(seam())))
}
