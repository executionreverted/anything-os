//! Notes: the page a note tile is (an Input with `page`, `markdown` and `autosave`) and Markdown text
//! (a Text or Markdown element with `markdown: true`).
//!
//! A note is the tile body itself: no field frame. Until it is clicked it shows its text as Markdown
//! (os-ui md.rs, the scroll's reader: headings, emphasis, inline code, code blocks, bullet, numbered and
//! task lists, quotes, rules, links); a click opens the host's editor on the source, which keeps what is
//! typed: the host saves it a moment after the typing stops and when the editor lets go of the keyboard,
//! and Escape only leaves it. A task's box ticks its own source line; a link opens. Both views scroll
//! inside the note, the editor keeping its caret in sight. An empty note opens on its editor.
//!   {"type":"Input","props":{"key":"note","multiline":true,"markdown":true,"page":true,"autosave":true,
//!     "placeholder":"Write"}}
//!   {"type":"Text","props":{"text":"# Plan\n- [x] ship\n- [ ] tell Ada","markdown":true}}
use crate::interact::{tick, Change, Field, INPUT_AREA_H};
use crate::layout::{lines, Measure};
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{div, font, prelude::*, px, AnyElement, Context, FontWeight, InteractiveText, MouseButton, SharedString, StyledText};
use os_ui::md::{self, Block, Marker};
use os_ui::style;
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;

/// The note's text: the body size, and the row its editor and its rendered lines share (the host sets
/// its editor to these, so the text does not move when the note opens).
pub const SIZE: f32 = style::size::BODY;
pub const LH: f32 = 20.0;
/// A first-level heading: the Text component's large size.
const H1: f32 = style::size::LEAD;
const H1_LH: f32 = 24.0;
/// Between blocks, and between the items of one list.
const GAP: f32 = 8.0;
const ITEM_GAP: f32 = 4.0;
/// An item's marker column, and the indent of each nesting level.
const MARK_W: f32 = 22.0;
const INDENT: f32 = 16.0;
/// A code block: the Code component's type and padding.
const CODE_SIZE: f32 = 12.0;
const CODE_LH: f32 = 18.0;
const CODE_PAD: f32 = 10.0;
/// A quote's bar and the gap after it.
const BAR: f32 = 2.0;
const BAR_GAP: f32 = 12.0;

/// What a note shows: its editor while the user writes in it (and when it is empty or plain text), its
/// rendered Markdown otherwise.
pub fn shows_editor(markdown: bool, text: &str, editing: bool) -> bool {
    !markdown || editing || text.trim().is_empty()
}

/// The rows a note's editor shows in a box `h` px tall (it scrolls past them).
pub fn rows(h: f32) -> usize {
    ((h / LH).floor() as usize).max(1)
}

/// The height a note's rendered Markdown takes at `width` (what its scroll holds; a Text element with
/// `markdown` is measured with it).
pub fn height(text: &str, width: f32, m: &dyn Measure) -> f32 {
    let blocks = md::blocks_with(text, true);
    let mut h = 0.0;
    for (n, (b, _)) in blocks.iter().enumerate() {
        if n > 0 {
            h += if tight(&blocks, n) { ITEM_GAP } else { GAP };
        }
        h += block_h(b, width, m);
    }
    h
}

/// An item right after an item: a list's rows sit closer.
fn tight(blocks: &[(Block, usize)], n: usize) -> bool {
    n > 0 && matches!(blocks[n].0, Block::Item { .. }) && matches!(blocks[n - 1].0, Block::Item { .. })
}

