//! The recording dot: while a screen recording runs (or is paused), a small pill on the Overlay layer
//! (`os-recdot`, top right under the bar) shows a red dot and the time, so the recording stays visible
//! over fullscreen windows that cover the bar and the Island. A click opens it into PAUSE / RESUME and
//! STOP; a click on the dot closes it again. It is hidden while the capture picker is up and while the
//! screen is locked, and gone when nothing records. With layer-shell only (the single dev window shows
//! the bar). It redraws once a second while recording, never while paused.
use crate::capture::{elapsed, Recording};
use crate::{i18n, style, Shell};
use gpui::{div, point, prelude::*, px, size, AnyWindowHandle, App, Bounds, Context, Entity, MouseButton, Window};
use std::time::Duration;

/// The surface: the open pill's size; the closed pill sits at its right edge.
const SURFACE_W: f32 = 232.0;
const H: f32 = 30.0;
const CLOSED_W: f32 = 84.0;
/// Under the top bar, at the right edge.
const MARGIN_TOP: f32 = 62.0;
const MARGIN_RIGHT: f32 = 16.0;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Surface {
    Closed,
    Opening,
    Open(AnyWindowHandle),
}

pub(crate) struct Dot {
    pub surface: Surface,
    /// Opened into its keys.
    pub open: bool,
}

impl Dot {
    pub fn new() -> Self {
        Dot { surface: Surface::Closed, open: false }
    }
}

/// The dot is shown: something records, the picker is down, the screen is not locked, and the shell
/// has layer surfaces.
pub(crate) fn wanted(recording: bool, picker: bool, locked: bool, layers: bool) -> bool {
    recording && !picker && !locked && layers
}

/// The pill's width (its input region): closed, or open with its keys.
fn pill_w(open: bool) -> f32 {
    if open { SURFACE_W } else { CLOSED_W }
}

struct DotView {
    shell: Entity<Shell>,
    /// A redraw is set for the next second.
    ticking: bool,
}

impl Render for DotView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (wanted, rec, open) = {
            let s = self.shell.read(cx);
            (s.rec_dot_wanted(), s.capture.recording, s.capture.dot.open)
        };
        let Some(rec) = rec.filter(|_| wanted) else {
            self.shell.update(cx, |shell, _| shell.capture.dot.surface = Surface::Closed);
            window.remove_window();
            return div().into_any_element();
        };
        let w = pill_w(open);
        window.set_input_region(Some(&[Bounds::new(point(px(SURFACE_W - w), px(0.0)), size(px(w), px(H)))]));
        // The time turns once a second (nothing in between); a paused recording holds still.
        if rec.paused.is_none() && !self.ticking {
            self.ticking = true;
            let ms = 1000 - std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_millis() as u64) + 10;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(ms)).await;
                let _ = this.update(cx, |v, cx| {
                    v.ticking = false;
                    cx.notify();
                });
            })
            .detach();
        }
        let shell = self.shell.clone();
        div().size_full().flex().justify_end().child(self.shell.read(cx).render_rec_dot(rec, open, shell)).into_any_element()
    }
}

fn open_surface(cx: &mut App, shell: Entity<Shell>) {
    #[cfg(target_os = "linux")]
    {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        use gpui::{WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), size(px(SURFACE_W), px(H))))),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "os-recdot".into(),
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::RIGHT,
                margin: Some((px(MARGIN_TOP), px(MARGIN_RIGHT), px(0.0), px(0.0))),
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let s = shell.clone();
        let opened = cx.open_window(options, move |_, cx| {
            cx.new(|cx| {
                cx.observe(&s, |_, _, cx| cx.notify()).detach();
                DotView { shell: s, ticking: false }
            })
        });
        shell.update(cx, |shell, _| {
            shell.capture.dot.surface = match opened {
                Ok(h) => Surface::Open(h.into()),
                Err(e) => {
                    log::warn!("[recdot] no surface: {e}");
                    Surface::Closed
                }
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (cx, shell);
    }
}

impl Shell {
    fn rec_dot_wanted(&self) -> bool {
        wanted(self.capture.recording.is_some(), self.grab.open, self.away.presence.locked(), self.dock_window.is_some())
    }

    /// The shared ticker: opens the dot's surface when it is wanted (it removes itself when not).
    pub(crate) fn sync_rec_dot(&mut self, cx: &mut Context<Self>) {
        let wanted = self.rec_dot_wanted();
        if !wanted {
            self.capture.dot.open = false;
        }
        if wanted && self.capture.dot.surface == Surface::Closed {
            self.capture.dot.surface = Surface::Opening;
            let shell = cx.entity();
            cx.defer(move |cx| open_surface(cx, shell));
        }
    }

    fn render_rec_dot(&self, rec: Recording, open: bool, shell: Entity<Shell>) -> gpui::AnyElement {
        let paused = rec.paused.is_some();
        let dot = div().size(px(8.0)).rounded_full();
        // red: RECORDING; paused it is an outline (nothing is being recorded).
        let dot = if paused { dot.border_1().border_color(style::red()) } else { dot.bg(style::red()) };
        let toggle = shell.clone();
        let head = div()
            .id("recdot-head")
            .flex_none()
            .w(px(CLOSED_W - 2.0))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.0))
            .cursor_pointer()
            .child(dot)
            .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(elapsed(rec)))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                toggle.update(cx, |s, cx| {
                    s.capture.dot.open = !s.capture.dot.open;
                    cx.notify();
                });
            });
        let key = |id: &'static str, label: &'static str, verb: &'static str| {
            let shell = shell.clone();
            div()
                .id(id)
                .h(px(22.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(style::RADIUS_KEY))
                .bg(style::key())
                .hover(|s| s.bg(style::key_hover()))
                .cursor_pointer()
                .font_family(style::mono())
                .text_size(px(10.0))
                .text_color(style::text())
                .child(i18n::t(label))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    if let Err(e) = crate::rules::detach("os-ctl", &["rec", verb]) {
                        log::warn!("[recdot] {e}");
                    }
                    shell.update(cx, |s, cx| {
                        s.capture.dot.open = false;
                        cx.notify();
                    });
                })
        };
        let mut pill = div()
            .w(px(pill_w(open)))
            .h(px(H))
            .flex()
            .items_center()
            .gap(px(4.0))
            .rounded(px(style::RADIUS_PANEL))
            .bg(style::card())
            .border_1()
            .border_color(style::edge());
        if open {
            pill = pill.child(div().flex_1().flex().justify_end().gap(px(4.0)).child(if paused { key("recdot-resume", "act_resume", "resume") } else { key("recdot-pause", "act_pause", "pause") }).child(key("recdot-stop", "act_stop", "stop")));
        }
        pill.child(head).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_only_while_recording_outside_the_picker_and_the_lock() {
        assert!(wanted(true, false, false, true));
        assert!(!wanted(false, false, false, true));
        assert!(!wanted(true, true, false, true));
        assert!(!wanted(true, false, true, true));
        assert!(!wanted(true, false, false, false));
        assert!(pill_w(true) > pill_w(false));
    }
}
