//! A pinned shot: a small borderless window holding the picture, floating over every workspace
//! (Hyprland's rule for the `os-snap-pin` class). Drag it anywhere to move it; Esc, a double click, a
//! right click or its close key take it away.
use crate::i18n::t;
use crate::ui::key;
use gpui::{div, img, prelude::*, px, Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, RenderImage, StyledImage, Window};
use os_ui::icons::Icon;
use os_ui::style;
use std::sync::Arc;

/// The longest side a pin opens at (logical px).
pub const MAX_SIDE: f32 = 520.0;

pub struct Pin {
    pub focus: FocusHandle,
    image: Arc<RenderImage>,
}

impl Pin {
    pub fn new(image: Arc<RenderImage>, cx: &mut Context<Self>) -> Self {
        Pin { focus: cx.focus_handle(), image }
    }
}

/// The pin window's size for a `w`×`h` shot: its own size, the long side at most MAX_SIDE.
pub fn size_for(w: u32, h: u32) -> (f32, f32) {
    let k = (MAX_SIDE / w.max(h).max(1) as f32).min(1.0);
    ((w as f32 * k).max(48.0), (h as f32 * k).max(48.0))
}

impl Render for Pin {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("pin")
            .track_focus(&self.focus)
            .group("pin")
            .relative()
            .size_full()
            .bg(style::bg())
            .on_key_down(cx.listener(|_this, ev: &KeyDownEvent, window, cx| {
                if matches!(ev.keystroke.key.as_str(), "escape" | "q") {
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _cx| {
                if ev.click_count >= 2 {
                    window.remove_window();
                } else {
                    window.start_window_move();
                }
            })
            .on_mouse_down(MouseButton::Right, |_ev, window, _cx| window.remove_window())
            .child(img(self.image.clone()).size_full().object_fit(ObjectFit::Contain))
            .child(
                div()
                    .absolute()
                    .top(px(6.0))
                    .right(px(6.0))
                    .opacity(0.0)
                    .group_hover("pin", |s| s.opacity(1.0))
                    .rounded(px(9.0))
                    .bg(style::key())
                    .child(key("unpin", Icon::Close, t("unpin"), "ESC", true, false).on_mouse_down(MouseButton::Left, |_ev, window, cx| {
                        cx.stop_propagation();
                        window.remove_window();
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_open_small() {
        assert_eq!(size_for(400, 200), (400.0, 200.0));
        assert_eq!(size_for(2080, 1040), (520.0, 260.0));
        assert_eq!(size_for(10, 900), (48.0, 520.0));
    }
}
