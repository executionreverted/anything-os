//! Artifacts: the scrolls the agent wrote (os-docs, ~/artifacts/docs/<id>/) in an Island top segment
//! that morphs out of the dock. The key sits on the orb's upper-right rim (beside the recent
//! conversations' lower-right key and the microphone's lower-left one), with a dot while a scroll is
//! unread. The panel lists them pinned first, then newest (title, kind, versions, age); typing filters,
//! Up/Down move, Enter or a click opens one as a scroll (os-scroll), Esc closes. Right click (F2,
//! Delete) gives a row its keys: pin, rename, delete to the attic (two presses), and ask the agent to
//! edit it (the input opens with a reference to it).
//!
//! The list is read when the panel opens and when os-mcp says it changed (`/artifacts-reload` in the
//! inbox); `/scroll <id>` (the agent's artifact_show) opens one. A scroll counts as read once opened:
//! the version time each was last opened at is kept in `artifacts-seen.json` in the shell's state.
use crate::fx::Fx;
use crate::i18n::{self, Sentence};
use crate::island::{slab_el, Target};
use crate::{clipboard, session_file, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_docs::{Meta, Store};
use os_ui::icons::{icon, tip, Icon};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

/// Rows shown at most.
const ROWS: usize = 8;
const ROW_H: f32 = 40.0;
const HEAD_H: f32 = 44.0;
const FOOT_H: f32 = 36.0;
const PAD: f32 = 6.0;
const MAX_W: f32 = 560.0;
/// A row's action key.
const ACT: f32 = 24.0;
/// The source of the catalog's artifacts tile: the same list, in the same order (os-mcp scrolls.rs).
const ARTIFACTS_SOURCE: &str = "os-mcp artifacts-list";

/// A row's own state: its action keys (DELETE armed by a first press), or its title being edited.
#[derive(Clone, Debug, PartialEq)]
enum Edit {
    Actions { id: String, armed: bool },
    Rename { id: String, text: String },
}

impl Edit {
    fn id(&self) -> &str {
        match self {
            Edit::Actions { id, .. } | Edit::Rename { id, .. } => id,
        }
    }
}

pub(crate) struct Artifacts {
    pub open: bool,
    query: String,
    sel: usize,
    entries: Vec<Meta>,
    edit: Option<Edit>,
    /// A line in the footer (why something did nothing), until the selection moves.
    note: Option<&'static str>,
    /// Id -> the version time it was last opened at.
    seen: HashMap<String, u64>,
    loaded: bool,
}

/// The upper-right place on the orb's rim for a `size` px key (left, top), mirroring the conversations'
/// key (lower right) and the microphone's (lower left): 0.76 of the well's radius along each axis.
pub(crate) fn rim_key_at(orb_cx: f32, orb_cy: f32, well: f32, size: f32) -> (f32, f32) {
    let at = well / 2.0 * 0.76;
    (orb_cx + at - size / 2.0, orb_cy - at - size / 2.0)
}

/// The documents matching `query`, in the store's order (pinned first, then newest), at most ROWS.
fn filtered<'a>(entries: &'a [Meta], query: &str) -> Vec<&'a Meta> {
    entries.iter().filter(|m| os_docs::matches(m, query.trim(), i18n::lower)).take(ROWS).collect()
}

/// A document is unread while its newest version is newer than the one last opened.
fn is_unread(m: &Meta, seen: &HashMap<String, u64>) -> bool {
    seen.get(&m.id).map_or(true, |at| m.updated > *at)
}

fn seen_file() -> PathBuf {
    session_file().with_file_name("artifacts-seen.json")
}

