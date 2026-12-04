//! A workspace's tile history (tilehist.rs) as the bar's dropdown, grown out of the workspace's tab
//! (`Module::History`, opened from the tab menu's History row, wsmenu.rs). The head names the workspace
//! and carries the undo and redo keys (Ctrl+Z / Ctrl+Shift+Z on the desktop); the list below scrolls,
//! newest first: the time, the kind's icon, the tile's title, who did it (the agent's icon carries the
//! prompt it answered as a tooltip) and a key: undo, restore for a removed tile, redo for an undone event
//! a redo can bring back. The newest event that stands has a dot (where Ctrl+Z acts); events a redo
//! brings back are dimmed above it. No motion of its own: the dropdown's morph is the bar's.
use super::panels::{nothing, Rows, HEAD, ROW};
use super::ui::{label, line, value};
use super::wstabs::hue_mark;
use crate::i18n::Upper;
use crate::tilehist::{Kind, Row, Who};
use crate::topbar::{Bar, Snap};
use crate::{i18n, style};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, Rgba};
use os_ui::icons::{icon, tip, Icon};

pub(crate) const PANEL_W: f32 = 440.0;
const LIST_MAX: f32 = 440.0;
const FOOT: f32 = 26.0;
const KEY: f32 = 26.0;

/// What a row's key does.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum RowKey {
    Undo,
    /// Undo of a removal: the tile comes back from the attic.
    Restore,
    Redo,
    None,
}

/// The key a row offers.
pub(crate) fn row_key(r: &Row) -> RowKey {
    if r.can_undo {
        if r.kind == Kind::Remove { RowKey::Restore } else { RowKey::Undo }
    } else if r.redoable {
        RowKey::Redo
    } else {
        RowKey::None
    }
}

impl Bar {
    /// An icon key; a disabled one is drawn faint and takes no click.
    fn hist_key(&self, id: String, ic: Icon, words: &'static str, on: bool, cx: &mut Context<Self>, run: impl Fn(&mut crate::Shell) + 'static) -> AnyElement {
        let k = div()
            .id(gpui::ElementId::Name(id.into()))
            .flex_none()
            .size(px(KEY))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.0))
            .border_1()
            .border_color(style::edge())
            .bg(style::key())
            .tooltip(tip(i18n::t(words)))
            .child(icon(ic, 13.0, if on { style::text() } else { style::faint() }));
        if !on {
            return k.into_any_element();
        }
        k.cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.shell.update(cx, |shell, cx| {
                        run(shell);
                        cx.notify();
                    });
                }),
            )
            .into_any_element()
    }

    /// The history dropdown of workspace `ws` (its index). None when the workspace is gone.
    pub(super) fn history_panel(&mut self, ws: i64, shell: &Snap, cx: &mut Context<Self>) -> Option<Rows> {
        let tab = shell.workspaces.iter().find(|t| t.index == ws)?;
        let name = tab.name.clone();
        let (rows, (can_undo, can_redo)) = self.shell.update(cx, |s, _| (s.hist_rows(&name), s.hist_can(&name)));
        let mut r = Rows::new();
        let title = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(hue_mark(tab))
            .child(value(tab.label.upper(), style::text()))
            .child(label(i18n::t("th_title"), style::muted()));
        let (wu, wr) = (name.clone(), name.clone());
        let keys = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(self.hist_key(format!("hist-undo-{ws}"), Icon::Undo, "th_undo_key", can_undo, cx, move |s| {
                s.hist_undo(&wu, None);
            }))
            .child(self.hist_key(format!("hist-redo-{ws}"), Icon::Redo, "th_redo_key", can_redo, cx, move |s| {
                s.hist_redo(&wr, None);
            }));
        r.add(HEAD + 4.0, line(title, keys));
        if rows.is_empty() {
            r.add(ROW, line(value(i18n::t("th_empty"), style::faint()), nothing()));
            return Some(r);
        }
        let list: Vec<AnyElement> = rows.iter().map(|row| self.hist_row(ws, &name, row, cx)).collect();
        let h = (list.len() as f32 * ROW).min(LIST_MAX);
        r.add(h, div().id(gpui::ElementId::Name(format!("hist-list-{ws}").into())).size_full().flex().flex_col().overflow_y_scroll().children(list));
        r.add(FOOT, line(label(i18n::t("th_keys"), style::faint()), nothing()));
        Some(r)
    }

    fn hist_row(&self, ws: i64, name: &str, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        // Undone rows are dimmed: those a redo brings back a step, the rest (a new event came after) more.
        let (ink, soft): (Rgba, Rgba) = if row.undone { (style::faint(), style::faint()) } else { (style::text(), style::muted()) };
        let seq = row.seq;
        let who_words = match (row.who, &row.prompt) {
            (Who::Agent, Some(p)) => format!("{} · “{p}”", i18n::t("th_by_agent")),
            (Who::Agent, None) => i18n::t("th_by_agent").to_string(),
            (Who::User, _) => i18n::t("th_by_you").to_string(),
        };
        let dot = div().flex_none().w(px(6.0)).h(px(6.0)).rounded_full().when(row.cursor, |d| d.bg(style::text()));
        let kind = div()
            .id(gpui::ElementId::Name(format!("hist-kind-{ws}-{seq}").into()))
            .flex_none()
            .tooltip(tip(row.kind.label()))
            .child(icon(row.kind.icon(), 14.0, soft));
        let who = div()
            .id(gpui::ElementId::Name(format!("hist-who-{ws}-{seq}").into()))
            .flex_none()
            .tooltip(tip(who_words))
            .child(icon(if row.who == Who::Agent { Icon::Sparkles } else { Icon::User }, 12.0, style::faint()));
        let left = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(dot)
            .child(div().flex_none().w(px(44.0)).child(value(row.ago.clone(), style::faint())))
            .child(kind)
            .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(ink).child(row.title.clone()))
            .child(who);
        let ws_name = name.to_string();
        let right = match row_key(row) {
            RowKey::Undo => self.hist_key(format!("hist-u-{ws}-{seq}"), Icon::Undo, "act_undo", true, cx, move |s| {
                s.hist_undo(&ws_name, Some(seq));
            }),
            RowKey::Restore => self.hist_key(format!("hist-r-{ws}-{seq}"), Icon::Restore, "th_restore", true, cx, move |s| {
                s.hist_undo(&ws_name, Some(seq));
            }),
            RowKey::Redo => self.hist_key(format!("hist-x-{ws}-{seq}"), Icon::Redo, "th_redo_key", true, cx, move |s| {
                s.hist_redo(&ws_name, Some(seq));
            }),
            RowKey::None if row.undone => label(i18n::t("act_undone"), style::faint()).into_any_element(),
            RowKey::None => nothing(),
        };
        div().flex_none().h(px(ROW)).child(line(left, right)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: Kind, can_undo: bool, undone: bool, redoable: bool) -> Row {
        Row { seq: 1, kind, who: Who::User, title: "t".into(), prompt: None, ago: String::new(), undone, redoable, can_undo, cursor: false }
    }

    #[test]
    fn each_row_offers_the_key_it_can_run() {
        assert_eq!(row_key(&row(Kind::Edit, true, false, false)), RowKey::Undo);
        assert_eq!(row_key(&row(Kind::Remove, true, false, false)), RowKey::Restore, "a removed tile is restored");
        assert_eq!(row_key(&row(Kind::Layout, false, true, true)), RowKey::Redo);
        assert_eq!(row_key(&row(Kind::Add, false, true, false)), RowKey::None, "undone and past a new event");
    }
}
