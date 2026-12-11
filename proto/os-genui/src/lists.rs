//! Row components: List, KeyValue, Table, Timeline and Steps.
use crate::layout::{list_fit, row_text, LIST_GAP, LIST_ROW};
use crate::motion::marquee_speed;
use crate::props;
use crate::render::Ren;
use crate::text::{word, Word};
use crate::ops::{self, Arg, Op};
use crate::{GenuiHost, MenuExtra};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, SharedString};
use os_ui::style;
use serde_json::Value;

/// The gap between KeyValue rows: two facts in a tile get more air, so a strip reads as two lines
/// across its height rather than two lines at its top.
pub(crate) fn kv_gap(compact: bool, rows: usize) -> f32 {
    if compact && rows <= 2 { 18.0 } else { 8.0 }
}

impl<H: GenuiHost> Ren<'_, H> {
    fn cell(&self, text: String, size: f32) -> gpui::Div {
        let d = div().min_w_0().font_family(style::sans()).text_size(px(size)).text_color(self.pal().fg).child(text);
        if self.sc.compact {
            d.truncate()
        } else {
            d
        }
    }

    /// Rows, each led by the element's icon or a small dot. Right-click offers the host's item actions; in the focus view each row is a
    /// key that asks the agent about it.
    /// Inside a tile, `rotate` shows one item at a time and `marquee` scrolls items that overflow.
    /// With `tap` (a state key) and `do`, a row is a key: a press writes its index (0 = the first row)
    /// to `tap`, then runs `do` (ops.rs), as Cells' tap does.
    pub(crate) fn list(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        if let Some(rotator) = self.rotator(el, path, cx) {
            return rotator;
        }
        let compact = self.sc.compact;
        let pal = *self.pal();
        let mark = props::s(el, "icon");
        let marquee = marquee_speed(el).filter(|_| compact);
        let key = self.memory_key(el, path);
        let press = self.list_press(el);
        // The text's room in a row: the body less the mark (an icon or a dot) and its gap.
        let (bw, bh) = self.host.body();
        let room = bw - if mark.is_empty() { 4.0 } else { 14.0 } - 12.0;
        let items = props::strings(el, "items");
        if items.is_empty() && compact {
            let line = match props::text(el, "empty") {
                t if !t.is_empty() => t,
                _ => word(Word::Nothing, self.sc.lang).to_string(),
            };
            return crate::notice::notice(&pal, crate::Notice::Empty, &line, bh < 100.0).h(px(bh.min(160.0))).into_any_element();
        }
        // A tile shows the rows that fit whole; the last one counts the rest.
        let shown = if compact && marquee.is_none() { list_fit(bh, items.len()) } else { items.len() };
        let hidden = items.len() - shown;
        let rows: Vec<AnyElement> = items
            .into_iter()
            .take(shown)
            .enumerate()
            .map(|(i, t)| {
                let text = div().flex_1().min_w_0().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(pal.fg).child(t.clone());
                let more = (hidden > 0 && i + 1 == shown)
                    .then(|| div().flex_none().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(format!("+{hidden}")));
                let menu_text = t.clone();
                let row = div()
                    .id(SharedString::from(format!("li-{path}-{i}")))
                    .flex()
                    .when(compact, |d| d.items_center())
                    .when(!compact, |d| d.items_start())
                    .gap(px(12.0))
                    .child(match self.named_icon(mark, 14.0, pal.muted) {
                        Some(icon) if compact => div().flex_none().child(icon),
                        Some(icon) => div().flex_none().pt(px(3.0)).child(icon),
                        None if compact => div().flex_none().child(div().size(px(4.0)).rounded_full().bg(pal.faint)),
                        None => div().flex_none().pt(px(8.0)).child(div().size(px(4.0)).rounded_full().bg(pal.faint)),
                    })
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this: &mut H, _e, _w, _cx| this.on_menu(MenuExtra::Item(menu_text.clone()))));
                if let Some(speed) = marquee {
                    let line = div().flex_1().min_w_0().child(self.marquee(t, style::size::BODY, pal.fg, format!("{key}~marquee.{i}"), speed, room, cx));
                    return row.child(line).into_any_element();
                }
                if let Some((tap, todo)) = &press {
                    let mut ops = vec![Op::Set(vec![(tap.clone(), Arg::Lit(serde_json::json!(i)))])];
                    ops.extend(todo.iter().cloned());
                    let (artifact, id) = (self.sc.artifact.to_string(), format!("li-{path}-{i}"));
                    let row = if compact { row.h(px(LIST_ROW)).child(text.truncate().line_height(px(LIST_ROW))) } else { row.px(px(10.0)).py(px(8.0)).child(text) };
                    return row
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.key))
                        .active(move |s| s.bg(pal.key_hover))
                        .children(more)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this: &mut H, _e, _w, cx| {
                                // The tile under the list does not open: the press was the row's.
                                cx.stop_propagation();
                                this.on_ops(artifact.clone(), id.clone(), ops.clone(), cx);
                            }),
                        )
                        .into_any_element();
                }
                if compact {
                    return row.h(px(LIST_ROW)).child(text.truncate().line_height(px(LIST_ROW))).children(more).into_any_element();
                }
                row.px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.key))
                    .active(move |s| s.bg(pal.key_hover))
                    .child(text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this: &mut H, _e, _w, cx| {
                            cx.stop_propagation();
                            this.on_item(t.clone(), cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        div().flex().flex_col().gap(px(if compact { LIST_GAP } else { 4.0 })).children(rows).into_any_element()
    }

    /// A List's row key: its `tap` state key and `do` operations, when both are there and valid.
    fn list_press(&self, el: &Value) -> Option<(ops::Path, Vec<Op>)> {
        let tap = props::s(el, "tap");
        let todo = props::get(el, "do").map(ops::parse);
        match (tap, todo) {
            ("", None) => None,
            (tap, Some(Ok(todo))) if !tap.is_empty() => match ops::key_path(tap) {
                Ok(p) => Some((p, todo)),
                Err(why) => {
                    self.host.lint(crate::check::Lint::Action(format!("List tap: {why}")));
                    None
                }
            },
            (_, Some(Err(why))) => {
                self.host.lint(crate::check::Lint::Action(format!("List do: {why}")));
                None
            }
            _ => {
                self.host.lint(crate::check::Lint::Action("List: tap (a state key) and do go together".into()));
                None
            }
        }
    }

    pub(crate) fn key_value(&self, el: &Value, cx: &Context<H>) -> AnyElement {
        // `align: "start"`: the values start in a column just past the longest key (a list of what to
        // do, read across), instead of at the right edge.
        let start = props::s(el, "align") == "start";
        let key_w = start.then(|| {
            let ts = cx.text_system();
            let id = ts.resolve_font(&gpui::font(style::mono()));
            let size = style::size::LABEL;
            let width = |k: &str| self.sentence(k).chars().map(|c| ts.advance(id, px(size), c).map_or(size * 0.6, |a| f32::from(a.width))).sum::<f32>();
            props::items(el, "items").iter().map(|x| width(&props::display(&x["key"]))).fold(0.0, f32::max).ceil()
        });
        let rows = props::items(el, "items").iter().map(|x| {
            let value = div().min_w_0().font_family(style::sans()).text_size(px(14.0)).text_color(self.pal().fg).child(props::display(&x["value"]));
            let value = if start { value.flex_1() } else { value.text_right() };
            let key = self.label(&props::display(&x["key"])).flex_none().pt(px(2.0));
            div()
                .flex()
                .when(!start, |d| d.justify_between())
                .items_start()
                .gap_4()
                .child(match key_w {
                    Some(w) => key.w(px(w)),
                    None => key,
                })
                .child(if self.sc.compact { value.truncate() } else { value })
        });
        let n = props::items(el, "items").len();
        div().flex().flex_col().gap(px(kv_gap(self.sc.compact, n))).children(rows).into_any_element()
    }

    pub(crate) fn table(&self, el: &Value) -> AnyElement {
        let head = div().flex().gap_2().children(props::strings(el, "columns").into_iter().map(|c| div().flex_1().child(self.label(&c))));
        let rows = props::items(el, "rows").iter().map(|r| {
            let cells = r.as_array().map(|c| c.iter().map(props::display).collect::<Vec<_>>()).unwrap_or_default();
            div().flex().gap_2().children(cells.into_iter().map(|c| self.cell(c, 13.0).flex_1()))
        });
        div().flex().flex_col().gap(px(6.0)).child(head).children(rows).into_any_element()
    }

    /// `items`: strings or `{at, text}`; `now`: the current row, marked with the key-datum red.
    pub(crate) fn timeline(&self, el: &Value) -> AnyElement {
        let pal = *self.pal();
        let now = props::num(el, "now").map(|n| n as usize);
        // Now is the active row: the action colour.
        let now_ink = if props::demoted(el) { pal.fg } else { pal.hot() };
        let rows = props::items(el, "items").iter().enumerate().map(|(i, r)| {
            let (marker, ink) = match now {
                Some(n) if i == n => (now_ink, pal.fg),
                Some(n) if i < n => (pal.muted, pal.muted),
                Some(_) => (pal.off, pal.fg),
                None => (pal.muted, pal.fg),
            };
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(div().w(px(44.0)).flex_none().font_family(style::mono()).text_size(px(11.0)).text_color(pal.muted).child(props::display(&r["at"])))
                .child(div().size(px(7.0)).flex_none().rounded_full().bg(marker))
                .child(self.cell(row_text(r), style::size::BODY).flex_1().text_color(ink))
        });
        div().flex().flex_col().gap(px(8.0)).children(rows).into_any_element()
    }

    /// Steps in order: done ones are muted with a filled marker, `current` has a ring, later ones are faint.
    pub(crate) fn steps(&self, el: &Value) -> AnyElement {
        let pal = *self.pal();
        let current = props::num(el, "current").map_or(0, |n| n as usize);
        let rows = props::items(el, "items").iter().enumerate().map(|(i, r)| {
            let marker = div().size(px(9.0)).flex_none().rounded_full();
            let (marker, ink) = if i < current {
                (marker.bg(pal.muted), pal.muted)
            } else if i == current {
                (marker.border_1().border_color(pal.fg), pal.fg)
            } else {
                (marker.border_1().border_color(pal.faint), pal.faint)
            };
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(marker)
                .child(self.cell(row_text(r), style::size::BODY).flex_1().text_color(ink))
        });
        div().flex().flex_col().gap(px(8.0)).children(rows).into_any_element()
    }
}
