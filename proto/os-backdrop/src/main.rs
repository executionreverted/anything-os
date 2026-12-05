//! os-backdrop: the light field behind the desktop (design §3). A Background layer-shell surface
//! with all four anchors, no input and no keyboard, drawn by wgpu (`gpu`/`cpu` tiers) or once on
//! the CPU (`still`). os-shell steers it over `$XDG_RUNTIME_DIR/os/backdrop.sock`.
//!
//! Usage: `os-backdrop` runs the field; `os-backdrop ctl <json> | <kind> [args]` sends one message;
//! `os-backdrop shot OUT.ppm ...` renders a frame offscreen (shot.rs); `os-backdrop saver` runs the
//! heartbeat screensaver (saver.rs); `os-backdrop heart-png OUT.png ...` prints one heartbeat frame
//! (heartbeat.rs, the lock screen's background).
//!
//! The session's first backdrop opens on the heartbeat (the boot fade, heartbeat.rs `Show::intro`),
//! then hands over to the light field; a restart within the session goes straight to the field.
//! Exit code 3 means the compositor has no layer-shell (the restart loop stops then).

mod edge;
#[path = "../../os-ui/src/fswatch.rs"]
mod fswatch;
mod heartbeat;
mod hypr_events;
mod ipc;
mod pacing;
#[path = "../../os-ui/src/powermode.rs"]
#[allow(dead_code)]
mod powermode;
// The colour theme's files (a theme of the user's own draws as the built-in it extends).
#[path = "../../os-ui/src/theme_file.rs"]
#[allow(dead_code)]
mod theme_file;
mod params;
mod photo;
mod render;
mod saver;
mod scale;
mod scene;
mod audio;
mod shot;
mod still;
mod theme;
mod tier;

use hypr_events::{Cover, OutputName};
use ipc::{ClientMsg, Reply};
use pacing::Pacer;
use params::Field;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle,
    WaylandWindowHandle,
};
use render::Gpu;
use scale::Scaler;
use serde_json::json;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{channel, EventLoop},
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::time::{Duration, Instant};
use tier::Tier;
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_seat, wl_shm, wl_surface},
    Connection, Proxy, QueueHandle,
};

/// Input to the render loop from the IPC and Hyprland threads.
pub enum Event {
    Msg(ClientMsg, Option<Reply>),
    Cover(Cover),
    /// settings.json changed (fswatch.rs): the theme or the photo may have.
    Settings,
    /// The power file changed (os_ui powermode): its mode.
    Power(powermode::Mode),
}

/// Which surface this process is: the light field under the desktop, or the screensaver over it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Backdrop,
    Saver,
}

enum Painter {
    Gpu(Gpu),
    Still { shm: Shm, pool: Option<SlotPool> },
}

struct App {
    registry: RegistryState,
    outputs: OutputState,
    compositor: CompositorState,
    /// Declared before `layer` so the wgpu surface is dropped before the wl_surface.
    painter: Painter,
    layer: LayerSurface,
    tier: Tier,
    field: Field,
    pacer: Pacer,
    start: Instant,
    last_step: Instant,

    /// The colour theme (settings.json), re-read when the file changes.
    theme: theme::Watch,
    /// The backdrop photo printed for the current size (photo.rs); remade when the setting or the
    /// size changes.
    print: Option<photo::Print>,
    /// Logical size from the last configure; 0 until the first one.
    size: (u32, u32),
    /// Physical px per logical px (Full only; Lean renders at logical size).
    scale: f32,
    /// Fractional scale + viewport (Full, when the compositor has both protocols).
    scaler: Option<Scaler>,
    /// A frame callback is outstanding: no drawing until it fires.
    frame_pending: bool,
    output_name: OutputName,
    /// Turbo performance mode (settings.json): frames only for a change, as the still tier.
    turbo: bool,
    exit: bool,
    role: Role,
    /// The heartbeat, drawn in place of the field while it is up (boot fade, saver, `heartbeat` message).
    heart: Option<heartbeat::Show>,
    /// The saver: pointer travel that wakes it, and the seat whose input does.
    travel: saver::Travel,
    _seat: Option<wl_seat::WlSeat>,
    /// The saver has declared its surface opaque (after its fade-in).
    opaque_set: bool,
    /// The saver's last outro frame (the outro keeps its own rate).
    last_outro: Option<Instant>,
    /// The dot modes (scene/mod.rs) beside the light field, and whether its cells must be drawn
    /// again before the next frame although the scene holds still (a resize, a setting, the theme).
    scene: scene::Engine,
    scene_dirty: bool,
}

/// The Wayland display pointer as a `HasDisplayHandle`, which wgpu's GL backend needs up front.
#[derive(Debug)]
struct WaylandDisplay(NonNull<c_void>);

