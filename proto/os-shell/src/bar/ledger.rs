//! The agent dropdown's second tab, TODAY: the activity ledger (ledger.rs) as a timeline, newest first.
//! Each row is the time, the act's icon, its label and target, and an undo key when the act can be
//! undone. Also the tab keys both tabs share and the offline rows of the agent tab.
use super::panels::{nothing, Rows, HEAD, ROW};
use super::ui::{key, label, line, value};
use crate::i18n;
use crate::ledger::Row;
use crate::offline::Offline;
use crate::style;
use crate::topbar::{agent_word, Bar, Snap};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::icons::{icon, tip, Icon};

pub(crate) const PANEL_W: f32 = 440.0;
const LIST_MAX: f32 = 440.0;

impl Bar {
    /// AGENT and TODAY: the two tabs of the agent dropdown (the panel morphs between their sizes).
    pub(super) fn agent_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = |id: &'static str, text: &'static str, ledger: bool, on: bool| {
            key(id, text, on).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.agent_ledger = ledger;
                    bar.model_pick = false;
                    cx.notify();
                }),
            )
        };
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(tab("ag-tab-agent", i18n::t("agent"), false, !self.agent_ledger))
            .child(tab("ag-tab-today", i18n::t("ledger_tab"), true, self.agent_ledger))
            .into_any_element()
    }

    /// Offline: the provider's reason and RETRY.
    pub(super) fn offline_row(&self, off: &Offline, cx: &mut Context<Self>) -> AnyElement {
        let retry = key("ag-retry", i18n::t("retry"), false).on_mouse_down(
            MouseButton::Left,
            cx.listener(|bar, _, _, cx| {
                cx.stop_propagation();
                bar.shell.update(cx, |shell, cx| {
                    shell.retry();
                    cx.notify();
                });
                bar.close(cx);
            }),
        );
        line(value(off.title(), style::red()), retry).into_any_element() // red: NEEDS-YOU (the provider refused)
    }

    /// Offline after the fallback: one row per provider tried, its words and its rest.
    pub(super) fn tried_rows(off: &Offline) -> Vec<AnyElement> {
        off.tried
            .iter()
            .map(|t| {
                let words = div().flex().gap(px(8.0)).child(value(t.name.clone(), style::text())).child(value(t.detail.clone(), style::muted()));
                line(words, value(t.rest(), style::faint())).into_any_element()
            })
            .collect()
    }

    pub(super) fn ledger_panel(&mut self, shell: &Snap, cx: &mut Context<Self>) -> Rows {
        let mut r = Rows::new();
        let (word, color) = agent_word(shell);
        r.add(HEAD, line(self.agent_tabs(cx), label(word, color)));
        if shell.ledger.is_empty() {
            r.add(ROW, line(value(i18n::t("ledger_empty"), style::faint()), nothing()));
            return r;
        }
        let rows: Vec<AnyElement> = shell.ledger.iter().map(|row| self.ledger_row(row, cx)).collect();
        let h = (rows.len() as f32 * ROW).min(LIST_MAX);
        r.add(h, div().id("ledger-list").size_full().flex().flex_col().overflow_y_scroll().children(rows));
        r
    }

    fn ledger_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let ink = if row.undone { style::faint() } else { style::text() };
        let left = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().flex_none().w(px(34.0)).child(value(row.time.clone(), style::faint())))
            .child(icon(row.act.icon(), 14.0, if row.undone { style::faint() } else { style::muted() }))
            .child(div().flex_none().font_family(style::sans()).text_size(px(12.0)).text_color(ink).child(row.act.label()))
            .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(row.target.clone()));
        let right = if row.can_undo {
            let call = row.call.clone();
            div()
                .id(gpui::ElementId::Name(format!("undo-{}", row.call).into()))
                .size(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.0))
                .border_1()
                .border_color(style::edge())
                .bg(style::key())
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .tooltip(tip(i18n::t("act_undo")))
                .child(icon(Icon::Undo, 13.0, style::text()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |bar, _, _, cx| {
                        cx.stop_propagation();
                        bar.shell.update(cx, |shell, cx| {
                            shell.ledger_undo(&call);
                            cx.notify();
                        });
                    }),
                )
                .into_any_element()
        } else if row.undone {
            label(i18n::t("act_undone"), style::faint()).into_any_element()
        } else {
            nothing()
        };
        div().flex_none().h(px(ROW)).child(line(left, right)).into_any_element()
    }
}
