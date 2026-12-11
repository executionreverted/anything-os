//! The capture picker: `os-ctl shot|rec|ask` sends `/capture <shot|rec|ask> <region|window|full>` and
//! the shell picks and saves (os-ctl records). Screenshots and "ask about the screen" freeze the focused
//! monitor first (grim to `$XDG_RUNTIME_DIR/os/grab.png`): the picker shows that still, so what you see
//! is what you get, and the take crops it; a recording picks over the live screen.
//!
//! The picker is a full-screen layer (`os-grab`, Overlay, exclusive keyboard; inside the single dev
//! window without layer-shell): the desk dimmed with the scrim, the selection cut out of it with a crisp
//! 1 px action edge, corner ticks and a size readout in device pixels. Three modes: REGION (drag; the
//! edges snap to windows and the screen within 8 px; a click on a window takes its rect; drag inside a
//! selection to move it, arrows nudge, Shift+arrows by 10, Ctrl+arrows resize), WINDOW (hover lights
//! a window, a click takes it) and SCREEN (the whole monitor). Enter or a double click takes, Esc or a
//! right click cancels, 1 2 3 switch modes, Tab switches SHOT and VIDEO, A cycles the recording's audio
//! (off, microphone, system). Shift+Print (full) and Super+Print (window) take at once, no picker.
//!
//! A screenshot lands in ~/Pictures/Screenshots as `Screenshot_YYYY-MM-DD_HH-MM-SS[_app].png` (a free
//! name, never over a file) and goes to the clipboard; one taken in the picker then opens in os-snap
//! to annotate, one taken at once (Shift+Print, Super+Print) shows its card in the Island (capture.rs); an
//! ask goes to ~/.cache/os/ask and into the composer as an image. Nothing here asks for frames: the
//! picker redraws on input only. Nothing is captured while the screen is locked, and a recording pauses
//! when it locks.
use crate::desktop::pixels;
use crate::fx::Fx;
use crate::{i18n, style, Shell};
use gpui::{
    div, img, prelude::*, px, AnyElement, AnyWindowHandle, App, Context, CursorStyle, Entity, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, Rgba, StyledImage, Window,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A drag shorter than this on both axes is a click.
const CLICK: f32 = 4.0;
/// Selection edges within this distance of a window's or the screen's edge land on it.
const SNAP: f32 = 8.0;
const BAR_H: f32 = 40.0;
/// The bar floats this far above the dock's band (it never covers the dock).
const BAR_LIFT: f32 = 20.0;
const KEY_H: f32 = 28.0;
/// The picker's surface is gone before a live take or a recording starts.
const SETTLE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Purpose {
    Shot,
    Rec,
    Ask,
}

impl Purpose {
    fn parse(s: &str) -> Option<Purpose> {
        match s {
            "shot" => Some(Purpose::Shot),
            "rec" => Some(Purpose::Rec),
            "ask" => Some(Purpose::Ask),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Region,
    Window,
    Screen,
}

impl Mode {
    fn parse(s: &str) -> Option<Mode> {
        match s {
            "region" => Some(Mode::Region),
            "window" => Some(Mode::Window),
            "full" | "screen" => Some(Mode::Screen),
            _ => None,
        }
    }
}

/// The recording's sound: none, the default microphone, or what the computer plays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Audio {
    Off,
    Mic,
    System,
}

impl Audio {
    fn next(self) -> Audio {
        match self {
            Audio::Off => Audio::Mic,
            Audio::Mic => Audio::System,
            Audio::System => Audio::Off,
        }
    }

    /// `os-ctl rec start --audio <key>`.
    fn key(self) -> &'static str {
        match self {
            Audio::Off => "off",
            Audio::Mic => "mic",
            Audio::System => "system",
        }
    }

    fn label(self) -> &'static str {
        i18n::t(match self {
            Audio::Off => "grab_audio_off",
            Audio::Mic => "grab_audio_mic",
            Audio::System => "grab_audio_system",
        })
    }
}

/// A rect in logical px.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    /// The rect two corners span, either way round.
    pub fn span(a: (f32, f32), b: (f32, f32)) -> Rect {
        Rect::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
    }

    pub fn contains(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h
    }

    /// What lies inside `b`; None when nothing does.
    pub fn clip(&self, b: Rect) -> Option<Rect> {
        let (x0, y0) = (self.x.max(b.x), self.y.max(b.y));
        let (x1, y1) = ((self.x + self.w).min(b.x + b.w), (self.y + self.h).min(b.y + b.h));
        (x1 - x0 >= 1.0 && y1 - y0 >= 1.0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }

    /// Moved by (dx, dy) and kept inside `b` (its size stays).
    pub fn moved_within(&self, dx: f32, dy: f32, b: Rect) -> Rect {
        let x = (self.x + dx).clamp(b.x, (b.x + b.w - self.w).max(b.x));
        let y = (self.y + dy).clamp(b.y, (b.y + b.h - self.h).max(b.y));
        Rect::new(x, y, self.w, self.h)
    }

    /// Grown by (dw, dh) (at least 1 px) and kept inside `b`.
    pub fn resized_within(&self, dw: f32, dh: f32, b: Rect) -> Rect {
        let w = (self.w + dw).clamp(1.0, b.x + b.w - self.x);
        let h = (self.h + dh).clamp(1.0, b.y + b.h - self.y);
        Rect::new(self.x, self.y, w, h)
    }

    /// The device pixels it covers in an image `scale` times its logical size, inside (iw, ih):
    /// x, y, width, height. None when nothing is left.
    pub fn pixels(&self, scale: f32, iw: u32, ih: u32) -> Option<(u32, u32, u32, u32)> {
        let x0 = (self.x * scale).round().clamp(0.0, iw as f32) as u32;
        let y0 = (self.y * scale).round().clamp(0.0, ih as f32) as u32;
        let x1 = ((self.x + self.w) * scale).round().clamp(0.0, iw as f32) as u32;
        let y1 = ((self.y + self.h) * scale).round().clamp(0.0, ih as f32) as u32;
        (x1 > x0 && y1 > y0).then(|| (x0, y0, x1 - x0, y1 - y0))
    }

    /// grim's and wf-recorder's geometry, "X,Y WxH", with `origin` added (layout coordinates).
    pub fn geometry(&self, origin: (f32, f32)) -> String {
        format!("{},{} {}x{}", (origin.0 + self.x).round() as i64, (origin.1 + self.y).round() as i64, self.w.round().max(1.0) as i64, self.h.round().max(1.0) as i64)
    }
}