// SAFETY: the pointer is the process-wide wl_display of a `Connection` that outlives every wgpu
// object; libwayland-client display calls are thread-safe.
unsafe impl Send for WaylandDisplay {}
unsafe impl Sync for WaylandDisplay {}

impl HasDisplayHandle for WaylandDisplay {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let raw = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(self.0));
        // SAFETY: see above; the display stays valid for the life of the process.
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}

/// Creates the wgpu surface and picks an adapter; None means the still tier.
fn probe_gpu(conn: &Connection, surface: &wl_surface::WlSurface, translucent: bool) -> Option<(Gpu, Tier)> {
    let display = NonNull::new(conn.backend().display_ptr() as *mut c_void)?;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
        ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(WaylandDisplay(display)))
    });
    let window = NonNull::new(surface.id().as_ptr() as *mut c_void)?;
    // SAFETY: both handles stay valid until the process exits; the layer surface is never dropped
    // before the wgpu surface (App drops `painter` first).
    let wgpu_surface = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display))),
            raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(window)),
        })
    };
    let wgpu_surface = match wgpu_surface {
        Ok(s) => s,
        Err(e) => {
            log::warn!("probe: create_surface: {e}");
            return None;
        }
    };
    let Some((adapter, tier)) = tier::pick_adapter(&instance, &wgpu_surface) else {
        log::warn!("probe: no adapter can present to the surface");
        return None;
    };
    match Gpu::new(wgpu_surface, adapter, translucent) {
        Ok(gpu) => Some((gpu, tier)),
        Err(e) => {
            log::warn!("probe: {e}");
            None
        }
    }
}

impl App {
    fn now_s(&self, now: Instant) -> f32 {
        (now - self.start).as_secs_f32()
    }

    /// The saver woke up (a key, a button, the pointer travelled): it goes.
    /// The saver woke up (a key, a button, the pointer travelled): it lets go of the input and plays
    /// its outro from `at` (surface px; None: the centre). Input after that is the desktop's.
    pub fn wake(&mut self, why: &str, at: Option<(f64, f64)>) {
        if self.role != Role::Saver || self.exit || self.heart.as_ref().is_some_and(|h| h.leaving()) {
            return;
        }
        log::info!("saver: woken by {why}");
        // An opaque wgpu surface cannot show the desktop through it, and before the first configure
        // there is nothing on screen: go at once.
        let reveals = self.size.0 > 0 && !matches!(&self.painter, Painter::Gpu(g) if !g.translucent());
        if !reveals || self.heart.is_none() {
            self.exit = true;
            return;
        }
        self.opaque_set = false;
        self.set_opaque(false);
        self.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        if let Ok(empty) = Region::new(&self.compositor) {
            self.layer.wl_surface().set_input_region(Some(empty.wl_region()));
        }
        self.layer.commit();
        let now = Instant::now();
        let t = self.now_s(now);
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let at = at.map_or([w * 0.5, h * 0.5], |(x, y)| [x as f32, y as f32]);
        let plain = self.heart_frozen();
        if let Some(show) = &mut self.heart {
            show.leave(t, at, plain);
        }
        self.pacer.turbo = false;
        self.pacer.changed(now);
    }

    /// The outro's frame rate: Full, or Lean (a short burst above the saver's 20 fps); the still tier
    /// draws its plain fade at the Lean rate too.
    fn outro_fps(&self) -> f32 {
        if self.tier == Tier::Gpu { heartbeat::OUTRO_FPS_FULL } else { heartbeat::OUTRO_FPS_LEAN }
    }

    /// The heartbeat holds one frame: turbo, reduce motion, or the still tier.
    fn heart_frozen(&self) -> bool {
        self.turbo || self.tier == Tier::Still || theme::reduce_motion()
    }

    /// The frame rate wanted for what moves: the heartbeat while it is up, else the field's (Lean).
    fn anim(&self, t: f32) -> f32 {
        match &self.heart {
            Some(h) if h.animating(t) => if self.tier == Tier::Gpu { heartbeat::FPS_FULL } else { heartbeat::FPS_LEAN },
            Some(_) => 0.0,
            None => self.field.lean_fps(t),
        }
    }

    /// The dot mode moves: on Full, and on Lean as stop-motion; not on the still tier, in turbo or
    /// with reduce motion.
    fn scene_moves(&self) -> bool {
        scene::animates(self.tier != Tier::Still, self.turbo, self.theme.reduce(), self.scene.on(), self.scene.fps())
    }

