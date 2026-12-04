//! The Live view: one card per agent process running right now (any harness, in a terminal or in this
//! app's chat) with its state, the tool it is on, how long it has been up and a CPU activity bar. Keys
//! on a card focus its window, open its session, or stop it (after a confirm; a second stop kills).
use crate::i18n::t;
use crate::model::*;
use crate::{icon_key, keycap, label, module, procs, title_of, Hub, View, GAP, INNER, PAD};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, MouseButton, SharedString, Window};
use os_ui::dotmatrix;
use os_ui::icons::{icon, Icon};
use os_ui::style;

const CARD_W: f32 = 300.0;
const CARD_H: f32 = 150.0;

fn activity_bar(history: &[u32], color: gpui::Rgba) -> AnyElement {
    div()
        .flex()
        .items_end()
        .gap(px(2.0))
        .children(history.iter().map(|&lv| {
            div().flex().flex_col().gap(px(2.0)).children((0..3u32).rev().map(move |row| div().size(px(3.0)).rounded_full().bg(if lv > row { color } else if row == 0 { style::faint() } else { style::dot_off_tile() })))
        }))
        .into_any_element()
}

impl Hub {
    fn live_title(&self, l: &Live) -> String {
        l.session.as_ref().and_then(|k| self.session(k)).map(title_of).or_else(|| l.name.clone()).unwrap_or_else(|| format!("{} {}", t("pid"), l.pid))
    }

    fn focus_agent(&mut self, live: &Live, cx: &mut Context<Self>) {
        let pid = live.pid;
        let Some(wpid) = live.window_pid.filter(|_| !live.in_mux && !live.in_app) else {
            self.card_flash(pid, "no_window", true, cx);
            return;
        };
        self.bg(cx, move || procs::focus_window(wpid), move |this, ok, cx| this.card_flash(pid, if ok { "focused_key" } else { "failed" }, !ok, cx));
    }

    /// Opens a card's session in the Sessions view.
    fn open_live_session(&mut self, card: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.snap.live.get(card).and_then(|l| l.session.clone()) else { return };
        self.open_session(key, window, cx);
    }

    /// Asks to stop the agent of a card; a second ask on one that did not exit yet is a forced kill.
    fn stop_card(&mut self, card: usize, cx: &mut Context<Self>) {
        let Some(l) = self.snap.live.get(card).cloned() else { return };
        if l.harness == Harness::Os {
            self.card_flash(l.pid, "shell", true, cx);
            return;
        }
        let force = self.stopping.contains_key(&l.pid);
        let name = self.live_title(&l);
        self.ask_stop(l.pid, force, name, cx);
    }

