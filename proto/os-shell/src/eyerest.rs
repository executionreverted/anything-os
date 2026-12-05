//! Eye rest: when the eye-rest tile (os-mcp catalog, the `brew` kit) counts out, the screen dims for
//! a short break and comes back.
//!
//! The tile only counts: its state holds `end`, the unix second the countdown reaches. The shell watches
//! that state; when `end` passes the break starts and lasts `BREAK_SECS` (the 20-20-20 rule: look at
//! something far away for twenty seconds). Pressing the tile's Start (a new `end`) or Stop (no `end`)
//! during the break skips it, and so does `os-ctl eyerest skip` (the inbox line `/eyerest skip`).
//!
//! The dim is real brightness, first choice first:
//!   1. `brightnessctl` on a backlight device (laptops): the current raw value is saved, about 30 % of
//!      the maximum is set, and the saved value is put back exactly.
//!   2. `ddcutil` (a DDC monitor that answers VCP 10): the same, through `getvcp` and `setvcp`.
//!   3. A software overlay: a fullscreen, click-through layer at about 50 % black that fades in and out
//!      over about 600 ms (reduce motion: a step). It changes nothing outside the shell, so it needs no
//!      state file.
//!
//! The saved value is written to `$XDG_STATE_HOME/os/eyerest.json` *before* the brightness is changed
//! and removed once it is restored. If the shell dies mid-break (a crash, a panic, a power cut) the
//! file is still there: the panic hook restores it at once, and the next start (the next login) does
//! when it finds the file. Everything that runs a program goes through `Runner`, so the tests use a
//! mock and never touch a real backlight.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the break lasts.
pub(crate) const BREAK_SECS: u64 = 20;
/// The brightness of the break, as a share of the maximum.
const DIM_PERCENT: u64 = 30;
/// The software overlay: how black it gets and how long it takes to get there.
pub(crate) const OVERLAY_ALPHA: f32 = 0.5;
pub(crate) const FADE_MS: u64 = 600;
/// A break is started for an `end` at most this long past; an older one (the shell was off) is not one.
const STALE_SECS: i64 = 120;
/// How long a program may take to answer (ddcutil is the slow one).
const RUN_TIMEOUT: Duration = Duration::from_secs(6);

/// Where the brightness is changed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Backend {
    /// `brightnessctl` on a backlight device, raw values.
    Backlight { device: String, saved: u64, max: u64 },
    /// `ddcutil` VCP 10.
    Ddc { saved: u64, max: u64 },
    /// The shell's own layer.
    Overlay,
}

/// Runs a program and returns its stdout.
pub(crate) trait Runner {
    fn run(&self, prog: &str, args: &[&str]) -> Result<String, String>;
}

/// The real thing: a child process with a time limit.
pub(crate) struct System;

impl Runner for System {
    fn run(&self, prog: &str, args: &[&str]) -> Result<String, String> {
        let mut child = Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{prog}: {e}"))?;
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let mut out = String::new();
                    if let Some(mut so) = child.stdout.take() {
                        use std::io::Read;
                        let _ = so.read_to_string(&mut out);
                    }
                    return if status.success() { Ok(out) } else { Err(format!("{prog}: {status}")) };
                }
                Ok(None) if start.elapsed() < RUN_TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{prog}: timed out"));
                }
                Err(e) => return Err(format!("{prog}: {e}")),
            }
        }
    }
}

// -- the state file -------------------------------------------------------------------------------

/// `$XDG_STATE_HOME/os/eyerest.json` (`~/.local/state/os/eyerest.json` when it is not set).
pub(crate) fn state_path() -> PathBuf {
    state_path_in(std::env::var_os("XDG_STATE_HOME").map(PathBuf::from), &crate::home_dir())
}

fn state_path_in(xdg: Option<PathBuf>, home: &Path) -> PathBuf {
    let base = xdg.filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local/state"));
    base.join("os/eyerest.json")
}

