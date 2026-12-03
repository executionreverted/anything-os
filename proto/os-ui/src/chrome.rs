//! Window controls: the three small keycaps at the right end of an app header.
//! Minimize asks the window manager (via `os-ctl minimize`), fullscreen toggles the window, close
//! removes it. They are pointer-only: no keyboard path and no animation.
use gpui::{div, prelude::*, px, Rgba, Window};

use crate::style;

/// Minimizes the active window by handing it to the window manager. The child is reaped on its own
/// thread so the UI thread never waits on it and no zombie is left behind.
fn minimize() {
    use std::process::{Command, Stdio};
    let spawned = Command::new("os-ctl")
        .arg("minimize")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut child) = spawned {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// The three header keys: minimize (–), fullscreen (□), close (×).
/// The close key's glyph turns red only on hover (destructive).
pub fn window_controls() -> impl IntoElement {
    let key = |id: &'static str, glyph: &'static str, hover_ink: Rgba, action: fn(&mut Window)| {
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(22.0))
            .h(px(18.0))
            .rounded(px(6.0))
            .bg(style::key())
            .border_1()
            .border_color(style::edge())
            .font_family(style::mono())
            .text_size(px(11.0))
            .text_color(style::muted())
            .cursor_pointer()
            .hover(move |s| s.bg(style::key_hover()).text_color(hover_ink))
            .child(glyph)
            .on_mouse_down(gpui::MouseButton::Left, move |_ev, window, cx| {
                cx.stop_propagation();
                action(window)
            })
    };

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .child(key("window-minimize", "–", style::text(), |_| minimize()))
        .child(key("window-fullscreen", "□", style::text(), |window| window.toggle_fullscreen()))
        .child(key("window-close", "×", style::red(), |window| window.remove_window())) // red: DESTRUCTIVE
}
