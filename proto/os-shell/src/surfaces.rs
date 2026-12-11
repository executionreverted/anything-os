//! Windows and frame pacing: the layer-shell surfaces (os-desktop, os-dock, os-bar) or the single dev window,
//! the root element of each surface, the shared state loop (woken as wake.rs says; the workspace switch is
//! taken as soon as Hyprland reports it), and when each surface asks for frames (the OR of its parts'
//! `animating`; at rest none, only a timer for the next thing that changes by itself).
//!
//! Stacking. Surfaces, bottom to top: os-backdrop (Background layer), os-desktop (Bottom), os-dock
//! (Top), os-bar (Top, opened after the dock, so a bar dropdown lies over a tall dock panel). Desktop
//! menus stay between the bar's strip and the dock's reserved band (menu.rs), so nothing on the
//! desktop is ever drawn under the Top-layer surfaces. Inside a surface, children paint in order
//! (no z-index): desktop: tiles, lifted tiles, detail view, input catcher, menu catcher, context
//! menu; dock: input scrim and light, the Island's silhouette, its segments bottom to top, window
//! shelf, voice panel, workspace layer; bar: catcher, workspace pill, dropdown, strip (topbar.rs). The only deferred
//! element is a text field's edit menu (os_ui::textmenu, priority 1), drawn over its whole surface;
//! tooltips paint after it. The single dev window stacks the same: desktop, dock layer, bar, menus.
use crate::desktop::{pixels, Part};
use crate::keys::InputKey;
use crate::wake::{self, Pace};
use crate::{style, AgentState, Shell};
use gpui::{
    div, point, prelude::*, px, size, App, Bounds, Context, Entity, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ScrollEvent, SharedString, Size, Window, WindowBounds, WindowOptions,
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
            self.text = format!("{fps:.0} fps, avg {avg:.1} ms, max {max:.1} ms").into();
            log::debug!("fps: {fps:.1} avg_ms: {avg:.2} max_ms: {max:.2}");
            self.window_start = now;
            self.frames = 0;
            self.sum = Duration::ZERO;
            self.max = Duration::ZERO;
        }
        dt.as_secs_f32().min(0.1)
    }
}

/// When the state loop and the single window wake next.
#[derive(Default)]
pub(crate) struct Pacing {
    /// The state loop's timer.
    tick_at: Option<Instant>,
    /// The single window's timer for the next thing that changes by itself.
    frame_at: Option<Instant>,
    /// The inbox could not be watched: it is looked at a few times a second.
    inbox_polled: bool,
    /// What the single window's inline layers (overview, ambient face) asked for in this frame: another
    /// frame, or one at a time.
    pub inline_frame: bool,
    pub inline_at: Option<Instant>,
}

