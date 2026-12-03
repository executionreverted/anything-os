//! Top status strip: clock, date, agent state word and the EDIT key.
use crate::{i18n, style, AgentState, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};

impl Shell {
    pub(crate) fn render_topbar(&self, cx: &mut Context<Self>) -> AnyElement {
        use chrono::{Datelike, Timelike};
        let now = chrono::Local::now();
        let days = i18n::weekdays_short();
        let months = i18n::months_short();
        let date = format!("{} {:02} {}", days[now.weekday().num_days_from_monday() as usize], now.day(), months[now.month0() as usize]);
        let clock = format!("{:02}:{:02}", now.hour(), now.minute());
        // Agent state word. A permission ask is shown by the orb and the caption, so here it stays ink;
        // red only when there is no agent at all.
        let (state_word, state_color) = match self.state {
            AgentState::Idle => (i18n::t("state_idle"), style::faint()),
            AgentState::Thinking => (i18n::t("state_thinking"), style::text()),
            AgentState::Connecting => (i18n::t("state_connecting"), style::muted()),
            AgentState::Permission => (i18n::t("state_alert"), style::text()),
            AgentState::Offline => (i18n::t("state_offline"), style::red()), // red: NEEDS-YOU
        };
        let edit_label = if self.desk.edit { i18n::t("done") } else { i18n::t("edit") };

        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(56.0))
            .px(px(28.0))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.0))
                    .child(div().font_family(style::mono()).text_size(px(15.0)).text_color(style::text()).child(clock))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(date))
                    .child(div().w(px(1.0)).h(px(10.0)).bg(style::edge()))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(state_color).child(state_word)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(
                        div()
                            .id("edit-key")
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(10.0))
                            .bg(if self.desk.edit { style::text() } else { style::key() })
                            .border_1()
                            .border_color(style::edge())
                            .cursor_pointer()
                            .font_family(style::mono())
                            .text_size(px(11.0))
                            .text_color(if self.desk.edit { style::bg() } else { style::text() })
                            .child(edit_label)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _e, _w, cx| {
                                    this.toggle_edit();
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .into_any_element()
    }
}