fn read_seen() -> HashMap<String, u64> {
    std::fs::read_to_string(seen_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

impl Artifacts {
    pub fn new() -> Self {
        Self { open: false, query: String::new(), sel: 0, entries: Vec::new(), edit: None, note: None, seen: HashMap::new(), loaded: false }
    }

    fn shown(&self) -> Vec<&Meta> {
        filtered(&self.entries, &self.query)
    }

    fn selected_id(&self) -> Option<String> {
        self.shown().get(self.sel).map(|m| m.id.clone())
    }

    /// Reads the list again; the selection stays on the same document.
    fn refresh(&mut self) {
        let keep = self.selected_id();
        self.entries = Store::open_default().list();
        if !self.loaded {
            self.seen = read_seen();
            self.loaded = true;
        }
        let shown = self.shown();
        self.sel = keep.and_then(|id| shown.iter().position(|m| m.id == id)).unwrap_or(self.sel).min(shown.len().saturating_sub(1));
        if self.edit.as_ref().is_some_and(|e| !self.entries.iter().any(|m| m.id == e.id())) {
            self.edit = None;
        }
    }

    pub fn unread(&self) -> bool {
        self.entries.iter().any(|m| is_unread(m, &self.seen))
    }

    /// Marks a document read at its newest version (and forgets ones that are gone).
    fn mark_seen(&mut self, id: &str) {
        let Some(m) = self.entries.iter().find(|m| m.id == id) else { return };
        self.seen.insert(id.to_string(), m.updated);
        let ids: std::collections::HashSet<&str> = self.entries.iter().map(|m| m.id.as_str()).collect();
        self.seen.retain(|k, _| ids.contains(k.as_str()));
        let path = seen_file();
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string(&self.seen).unwrap_or_default();
        if std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
            log::warn!("[artifacts] could not save what was read");
        }
    }

    fn select(&mut self, i: usize) {
        if i != self.sel {
            self.sel = i;
            self.note = None;
            if self.edit.as_ref().is_some_and(|e| Some(e.id()) != self.selected_id().as_deref()) {
                self.edit = None;
            }
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.edit = None;
        self.note = None;
    }
}

impl Shell {
    /// `/artifacts-reload`: os-mcp changed the list (the key's dot and an open panel follow).
    pub(crate) fn reload_artifacts(&mut self) {
        self.artifacts.refresh();
        // Artifacts tiles (os-mcp kits/library.rs) read the list now rather than at their next poll:
        // a document that arrived blooms its tile at once.
        let tiles: Vec<String> = self
            .canvas
            .views
            .iter()
            .filter(|(_, v)| v.source.as_ref().and_then(|s| s["command"].as_str()) == Some(ARTIFACTS_SOURCE))
            .map(|(id, _)| id.clone())
            .collect();
        for id in tiles {
            self.sources.refresh_now(&id);
        }
    }

    /// `/artifacts`, the key: opens the panel (reading the list again) or closes it.
    pub(crate) fn toggle_artifacts(&mut self) {
        if self.artifacts.open {
            self.artifacts.close();
            return;
        }
        self.close_launcher();
        self.close_input();
        self.settings_open = false;
        self.island.keysheet.open = false;
        self.island.catalog.open = false;
        if self.island.tape.open {
            self.close_tape();
        }
        self.island.sessions.close();
        self.desk.menu = None;
        let a = &mut self.artifacts;
        a.query.clear();
        a.sel = 0;
        a.edit = None;
        a.note = None;
        a.refresh();
        a.open = true;
        self.desk.focus_input = Some(false);
        self.fx(Fx::MenuOpen, None);
    }

    /// The panel gives way to anything else that opens on the Island (the input, the launcher, a
    /// panel): it closes rather than keep the keyboard under them.
    pub(crate) fn artifacts_live(&mut self) -> bool {
        let other = self.desk.typing
            || self.island.launcher.open
            || self.settings_open
            || self.island.sessions.open
            || self.island.tape.open
            || self.island.catalog.open
            || self.island.keysheet.open;
        if other && self.artifacts.open {
            self.artifacts.close();
        }
        self.artifacts.open
    }

    /// Whether the key shows its unread dot (the list is read the first time it is asked).
    pub(crate) fn artifacts_unread(&mut self) -> bool {
        if !self.artifacts.loaded {
            self.artifacts.refresh();
        }
        self.artifacts.unread()
    }

    /// `/scroll <id>` and Enter: opens a document as a scroll (os-scroll), marking it read.
    pub(crate) fn show_scroll(&mut self, id: &str) {
        if !os_docs::id_ok(id) {
            log::warn!("[artifacts] not a document id: {id}");
            return;
        }
        if !self.artifacts.entries.iter().any(|m| m.id == id) {
            self.artifacts.refresh();
        }
        if !self.artifacts.entries.iter().any(|m| m.id == id) {
            log::info!("[artifacts] no document {id}");
            return;
        }
        self.artifacts.mark_seen(id);
        // The id is a checked slug (a-z, 0-9, -): safe on the command line.
        crate::apps::spawn(&format!("os-scroll {id}"));
    }

    fn art_open_row(&mut self, i: usize) {
        let Some(id) = self.artifacts.shown().get(i).map(|m| m.id.clone()) else { return };
        self.artifacts.close();
        self.fx(Fx::MenuSelect, None);
        self.show_scroll(&id);
    }

    fn art_pin_row(&mut self, id: &str) {
        let pinned = self.artifacts.entries.iter().find(|m| m.id == id).is_some_and(|m| m.pinned);
        if Store::open_default().set_pinned(id, !pinned).is_err() {
            self.artifacts.note = Some("art_failed");
        }
        self.artifacts.refresh();
    }

    fn art_rename_row(&mut self, id: &str, title: &str) {
        if Store::open_default().rename(id, title).is_err() {
            self.artifacts.note = Some("art_failed");
        }
        self.artifacts.refresh();
    }

    /// Moves a document with all its versions to the attic.
    fn art_delete_row(&mut self, id: &str) {
        let Ok(dir) = Store::open_default().dir(id) else { return };
        match crate::attic::discard(&dir, "deleted from the artifacts panel") {
            Ok(_) => {
                self.artifacts.edit = None;
                self.artifacts.note = Some("art_deleted");
            }
            Err(e) => {
                log::warn!("[artifacts] {id}: {e}");
                self.artifacts.note = Some("art_failed");
            }
        }
        self.artifacts.refresh();
    }

    /// Opens the input with a reference to the document, for the user to say what to change.
    fn art_ask_about(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(m) = self.artifacts.entries.iter().find(|m| m.id == id) else { return };
        let prefill = i18n::t("art_ask_prefill").replacen("{}", &m.title, 1).replacen("{}", id, 1);
        self.artifacts.close();
        self.open_input();
        self.with_input(cx, move |input, window, cx| input.set_text(prefill, window, cx));
    }

    fn art_edit_row(&mut self, i: usize, rename: bool) {
        let a = &mut self.artifacts;
        let Some(m) = a.shown().get(i).map(|m| (m.id.clone(), m.title.clone())) else { return };
        a.edit = Some(if rename { Edit::Rename { id: m.0, text: m.1 } } else { Edit::Actions { id: m.0, armed: false } });
        a.sel = i;
        a.note = None;
    }

    /// Keys while the panel is open (it takes every key).
    pub(crate) fn artifacts_key(&mut self, key: &str, typed: Option<&str>) {
        let a = &mut self.artifacts;
        if let Some(Edit::Rename { id, text }) = a.edit.as_mut() {
            match key {
                "escape" => a.edit = None,
                "enter" => {
                    let (id, text) = (id.clone(), text.clone());
                    a.edit = None;
                    self.art_rename_row(&id, &text);
                }
                "backspace" => {
                    text.pop();
                }
                _ => {
                    if let Some(ch) = typed.filter(|_| text.chars().count() < os_docs::TITLE_MAX) {
                        text.push_str(ch);
                    }
                }
            }
            return;
        }
        let rows = a.shown().len().max(1);
        let sel = a.sel.min(rows - 1);
        match key {
            "escape" if a.edit.is_some() => a.edit = None,
            "escape" => a.close(),
            "enter" => self.art_open_row(sel),
            "up" => a.select((sel + rows - 1) % rows),
            "down" | "tab" => a.select((sel + 1) % rows),
            "f2" => self.art_edit_row(sel, true),
            "delete" => match a.edit.clone() {
                Some(Edit::Actions { id, armed: true }) => self.art_delete_row(&id),
                _ => {
                    if let Some(id) = a.selected_id() {
                        a.edit = Some(Edit::Actions { id, armed: true });
                        a.note = Some("art_armed");
                    }
                }
            },
            "backspace" => {
                if a.query.pop().is_some() {
                    a.sel = 0;
                    a.edit = None;
                }
            }
            _ => {
                if let Some(ch) = typed {
                    a.query.push_str(ch);
                    a.sel = 0;
                    a.edit = None;
                    a.note = None;
                    self.fx(if ch == " " { Fx::KeySpace } else { Fx::Key }, None);
                }
            }
        }
    }

    /// The panel's size in the Island (None while closed).
    pub(crate) fn artifacts_target(&mut self, vw: f32) -> Option<Target> {
        if !self.artifacts_live() {
            return None;
        }
        Some(Target::new((vw - 120.0).min(MAX_W), panel_h(self.artifacts.shown().len()), style::RADIUS_PANEL))
    }

    /// The artifacts key on the orb's rim, `size` px round at (`left`, `top`) in the dock: a scroll
    /// icon, with a dot while something is unread.
    pub(crate) fn render_artifacts_key(&mut self, left: f32, top: f32, size: f32, cx: &mut Context<Self>) -> AnyElement {
        let open = self.artifacts.open;
        let unread = self.artifacts_unread();
        div()
            .id("orb-artifacts")
            .absolute()
            .left(px(left))
            .top(px(top))
            .size(px(size))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(if open { style::key_hover() } else { style::key() })
            .border_1()
            .border_color(if open { style::edge_lit() } else { style::edge() })
            .cursor_pointer()
            .hover(|s| s.border_color(style::edge_lit()))
            .tooltip(tip(i18n::t(if unread { "art_key_unread" } else { "art_key" }).to_string()))
            .child(icon(Icon::ScrollText, 11.0, style::text()))
            .when(unread, |d| d.child(div().absolute().top(px(-1.0)).right(px(-1.0)).size(px(6.0)).rounded_full().bg(style::accent())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.toggle_artifacts();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    pub(crate) fn render_artifacts(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let a = &mut self.artifacts;
        let n = a.shown().len();
        a.sel = a.sel.min(n.saturating_sub(1));
        let a = &self.artifacts;
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let caret = || div().flex_none().w(px(2.0)).h(px(16.0)).bg(style::text());
        let head = div()
            .h(px(HEAD_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(icon(Icon::ScrollText, 13.0, style::faint()))
            .child(if a.query.is_empty() {
                div().flex_1().flex().items_center().gap(px(6.0)).child(caret()).child(mono(11.0, style::muted(), i18n::t("art_find").to_string()))
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .child(div().truncate().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(a.query.clone()))
                    .child(caret())
            })
            .child(mono(10.0, style::faint(), i18n::t("esc_close").to_string()));

        let shown = a.shown();
        let mut list = div().relative().flex().flex_col();
        if shown.is_empty() {
            let why = if a.query.trim().is_empty() { "art_none" } else { "launcher_no_match" };
            list = list.child(div().h(px(ROW_H)).px(px(12.0)).flex().items_center().font_family(style::sans()).text_size(px(13.0)).text_color(style::muted()).child(i18n::t(why)));
        }
        for (i, m) in shown.iter().enumerate() {
            let unread = is_unread(m, &a.seen);
            let edit = a.edit.as_ref().filter(|e| e.id() == m.id);
            let title = match edit {
                Some(Edit::Rename { text, .. }) => div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .child(div().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(text.clone()))
                    .child(caret()),
                _ => div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(if unread { style::text() } else { style::muted() }).child(m.title.clone()),
            };
            let meta = match edit {
                Some(Edit::Actions { armed, .. }) => self.art_row_keys(&m.id, m.pinned, *armed, cx).into_any_element(),
                Some(Edit::Rename { .. }) => mono(10.0, style::faint(), "↵".into()).into_any_element(),
                None => {
                    let age = clipboard::age(UNIX_EPOCH + Duration::from_secs(m.updated)).sentence();
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .when(m.pinned, |d| d.child(icon(Icon::Pin, 11.0, style::faint())))
                        .child(mono(10.0, style::faint(), format!("V{}", m.versions)))
                        .child(div().w(px(30.0)).flex().justify_end().child(mono(10.0, style::faint(), age)))
                        .into_any_element()
                }
            };
            let id = m.id.clone();
            list = list.child(
                div()
                    .id(("artifact", i))
                    .h(px(ROW_H))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        let a = &mut this.artifacts;
                        if *hovered && a.sel != i && !matches!(a.edit, Some(Edit::Rename { .. })) {
                            a.select(i);
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            if !matches!(this.artifacts.edit, Some(Edit::Rename { .. })) {
                                this.art_open_row(i);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _e, _w, cx| {
                            if this.artifacts.edit.as_ref().is_some_and(|e| e.id() == id) {
                                this.artifacts.edit = None;
                            } else {
                                this.art_edit_row(i, false);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .size(px(22.0))
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::FileText, 14.0, style::faint()))
                            .when(unread, |d| d.child(div().absolute().top(px(2.0)).right(px(1.0)).size(px(5.0)).rounded_full().bg(style::accent()))),
                    )
                    .child(title)
                    .child(meta),
            );
        }
        let foot = self.artifacts_footer();
        div()
            .size_full()
            .relative()
            .p(px(PAD))
            .when(!shown.is_empty(), |d| d.child(slab_el(PAD, PAD, PAD + HEAD_H + a.sel as f32 * ROW_H, ROW_H)))
            .child(head)
            .child(list)
            .child(foot)
            .into_any_element()
    }

    /// A row's icon keys: pin, rename, delete (red while hovered or armed) and ask the agent.
    fn art_row_keys(&self, id: &str, pinned: bool, armed: bool, cx: &mut Context<Self>) -> gpui::Div {
        let key = |name: &'static str, glyph: Icon, ink: gpui::Rgba, words: &'static str| {
            div()
                .id(name)
                .flex_none()
                .size(px(ACT))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(style::RADIUS_KEY_SMALL))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .hover(|s| s.border_color(style::edge_lit()))
                .tooltip(tip(i18n::t(words).to_string()))
                .child(icon(glyph, 12.0, ink))
        };
        let (pin, rename, delete, ask) = (id.to_string(), id.to_string(), id.to_string(), id.to_string());
        let stop = |cx: &mut Context<Self>| {
            cx.stop_propagation();
            cx.notify();
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(key("art-pin", if pinned { Icon::PinOff } else { Icon::Pin }, style::text(), if pinned { "art_unpin" } else { "art_pin" }).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.art_pin_row(&pin);
                    stop(cx);
                }),
            ))
            .child(key("art-rename", Icon::Rename, style::text(), "art_rename").on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    let a = &mut this.artifacts;
                    let text = a.entries.iter().find(|m| m.id == rename).map(|m| m.title.clone()).unwrap_or_default();
                    a.edit = Some(Edit::Rename { id: rename.clone(), text });
                    stop(cx);
                }),
            ))
            .child(
                key("art-delete", Icon::Trash, if armed { style::red() } else { style::text() }, if armed { "art_delete_again" } else { "art_delete" })
                    .when(armed, |k| k.border_color(style::red())) // red: DESTRUCTIVE
                    .hover(|s| s.border_color(style::red())) // red: DESTRUCTIVE
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            match this.artifacts.edit {
                                Some(Edit::Actions { armed: true, .. }) => this.art_delete_row(&delete),
                                _ => {
                                    this.artifacts.edit = Some(Edit::Actions { id: delete.clone(), armed: true });
                                    this.artifacts.note = Some("art_armed");
                                }
                            }
                            stop(cx);
                        }),
                    ),
            )
            .child(key("art-ask", Icon::Sparkles, style::agent(), "art_ask").on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.art_ask_about(&ask, cx);
                    stop(cx);
                }),
            ))
    }

    /// Under a hairline: a note, the rename hint, or the selected document's summary.
    fn artifacts_footer(&self) -> gpui::Div {
        let a = &self.artifacts;
        let (glyph, ink, text) = match (a.note, a.edit.as_ref(), a.shown().get(a.sel)) {
            (Some(note), _, _) => (Icon::Info, style::text(), i18n::t(note).to_string()),
            (None, Some(Edit::Rename { .. }), _) => (Icon::Rename, style::muted(), i18n::t("art_rename_hint").to_string()),
            (None, _, Some(m)) if !m.summary.is_empty() => (Icon::Sparkles, style::muted(), m.summary.clone()),
            (None, _, Some(_)) => (Icon::Info, style::faint(), i18n::t("art_hint").to_string()),
            (None, _, None) => (Icon::Info, style::faint(), i18n::t("art_none_hint").to_string()),
        };
        div()
            .h(px(FOOT_H))
            .mt(px(4.0))
            .mx(px(12.0))
            .pt(px(8.0))
            .border_t_1()
            .border_color(style::edge())
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().flex_none().w(px(22.0)).flex().justify_center().child(icon(glyph, 12.0, style::faint())))
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(ink).child(text))
    }
}