fn block_h(b: &Block, width: f32, m: &dyn Measure) -> f32 {
    let body = |t: &str, w: f32| lines(m, &md::inline(t).0, SIZE, w, false) as f32 * LH;
    match b {
        Block::Heading(1, t) => lines(m, &md::inline(t).0, H1, width, false) as f32 * H1_LH,
        Block::Heading(2, t) => body(t, width),
        Block::Heading(..) => LH,
        Block::Para(t) => body(t, width),
        Block::Item { depth, text, .. } => body(text, width - MARK_W - *depth as f32 * INDENT),
        Block::Quote(t) => body(t, width - BAR - BAR_GAP),
        Block::Code { lines: l, .. } => l.len().max(1) as f32 * CODE_LH + 2.0 * CODE_PAD,
        Block::Table { rows, .. } => (rows.len() + 1) as f32 * LH,
        Block::Rule => 1.0,
    }
}

/// Where a rendered note's text came from: a click on a task box rewrites it, and a press that a box or
/// a link took (`taken`) does not open the editor.
#[derive(Clone)]
struct Source {
    artifact: String,
    key: String,
    text: Rc<str>,
    taken: Rc<Cell<bool>>,
}

impl<H: GenuiHost> Ren<'_, H> {
    /// A note: an Input with `page` (it takes the body's height) or `markdown` (rendered until clicked).
    pub(crate) fn note(&self, el: &Value, path: &str, mut field: Field, cx: &mut Context<H>) -> AnyElement {
        let page = props::flag(el, "page");
        let markdown = props::flag(el, "markdown");
        let h = if page { self.host.body().1.max(INPUT_AREA_H) } else { INPUT_AREA_H };
        field.multiline = true;
        field.rows = rows(h);
        let (artifact, key) = (field.artifact.clone(), field.key.clone());
        let text = field.value.clone();
        let placeholder = field.placeholder.clone();
        if shows_editor(markdown, &text, self.host.field_editing(&artifact, &key)) {
            if let Some(editor) = self.host.text_input(field, cx) {
                // The page under the last line opens the editor too (the caret stays where it was).
                return div()
                    .id(SharedString::from(format!("note-{path}")))
                    .h(px(h))
                    .min_w_0()
                    .cursor_text()
                    .child(editor)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this: &mut H, _e, _w, cx| {
                            cx.stop_propagation();
                            this.edit_field(artifact.clone(), key.clone(), cx);
                        }),
                    )
                    .into_any_element();
            }
        }
        let pal = *self.pal();
        let taken = Rc::new(Cell::new(false));
        let body = if text.trim().is_empty() {
            div().font_family(style::mono()).text_size(px(13.0)).text_color(pal.faint).child(self.sentence(&placeholder))
        } else {
            let source = Source { artifact: artifact.clone(), key: key.clone(), text: text.as_str().into(), taken: taken.clone() };
            self.markdown(&text, path, Some(source), cx)
        };
        let handle = self.host.scroll_handle(&format!("{artifact}#{key}"));
        let mut view = div().id(SharedString::from(format!("note-{path}"))).h(px(h)).min_w_0().overflow_y_scroll().cursor_text().child(body);
        if let Some(handle) = handle {
            // The wheel scrolls the note while there is more of it; at rest it scrolls the desktop.
            let over = handle.clone();
            view = view.track_scroll(&handle).on_scroll(move |_e, _w, cx| {
                if f32::from(over.max_offset().y) > 0.0 {
                    cx.stop_propagation();
                }
            });
        }
        view
            // The note takes its own presses: the tile under it does not open.
            .on_mouse_down(MouseButton::Left, cx.listener(|_this: &mut H, _e, _w, cx| cx.stop_propagation()))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this: &mut H, _e, _w, cx| {
                    if !taken.replace(false) {
                        this.edit_field(artifact.clone(), key.clone(), cx);
                    }
                }),
            )
            .into_any_element()
    }

    /// A Text or Markdown element with `markdown`: its text as Markdown blocks (read-only; links open).
    pub(crate) fn markdown_text(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        self.markdown(&props::text(el, "text"), path, None, cx).into_any_element()
    }

    /// Markdown blocks in the tile's inks. A note's `source` makes its task boxes tick the source.
    fn markdown(&self, text: &str, path: &str, source: Option<Source>, cx: &mut Context<H>) -> gpui::Div {
        let blocks = md::blocks_with(text, true);
        let mut col = div().w_full().min_w_0().flex().flex_col();
        for (n, (b, line)) in blocks.iter().enumerate() {
            let gap = if n == 0 { 0.0 } else if tight(&blocks, n) { ITEM_GAP } else { GAP };
            col = col.child(div().pt(px(gap)).min_w_0().child(self.md_block(b, *line, &format!("{path}.md{n}"), source.as_ref(), cx)));
        }
        col
    }

    fn md_block(&self, b: &Block, line: usize, id: &str, source: Option<&Source>, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        match b {
            Block::Heading(1, t) => self.md_text(t, H1, H1_LH, pal.fg, FontWeight::SEMIBOLD, id, source, cx),
            Block::Heading(2, t) => self.md_text(t, SIZE, LH, pal.fg, FontWeight::SEMIBOLD, id, source, cx),
            // A deeper heading is a mono label, the instrument's voice.
            Block::Heading(_, t) => div().h(px(LH)).flex().items_center().child(self.label(&md::inline(t).0)).into_any_element(),
            Block::Para(t) => self.md_text(t, SIZE, LH, pal.fg, FontWeight::NORMAL, id, source, cx),
            Block::Item { depth, marker, text: t } => {
                let mark = div().flex_none().w(px(MARK_W)).h(px(LH)).flex().items_center();
                let (mark, done) = match marker {
                    Marker::Bullet => (mark.child(div().size(px(4.0)).bg(pal.muted)), false),
                    Marker::Number(n) => (mark.child(div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(n.clone())), false),
                    Marker::Task(done) => (mark.child(self.md_task(*done, line, id, source, cx)), *done),
                };
                // A done task reads as the Checklist's: muted and struck through (its runs carry the strike).
                let (ink, shown) = if done { (pal.muted, format!("~~{t}~~")) } else { (pal.fg, t.clone()) };
                let words = div().flex_1().min_w_0().child(self.md_text(&shown, SIZE, LH, ink, FontWeight::NORMAL, id, source, cx));
                div().flex().pl(px(*depth as f32 * INDENT)).child(mark).child(words).into_any_element()
            }
            Block::Quote(t) => div()
                .flex()
                .gap(px(BAR_GAP))
                .child(div().flex_none().w(px(BAR)).self_stretch().rounded_full().bg(pal.faint))
                .child(div().flex_1().min_w_0().child(self.md_text(t, SIZE, LH, pal.muted, FontWeight::NORMAL, id, source, cx)))
                .into_any_element(),
            // The Code component's plate: mono on the key colour; long lines are cut, not wrapped.
            Block::Code { lines: l, .. } => div()
                .min_w_0()
                .overflow_hidden()
                .p(px(CODE_PAD))
                .rounded(px(10.0))
                .bg(pal.key)
                .font_family(style::mono())
                .text_size(px(CODE_SIZE))
                .line_height(px(CODE_LH))
                .text_color(pal.fg)
                .children(l.iter().map(|x| div().whitespace_nowrap().child(if x.is_empty() { " ".to_string() } else { x.clone() })))
                .into_any_element(),
            // A table: a label row over its rows, hairlines between them (no box around it).
            Block::Table { head, rows, .. } => {
                let cells = |r: &[String], head: bool| {
                    div().flex().gap(px(GAP)).children(r.iter().map(|c| {
                        let cell = div().flex_1().min_w_0().h(px(LH)).flex().items_center().overflow_hidden();
                        if head {
                            cell.child(self.label(&md::inline(c).0))
                        } else {
                            cell.child(div().truncate().font_family(style::sans()).text_size(px(SIZE)).text_color(pal.fg).child(md::inline(c).0))
                        }
                    }))
                };
                div()
                    .flex()
                    .flex_col()
                    .child(cells(head, true))
                    .children(rows.iter().map(|r| div().border_t_1().border_color(pal.rule).child(cells(r, false))))
                    .into_any_element()
            }
            // The Divider's hairline.
            Block::Rule => div().h(px(1.0)).w_full().bg(pal.rule).into_any_element(),
        }
    }

    /// A task's box: the Checklist's; in a note a press ticks the source line.
    fn md_task(&self, done: bool, line: usize, id: &str, source: Option<&Source>, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let tick = tick(done, &pal);
        let Some(src) = source.cloned() else { return tick.into_any_element() };
        div()
            .id(SharedString::from(format!("{id}-task")))
            .rounded(px(4.0))
            .cursor_pointer()
            .hover(move |s| s.bg(pal.key))
            .child(tick)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this: &mut H, _e, _w, cx| {
                    cx.stop_propagation();
                    src.taken.set(true);
                    if let Some(text) = md::toggle_task(&src.text, line) {
                        this.on_change(Change { artifact: src.artifact.clone(), key: src.key.clone(), value: Value::String(text), tell: None, commit: true }, cx);
                    }
                }),
            )
            .into_any_element()
    }

    /// One block's inline Markdown; its links open the way the tile's links do.
    #[allow(clippy::too_many_arguments)]
    fn md_text(&self, src: &str, size: f32, lh: f32, ink: gpui::Rgba, weight: FontWeight, id: &str, source: Option<&Source>, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let (text, runs, links) = md::inline_links(src);
        let base = gpui::Font { weight, ..font(style::sans()) };
        let styled: StyledText = md::styled_runs(text, &runs, base, font(style::mono()), ink.into(), pal.muted.into(), pal.key.into());
        let d = div().min_w_0().text_size(px(size)).line_height(px(lh)).text_color(ink);
        if links.is_empty() {
            return d.child(styled).into_any_element();
        }
        let (ranges, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
        let host = cx.entity().downgrade();
        let artifact = self.sc.artifact.to_string();
        let taken = source.map(|s| s.taken.clone());
        let text = InteractiveText::new(SharedString::from(format!("{id}-links")), styled).on_click(ranges, move |ix, _w, app| {
            if let Some(t) = &taken {
                t.set(true);
            }
            let (artifact, url) = (artifact.clone(), urls[ix].clone());
            let _ = host.update(app, |h, cx| h.on_url(artifact, url, cx));
        });
        d.child(text).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::FixedMeasure;

    #[test]
    fn a_note_opens_on_its_editor_only_while_written_or_empty() {
        assert!(!shows_editor(true, "# Plan", false), "rendered at rest");
        assert!(shows_editor(true, "# Plan", true), "the source while the user writes");
        assert!(shows_editor(true, "  \n", false), "an empty note is ready to type into");
        assert!(shows_editor(false, "# Plan", false), "a plain note is always its editor");
    }

    #[test]
    fn rows_follow_the_box() {
        assert_eq!(rows(74.0), 3);
        assert_eq!(rows(258.0), 12);
        assert_eq!(rows(5.0), 1);
    }

    #[test]
    fn rendered_height_counts_blocks_and_their_gaps() {
        let m = FixedMeasure::default();
        // One short paragraph is one row.
        assert_eq!(height("Süt al", 300.0, &m), LH);
        // A heading, a gap, two tight items.
        let h = height("# Liste\n- [ ] çay\n- [x] şeker", 300.0, &m);
        assert_eq!(h, H1_LH + GAP + LH + ITEM_GAP + LH);
        // Kept line breaks are rows; a long line wraps.
        assert_eq!(height("bir\niki\nüç", 300.0, &m), 3.0 * LH);
        assert!(height(&"kelime ".repeat(40), 200.0, &m) > 4.0 * LH);
        // A code block: its lines and its padding.
        assert_eq!(height("```\na\nb\n```", 300.0, &m), 2.0 * CODE_LH + 2.0 * CODE_PAD);
    }
}
