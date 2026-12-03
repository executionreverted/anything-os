//! Windows and frame pacing: the layer-shell surfaces (os-desktop, os-dock) or the single dev window,
//! the root element of each surface, the 20 Hz shared ticker, and when each surface asks for frames
//! (the OR of its parts' `animating`).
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
            self.text = format!("{fps:.0} FPS · AVG {avg:.1} MS · MAX {max:.1} MS").into();
            log::info!("fps: {fps:.1} avg_ms: {avg:.2} max_ms: {max:.2}");
            self.window_start = now;
            self.frames = 0;
            self.sum = Duration::ZERO;
            self.max = Duration::ZERO;
        }
        dt.as_secs_f32().min(0.1)
    }
}

/// Frames per second for the dock while nothing moves except the idle orb (OS_IDLE_FPS).
/// Default 30; 12 when there is no GPU render node (e.g. a Hyper-V VM), where the shell and the
/// compositor both draw on the CPU and every dock frame also costs a compositor redraw.
fn idle_fps() -> u64 {
    static FPS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *FPS.get_or_init(|| {
        if let Some(v) = std::env::var("OS_IDLE_FPS").ok().and_then(|s| s.parse::<u64>().ok()) {
            return v.clamp(1, 120);
        }
        let has_gpu = std::fs::read_dir("/dev/dri")
            .map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("renderD")))
            .unwrap_or(true);
        if has_gpu { 30 } else { 12 }
    })
}

/// 20 Hz ticker for shared state. The full-screen desktop is redrawn only when something changed
/// (agent events, scans, data), once a second (clock, stats), and at 8 fps while the build scanner runs.
/// Captions live on the dock, which has its own frames.
pub(crate) fn start_ticker(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let mut last_sec = 0i64;
        let mut last_scan_step = u64::MAX;
        loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let alive = this.update(cx, |shell, cx| {
                let changed = shell.tick_state();
                shell.sync_input_lock(cx);
                let sec = chrono::Utc::now().timestamp();
                let scan_step = shell.desk.scanner_step().unwrap_or(u64::MAX);
                if changed || sec != last_sec || scan_step != last_scan_step {
                    last_sec = sec;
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
}

/// The dock surface has its own view, so its animation frames redraw only the dock
/// and never the full-screen desktop (which matters a lot when rendering on the CPU).
pub struct DockView {
    shell: Entity<Shell>,
    tick_pending: bool,
    last_frame: Instant,
}

impl Render for DockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        let (root, busy) = self.shell.update(cx, |shell, cx| {
            let root = shell.render_root(Part::Dock, window, cx);
            (root, shell.dock_animating(dt))
        });
        if busy {
            window.request_animation_frame();
        } else if !self.tick_pending {
            // Idle: a steady, lower frame rate is enough for the slowly turning orb (faster while a caption types out).
            self.tick_pending = true;
            let ms = self.shell.read(cx).dock_tick_ms();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(ms)).await;
                let _ = this.update(cx, |view, cx| {
                    view.tick_pending = false;
                    cx.notify();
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

    /// Dock timer interval when it is not animating: the idle orb rate, 50 ms while a caption types out.
    fn dock_tick_ms(&self) -> u64 {
        let idle = 1000 / idle_fps();
        let typing_out = self.caption.as_ref().map_or(false, |c| c.visible() && c.revealed(self.desk.caption_window) < c.text.chars().count());
        if typing_out { idle.min(50) } else { idle }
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
            // Only the visible dock parts take pointer input; the rest clicks through.
            let region: Vec<Bounds<gpui::Pixels>> =
                self.desk.hit.iter().map(|(x, y, w, h)| Bounds::new(point(px(*x), px(*y)), size(px(*w), px(*h)))).collect();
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
            root = root
                .bg(style::bg())
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| this.on_scroll(ev, cx)))
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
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
                    .child(format!("{} · AGENT {}", self.stats.text, self.agent_cmd.to_uppercase())),
            );
        }
        root.into_any_element()
    }
}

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
        shell.update(cx, |shell, _| shell.input_window = Some(handle));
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

    let desktop = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), screen))),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "os-desktop".into(),
            layer: Layer::Background,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(px(-1.0)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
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
            exclusive_zone: Some(px(112.0)),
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
        cx.new(|_| DockView { shell: s, tick_pending: false, last_frame: Instant::now() })
    });
    true
}

#[cfg(not(target_os = "linux"))]
fn open_layer_windows(_cx: &mut App, _shell: Entity<Shell>) -> bool {
    false
}
