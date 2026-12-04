//! Windows and frame pacing: the layer-shell surfaces (os-desktop, os-dock, os-bar) or the single dev window,
//! the root element of each surface, the 20 Hz shared ticker (and the workspace switch, taken as soon as
//! Hyprland reports it), and when each surface asks for frames
//! (the OR of its parts' `animating`).
//!
//! Stacking. Surfaces, bottom to top: os-backdrop (Background layer), os-desktop (Bottom), os-dock
//! (Top), os-bar (Top, opened after the dock, so a bar dropdown lies over a tall dock panel). Desktop
//! menus stay between the bar's strip and the dock's reserved band (menu.rs), so nothing on the
//! desktop is ever drawn under the Top-layer surfaces. Inside a surface, children paint in order
//! (no z-index): desktop: tiles, lifted tiles, detail view, input catcher, menu catcher, context
//! menu; dock: input scrim and light, the Island's silhouette, its segments bottom to top, window
//! shelf, voice panel, workspace layer; bar: catcher, dropdown, strip (topbar.rs). The only deferred
//! element is a text field's edit menu (os_ui::textmenu, priority 1), drawn over its whole surface;
//! tooltips paint after it. The single dev window stacks the same: desktop, dock layer, bar, menus.
use crate::desktop::{pixels, Part};
use crate::keys::InputKey;
use crate::{style, Shell};
use gpui::{
    div, point, prelude::*, px, size, App, Bounds, Context, Entity, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ScrollEvent, SharedString, Window, WindowBounds, WindowOptions,
};
use os_ui::input;
use std::time::{Duration, Instant};

/// Frame statistics for the debug overlay (Ctrl+Shift+D).
pub(crate) struct FrameStats {
    last: Instant,
    window_start: Instant,
    frames: u32,
    sum: Duration,
    max: Duration,
    text: SharedString,
}

impl FrameStats {
    pub(crate) fn new() -> Self {
        let now = Instant::now();
        Self { last: now, window_start: now, frames: 0, sum: Duration::ZERO, max: Duration::ZERO, text: "".into() }
    }

    /// Counts a frame; returns the time since the previous one in seconds (clamped to 0.1).
    fn tick(&mut self) -> f32 {
        let now = Instant::now();
        let dt = now - self.last;
        self.last = now;
        self.frames += 1;
        self.sum += dt;
        self.max = self.max.max(dt);
        let elapsed = now - self.window_start;
        if elapsed >= Duration::from_secs(1) {
            let fps = self.frames as f64 / elapsed.as_secs_f64();
            let avg = self.sum.as_secs_f64() * 1000.0 / self.frames as f64;
            let max = self.max.as_secs_f64() * 1000.0;
            self.text = format!("{fps:.0} FPS, AVG {avg:.1} MS, MAX {max:.1} MS").into();
            log::info!("fps: {fps:.1} avg_ms: {avg:.2} max_ms: {max:.2}");
            self.window_start = now;
            self.frames = 0;
            self.sum = Duration::ZERO;
            self.max = Duration::ZERO;
        }
        dt.as_secs_f32().min(0.1)
    }
}