/// `v`, or the nearest of `edges` within SNAP.
fn snap(v: f32, edges: &[f32]) -> f32 {
    edges.iter().copied().filter(|e| (e - v).abs() <= SNAP).min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs())).unwrap_or(v)
}

/// A window the picker can take: its rect on the overlay and its class.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    pub rect: Rect,
    pub class: String,
}

/// The topmost window under a point (the list is topmost first).
pub(crate) fn window_at(wins: &[Target], p: (f32, f32)) -> Option<usize> {
    wins.iter().position(|w| w.rect.contains(p))
}

/// A file-name tag for an app class: its last dotted part, lower case, letters, digits and dashes.
pub(crate) fn tag_of(class: &str) -> String {
    let last = class.rsplit('.').next().unwrap_or(class);
    let tag: String = last.chars().filter_map(|c| if c.is_ascii_alphanumeric() { Some(c.to_ascii_lowercase()) } else if c == '-' || c == '_' || c == ' ' { Some('-') } else { None }).take(24).collect();
    tag.trim_matches('-').to_string()
}

/// `dir/stem.ext`, else `dir/stem_2.ext`, `_3`… (never a name that is taken).
pub(crate) fn free_name(dir: &Path, stem: &str, ext: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let mut p = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while taken(&p) {
        p = dir.join(format!("{stem}_{n}.{ext}"));
        n += 1;
    }
    p
}

/// A screenshot's stem: `Screenshot_2026-12-04_14-03-22`, with the window's app when it was one.
pub(crate) fn shot_stem(when: chrono::NaiveDateTime, app: Option<&str>) -> String {
    let base = format!("Screenshot_{}", when.format("%Y-%m-%d_%H-%M-%S"));
    match app.map(tag_of).filter(|t| !t.is_empty()) {
        Some(t) => format!("{base}_{t}"),
        None => base,
    }
}

/// Why a capture failed, as `/capture-error` keys (capture.rs says it in the Island).
pub(crate) fn io_reason(e: &std::io::Error) -> &'static str {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::StorageFull | K::QuotaExceeded => "disk_full",
        K::PermissionDenied | K::ReadOnlyFilesystem => "no_folder",
        _ => "shot_failed",
    }
}

fn image_reason(e: &image::ImageError) -> &'static str {
    match e {
        image::ImageError::IoError(io) => io_reason(io),
        _ => "shot_failed",
    }
}

/// An XDG user folder (`xdg-user-dir`, which answers $HOME when it is not set) with a subfolder.
fn user_dir(kind: &str, fallback: &str, sub: &str) -> PathBuf {
    let home = crate::home_dir();
    let out = std::process::Command::new("xdg-user-dir").arg(kind).output().ok().filter(|o| o.status.success());
    let dir = out.map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim())).filter(|d| d.is_absolute() && *d != home).unwrap_or_else(|| home.join(fallback));
    dir.join(sub)
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("os")
}

/// Runs grim; its own message on failure (never the environment).
fn grim(geometry: Option<&str>, out: &Path) -> Result<(), &'static str> {
    let mut c = std::process::Command::new("grim");
    if let Some(g) = geometry {
        c.arg("-g").arg(g);
    }
    let status = c.arg(out).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    match status {
        Ok(s) if s.success() && out.exists() => Ok(()),
        Ok(_) => {
            let _ = std::fs::remove_file(out);
            // grim writes the file itself: a full disk or a folder it cannot write looks the same from here.
            Err(match out.parent().map(std::fs::metadata) {
                Some(Ok(m)) if m.permissions().readonly() => "no_folder",
                _ => "shot_failed",
            })
        }
        Err(_) => Err("no_grim"),
    }
}

/// The frozen screen: the still the picker shows and a take crops.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Frozen {
    pub path: PathBuf,
    /// Its size in device pixels.
    pub size: (u32, u32),
}

/// Where a take's image comes from.
enum Source {
    /// Cropped from the frozen still (device pixels).
    Still(Frozen, (u32, u32, u32, u32)),
    /// grim, now, at this geometry (layout coordinates; None: every output).
    Live(Option<String>),
}

/// Writes a take to a free name in `dir`. Returns the file.
fn save(src: Source, dir: &Path, stem: &str) -> Result<PathBuf, &'static str> {
    std::fs::create_dir_all(dir).map_err(|e| io_reason(&e))?;
    let out = free_name(dir, stem, "png", |p| p.exists());
    match src {
        Source::Live(geo) => grim(geo.as_deref(), &out)?,
        Source::Still(f, (x, y, w, h)) if (x, y, w, h) == (0, 0, f.size.0, f.size.1) => {
            // The whole still: a copy, no re-encode (never over a file that appeared meanwhile).
            let mut to = std::fs::OpenOptions::new().write(true).create_new(true).open(&out).map_err(|e| io_reason(&e))?;
            let copied = std::fs::File::open(&f.path).and_then(|mut from| std::io::copy(&mut from, &mut to));
            if let Err(e) = copied {
                let _ = std::fs::remove_file(&out);
                return Err(io_reason(&e));
            }
        }
        Source::Still(f, (x, y, w, h)) => {
            let img = image::open(&f.path).map_err(|e| image_reason(&e))?;
            let to = std::fs::OpenOptions::new().write(true).create_new(true).open(&out).map_err(|e| io_reason(&e))?;
            let mut w8 = std::io::BufWriter::new(to);
            let written = img.crop_imm(x, y, w, h).write_to(&mut w8, image::ImageFormat::Png).map_err(|e| image_reason(&e));
            let flushed = std::io::Write::flush(&mut w8).map_err(|e| io_reason(&e));
            if let Err(e) = written.and(flushed) {
                let _ = std::fs::remove_file(&out);
                return Err(e);
            }
        }
    }
    Ok(out)
}

/// What a take is for, with what it needs after the save.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Use {
    Shot,
    Ask,
}

/// Where the picker is drawn: its own layer surface, or inside the single dev window.
#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Closed,
    Opening,
    Open(AnyWindowHandle),
    Inline,
}

/// A drag on the overlay: a new selection from a corner, or the selection moved.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Drag {
    New((f32, f32)),
    Move { from: (f32, f32), start: Rect },
}