fn write_state(path: &Path, backend: &Backend) -> Result<(), String> {
    let doc = match backend {
        Backend::Backlight { device, saved, max } => json!({ "backend": "backlight", "device": device, "saved": saved, "max": max }),
        Backend::Ddc { saved, max } => json!({ "backend": "ddc", "saved": saved, "max": max }),
        Backend::Overlay => return Ok(()),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, doc.to_string()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

fn read_state(path: &Path) -> Option<Backend> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let saved = v["saved"].as_u64()?;
    let max = v["max"].as_u64()?;
    match v["backend"].as_str()? {
        "backlight" => {
            let device = v["device"].as_str().filter(|d| is_device_name(d))?.to_string();
            Some(Backend::Backlight { device, saved, max })
        }
        "ddc" => Some(Backend::Ddc { saved, max }),
        _ => None,
    }
}

/// A backlight device is a directory name under /sys/class/backlight: nothing that could pass as a flag.
fn is_device_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

// -- brightnessctl and ddcutil --------------------------------------------------------------------

/// `brightnessctl -m info` prints `device,class,current,percent%,max`: (device, current, max).
fn parse_backlight(out: &str) -> Option<(String, u64, u64)> {
    let line = out.lines().find(|l| !l.trim().is_empty())?;
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    if f.len() < 5 || f[1] != "backlight" || !is_device_name(f[0]) {
        return None;
    }
    let (cur, max) = (f[2].parse().ok()?, f[4].parse().ok()?);
    (max > 0 && cur <= max).then(|| (f[0].to_string(), cur, max))
}

/// `ddcutil getvcp 10 --brief` prints `VCP 10 C 60 100` (current, maximum).
fn parse_vcp(out: &str) -> Option<(u64, u64)> {
    let line = out.lines().find(|l| l.trim_start().starts_with("VCP"))?;
    let f: Vec<&str> = line.split_whitespace().collect();
    if f.len() < 5 || f[1] != "10" || f[2] != "C" {
        return None;
    }
    let (cur, max) = (f[3].parse().ok()?, f[4].parse().ok()?);
    (max > 0 && cur <= max).then_some((cur, max))
}

/// The raw value of the break: 30 % of the maximum, never above where the screen already is, never 0.
fn dim_value(current: u64, max: u64) -> u64 {
    (max * DIM_PERCENT / 100).max(1).min(current.max(1))
}

fn backlight(r: &dyn Runner) -> Option<Backend> {
    let out = r.run("brightnessctl", &["-m", "-c", "backlight", "info"]).ok()?;
    let (device, saved, max) = parse_backlight(&out)?;
    Some(Backend::Backlight { device, saved, max })
}

fn ddc(r: &dyn Runner) -> Option<Backend> {
    let out = r.run("ddcutil", &["getvcp", "10", "--brief"]).ok()?;
    let (saved, max) = parse_vcp(&out)?;
    Some(Backend::Ddc { saved, max })
}

fn set(r: &dyn Runner, backend: &Backend, value: u64) -> Result<(), String> {
    let v = value.to_string();
    match backend {
        Backend::Backlight { device, .. } => r.run("brightnessctl", &["-d", device, "set", &v]).map(drop),
        Backend::Ddc { .. } => r.run("ddcutil", &["setvcp", "10", &v]).map(drop),
        Backend::Overlay => Ok(()),
    }
}

fn saved_of(backend: &Backend) -> u64 {
    match backend {
        Backend::Backlight { saved, .. } | Backend::Ddc { saved, .. } => *saved,
        Backend::Overlay => 0,
    }
}

fn max_of(backend: &Backend) -> u64 {
    match backend {
        Backend::Backlight { max, .. } | Backend::Ddc { max, .. } => *max,
        Backend::Overlay => 0,
    }
}

/// Which way to dim: a backlight first, then a DDC monitor, else the overlay. Nothing is changed yet.
pub(crate) fn choose(r: &dyn Runner) -> Backend {
    backlight(r).or_else(|| ddc(r)).unwrap_or(Backend::Overlay)
}

/// Starts a break: picks the way, writes the state file, then dims. A way that cannot set the value
/// (no permission) is left again and the next one is tried; the overlay always works.
pub(crate) fn begin(r: &dyn Runner, state: &Path) -> Backend {
    // Each way is probed only when the one before it did not work (ddcutil takes its time).
    let ways: [fn(&dyn Runner) -> Option<Backend>; 2] = [backlight, ddc];
    for candidate in ways.into_iter().filter_map(|probe| probe(r)) {
        if write_state(state, &candidate).is_err() {
            // Without the file a crash could leave the screen dim for good: do not dim this way.
            continue;
        }
        match set(r, &candidate, dim_value(saved_of(&candidate), max_of(&candidate))) {
            Ok(()) => return candidate,
            Err(e) => {
                log::warn!("[eyerest] {e}");
                let _ = std::fs::remove_file(state);
            }
        }
    }
    Backend::Overlay
}

/// Ends a break: the saved value goes back exactly and the state file goes. A failed restore keeps the
/// file, so the next start tries again. Err names what failed.
pub(crate) fn finish(r: &dyn Runner, state: &Path, backend: &Backend) -> Result<(), String> {
    if *backend == Backend::Overlay {
        return Ok(());
    }
    set(r, backend, saved_of(backend))?;
    let _ = std::fs::remove_file(state);
    Ok(())
}

/// A break that was never finished (the shell died): restores what the state file holds. True when it
/// found one.
pub(crate) fn recover(r: &dyn Runner, state: &Path) -> bool {
    let Some(backend) = read_state(state) else {
        // A file nothing can read is not a pending break; it would only get in the way.
        if state.exists() {
            let _ = std::fs::remove_file(state);
        }
        return false;
    };
    match finish(r, state, &backend) {
        Ok(()) => log::info!("[eyerest] restored the brightness of a break that never ended"),
        Err(e) => log::warn!("[eyerest] could not restore the brightness: {e}"),
    }
    true
}

/// At start: puts back the brightness of a break the last session never finished (off the UI thread).
pub(crate) fn recover_in_background() {
    let path = state_path();
    if !path.exists() {
        return;
    }
    let _ = std::thread::Builder::new().name("eyerest-recover".into()).spawn(move || {
        recover(&System, &path);
    });
}

/// A panic puts the brightness back before the shell goes down.
pub(crate) fn install_panic_guard() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let path = state_path();
        if path.exists() {
            recover(&System, &path);
        }
        previous(info);
    }));
}

