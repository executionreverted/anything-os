//! Workspace UI on the dock layer (docs/workspaces.md 9.6): workspace chips beside the closed dock
//! (index + label, the active one lit; a click switches by id), the activity history of composer turns,
//! and the notices (prepared · Undo · Don't do this, budget, changed outside · Review, agent proposal ·
//! Review, consent mismatch, failures, the composer's closing sentence, and the host of a workspace
//! tile's link before it opens). Notice actions run off the UI thread (workspaces.rs).
use crate::i18n::Upper;
use crate::workspaces::{os_ws, NoticeKind};
use crate::{apps, hyprws, i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, SharedString};

const CHIP_H: f32 = 28.0;
const NOTICE_W: f32 = 380.0;
/// Advance of a mono 10 px character (input regions are estimated from it).
const MONO_10_CH: f32 = 6.2;
const DIFF_LINES: usize = 16;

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

    /// Chips, activity history and notices. `dock_h` is the dock's current height.
    pub(crate) fn render_ws_layer(&mut self, vw: f32, vh: f32, dock_h: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let dock_x = (vw - self.desk.dock_w) / 2.0;
        let dock_y = vh - 24.0 - dock_h;
        if !self.desk.typing && (!self.ws.defs.is_empty() || !self.ws.activity.is_empty()) {
            let chips_y = dock_y + (dock_h - CHIP_H) / 2.0;
            out.push(self.render_ws_chips(dock_x, chips_y, cx));
            if self.ws_composing().is_some() && !self.ws.show_activity {
                out.push(
                    div()
                        .absolute()
                        .right(px(vw - dock_x + 12.0))
                        .top(px(chips_y - 20.0))
                        .font_family(style::mono())
                        .text_size(px(10.0))
                        .text_color(style::faint())
                        .child(i18n::t("workspace_composing").upper())
                        .into_any_element(),
                );
            }
            if self.ws.show_activity {
                out.push(self.render_activity(dock_x, dock_y - 12.0));
            }
        }
        if !self.ws.notices.is_empty() {
            out.push(self.render_notices(vw, dock_y - 16.0, cx));
        }
        out
    }

    fn render_ws_chips(&mut self, right: f32, y: f32, cx: &mut Context<Self>) -> AnyElement {
        let active = self.ws.active.id;
        let composing = self.ws_composing().map(String::from);
        let mut chips: Vec<AnyElement> = Vec::new();
        let mut w = 0.0;
        for d in &self.ws.defs {
            let on = active == Some(d.index);
            let busy = composing.as_deref() == Some(d.name.as_str());
            let text = format!("{} {}{}", d.index, d.label().upper(), if busy { " …" } else { "" });
            w += text.chars().count() as f32 * MONO_10_CH + 20.0 + 6.0;
            let index = d.index;
            chips.push(
                div()
                    .id(SharedString::from(format!("ws-chip-{}", d.name)))
                    .flex_none()
                    .h(px(CHIP_H))
                    .px(px(9.0))
                    .flex()
                    .items_center()
                    .rounded(px(8.0))
                    .border_1()
                    .font_family(style::mono())
                    .text_size(px(10.0))
                    .cursor_pointer()
                    .when(on, |c| c.bg(style::text()).border_color(style::text()).text_color(style::bg()))
                    .when(!on, |c| c.bg(style::tile()).border_color(style::edge()).text_color(style::muted()).hover(|s| s.border_color(style::edge_lit())))
                    .child(text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_this, _e, _w, cx| {
                            hyprws::focus(index);
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element(),
            );
        }
        if !self.ws.activity.is_empty() {
            let label = i18n::t("ws_activity").upper();
            w += label.chars().count() as f32 * MONO_10_CH + 20.0 + 6.0;
            let open = self.ws.show_activity;
            chips.push(
                div()
                    .id("ws-activity")
                    .flex_none()
                    .h(px(CHIP_H))
                    .px(px(9.0))
                    .flex()
                    .items_center()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(if open { style::edge_lit() } else { style::edge() })
                    .bg(style::tile())
                    .font_family(style::mono())
                    .text_size(px(10.0))
                    .text_color(if open { style::text() } else { style::faint() })
                    .cursor_pointer()
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.ws.show_activity = !this.ws.show_activity;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        let x = right - 12.0 - w;
        self.desk.hit.push((x, y, w, CHIP_H));
        div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(CHIP_H)).flex().gap(px(6.0)).children(chips).into_any_element()
    }

    /// The composer's turns, newest first ("09:13 WORK · 2 tiles updated · 3 tools").
    fn render_activity(&mut self, right: f32, bottom: f32) -> AnyElement {
        let rows: Vec<AnyElement> = self
            .ws
            .activity
            .iter()
            .rev()
            .take(12)
            .map(|a| {
                let tools = if a.tools > 0 { format!(" · {}", i18n::tf("ws_tools", a.tools)) } else { String::new() };
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(a.at.format("%H:%M").to_string()))
                    .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(self.ws.label_of(&a.ws).upper()))
                    .child(div().min_w_0().font_family(style::sans()).text_size(px(12.0)).text_color(style::text()).child(format!("{}{tools}", a.text)))
                    .into_any_element()
            })
            .collect();
        let h = 40.0 + rows.len() as f32 * 20.0;
        let w = NOTICE_W;
        let x = (right - 12.0 - w).max(12.0);
        self.desk.hit.push((x, bottom - h, w, h));
        div()
            .absolute()
            .left(px(x))
            .top(px(bottom - h))
            .w(px(w))
            .h(px(h))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .overflow_hidden()
            .rounded(px(14.0))
            .bg(style::tile())
            .border_1()
            .border_color(style::edge())
            .child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(i18n::t("ws_activity").upper()))
            .children(rows)
            .into_any_element()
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
            NoticeKind::Failed => named("ws_failed"),
            NoticeKind::Said(s) => format!("{name} · {s}"),
            NoticeKind::OpenUrl(url) => i18n::t("ws_open_host").replace("{host}", &host_of(url)),
        }
    }

    fn render_notices(&mut self, vw: f32, bottom: f32, cx: &mut Context<Self>) -> AnyElement {
        let mut cards: Vec<AnyElement> = Vec::new();
        let mut total = 0.0;
        let notices: Vec<(u64, NoticeKind, Option<String>, Option<Vec<(char, String)>>, Option<String>, bool)> =
            self.ws.notices.iter().map(|n| (n.id, n.kind.clone(), n.ws.clone(), n.diff.clone(), n.error.clone(), n.until.is_none())).collect();
        for (id, kind, ws, diff, error, sticky) in notices {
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
                NoticeKind::Budget | NoticeKind::Failed | NoticeKind::Said(_) => {}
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
            total += h + 8.0;
            cards.push(
                div()
                    .id(SharedString::from(format!("notice-{id}")))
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
                    .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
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
            .gap(px(8.0))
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
