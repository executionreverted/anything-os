//! os-view: the OS image viewer. os-files' quick look grown into its own window: it opens a picture
//! (or a folder's first) and steps through the folder in os-files' order, zooms (fit, 1:1, the wheel,
//! a pinch), pans by dragging, turns in quarter steps, shows an info line (size, format, the EXIF
//! basics), moves a picture to the trash (Ctrl+Z puts it back), makes it the backdrop photo and hands
//! it to the agent with a question. It shares os-files' file code by path: fsops (names, order),
//! trash (the freedesktop trash) and picture (which formats; quick look uses the same list).
//!
//! Keys: ← → (also Page Up/Down, Space/Backspace) step, Home/End first/last, + − zoom, 0 fit,
//! 1 actual size, R / Shift+R turn, I info, Delete trash, Ctrl+Z undo, W wallpaper, A ask the
//! agent, O open, F fullscreen, Esc/Q close.
#[path = "../../os-files/src/fsops.rs"]
#[allow(dead_code)]
mod fsops;
#[path = "../../os-files/src/picture.rs"]
#[allow(dead_code)]
mod picture;
#[path = "../../os-files/src/trash.rs"]
#[allow(dead_code)]
mod trash;

mod camera;
mod decode;
mod i18n;
mod info;
mod nav;
#[cfg(test)]
mod shot;