// -- the overlay's fade ---------------------------------------------------------------------------

/// The overlay's opacity (0 clear, `OVERLAY_ALPHA` the break's black) `elapsed` after it was asked to
/// come (`rising`) or to go (falling from `from`). Reduce motion steps at once.
pub(crate) fn overlay_alpha(elapsed: Duration, rising: bool, from: f32, reduce: bool) -> f32 {
    let target = if rising { OVERLAY_ALPHA } else { 0.0 };
    if reduce {
        return target;
    }
    let t = (elapsed.as_secs_f32() * 1000.0 / FADE_MS as f32).clamp(0.0, 1.0);
    // Ease in and out: slow start and end, no overshoot.
    let eased = t * t * (3.0 - 2.0 * t);
    from + (target - from) * eased
}

// -- when a break is due --------------------------------------------------------------------------

/// The unix second the tile's countdown reaches, if one is set.
fn end_of(state: &Value) -> Option<i64> {
    let end = state.get("end")?.as_f64()?;
    (end.is_finite() && end > 0.0).then_some(end as i64)
}

/// A break is due: the countdown `end` has passed (not long ago) and it has not had its break yet.
pub(crate) fn due(end: Option<i64>, now: i64, handled: Option<i64>) -> bool {
    end.is_some_and(|e| e <= now && now - e <= STALE_SECS && Some(e) != handled)
}

/// The eye-rest tile's id: from the catalog it is `eye-rest`, then `eye-rest-2` and so on.
fn is_eye_rest(id: &str) -> bool {
    id == "eye-rest" || id.strip_prefix("eye-rest-").is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
}

// -- the shell's side -----------------------------------------------------------------------------