    pub fn live_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let n = self.snap.live.len();
        let per_row = (((self.main_w - PAD * 2.0 - INNER * 2.0) + GAP) / (CARD_W + GAP)).floor().max(1.0) as usize;
        let mv = |s: &mut Self, d: isize| {
            if n > 0 {
                s.live_sel = (s.live_sel as isize + d).clamp(0, n as isize - 1) as usize;
            }
        };
        match key {
            "tab" => self.cycle_side(false, window, cx),
            "left" => mv(self, -1),
            "right" => mv(self, 1),
            "up" => mv(self, -(per_row as isize)),
            "down" => mv(self, per_row as isize),
            "enter" => self.open_live_session(self.live_sel, window, cx),
            "f" => {
                if let Some(l) = self.snap.live.get(self.live_sel).cloned() {
                    self.focus_agent(&l, cx);
                }
            }
            "delete" => self.stop_card(self.live_sel, cx),
            "escape" => self.go(View::Overview, None, window, cx),
            _ => return false,
        }
        true
    }

    fn card(&self, i: usize, l: &Live, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let title = self.live_title(l);
        let up_min = ((now - l.started_ms).max(0) / 60_000).min(99 * 60 + 59);
        let up = format!("{:02}:{:02}", up_min / 60, up_min % 60);
        let stopping = self.stopping.contains_key(&l.pid);
        let (state, color) = match l.activity {
            _ if stopping => (t("stopping"), style::muted()),
            Activity::Working => (t("working"), style::text()),
            Activity::Idle => (t("idle"), style::muted()),
            // red: NEEDS-YOU (the agent hit an error or waits for an answer)
            Activity::Attention => (t("attention"), style::red()),
        };
        let can_open = l.session.as_ref().map_or(false, |k| self.session(k).is_some());
        let can_focus = l.window_pid.is_some() && !l.in_mux && !l.in_app && l.harness != Harness::Os;
        let flash = self.card_flash.filter(|f| f.0 == l.pid);
        let selected = i == self.live_sel;
        let where_: String = if l.in_app {
            t("in_app").into()
        } else if l.harness == Harness::Os {
            t("shell").into()
        } else if l.in_mux {
            t("in_tmux").into()
        } else if l.window_pid.is_none() {
            t("no_window").into()
        } else {
            String::new()
        };
        let live = l.clone();
        let focus_key = icon_key(SharedString::from(format!("focus-{i}")), Icon::AppWindow, format!("{}  F", t("focus")), can_focus).when(can_focus, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.focus_agent(&live, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        });
        let open_key = icon_key(SharedString::from(format!("open-{i}")), Icon::FileText, format!("{}  ENTER", t("open_session")), can_open).when(can_open, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, w, cx| {
                    this.open_live_session(i, w, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        });
        let can_stop = l.harness != Harness::Os;
        let stop_key = icon_key(SharedString::from(format!("stop-{i}")), Icon::Stop, format!("{}  DEL", t(if stopping { "kill" } else { "stop" })), can_stop).when(can_stop, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.stop_card(i, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        });
        div()
            .id(SharedString::from(format!("card-{i}")))
            .relative()
            .w(px(CARD_W))
            .h(px(CARD_H))
            .flex_none()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .rounded(px(12.0))
            .bg(style::bg())
            .border_1()
            .border_color(if selected { style::edge_lit() } else { style::edge() })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.live_sel = i;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .h(px(20.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(keycap(l.harness, l.activity != Activity::Idle))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(l.project()))
                    .child(icon(Icon::Clock, 12.0, style::faint()))
                    .child(dotmatrix::dot_text(&up, 1.6, style::muted(), style::dot_off_tile())),
            )
            .child(div().h(px(18.0)).flex_none().min_w_0().truncate().font_family(style::sans()).text_size(px(12.5)).line_height(px(18.0)).text_color(style::muted()).child(title))
            .child(div().h(px(14.0)).flex_none().flex().items_center().gap(px(8.0)).child(activity_bar(&l.history, color)).child(label(state, color)).when(!where_.is_empty(), |d| d.child(label(where_, style::faint()))))
            .child(
                div().h(px(20.0)).flex_none().flex().items_center().gap(px(6.0)).when_some(l.tool.clone(), |d, tool| {
                    d.child(icon(crate::reader::tool_icon(&tool), 12.0, style::muted())).child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.5)).text_color(style::muted()).child(tool.to_ascii_uppercase()))
                }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(focus_key)
                    .child(open_key)
                    .child(div().flex_1().children(flash.map(|(_, k, bad, _)| {
                        // red: NEEDS-YOU (the key failed)
                        label(t(k), if bad { style::red() } else { style::text() })
                    })))
                    .child(stop_key),
            )
            .into_any_element()
    }

    pub fn render_live(&self, cx: &mut Context<Self>) -> Div {
        let body: AnyElement = if self.snap.live.is_empty() {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(label(if self.loaded { t("none_running") } else { t("scanning") }, style::muted()))
                .child(label(t("none_running_sub"), style::faint()))
                .into_any_element()
        } else {
            let now = now_ms();
            let cards: Vec<AnyElement> = self.snap.live.iter().enumerate().map(|(i, l)| self.card(i, l, now, cx)).collect();
            div().id("live-cards").flex_1().min_h_0().overflow_y_scroll().p(px(INNER)).flex().flex_wrap().content_start().gap(px(GAP)).children(cards).into_any_element()
        };
        let working = self.snap.live.iter().filter(|l| l.activity == Activity::Working).count();
        div().absolute().top(px(PAD)).left(px(PAD)).right(px(PAD)).bottom(px(PAD)).flex().flex_col().child(
            module()
                .flex_1()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(crate::BAR_H))
                        .flex_none()
                        .px(px(INNER + 6.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .border_b_1()
                        .border_color(style::edge())
                        .child(icon(Icon::Sparkles, 14.0, style::muted()))
                        .child(label(t("running_now"), style::muted()))
                        .child(label(if self.snap.live.is_empty() { String::new() } else { format!("{}  {} {}", self.snap.live.len(), working, t("working")) }, style::faint()))
                        .child(div().flex_1())
                        .child(label(t("live_keys"), style::faint())),
                )
                .child(body)
                .children(self.render_bays(cx)),
        )
    }
}
