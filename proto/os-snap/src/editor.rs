//! The editor: a shot with its annotations. Tools draw over it (arrow, box, ellipse, pen, text,
//! highlight, pixelate, numbered steps, crop), read its text (tesseract) or its codes (zbarimg) into
//! the side panel, and hand it on: copy, save, pin on screen, ask the agent.
//!
//! The shot stays as it was taken; the annotations are a list (model.rs) drawn by resvg into an
//! overlay at the view's size, and into the shot itself when it leaves (render.rs), so the screen and
//! the file agree. Undo and redo walk every change, the crop included.
use crate::i18n::t;
use crate::model::{stroke_for, text_size, Doc, History, Ink, Item, Pt, Px, Shape};
use crate::render::{self, Palette};
use crate::ui::{self, key, label, text_key};
use crate::{ocr, paths, qr};
use gpui::{
    div, img, prelude::*, px, Context, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, RenderImage, SharedString, StyledImage, Window,
};
use os_ui::icons::{icon, tip_keys, Icon};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::kit::{self, m, Key};
use os_ui::{chrome, style};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const HEADER_H: f32 = 48.0;
pub const STATUS_H: f32 = 30.0;
/// os-files' body padding: around the rail, the stage and the panel, and between them.
const PAD: f32 = m::BODY_PAD;
const RAIL_W: f32 = m::KEY;
/// The room kept around the shot on the stage.
const MARGIN: f32 = 20.0;
pub const PANEL_W: f32 = 320.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Arrow,
    Rect,
    Ellipse,
    Pen,
    Text,
    Highlight,
    Pixelate,
    Step,
    Crop,
    Ocr,
}

impl Tool {
    pub const ALL: [Tool; 10] = [Tool::Arrow, Tool::Rect, Tool::Ellipse, Tool::Pen, Tool::Text, Tool::Highlight, Tool::Pixelate, Tool::Step, Tool::Crop, Tool::Ocr];

    fn icon(self) -> Icon {
        match self {
            Tool::Arrow => Icon::ArrowTool,
            Tool::Rect => Icon::Square,
            Tool::Ellipse => Icon::Ellipse,
            Tool::Pen => Icon::Pen,
            Tool::Text => Icon::Text,
            Tool::Highlight => Icon::Highlight,
            Tool::Pixelate => Icon::Pixelate,
            Tool::Step => Icon::Steps,
            Tool::Crop => Icon::Crop,
            Tool::Ocr => Icon::Ocr,
        }
    }

    fn tip(self) -> &'static str {
        t(match self {
            Tool::Arrow => "t_arrow",
            Tool::Rect => "t_rect",
            Tool::Ellipse => "t_ellipse",
            Tool::Pen => "t_pen",
            Tool::Text => "t_text",
            Tool::Highlight => "t_highlight",
            Tool::Pixelate => "t_pixelate",
            Tool::Step => "t_step",
            Tool::Crop => "t_crop",
            Tool::Ocr => "t_ocr",
        })
    }

    fn hint(self) -> &'static str {
        t(match self {
            Tool::Arrow => "h_arrow",
            Tool::Rect => "h_rect",
            Tool::Ellipse => "h_ellipse",
            Tool::Pen => "h_pen",
            Tool::Text => "h_text",
            Tool::Highlight => "h_highlight",
            Tool::Pixelate => "h_pixelate",
            Tool::Step => "h_step",
            Tool::Crop => "h_crop",
            Tool::Ocr => "h_ocr",
        })
    }

    /// The tool's key (shown in its tooltip).
    fn keys(self) -> &'static str {
        match self {
            Tool::Arrow => "A",
            Tool::Rect => "R",
            Tool::Ellipse => "E",
            Tool::Pen => "P",
            Tool::Text => "T",
            Tool::Highlight => "H",
            Tool::Pixelate => "B",
            Tool::Step => "N",
            Tool::Crop => "C",
            Tool::Ocr => "O",
        }
    }

    fn from_key(k: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.keys().eq_ignore_ascii_case(k))
    }

}

fn ink_tip(i: Ink) -> &'static str {
    t(match i {
        Ink::Action => "ink_action",
        Ink::Agent => "ink_agent",
        Ink::Alert => "ink_alert",
        Ink::Ink => "ink_ink",
    })
}

fn rgb(c: u32) -> gpui::Rgba {
    gpui::rgb(c)
}

/// Where the visible part of the shot is drawn: its top-left corner (window px) and the scale (window
/// px per image px).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    pub ox: f32,
    pub oy: f32,
    pub s: f32,
    pub src: Px,
}