/// What a worker thread reports back.
enum Done {
    Started(Backend),
    Ended(Result<(), String>),
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    /// The way is being picked and the dim set (off the UI thread).
    Starting,
    /// Dimmed until `until`; `end` is the countdown value this break answers.
    Dimmed { backend: Backend, until: Instant },
    /// The brightness is being put back (off the UI thread).
    Ending,
}

#[derive(Default)]
pub(crate) struct EyeRest {
    phase: Phase,
    /// The countdown `end` the last break answered (the same `end` never breaks twice).
    handled: Option<i64>,
    /// The `end` of the tile while the break runs; a different one means the user pressed a key.
    watching: Option<i64>,
    /// Skip as soon as the dim is set (a skip that came while it was being set).
    skip: bool,
    /// A worker's result.
    done: Arc<Mutex<Option<Done>>>,
    /// The software overlay.
    pub overlay: Overlay,
}

/// The software dim: its surface and its fade.
#[derive(Default)]
pub(crate) struct Overlay {
    pub surface: OverlaySurface,
    /// Wanted dark (true) or gone (false).
    pub want: bool,
    /// When `want` last changed, and the opacity then.
    since: Option<Instant>,
    from: f32,
    /// The opacity now (0 means nothing is drawn).
    pub alpha: f32,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) enum OverlaySurface {
    #[default]
    Closed,
    Opening,
    Open,
}

impl Overlay {
    fn set_want(&mut self, want: bool) {
        if self.want != want {
            self.want = want;
            self.from = self.alpha;
            self.since = Some(Instant::now());
        }
    }

    /// Moves the fade on; true while it is still moving.
    pub fn step(&mut self, reduce: bool) -> bool {
        let elapsed = self.since.map_or(Duration::ZERO, |s| s.elapsed());
        self.alpha = overlay_alpha(elapsed, self.want, self.from, reduce);
        let target = if self.want { OVERLAY_ALPHA } else { 0.0 };
        (self.alpha - target).abs() > f32::EPSILON
    }
}

impl EyeRest {
    /// The deadline of the next thing the state loop has to do for the break.
    pub fn wake(&self) -> Option<Instant> {
        match &self.phase {
            Phase::Dimmed { until, .. } => Some(*until),
            _ => None,
        }
    }

    /// Skip the break now (`os-ctl eyerest skip`).
    pub fn request_skip(&mut self) {
        if !matches!(self.phase, Phase::Idle) {
            self.skip = true;
        }
    }
}

impl crate::Shell {
    /// The eye-rest tile's countdown `end`, if the tile is on the desktop with one running.
    fn eyerest_end(&self) -> Option<i64> {
        self.canvas.views.iter().filter(|(id, _)| is_eye_rest(id)).filter_map(|(_, v)| end_of(&v.state)).min()
    }

    /// The deadline the state loop wakes for: the end of the dim, or the tile's countdown.
    pub(crate) fn eyerest_wake(&self) -> Option<Instant> {
        if let Some(at) = self.eyerest.wake() {
            return Some(at);
        }
        let end = self.eyerest_end()?;
        if Some(end) == self.eyerest.handled {
            return None;
        }
        let left = end - chrono::Utc::now().timestamp();
        (left > 0).then(|| Instant::now() + Duration::from_secs(left as u64) + Duration::from_millis(50))
    }

