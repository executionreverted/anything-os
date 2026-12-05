//! Workspace UI: the workspaces as the top bar's tabs show them (`ws_tabs`, drawn by bar/wstabs.rs),
//! and on the dock layer the notices (prepared · Undo · Don't do this, budget, changed
//! outside · Review, agent proposal · Review, consent mismatch, failures, the composer's closing
//! sentence, and the host of a workspace tile's link before it opens). Notice actions run off the UI
//! thread (workspaces.rs).
use crate::i18n::Sentence;
use crate::workspaces::{os_ws, Notice, NoticeKind};
use crate::{apps, i18n, style, Shell};
use gpui::{div, point, prelude::*, px, AnyElement, Context, MouseButton, ScrollHandle, SharedString};
use os_ui::icons::{icon, tip, Icon};
use os_ui::look::look;
use os_ui::motion::{ramp, Preset, Presence};
use std::collections::HashMap;

const NOTICE_W: f32 = 380.0;
/// The card's padding and the space between its parts.
const PAD: f32 = 14.0;
/// The card's 1 px edge, inside its height.
const BORDER: f32 = 1.0;
const PART_GAP: f32 = 8.0;
/// The notice's sentence: 13 px sans on 18 px lines, about this many characters to a line.
const TEXT_LINE: f32 = 18.0;
const TEXT_CHARS: usize = 44;
/// A diff row: 10 px mono on 14 px lines, hard-wrapped at the card's width; at most this many rows
/// show, the rest scroll.
const DIFF_ROW: f32 = 14.0;
const DIFF_ROWS: usize = 16;
/// The fewest diff rows a card keeps when the screen is short.
const DIFF_MIN_ROWS: usize = 3;
/// Advance of a mono 10 px character.
const MONO_10: f32 = 6.2;
/// Lines of an error a card shows.
const ERROR_LINES: usize = 3;
/// The keys (queue.rs's size).
const KEY_W: f32 = 30.0;
const KEY_H: f32 = 24.0;
/// Room kept free above the stack, under the dock surface's top edge.
const TOP_ROOM: f32 = 16.0;

/// Space above each notice card in the stack.
const CARD_GAP: f32 = 8.0;

/// A notice card on screen: the notice as last seen (a card on its way out still draws it) and its
/// presence.
struct Card {
    notice: Notice,
    presence: Presence,
    live: bool,
}

/// How the notice cards come and go: a card rises into the stack (SETTLE) and collapses out of it
/// (CLOSE), the others moving up or down with it. Stepped in the dock frame that draws them.
pub(crate) struct WsMotion {
    cards: Vec<Card>,
    /// Each card's diff scroll, by notice id.
    scrolls: HashMap<u64, ScrollHandle>,
}

impl WsMotion {
    pub fn new() -> Self {
        Self { cards: Vec::new(), scrolls: HashMap::new() }
    }

    /// The newest card on screen with its review open (a diff): the one Esc closes and the keys scroll.
    fn review(&self) -> Option<u64> {
        self.cards.iter().rev().find(|c| c.live && c.notice.diff.is_some()).map(|c| c.notice.id)
    }

    /// Something moved in the last dock frame.
    pub fn moving(&self) -> bool {
        self.cards.iter().any(|c| c.presence.moving())
    }

    /// Follows the notices: new ones get a card, gone ones' cards leave.
    fn sync(&mut self, notices: &[Notice], reduce: bool) {
        for c in self.cards.iter_mut() {
            match notices.iter().find(|n| n.id == c.notice.id) {
                Some(n) => {
                    c.notice = n.clone();
                    c.live = true;
                }
                None => c.live = false,
            }
        }
        for n in notices {
            if !self.cards.iter().any(|c| c.notice.id == n.id) {
                self.cards.push(Card { notice: n.clone(), presence: Presence::new(Preset::Settle), live: true });
            }
        }
        for c in self.cards.iter_mut() {
            c.presence.step(c.live, reduce);
        }
        self.cards.retain(|c| c.presence.visible());
        let ids: Vec<u64> = self.cards.iter().map(|c| c.notice.id).collect();
        self.scrolls.retain(|id, _| ids.contains(id));
    }
}