/// 20 Hz ticker for shared state. The full-screen desktop is redrawn only when something changed
/// (agent events, scans, data), when the minute turns (`{{clock|...}}` bindings, "5 MIN AGO") and at
/// 8 fps while the build scanner or the edge light runs (desktop.rs `agent_step`). Captions live on
/// the dock and the clock on the top bar, which have their own frames.
pub(crate) fn start_ticker(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let mut last_sec = 0i64;
        let mut last_scan_step = u64::MAX;
        loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let alive = this.update(cx, |shell, cx| {
                let changed = shell.tick_state();
                // Composes wait while the dock input is open or holds a draft.
                let input_busy = shell.desk.typing || !shell.input.read(cx).text().is_empty();
                let changed = shell.tick_workspaces(input_busy) || changed;
                let changed = shell.sync_overview(cx) || changed;
                shell.sync_ambient(cx);
                shell.sync_input_lock(cx);
                let sec = chrono::Utc::now().timestamp();
                let scan_step = shell.desk.agent_step().unwrap_or(u64::MAX);
                // The minute turned, or a second did under a running Timer.
                let tick = sec / 60 != last_sec / 60 || (sec != last_sec && shell.desk.ticking.replace(false));
                last_sec = sec;
                if changed || tick || scan_step != last_scan_step {
                    last_scan_step = scan_step;
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
    // A workspace switch is taken the moment Hyprland's event arrives (the event thread wakes the view's
    // watchers), not on the next tick: the tiles slide in step with the windows.
    cx.spawn(async move |this, cx| {
        let Ok(rx) = this.update(cx, |shell, _| shell.ws.active.watch()) else { return };
        while rx.recv().await.is_ok() {
            let alive = this.update(cx, |shell, cx| {
                if shell.poll_switch() {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
}

/// The dock surface has its own view, so its animation frames redraw only the dock
/// and never the full-screen desktop (which matters a lot when rendering on the CPU).
/// At rest it draws nothing: shared state changes notify it, and a timer wakes it only for the next
/// thing that changes by itself (`Shell::dock_wake`).
pub struct DockView {
    shell: Entity<Shell>,
    /// The wake-up already scheduled.
    wake: Option<Instant>,
    last_frame: Instant,
}

impl Render for DockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        let (root, busy, wake) = self.shell.update(cx, |shell, cx| {
            let root = shell.render_root(Part::Dock, window, cx);
            (root, shell.dock_animating(dt), shell.dock_wake())
        });
        if busy {
            window.request_animation_frame();
        } else if let Some(at) = wake.filter(|at| Some(*at) != self.wake) {
            self.wake = Some(at);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(at.saturating_duration_since(Instant::now()) + Duration::from_millis(5)).await;
                let _ = this.update(cx, |view, cx| {
                    if view.wake == Some(at) {
                        view.wake = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        root
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // With layer-shell the dock is a DockView; this view only draws the desktop (or everything in one window).
        let part = if self.dock_window.is_some() { Part::Desktop } else { Part::All };
        let dt = self.stats.tick();
        self.sync_tile_inputs(window, cx);
        let root = self.render_root(part, window, cx);
        // Redraw every frame only while something moves; otherwise the 20 Hz ticker refreshes it a few times a second.
        if part == Part::All || self.desktop_animating(dt) {
            window.request_animation_frame();
        }
        root
    }
}

impl Shell {
    fn input_action(&mut self, key: InputKey, cx: &mut Context<Self>) {
        if self.on_input_action(key, cx) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// The desktop surface needs another frame: OR of its parts (non-short-circuit, every part steps).
    fn desktop_animating(&mut self, dt: f32) -> bool {
        self.desk.animating(dt) | self.present.animating(dt)
    }

    /// The dock surface needs another frame: OR of its parts (non-short-circuit, every part steps).
    fn dock_animating(&mut self, dt: f32) -> bool {
        let menu = self.desk.menu.as_mut().map_or(false, |m| m.animating(dt));
        self.dock_busy() | menu | self.desk.orb.animating(dt) | self.island.animating(dt)
    }

    fn render_root(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let focus = if part == Part::Dock { self.dock_focus.clone() } else { self.focus.clone() };
        // The surface that draws the input moves the keyboard to it once it is drawn (keys sent to an
        // element that isn't drawn are lost), and back to the surface when it closes.
        if part != Part::Desktop {
            match self.desk.focus_input {
                Some(true) if self.desk.input_shown => window.focus(&self.input.focus_handle(cx), cx),
                Some(false) => window.focus(&focus, cx),
                _ => {}
            }
            if self.desk.focus_input != Some(true) || self.desk.input_shown {
                self.desk.focus_input = None;
            }
        }
        let layers = self.render_part(part, window, cx);
        if part == Part::Dock {
            // Only the visible dock parts (and the composer's text menu) take pointer input; the rest clicks through.
            let mut region: Vec<Bounds<gpui::Pixels>> =
                self.desk.hit.iter().map(|(x, y, w, h)| Bounds::new(point(px(*x), px(*y)), size(px(*w), px(*h)))).collect();
            region.extend(self.input.read(cx).menu_bounds());
            window.set_input_region(Some(&region));
        }

        let mut root = div()
            .id("os-shell")
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)))
            // The input's own actions pass here first (picker, permission ask, chip removal).
            .capture_action(cx.listener(|this, _: &input::Submit, _w, cx| this.input_action(InputKey::Enter, cx)))
            .capture_action(cx.listener(|this, _: &input::Cancel, _w, cx| this.input_action(InputKey::Escape, cx)))
            .capture_action(cx.listener(|this, _: &input::Up, _w, cx| this.input_action(InputKey::Up, cx)))
            .capture_action(cx.listener(|this, _: &input::Down, _w, cx| this.input_action(InputKey::Down, cx)))
            .capture_action(cx.listener(|this, _: &input::Backspace, _w, cx| this.input_action(InputKey::Backspace, cx)))
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(style::sans())
            .text_color(style::text())
            .children(layers);
        // Any press on the desktop or dock surface closes the top bar's dropdown (in the single window
        // the bar is part of this view and closes itself).
        if part != Part::All {
            root = root.capture_any_mouse_down(cx.listener(|this, _e: &MouseDownEvent, _w, cx| this.close_bar_panel(cx)));
        }
        // A press on the desktop sends the conversation panel away (until the next message). In the
        // single window the dock layer's areas (`desk.hit`) are not the desktop.
        if part != Part::Dock {
            root = root.capture_any_mouse_down(cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                let (x, y) = (pixels(e.position.x), pixels(e.position.y));
                let on_dock = part == Part::All && this.desk.hit.iter().any(|(hx, hy, hw, hh)| x >= *hx && x < hx + hw && y >= *hy && y < hy + hh);
                if !on_dock && (this.dismiss_voice() | this.dismiss_away()) {
                    cx.notify();
                }
            }));
        }
        // A left click that nothing else took closes an open context menu.
        root = root.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _e: &MouseDownEvent, _w, cx| {
                if this.desk.menu.take().is_some() {
                    cx.notify();
                }
            }),
        );
        if part != Part::Dock {
            // Over os-backdrop's light field the desktop is see-through; without it (not running yet, or
            // the single window) it is opaque.
            let see_through = part == Part::Desktop && self.backdrop.connected();
            root = root
                .when(!see_through, |r| r.bg(style::bg()))
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| this.on_scroll(ev, cx)))
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                    let size = w.viewport_size();
                    this.backdrop.pointer(pixels(e.position.x), pixels(e.position.y), (pixels(size.width), pixels(size.height)));
                    let changed = if e.pressed_button == Some(MouseButton::Left) {
                        this.drag_move(pixels(e.position.x), pixels(e.position.y))
                    } else {
                        // Released outside the window.
                        this.drag_end()
                    };
                    if changed {
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _e: &MouseUpEvent, _w, cx| {
                        if this.drag_end() {
                            cx.notify();
                        }
                    }),
                )
                // Right click on empty desktop (tiles stop the event themselves).
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                        this.desktop_menu(pixels(e.position.x), pixels(e.position.y));
                        cx.notify();
                    }),
                );
        }
        if self.show_stats && part != Part::Dock {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(12.0))
                    .left(px(20.0))
                    .font_family(style::mono())
                    .text_size(px(10.0))
                    .text_color(style::faint())
                    .flex()
                    .gap(px(16.0))
                    .child(self.stats.text.clone())
                    .child(format!("AGENT {}", self.agent_cmd.to_uppercase())),
            );
        }
        root.into_any_element()
    }
}

