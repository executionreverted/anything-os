//! The recording control: a small floating window with the recording's time, Pause (Resume) and
//! Stop, for when the shell is not running (the shell's recording dot is this control otherwise). It
//! reads os-ctl's state file twice a second, sends `os-ctl rec pause|resume|stop`, and goes once the
//! recording is over.
use crate::i18n::t;
use crate::rec::{mmss, read_state, State};
use crate::ui::{key, label};
use gpui::{div, prelude::*, px, Context, FocusHandle, Window};
use os_ui::icons::{icon, Icon};
use os_ui::{chrome, kit, style};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const W: f32 = 268.0;
pub const H: f32 = 44.0;
/// How long it waits for a recording to show up before it goes.
const GRACE: Duration = Duration::from_secs(6);

pub struct Control {
    pub focus: FocusHandle,
    state: State,
    seen: bool,
    started: Instant,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// os-ctl rec <op>, off the UI thread.
fn rec(op: &str) {
    if let Err(e) = crate::ui::spawn("os-ctl", &["rec".as_ref(), op.as_ref()]) {
        log::warn!("[snap] os-ctl rec {op}: {e}");
    }
}

impl Control {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let state = read_state();
            let keep = this
                .update_in(cx, |c, window, cx| {
                    c.state = state;
                    if matches!(state, State::Running { .. } | State::Paused { .. }) {
                        c.seen = true;
                    }
                    let over = match state {
                        State::None | State::Stopping => c.seen || c.started.elapsed() > GRACE,
                        _ => false,
                    };
                    if over {
                        window.remove_window();
                        return false;
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        })
        .detach();
        Control { focus: cx.focus_handle(), state: read_state(), seen: false, started: Instant::now() }
    }
}

impl Render for Control {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paused = matches!(self.state, State::Paused { .. });
        let secs = self.state.seconds(now());
        // The kit's transport: the state's glyph, the time as a live readout on a sunken window, the
        // keys in a cluster; the window body around them (a strip of os-files' header measures).
        div()
            .id("rec-control")
            .track_focus(&self.focus)
            .size_full()
            .px(px(kit::m::STRIP_PX))
            .flex()
            .items_center()
            .gap(px(kit::m::STRIP_GAP + 2.0))
            .bg(chrome::window_fill())
            .on_mouse_down(gpui::MouseButton::Left, |_ev, window, _cx| window.start_window_move())
            // red: the screen is being recorded (a live state, not decoration)
            .child(icon(if paused { Icon::Pause } else { Icon::Video }, kit::m::ICON_SMALL, if paused { style::muted() } else { style::red() }))
            .child(kit::lcd(&mmss(secs), kit::m::LCD_DOT_SMALL, !paused).h(px(H - 12.0)).px(px(8.0)))
            .child(div().flex_1().min_w_0().truncate().child(label(t(if paused { "rec_paused" } else { "recording" }), style::faint())))
            .child(
                kit::cluster()
                    .child(key("rec-pause", if paused { Icon::Play } else { Icon::Pause }, t(if paused { "resume" } else { "pause" }), "", true, paused).on_click(cx.listener(move |_this, _e, _w, _cx| {
                        rec(if paused { "resume" } else { "pause" });
                    })))
                    .child(key("rec-stop", Icon::Stop, t("stop"), "", true, false).on_click(cx.listener(|_this, _e, _w, _cx| rec("stop")))),
            )
    }
}