    /// The shared ticker: starts a break when the countdown is out, ends it on time or on a skip, and
    /// keeps the overlay's surface. True when something on screen changed.
    pub(crate) fn sync_eyerest(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let mut changed = false;
        let done = self.eyerest.done.lock().unwrap_or_else(|e| e.into_inner()).take();
        match done {
            Some(Done::Started(backend)) => {
                self.eyerest.phase = Phase::Dimmed { backend: backend.clone(), until: Instant::now() + Duration::from_secs(BREAK_SECS) };
                if backend == Backend::Overlay {
                    self.eyerest.overlay.set_want(true);
                }
                changed = true;
            }
            Some(Done::Ended(result)) => {
                if let Err(e) = result {
                    log::warn!("[eyerest] {e}");
                }
                self.eyerest.phase = Phase::Idle;
                changed = true;
            }
            None => {}
        }
        let now = chrono::Utc::now().timestamp();
        let end = self.eyerest_end();
        match std::mem::take(&mut self.eyerest.phase) {
            Phase::Idle => {
                if due(end, now, self.eyerest.handled) {
                    self.eyerest.handled = end;
                    self.eyerest.watching = end;
                    self.eyerest.skip = false;
                    self.eyerest.phase = Phase::Starting;
                    let slot = self.eyerest.done.clone();
                    let spawned = std::thread::Builder::new().name("eyerest-start".into()).spawn(move || {
                        let backend = begin(&System, &state_path());
                        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Done::Started(backend));
                        crate::wake::poke();
                    });
                    if spawned.is_err() {
                        self.eyerest.phase = Phase::Idle;
                    }
                }
            }
            Phase::Starting => self.eyerest.phase = Phase::Starting,
            Phase::Dimmed { backend, until } => {
                // The tile's Start or Stop changed its `end`: the user is not resting.
                let pressed = end != self.eyerest.watching;
                if self.eyerest.skip || pressed || Instant::now() >= until {
                    self.eyerest.skip = false;
                    self.eyerest.phase = Phase::Ending;
                    if backend == Backend::Overlay {
                        self.eyerest.overlay.set_want(false);
                        *self.eyerest.done.lock().unwrap_or_else(|e| e.into_inner()) = Some(Done::Ended(Ok(())));
                        crate::wake::poke();
                    } else {
                        let slot = self.eyerest.done.clone();
                        let spawned = std::thread::Builder::new().name("eyerest-end".into()).spawn(move || {
                            let result = finish(&System, &state_path(), &backend);
                            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Done::Ended(result));
                            crate::wake::poke();
                        });
                        if spawned.is_err() {
                            self.eyerest.phase = Phase::Idle;
                        }
                    }
                    changed = true;
                } else {
                    self.eyerest.phase = Phase::Dimmed { backend, until };
                }
            }
            Phase::Ending => {
                self.eyerest.phase = Phase::Ending;
                self.eyerest.skip = false;
            }
        }
        self.sync_eyerest_overlay(cx);
        changed
    }
}

// -- the overlay surface --------------------------------------------------------------------------

use gpui::{div, prelude::*, px, rgba, App, Context, Entity, Render, Window};

struct OverlayView {
    shell: Entity<crate::Shell>,
}

impl Render for OverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Nothing here takes input: a click goes to what is under the dim.
        window.set_input_region(Some(&[]));
        let reduce = os_ui::motion::mode().reduce;
        let (alpha, moving, gone) = self.shell.update(cx, |shell, _| {
            let o = &mut shell.eyerest.overlay;
            let moving = o.step(reduce);
            let gone = !o.want && o.alpha <= 0.0;
            if gone {
                o.surface = OverlaySurface::Closed;
            }
            (o.alpha, moving, gone)
        });
        if gone {
            window.remove_window();
        } else if moving {
            window.request_animation_frame();
        }
        div().size_full().bg(rgba(0x000000ff)).opacity(alpha)
    }
}