/// The band the dock reserves at the bottom of the screen.
pub(crate) const DOCK_ZONE: f32 = 112.0;

/// Opens the shell's windows: layer-shell surfaces when available, otherwise one normal window.
pub(crate) fn open_windows(cx: &mut App, shell: Entity<Shell>) {
    input::bind_keys(cx);
    if open_layer_windows(cx, shell.clone()) {
        return;
    }
    let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
    let window_bounds = if std::env::var("OS_FULLSCREEN").is_ok() { WindowBounds::Fullscreen(bounds) } else { WindowBounds::Windowed(bounds) };
    cx.open_window(WindowOptions { window_bounds: Some(window_bounds), ..Default::default() }, move |window, cx| {
        window.focus(&shell.read(cx).focus.clone(), cx);
        let handle = window.window_handle();
        let bar = cx.new(|cx| crate::topbar::Bar::new(shell.clone(), false, window, cx));
        shell.update(cx, |shell, _| {
            shell.input_window = Some(handle);
            shell.bar = Some(bar);
        });
        shell
    })
    .unwrap();
}

/// Opens the desktop and the dock as layer-shell surfaces (Hyprland / wlroots compositors).
#[cfg(target_os = "linux")]
fn open_layer_windows(cx: &mut App, shell: Entity<Shell>) -> bool {
    use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
    use gpui::{WindowBackgroundAppearance, WindowKind};

    if std::env::var("WAYLAND_DISPLAY").is_err() || std::env::var("OS_SINGLE_WINDOW").is_ok() {
        return false;
    }
    let screen = cx.primary_display().map(|d| d.bounds().size).unwrap_or(size(px(1920.0), px(1080.0)));
    const DOCK_H: f32 = 760.0;

    // The desktop sits on the Bottom layer over os-backdrop (Background): different layers keep that
    // order when either process restarts (inside one layer the newest surface would be on top).
    let desktop = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), screen))),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "os-desktop".into(),
            layer: Layer::Bottom,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(px(-1.0)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let s = shell.clone();
    if cx
        .open_window(desktop, move |window, cx| {
            window.focus(&s.read(cx).focus.clone(), cx);
            s
        })
        .is_err()
    {
        log::warn!("layer-shell is not available; falling back to a single window");
        return false;
    }

    let dock = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), size(screen.width, px(DOCK_H))))),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "os-dock".into(),
            layer: Layer::Top,
            anchor: Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(px(DOCK_ZONE)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let s = shell.clone();
    let _ = cx.open_window(dock, move |window, cx| {
        let handle = window.window_handle();
        s.update(cx, |shell, _| {
            shell.dock_window = Some(handle);
            shell.input_window = Some(handle);
        });
        cx.new(|_| DockView { shell: s, wake: None, last_frame: Instant::now() })
    });

    // The top bar: its own surface, so its clock and status redraws never repaint the desktop. It reserves
    // the strip's height (the desktop ignores reserved space and already lays its grid out below it).
    // The surface is as tall as the tallest dropdown and never resizes; its input region is the strip
    // unless a dropdown is open (topbar.rs).
    let bar = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), size(screen.width, px(crate::topbar::SURFACE_H))))),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "os-bar".into(),
            layer: Layer::Top,
            anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(px(crate::topbar::BAR_H)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let s = shell.clone();
    let _ = cx.open_window(bar, move |window, cx| {
        let bar = cx.new(|cx| crate::topbar::Bar::new(s.clone(), true, window, cx));
        s.update(cx, |shell, _| shell.bar = Some(bar.clone()));
        bar
    });
    true
}

#[cfg(not(target_os = "linux"))]
fn open_layer_windows(_cx: &mut App, _shell: Entity<Shell>) -> bool {
    false
}