impl View {
    /// The visible part `src`, fitted (at most 2:1) and centred in the stage rect.
    pub fn fit(stage: (f32, f32, f32, f32), src: Px) -> View {
        let (sx, sy, sw, sh) = stage;
        let (aw, ah) = ((sw - 2.0 * MARGIN).max(1.0), (sh - 2.0 * MARGIN).max(1.0));
        let s = (aw / src.w.max(1) as f32).min(ah / src.h.max(1) as f32).min(2.0);
        View { ox: sx + (sw - src.w as f32 * s) / 2.0, oy: sy + (sh - src.h as f32 * s) / 2.0, s, src }
    }

    pub fn to_image(&self, p: (f32, f32)) -> Pt {
        (self.src.x as f32 + (p.0 - self.ox) / self.s, self.src.y as f32 + (p.1 - self.oy) / self.s)
    }

    pub fn to_screen(&self, p: Pt) -> (f32, f32) {
        (self.ox + (p.0 - self.src.x as f32) * self.s, self.oy + (p.1 - self.src.y as f32) * self.s)
    }

    /// A point kept inside the visible part.
    pub fn clamp(&self, p: Pt) -> Pt {
        (p.0.clamp(self.src.x as f32, self.src.right() as f32), p.1.clamp(self.src.y as f32, self.src.bottom() as f32))
    }
}

pub enum Found<T> {
    Reading,
    Done(T),
    Failed(String),
}

struct Status {
    text: String,
    bad: bool,
    token: u64,
}

/// What a finished shot is for.
#[derive(Clone)]
enum Then {
    Copy,
    Save,
    Pin,
    Ask(String),
}

pub struct Editor {
    pub focus: FocusHandle,
    /// The file it came from (None: a shot not saved anywhere).
    pub path: Option<PathBuf>,
    /// The shot as taken: straight RGBA.
    rgba: Arc<Vec<u8>>,
    pub w: u32,
    pub h: u32,
    /// The shot on screen (with its redactions), and the redactions it was made with.
    base: Option<Arc<RenderImage>>,
    base_for: Option<Vec<Px>>,
    overlay: Option<Arc<RenderImage>>,
    overlay_for: Option<(View, f32)>,
    dirty: bool,
    stale: Vec<Arc<RenderImage>>,
    pub hist: History,
    pub tool: Tool,
    pub ink: Ink,
    width: f32,
    /// A drag's start (image px).
    drag: Option<Pt>,
    pub draft: Option<Item>,
    pub crop_draft: Option<Px>,
    text: Entity<TextInput>,
    text_at: Option<Pt>,
    ask: Entity<TextInput>,
    pub asking: bool,
    pub ocr: Option<Found<()>>,
    ocr_text: Entity<TextInput>,
    pub codes: Option<Found<Vec<qr::Code>>>,
    pub confirm: Option<String>,
    status: Option<Status>,
    status_token: u64,
    view: View,
    /// The doc when it was last saved or copied (closing then needs no second Esc).
    kept: Doc,
    close_armed: bool,
    pal: Palette,
}

