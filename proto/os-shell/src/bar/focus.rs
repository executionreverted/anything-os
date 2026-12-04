//! The focus session in the top bar (focus.rs): while one runs, a module before the bell with the
//! minutes left in mono over a thin progress line (ink on the seam, no glow); a click opens the bell's
//! dropdown, whose FOCUS key starts a session of the default length or ends the running one. Nothing
//! here animates: the bar's minute tick redraws it.
use super::ui::key;
use crate::focus::View;
use crate::i18n;
use crate::style;
use crate::topbar::{Bar, Module};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::icons::tip;

/// The progress line's length and weight.
const TRACK_W: f32 = 44.0;
const TRACK_H: f32 = 2.0;

impl Bar {
    /// The running session: "42 MIN" over its progress line.
    pub(crate) fn focus_module(&self, v: &View, cx: &mut Context<Self>) -> AnyElement {
        let fill = (TRACK_W * v.progress).round();
        let mut words = i18n::tf("focus_tip", &v.until);
        if !v.intent.is_empty() {
            words = format!("{} · {words}", v.intent);
        }
        div()
            .id("bar-focus")
            .h(px(30.0))
            .px(px(9.0))
            .rounded(px(10.0))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(3.0))
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .tooltip(tip(words))
            .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(i18n::tf("focus_min", v.left_min)))
            .child(
                div()
                    .w(px(TRACK_W))
                    .h(px(TRACK_H))
                    .bg(style::edge())
                    .child(div().w(px(fill)).h_full().bg(style::text())),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|bar, _, window, cx| {
                    cx.stop_propagation();
                    bar.toggle(Module::Bell, window, cx);
                }),
            )
            .into_any_element()
    }

    /// The bell dropdown's key: FOCUS <default minutes>, or END FOCUS while a session runs.
    pub(crate) fn focus_key(&self, running: bool, minutes: u32, cx: &mut Context<Self>) -> AnyElement {
        let text = if running { i18n::t("focus_end").to_string() } else { i18n::tf("focus_start_key", minutes) };
        key("bell-focus", text, running)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.shell.update(cx, |shell, cx| {
                        if running {
                            shell.focus_stop();
                        } else {
                            shell.focus_start(Some(minutes), "");
                        }
                        cx.notify();
                    });
                    bar.close(cx);
                }),
            )
            .into_any_element()
    }
}
