//! App window chrome: the window body's material and the window controls (the three small keycaps at
//! the right end of an app header). Minimize asks the window manager (via `os-ctl minimize`),
//! fullscreen toggles the window, close closes it the way the window manager's close does: through
//! the window's close check (`on_close`), when the app set one. They are pointer-only: no keyboard
//! path and no animation.
use gpui::{div, prelude::*, px, App, Global, Rgba, Window, WindowId};
use std::collections::HashMap;
use std::rc::Rc;

use crate::icons::{icon, Icon};
use crate::{look, style};

/// The app window body (`style::Level::Window`): a translucent lifted tint over the backdrop. The
/// window must open with `WindowBackgroundAppearance::Transparent`; Hyprland draws the hairline edge
/// and, on Full, blurs what is behind. Re-reads the look when the theme or the tier changed, so a
/// window follows the Settings slider at its next frame.
pub fn window_fill() -> Rgba {
    look::refresh();
    style::surface(style::Level::Window, look::look().tier).fill
}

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

type CloseCheck = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

/// The close checks of the windows that set one.
#[derive(Default)]
struct CloseChecks(HashMap<WindowId, CloseCheck>);

impl Global for CloseChecks {}

/// Sets the window's close check: `check` answers whether the window may close now (false: it stays,
/// e.g. to ask first). The window manager's close and the header's close key both go through it.
pub fn on_close(window: &mut Window, cx: &mut App, check: impl Fn(&mut Window, &mut App) -> bool + 'static) {
    let check: CloseCheck = Rc::new(check);
    let wm = check.clone();
    window.on_window_should_close(cx, move |w, cx| wm(w, cx));
    cx.default_global::<CloseChecks>().0.insert(window.window_handle().window_id(), check);
}

/// Closes the window as the window manager's close would: its close check first, if it has one.
pub fn close(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let check = cx.try_global::<CloseChecks>().and_then(|c| c.0.get(&id).cloned());
    if check.is_none_or(|f| f(window, cx)) {
        if cx.has_global::<CloseChecks>() {
            cx.global_mut::<CloseChecks>().0.remove(&id);
        }
        window.remove_window();
    }
}

/// The three header keys: minimize, fullscreen, close (line icons).
/// The close key's icon turns red only on hover (destructive).
pub fn window_controls() -> impl IntoElement {
    let key = |id: &'static str, glyph: Icon, hover_ink: Rgba, action: fn(&mut Window, &mut App)| {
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
            .cursor_pointer()
            .group(id)
            .hover(|s| s.bg(style::key_hover()))
            .child(icon(glyph, 12.0, style::muted()).group_hover(id, move |s| s.text_color(hover_ink)))
            .on_mouse_down(gpui::MouseButton::Left, move |_ev, window, cx| {
                cx.stop_propagation();
                action(window, cx)
            })
    };

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .child(key("window-minimize", Icon::Minus, style::text(), |_, _| minimize()))
        .child(key("window-fullscreen", Icon::Maximize, style::text(), |window, _| window.toggle_fullscreen()))
        .child(key("window-close", Icon::Close, style::red(), close)) // red: DESTRUCTIVE
}