pub(crate) struct Grab {
    /// The picker is up.
    pub open: bool,
    /// `/capture` asked (handled on the next tick, which can open windows and start work).
    requested: Option<(Purpose, Mode)>,
    purpose: Purpose,
    mode: Mode,
    /// Kept for the session (the next recording starts with the last choice).
    audio: Audio,
    /// The monitor the picker covers, in layout coordinates (the overlay's points are relative to it).
    monitor: Rect,
    frozen: Option<Frozen>,
    /// Windows on the monitor's workspace, topmost first, in overlay coordinates.
    wins: Vec<Target>,
    sel: Option<Rect>,
    /// The selection is a window's (its class names the file).
    sel_app: Option<String>,
    drag: Option<Drag>,
    pointer: Option<(f32, f32)>,
    hover: Option<usize>,
    surface: Surface,
    /// A freeze or a save runs: another request waits for it.
    busy: bool,
    /// The recording was paused because the screen locked.
    paused_for_lock: bool,
}

impl Grab {
    pub fn new() -> Self {
        Grab {
            open: false,
            requested: None,
            purpose: Purpose::Shot,
            mode: Mode::Region,
            audio: Audio::Off,
            monitor: Rect::default(),
            frozen: None,
            wins: Vec::new(),
            sel: None,
            sel_app: None,
            drag: None,
            pointer: None,
            hover: None,
            surface: Surface::Closed,
            busy: false,
            paused_for_lock: false,
        }
    }

    fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.monitor.w, self.monitor.h)
    }

    /// Device pixels per logical px (the still's width over the monitor's).
    fn scale(&self) -> f32 {
        match &self.frozen {
            Some(f) if self.monitor.w > 0.0 => f.size.0 as f32 / self.monitor.w,
            _ => 1.0,
        }
    }

    /// The edges a selection snaps to: the screen's and every window's.
    fn edges(&self) -> (Vec<f32>, Vec<f32>) {
        let b = self.bounds();
        let mut xs = vec![b.x, b.x + b.w];
        let mut ys = vec![b.y, b.y + b.h];
        for w in &self.wins {
            xs.extend([w.rect.x, w.rect.x + w.rect.w]);
            ys.extend([w.rect.y, w.rect.y + w.rect.h]);
        }
        (xs, ys)
    }

    /// The rect a drag from `a` to `b` selects, its edges snapped.
    fn drag_rect(&self, a: (f32, f32), b: (f32, f32)) -> Rect {
        let (xs, ys) = self.edges();
        let a = (snap(a.0, &xs), snap(a.1, &ys));
        let b = (snap(b.0, &xs), snap(b.1, &ys));
        Rect::span(a, b).clip(self.bounds()).unwrap_or_default()
    }

    /// What is lit now: the drag, the selection, the hovered window (WINDOW), the screen (SCREEN).
    fn lit(&self) -> Option<Rect> {
        if let (Some(Drag::New(a)), Some(p)) = (self.drag, self.pointer) {
            return Some(self.drag_rect(a, p));
        }
        if self.sel.is_some() {
            return self.sel;
        }
        match self.mode {
            Mode::Window => self.hover.and_then(|i| self.wins.get(i)).map(|w| w.rect),
            Mode::Screen => Some(self.bounds()),
            Mode::Region => None,
        }
    }

    /// What Enter takes: the selection, else the hovered window, else the screen.
    fn take_rect(&self) -> (Rect, Option<String>) {
        if let Some(s) = self.sel {
            return (s, self.sel_app.clone());
        }
        match self.hover.and_then(|i| self.wins.get(i)).filter(|_| self.mode == Mode::Window) {
            Some(w) => (w.rect, Some(w.class.clone())),
            None => (self.bounds(), None),
        }
    }

    /// The pointer went down. True when it takes at once (a double click in the selection).
    fn down(&mut self, p: (f32, f32), clicks: usize) -> bool {
        self.pointer = Some(p);
        if let Some(s) = self.sel.filter(|s| s.contains(p)) {
            if clicks >= 2 {
                return true;
            }
            self.drag = Some(Drag::Move { from: p, start: s });
        } else {
            self.drag = Some(Drag::New(p));
        }
        false
    }

    /// The pointer moved. True when something drawn changed. A drag lasts until the button comes up
    /// (or the next press), whatever the move events say about the button.
    fn moved(&mut self, p: (f32, f32)) -> bool {
        self.pointer = Some(p);
        match self.drag {
            Some(Drag::Move { from, start }) => self.sel = Some(start.moved_within(p.0 - from.0, p.1 - from.1, self.bounds())),
            Some(Drag::New(_)) => {}
            None => self.hover = window_at(&self.wins, p),
        }
        true
    }

    /// The pointer came up. True when it takes (a click in WINDOW or SCREEN mode).
    fn up(&mut self, p: (f32, f32)) -> bool {
        self.pointer = Some(p);
        let Some(Drag::New(a)) = self.drag.take() else { return false };
        let click = (p.0 - a.0).abs() < CLICK && (p.1 - a.1).abs() < CLICK;
        if !click {
            self.sel = Some(self.drag_rect(a, p));
            self.sel_app = None;
            self.mode = Mode::Region;
            return false;
        }
        let under = window_at(&self.wins, p);
        match self.mode {
            Mode::Screen => true,
            Mode::Window => {
                self.hover = under;
                under.is_some()
            }
            // A click on a window selects it; on the bare desk it clears the selection.
            Mode::Region => {
                self.sel = under.map(|i| self.wins[i].rect);
                self.sel_app = under.map(|i| self.wins[i].class.clone());
                false
            }
        }
    }

    /// Arrows: move the selection (Shift: by 10), Ctrl: resize it. True when it changed.
    fn nudge(&mut self, key: &str, shift: bool, ctrl: bool) -> bool {
        let Some(s) = self.sel else { return false };
        let d = if shift { 10.0 } else { 1.0 };
        let (dx, dy) = match key {
            "left" => (-d, 0.0),
            "right" => (d, 0.0),
            "up" => (0.0, -d),
            "down" => (0.0, d),
            _ => return false,
        };
        self.sel = Some(if ctrl { s.resized_within(dx, dy, self.bounds()) } else { s.moved_within(dx, dy, self.bounds()) });
        true
    }

    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.drag = None;
        if mode != Mode::Region {
            self.sel = None;
            self.sel_app = None;
        }
    }
}