    /// Tells the pacer what the dot mode wants, and that its cells are owed.
    fn scene_changed(&mut self, now: Instant) {
        self.scene_dirty = true;
        // The agent pulse already shows what the agent does; the edge light would say it twice.
        self.field.quiet_edge = self.scene.on() && self.theme.scene().mode == scene::Mode::Agent;
        self.pacer.scene_fps = (self.tier != Tier::Still && self.scene.on()).then(|| if self.scene_moves() { self.scene.fps() } else { 0.0 });
        // The oscilloscope hears the output only while it moves on screen.
        let listen = self.scene_moves() && self.role == Role::Backdrop;
        self.scene.listen(listen);
        self.pacer.changed(now);
    }

    /// Turbo on or off: the field holds still (no parallax, no breathing edge, no idle frames).
    fn set_turbo(&mut self, on: bool) {
        log::info!("turbo {}", if on { "on" } else { "off" });
        self.turbo = on;
        self.pacer.turbo = on;
        let frozen = self.heart_frozen();
        if let Some(h) = &mut self.heart {
            h.frozen = frozen;
        }
        self.field.set_still(on || self.tier == Tier::Still);
        if on {
            self.field.clear_rings();
        }
        self.scene_changed(Instant::now());
    }

    fn lean(&self) -> bool {
        self.tier != Tier::Gpu
    }

    fn on_event(&mut self, event: Event) {
        let now = Instant::now();
        let t = self.now_s(now);
        // Anything the shell says (the pointer, the agent's state, a ring) wakes a resting field.
        if matches!(event, Event::Msg(..)) {
            self.pacer.input(now);
        }
        match event {
            Event::Power(mode) => {
                if mode != self.pacer.power {
                    log::info!("power: {}", mode.key());
                    self.pacer.power = mode;
                    // Plugged in: the field breathes again at once (and shows what it held).
                    self.pacer.changed(now);
                }
            }
            Event::Msg(ClientMsg::Ping { id }, reply) => {
                if let Some(mut reply) = reply {
                    reply.send(&json!({ "t": "pong", "id": id, "frames": self.pacer.frames }));
                }
            }
            Event::Msg(ClientMsg::Heartbeat { on }, _) => {
                if on {
                    if self.heart.as_ref().is_none_or(|h| h.done(t)) {
                        let frozen = self.heart_frozen();
                        let fade = if frozen { 0.0 } else { heartbeat::INTRO_IN };
                        self.heart = Some(heartbeat::Show::new(t, fade, frozen, theme::palette()));
                    }
                } else if let Some(h) = &mut self.heart {
                    h.end(t, heartbeat::INTRO_OUT);
                }
                self.pacer.changed(now);
            }
            Event::Msg(ClientMsg::Lock { locked }, _) => {
                if self.pacer.set_locked(locked, self.field.rings_active(), now) {
                    self.field.clear_rings();
                }
            }
            Event::Msg(msg, _) => {
                if self.field.apply(&msg, t).redraw {
                    if self.tier == Tier::Still || self.turbo {
                        self.field.clear_rings();
                    }
                    self.pacer.changed(now);
                }
                // The agent's pulse follows the state the shell sent.
                if self.scene.set_agent(scene::pulse::Activity::of(self.field.mode())) {
                    self.scene_changed(now);
                }
            }
            Event::Settings => self.theme.mark(),
            Event::Cover(cover) => {
                log::debug!("cover: {cover:?}");
                if !cover.windows {
                    self.pacer.input(now);
                }
                self.field.in_front = !cover.windows;
                if self.pacer.set_cover(cover, self.field.rings_active(), now) {
                    self.field.clear_rings();
                }
                // D10: a window over the output sends the light back to rest (drawn on Lean
                // once the output is uncovered).
                if cover.windows && self.field.rest_light(t) {
                    self.pacer.changed(now);
                }
            }
        }
    }

    /// How long the loop may sleep before `pump` has work to do.
    fn timeout(&self) -> Option<Duration> {
        if self.size.0 == 0 {
            return None;
        }
        let now = Instant::now();
        let t = self.now_s(now);
        let field = field_wait(&self.field, &self.pacer, self.frame_pending, now, t, self.anim(t));
        if let Some(left) = self.heart.as_ref().and_then(|h| h.left_in(t)) {
            // The outro: its end, and its next frame unless one is in flight.
            let gap = Duration::from_secs_f32(1.0 / self.outro_fps());
            let frame = (!self.frame_pending).then(|| self.last_outro.map_or(Duration::ZERO, |l| (l + gap).saturating_duration_since(now)));
            return [Some(Duration::from_secs_f32(left)), frame].into_iter().flatten().min();
        }
        let heart = self.heart.as_ref().and_then(|h| h.next_deadline(t)).map(Duration::from_secs_f32);
        let theme = self.theme.due(now);
        // A held clock wakes when its minute turns.
        let clock = (self.scene.on() && !self.scene_moves()).then(|| self.scene.refresh_in()).flatten();
        [field, heart, theme, clock].into_iter().flatten().min()
    }