impl Editor {
    pub fn new(path: Option<PathBuf>, rgba: Vec<u8>, w: u32, h: u32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("ph_text"));
            i.set_max_rows(6, cx);
            i
        });
        cx.subscribe_in(&text, window, |this, _e, ev: &TextInputEvent, window, cx| this.on_text(ev, window, cx)).detach();
        let ask = cx.new(|cx| TextInput::new(cx, t("ph_ask")));
        cx.subscribe_in(&ask, window, |this, _e, ev: &TextInputEvent, window, cx| this.on_ask(ev, window, cx)).detach();
        let ocr_text = cx.new(|cx| {
            let mut i = TextInput::new(cx, "");
            i.set_max_rows(24, cx);
            i.set_enter_newline(true, cx);
            i.set_text_style(style::sans(), style::size::SMALL + 1.0, 20.0, cx);
            i
        });
        Editor {
            focus: cx.focus_handle(),
            path,
            rgba: Arc::new(rgba),
            w,
            h,
            base: None,
            base_for: None,
            overlay: None,
            overlay_for: None,
            dirty: true,
            stale: Vec::new(),
            hist: History::new(),
            tool: Tool::Arrow,
            ink: Ink::Alert,
            width: stroke_for(w, h),
            drag: None,
            draft: None,
            crop_draft: None,
            text,
            text_at: None,
            ask,
            asking: false,
            ocr: None,
            ocr_text,
            codes: None,
            confirm: None,
            status: None,
            status_token: 0,
            view: View { ox: 0.0, oy: 0.0, s: 1.0, src: Px::full(w, h) },
            kept: Doc::default(),
            close_armed: false,
            pal: Palette::current(),
        }
    }

    fn doc(&self) -> &Doc {
        self.hist.doc()
    }

    fn visible(&self) -> Px {
        self.doc().visible(self.w, self.h)
    }

    // ---- editing ----

    pub fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.commit_text(cx);
        self.tool = tool;
        if tool == Tool::Ocr && self.ocr.is_none() {
            self.read_text(None, cx);
        }
        cx.notify();
    }

    fn set_ink(&mut self, ink: Ink, cx: &mut Context<Self>) {
        self.ink = ink;
        cx.notify();
    }

    fn item(&self, shape: Shape) -> Item {
        Item { shape, ink: self.ink, width: self.width }
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        self.commit_text(cx);
        if self.hist.undo() {
            self.dirty = true;
            cx.notify();
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if self.hist.redo() {
            self.dirty = true;
            cx.notify();
        }
    }

    fn down(&mut self, pos: (f32, f32), window: &mut Window, cx: &mut Context<Self>) {
        self.close_armed = false;
        self.confirm = None;
        let p = self.view.clamp(self.view.to_image(pos));
        let raw = self.view.to_image(pos);
        let inside = self.view.src.w > 0 && raw == p;
        match self.tool {
            Tool::Text => {
                self.commit_text(cx);
                if inside {
                    self.begin_text(p, window, cx);
                }
            }
            Tool::Step => {
                if inside {
                    let n = self.doc().next_step();
                    let item = self.item(Shape::Step { at: p, n });
                    self.hist.push(item);
                    self.dirty = true;
                }
            }
            Tool::Pen => {
                self.drag = Some(p);
                self.draft = Some(self.item(Shape::Pen { points: vec![p] }));
            }
            Tool::Crop | Tool::Ocr => {
                self.drag = Some(p);
                self.crop_draft = None;
            }
            tool => {
                self.drag = Some(p);
                self.draft = Some(self.item(shape_for(tool, p, p)));
            }
        }
        cx.notify();
    }

    fn moved(&mut self, pos: (f32, f32), cx: &mut Context<Self>) {
        let Some(start) = self.drag else { return };
        let p = self.view.clamp(self.view.to_image(pos));
        match self.tool {
            Tool::Crop | Tool::Ocr => self.crop_draft = Px::span(start, p, self.visible(), 1),
            Tool::Pen => {
                let min = 1.5 / self.view.s.max(0.01);
                if let Some(Item { shape: Shape::Pen { points }, .. }) = self.draft.as_mut() {
                    if points.last().is_none_or(|l| (l.0 - p.0).hypot(l.1 - p.1) >= min) {
                        points.push(p);
                    }
                }
            }
            tool => {
                if let Some(d) = self.draft.as_mut() {
                    d.shape = shape_for(tool, start, p);
                }
            }
        }
        self.dirty = true;
        cx.notify();
    }

    fn up(&mut self, pos: (f32, f32), cx: &mut Context<Self>) {
        let Some(start) = self.drag.take() else { return };
        let p = self.view.clamp(self.view.to_image(pos));
        match self.tool {
            Tool::Crop => {
                if let Some(c) = self.doc().crop_to(start, p, self.w, self.h) {
                    self.hist.change(|d| d.crop = Some(c));
                }
            }
            Tool::Ocr => {
                if let Some(r) = Px::span(start, p, self.visible(), 4) {
                    self.read_text(Some(r), cx);
                }
            }
            _ => {
                if let Some(d) = self.draft.take() {
                    self.hist.push(d);
                }
            }
        }
        self.draft = None;
        self.crop_draft = None;
        self.dirty = true;
        cx.notify();
    }

    fn cancel_drag(&mut self, cx: &mut Context<Self>) -> bool {
        if self.drag.take().is_some() {
            self.draft = None;
            self.crop_draft = None;
            self.dirty = true;
            cx.notify();
            return true;
        }
        false
    }

    fn begin_text(&mut self, at: Pt, window: &mut Window, cx: &mut Context<Self>) {
        self.text_at = Some(at);
        let size = (text_size(self.width) * self.view.s).clamp(12.0, 64.0);
        self.text.update(cx, |i, cx| {
            i.clear(window, cx);
            i.set_text_style(style::sans(), size, size * 1.3, cx);
        });
        window.focus(&self.text.focus_handle(cx), cx);
    }

    /// Places the text being typed (if any).
    fn commit_text(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.text_at.take() {
            let text = self.text.read(cx).text().to_string();
            let item = self.item(Shape::Text { at, text });
            self.hist.push(item);
            self.dirty = true;
            cx.notify();
        }
    }

    fn on_text(&mut self, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Submit(_) => {
                self.commit_text(cx);
                window.focus(&self.focus, cx);
            }
            TextInputEvent::Cancel => {
                self.text_at = None;
                window.focus(&self.focus, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    // ---- reading ----

    /// The shot as it is left after redaction and crop (no drawings), as PNG in the runtime folder.
    fn plain_png(&self, region: Option<Px>, name: &str) -> impl FnOnce() -> Result<PathBuf, String> + Send + 'static {
        let (rgba, w, h) = (self.rgba.clone(), self.w, self.h);
        let doc = Doc { items: self.doc().items.iter().filter(|i| matches!(i.shape, Shape::Pixelate { .. })).cloned().collect(), crop: region.or(self.doc().crop) };
        let path = paths::runtime().join(format!("snap-{name}-{}.png", std::process::id()));
        move || {
            let r = doc.visible(w, h);
            let pixels = crate::model::cut(&render::redacted(&rgba, w, h, &doc), w, r);
            let bytes = render::png(r.w, r.h, pixels)?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
            Ok(path)
        }
    }

    pub fn read_text(&mut self, region: Option<Px>, cx: &mut Context<Self>) {
        self.ocr = Some(Found::Reading);
        let make = self.plain_png(region, "ocr");
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let path = make()?;
                    let r = ocr::read(&path, crate::i18n::raw());
                    let _ = std::fs::remove_file(&path);
                    r
                })
                .await;
            let _ = this.update(cx, |e, cx| {
                match r {
                    Ok(text) => {
                        e.ocr_text.update(cx, |i, cx| i.replace_text(text, cx));
                        e.ocr = Some(Found::Done(()));
                    }
                    Err(err) => e.ocr = Some(Found::Failed(err)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows read text in the panel (the offscreen shots).
    #[cfg(test)]
    pub fn show_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.ocr_text.update(cx, |i, cx| i.replace_text(text, cx));
        self.ocr = Some(Found::Done(()));
    }

    pub fn find_codes(&mut self, cx: &mut Context<Self>) {
        self.codes = Some(Found::Reading);
        self.confirm = None;
        let make = self.plain_png(None, "codes");
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let path = make()?;
                    let r = qr::read(&path);
                    let _ = std::fs::remove_file(&path);
                    r
                })
                .await;
            let _ = this.update(cx, |e, cx| {
                e.codes = Some(match r {
                    Ok(c) => Found::Done(c),
                    Err(err) => Found::Failed(err),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- handing on ----

    fn export(&mut self, then: Then, cx: &mut Context<Self>) {
        self.commit_text(cx);
        let (rgba, w, h, doc, pal, src) = (self.rgba.clone(), self.w, self.h, self.doc().clone(), self.pal, self.path.clone());
        let job_then = then.clone();
        let kept = doc.clone();
        cx.spawn(async move |this, cx| {
            let r: Result<Option<PathBuf>, String> = cx
                .background_executor()
                .spawn(async move {
                    let (ow, oh, pixels) = render::flatten(&rgba, w, h, &doc, &pal).ok_or("empty shot")?;
                    let bytes = render::png(ow, oh, pixels)?;
                    let now = chrono::Local::now().naive_local();
                    match job_then {
                        Then::Copy => ui::copy(bytes, "image/png").map(|()| None).map_err(|k| k.to_string()),
                        Then::Save => {
                            let (dir, stem) = paths::edited_target(src.as_deref(), now, &paths::screenshots(), &paths::runtime(), &paths::cache());
                            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                            let out = paths::free_name(&dir, &stem, "png", |p| p.exists());
                            write_new(&out, &bytes)?;
                            Ok(Some(out))
                        }
                        Then::Pin | Then::Ask(_) => {
                            let dir = paths::cache();
                            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                            clean_old(&dir);
                            let kind = if matches!(job_then, Then::Pin) { "pin" } else { "ask" };
                            let out = paths::free_name(&dir, &format!("{kind}-{}", now.format("%Y%m%d-%H%M%S")), "png", |p| p.exists());
                            write_new(&out, &bytes)?;
                            Ok(Some(out))
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |e, cx| {
                match (r, then) {
                    (Ok(_), Then::Copy) => {
                        e.kept = kept;
                        e.set_status(t("copied").to_string(), false, cx);
                    }
                    (Ok(Some(p)), Then::Save) => {
                        e.kept = kept;
                        e.set_status(format!("{} {}", t("saved"), ui::tilde(&p)), false, cx);
                    }
                    (Ok(Some(p)), Then::Pin) => {
                        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("os-snap"));
                        match ui::spawn(&exe.to_string_lossy(), &["--pin".as_ref(), p.as_os_str()]) {
                            Ok(()) => e.set_status(t("pinned").to_string(), false, cx),
                            Err(err) => e.set_status(err.to_string(), true, cx),
                        }
                    }
                    (Ok(Some(p)), Then::Ask(q)) => {
                        let sent = crate::fsops::write_inbox(&format!("/attach {}", p.display())).and_then(|()| crate::fsops::write_inbox(&q));
                        match sent {
                            Ok(()) => e.set_status(t("sent_agent").to_string(), false, cx),
                            Err(err) => e.set_status(err.to_string(), true, cx),
                        }
                    }
                    (Ok(_), _) => {}
                    (Err(err), _) => {
                        let text = if err == "no_wl_copy" { t("no_wl_copy").to_string() } else { err };
                        e.set_status(text, true, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn set_status(&mut self, text: String, bad: bool, cx: &mut Context<Self>) {
        self.status_token += 1;
        let token = self.status_token;
        self.status = Some(Status { text, bad, token });
        let ms = if bad { 4500 } else { 2600 };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let _ = this.update(cx, |e, cx| {
                if e.status.as_ref().is_some_and(|s| s.token == token) {
                    e.status = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn begin_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_text(cx);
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
                let q = if q.is_empty() { t("ask_default").to_string() } else { q.to_string() };
                self.export(Then::Ask(q), cx);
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

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let changed = *self.doc() != self.kept;
        if changed && !self.close_armed {
            self.close_armed = true;
            self.set_status(t("unsaved").to_string(), true, cx);
            return;
        }
        window.remove_window();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let ks = &ev.keystroke;
        let (ctrl, shift) = (ks.modifiers.control || ks.modifiers.platform, ks.modifiers.shift);
        let k = ks.key.as_str();
        match k {
            "z" if ctrl && shift => self.redo(cx),
            "z" if ctrl => self.undo(cx),
            "y" if ctrl => self.redo(cx),
            "c" if ctrl => self.export(Then::Copy, cx),
            "s" if ctrl => self.export(Then::Save, cx),
            "p" if ctrl => self.export(Then::Pin, cx),
            "a" if shift && !ctrl => self.begin_ask(window, cx),
            "q" if !ctrl => self.find_codes(cx),
            "1" | "2" | "3" | "4" => self.set_ink(Ink::ALL[k.parse::<usize>().unwrap_or(1) - 1], cx),
            "escape" => {
                if self.cancel_drag(cx) {
                } else if self.confirm.take().is_some() {
                    cx.notify();
                } else {
                    self.close(window, cx);
                }
            }
            _ if !ctrl => match Tool::from_key(k) {
                Some(tool) => self.set_tool(tool, cx),
                None => return,
            },
            _ => return,
        }
        if k != "escape" {
            self.close_armed = false;
        }
        cx.stop_propagation();
    }

    // ---- drawing ----

    fn stage_rect(&self, window: &Window) -> (f32, f32, f32, f32) {
        let vp = window.viewport_size();
        stage_in(f32::from(vp.width), f32::from(vp.height), self.panel_open())
    }

    pub fn panel_open(&self) -> bool {
        self.ocr.is_some() || self.codes.is_some()
    }
}

/// The stage's inside (x, y, w, h) in a `vw`×`vh` window: the padded body, the rail and its gap on
/// the left, the panel and its gap on the right when open, the sunken stage's 1 px seam all round.
pub fn stage_in(vw: f32, vh: f32, panel_open: bool) -> (f32, f32, f32, f32) {
    let panel = if panel_open { PANEL_W + PAD } else { 0.0 };
    let (x, y) = (PAD + RAIL_W + PAD + 1.0, HEADER_H + PAD + 1.0);
    (x, y, (vw - x - 1.0 - PAD - panel).max(1.0), (vh - y - 1.0 - PAD - STATUS_H).max(1.0))
}

impl Editor {
    /// Brings the shot and the overlay up to date with the doc and the view.
    fn refresh(&mut self, window: &mut Window) {
        let redactions = self.doc().pixelated(self.w, self.h);
        if self.base.is_none() || self.base_for.as_ref() != Some(&redactions) {
            let mut buf = if redactions.is_empty() { self.rgba.to_vec() } else { render::redacted(&self.rgba, self.w, self.h, self.doc()) };
            for p in buf.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            if let Some(img) = image::RgbaImage::from_raw(self.w, self.h, buf) {
                if let Some(old) = self.base.replace(Arc::new(RenderImage::new(vec![image::Frame::new(img)]))) {
                    self.stale.push(old);
                }
            }
            self.base_for = Some(redactions);
        }
        let sf = window.scale_factor();
        if self.dirty || self.overlay_for != Some((self.view, sf)) {
            let crop = self.crop_draft;
            if let Some((ow, oh, buf)) = render::overlay(&self.doc().items, self.draft.as_ref(), crop, self.w, self.h, self.view.src, self.view.s * sf, &self.pal) {
                if let Some(img) = image::RgbaImage::from_raw(ow, oh, buf) {
                    if let Some(old) = self.overlay.replace(Arc::new(RenderImage::new(vec![image::Frame::new(img)]))) {
                        self.stale.push(old);
                    }
                }
            }
            self.overlay_for = Some((self.view, sf));
            self.dirty = false;
        }
    }

    fn render_header(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (can_undo, can_redo) = (self.hist.can_undo(), self.hist.can_redo());
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| t("title").to_string());
        let v = self.visible();
        let dims = if self.doc().crop.is_some() { format!("{} × {} · {} × {}", v.w, v.h, self.w, self.h) } else { format!("{} × {}", v.w, v.h) };
        kit::title_strip(focused)
            .child(kit::doc_name(Icon::Image, name))
            .child(kit::quiet(dims))
            .child(kit::spacer())
            .child(
                kit::cluster()
                    .child(key("undo", Icon::Undo, t("undo"), "CTRL Z", can_undo, false).on_click(cx.listener(|this, _e, _w, cx| this.undo(cx))))
                    .child(key("redo", Icon::Redo, t("redo"), "CTRL SHIFT Z", can_redo, false).on_click(cx.listener(|this, _e, _w, cx| this.redo(cx)))),
            )
            .child(kit::divider())
            .child(
                kit::cluster()
                    .child(key("codes", Icon::QrCode, t("codes"), "Q", true, self.codes.is_some()).on_click(cx.listener(|this, _e, _w, cx| this.find_codes(cx))))
                    .child(Key::new("ask", Icon::Sparkles, t("ask")).keys("SHIFT A").agent().on(self.asking).el().on_click(cx.listener(|this, _e, w, cx| this.begin_ask(w, cx)))),
            )
            .child(kit::divider())
            .child(
                kit::cluster()
                    .child(key("copy", Icon::Copy, t("copy"), "CTRL C", true, false).on_click(cx.listener(|this, _e, _w, cx| this.export(Then::Copy, cx))))
                    .child(key("pin", Icon::Pin, t("pin"), "CTRL P", true, false).on_click(cx.listener(|this, _e, _w, cx| this.export(Then::Pin, cx)))),
            )
            .child(kit::text_key("save", Some(Icon::Save), t("save"), true).tooltip(tip_keys(t("save"), "CTRL S")).on_click(cx.listener(|this, _e, _w, cx| this.export(Then::Save, cx))))
            .child(kit::window_keys())
    }

    /// The tool rail: the tools, then the inks (1-4); loose keys flat on the window like os-files'
    /// sidebar.
    fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tools: Vec<_> = Tool::ALL
            .into_iter()
            .map(|tool| key(SharedString::from(format!("tool-{:?}", tool)), tool.icon(), tool.tip(), tool.keys(), true, self.tool == tool).on_click(cx.listener(move |this, _e, _w, cx| this.set_tool(tool, cx))))
            .collect();
        let inks: Vec<_> = Ink::ALL
            .into_iter()
            .enumerate()
            .map(|(n, ink)| {
                kit::swatch_key(SharedString::from(format!("ink-{n}")), rgb(self.pal.of(ink)), ink_tip(ink), ["1", "2", "3", "4"][n], self.ink == ink)
                    .on_click(cx.listener(move |this, _e, _w, cx| this.set_ink(ink, cx)))
            })
            .collect();
        div()
            .id("rail")
            .w(px(RAIL_W))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(m::KEY_GAP))
            .children(tools)
            .child(div().flex_none().h(px(1.0)).mx(px(6.0)).my(px(6.0)).bg(style::edge()))
            .children(inks)
    }

    fn render_stage(&self, stage: (f32, f32, f32, f32), cx: &mut Context<Self>) -> impl IntoElement {
        let v = self.view;
        let (lx, ly) = (v.ox - stage.0, v.oy - stage.1);
        let (vw, vh) = (v.src.w as f32 * v.s, v.src.h as f32 * v.s);
        let shot = div()
            .absolute()
            .left(px(lx))
            .top(px(ly))
            .w(px(vw))
            .h(px(vh))
            .overflow_hidden()
            .children(self.base.clone().map(|b| {
                img(b).absolute().left(px(-(v.src.x as f32) * v.s)).top(px(-(v.src.y as f32) * v.s)).w(px(self.w as f32 * v.s)).h(px(self.h as f32 * v.s)).object_fit(ObjectFit::Fill)
            }))
            .children(self.overlay.clone().map(|o| img(o).absolute().left(px(0.0)).top(px(0.0)).w(px(vw)).h(px(vh)).object_fit(ObjectFit::Fill)));
        let text_box = self.text_at.map(|at| {
            let (x, y) = v.to_screen(at);
            let ink = rgb(self.pal.of(self.ink));
            div()
                .absolute()
                .left(px(x - stage.0 - 6.0))
                .top(px(y - stage.1 - 4.0))
                .w(px(320.0))
                .px(px(6.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(style::key())
                .border_1()
                .border_color(ink)
                .occlude()
                // A click in the text being typed stays there (the stage would place a new one).
                .on_mouse_down(MouseButton::Left, |_ev, _w, cx| cx.stop_propagation())
                .child(self.text.clone())
        });
        let drawing = !matches!(self.tool, Tool::Text);
        kit::sunken()
            .id("stage")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .when(drawing, |d| d.cursor_crosshair())
            .when(!drawing, |d| d.cursor_text())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                if this.asking {
                    return;
                }
                if this.text_at.is_none() {
                    window.focus(&this.focus, cx);
                }
                this.down((f32::from(ev.position.x), f32::from(ev.position.y)), window, cx);
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| {
                if this.drag.is_none() {
                    return;
                }
                let p = (f32::from(ev.position.x), f32::from(ev.position.y));
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.up(p, cx);
                } else {
                    this.moved(p, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseUpEvent, _w, cx| this.up((f32::from(ev.position.x), f32::from(ev.position.y)), cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseUpEvent, _w, cx| this.up((f32::from(ev.position.x), f32::from(ev.position.y)), cx)))
            .child(shot)
            .children(text_box)
    }

    fn render_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.panel_open() {
            return None;
        }
        let head = |title: &'static str, ic: Icon| div().flex().items_center().gap(px(8.0)).child(icon(ic, 14.0, style::muted())).child(div().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(title));
        let pending = |text: &'static str| div().flex().items_center().gap(px(8.0)).child(icon(Icon::Loader, 14.0, style::faint())).child(label(text, style::faint()));
        let failed = |err: &str| {
            let text = match err {
                "no_tesseract" => t("no_tesseract").to_string(),
                "no_zbar" => t("no_zbar").to_string(),
                e => e.to_string(),
            };
            div().flex().items_center().gap(px(8.0)).child(icon(Icon::Alert, 14.0, style::red())).child(label(text, style::muted()))
        };
        let ocr = self.ocr.as_ref().map(|state| {
            let has_text = !self.ocr_text.read(cx).text().trim().is_empty();
            let body: gpui::AnyElement = match state {
                Found::Reading => pending(t("reading")).into_any_element(),
                Found::Failed(e) => failed(e).into_any_element(),
                Found::Done(()) if !has_text => label(t("no_text"), style::faint()).into_any_element(),
                Found::Done(()) => div().px(px(10.0)).py(px(8.0)).rounded(px(style::RADIUS)).bg(style::key()).child(self.ocr_text.clone()).into_any_element(),
            };
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(head(t("p_text"), Icon::Ocr))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(key("ocr-all", Icon::Fit, t("whole_shot"), "", true, false).on_click(cx.listener(|this, _e, _w, cx| this.read_text(None, cx))))
                                .child(key("ocr-copy", Icon::Copy, t("copy_text"), "", has_text, false).on_click(cx.listener(|this, _e, _w, cx| {
                                    let text = this.ocr_text.read(cx).text().to_string();
                                    match ui::copy(text.into_bytes(), "text/plain;charset=utf-8") {
                                        Ok(()) => this.set_status(t("copied").to_string(), false, cx),
                                        Err(k) => this.set_status(t(k).to_string(), true, cx),
                                    }
                                })))
                                .child(key("ocr-close", Icon::Close, t("close_panel"), "", true, false).on_click(cx.listener(|this, _e, _w, cx| {
                                    this.ocr = None;
                                    if this.tool == Tool::Ocr {
                                        this.tool = Tool::Arrow;
                                    }
                                    cx.notify();
                                }))),
                        ),
                )
                .child(body)
        });
        let codes = self.codes.as_ref().map(|state| {
            let body: gpui::AnyElement = match state {
                Found::Reading => pending(t("reading")).into_any_element(),
                Found::Failed(e) => failed(e).into_any_element(),
                Found::Done(list) if list.is_empty() => label(t("no_codes"), style::faint()).into_any_element(),
                Found::Done(list) => div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(list.iter().enumerate().map(|(i, c)| self.render_code(i, c, cx)))
                    .into_any_element(),
            };
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div().flex().items_center().justify_between().child(head(t("p_codes"), Icon::QrCode)).child(key("codes-close", Icon::Close, t("close_panel"), "", true, false).on_click(cx.listener(|this, _e, _w, cx| {
                        this.codes = None;
                        this.confirm = None;
                        cx.notify();
                    }))),
                )
                .child(body)
        });
        Some(
            kit::side_panel("panel", PANEL_W).p(px(m::SECTION_PAD)).gap(px(20.0))
                .children(ocr)
                .children(codes),
        )
    }

    fn render_code(&self, i: usize, c: &qr::Code, cx: &mut Context<Self>) -> impl IntoElement {
        let data = c.data.clone();
        let link = c.link().map(str::to_string);
        let confirming = link.is_some() && self.confirm == link;
        let copy_data = data.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(style::RADIUS))
            .bg(style::key())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(label(c.kind.clone(), style::faint()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(key(SharedString::from(format!("code-copy-{i}")), Icon::Copy, t("copy"), "", true, false).on_click(cx.listener(move |this, _e, _w, cx| {
                                match ui::copy(copy_data.clone().into_bytes(), "text/plain;charset=utf-8") {
                                    Ok(()) => this.set_status(t("copied").to_string(), false, cx),
                                    Err(k) => this.set_status(t(k).to_string(), true, cx),
                                }
                            })))
                            .children(link.clone().map(|l| {
                                key(SharedString::from(format!("code-open-{i}")), Icon::ExternalLink, t("open_link"), "", true, confirming).on_click(cx.listener(move |this, _e, _w, cx| {
                                    this.confirm = Some(l.clone());
                                    cx.notify();
                                }))
                            })),
                    ),
            )
            .child(div().font_family(style::mono()).text_size(px(style::size::SMALL)).text_color(style::text()).child(data))
            .children(link.filter(|_| confirming).map(|l| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(style::edge())
                    .child(div().font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(style::muted()).child(t("open_confirm")))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(text_key(SharedString::from(format!("code-go-{i}")), t("open"), true).on_click(cx.listener(move |this, _e, _w, cx| {
                                this.confirm = None;
                                if let Err(e) = ui::spawn("xdg-open", &[l.as_ref()]) {
                                    this.set_status(e.to_string(), true, cx);
                                }
                                cx.notify();
                            })))
                            .child(text_key(SharedString::from(format!("code-no-{i}")), t("cancel"), false).on_click(cx.listener(|this, _e, _w, cx| {
                                this.confirm = None;
                                cx.notify();
                            }))),
                    )
            }))
    }

    fn render_status(&self) -> impl IntoElement {
        let status = self.status.as_ref().map(|s| {
            let ink = if s.bad { style::red() } else { style::text() }; // red: NEEDS-YOU (an operation failed)
            div().flex_none().flex().items_center().gap(px(6.0)).child(icon(if s.bad { Icon::Info } else { Icon::Check }, 14.0, ink)).child(label(s.text.clone(), ink))
        });
        kit::status_bar()
            .child(div().flex_1().min_w_0().truncate().child(label(self.tool.hint(), style::faint())))
            .children(status)
    }

    fn render_ask(&self) -> Option<impl IntoElement> {
        if !self.asking {
            return None;
        }
        let g = style::g2(os_ui::look::look().tier, true);
        Some(
            div().absolute().bottom(px(STATUS_H + PAD)).left(px(PAD + 40.0)).right(px(PAD + 40.0)).flex().justify_center().child(
                div()
                    .occlude()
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
                    .child(label(t("ask_about"), style::muted()).flex_none())
                    .child(div().flex_1().min_w_0().child(self.ask.clone()))
                    .child(label("ENTER", style::faint())),
            ),
        )
    }
}

/// The shape a drag from `a` to `b` makes with `tool`.
fn shape_for(tool: Tool, a: Pt, b: Pt) -> Shape {
    match tool {
        Tool::Arrow => Shape::Arrow { from: a, to: b },
        Tool::Ellipse => Shape::Ellipse { a, b },
        Tool::Highlight => Shape::Highlight { a, b },
        Tool::Pixelate => Shape::Pixelate { a, b },
        _ => Shape::Rect { a, b },
    }
}

/// Writes a file that is not there yet.
fn write_new(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| {
        let _ = std::fs::remove_file(path);
        e.to_string()
    })
}

/// Pins and asks older than a week go.
fn clean_old(dir: &std::path::Path) {
    let week = Duration::from_secs(7 * 24 * 3600);
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > week);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for old in self.stale.drain(..) {
            let _ = window.drop_image(old);
        }
        let stage = self.stage_rect(window);
        self.view = View::fit(stage, self.visible());
        self.refresh(window);
        div()
            .id("os-snap")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .child(self.render_header(window.is_window_active(), cx))
            // os-files' body: padded, the rail flat on the window, the stage sunken, the panel raised.
            .child(div().flex_1().min_h_0().p(px(PAD)).flex().gap(px(PAD)).child(self.render_rail(cx)).child(self.render_stage(stage, cx)).children(self.render_panel(cx)))
            .child(self.render_status())
            .children(self.render_ask())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_maps_both_ways() {
        let v = View::fit((0.0, 48.0, 1000.0, 600.0), Px::new(100, 50, 480, 270));
        // 960×560 available: 480×270 fits at 2:1 (the most), centred.
        assert_eq!(v.s, 2.0);
        assert_eq!((v.ox, v.oy), (20.0, 48.0 + 30.0));
        let p = v.to_image((v.ox + 10.0, v.oy + 20.0));
        assert_eq!(p, (105.0, 60.0));
        assert_eq!(v.to_screen(p), (v.ox + 10.0, v.oy + 20.0));
        assert_eq!(v.clamp((0.0, 1000.0)), (100.0, 320.0));
    }

    #[test]
    fn tool_keys_are_unique() {
        let mut keys: Vec<_> = Tool::ALL.iter().map(|t| t.keys()).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), Tool::ALL.len());
        assert_eq!(Tool::from_key("b"), Some(Tool::Pixelate));
        // Q finds codes; it is not a tool.
        assert_eq!(Tool::from_key("q"), None);
    }
}