fn open_overlay(cx: &mut App, shell: Entity<crate::Shell>) {
    #[cfg(target_os = "linux")]
    {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        use gpui::{point, size, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};
        let screen = cx.primary_display().map(|d| d.bounds().size).unwrap_or(size(px(1920.0), px(1080.0)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), screen))),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "os-eyerest".into(),
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                exclusive_zone: Some(px(-1.0)),
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            focus: false,
            ..Default::default()
        };
        let s = shell.clone();
        let opened = cx.open_window(options, move |_, cx| cx.new(|_| OverlayView { shell: s }));
        shell.update(cx, |shell, _| {
            shell.eyerest.overlay.surface = match opened {
                Ok(_) => OverlaySurface::Open,
                Err(e) => {
                    log::warn!("[eyerest] no overlay: {e}");
                    shell.eyerest.overlay.want = false;
                    shell.eyerest.overlay.alpha = 0.0;
                    OverlaySurface::Closed
                }
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (cx, shell);
    }
}

impl crate::Shell {
    /// Opens the overlay's surface when it is wanted (it removes itself once it has faded out). Without
    /// layer-shell (the single dev window) there is nothing to dim with, and the break passes quietly.
    fn sync_eyerest_overlay(&mut self, cx: &mut Context<Self>) {
        if self.eyerest.overlay.want && self.eyerest.overlay.surface == OverlaySurface::Closed {
            if self.dock_window.is_none() {
                self.eyerest.overlay.want = false;
                return;
            }
            self.eyerest.overlay.surface = OverlaySurface::Opening;
            let shell = cx.entity();
            cx.defer(move |cx| open_overlay(cx, shell));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// A pretend machine: a backlight and/or a DDC monitor, and a log of every command.
    struct Mock {
        backlight: Cell<Option<u64>>,
        ddc: Cell<Option<u64>>,
        max: u64,
        log: RefCell<Vec<String>>,
        /// brightnessctl refuses to set (no permission).
        deny_set: Cell<bool>,
    }

    impl Mock {
        fn laptop(current: u64, max: u64) -> Mock {
            Mock { backlight: Cell::new(Some(current)), ddc: Cell::new(None), max, log: RefCell::new(vec![]), deny_set: Cell::new(false) }
        }

        fn desktop(ddc: Option<u64>) -> Mock {
            Mock { backlight: Cell::new(None), ddc: Cell::new(ddc), max: 100, log: RefCell::new(vec![]), deny_set: Cell::new(false) }
        }

        fn calls(&self) -> Vec<String> {
            self.log.borrow().clone()
        }
    }

    impl Runner for Mock {
        fn run(&self, prog: &str, args: &[&str]) -> Result<String, String> {
            self.log.borrow_mut().push(format!("{prog} {}", args.join(" ")));
            match (prog, args) {
                ("brightnessctl", ["-m", "-c", "backlight", "info"]) => match self.backlight.get() {
                    Some(v) => Ok(format!("intel_backlight,backlight,{v},{}%,{}\n", v * 100 / self.max, self.max)),
                    None => Err("brightnessctl: no devices".into()),
                },
                ("brightnessctl", ["-d", "intel_backlight", "set", v]) if self.backlight.get().is_some() => {
                    if self.deny_set.get() {
                        return Err("brightnessctl: permission denied".into());
                    }
                    self.backlight.set(Some(v.parse().map_err(|_| "bad value".to_string())?));
                    Ok(String::new())
                }
                ("ddcutil", ["getvcp", "10", "--brief"]) => match self.ddc.get() {
                    Some(v) => Ok(format!("VCP 10 C {v} 100\n")),
                    None => Err("ddcutil: no display".into()),
                },
                ("ddcutil", ["setvcp", "10", v]) if self.ddc.get().is_some() => {
                    self.ddc.set(Some(v.parse().map_err(|_| "bad value".to_string())?));
                    Ok(String::new())
                }
                _ => Err(format!("{prog}: not found")),
            }
        }
    }

    /// A state file path in a fresh folder of its own.
    fn state_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("os-eyerest-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("os/eyerest.json")
    }

    fn cleanup(path: &Path) {
        if let Some(dir) = path.parent().and_then(Path::parent) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn dimming_a_backlight_and_restoring_it_is_exact() {
        let state = state_file("roundtrip");
        let m = Mock::laptop(7311, 9600);
        let backend = begin(&m, &state);
        assert_eq!(backend, Backend::Backlight { device: "intel_backlight".into(), saved: 7311, max: 9600 });
        // About 30 % of the maximum while the break lasts, and the value waiting in the file.
        assert_eq!(m.backlight.get(), Some(2880));
        assert!(state.exists());
        finish(&m, &state, &backend).unwrap();
        assert_eq!(m.backlight.get(), Some(7311));
        assert!(!state.exists());
        cleanup(&state);
    }

    #[test]
    fn a_screen_already_dimmer_than_the_break_is_left_alone() {
        let state = state_file("dimmer");
        let m = Mock::laptop(1000, 9600);
        let backend = begin(&m, &state);
        assert_eq!(m.backlight.get(), Some(1000));
        finish(&m, &state, &backend).unwrap();
        assert_eq!(m.backlight.get(), Some(1000));
        cleanup(&state);
    }

    #[test]
    fn a_break_that_never_ended_is_restored_from_the_state_file() {
        let state = state_file("crash");
        let m = Mock::laptop(4800, 9600);
        let _ = begin(&m, &state);
        assert_eq!(m.backlight.get(), Some(2880));
        // The shell dies here: nothing calls finish. The next login finds the file.
        let after_login = Mock { backlight: Cell::new(m.backlight.get()), ..Mock::laptop(0, 9600) };
        assert!(recover(&after_login, &state));
        assert_eq!(after_login.backlight.get(), Some(4800));
        assert!(!state.exists());
        // Nothing pending any more.
        assert!(!recover(&after_login, &state));
        assert_eq!(after_login.calls().iter().filter(|c| c.contains(" set ")).count(), 1);
        cleanup(&state);
    }

    #[test]
    fn a_failed_restore_keeps_the_file_for_the_next_start() {
        let state = state_file("keep");
        let m = Mock::laptop(4800, 9600);
        let backend = begin(&m, &state);
        m.deny_set.set(true);
        assert!(finish(&m, &state, &backend).is_err());
        assert!(state.exists());
        m.deny_set.set(false);
        assert!(recover(&m, &state));
        assert_eq!(m.backlight.get(), Some(4800));
        cleanup(&state);
    }

    #[test]
    fn an_unreadable_state_file_is_dropped() {
        let state = state_file("junk");
        std::fs::create_dir_all(state.parent().unwrap()).unwrap();
        std::fs::write(&state, "{ \"backend\": \"backlight\", \"device\": \"--evil\", \"saved\": 1, \"max\": 2 }").unwrap();
        let m = Mock::laptop(5, 10);
        assert!(!recover(&m, &state));
        assert!(!state.exists());
        assert!(m.calls().is_empty());
        cleanup(&state);
    }

    #[test]
    fn the_way_to_dim_falls_back_in_order() {
        // A backlight wins over a DDC monitor.
        let both = Mock::laptop(50, 100);
        both.ddc.set(Some(40));
        assert!(matches!(choose(&both), Backend::Backlight { .. }));
        // No backlight (a desktop): the DDC monitor.
        assert_eq!(choose(&Mock::desktop(Some(60))), Backend::Ddc { saved: 60, max: 100 });
        // Neither: the overlay.
        assert_eq!(choose(&Mock::desktop(None)), Backend::Overlay);
    }

    #[test]
    fn a_monitor_that_answers_with_nonsense_is_not_a_way() {
        struct Odd;
        impl Runner for Odd {
            fn run(&self, prog: &str, _: &[&str]) -> Result<String, String> {
                match prog {
                    "brightnessctl" => Ok("\n".into()),
                    _ => Ok("Display not found\n".into()),
                }
            }
        }
        assert_eq!(choose(&Odd), Backend::Overlay);
    }

    #[test]
    fn a_ddc_monitor_is_dimmed_and_restored_the_same_way() {
        let state = state_file("ddc");
        let m = Mock::desktop(Some(80));
        let backend = begin(&m, &state);
        assert_eq!(backend, Backend::Ddc { saved: 80, max: 100 });
        assert_eq!(m.ddc.get(), Some(30));
        finish(&m, &state, &backend).unwrap();
        assert_eq!(m.ddc.get(), Some(80));
        assert!(!state.exists());
        cleanup(&state);
    }

    #[test]
    fn a_backlight_that_refuses_hands_over_to_the_next_way() {
        let state = state_file("denied");
        let m = Mock::laptop(50, 100);
        m.deny_set.set(true);
        m.ddc.set(Some(70));
        let backend = begin(&m, &state);
        assert_eq!(backend, Backend::Ddc { saved: 70, max: 100 });
        assert_eq!(m.backlight.get(), Some(50));
        assert_eq!(m.ddc.get(), Some(30));
        finish(&m, &state, &backend).unwrap();
        assert_eq!(m.ddc.get(), Some(70));
        cleanup(&state);
    }

    #[test]
    fn the_overlay_needs_no_state_and_changes_nothing() {
        let state = state_file("overlay");
        let m = Mock::desktop(None);
        assert_eq!(begin(&m, &state), Backend::Overlay);
        assert!(!state.exists());
        assert!(m.calls().iter().all(|c| !c.contains(" set") && !c.contains("setvcp")));
        assert!(finish(&m, &state, &Backend::Overlay).is_ok());
        cleanup(&state);
    }

    #[test]
    fn the_state_file_follows_xdg_state_home() {
        let home = Path::new("/home/u");
        assert_eq!(state_path_in(Some(PathBuf::from("/var/xdg")), home), PathBuf::from("/var/xdg/os/eyerest.json"));
        assert_eq!(state_path_in(None, home), PathBuf::from("/home/u/.local/state/os/eyerest.json"));
        // A relative XDG_STATE_HOME is not valid (the spec says to ignore it).
        assert_eq!(state_path_in(Some(PathBuf::from("rel")), home), PathBuf::from("/home/u/.local/state/os/eyerest.json"));
    }

    #[test]
    fn the_tools_output_is_read_strictly() {
        assert_eq!(parse_backlight("intel_backlight,backlight,4800,50%,9600\n"), Some(("intel_backlight".into(), 4800, 9600)));
        assert_eq!(parse_backlight("tpacpi::kbd_backlight,leds,1,50%,2"), None);
        assert_eq!(parse_backlight("dev,backlight,99,50%,10"), None);
        assert_eq!(parse_vcp("VCP 10 C 60 100\n"), Some((60, 100)));
        assert_eq!(parse_vcp("VCP 12 C 60 100"), None);
        assert_eq!(parse_vcp("Display 1"), None);
    }

    #[test]
    fn the_overlay_fades_in_and_out_and_steps_under_reduce_motion() {
        let ms = Duration::from_millis;
        assert_eq!(overlay_alpha(ms(0), true, 0.0, false), 0.0);
        let mid = overlay_alpha(ms(300), true, 0.0, false);
        assert!(mid > 0.0 && mid < OVERLAY_ALPHA, "{mid}");
        assert_eq!(overlay_alpha(ms(FADE_MS), true, 0.0, false), OVERLAY_ALPHA);
        assert_eq!(overlay_alpha(ms(5000), true, 0.0, false), OVERLAY_ALPHA);
        // Going out starts from where it was.
        assert_eq!(overlay_alpha(ms(0), false, OVERLAY_ALPHA, false), OVERLAY_ALPHA);
        assert_eq!(overlay_alpha(ms(FADE_MS), false, OVERLAY_ALPHA, false), 0.0);
        // Reduce motion: no in-between.
        assert_eq!(overlay_alpha(ms(0), true, 0.0, true), OVERLAY_ALPHA);
        assert_eq!(overlay_alpha(ms(0), false, OVERLAY_ALPHA, true), 0.0);
    }

    #[test]
    fn a_break_is_due_once_per_countdown() {
        let now = 1_000_000;
        assert!(due(Some(now - 1), now, None));
        assert!(due(Some(now), now, None));
        // Still counting, no countdown, already had its break, or long past (the shell was off).
        assert!(!due(Some(now + 5), now, None));
        assert!(!due(None, now, None));
        assert!(!due(Some(now - 1), now, Some(now - 1)));
        assert!(!due(Some(now - 3600), now, None));
        // Start pressed again: a new end, a new break.
        assert!(due(Some(now - 1), now, Some(now - 1500)));
    }

    #[test]
    fn the_countdown_is_read_from_the_tile_state() {
        assert_eq!(end_of(&json!({ "end": 1_700_000_000 })), Some(1_700_000_000));
        assert_eq!(end_of(&json!({ "end": 1_700_000_000.9 })), Some(1_700_000_000));
        assert_eq!(end_of(&json!({ "end": null })), None);
        assert_eq!(end_of(&json!({})), None);
        assert!(is_eye_rest("eye-rest"));
        assert!(is_eye_rest("eye-rest-2"));
        assert!(!is_eye_rest("eye-rest-x"));
        assert!(!is_eye_rest("timer"));
    }
}