    /// Housekeeping and, when a frame is due and allowed, drawing.
    fn pump(&mut self, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        let t = self.now_s(now);
        if self.field.tick(t) {
            self.pacer.changed(now);
        }
        if let Some(h) = &mut self.heart {
            if h.tick(t) {
                self.pacer.changed(now);
            }
            if h.done(t) && self.role == Role::Backdrop {
                log::info!("heartbeat: over, the field takes over");
                self.heart = None;
                self.pacer.changed(now);
            }
        }
        let change = self.theme.poll(now);
        if let Some(turbo) = change.turbo {
            self.set_turbo(turbo);
            self.pacer.changed(now);
        }
        if let Some(paper) = change.paper {
            self.field.paper = paper;
            self.pacer.changed(now);
        }
        if (change.scene.is_some() || change.palette.is_some() || change.reduce.is_some()) && self.role == Role::Backdrop {
            log::info!("backdrop mode: {}", self.theme.scene().mode.key());
            self.scene.set(self.theme.scene(), scene::Tones::of(self.theme.palette()));
            self.scene_changed(now);
        }
        if self.scene.on() && !self.scene_moves() && self.scene.stale() {
            self.scene_changed(now);
        }
        // The print follows the theme too: its ink is dark on paper, light in the dark themes.
        if (change.photo.is_some() || change.paper.is_some() && self.print.is_some()) && self.size.0 > 0 {
            self.reprint();
            self.pacer.changed(now);
        }

        if self.heart.as_ref().is_some_and(|h| h.leaving()) {
            if self.heart.as_ref().is_some_and(|h| h.left(t)) {
                log::info!("saver: outro over");
                self.exit = true;
            } else if self.size.0 > 0 && !self.frame_pending {
                let gap = Duration::from_secs_f32(1.0 / self.outro_fps());
                if self.last_outro.is_none_or(|l| now - l >= gap) {
                    self.last_outro = Some(now);
                    self.draw(qh, now);
                }
            }
            return;
        }
        if self.size.0 == 0 || self.frame_pending {
            return;
        }
        if self.pacer.due(now, self.anim(t)).is_some_and(|due| due <= now) {
            self.draw(qh, now);
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>, now: Instant) {
        if self.lean() {
            self.field.snap();
        } else {
            self.field.step((now - self.last_step).as_secs_f32());
        }
        self.last_step = now;
        let t = self.now_s(now);
        let mut u = self.field.uniforms(t, self.scale);
        // The dot mode: its cells for this frame (a moving scene steps; a still one is drawn once).
        let mut fresh = false;
        if self.scene.on() && self.heart.is_none() {
            if self.scene_moves() {
                self.scene.frame(t);
                fresh = true;
            } else if std::mem::take(&mut self.scene_dirty) {
                self.scene.still();
                fresh = true;
            }
            (u.scene, u.ground) = self.scene.uniforms();
        }
        let surface = self.layer.wl_surface().clone();
        if self.role == Role::Saver && !self.opaque_set && self.heart.as_ref().is_some_and(|h| h.faded_in(t) && !h.leaving()) {
            // Faded in: nothing under the saver shows any more, so the compositor may skip it.
            self.opaque_set = true;
            self.set_opaque(true);
        }
        let heart = self.heart.as_ref().map(|h| h.uniforms(t, self.size.0 as f32, self.size.1 as f32, self.scale));
        let still_heart = self.heart.as_ref().map(|h| h.uniforms(t, self.size.0 as f32, self.size.1 as f32, 1.0));
        let shm_format = if self.role == Role::Saver { wl_shm::Format::Argb8888 } else { wl_shm::Format::Xrgb8888 };
        // The frame callback goes only with a commit that carries a buffer: a commit without one
        // may never be answered, which would hold every later frame.
        let request_frame = || {
            surface.frame(qh, FrameCallbackData(surface.clone()));
        };
        let presented = match &mut self.painter {
            Painter::Gpu(gpu) => match &heart {
                Some(h) => gpu.draw_heart(h, request_frame),
                None => {
                    if fresh {
                        gpu.set_scene(self.scene.grid());
                    }
                    gpu.draw(&u, request_frame)
                }
            },
            Painter::Still { shm, pool } => {
                let (w, h) = (self.size.0 as i32, self.size.1 as i32);
                let pool = pool.get_or_insert_with(|| SlotPool::new((w * h * 4) as usize, shm).expect("shm pool"));
                match pool.create_buffer(w, h, w * 4, shm_format) {
                    Ok((buffer, canvas)) => {
                        match &still_heart {
                            Some(hu) => heartbeat::to_shm(&heartbeat::paint(hu), canvas, w as usize),
                            None => still::paint(&u, self.print.as_ref(), Some(self.scene.grid()), canvas, w as usize, h as usize),
                        }
                        let attached = buffer.attach_to(&surface).is_ok();
                        if attached {
                            surface.damage_buffer(0, 0, w, h);
                            request_frame();
                            surface.commit();
                        }
                        attached
                    }
                    Err(e) => {
                        log::warn!("still: buffer: {e}");
                        false
                    }
                }
            }
        };
        if presented {
            self.frame_pending = true;
            self.pacer.drawn(now);
            log::debug!("frame {:.1} ms", now.elapsed().as_secs_f64() * 1000.0);
        } else {
            log::debug!("frame skipped");
            self.pacer.skipped(now);
        }
    }

    fn set_scale(&mut self, scale: f32) {
        if scale > 0.0 && scale != self.scale {
            self.scale = scale;
            if self.size.0 > 0 {
                self.reconfigure();
            }
        }
    }

    /// Prints the photo setting for the current size and hands it to the painter.
    fn reprint(&mut self) {
        let (w, h) = self.size;
        self.print = self.theme.photo().and_then(|p| photo::load(&p, (w as f32, h as f32), !self.field.paper));
        if let Painter::Gpu(gpu) = &mut self.painter {
            gpu.set_photo(self.print.as_ref());
        }
    }

    /// Declares the whole surface opaque (or not, while the saver fades in over the desktop).
    fn set_opaque(&self, on: bool) {
        let (w, h) = self.size;
        let opaque = on.then(|| Region::new(&self.compositor).ok()).flatten();
        if let Some(r) = &opaque {
            r.add(0, 0, w as i32, h as i32);
        }
        self.layer.wl_surface().set_opaque_region(opaque.as_ref().map(Region::wl_region));
    }

    /// Re-applies size and scale to the field and the painter.
    fn reconfigure(&mut self) {
        let (w, h) = self.size;
        self.field.resize(w as f32, h as f32);
        let physical = |v: u32| (v as f32 * self.scale).round() as u32;
        self.scene.resize(physical(w), physical(h), self.scale);
        self.scene_dirty = true;
        let surface = self.layer.wl_surface();
        match &self.scaler {
            Some(scaler) => scaler.set_destination(w, h),
            None => surface.set_buffer_scale(self.scale.max(1.0) as i32),
        }
        self.set_opaque(self.role == Role::Backdrop || self.opaque_set);
        match &mut self.painter {
            Painter::Gpu(gpu) => {
                let physical = |v: u32| (v as f32 * self.scale).round() as u32;
                gpu.resize(physical(w), physical(h), (w as f32, h as f32));
            }
            Painter::Still { pool, .. } => *pool = None,
        }
        if self.print.as_ref().is_none_or(|p| (p.w, p.h) != photo::dots((w as f32, h as f32))) && self.theme.photo().is_some() {
            self.reprint();
        }
        self.pacer.changed(Instant::now());
    }
}

/// How long the loop may sleep for the field's sake: until its next deadline (`Field::tick` work) or
/// the next due frame. None sleeps until an event; at rest this must be None, or the loop spins.
/// `anim`: the rate what moves wants (`App::anim`: the field's Lean rate, or the heartbeat's).
fn field_wait(field: &Field, pacer: &Pacer, frame_pending: bool, now: Instant, t: f32, anim: f32) -> Option<Duration> {
    let deadline = field.next_deadline(t).map(Duration::from_secs_f32);
    let frame = (!frame_pending)
        .then(|| pacer.due(now, anim))
        .flatten()
        .map(|due| due.saturating_duration_since(now));
    [deadline, frame].into_iter().flatten().min()
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        // Lean renders at logical size and lets Hyprland upscale (§3.1); Full prefers the
        // fractional scale and uses the integer one only without wp_fractional_scale_v1.
        if self.tier == Tier::Gpu && self.scaler.is_none() {
            self.set_scale(factor.max(1) as f32);
        }
    }

    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
    }

    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, output: &wl_output::WlOutput) {
        let name = self.outputs.info(output).and_then(|i| i.name);
        if let Ok(mut slot) = self.output_name.lock() {
            *slot = name;
        }
    }

    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.exit = true;
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        let size = (configure.new_size.0.max(1), configure.new_size.1.max(1));
        if size != self.size {
            self.size = size;
            self.reconfigure();
            // Answer the configure now instead of after the outstanding frame callback: Hyprland
            // sends the next configure only when the arranged size differs from the committed
            // one, so a late commit of this size can leave the surface stuck at it (two output
            // changes ~60 ms apart did that).
            self.frame_pending = false;
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        match &mut self.painter {
            Painter::Still { shm, .. } => shm,
            Painter::Gpu(_) => unreachable!("wl_shm is bound only on the still tier"),
        }
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

delegate_registry!(App);
smithay_client_toolkit::delegate_dispatch2!(App);

/// Holds `$XDG_RUNTIME_DIR/os/saver.lock` for the process's life; None when another saver holds it.
fn saver_lock(runtime: &std::path::Path) -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(runtime.join("os").join("saver.lock")).ok()?;
    // SAFETY: flock on an fd this function owns; the lock goes with the file.
    let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    locked.then_some(file)
}

