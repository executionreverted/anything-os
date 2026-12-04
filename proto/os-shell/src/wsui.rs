//! Workspace UI: the workspaces as the top bar's tabs show them (`ws_tabs`, drawn by bar/wstabs.rs),
//! and on the dock layer the notices (prepared · Undo · Don't do this, budget, changed
//! outside · Review, agent proposal · Review, consent mismatch, failures, the composer's closing
//! sentence, and the host of a workspace tile's link before it opens). Notice actions run off the UI
//! thread (workspaces.rs).
use crate::i18n::Upper;
use crate::workspaces::{os_ws, Notice, NoticeKind};
use crate::{apps, i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, SharedString};
use os_ui::look::look;
use os_ui::motion::{ramp, Preset, Presence};

const NOTICE_W: f32 = 380.0;
const DIFF_LINES: usize = 16;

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
}

impl WsMotion {
    pub fn new() -> Self {
        Self { cards: Vec::new() }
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
    }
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
}

/// The host of a URL as the user should see it before it opens (userinfo and port dropped).
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    host.split(':').next().unwrap_or("").to_lowercase()
}

fn key(id: impl Into<SharedString>, label: &str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .flex_none()
        .h(px(24.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(7.0))
        .bg(style::key())
        .border_1()
        .border_color(style::cap())
        .font_family(style::mono())
        .text_size(px(10.0))
        .text_color(style::text())
        .cursor_pointer()
        .hover(|s| s.border_color(style::edge_lit()))
        .child(label.upper())
}

/// Consent rows in the shell's settings panel: (key, i18n label) and each value's i18n key.
const CONSENT_ROWS: &[(&str, &str)] =
    &[("enabled", "ws_c_enabled"), ("background", "ws_c_background"), ("browser", "ws_c_browser"), ("learning", "ws_c_learning")];

fn lookup(key: &str) -> &'static str {
    CONSENT_ROWS.iter().find(|(k, _)| *k == key).map_or("workspace", |(_, l)| l)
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
        let rows = CONSENT_ROWS.iter().map(|(k, label)| {
            let cur = held.get(*k).cloned().unwrap_or_default();
            let values = os_wsfiles::CONSENT_KEYS.iter().find(|(n, _)| n == k).map(|(_, v)| *v).unwrap_or(&[]);
            let keys = values.iter().map(|v| {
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
                    .child(value_label(v).upper())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            if let Err(e) = crate::ctl::set_consent(&key_name, &value) {
                                log::warn!("[ws] consent: {e}");
                            }
                            this.show_caption(i18n::t("setting"), &format!("{} → {}", i18n::t(lookup(&key_name)).upper(), value_label(&value).upper()), false, 3.0);
                            cx.notify();
                        }),
                    )
            });
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(i18n::t(label).upper()))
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

    /// The intent workspaces as the top bar shows them: the active one, and those being composed.
    pub(crate) fn ws_tabs(&self) -> Vec<WsTab> {
        let active = self.ws.active.id;
        // In the bar's order: a reorder just made shows before os-ws has renumbered (workspaces.rs).
        let order = self.ws.bar_order();
        order
            .iter()
            .filter_map(|n| self.ws.by_name(n))
            .map(|d| WsTab {
                index: d.index,
                name: d.name.clone(),
                label: d.label().to_string(),
                icon: d.icon.clone(),
                hue: d.hue,
                active: active == Some(d.index),
                busy: self.ws_busy(&d.name),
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
        }
    }

    fn render_notices(&mut self, vw: f32, bottom: f32, cx: &mut Context<Self>) -> AnyElement {
        let mut cards: Vec<AnyElement> = Vec::new();
        let mut total = 0.0;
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
                        key(format!("n-undo-{id}"), i18n::t("ws_undo"))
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
                        key(format!("n-dont-{id}"), i18n::t("ws_dont"))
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
                        key(format!("n-review-{id}"), i18n::t("ws_review"))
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
                        key(format!("n-yes-{id}"), yes)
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
                        key(format!("n-no-{id}"), no)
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
                        key(format!("n-settings-{id}"), i18n::t("app_settings"))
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
                        key(format!("n-open-{id}"), i18n::t("m_open"))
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
                        key(format!("n-undo-{id}"), i18n::t("ws_undo"))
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
                NoticeKind::ComposeFailed(_) => {
                    let ws = ws_name.clone();
                    keys.push(
                        key(format!("n-retry-{id}"), i18n::t("retry"))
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
                    key(format!("n-close-{id}"), i18n::t("close"))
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
            let diff_rows: Vec<AnyElement> = diff
                .iter()
                .flatten()
                .take(DIFF_LINES)
                .map(|(sign, line)| {
                    div()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .font_family(style::mono())
                        .text_size(px(10.0))
                        .text_color(if *sign == '+' { style::text() } else { style::faint() })
                        .child(format!("{sign} {line}"))
                        .into_any_element()
                })
                .collect();
            let empty_diff = diff.as_ref().map_or(false, |d| d.is_empty());
            let h = 34.0
                + (text.chars().count() as f32 / 48.0).ceil() * 18.0
                + if keys.is_empty() { 0.0 } else { 32.0 }
                + diff_rows.len() as f32 * 14.0
                + if empty_diff { 14.0 } else { 0.0 }
                + if error.is_some() { 16.0 } else { 0.0 };
            // Its share of the stack grows and shrinks with its presence; the card, pinned to the
            // share's top, rises into it from below and sinks out of it.
            let slot = (h + CARD_GAP) * p.max(0.0);
            total += slot;
            let card = div()
                    .id(SharedString::from(format!("notice-{id}")))
                    .absolute()
                    .top(px(CARD_GAP))
                    .left_0()
                    .opacity(ramp(p, 0.2, 0.9))
                    .w(px(NOTICE_W))
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(14.0))
                    .bg(style::tile())
                    .border_1()
                    .border_color(style::edge())
                    .child(div().font_family(style::sans()).text_size(px(13.0)).line_height(px(18.0)).text_color(style::text()).child(text))
                    .children(diff_rows)
                    .when(empty_diff, |d| d.child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(i18n::t("ws_no_change").upper())))
                    .when_some(error, |d, e| d.child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(e)))
                    .when(!keys.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(6.0)).children(keys)))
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
}

#[cfg(test)]
mod tests {
    use super::host_of;

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://www.Example.org/a?b#c"), "www.example.org");
        assert_eq!(host_of("https://user:pw@evil.example:8443/x"), "evil.example");
        assert_eq!(host_of("http://a.b"), "a.b");
        assert_eq!(host_of("https://good.example@bad.example/"), "bad.example");
    }
}
