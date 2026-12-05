//! The launcher (os-snap with nothing to open): what to capture (region, window, screen), after how
//! long (now, 3, 5 or 10 seconds), or record the screen, or open a picture to annotate. A capture runs
//! in a new os-snap (`--capture`), after this window is gone.
use crate::i18n::t;
use crate::ui::{self, label};
use gpui::{div, prelude::*, px, Context, FocusHandle, KeyDownEvent, PathPromptOptions, SharedString, Window};
use os_ui::icons::{icon, tip_keys, Icon};
use os_ui::{chrome, style};

pub const W: f32 = 404.0;
pub const H: f32 = 196.0;
const DELAYS: [u64; 4] = [0, 3, 5, 10];

pub struct Launcher {
    pub focus: FocusHandle,
    delay: u64,
}

impl Launcher {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Launcher { focus: cx.focus_handle(), delay: 0 }
    }

    fn capture(&mut self, mode: &str, window: &mut Window) {
        let exe = std::env::current_exe().unwrap_or_else(|_| "os-snap".into());
        let delay = self.delay.to_string();
        if let Err(e) = ui::spawn(&exe.to_string_lossy(), &["--capture".as_ref(), mode.as_ref(), "--delay".as_ref(), delay.as_ref()]) {
            log::warn!("[snap] {e}");
        }
        window.remove_window();
    }

    fn record(&mut self, window: &mut Window) {
        if let Err(e) = ui::spawn("os-ctl", &["rec".as_ref()]) {
            log::warn!("[snap] os-ctl rec: {e}");
        }
        window.remove_window();
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        let handle = window.window_handle();
        cx.spawn(async move |_this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    cx.update(|cx| {
                        if crate::open_editor(p, cx).is_ok() {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        }
                    });
                }
            }
        })
        .detach();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "1" => self.capture("region", window),
            "2" => self.capture("window", window),
            "3" => self.capture("screen", window),
            "r" => self.record(window),
            "o" => self.open(window, cx),
            "d" => {
                let i = DELAYS.iter().position(|d| *d == self.delay).unwrap_or(0);
                self.delay = DELAYS[(i + 1) % DELAYS.len()];
                cx.notify();
            }
            "escape" | "q" => window.remove_window(),
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// A big key: the icon over its name (the launcher's choices).
fn choice(id: &'static str, ic: Icon, name: &'static str, keys: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(72.0))
        .h(px(64.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .rounded(px(style::RADIUS))
        .bg(style::key())
        .cursor_pointer()
        .hover(|s| s.bg(style::key_hover()))
        .tooltip(tip_keys(name, keys))
        .child(icon(ic, 20.0, style::text()))
        .child(label(name, style::muted()))
}

impl Render for Launcher {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let delays: Vec<_> = DELAYS
            .iter()
            .map(|&d| {
                let on = self.delay == d;
                let text = if d == 0 { t("now").to_string() } else { format!("{d} s") };
                div()
                    .id(SharedString::from(format!("delay-{d}")))
                    .h(px(24.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .when(on, |s| s.bg(style::key()))
                    .hover(|s| s.bg(style::key_hover()))
                    .child(label(text, if on { style::text() } else { style::muted() }).font_features(style::tabular()))
                    .on_click(cx.listener(move |this, _e, _w, cx| {
                        this.delay = d;
                        cx.notify();
                    }))
            })
            .collect();
        div()
            .id("launcher")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .child(
                div()
                    .h(px(44.0))
                    .flex_none()
                    .px(px(14.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(Icon::Camera, 16.0, style::muted()))
                    .child(div().flex_1().font_family(style::sans()).text_size(px(13.0)).child(t("title")))
                    .child(chrome::window_controls()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(14.0))
                    .child(choice("c-region", Icon::Region, t("region"), "1").on_click(cx.listener(|this, _e, w, _cx| this.capture("region", w))))
                    .child(choice("c-window", Icon::AppWindow, t("window"), "2").on_click(cx.listener(|this, _e, w, _cx| this.capture("window", w))))
                    .child(choice("c-screen", Icon::Desktop, t("screen"), "3").on_click(cx.listener(|this, _e, w, _cx| this.capture("screen", w))))
                    .child(div().flex_1())
                    .child(choice("c-record", Icon::Video, t("record"), "R").on_click(cx.listener(|this, _e, w, _cx| this.record(w))))
                    .child(ui::key("c-open", Icon::FolderOpen, t("open_file"), "O", true, false).on_click(cx.listener(|this, _e, w, cx| this.open(w, cx)))),
            )
            .child(
                div()
                    .mt(px(14.0))
                    .px(px(14.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(div().id("delay-icon").tooltip(tip_keys(t("delay"), "D")).child(icon(Icon::Timer, 14.0, style::muted())))
                    .child(div().w(px(6.0)))
                    .children(delays),
            )
    }
}