/// The session's first backdrop: true once per `$XDG_RUNTIME_DIR` (the marker lives on its tmpfs).
fn first_of_session(runtime: &std::path::Path) -> bool {
    if std::env::var("OS_BACKDROP_INTRO").is_ok_and(|v| v == "0") {
        return false;
    }
    std::fs::OpenOptions::new().write(true).create_new(true).open(runtime.join("os").join("backdrop-intro")).is_ok()
}

fn run(role: Role) -> i32 {
    let runtime = tier::runtime_dir();
    if let Err(e) = tier::os_dir(&runtime) {
        log::warn!("{}: {e}", runtime.display());
    }
    let _saver_lock = match role {
        Role::Saver => match saver_lock(&runtime) {
            Some(lock) => Some(lock),
            None => {
                log::info!("saver: one runs already");
                return 0;
            }
        },
        Role::Backdrop => None,
    };
    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(e) => {
            log::error!("wayland: {e}");
            return 1;
        }
    };
    let Ok((globals, queue)) = registry_queue_init::<App>(&conn) else {
        log::error!("wayland: registry");
        return 1;
    };
    let qh = queue.handle();
    let Ok(layer_shell) = LayerShell::bind(&globals, &qh) else {
        log::error!("no zwlr_layer_shell_v1: exiting with 3");
        return 3;
    };
    let Ok(compositor) = CompositorState::bind(&globals, &qh) else {
        log::error!("no wl_compositor");
        return 1;
    };
    let surface = compositor.create_surface(&qh);
    let (kind, namespace) = match role {
        Role::Backdrop => (Layer::Background, "os-backdrop"),
        Role::Saver => (Layer::Overlay, "os-saver"),
    };
    let layer = layer_shell.create_layer_surface(&qh, surface, kind, Some(namespace), None);
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    match role {
        Role::Backdrop => {
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            if let Ok(empty) = Region::new(&compositor) {
                layer.wl_surface().set_input_region(Some(empty.wl_region()));
            }
        }
        // The key that wakes the saver must go nowhere else; its clicks land on it too.
        Role::Saver => layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive),
    }
    layer.commit();
    let seat = (role == Role::Saver).then(|| saver::bind_seat(&globals, &qh)).flatten();
    if role == Role::Saver && seat.is_none() {
        // Without a seat nothing could wake it: never cover the screen then.
        log::error!("saver: no wl_seat");
        return 1;
    }

    let force_still = std::env::var("OS_FORCE_STILL").is_ok_and(|v| v == "1");
    let probed = if force_still { None } else { probe_gpu(&conn, layer.wl_surface(), role == Role::Saver) };
    let (painter, tier, adapter) = match probed {
        Some((gpu, tier)) => {
            let name = gpu.adapter_name.clone();
            (Painter::Gpu(gpu), tier, name)
        }
        None => match Shm::bind(&globals, &qh) {
            Ok(shm) => (Painter::Still { shm, pool: None }, Tier::Still, String::new()),
            Err(e) => {
                log::error!("no wl_shm: {e}");
                return 1;
            }
        },
    };
    // An opaque wgpu surface (no premultiplied mode): the saver fades in from black, opaque at once.
    let opaque_from_start = matches!(&painter, Painter::Gpu(g) if !g.translucent());
    let lean_idle_fps = std::env::var("OS_BACKDROP_LEAN_IDLE_FPS").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    if role == Role::Backdrop {
        tier::write(&runtime, tier);
    }
    log::info!("{role:?}: tier {} ({adapter})", tier.as_str());
    let scaler = match (tier, role) {
        (Tier::Gpu, _) => Scaler::bind(&globals, &qh, layer.wl_surface()),
        // Lean saver: a quarter of the pixels (half each way), stretched by the compositor.
        (Tier::Cpu, Role::Saver) => Scaler::viewport(&globals, &qh, layer.wl_surface()),
        _ => None,
    };
    let scale = if tier == Tier::Cpu && scaler.is_some() { 0.5 } else { 1.0 };

    let start = Instant::now();
    let mut app = App {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        compositor,
        painter,
        layer,
        tier,
        field: Field::new(tier).with_paper(theme::paper()),
        pacer: Pacer::new(tier, lean_idle_fps),
        start,
        last_step: start,

        theme: theme::Watch::new(false),
        print: None,
        size: (0, 0),
        scale,
        scaler,
        frame_pending: false,
        output_name: OutputName::default(),
        turbo: false,
        exit: false,
        role,
        heart: None,
        travel: saver::Travel::default(),
        _seat: seat,
        opaque_set: opaque_from_start,
        last_outro: None,
        scene: {
            let mut e = scene::Engine::new(scene::Setting::default(), scene::Tones::of(theme::palette()));
            e.lean = tier == Tier::Cpu;
            e
        },
        scene_dirty: true,
    };

    let mut event_loop: EventLoop<App> = match EventLoop::try_new() {
        Ok(l) => l,
        Err(e) => {
            log::error!("event loop: {e}");
            return 1;
        }
    };
    let handle = event_loop.handle();
    if let Err(e) = WaylandSource::new(conn.clone(), queue).insert(handle.clone()) {
        log::error!("wayland source: {e}");
        return 1;
    }
    let (tx, rx) = channel::channel::<Event>();
    let inserted = handle.insert_source(rx, |event, _, app: &mut App| {
        if let channel::Event::Msg(event) = event {
            app.on_event(event);
        }
    });
    if let Err(e) = inserted {
        log::error!("channel: {e}");
        return 1;
    }
    // The theme follows settings.json when it changes, with no timer (polled only without inotify).
    let woke = tx.clone();
    // It also watches the current theme's files (theme::watch_list), so editing a theme redraws live.
    let evented = theme::settings_path().is_some()
        && fswatch::spawn_with(theme::watch_list, move || {
            let _ = woke.send(Event::Settings);
        })
        .is_ok();
    if !evented {
        log::warn!("no settings watcher: the theme is checked every few seconds");
    }
    // The power mode follows the power file (os-shell --power-watch keeps it): read now, then on change.
    app.pacer.power = powermode::current();
    if let Some(p) = powermode::path() {
        let woke = tx.clone();
        let watched = fswatch::spawn(vec![p], move || {
            let _ = woke.send(Event::Power(powermode::current()));
        });
        if let Err(e) = watched {
            log::warn!("no power watcher: {e}");
        }
    }
    app.theme = theme::Watch::new(evented);
    if role == Role::Backdrop {
        app.scene.set(app.theme.scene(), scene::Tones::of(app.theme.palette()));
        app.scene_changed(Instant::now());
    }
    if app.theme.turbo() {
        app.set_turbo(true);
    }
    let frozen = app.heart_frozen();
    match role {
        Role::Saver => {
            let fade = if frozen { 0.0 } else { heartbeat::SAVER_IN };
            app.heart = Some(heartbeat::Show::new(0.0, fade, frozen, theme::palette()));
            // A frozen saver needs its first frame only.
            app.pacer.turbo |= frozen;
        }
        Role::Backdrop => {
            if first_of_session(&runtime) {
                log::info!("heartbeat: the session's boot fade");
                app.heart = Some(heartbeat::Show::intro(0.0, frozen, theme::palette()));
            }
            if !hypr_events::spawn(app.output_name.clone(), tx.clone()) {
                log::info!("not under Hyprland: no cover detection");
            }
            let hello = json!({ "t": "hello", "tier": tier.as_str(), "adapter": adapter, "fps": tier.idle_fps(lean_idle_fps) });
            if let Err(e) = ipc::serve(&ipc::socket_path(&runtime), hello, tx) {
                log::warn!("ipc: {e}");
            }
        }
    }

    while !app.exit {
        if let Err(e) = event_loop.dispatch(app.timeout(), &mut app) {
            log::error!("event loop: {e}");
            return 1;
        }
        app.pump(&qh);
    }
    0
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("os_backdrop=info,warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("ctl") => ipc::ctl(&ipc::socket_path(&tier::runtime_dir()), &args[1..]),
        Some("shot") => shot::run(&args[1..]),
        Some("saver") => run(Role::Saver),
        Some("heart-png") => heartbeat::png(&args[1..]),
        Some(other) => {
            eprintln!("os-backdrop: unknown argument {other:?} (usage: os-backdrop [ctl <message> | shot OUT.ppm ... | saver | heart-png OUT.png ...])");
            2
        }
        None => run(Role::Backdrop),
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ipc::Mode;

    /// Drives the loop's wait, tick and draw on a virtual clock for `secs`, with `msgs` arriving at
    /// their times and every frame callback answered at once. Returns (loop turns, frames, slept
    /// until an event at the end).
    fn run(tier: Tier, msgs: &[(f32, ClientMsg)], secs: f32) -> (u32, u32, bool) {
        let start = Instant::now();
        let mut field = Field::new(tier);
        field.resize(1920.0, 1080.0);
        let mut pacer = Pacer::new(tier, 0.0);
        let (mut now, mut turns, mut frames, mut next) = (start, 0, 0, 0);
        let at = |s: f32| start + Duration::from_secs_f32(s);
        while now <= at(secs) {
            let t = (now - start).as_secs_f32();
            turns += 1;
            assert!(turns < 20_000, "{tier:?}: the loop spins at t={t} (turns {turns}, frames {frames})");
            while let Some((_, msg)) = msgs.get(next).filter(|(s, _)| at(*s) <= now) {
                if field.apply(msg, t).redraw {
                    pacer.changed(now);
                }
                next += 1;
            }
            if field.tick(t) {
                pacer.changed(now);
            }
            if pacer.due(now, field.lean_fps(t)).is_some_and(|due| due <= now) {
                field.snap();
                pacer.drawn(now);
                frames += 1;
            }
            let wait = field_wait(&field, &pacer, false, now, t, field.lean_fps(t));
            let message = msgs.get(next).map(|(s, _)| at(*s).saturating_duration_since(now));
            match [wait, message].into_iter().flatten().min() {
                Some(dt) => now += dt,
                None => return (turns, frames, true),
            }
        }
        (turns, frames, false)
    }

    fn state(mode: Mode) -> ClientMsg {
        ClientMsg::State { mode }
    }

    #[test]
    fn lean_sleeps_once_a_steady_tone_has_settled() {
        for tier in [Tier::Cpu, Tier::Still] {
            for mode in [Mode::Thinking, Mode::Tool, Mode::Alert, Mode::Listening, Mode::Offline] {
                let (turns, frames, slept) = run(tier, &[(1.0, state(mode))], 30.0);
                assert!(slept, "{tier:?} {mode:?}: still busy after 30 s ({turns} turns, {frames} frames)");
                // The first frame, the rise or pulse and the thinking ripple in keyframes (4-5 fps).
                assert!(frames <= 45, "{tier:?} {mode:?}: {frames} frames");
            }
        }
    }

    #[test]
    fn lean_sleeps_after_a_working_session() {
        let msgs = [
            (1.0, state(Mode::Thinking)),
            (3.0, state(Mode::Tool)),
            (4.0, state(Mode::Thinking)),
            (9.0, state(Mode::Idle)),
            (9.0, ClientMsg::Ring { x: 0.5, y: 0.95 }),
            (9.0, ClientMsg::Edge { flash: "done".into() }),
        ];
        let (turns, frames, slept) = run(Tier::Cpu, &msgs, 60.0);
        assert!(slept && frames <= 90, "{turns} turns, {frames} frames");
    }

    #[test]
    fn full_offline_does_not_spin() {
        // Full draws on at its idle rate; the loop must turn once per frame, not continuously.
        let (turns, frames, _) = run(Tier::Gpu, &[(1.0, state(Mode::Offline))], 10.0);
        assert!(turns <= frames + 10, "{turns} turns for {frames} frames");
    }

    /// Real-clock CPU of the Lean loop at rest in a steady tone: `OS_BACKDROP_IDLE_SECS` (default 30)
    /// seconds, sleeping as the event loop would. Run with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn lean_rest_cpu() {
        let secs: f32 = std::env::var("OS_BACKDROP_IDLE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(30.0);
        let cpu = || -> f64 {
            let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
            let rest = stat.rsplit_once(')').map_or("", |(_, r)| r);
            // After the name, field 3 (state) comes first: utime and stime (14, 15) are at 11 and 12.
            let f: Vec<&str> = rest.split_whitespace().collect();
            let ticks = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            (ticks(11) + ticks(12)) / 100.0
        };
        let start = Instant::now();
        let mut field = Field::new(Tier::Cpu);
        let mut pacer = Pacer::new(Tier::Cpu, 0.0);
        field.apply(&state(Mode::Thinking), 0.0);
        let (c0, mut turns, mut frames) = (cpu(), 0_u64, 0_u32);
        while start.elapsed().as_secs_f32() < secs {
            turns += 1;
            let now = Instant::now();
            let t = (now - start).as_secs_f32();
            if field.tick(t) {
                pacer.changed(now);
            }
            if pacer.due(now, field.lean_fps(t)).is_some_and(|due| due <= now) {
                field.snap();
                pacer.drawn(now);
                frames += 1;
            }
            let left = Duration::from_secs_f32((secs - t).max(0.0));
            std::thread::sleep(field_wait(&field, &pacer, false, now, t, field.lean_fps(t)).map_or(left, |w| w.min(left)));
        }
        let used = cpu() - c0;
        println!("lean rest: {:.1}% CPU over {secs} s, {turns} loop turns, {frames} frames", used * 100.0 / secs as f64);
    }
}