/// A diff line as rows `cols` characters wide: the sign, a space and the text, hard-wrapped (a file
/// line has no spaces to break at), continuation rows indented under the text.
pub(crate) fn diff_rows(sign: char, line: &str, cols: usize) -> Vec<String> {
    let room = cols.saturating_sub(2).max(1);
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return vec![sign.to_string()];
    }
    chars
        .chunks(room)
        .enumerate()
        .map(|(i, c)| format!("{} {}", if i == 0 { sign } else { ' ' }, c.iter().collect::<String>()))
        .collect()
}

/// Text hard-wrapped at `cols` characters, at most `max` rows (the last one cut with an ellipsis).
fn wrap_rows(text: &str, cols: usize, max: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().filter(|c| *c != '\n').collect();
    let mut rows: Vec<String> = chars.chunks(cols.max(1)).map(|c| c.iter().collect()).collect();
    if rows.len() > max {
        rows.truncate(max);
        if let Some(last) = rows.last_mut() {
            last.pop();
            last.push('…');
        }
    }
    rows
}

/// How a notice card is laid out: its sentence's lines, its diff rows (sign, text) and how many of
/// them show (the rest scroll), its error rows, and its height, which fits in `max_h`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CardLayout {
    pub text_lines: usize,
    pub rows: Vec<(char, String)>,
    pub shown: usize,
    pub empty_diff: bool,
    pub error: Vec<String>,
    pub keys: bool,
    pub h: f32,
}

/// The diff's width in mono 10 px characters.
fn diff_cols() -> usize {
    ((NOTICE_W - 2.0 * PAD) / MONO_10).floor() as usize
}

pub(crate) fn card_layout(text: &str, diff: Option<&[(char, String)]>, keys: bool, error: Option<&str>, max_h: f32) -> CardLayout {
    let cols = diff_cols();
    let text_lines = text.chars().count().div_ceil(TEXT_CHARS).max(1);
    let rows: Vec<(char, String)> = diff
        .into_iter()
        .flatten()
        .flat_map(|(sign, line)| diff_rows(*sign, line, cols).into_iter().map(move |r| (*sign, r)))
        .collect();
    let empty_diff = diff.is_some_and(|d| d.is_empty());
    let error = error.map(|e| wrap_rows(e, cols, ERROR_LINES)).unwrap_or_default();
    // Every part but the diff, with the gaps between the parts.
    let mut parts = vec![text_lines as f32 * TEXT_LINE];
    if empty_diff {
        parts.push(DIFF_ROW);
    }
    if !error.is_empty() {
        parts.push(error.len() as f32 * DIFF_ROW);
    }
    if keys {
        parts.push(KEY_H);
    }
    let fixed = |n: usize| 2.0 * (PAD + BORDER) + parts.iter().sum::<f32>() + PART_GAP * (n - 1) as f32;
    let shown = if rows.is_empty() {
        0
    } else {
        let room = ((max_h - fixed(parts.len() + 1)) / DIFF_ROW).floor().max(0.0) as usize;
        rows.len().min(DIFF_ROWS).min(room.max(DIFF_MIN_ROWS))
    };
    let h = if shown > 0 { fixed(parts.len() + 1) + shown as f32 * DIFF_ROW } else { fixed(parts.len()) };
    CardLayout { text_lines, rows, shown, empty_diff, error, keys, h }
}

/// Where a key moves a scroll area that stands at `y` of `max` with a page of `page` px; None: not a
/// scrolling key.
pub(crate) fn scroll_to(key: &str, y: f32, max: f32, page: f32) -> Option<f32> {
    let to = match key {
        "up" => y - DIFF_ROW,
        "down" => y + DIFF_ROW,
        "pageup" => y - page.max(DIFF_ROW),
        "pagedown" | "space" => y + page.max(DIFF_ROW),
        "home" => 0.0,
        "end" => max,
        _ => return None,
    };
    Some(to.clamp(0.0, max.max(0.0)))
}

/// One intent workspace in the top bar.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct WsTab {
    pub index: i64,
    pub name: String,
    pub label: String,
    /// The icon named in its definition.
    pub icon: String,
    /// Its plate hue: the active pill's fill (None: the action colour).
    pub hue: Option<os_ui::style::Plate>,
    pub active: bool,
    /// The composer is preparing it.
    pub busy: bool,
    /// A Hyprland workspace without a definition (workspaces.rs `temporary`): named "#N", neutral, no hue.
    pub temporary: bool,
}

