//! The bell: the top bar's notification module (its unread count and dot) and its dropdown: do not
//! disturb, clear all, the history grouped by app (newest first), and the agent's digest of what was
//! held. The history scrolls inside a fixed height, so the panel's size is known before it is drawn.
use super::panels::{nothing, Rows, HEAD, ROW, SEP};
use super::ui::{button_row, dim, glyph, key, label, line, rule, value, BELL, BELL_SLASH};
use crate::i18n::{self, Sentence};
use crate::notices::{BellRow, BellView};
use crate::topbar::{short, Bar, Module};
use crate::style;
use gpui::{div, img, prelude::*, px, AnyElement, Context, MouseButton, StyledImage};
use os_ui::icons::{icon, tip, Icon};

pub(crate) const PANEL_W: f32 = 400.0;
const GROUP_H: f32 = 28.0;
const NOTE_H: f32 = 46.0;
/// The history's height at most (it scrolls past that).
const LIST_MAX: f32 = 430.0;

impl Bar {
    /// The bell in the strip: a thin bell (crossed out during do not disturb), a dot while something is
    /// unread (red for an unread critical one) and the unread count.
    pub(crate) fn bell_module(&self, v: &BellView, cx: &mut Context<Self>) -> AnyElement {
        let glyph = div()
            .relative()
            // do not disturb: the bell with a slash across it (the bell dimmed behind the slash)
            .child(glyph(if v.dnd { BELL_SLASH } else { BELL }, BELL, style::text(), dim()))
            .when(v.unread > 0, |d| {
                // red: NEEDS-YOU (the notification corner dot, red only for a critical one)
                let ink = if v.critical { style::red() } else { style::text() };
                d.child(div().absolute().top(px(-1.0)).right(px(-2.0)).size(px(6.0)).rounded_full().bg(ink).border_1().border_color(style::bg()))
            })
            .into_any_element();
        let count = (v.unread > 0).then(|| (v.unread.min(99).to_string(), style::muted()));
        self.module(Module::Bell, glyph, count, cx)
    }

    pub(super) fn bell_panel(&mut self, v: &BellView, cx: &mut Context<Self>) -> Rows {
        let mut r = Rows::new();
        let dnd = v.dnd;
        let keys = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(key("bell-dnd", i18n::t("notif_dnd"), dnd).tooltip(tip(i18n::t("notif_dnd_tip"))).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.shell.update(cx, |shell, cx| {
                        shell.set_dnd(!dnd);
                        cx.notify();
                    });
                }),
            ))
            .child(self.focus_key(v.focus, v.focus_min, cx))
            .when(!v.groups.is_empty(), |d| {
                d.child(key("bell-clear", i18n::t("notif_clear"), false).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|bar, _, _, cx| {
                        cx.stop_propagation();
                        bar.shell.update(cx, |shell, cx| {
                            shell.notes_clear();
                            cx.notify();
                        });
                    }),
                ))
            });
        r.add(HEAD, line(label(i18n::t("notif_title"), style::muted()), keys));
        if v.groups.is_empty() {
            r.add(ROW, line(value(i18n::t("notif_empty"), style::faint()), nothing()));
            return r;
        }
        // The agent's digest of what was held (or, with nothing held, of what is unread).
        let waiting = if v.held > 0 { v.held } else { v.unread };
        if waiting > 0 {
            let words = if v.held > 0 { i18n::tf("notif_held", waiting) } else { i18n::tf("notif_unread", waiting) };
            let chip = button_row("bell-digest")
                .child(line(
                    div().flex().items_center().gap(px(10.0)).child(icon(Icon::Sparkles, 14.0, style::text())).child(value(i18n::t("notif_digest"), style::text())),
                    value(words, style::muted()),
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|bar, _, _, cx| {
                        cx.stop_propagation();
                        bar.shell.update(cx, |shell, cx| {
                            shell.notes_digest();
                            cx.notify();
                        });
                        bar.close(cx);
                    }),
                );
            r.add(ROW, chip);
        }
        r.add(SEP, rule());
        let mut list: Vec<AnyElement> = Vec::new();
        let mut h = 0.0;
        for (gi, g) in v.groups.iter().enumerate() {
            let fallback = || icon(Icon::Bell, 12.0, style::faint()).into_any_element();
            let app_icon = match &g.icon {
                Some(p) => img(p.clone()).size(px(14.0)).with_fallback(fallback).into_any_element(),
                None => fallback(),
            };
            let app = if g.app.is_empty() { i18n::t("notif_system").to_string() } else { g.app.sentence() };
            list.push(
                div()
                    .flex_none()
                    .h(px(GROUP_H))
                    .child(line(
                        div().flex().items_center().gap(px(8.0)).child(div().size(px(14.0)).flex().items_center().justify_center().child(app_icon)).child(label(short(&app, 32), style::muted())),
                        label(g.rows.len().to_string(), style::faint()),
                    ))
                    .into_any_element(),
            );
            h += GROUP_H;
            for (ri, row) in g.rows.iter().enumerate() {
                list.push(self.note_row(gi, ri, row, cx));
                h += NOTE_H;
            }
        }
        let list_h = h.min(LIST_MAX);
        r.add(list_h, div().id("bell-list").size_full().flex().flex_col().overflow_y_scroll().children(list));
        r
    }

    /// One notification: unread mark, summary and body, its action keys or its time, a remove key.
    fn note_row(&self, gi: usize, ri: usize, row: &BellRow, cx: &mut Context<Self>) -> AnyElement {
        let id = row.id;
        let default = row.default;
        let text = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            // red: NEEDS-YOU (an unread critical notification)
            .child(div().flex_none().size(px(5.0)).rounded_full().when(row.unread, |d| d.bg(if row.critical { style::red() } else { style::text() })))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(div().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::text()).child(row.summary.clone()))
                    .when(!row.body.is_empty(), |d| d.child(div().truncate().font_family(style::sans()).text_size(px(11.0)).text_color(style::faint()).child(row.body.clone()))),
            );
        let actions = row.keys.iter().take(2).enumerate().map(|(i, (k, l))| {
            let k = k.clone();
            key(format!("note-{id}-k{i}"), short(&l.sentence(), 12), false)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |bar, _, _, cx| {
                        cx.stop_propagation();
                        bar.shell.update(cx, |shell, cx| {
                            shell.note_action(id, &k);
                            cx.notify();
                        });
                    }),
                )
                .into_any_element()
        });
        let remove = div()
            .id(("note-x", id as usize))
            .size(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .tooltip(tip(i18n::t("close")))
            .child(icon(Icon::Close, 12.0, style::faint()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.shell.update(cx, |shell, cx| {
                        shell.note_remove(id);
                        cx.notify();
                    });
                }),
            );
        let right = div().flex().items_center().gap(px(6.0)).children(actions).child(value(row.at.clone(), style::faint())).child(remove);
        div()
            .flex_none()
            .h(px(NOTE_H))
            .child(
                button_row(format!("note-{gi}-{ri}"))
                    .when(!default, |d| d.cursor_default())
                    .child(line(text, right))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, _, _, cx| {
                            if default {
                                bar.shell.update(cx, |shell, cx| {
                                    shell.note_action(id, "default");
                                    cx.notify();
                                });
                            }
                        }),
                    ),
            )
            .into_any_element()
    }

    /// The bell's dropdown is left: what it showed has been seen.
    pub(crate) fn bell_seen(&self, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, cx| {
            shell.notes_read();
            cx.notify();
        });
    }
}