/// The panel's height for `rows` shown documents.
fn panel_h(rows: usize) -> f32 {
    PAD * 2.0 + HEAD_H + rows.clamp(1, ROWS) as f32 * ROW_H + 4.0 + FOOT_H
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(id: &str, title: &str, updated: u64, pinned: bool) -> Meta {
        Meta { id: id.into(), title: title.into(), kind: "markdown".into(), created: 0, updated, pinned, versions: 1, summary: String::new() }
    }

    #[test]
    fn the_key_sits_on_the_upper_right_rim() {
        let (cx, cy, well, size) = (200.0, 46.0, 82.0, 20.0);
        let (left, top) = rim_key_at(cx, cy, well, size);
        let at = well / 2.0 * 0.76;
        // The conversations' key (lower right) and the microphone's (lower left), as dock.rs places them.
        let sessions = (cx + at - size / 2.0, cy + at - size / 2.0);
        let mic = (cx - at - size / 2.0, cy + at - size / 2.0);
        assert_eq!(left, sessions.0, "same column as the conversations' key");
        assert!((top + size / 2.0 - cy + (sessions.1 + size / 2.0 - cy)).abs() < 1e-4, "mirrored across the orb's middle");
        assert!(((left + size / 2.0 - cx) + (mic.0 + size / 2.0 - cx)).abs() < 1e-4, "mirrors the microphone's column");
        // It stays inside the closed dock (92 px high).
        assert!(top >= 0.0 && top + size <= 92.0, "{top}");
    }

    #[test]
    fn filter_keeps_the_store_order_and_the_row_cap() {
        let mut list: Vec<Meta> = (0..12).map(|i| meta(&format!("d{i}"), &format!("Report {i}"), i, false)).collect();
        list.push(meta("trip", "Trip plan", 5, true));
        os_docs::ordered(&mut list);
        let all = filtered(&list, "");
        assert_eq!(all.len(), ROWS);
        assert_eq!(all[0].id, "trip", "pinned first");
        assert_eq!(all[1].id, "d11", "then newest");
        let found = filtered(&list, "  trip ");
        assert_eq!(found.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["trip"]);
        assert!(filtered(&list, "nothing here").is_empty());
        assert_eq!(filtered(&list, "REPORT 3").len(), 1);
    }

    #[test]
    fn unread_until_opened_at_the_newest_version() {
        let m = meta("a", "A", 100, false);
        let mut seen = HashMap::new();
        assert!(is_unread(&m, &seen));
        seen.insert("a".to_string(), 100);
        assert!(!is_unread(&m, &seen));
        assert!(is_unread(&meta("a", "A", 160, false), &seen), "a new version is unread again");
    }

    #[test]
    fn the_panel_fits_the_dock_surface() {
        // The dock layer is DOCK_H high and the dock with its tabs needs ~170 px of it (catalog.rs).
        assert!(panel_h(ROWS) + 170.0 <= crate::surfaces::DOCK_H, "{}", panel_h(ROWS));
        assert_eq!(panel_h(0), panel_h(1));
        assert_eq!(panel_h(50), panel_h(ROWS));
    }
}