/// The host of a URL as the user should see it before it opens (userinfo and port dropped).
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    host.split(':').next().unwrap_or("").to_lowercase()
}

/// A notice's key, as the Queue's (queue.rs): an icon, its words in the tooltip. `primary`: the key
/// that says yes for the user, its icon in the action colour.
fn key(id: impl Into<SharedString>, glyph: Icon, label: &str, primary: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .flex_none()
        .w(px(KEY_W))
        .h(px(KEY_H))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(style::RADIUS_KEY))
        .bg(style::key())
        .cursor_pointer()
        .hover(|s| s.bg(style::key_hover()))
        .tooltip(tip(label.to_string()))
        .child(icon(glyph, 12.0, if primary { style::accent() } else { style::text() }))
}

/// Consent rows in the shell's settings panel: (key, i18n label, i18n hover text). "learning" is kept
/// in consent.json but nothing reads it yet, so it has no row.
const CONSENT_ROWS: &[(&str, &str, &str)] = &[
    ("enabled", "ws_c_enabled", "ws_c_enabled_tip"),
    ("background", "ws_c_background", "ws_c_background_tip"),
    ("browser", "ws_c_browser", "ws_c_browser_tip"),
];

/// The values a row offers: the browser's "agent" (a browser profile of the agent's own) opens nothing
/// more than "tabs" yet, so it is not offered.
fn offered(key: &str, v: &str) -> bool {
    !(key == "browser" && v == "agent")
}

fn lookup(key: &str) -> &'static str {
    CONSENT_ROWS.iter().find(|(k, _, _)| *k == key).map_or("workspace", |(_, l, _)| l)
}

fn value_label(v: &str) -> &'static str {
    match v {
        "on" => i18n::t("ws_v_on"),
        "tabs" => i18n::t("ws_v_tabs"),
        "agent" => i18n::t("ws_v_agent"),
        "paused" => i18n::t("ws_v_paused"),
        _ => i18n::t("ws_v_off"),
    }
}