/// Does os-snap decode this picture (so "Edit" can open it there)?
fn editable(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| ["png", "jpg", "jpeg", "webp"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// `os-snap FILE`: the annotation editor on this picture; it saves `<name>_edited.png` beside it.
fn edit_argv(path: &std::path::Path) -> (&'static str, Vec<std::ffi::OsString>) {
    ("os-snap", vec![path.as_os_str().to_owned()])
}

/// trash.rs moves with os-files' `jobs::move_path`; a trash is always on the picture's own
/// filesystem (trash.rs picks it), so a rename is all os-view needs.
mod jobs {
    pub fn move_path(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        std::fs::rename(from, to)
    }
}

use camera::{Camera, Size};
use gpui::{
    div, img, prelude::*, px, App, Bounds, Context, Entity, ExternalPaths, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, PathPromptOptions,
    PinchEvent, RenderImage, ScrollDelta, ScrollEvent, SharedString, StyledImage, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use i18n::t;
use os_ui::icons::{icon, tip_keys, Icon};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::{chrome, dotmatrix, style};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const HEADER_H: f32 = 48.0;
const STATUS_H: f32 = 30.0;
const PAD: f32 = 12.0;

fn label(text: impl Into<SharedString>, color: gpui::Rgba) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

/// The picture on screen.
struct Shown {
    image: Arc<RenderImage>,
    /// Upright size in image pixels, before the quarter turns.
    dims: (u32, u32),
    format: String,
    bytes: u64,
    shot: info::Shot,
}

struct Status {
    text: String,
    bad: bool,
    token: u64,
}

struct Viewer {
    focus: FocusHandle,
    list: Vec<PathBuf>,
    at: usize,
    shown: Option<Shown>,
    loading: bool,
    error: Option<String>,
    cam: Camera,
    quarters: i32,
    info: bool,
    drag: Option<(f32, f32)>,
    status: Option<Status>,
    status_token: u64,
    /// The last picture moved to the trash, and where it stood in the list.
    undo: Option<(trash::Trashed, usize)>,
    ask: Entity<TextInput>,
    asking: bool,
    /// Bumped per load, so a slow decode of a picture already left behind is dropped.
    generation: u64,
    /// Images replaced since the last frame; their textures are freed at the next render.
    stale: Vec<Arc<RenderImage>>,
    title: String,
}

/// Writes one setting into ~/.config/os/settings.json, keeping the rest (the backdrop re-reads it).
fn set_setting(key: &str, value: serde_json::Value) -> std::io::Result<()> {
    let path = fsops::home().join(".config/os/settings.json");
    let mut v = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).filter(|v| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
    v[key] = value;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.os-view");
    std::fs::write(&tmp, serde_json::to_string_pretty(&v).unwrap_or_default())?;
    std::fs::rename(&tmp, &path)
}

/// Appends one line to the shell's inbox (os-files' fsops: the shell runs `/attach` and forwards the
/// rest to the agent).
fn agent_lines(path: &Path, question: &str) -> std::io::Result<()> {
    fsops::write_inbox(&format!("/attach {}", path.display()))?;
    fsops::write_inbox(&format!("About \"{}\": {question}", path.display()))
}

impl Viewer {
    fn new(list: Vec<PathBuf>, at: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ask = cx.new(|cx| TextInput::new(cx, t("ph_ask")));
        cx.subscribe_in(&ask, window, |this, _e, ev: &TextInputEvent, window, cx| this.on_ask(ev, window, cx)).detach();
        let mut v = Self {
            focus: cx.focus_handle(),
            list,
            at,
            shown: None,
            loading: false,
            error: None,
            cam: Camera::default(),
            quarters: 0,
            info: true,
            drag: None,
            status: None,
            status_token: 0,
            undo: None,
            ask,
            asking: false,
            generation: 0,
            stale: Vec::new(),
            title: String::new(),
        };
        v.load(cx);
        v
    }

    fn current(&self) -> Option<&PathBuf> {
        self.list.get(self.at)
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.cam = Camera::default();
        self.quarters = 0;
        self.error = None;
        let Some(path) = self.current().cloned() else {
            if let Some(s) = self.shown.take() {
                self.stale.push(s.image);
            }
            self.loading = false;
            cx.notify();
            return;
        };
        self.loading = true;
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let r = cx.background_executor().spawn(async move { decode::decode(&p).map(|d| (d, std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0))) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.generation != generation {
                    return;
                }
                v.loading = false;
                if let Some(s) = v.shown.take() {
                    v.stale.push(s.image);
                }
                match r {
                    Ok((d, bytes)) => {
                        v.shown = Some(Shown { image: Arc::new(RenderImage::new(d.frames)), dims: d.dims, format: d.format, bytes, shot: d.shot });
                    }
                    Err(e) => {
                        log::warn!("[view] {}: {e}", path.display());
                        v.error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open(&mut self, arg: &Path, cx: &mut Context<Self>) {
        let (list, at) = nav::start(arg);
        self.list = list;
        self.at = at;
        self.load(cx);
    }

    fn step(&mut self, delta: i64, cx: &mut Context<Self>) {
        if self.list.len() > 1 {
            self.at = nav::step(self.list.len(), self.at, delta);
            self.load(cx);
        }
    }

    fn go(&mut self, at: usize, cx: &mut Context<Self>) {
        if at < self.list.len() && at != self.at {
            self.at = at;
            self.load(cx);
        }
    }

    /// The picture's size on screen at 1:1, after the turns.
    fn img_size(&self) -> Option<Size> {
        self.shown.as_ref().map(|s| camera::turned((s.dims.0 as f32, s.dims.1 as f32), self.quarters))
    }

    fn stage(window: &Window) -> Size {
        let vp = window.viewport_size();
        (f32::from(vp.width), (f32::from(vp.height) - HEADER_H - STATUS_H).max(1.0))
    }

    fn zoom(&mut self, factor: f32, at: Option<(f32, f32)>, window: &Window, cx: &mut Context<Self>) {
        let Some(img) = self.img_size() else { return };
        let stage = Self::stage(window);
        match at {
            Some(a) => self.cam.zoom_at(factor, a, img, stage),
            None => self.cam.zoom(factor, img, stage),
        }
        cx.notify();
    }

    fn actual(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(img) = self.img_size() {
            self.cam.actual(img, Self::stage(window));
            cx.notify();
        }
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        self.cam.to_fit();
        cx.notify();
    }

    /// Turns the picture a quarter (`dir` 1 clockwise, -1 counter-clockwise) off the UI thread.
    fn turn(&mut self, dir: i32, cx: &mut Context<Self>) {
        let Some(s) = self.shown.as_ref() else { return };
        let image = s.image.clone();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let frames = cx
                .background_executor()
                .spawn(async move {
                    let frames: Vec<image::Frame> = (0..image.frame_count())
                        .filter_map(|i| {
                            let sz = image.size(i);
                            let buf = image::RgbaImage::from_raw(sz.width.0 as u32, sz.height.0 as u32, image.as_bytes(i)?.to_vec())?;
                            Some(image::Frame::from_parts(buf, 0, 0, image.delay(i)))
                        })
                        .collect();
                    decode::turn(&frames, dir)
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.generation != generation || frames.is_empty() {
                    return;
                }
                if let Some(s) = v.shown.as_mut() {
                    let old = std::mem::replace(&mut s.image, Arc::new(RenderImage::new(frames)));
                    v.stale.push(old);
                    v.quarters = (v.quarters + dir).rem_euclid(4);
                    v.cam.to_fit();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_status(&mut self, text: impl Into<String>, bad: bool, cx: &mut Context<Self>) {
        self.status_token += 1;
        let token = self.status_token;
        self.status = Some(Status { text: text.into(), bad, token });
        let ms = if bad { 4500 } else { 2400 };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let _ = this.update(cx, |v, cx| {
                if v.status.as_ref().is_some_and(|s| s.token == token) {
                    v.status = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn trash_current(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.current().cloned() else { return };
        match trash::trash(&path) {
            Ok(t) => {
                self.undo = Some((t, self.at));
                self.list.remove(self.at);
                self.at = nav::after_removal(self.list.len(), self.at).unwrap_or(0);
                self.load(cx);
                self.set_status(t_("trashed"), false, cx);
            }
            Err(e) => self.set_status(e.to_string(), true, cx),
        }
    }

    fn undo_trash(&mut self, cx: &mut Context<Self>) {
        let Some((t, at)) = self.undo.take() else { return };
        match trash::restore(&t) {
            Ok(p) => {
                let at = at.min(self.list.len());
                self.list.insert(at, p);
                self.at = at;
                self.load(cx);
                self.set_status(t_("restored"), false, cx);
            }
            Err(e) => self.set_status(e.to_string(), true, cx),
        }
    }

    fn edit_current(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.current().cloned().filter(|p| editable(p)) else { return };
        let (program, args) = edit_argv(&path);
        if let Err(e) = std::process::Command::new(program).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
            self.set_status(e.to_string(), true, cx);
        }
    }

    fn set_wallpaper(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.current().cloned() else { return };
        match set_setting("backdrop_photo", serde_json::Value::String(path.to_string_lossy().into_owned())) {
            Ok(()) => self.set_status(t_("wallpaper_set"), false, cx),
            Err(e) => self.set_status(e.to_string(), true, cx),
        }
    }

    fn begin_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current().is_none() {
            return;
        }
        self.asking = true;
        self.ask.update(cx, |i, cx| i.clear(window, cx));
        window.focus(&self.ask.focus_handle(cx), cx);
        cx.notify();
    }

    fn on_ask(&mut self, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Submit(text) => {
                self.asking = false;
                window.focus(&self.focus, cx);
                let q = text.trim();
                let q = if q.is_empty() { "What is in this image?" } else { q };
                if let Some(p) = self.current().cloned() {
                    match agent_lines(&p, q) {
                        Ok(()) => self.set_status(t_("sent_agent"), false, cx),
                        Err(e) => self.set_status(e.to_string(), true, cx),
                    }
                }
                cx.notify();
            }
            TextInputEvent::Cancel => {
                self.asking = false;
                window.focus(&self.focus, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    fn prompt_open(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    let _ = this.update(cx, |v, cx| v.open(&p, cx));
                }
            }
        })
        .detach();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let ks = &ev.keystroke;
        let (ctrl, shift) = (ks.modifiers.control, ks.modifiers.shift);
        match ks.key.as_str() {
            "right" | "pagedown" | "space" | "down" => self.step(1, cx),
            "left" | "pageup" | "backspace" | "up" => self.step(-1, cx),
            "home" => self.go(0, cx),
            "end" => self.go(self.list.len().saturating_sub(1), cx),
            "+" | "=" | "kp_add" => self.zoom(camera::STEP, None, window, cx),
            "-" | "kp_subtract" => self.zoom(1.0 / camera::STEP, None, window, cx),
            "0" => self.fit(cx),
            "1" => self.actual(window, cx),
            "r" | "R" => self.turn(if shift { -1 } else { 1 }, cx),
            "i" => {
                self.info = !self.info;
                cx.notify();
            }
            "delete" => self.trash_current(cx),
            "z" if ctrl => self.undo_trash(cx),
            "w" if !ctrl => self.set_wallpaper(cx),
            "a" => self.begin_ask(window, cx),
            "e" if !ctrl => self.edit_current(cx),
            "o" => self.prompt_open(cx),
            "f" | "f11" => window.toggle_fullscreen(),
            "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
            "escape" | "q" => window.remove_window(),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn key(&self, id: &'static str, ic: Icon, tip_key: &'static str, keys: &'static str, enabled: bool, danger: bool) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_none()
            .size(px(30.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.0))
            .group(id)
            .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
            .tooltip(tip_keys(t(tip_key), keys))
            .child(
                icon(ic, 16.0, if enabled { style::muted() } else { style::faint() })
                    // red: DESTRUCTIVE, only while hovered
                    .when(enabled && danger, |i| i.group_hover(id, |s| s.text_color(style::red()))),
            )
    }

    fn render_header(&self, vw: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let has = self.shown.is_some();
        let many = self.list.len() > 1;
        let wide = vw >= 760.0;
        let name = self.current().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // The place in the folder: an icon and a number.
        let place = (!self.list.is_empty()).then(|| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(22.0))
                .px(px(8.0))
                .rounded(px(style::RADIUS))
                .bg(style::key())
                .child(icon(Icon::Image, 12.0, style::muted()))
                .child(label(format!("{}/{}", self.at + 1, self.list.len()), style::muted()).font_features(style::tabular()))
        });
        div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(PAD))
            .flex()
            .items_center()
            .gap(px(4.0))
            .border_b_1()
            .border_color(style::edge())
            .child(self.key("v-prev", Icon::ChevronLeft, "prev", "←", many, false).on_click(cx.listener(|this, _e, _w, cx| this.step(-1, cx))))
            .child(self.key("v-next", Icon::ChevronRight, "next", "→", many, false).on_click(cx.listener(|this, _e, _w, cx| this.step(1, cx))))
            .child(div().ml(px(6.0)).min_w_0().flex_1().flex().items_center().gap(px(10.0)).child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(name)).children(place))
            .when(wide, |d| {
                d.child(self.key("v-zoom-out", Icon::ZoomOut, "zoom_out", "−", has, false).on_click(cx.listener(|this, _e, w, cx| this.zoom(1.0 / camera::STEP, None, w, cx))))
                    .child(self.key("v-zoom-in", Icon::ZoomIn, "zoom_in", "+", has, false).on_click(cx.listener(|this, _e, w, cx| this.zoom(camera::STEP, None, w, cx))))
                    .child(self.key("v-fit", Icon::Fit, "fit", "0", has, false).on_click(cx.listener(|this, _e, _w, cx| this.fit(cx))))
                    .child(self.key("v-actual", Icon::Square, "actual", "1", has, false).on_click(cx.listener(|this, _e, w, cx| this.actual(w, cx))))
                    .child(div().w(px(6.0)))
                    .child(self.key("v-rot-l", Icon::Restore, "rotate_left", "SHIFT R", has, false).on_click(cx.listener(|this, _e, _w, cx| this.turn(-1, cx))))
                    .child(self.key("v-rot-r", Icon::RotateCw, "rotate_right", "R", has, false).on_click(cx.listener(|this, _e, _w, cx| this.turn(1, cx))))
                    .child(div().w(px(6.0)))
            })
            .child(self.key("v-info", Icon::Info, "info", "I", true, false).when(self.info, |d| d.bg(style::key())).on_click(cx.listener(|this, _e, _w, cx| {
                this.info = !this.info;
                cx.notify();
            })))
            .when(wide, |d| d.child(self.key("v-wall", Icon::Wallpaper, "wallpaper", "W", has, false).on_click(cx.listener(|this, _e, _w, cx| this.set_wallpaper(cx)))))
            .child(self.key("v-edit", Icon::Pen, "edit", "E", self.current().is_some_and(|p| editable(p)), false).on_click(cx.listener(|this, _e, _w, cx| this.edit_current(cx))))
            .child(self.key("v-ask", Icon::Sparkles, "ask", "A", has, false).on_click(cx.listener(|this, _e, w, cx| this.begin_ask(w, cx))))
            .child(self.key("v-trash", Icon::Trash, "trash", "DEL", has, true).on_click(cx.listener(|this, _e, _w, cx| this.trash_current(cx))))
            .child(self.key("v-open", Icon::FolderOpen, "open", "O", true, false).on_click(cx.listener(|this, _e, _w, cx| this.prompt_open(cx))))
            .child(div().flex_none().w(px(6.0)))
            .child(chrome::window_controls())
    }

    fn render_stage(&self, stage: Size, cx: &mut Context<Self>) -> impl IntoElement {
        let body: gpui::AnyElement = match (&self.shown, &self.error, self.list.is_empty()) {
            (_, _, true) => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.0))
                .child(dotmatrix::dot_icon(dotmatrix::VIEWER, 5.0, style::muted(), style::dot_off()))
                .child(div().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(t("empty")))
                .child(label(t("empty_hint"), style::faint()))
                .into_any_element(),
            (_, Some(e), _) => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .child(icon(Icon::Alert, 20.0, style::red()))
                .child(div().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(t("cant_open")))
                .child(label(e.clone(), style::faint()))
                .into_any_element(),
            (Some(s), None, false) => {
                let img_size = camera::turned((s.dims.0 as f32, s.dims.1 as f32), self.quarters);
                let (x, y, w, h) = self.cam.rect(img_size, stage);
                img(s.image.clone()).absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).object_fit(ObjectFit::Fill).into_any_element()
            }
            (None, None, false) => div().size_full().flex().items_center().justify_center().child(icon(Icon::Loader, 20.0, style::faint())).into_any_element(),
        };
        div()
            .id("stage")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(style::bg())
            .when(self.drag.is_some(), |d| d.cursor_grabbing())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                if ev.click_count == 2 {
                    if this.cam.fit {
                        let at = (f32::from(ev.position.x), f32::from(ev.position.y) - HEADER_H);
                        if let Some(img) = this.img_size() {
                            let stage = Self::stage(window);
                            let k = 1.0 / this.cam.scale(img, stage);
                            this.cam.zoom_at(k, at, img, stage);
                        }
                    } else {
                        this.cam.to_fit();
                    }
                    cx.notify();
                    return;
                }
                this.drag = Some((f32::from(ev.position.x), f32::from(ev.position.y)));
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                let Some(last) = this.drag else { return };
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
                    cx.notify();
                    return;
                }
                let now = (f32::from(ev.position.x), f32::from(ev.position.y));
                if let Some(img) = this.img_size() {
                    this.cam.pan((now.0 - last.0, now.1 - last.1), img, Self::stage(window));
                }
                this.drag = Some(now);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _e, _w, cx| {
                this.drag = None;
                cx.notify();
            }))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                let notches = match ev.delta {
                    ScrollDelta::Lines(l) => l.y,
                    ScrollDelta::Pixels(p) => f32::from(p.y) / 40.0,
                };
                if notches != 0.0 {
                    let at = (f32::from(ev.position.x), f32::from(ev.position.y) - HEADER_H);
                    this.zoom(camera::STEP.powf(notches.clamp(-4.0, 4.0)), Some(at), window, cx);
                }
            }))
            .on_pinch(cx.listener(|this, ev: &PinchEvent, window, cx| {
                let at = (f32::from(ev.position.x), f32::from(ev.position.y) - HEADER_H);
                this.zoom((1.0 + ev.delta).clamp(0.5, 2.0), Some(at), window, cx);
            }))
            .on_drop(cx.listener(|this, ext: &ExternalPaths, _w, cx| {
                if let Some(p) = ext.paths().first().cloned() {
                    this.open(&p, cx);
                }
            }))
            .child(body)
    }

    fn render_status(&self, stage: Size) -> impl IntoElement {
        let line = self.shown.as_ref().filter(|_| self.info).map(|s| info::line(s.dims, &s.format, &fsops::human_size(s.bytes), &s.shot));
        let zoom = self.img_size().map(|img| format!("{}%", self.cam.percent(img, stage)));
        let status = self.status.as_ref().map(|s| {
            let ink = if s.bad { style::red() } else { style::text() }; // red: NEEDS-YOU (an operation failed)
            div().flex_none().flex().items_center().gap(px(6.0)).child(icon(if s.bad { Icon::Info } else { Icon::Check }, 14.0, ink)).child(label(s.text.clone(), ink))
        });
        div()
            .h(px(STATUS_H))
            .flex_none()
            .px(px(PAD + 4.0))
            .flex()
            .items_center()
            .gap(px(14.0))
            .overflow_hidden()
            .border_t_1()
            .border_color(style::edge())
            .when(self.loading, |d| d.child(icon(Icon::Loader, 14.0, style::faint())))
            .child(div().flex_1().min_w_0().truncate().children(line.map(|l| label(l, style::faint()))))
            .children(status)
            .children(zoom.map(|z| label(z, style::muted()).flex_none().font_features(style::tabular())))
    }

    fn render_ask(&self) -> Option<impl IntoElement> {
        if !self.asking {
            return None;
        }
        let name = self.current().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let g = style::g2(os_ui::look::look().tier, true);
        Some(
            div().absolute().bottom(px(STATUS_H + PAD)).left(px(PAD + 40.0)).right(px(PAD + 40.0)).flex().justify_center().child(
                div()
                    .w_full()
                    .max_w(px(640.0))
                    .min_h(px(48.0))
                    .px(px(14.0))
                    .py(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .rounded(px(style::RADIUS))
                    .bg(g.fill)
                    .border_1()
                    .border_color(g.edge_lit)
                    .child(icon(Icon::Sparkles, 16.0, style::agent()))
                    .child(label(format!("{} {}", t("ask_about"), name), style::muted()).flex_none().max_w(px(200.0)).truncate())
                    .child(div().flex_1().min_w_0().child(self.ask.clone()))
                    .child(label("ENTER", style::faint())),
            ),
        )
    }
}

/// `t` for owned use in status lines.
fn t_(key: &'static str) -> String {
    t(key).to_string()
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for old in self.stale.drain(..) {
            let _ = window.drop_image(old);
        }
        let title = self.current().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Pictures".into());
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let vw = f32::from(window.viewport_size().width);
        let stage = Self::stage(window);
        div()
            .id("os-view")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .child(self.render_header(vw, cx))
            .child(self.render_stage(stage, cx))
            .child(self.render_status(stage))
            .children(self.render_ask())
    }
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("usage: os-view [--class NAME] [FILE | FOLDER]\n  Shows a picture and steps through its folder (default: ~/Pictures).\n  --class sets the Wayland app id (default os-view).");
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().collect();
    let app_id = args.iter().position(|a| a == "--class").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| "os-view".into());
    let target = args
        .iter()
        .skip(1)
        .enumerate()
        .filter(|(i, a)| !a.starts_with("--") && args.get(*i).is_none_or(|prev| prev != "--class"))
        .map(|(_, a)| a.strip_prefix("file://").map(fsops::uri_decode).unwrap_or_else(|| PathBuf::from(a)))
        .next()
        .unwrap_or_else(|| fsops::home().join("Pictures"));
    let (list, at) = nav::start(&target);
    gpui_platform::application().run(move |cx: &mut App| {
        os_ui::look::watch(cx);
        os_ui::input::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1100.0), px(760.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Pictures".into()), ..Default::default() }),
            app_id: Some(app_id.clone()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let (list, at) = (list.clone(), at);
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| Viewer::new(list.clone(), at, window, cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            view
        })
        .expect("could not open the viewer window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}

#[cfg(test)]
mod edit_tests {
    use super::*;

    #[test]
    fn edit_opens_os_snap_on_the_picture() {
        let (prog, args) = edit_argv(std::path::Path::new("/h/Pictures/cat.jpg"));
        assert_eq!(prog, "os-snap");
        assert_eq!(args, vec![std::ffi::OsString::from("/h/Pictures/cat.jpg")]);
    }

    #[test]
    fn only_formats_os_snap_decodes_are_editable() {
        for f in ["a.png", "a.JPG", "a.jpeg", "a.webp"] {
            assert!(editable(std::path::Path::new(f)), "{f}");
        }
        for f in ["a.gif", "a.svg", "a.avif", "a"] {
            assert!(!editable(std::path::Path::new(f)), "{f}");
        }
    }
}