/// The shared state loop. It sleeps until something wakes it (wake.rs): a worker thread's result, an
/// inotify watch, a Hyprland event, or the timer `arm_tick` sets for the earliest deadline (at rest the
/// next turn of the minute). The full-screen desktop is redrawn only when something changed (agent
/// events, scans, data), when the minute turns (`{{clock|...}}` bindings, "5 MIN AGO"), every second
/// while a clock element is on screen, and at 8 fps while the build scanner or the edge light runs
/// (desktop.rs `agent_step`). Captions live on the dock and the clock on the top bar, which have their
/// own frames.
pub(crate) fn start_ticker(cx: &mut Context<Shell>) {
    // A break the last session never finished puts its brightness back; a panic does too.
    crate::eyerest::recover_in_background();
    crate::eyerest::install_panic_guard();
    let inbox_polled = !crate::inbox::watch();
    if inbox_polled {
        log::warn!("[wake] no inotify watch on the inbox: it is polled");
    }
    cx.spawn(async move |this, cx| {
        let wake = wake::receiver();
        let mut last_sec = 0i64;
        let mut last_scan_step = u64::MAX;
        let _ = this.update(cx, |shell, _| shell.pacing.inbox_polled = inbox_polled);
        loop {
            let alive = this.update(cx, |shell, cx| {
                let mut changed = shell.tick_state();
                if std::mem::take(&mut shell.escape_pending) {
                    shell.escape_command(cx);
                    changed = true;
                }
                // Composes wait while the dock input is open or holds a draft.
                let input_busy = shell.desk.typing || !shell.input.read(cx).text().is_empty();
                let changed = shell.tick_workspaces(input_busy) || changed;
                let changed = shell.sync_overview(cx) || changed;
                let changed = shell.sync_grab(cx) || changed;
                shell.sync_ambient(cx);
                shell.sync_cue_layer(cx);
                let changed = shell.sync_eyerest(cx) || changed;
                shell.sync_gravity(cx);
                shell.sync_input_lock(cx);
                shell.sync_escape(cx);
                let sec = chrono::Utc::now().timestamp();
                let scan_step = shell.desk.agent_step().unwrap_or(u64::MAX);
                // The minute turned, or a second did under a running Timer.
                let second = sec != last_sec && shell.desk.ticking.replace(false);
                let tick = sec / 60 != last_sec / 60 || second;
                last_sec = sec;
                if changed || tick || scan_step != last_scan_step {
                    last_scan_step = scan_step;
                    cx.notify();
                }
                // A Timer redrawn now sets `ticking` again when it is drawn: it is looked at next second.
                shell.arm_tick(second, cx);
            });
            if alive.is_err() || wake.recv().await.is_err() {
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
                // Windows, focus or monitors changed: the window read (dock lights, shelf, whether the
                // desktop is covered) runs on the state loop now.
                shell.running.refresh_soon();
                wake::poke();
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
        match wake::pace(busy, wake, self.wake) {
            Pace::Frame => window.request_animation_frame(),
            Pace::At(at) => {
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
            Pace::Rest => {}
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
        self.pacing.inline_frame = false;
        self.pacing.inline_at = None;
        let root = self.render_root(part, window, cx);
        // Redraw every frame only while something moves; otherwise the state loop notifies when shared
        // state changed. The single window also draws the dock and its inline layers: their motion counts,
        // and the next thing that changes by itself there gets a timer, as on the dock's own surface.
        let mut animating = self.desktop_animating(dt);
        let mut wake = None;
        if part == Part::All {
            animating |= self.dock_animating(dt) | self.pacing.inline_frame;
            wake = [self.dock_wake(), self.pacing.inline_at].into_iter().flatten().min();
        }
        match wake::pace(animating, wake, self.pacing.frame_at) {
            Pace::Frame => window.request_animation_frame(),
            Pace::At(at) => {
                self.pacing.frame_at = Some(at);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(at.saturating_duration_since(Instant::now()) + Duration::from_millis(5)).await;
                    let _ = this.update(cx, |shell, cx| {
                        if shell.pacing.frame_at == Some(at) {
                            shell.pacing.frame_at = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            Pace::Rest => {}
        }
        // A data source waits for its tile to come near, and the tiles near the viewport changed: it looks now.
        if self.sources.waiting_on.as_ref().is_some_and(|shown| *shown != self.near_tiles()) {
            wake::poke();
        }
        // Input may have queued work (a message, a countdown on screen): the state loop looks in time.
        self.arm_tick(false, cx);
        root
    }
}

impl Shell {
    /// Sets the state loop's timer for the next thing that is due (wake.rs `next_tick`), unless one that
    /// fires sooner is set. `second`: a clock element was redrawn this tick (it is looked at next second).
    pub(crate) fn arm_tick(&mut self, second: bool, cx: &mut Context<Self>) {
        let now = Instant::now();
        let per_second = second || self.desk.ticking.get() || self.tileapps.counting;
        let at = wake::next_tick(now, wake::unix_ms(), self.tick_busy(), per_second, self.tick_deadlines(now));
        if self.pacing.tick_at.is_some_and(|t| t > now && t <= at) {
            return;
        }
        self.pacing.tick_at = Some(at);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(at.saturating_duration_since(Instant::now())).await;
            if this.update(cx, |shell, _| shell.pacing.tick_at == Some(at)).unwrap_or(false) {
                wake::poke();
            }
        })
        .detach();
    }

    /// Work in progress the state loop follows at 20 Hz: the agent's turn (its timeouts, the refusal
    /// check), the build scanner and edge light, a composer turn, a message ready to go out.
    fn tick_busy(&self) -> bool {
        // A cancelled turn still ending is followed too: the queue goes out when it ended.
        self.state == AgentState::Thinking || self.desk.agent_step().is_some() || self.composer_busy() || (self.agent_ready() && !self.queue.is_empty()) || self.draining()
    }

    /// What changes with time alone, each subsystem's next moment (the state loop's deadlines).
    fn tick_deadlines(&self, now: Instant) -> Vec<Instant> {
        let mut at = vec![self.last_purge + Duration::from_secs(3600)];
        at.extend(self.heartbeat_now().map(|every| self.last_heartbeat + every));
        at.extend(self.desk.born.values().map(|t| *t + Duration::from_secs(1)));
        at.extend(self.pacing.inbox_polled.then(|| now + Duration::from_millis(200)));
        at.extend(
            [
                self.canvas.wake_at(),
                self.ws.wake_at(),
                self.notices.wake_at(),
                self.composer_wake(),
                self.live_wake(),
                self.cleanup_wake(),
                self.onboard_wake(),
                self.overview_wake(),
                self.actions.wake_at(),
                self.sources.wake_at(),
                self.island.scrub.wake_at(),
                self.gravity.wake_at(),
                self.play_wake(),
                self.focus_wake(),
                self.away.saver_wake(),
                self.eyerest_wake(),
            ]
            .into_iter()
            .flatten(),
        );
        at
    }

    fn input_action(&mut self, key: InputKey, cx: &mut Context<Self>) {
        // An edit sheet's field edits itself: the composer's picker and chips are not involved.
        if self.tile_edit.as_ref().is_some_and(|s| s.form.as_ref().is_some_and(|f| f.current().is_text())) {
            return;
        }
        if self.on_input_action(key, cx) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// The desktop surface needs another frame: OR of its parts (non-short-circuit, every part steps).
    fn desktop_animating(&mut self, dt: f32) -> bool {
        // The single window draws every cue layer (cue.rs).
        let cues = self.cues_animating(if self.dock_window.is_some() { Part::Desktop } else { Part::All });
        self.desk.animating(dt) | self.present.animating(dt) | self.views.animating() | self.desk.blooms.animating(std::time::Instant::now()) | cues
    }

    /// The dock surface needs another frame: OR of its parts (non-short-circuit, every part steps).
    fn dock_animating(&mut self, dt: f32) -> bool {
        let menu = self.desk.menu.as_mut().map_or(false, |m| m.animating(dt));
        self.dock_busy() | menu | self.desk.orb.animating(dt) | self.island.animating(dt) | self.cues_animating(Part::Dock)
    }

    /// The dock surface takes the dock's size once it settles (not during a handle drag, which grows the
    /// dock inside the surface it has): the exclusive zone windows tile above, and the surface's height,
    /// held under the top bar on a short screen (room.rs `surface_fit`; it follows a resolution change).
    fn apply_dock_scale(&mut self, window: &mut Window) {
        // The screen's height comes from the desktop surface's first frame.
        if self.dock_window.is_none() || self.desk.dock_resize.drag.is_some() || self.desk.view_h <= 0.0 {
            return;
        }
        let scale = crate::dockscale::shown();
        let h = crate::room::surface_fit(scale, self.screen_h());
        if self.desk.dock_applied == Some((scale, h)) {
            return;
        }
        self.desk.dock_applied = Some((scale, h));
        log::info!("[dock] scale {scale}%: band {} px, surface {h} px", crate::dockscale::zone(scale));
        window.set_exclusive_zone(px(crate::dockscale::zone(scale)));
        let width = window.viewport_size().width;
        window.resize(size(width, px(h)));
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
        // The edit sheet's walk is on a key: the surface it is drawn on takes the keyboard.
        if part != Part::Dock && self.tile_edit.as_mut().is_some_and(|s| s.take_root_focus()) {
            window.focus(&focus, cx);
        }
        let mut layers = self.render_part(part, window, cx);
        // The attention cues go over everything else on the surface (cue.rs).
        let vp = window.viewport_size();
        layers.extend(self.render_cues(part, pixels(vp.width), pixels(vp.height)));
        // What opened or closed on the dock this frame moves Esc to or from the shell (escape.rs).
        if part != Part::Desktop {
            self.sync_escape(cx);
        }
        if part == Part::Dock {
            self.apply_dock_scale(window);
            // Only the visible dock parts (and the composer's text menu) take pointer input; the rest clicks
            // through. Sent only when it changed: each send commits the surface (dock.rs `region_changed`).
            let mut rects = self.desk.hit.clone();
            rects.extend(self.input.read(cx).menu_bounds().into_iter().map(|b| (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height))));
            if let Some(now) = crate::dock::region_changed(&self.desk.dock_region, &rects) {
                let region: Vec<Bounds<gpui::Pixels>> = rects.iter().map(|(x, y, w, h)| Bounds::new(point(px(*x), px(*y)), size(px(*w), px(*h)))).collect();
                window.set_input_region(Some(&region));
                self.desk.dock_region = Some(now);
            }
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
        // Alt on the surface that draws the dock while it has the keyboard (the single dev window's only
        // source; under Hyprland binds.lua reports it from anywhere): the dock's resize handles.
        if part != Part::Desktop {
            root = root.on_modifiers_changed(cx.listener(|this, e: &gpui::ModifiersChangedEvent, _w, cx| {
                let held = this.desk.dock_resize.held(Instant::now());
                if held != e.modifiers.alt {
                    this.dock_alt(e.modifiers.alt);
                    cx.notify();
                }
            }));
        }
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
                if !on_dock {
                    this.play_press(x, y);
                }
                if !on_dock && (this.dismiss_voice() | this.dismiss_away()) {
                    cx.notify();
                }
            }));
        }
        // A widget pressed in the catalog (catalog.rs): the surface that drew the press has the pointer
        // until the button is let go, above its own edge too, which only window-level listeners see.
        if part != Part::Desktop {
            let shell = cx.entity().downgrade();
            // The dock surface is anchored to the screen's bottom edge: its y plus this is the desktop's.
            let dy = if part == Part::Dock { self.desk.view_h - pixels(window.viewport_size().height) } else { 0.0 };
            root = root.child(
                gpui::canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let s = shell.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _w, cx| {
                            if phase != gpui::DispatchPhase::Bubble {
                                return;
                            }
                            let (x, y, held) = (pixels(e.position.x), pixels(e.position.y), e.pressed_button == Some(MouseButton::Left));
                            let _ = s.update(cx, |this, cx| {
                                if this.catalog_pointer_move(x, y, dy, held) {
                                    cx.notify();
                                }
                            });
                        });
                        let s = shell.clone();
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _w, cx| {
                            if phase != gpui::DispatchPhase::Bubble || e.button != MouseButton::Left {
                                return;
                            }
                            let (x, y) = (pixels(e.position.x), pixels(e.position.y));
                            let _ = s.update(cx, |this, cx| {
                                if this.catalog_pointer_up(x, y, dy) {
                                    cx.notify();
                                }
                            });
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }
        // The desktop's own surface got the pointer while a catalog widget is held (the compositor moved it
        // there): the preview follows, and letting go or a click places it.
        if part == Part::Desktop {
            root = root.capture_any_mouse_down(cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                if e.button == MouseButton::Left && this.desk.placing.is_some() {
                    this.place_move(pixels(e.position.x), pixels(e.position.y));
                    this.place_drop();
                    cx.stop_propagation();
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
                .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, w, cx| {
                    let size = w.viewport_size();
                    this.backdrop.pointer(pixels(e.position.x), pixels(e.position.y), (pixels(size.width), pixels(size.height)));
                    let changed = if part == Part::Desktop && this.desk.placing.is_some() {
                        this.place_move(pixels(e.position.x), pixels(e.position.y))
                    } else if e.pressed_button == Some(MouseButton::Left) {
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
                    cx.listener(move |this, _e: &MouseUpEvent, _w, cx| {
                        if part == Part::Desktop && this.place_drop() {
                            cx.notify();
                        }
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
                    .child(format!("{} {}", crate::i18n::t("agent"), self.agent_cmd)),
            );
        }
        root.into_any_element()
    }
}

/// The dock layer surface's height at the dock's default size: everything the Island grows into above
/// the dock must fit in it. It grows and shrinks with the dock's band (dockscale.rs `surface_h`), so the
/// room above the dock is this less the band (112 px at the default size) at every dock scale. A short
/// screen holds it under the top bar (room.rs `surface_fit`).
pub(crate) const DOCK_H: f32 = crate::dockscale::SURFACE_DEFAULT;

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

/// The screen's size for the shell's surfaces: Hyprland's focused monitor (Wayland gives GPUI no
/// primary display), else GPUI's first display, else 1920x1080.
pub(crate) fn screen_size(cx: &App) -> Size<Pixels> {
    if let Some((w, h)) = crate::hyprws::screen_now() {
        return size(px(w), px(h));
    }
    cx.primary_display()
        .or_else(|| cx.displays().into_iter().next())
        .map(|d| d.bounds().size)
        .filter(|s| s.width > px(0.0) && s.height > px(0.0))
        .unwrap_or(size(px(1920.0), px(1080.0)))
}

/// Opens the desktop and the dock as layer-shell surfaces (Hyprland / wlroots compositors).
#[cfg(target_os = "linux")]
fn open_layer_windows(cx: &mut App, shell: Entity<Shell>) -> bool {
    use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
    use gpui::{WindowBackgroundAppearance, WindowKind};

    if std::env::var("WAYLAND_DISPLAY").is_err() || std::env::var("OS_SINGLE_WINDOW").is_ok() {
        return false;
    }
    let screen = crate::surfaces::screen_size(cx);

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
    let Ok(desktop) = cx.open_window(desktop, move |window, cx| {
        window.focus(&s.read(cx).focus.clone(), cx);
        s
    }) else {
        log::warn!("layer-shell is not available; falling back to a single window");
        return false;
    };

    // The dock opens at the size settings.json gives it (dockscale.rs): its band and its height.
    let scale = crate::dockscale::effective(os_ui::look::look().dock_scale, f32::from(screen.height));
    crate::dockscale::set_shown(scale);
    let dock_h = crate::room::surface_fit(scale, f32::from(screen.height));
    let dock = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), size(screen.width, px(dock_h))))),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "os-dock".into(),
            layer: Layer::Top,
            anchor: Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(px(crate::dockscale::zone(scale))),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let s = shell.clone();
    let dock = cx.open_window(dock, move |window, cx| {
        let handle = window.window_handle();
        s.update(cx, |shell, _| {
            shell.dock_window = Some(handle);
            // A new surface has no region yet: the first frame sends it.
            shell.desk.dock_region = None;
            shell.desk.dock_applied = Some((scale, dock_h));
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
    let bar = cx.open_window(bar, move |window, cx| {
        let bar = cx.new(|cx| crate::topbar::Bar::new(s.clone(), true, window, cx));
        s.update(cx, |shell, _| shell.bar = Some(bar.clone()));
        bar
    });

    // The surfaces follow the screen's size by themselves: an axis anchored to both edges is
    // stretched by the compositor (the vendored backend asks for size 0 there), which sends the new
    // size when the resolution changes. If a surface hasn't followed within FOLLOW_WAIT of a change,
    // the shell quits and os-shell-start opens it again at the new size (the agent's session resumes
    // as after an update), so a compositor that doesn't resize never leaves a part-screen shell.
    let mut surfaces: Vec<(gpui::AnyWindowHandle, Stretch)> = vec![(desktop.into(), Stretch { w: true, h: true })];
    if let Ok(d) = dock {
        surfaces.push((d.into(), Stretch { w: true, h: false }));
    }
    if let Ok(b) = bar {
        surfaces.push((b.into(), Stretch { w: true, h: false }));
    }
    let rx = shell.read(cx).ws.active.watch();
    let view = shell.read(cx).ws.active.handle();
    let mut last = monitor_sizes(&view.view().monitors);
    cx.spawn(async move |cx| {
        while rx.recv().await.is_ok() {
            let now = monitor_sizes(&view.view().monitors);
            if now.is_empty() || now == last {
                continue;
            }
            log::info!("[surfaces] the screens are {now:?} now (were {last:?})");
            last = now;
            let started = Instant::now();
            loop {
                cx.background_executor().timer(FOLLOW_POLL).await;
                let monitors = monitor_sizes(&view.view().monitors);
                let sizes: Vec<Option<(f32, f32)>> = surfaces
                    .iter()
                    .map(|(handle, _)| {
                        handle
                            .update(cx, |_, window, _| {
                                let s = window.viewport_size();
                                (f32::from(s.width), f32::from(s.height))
                            })
                            .ok()
                    })
                    .collect();
                // A surface that is gone (its window closed) has nothing to follow.
                let all = surfaces.iter().zip(&sizes).all(|((_, stretch), s)| s.is_none_or(|s| followed(s, *stretch, &monitors)));
                match verdict(started.elapsed(), all) {
                    Verdict::Wait => continue,
                    Verdict::Followed => {
                        log::info!("[surfaces] the surfaces follow the screen: {sizes:?}");
                        break;
                    }
                    Verdict::Restart => {
                        log::warn!("[surfaces] the surfaces did not follow the screen {monitors:?} within {FOLLOW_WAIT:?} ({sizes:?}): reopening the shell");
                        let _ = cx.update(|cx| cx.quit());
                        return;
                    }
                }
            }
        }
    })
    .detach();
    true
}

/// How long the surfaces have to take a new screen size before the shell reopens instead.
const FOLLOW_WAIT: Duration = Duration::from_millis(1000);
/// How often a surface's size is looked at while waiting.
const FOLLOW_POLL: Duration = Duration::from_millis(100);
/// Fractional scales round a stretched surface's logical size; a pixel or so is still a match.
const FOLLOW_SLACK: f32 = 2.0;

/// The axes of a surface the compositor stretches (anchored to both edges).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stretch {
    pub w: bool,
    pub h: bool,
}

/// The monitors' sizes in layout pixels, in Hyprland's order.
fn monitor_sizes(monitors: &[crate::hyprws::Monitor]) -> Vec<(f32, f32)> {
    monitors.iter().map(|m| (m.rect.2, m.rect.3)).filter(|(w, h)| *w >= 1.0 && *h >= 1.0).collect()
}

/// Whether a surface of `size` has followed the screen: each stretched axis matches one monitor's
/// size (the surface sits on one of them, not always the focused one).
pub(crate) fn followed(size: (f32, f32), stretch: Stretch, monitors: &[(f32, f32)]) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() <= FOLLOW_SLACK;
    monitors.iter().any(|m| (!stretch.w || near(size.0, m.0)) && (!stretch.h || near(size.1, m.1)))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Not followed yet; look again.
    Wait,
    Followed,
    /// Not followed within FOLLOW_WAIT: reopen the shell.
    Restart,
}

/// What to do `elapsed` after a screen change, given whether every surface has followed it.
pub(crate) fn verdict(elapsed: Duration, followed: bool) -> Verdict {
    if followed {
        Verdict::Followed
    } else if elapsed < FOLLOW_WAIT {
        Verdict::Wait
    } else {
        Verdict::Restart
    }
}

#[cfg(not(target_os = "linux"))]
fn open_layer_windows(_cx: &mut App, _shell: Entity<Shell>) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Stretch = Stretch { w: true, h: true };
    const WIDE: Stretch = Stretch { w: true, h: false };

    #[test]
    fn a_surface_follows_when_its_stretched_axes_match_a_monitor() {
        let one = [(1920.0, 1080.0)];
        assert!(followed((1920.0, 1080.0), FULL, &one));
        // The dock and the bar keep their own height.
        assert!(followed((1920.0, 760.0), WIDE, &one));
        // Still the old resolution's width.
        assert!(!followed((1024.0, 1080.0), FULL, &one));
        assert!(!followed((1024.0, 760.0), WIDE, &one));
        // A fractional scale rounds the logical size.
        assert!(followed((1536.0, 863.0), FULL, &[(1536.0, 864.0)]));
    }

    #[test]
    fn a_surface_on_another_monitor_has_followed_its_own() {
        let two = [(2560.0, 1440.0), (1920.0, 1080.0)];
        assert!(followed((1920.0, 1080.0), FULL, &two));
        // Both axes must match the same monitor.
        assert!(!followed((2560.0, 1080.0), FULL, &two));
        assert!(!followed((1280.0, 1080.0), WIDE, &two));
        assert!(!followed((1920.0, 1080.0), FULL, &[]));
    }

    #[test]
    fn the_shell_waits_for_the_surfaces_then_reopens() {
        assert_eq!(verdict(Duration::ZERO, true), Verdict::Followed);
        assert_eq!(verdict(Duration::from_millis(300), false), Verdict::Wait);
        assert_eq!(verdict(FOLLOW_WAIT - Duration::from_millis(1), false), Verdict::Wait);
        assert_eq!(verdict(FOLLOW_WAIT, false), Verdict::Restart);
        assert_eq!(verdict(FOLLOW_WAIT * 3, true), Verdict::Followed);
    }
}