impl Shell {
    /// Workspace consent in the settings panel (section 4.4): only a click here raises a key.
    pub(crate) fn render_ws_consent(&self, cx: &mut Context<Self>) -> AnyElement {
        let held = crate::ctl::consent();
        let rows = CONSENT_ROWS.iter().map(|(k, label, hint)| {
            let cur = held.get(*k).cloned().unwrap_or_default();
            let values = os_wsfiles::CONSENT_KEYS.iter().find(|(n, _)| n == k).map(|(_, v)| *v).unwrap_or(&[]);
            let keys = values.iter().filter(|v| offered(k, v)).map(|v| {
                let on = *v == cur;
                let (key_name, value) = (k.to_string(), v.to_string());
                div()
                    .id(SharedString::from(format!("consent-{k}-{v}")))
                    .px(px(9.0))
                    .py(px(4.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(style::edge())
                    .bg(if on { style::text() } else { style::key() })
                    .font_family(style::mono())
                    .text_size(px(10.0))
                    .text_color(if on { style::bg() } else { style::text() })
                    .cursor_pointer()
                    .tooltip(tip(i18n::t(hint).to_string()))
                    .child(value_label(v).sentence())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            if let Err(e) = crate::ctl::set_consent(&key_name, &value) {
                                log::warn!("[ws] consent: {e}");
                            }
                            this.show_caption(i18n::t("setting"), &format!("{} → {}", i18n::t(lookup(&key_name)).sentence(), value_label(&value).sentence()), false, 3.0);
                            cx.notify();
                        }),
                    )
            });
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .id(SharedString::from(format!("consent-{k}")))
                        .font_family(style::mono())
                        .text_size(px(11.0))
                        .text_color(style::muted())
                        .tooltip(tip(i18n::t(hint).to_string()))
                        .child(i18n::t(label).sentence()),
                )
                .child(div().flex().gap(px(6.0)).children(keys))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(style::edge())
            .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::faint()).child(i18n::t("workspace")))
            .children(rows)
            .into_any_element()
    }

    /// The notices, stacked above the dock's right side. `dock_h` is the dock's current height.
    pub(crate) fn render_ws_layer(&mut self, vw: f32, vh: f32, dock_h: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let dock_y = vh - 24.0 - dock_h;
        let reduce = look().reduce_motion;
        self.ws.ui.sync(&self.ws.notices, reduce);
        if !self.ws.ui.cards.is_empty() {
            out.push(self.render_notices(vw, dock_y - 16.0, cx));
        }
        out
    }

    /// The intent workspaces as the top bar shows them: the active one, and those being composed; the
    /// temporary ones (a number in use without a definition) among them by number, labelled "Workspace 7",
    /// their number as their glyph.
    pub(crate) fn ws_tabs(&self) -> Vec<WsTab> {
        let active = self.ws.active.id;
        // In the bar's order: a reorder just made shows before os-ws has renumbered (workspaces.rs).
        let order = self.ws.tab_order();
        order
            .iter()
            .filter_map(|n| match crate::workspaces::temp_index(n) {
                Some(index) => Some(WsTab {
                    index,
                    name: n.clone(),
                    label: i18n::tf("overview_ws", index),
                    icon: String::new(),
                    hue: None,
                    active: active == Some(index),
                    busy: false,
                    temporary: true,
                }),
                None => self.ws.by_name(n).map(|d| WsTab {
                    index: d.index,
                    name: d.name.clone(),
                    label: d.label().to_string(),
                    icon: d.icon.clone(),
                    hue: d.hue,
                    active: active == Some(d.index),
                    busy: self.ws_busy(&d.name),
                    temporary: false,
                }),
            })
            .collect()
    }

    fn notice_text(&self, kind: &NoticeKind, ws: Option<&str>) -> String {
        let name = ws.map(|w| self.ws.label_of(w)).unwrap_or_default();
        let named = |key: &'static str| i18n::t(key).replace("{name}", &name);
        match kind {
            NoticeKind::Prepared { apps, tabs, .. } => {
                let mut items = Vec::new();
                if *apps > 0 {
                    items.push(i18n::tf("ws_apps", apps));
                }
                if *tabs > 0 {
                    items.push(i18n::tf("ws_tabs", tabs));
                }
                named("ws_prepared").replace("{items}", &items.join(", "))
            }
            NoticeKind::Budget => i18n::t("workspace_budget").to_string(),
            NoticeKind::ChangedOutside => named("ws_changed_outside"),
            NoticeKind::Proposal => named("ws_proposal"),
            NoticeKind::ConsentMismatch => i18n::t("ws_consent_mismatch").to_string(),
            NoticeKind::Said(s) => format!("{name}: {s}"),
            NoticeKind::ComposeFailed(why) => named("ws_compose_failed").replace("{why}", why),
            NoticeKind::OpenUrl(url) => i18n::t("ws_open_host").replace("{host}", &host_of(url)),
            NoticeKind::Cleaned { titles, .. } => i18n::tf("cleanup_done", titles),
            NoticeKind::TileMoved(_) => named("tile_moved"),
        }
    }

    fn render_notices(&mut self, vw: f32, bottom: f32, cx: &mut Context<Self>) -> AnyElement {
        let mut cards: Vec<AnyElement> = Vec::new();
        let mut total = 0.0;
        let mut built = Vec::new();
        let notices: Vec<(Notice, f32, bool)> = self.ws.ui.cards.iter().map(|c| (c.notice.clone(), c.presence.get(), c.live)).collect();
        for (Notice { id, kind, ws, diff, error, until }, p, live) in notices {
            let sticky = until.is_none();
            let text = self.notice_text(&kind, ws.as_deref());
            let mut keys: Vec<AnyElement> = Vec::new();
            let ws_name = ws.clone().unwrap_or_default();
            match &kind {
                NoticeKind::Prepared { entry, .. } => {
                    let (w1, w2, entry) = (ws_name.clone(), ws_name.clone(), entry.to_string());
                    keys.push(
                        key(format!("n-undo-{id}"), Icon::Undo, i18n::t("ws_undo"), false)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    let (ws, entry) = (w1.clone(), entry.clone());
                                    this.notice_action(id, move || match os_ws(&["undo", &ws, "--entry", &entry]).0 {
                                        0 | 3 => Ok(()),
                                        c => Err(format!("os-ws undo exited {c}")),
                                    });
                                    cx.stop_propagation();
                                }),
                            )
                            .into_any_element(),
                    );
                    keys.push(
                        key(format!("n-dont-{id}"), Icon::Stop, i18n::t("ws_dont"), false)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    let ws = w2.clone();
                                    this.notice_action(id, move || os_wsfiles::set_compose_manual(&ws));
                                    cx.stop_propagation();
                                }),
                            )
                            .into_any_element(),
                    );
                }
                NoticeKind::ChangedOutside | NoticeKind::Proposal if diff.is_none() => {
                    keys.push(
                        key(format!("n-review-{id}"), Icon::Eye, i18n::t("ws_review"), false)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.notice_review(id);
                                    cx.stop_propagation();
                                }),
                            )
                            .into_any_element(),
                    );
                }
                NoticeKind::ChangedOutside | NoticeKind::Proposal => {
                    let proposal = kind == NoticeKind::Proposal;
                    let (yes, no) = if proposal { (i18n::t("ws_accept"), i18n::t("ws_reject")) } else { (i18n::t("ws_keep"), i18n::t("ws_undo")) };
                    let (w1, w2) = (ws_name.clone(), ws_name.clone());
                    keys.push(
                        key(format!("n-yes-{id}"), Icon::Check, yes, true)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    let ws = w1.clone();
                                    this.notice_action(id, move || if proposal { os_wsfiles::accept_proposal(&ws) } else { os_wsfiles::review_keep(&ws) });
                                    cx.stop_propagation();
                                }),
                            )
                            .into_any_element(),
                    );
                    keys.push(
                        key(format!("n-no-{id}"), if proposal { Icon::Close } else { Icon::Undo }, no, false)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    let ws = w2.clone();
                                    this.notice_action(id, move || if proposal { os_wsfiles::reject_proposal(&ws) } else { os_wsfiles::review_undo(&ws) });
                                    cx.stop_propagation();
                                }),
                            )
                            .into_any_element(),
                    );
                }
                NoticeKind::ConsentMismatch => {
                    keys.push(
                        key(format!("n-settings-{id}"), Icon::Settings, i18n::t("app_settings"), false)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    apps::spawn("os-settings workspaces");
                                    this.ws.dismiss(id);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element(),
                    );
                }
                NoticeKind::OpenUrl(url) => {
                    let url = url.clone();
                    keys.push(
                        key(format!("n-open-{id}"), Icon::ExternalLink, i18n::t("m_open"), false)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    apps::spawn(&format!("xdg-open '{}'", url.replace('\'', "%27")));
                                    this.ws.dismiss(id);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element(),
                    );
                }
                NoticeKind::Cleaned { entries, .. } => {
                    let entries = entries.clone();
                    keys.push(
                        key(format!("n-undo-{id}"), Icon::Undo, i18n::t("ws_undo"), false)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.undo_cleanup(id, entries.clone());
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element(),
                    );
                }
                NoticeKind::TileMoved(moved) => {
                    let moved = moved.clone();
                    keys.push(
                        key(format!("n-undo-{id}"), Icon::Undo, i18n::t("ws_undo"), false)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.undo_tile_move(id, &moved);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element(),
                    );
                }
                NoticeKind::ComposeFailed(_) => {
                    let ws = ws_name.clone();
                    keys.push(
                        key(format!("n-retry-{id}"), Icon::Refresh, i18n::t("retry"), false)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.retry_compose(id, ws.clone());
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element(),
                    );
                }
                NoticeKind::Budget | NoticeKind::Said(_) => {}
            }
            if sticky {
                keys.push(
                    key(format!("n-close-{id}"), Icon::ChevronDown, i18n::t("close"), false)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.ws.dismiss(id);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                );
            }
            built.push((id, p, live, text, diff, error, keys));
        }
        // The newest card (the bottom one) is fitted first; the ones above take what room is left.
        let mut room = bottom - TOP_ROOM;
        let mut layouts: Vec<CardLayout> = built
            .iter()
            .rev()
            .map(|(_, p, _, text, diff, error, keys)| {
                let l = card_layout(text, diff.as_deref(), !keys.is_empty(), error.as_deref(), room - CARD_GAP);
                room -= (l.h + CARD_GAP) * p.max(0.0);
                l
            })
            .collect();
        layouts.reverse();
        for ((id, p, live, text, _, _, keys), l) in built.into_iter().zip(layouts) {
            let scroll = self.ws.ui.scrolls.entry(id).or_default().clone();
            let rows: Vec<AnyElement> = l
                .rows
                .iter()
                .map(|(sign, row)| {
                    div()
                        .flex_none()
                        .h(px(DIFF_ROW))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .font_family(style::mono())
                        .text_size(px(10.0))
                        .line_height(px(DIFF_ROW))
                        .text_color(if *sign == '-' { style::faint() } else { style::text() })
                        .child(row.clone())
                        .into_any_element()
                })
                .collect();
            let diff = (l.shown > 0).then(|| {
                div()
                    .id(SharedString::from(format!("notice-diff-{id}")))
                    .flex_none()
                    .h(px(l.shown as f32 * DIFF_ROW))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .children(rows)
            });
            let error_rows = l.error.iter().map(|e| {
                div().flex_none().h(px(DIFF_ROW)).whitespace_nowrap().font_family(style::mono()).text_size(px(10.0)).line_height(px(DIFF_ROW)).text_color(style::muted()).child(e.clone())
            });
            // Its share of the stack grows and shrinks with its presence; the card, pinned to the
            // share's top, rises into it from below and sinks out of it.
            let slot = (l.h + CARD_GAP) * p.max(0.0);
            total += slot;
            let card = div()
                    .id(SharedString::from(format!("notice-{id}")))
                    .absolute()
                    .top(px(CARD_GAP))
                    .left_0()
                    .opacity(ramp(p, 0.2, 0.9))
                    .w(px(NOTICE_W))
                    .h(px(l.h))
                    .p(px(PAD))
                    .flex()
                    .flex_col()
                    .gap(px(PART_GAP))
                    .rounded(px(14.0))
                    .bg(style::tile())
                    .border_1()
                    .border_color(style::edge())
                    .child(
                        div()
                            .flex_none()
                            .h(px(l.text_lines as f32 * TEXT_LINE))
                            .overflow_hidden()
                            .font_family(style::sans())
                            .text_size(px(13.0))
                            .line_height(px(TEXT_LINE))
                            .text_color(style::text())
                            .child(text),
                    )
                    .children(diff)
                    .when(l.empty_diff, |d| d.child(div().flex_none().h(px(DIFF_ROW)).font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(i18n::t("ws_no_change").sentence())))
                    .children(error_rows)
                    .when(l.keys, |d| d.child(div().flex_none().h(px(KEY_H)).flex().gap(px(6.0)).children(keys)))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()));
            cards.push(
                div()
                    .relative()
                    .flex_none()
                    .w(px(NOTICE_W))
                    .h(px(slot))
                    .overflow_hidden()
                    .child(card)
                    // A card on its way out is only a picture: its keys must not act again.
                    .when(!live, |d| d.child(div().id(SharedString::from(format!("notice-gone-{id}"))).absolute().size_full().occlude()))
                    .into_any_element(),
            );
        }
        let x = vw - 24.0 - NOTICE_W;
        // The input region: the whole stack, so every key and the diff take the pointer.
        self.desk.hit.push((x, bottom - total, NOTICE_W, total));
        div()
            .absolute()
            .left(px(x))
            .top(px(bottom - total))
            .w(px(NOTICE_W))
            .flex()
            .flex_col()
            .justify_end()
            .h(px(total))
            .children(cards)
            .into_any_element()
    }

    /// A card with its review open is up (escape.rs: Esc closes it).
    pub(crate) fn notice_review_open(&self) -> bool {
        self.ws.ui.review().is_some()
    }

    /// Esc: the newest card with its review open goes (the proposal stays, as with its close key).
    pub(crate) fn close_notice_review(&mut self) {
        if let Some(id) = self.ws.ui.review() {
            self.ws.dismiss(id);
        }
    }

    /// The arrows, Page Up/Down, Space, Home and End scroll the open review's diff. True when taken.
    pub(crate) fn notice_scroll_key(&mut self, key: &str) -> bool {
        let Some(h) = self.ws.ui.review().and_then(|id| self.ws.ui.scrolls.get(&id)) else { return false };
        let (y, max) = (-f32::from(h.offset().y), f32::from(h.max_offset().y));
        let page = f32::from(h.bounds().size.height) - DIFF_ROW;
        let Some(to) = scroll_to(key, y, max, page) else { return false };
        h.set_offset(point(px(0.0), px(-to)));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(n: usize, len: usize) -> Vec<(char, String)> {
        (0..n).map(|i| ('+', format!("{i}{}", "x".repeat(len)))).collect()
    }

    #[test]
    fn a_long_diff_line_wraps_inside_the_card() {
        let cols = diff_cols();
        let line = "brief = \"A workspace for development: code, terminals, repos and the docs that go with them\"";
        let rows = diff_rows('+', line, cols);
        assert!(rows.len() > 1);
        assert!(rows.iter().all(|r| r.chars().count() <= cols), "{rows:?}");
        assert!(rows[0].starts_with("+ brief"));
        assert!(rows[1].starts_with("  "));
        assert_eq!(rows.iter().map(|r| r[2..].to_string()).collect::<String>(), line);
        assert_eq!(diff_rows('+', "", cols), vec!["+".to_string()]);
        // Every row fits the card's inner width.
        assert!(cols as f32 * MONO_10 <= NOTICE_W - 2.0 * PAD);
    }

    #[test]
    fn a_proposal_card_fits_the_screen_and_scrolls_the_rest() {
        let text = "The agent suggests a change to dev";
        // A short diff shows whole, keys included.
        let l = card_layout(text, Some(&diff(5, 10)), true, None, 600.0);
        assert_eq!((l.shown, l.rows.len()), (5, 5));
        assert_eq!(l.h, 2.0 * (PAD + BORDER) + TEXT_LINE + PART_GAP + 5.0 * DIFF_ROW + PART_GAP + KEY_H);
        // A long one shows DIFF_ROWS and scrolls the rest.
        let l = card_layout(text, Some(&diff(40, 10)), true, None, 600.0);
        assert_eq!((l.shown, l.rows.len()), (DIFF_ROWS, 40));
        assert!(l.h <= 600.0);
        // A short screen: fewer rows, the card still fits, its keys still there.
        let l = card_layout(text, Some(&diff(40, 10)), true, None, 200.0);
        assert!(l.h <= 200.0, "{}", l.h);
        assert!(l.shown >= DIFF_MIN_ROWS && l.shown < DIFF_ROWS);
        assert!(l.keys);
        // Wrapped lines count as rows.
        let l = card_layout(text, Some(&diff(2, 200)), true, None, 600.0);
        assert!(l.rows.len() > 2);
        // Without a diff: the sentence and the keys.
        let l = card_layout(text, None, true, None, 600.0);
        assert_eq!(l.h, 2.0 * (PAD + BORDER) + TEXT_LINE + PART_GAP + KEY_H);
        let l = card_layout(text, Some(&[]), true, Some(&"e".repeat(500)), 600.0);
        assert!(l.empty_diff);
        assert_eq!(l.error.len(), ERROR_LINES);
        assert!(l.error.last().unwrap().ends_with('…'));
    }

    #[test]
    fn keys_scroll_the_diff_within_its_range() {
        assert_eq!(scroll_to("down", 0.0, 100.0, 50.0), Some(DIFF_ROW));
        assert_eq!(scroll_to("up", 0.0, 100.0, 50.0), Some(0.0));
        assert_eq!(scroll_to("pagedown", 80.0, 100.0, 50.0), Some(100.0));
        assert_eq!(scroll_to("pageup", 80.0, 100.0, 50.0), Some(30.0));
        assert_eq!(scroll_to("end", 0.0, 100.0, 50.0), Some(100.0));
        assert_eq!(scroll_to("home", 70.0, 100.0, 50.0), Some(0.0));
        assert_eq!(scroll_to("down", 0.0, 0.0, 50.0), Some(0.0));
        assert_eq!(scroll_to("a", 0.0, 100.0, 50.0), None);
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://www.Example.org/a?b#c"), "www.example.org");
        assert_eq!(host_of("https://user:pw@evil.example:8443/x"), "evil.example");
        assert_eq!(host_of("http://a.b"), "a.b");
        assert_eq!(host_of("https://good.example@bad.example/"), "bad.example");
    }
}