/// The picker's surface: it draws the shell's picker and gives it the keyboard.
pub(crate) struct GrabView {
    shell: Entity<Shell>,
    focus: FocusHandle,
}

impl Render for GrabView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.shell.read(cx).grab.open {
            self.shell.update(cx, |shell, _| shell.grab.surface = Surface::Closed);
            window.remove_window();
            return div().into_any_element();
        }
        if !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        let root = self.shell.update(cx, |shell, cx| shell.render_grab(cx));
        div()
            .id("os-grab-surface")
            .size_full()
            .track_focus(&self.focus)
            .font_family(style::sans())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| {
                this.shell.update(cx, |shell, cx| {
                    if shell.grab_key(ev, cx) {
                        cx.notify();
                    }
                });
                cx.stop_propagation();
            }))
            .child(root)
            .into_any_element()
    }
}

/// Opens the picker's layer surface (deferred by the caller: it draws at once, which reads the shell).
fn open_surface(cx: &mut App, shell: Entity<Shell>) {
    #[cfg(target_os = "linux")]
    {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        use gpui::{point, size, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};
        let m = shell.read(cx).grab.monitor;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), size(px(m.w), px(m.h))))),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "os-grab".into(),
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                exclusive_zone: Some(px(-1.0)),
                keyboard_interactivity: KeyboardInteractivity::Exclusive,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let s = shell.clone();
        let opened = cx.open_window(options, move |_, cx| {
            cx.new(|cx| {
                // The shell changing (a take, Esc) redraws the picker, which removes itself once closed.
                cx.observe(&s, |_, _, cx| cx.notify()).detach();
                GrabView { shell: s, focus: cx.focus_handle() }
            })
        });
        shell.update(cx, |shell, _| match opened {
            Ok(handle) => shell.grab.surface = Surface::Open(handle.into()),
            Err(e) => {
                log::warn!("[grab] no surface: {e}");
                shell.grab.surface = Surface::Closed;
                shell.grab.open = false;
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (cx, shell);
    }
}

impl Shell {
    /// `/capture <shot|rec|ask> <region|window|full>`.
    pub(crate) fn capture_command(&mut self, arg: &str) {
        let mut it = arg.split_whitespace();
        match (it.next().and_then(Purpose::parse), Mode::parse(it.next().unwrap_or("region"))) {
            (Some(p), Some(m)) => self.grab.requested = Some((p, m)),
            _ => log::warn!("[grab] bad /capture {arg}"),
        }
    }

    /// The shared ticker: a request from the inbox; the lock closes the picker and pauses a recording.
    /// True when something it shows changed.
    pub(crate) fn sync_grab(&mut self, cx: &mut Context<Self>) -> bool {
        let locked = self.away.presence.locked();
        self.sync_rec_dot(cx);
        let recording = self.capture.recording.is_some_and(|r| r.paused.is_none());
        if locked && recording && !self.grab.paused_for_lock {
            self.grab.paused_for_lock = true;
            if let Err(e) = crate::rules::detach("os-ctl", &["rec", "pause"]) {
                log::warn!("[grab] {e}");
            }
        } else if !locked {
            self.grab.paused_for_lock = false;
        }
        if locked && self.grab.open {
            self.close_grab();
            return true;
        }
        let Some((purpose, mode)) = self.grab.requested.take() else { return false };
        if locked {
            self.capture_error("locked");
            return true;
        }
        if self.grab.open || self.grab.busy {
            return false;
        }
        self.begin_grab(purpose, mode, cx);
        true
    }

    /// Reads the focused monitor and its windows, then takes at once (a full or window screenshot),
    /// freezes and opens the picker (a screenshot or an ask), or opens it over the live screen.
    fn begin_grab(&mut self, purpose: Purpose, mode: Mode, cx: &mut Context<Self>) {
        let view = self.ws.active.view();
        let mon = view.monitors.iter().find(|m| m.focused).or(view.monitors.first()).copied();
        let monitor = match mon {
            Some(m) => Rect::new(m.rect.0, m.rect.1, m.rect.2, m.rect.3),
            None => {
                let s = cx.primary_display().map(|d| d.bounds().size);
                s.map_or(Rect::new(0.0, 0.0, 1920.0, 1080.0), |s| Rect::new(0.0, 0.0, pixels(s.width), pixels(s.height)))
            }
        };
        let mut wins: Vec<&crate::hyprws::Win> = view.windows.iter().filter(|w| mon.map_or(true, |m| w.ws == m.active_ws)).collect();
        wins.sort_by_key(|w| w.focus);
        let b = Rect::new(0.0, 0.0, monitor.w, monitor.h);
        let targets: Vec<Target> = wins
            .iter()
            .filter_map(|w| Rect::new(w.rect.0 - monitor.x, w.rect.1 - monitor.y, w.rect.2, w.rect.3).clip(b).map(|rect| Target { rect, class: w.class.clone() }))
            .collect();
        let g = &mut self.grab;
        g.purpose = purpose;
        g.mode = mode;
        g.monitor = monitor;
        g.wins = targets;
        g.sel = None;
        g.sel_app = None;
        g.drag = None;
        g.hover = None;
        g.pointer = None;
        g.frozen = None;
        let whole = monitor.geometry((0.0, 0.0));
        let geo = mon.is_some().then_some(whole);
        match (purpose, mode) {
            // Shift+Print: the focused monitor, now.
            (Purpose::Shot, Mode::Screen) => self.run_take(Source::Live(geo), Use::Shot, None, None, false, false, cx),
            // Super+Print: the focused window, now.
            (Purpose::Shot, Mode::Window) => match self.grab.wins.first().cloned() {
                Some(w) => {
                    let geo = w.rect.geometry((monitor.x, monitor.y));
                    self.run_take(Source::Live(Some(geo)), Use::Shot, Some(w.class), None, false, false, cx);
                }
                None => self.capture_error("no_window"),
            },
            (Purpose::Rec, _) => self.open_grab(cx),
            _ => self.freeze_then_open(geo, cx),
        }
    }

    /// grim the monitor to the still, then open the picker over it.
    fn freeze_then_open(&mut self, geo: Option<String>, cx: &mut Context<Self>) {
        self.grab.busy = true;
        let path = runtime_dir().join("grab.png");
        cx.spawn(async move |this, cx| {
            let job = cx.background_executor().spawn(async move {
                std::fs::create_dir_all(path.parent().unwrap_or(Path::new("/"))).map_err(|e| io_reason(&e))?;
                grim(geo.as_deref(), &path)?;
                let size = image::image_dimensions(&path).map_err(|e| image_reason(&e))?;
                Ok::<Frozen, &'static str>(Frozen { path, size })
            });
            let frozen = job.await;
            let _ = this.update(cx, |shell, cx| {
                shell.grab.busy = false;
                match frozen {
                    // The screen locked meanwhile: nothing opens.
                    Ok(f) if shell.away.presence.locked() => {
                        let _ = std::fs::remove_file(&f.path);
                    }
                    Ok(f) => {
                        shell.grab.frozen = Some(f);
                        shell.open_grab(cx);
                    }
                    Err(reason) => shell.capture_error(reason),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_grab(&mut self, cx: &mut Context<Self>) {
        self.grab.open = true;
        self.close_launcher();
        self.desk.menu = None;
        match self.grab.surface {
            Surface::Closed if self.dock_window.is_none() => self.grab.surface = Surface::Inline,
            Surface::Closed => {
                self.grab.surface = Surface::Opening;
                let shell = cx.entity();
                cx.defer(move |cx| open_surface(cx, shell));
            }
            _ => {}
        }
    }

    /// Closes the picker (its surface goes on its next draw) and drops the still.
    fn close_grab(&mut self) {
        let g = &mut self.grab;
        g.open = false;
        g.drag = None;
        if let Some(f) = g.frozen.take() {
            let _ = std::fs::remove_file(f.path);
        }
        if g.surface == Surface::Inline {
            g.surface = Surface::Closed;
        }
    }

    /// Takes what the picker selected.
    fn grab_take(&mut self, cx: &mut Context<Self>) {
        let (rect, app) = self.grab.take_rect();
        let g = &mut self.grab;
        let scale = g.scale();
        let (purpose, origin, frozen) = (g.purpose, (g.monitor.x, g.monitor.y), g.frozen.take());
        self.close_grab();
        self.fx(Fx::MenuSelect, None);
        match purpose {
            Purpose::Rec => {
                let geo = rect.geometry(origin);
                let audio = self.grab.audio.key();
                cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(SETTLE).await;
                    if let Err(e) = crate::rules::detach("os-ctl", &["rec", "start", "--geo", &geo, "--audio", audio]) {
                        log::warn!("[grab] {e}");
                    }
                })
                .detach();
            }
            Purpose::Shot | Purpose::Ask => {
                let use_ = if purpose == Purpose::Ask { Use::Ask } else { Use::Shot };
                // From the still when there is one (the picker showed it), else live once the picker is gone.
                let src = match frozen.as_ref().and_then(|f| rect.pixels(scale, f.size.0, f.size.1).map(|px| (f.clone(), px))) {
                    Some((f, px)) => Source::Still(f, px),
                    None => Source::Live(Some(rect.geometry(origin))),
                };
                // The still is read by the save; it goes after it.
                let settle = matches!(src, Source::Live(_));
                // A shot picked here opens in the editor (os-snap) once saved.
                let edit = use_ == Use::Shot && crate::bar::has("os-snap");
                self.run_take(src, use_, app, frozen.map(|f| f.path), settle, edit, cx);
            }
        }
    }

    /// Saves a take off the UI thread (a live one once the picker is gone), then shows its card (a
    /// screenshot, also copied) or attaches it (an ask). `trash`: the still, removed after the save.
    /// `settle`: a live take from the picker waits for its surface to go. `edit`: a screenshot opens in
    /// os-snap instead of showing its card.
    #[allow(clippy::too_many_arguments)]
    fn run_take(&mut self, src: Source, use_: Use, app: Option<String>, trash: Option<PathBuf>, settle: bool, edit: bool, cx: &mut Context<Self>) {
        self.grab.busy = true;
        cx.spawn(async move |this, cx| {
            if settle {
                cx.background_executor().timer(SETTLE).await;
            }
            let job = cx.background_executor().spawn(async move {
                let now = chrono::Local::now().naive_local();
                let saved = match use_ {
                    Use::Shot => save(src, &user_dir("PICTURES", "Pictures", "Screenshots"), &shot_stem(now, app.as_deref())),
                    Use::Ask => {
                        let dir = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::home_dir().join(".cache")).join("os/ask");
                        save(src, &dir, &format!("region-{}", now.format("%Y%m%d-%H%M%S")))
                    }
                };
                if let Some(t) = trash {
                    let _ = std::fs::remove_file(t);
                }
                saved
            });
            let saved = job.await;
            let _ = this.update(cx, |shell, cx| {
                shell.grab.busy = false;
                match saved {
                    Ok(path) if use_ == Use::Shot => {
                        crate::apps::spawn(&format!("wl-copy --type image/png < {}", crate::capture::quote(&path)));
                        if edit {
                            crate::apps::spawn(&format!("os-snap {}", crate::capture::quote(&path)));
                        } else {
                            shell.captured(&path.to_string_lossy());
                        }
                    }
                    Ok(path) => {
                        // The composer takes the bottom of the screen: a capture card leaves.
                        shell.capture.toast = None;
                        shell.attach(path);
                    }
                    Err(reason) => shell.capture_error(reason),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A key while the picker is up. True when it took the key.
    pub(crate) fn grab_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.grab.open {
            return false;
        }
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        match ks.key.as_str() {
            "escape" => self.close_grab(),
            "enter" => self.grab_take(cx),
            "1" => self.grab.set_mode(Mode::Region),
            "2" => self.grab.set_mode(Mode::Window),
            "3" => self.grab.set_mode(Mode::Screen),
            "tab" => self.grab_switch_purpose(),
            "a" if self.grab.purpose == Purpose::Rec => self.grab.audio = self.grab.audio.next(),
            k @ ("left" | "right" | "up" | "down") => {
                self.grab.nudge(k, m.shift, m.control);
            }
            _ => {}
        }
        true
    }

    /// SHOT and VIDEO trade places (an ask stays an ask). A shot without a still is taken live.
    fn grab_switch_purpose(&mut self) {
        let g = &mut self.grab;
        g.purpose = match g.purpose {
            Purpose::Shot => Purpose::Rec,
            Purpose::Rec => Purpose::Shot,
            Purpose::Ask => Purpose::Ask,
        };
    }

    /// In the single dev window the picker has the keyboard while it is up. True when it took the key.
    pub(crate) fn grab_inline_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        self.grab.surface == Surface::Inline && self.grab_key(ev, cx)
    }

    /// The picker inside the single dev window: the top layer, or nothing.
    pub(crate) fn render_grab_inline(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.grab.surface == Surface::Inline && self.grab.open).then(|| div().absolute().inset_0().child(self.render_grab(cx)).into_any_element())
    }

    /// The picker: the still (or the live screen), the dim with the lit rect cut out, its edge, ticks and
    /// readout, the pointer's guides, and the bar of modes and keys.
    pub(crate) fn render_grab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let g = &self.grab;
        let b = g.bounds();
        let lit = g.lit();
        let scale = g.scale();
        let dim = style::scrim();
        let accent = style::accent();
        let mut layers: Vec<AnyElement> = Vec::new();
        if let Some(f) = &g.frozen {
            layers.push(div().absolute().inset_0().child(img(f.path.clone()).size_full().object_fit(ObjectFit::Fill)).into_any_element());
        }
        let block = |x: f32, y: f32, w: f32, h: f32, c: Rgba| div().absolute().left(px(x)).top(px(y)).w(px(w.max(0.0))).h(px(h.max(0.0))).bg(c).into_any_element();
        match lit {
            Some(r) => {
                layers.push(block(0.0, 0.0, b.w, r.y, dim));
                layers.push(block(0.0, r.y + r.h, b.w, b.h - r.y - r.h, dim));
                layers.push(block(0.0, r.y, r.x, r.h, dim));
                layers.push(block(r.x + r.w, r.y, b.w - r.x - r.w, r.h, dim));
            }
            None => layers.push(block(0.0, 0.0, b.w, b.h, dim)),
        }
        // REGION without a selection: the window under the pointer is outlined (a click takes it).
        let hovered = (g.mode == Mode::Region && g.sel.is_none() && g.drag.is_none()).then(|| g.hover.and_then(|i| g.wins.get(i))).flatten();
        if let Some(w) = hovered {
            let r = w.rect;
            layers.push(div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h)).border_1().border_color(style::ink_alpha(0.55)).into_any_element());
            layers.push(readout(r, b, &self.app_label(&w.class)));
        }
        if let Some(r) = lit {
            layers.push(div().absolute().left(px(r.x - 1.0)).top(px(r.y - 1.0)).w(px(r.w + 2.0)).h(px(r.h + 2.0)).border_1().border_color(accent).into_any_element());
            layers.extend(ticks(r, accent));
            let (w, h) = (r.w * scale, r.h * scale);
            let mut text = format!("{} × {}", w.round() as i64, h.round() as i64);
            if let Some(w) = (g.mode == Mode::Window).then(|| g.hover.and_then(|i| g.wins.get(i))).flatten() {
                text = format!("{} · {text}", self.app_label(&w.class));
            }
            layers.push(readout(r, b, &text));
        }
        // REGION before a drag: guides through the pointer and its position.
        if let (Mode::Region, None, None, Some(p)) = (g.mode, g.sel, g.drag, g.pointer) {
            let guide = Rgba { a: 0.55, ..accent };
            layers.push(block(0.0, p.1.floor(), b.w, 1.0, guide));
            layers.push(block(p.0.floor(), 0.0, 1.0, b.h, guide));
            let label = format!("{} {}", (p.0 * scale).round() as i64, (p.1 * scale).round() as i64);
            layers.push(chip(&label).absolute().left(px((p.0 + 12.0).min(b.w - 90.0))).top(px((p.1 + 12.0).min(b.h - 30.0))).into_any_element());
        }
        layers.push(self.render_grab_bar(b, cx));
        div()
            .id("os-grab")
            .size_full()
            .relative()
            .overflow_hidden()
            .occlude()
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                    if this.grab.down(point(e.position), e.click_count) {
                        this.grab_take(cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _e: &MouseDownEvent, _w, cx| {
                    // A right click clears the selection, then cancels.
                    if this.grab.sel.take().is_none() {
                        this.close_grab();
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                if this.grab.moved(point(e.position)) {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _w, cx| {
                    if this.grab.up(point(e.position)) {
                        this.grab_take(cx);
                    }
                    cx.notify();
                }),
            )
            .children(layers)
            .into_any_element()
    }

    /// The app's name for a window class (the launcher's entry, else the class's last part).
    fn app_label(&self, class: &str) -> String {
        let name = self.island.launcher.app_for_class(class).map_or_else(|| class.rsplit('.').next().unwrap_or(class).to_string(), |e| e.name.clone());
        name
    }

    /// The bar: modes, SHOT / VIDEO, the audio (VIDEO), ESC and the take key.
    fn render_grab_bar(&self, b: Rect, cx: &mut Context<Self>) -> AnyElement {
        let g = &self.grab;
        let mut keys: Vec<AnyElement> = Vec::new();
        for (i, (mode, label)) in [(Mode::Region, "grab_region"), (Mode::Window, "grab_window"), (Mode::Screen, "grab_screen")].into_iter().enumerate() {
            keys.push(
                bar_key(("grab-mode", i), i18n::t(label), Some(&(i + 1).to_string()), g.mode == mode, false)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.grab.set_mode(mode);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        keys.push(seam());
        if g.purpose != Purpose::Ask {
            for (i, (p, label)) in [(Purpose::Shot, "grab_shot"), (Purpose::Rec, "grab_video")].into_iter().enumerate() {
                keys.push(
                    bar_key(("grab-purpose", i), i18n::t(label), (i == 0).then_some("TAB"), g.purpose == p, false)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                if this.grab.purpose != p {
                                    this.grab_switch_purpose();
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                );
            }
            if g.purpose == Purpose::Rec {
                keys.push(
                    bar_key("grab-audio", &i18n::tf("grab_audio", g.audio.label()), Some("A"), false, false)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _e, _w, cx| {
                                this.grab.audio = this.grab.audio.next();
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                );
            }
            keys.push(seam());
        }
        keys.push(
            bar_key("grab-cancel", i18n::t("grab_cancel"), Some("ESC"), false, false)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.close_grab();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );
        let take = match g.purpose {
            Purpose::Shot => "grab_take_shot",
            Purpose::Rec => "grab_take_rec",
            Purpose::Ask => "grab_take_ask",
        };
        keys.push(
            bar_key("grab-take", i18n::t(take), Some("ENTER"), false, true)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.grab_take(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );
        div()
            .absolute()
            .left(px(0.0))
            .top(px(bar_top(b)))
            .w(px(b.w))
            .flex()
            .justify_center()
            .child(
                div()
                    .id("grab-bar")
                    .h(px(BAR_H))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .rounded(px(style::RADIUS_PANEL))
                    .bg(style::card())
                    .border_1()
                    .border_color(style::edge())
                    .cursor(CursorStyle::Arrow)
                    // Presses on the bar never start a selection.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(keys),
            )
            .into_any_element()
    }
}

/// The bar's top edge: above the dock's band.
fn bar_top(b: Rect) -> f32 {
    b.h - crate::dockscale::zone_now() - BAR_LIFT - BAR_H
}

fn point(p: gpui::Point<gpui::Pixels>) -> (f32, f32) {
    (pixels(p.x), pixels(p.y))
}

/// A mono label on a small plate.
fn chip(text: &str) -> gpui::Div {
    div()
        .px(px(6.0))
        .py(px(3.0))
        .rounded(px(style::RADIUS_KEY))
        .bg(style::card())
        .border_1()
        .border_color(style::edge())
        .font_family(style::mono())
        .text_size(px(10.0))
        .text_color(style::text())
        .whitespace_nowrap()
        .child(text.to_string())
}

/// The readout under the rect's left edge (over it when there is no room below, inside when neither).
fn readout(r: Rect, b: Rect, text: &str) -> AnyElement {
    let h = 20.0;
    let y = if r.y + r.h + 6.0 + h <= bar_top(b) - 8.0 {
        r.y + r.h + 6.0
    } else if r.y - 6.0 - h >= 0.0 {
        r.y - 6.0 - h
    } else {
        r.y + 6.0
    };
    chip(text).absolute().left(px(r.x.clamp(0.0, (b.w - 160.0).max(0.0)))).top(px(y)).into_any_element()
}

/// Crop marks: an L of 2 px at each corner, on the edge.
fn ticks(r: Rect, c: Rgba) -> Vec<AnyElement> {
    let (l, t) = (12.0f32.min(r.w / 2.0 + 1.0), 2.0);
    let (x0, y0, x1, y1) = (r.x - 1.0, r.y - 1.0, r.x + r.w + 1.0, r.y + r.h + 1.0);
    let bar = |x: f32, y: f32, w: f32, h: f32| div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(c).into_any_element();
    vec![
        bar(x0, y0, l, t),
        bar(x0, y0, t, l),
        bar(x1 - l, y0, l, t),
        bar(x1 - t, y0, t, l),
        bar(x0, y1 - t, l, t),
        bar(x0, y1 - l, t, l),
        bar(x1 - l, y1 - t, l, t),
        bar(x1 - t, y1 - l, t, l),
    ]
}

/// A thin upright seam between groups of keys.
fn seam() -> AnyElement {
    div().w(px(1.0)).h(px(18.0)).mx(px(4.0)).bg(style::edge()).into_any_element()
}

/// A key of the bar: a mono label and its keycap hint. `on`: the chosen mode; `primary`: the take key.
fn bar_key(id: impl Into<gpui::ElementId>, label: &str, hint: Option<&str>, on: bool, primary: bool) -> gpui::Stateful<gpui::Div> {
    let (bg, ink, hint_ink) = if primary {
        (style::accent(), style::accent_ink(), style::accent_ink())
    } else if on {
        (style::text(), style::bg(), style::bg())
    } else {
        (style::key(), style::text(), style::faint())
    };
    let mut key = div()
        .id(id)
        .h(px(KEY_H))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .rounded(px(style::RADIUS_KEY))
        .bg(bg)
        .cursor_pointer()
        .font_family(style::mono())
        .text_size(px(10.0))
        .text_color(ink)
        .child(label.to_string());
    if !on && !primary {
        key = key.hover(|s| s.bg(style::key_hover()));
    }
    if let Some(h) = hint {
        key = key.child(div().text_size(px(9.0)).text_color(Rgba { a: 0.7, ..hint_ink }).child(h.to_string()));
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wins() -> Vec<Target> {
        vec![
            Target { rect: Rect::new(100.0, 100.0, 400.0, 300.0), class: "org.mozilla.firefox".into() },
            Target { rect: Rect::new(0.0, 0.0, 960.0, 1080.0), class: "os-terminal".into() },
        ]
    }

    fn grab() -> Grab {
        let mut g = Grab::new();
        g.monitor = Rect::new(1920.0, 0.0, 1920.0, 1080.0);
        g.wins = wins();
        g
    }

    #[test]
    fn rects_span_clip_move_and_scale() {
        assert_eq!(Rect::span((50.0, 80.0), (10.0, 20.0)), Rect::new(10.0, 20.0, 40.0, 60.0));
        let b = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(Rect::new(-10.0, 90.0, 30.0, 30.0).clip(b), Some(Rect::new(0.0, 90.0, 20.0, 10.0)));
        assert_eq!(Rect::new(200.0, 0.0, 10.0, 10.0).clip(b), None);
        assert_eq!(Rect::new(80.0, 80.0, 30.0, 30.0).moved_within(50.0, -200.0, b), Rect::new(70.0, 0.0, 30.0, 30.0));
        assert_eq!(Rect::new(80.0, 80.0, 10.0, 10.0).resized_within(50.0, -50.0, b), Rect::new(80.0, 80.0, 20.0, 1.0));
        // A 1.5 scale monitor: logical px to device px, clamped to the still.
        assert_eq!(Rect::new(10.0, 10.0, 100.0, 50.0).pixels(1.5, 2880, 1620), Some((15, 15, 150, 75)));
        assert_eq!(Rect::new(1900.0, 0.0, 100.0, 10.0).pixels(1.5, 2880, 1620), Some((2850, 0, 30, 15)));
        assert_eq!(Rect::new(3000.0, 0.0, 10.0, 10.0).pixels(1.0, 1920, 1080), None);
        // The second monitor's origin goes into grim's geometry.
        assert_eq!(Rect::new(10.4, 20.0, 300.0, 200.6).geometry((1920.0, 0.0)), "1930,20 300x201");
    }

    #[test]
    fn edges_snap_within_eight_px() {
        assert_eq!(snap(105.0, &[0.0, 100.0, 500.0]), 100.0);
        assert_eq!(snap(109.0, &[0.0, 100.0, 500.0]), 109.0);
        let g = grab();
        // A drag that starts near the firefox window's corner lands on it; the far corner is left alone.
        assert_eq!(g.drag_rect((96.0, 104.0), (700.0, 650.0)), Rect::new(100.0, 100.0, 600.0, 550.0));
        // Past the screen: clipped to it.
        assert_eq!(g.drag_rect((1900.0, 1000.0), (2500.0, 1500.0)), Rect::new(1900.0, 1000.0, 20.0, 80.0));
    }

    #[test]
    fn topmost_window_under_the_pointer() {
        let w = wins();
        assert_eq!(window_at(&w, (150.0, 150.0)), Some(0));
        assert_eq!(window_at(&w, (700.0, 900.0)), Some(1));
        assert_eq!(window_at(&w, (1500.0, 900.0)), None);
    }

    #[test]
    fn region_drag_click_and_move() {
        let mut g = grab();
        // A click on a window selects its rect (and names the file after it).
        g.down((200.0, 200.0), 1);
        assert!(!g.up((201.0, 201.0)));
        assert_eq!(g.sel, Some(Rect::new(100.0, 100.0, 400.0, 300.0)));
        assert_eq!(g.sel_app.as_deref(), Some("org.mozilla.firefox"));
        // A drag inside the selection moves it; it stays on the screen.
        g.down((200.0, 200.0), 1);
        g.moved((150.0, 150.0));
        assert!(!g.up((150.0, 150.0)));
        assert_eq!(g.sel, Some(Rect::new(50.0, 50.0, 400.0, 300.0)));
        // A double click inside takes it.
        assert!(g.down((60.0, 60.0), 2));
        // A drag elsewhere is a new selection with no app.
        g.down((1000.0, 600.0), 1);
        g.moved((1200.0, 700.0));
        assert_eq!(g.lit(), Some(Rect::new(1000.0, 600.0, 200.0, 100.0)));
        g.up((1200.0, 700.0));
        assert_eq!(g.sel, Some(Rect::new(1000.0, 600.0, 200.0, 100.0)));
        assert_eq!(g.sel_app, None);
        assert_eq!(g.take_rect(), (Rect::new(1000.0, 600.0, 200.0, 100.0), None));
        // A click on the bare desk clears it; Enter then takes the whole screen.
        g.down((1500.0, 900.0), 1);
        g.up((1500.0, 900.0));
        assert_eq!(g.sel, None);
        assert_eq!(g.take_rect().0, Rect::new(0.0, 0.0, 1920.0, 1080.0));
    }

    #[test]
    fn window_and_screen_modes_take_on_click() {
        let mut g = grab();
        g.set_mode(Mode::Window);
        g.moved((150.0, 150.0));
        assert_eq!(g.lit(), Some(Rect::new(100.0, 100.0, 400.0, 300.0)));
        g.down((150.0, 150.0), 1);
        assert!(g.up((150.0, 150.0)));
        assert_eq!(g.take_rect().1.as_deref(), Some("org.mozilla.firefox"));
        // Nothing under the pointer: no take.
        g.moved((1500.0, 900.0));
        g.down((1500.0, 900.0), 1);
        assert!(!g.up((1500.0, 900.0)));
        g.set_mode(Mode::Screen);
        assert_eq!(g.lit(), Some(Rect::new(0.0, 0.0, 1920.0, 1080.0)));
        g.down((5.0, 5.0), 1);
        assert!(g.up((5.0, 5.0)));
        // A drag in WINDOW mode becomes a region.
        g.set_mode(Mode::Window);
        g.down((10.0, 10.0), 1);
        g.up((300.0, 200.0));
        assert_eq!(g.mode, Mode::Region);
    }

    #[test]
    fn arrows_nudge_and_resize() {
        let mut g = grab();
        assert!(!g.nudge("left", false, false));
        g.sel = Some(Rect::new(10.0, 10.0, 100.0, 100.0));
        assert!(g.nudge("left", true, false));
        assert_eq!(g.sel, Some(Rect::new(0.0, 10.0, 100.0, 100.0)));
        g.nudge("right", false, true);
        assert_eq!(g.sel, Some(Rect::new(0.0, 10.0, 101.0, 100.0)));
    }

    #[test]
    fn names_are_free_and_tagged() {
        let when = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap().and_hms_opt(14, 3, 22).unwrap();
        assert_eq!(shot_stem(when, None), "Screenshot_2026-12-04_14-03-22");
        assert_eq!(shot_stem(when, Some("org.mozilla.firefox")), "Screenshot_2026-12-04_14-03-22_firefox");
        assert_eq!(shot_stem(when, Some("../..")), "Screenshot_2026-12-04_14-03-22");
        assert_eq!(tag_of("My App_2"), "my-app-2");
        let dir = Path::new("/p");
        let taken = |p: &Path| p == Path::new("/p/a.png") || p == Path::new("/p/a_2.png");
        assert_eq!(free_name(dir, "a", "png", taken), PathBuf::from("/p/a_3.png"));
        assert_eq!(free_name(dir, "b", "png", taken), PathBuf::from("/p/b.png"));
    }

    #[test]
    fn io_errors_name_their_reason() {
        use std::io::{Error, ErrorKind};
        assert_eq!(io_reason(&Error::from(ErrorKind::StorageFull)), "disk_full");
        assert_eq!(io_reason(&Error::from(ErrorKind::PermissionDenied)), "no_folder");
        assert_eq!(io_reason(&Error::from(ErrorKind::Other)), "shot_failed");
    }

    #[test]
    fn crop_and_whole_copy_save_free_names() {
        let dir = std::env::temp_dir().join(format!("os-grab-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let still = dir.join("still.png");
        image::RgbaImage::from_pixel(40, 20, image::Rgba([10, 20, 30, 255])).save(&still).unwrap();
        let f = Frozen { path: still.clone(), size: (40, 20) };
        let a = save(Source::Still(f.clone(), (5, 5, 10, 8)), &dir, "shot").unwrap();
        assert_eq!(image::image_dimensions(&a).unwrap(), (10, 8));
        let b = save(Source::Still(f, (0, 0, 40, 20)), &dir, "shot").unwrap();
        assert_eq!(b, dir.join("shot_2.png"));
        assert_eq!(std::fs::read(&b).unwrap(), std::fs::read(&still).unwrap());
        for p in [a, b, still] {
            std::fs::remove_file(p).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
    }
}
