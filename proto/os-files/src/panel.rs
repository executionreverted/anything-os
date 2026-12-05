//! Quick look: a right-hand pane that slides in from the window's edge while the view narrows to
//! make room. One shared reveal drives both (MORPH in, TUCK out), so they move as one piece; the
//! content comes in from the right edge, and crossfades (SNAP) when the cursor moves to another
//! item. On Lean the reveal steps a slow frame instead of jumping to the end.
//! The detail (preview text, folder counts, MIME, default app) is built off the UI thread.
use crate::fsops::{self, Entry, Kind};
use crate::highlight::{self, Spans};
use crate::i18n::{items_word, t, tf};
use crate::menu::Act;
use crate::places::Location;
use crate::thumbs;
use crate::ui::{label, GAP, PAD};
use crate::Files;
use gpui::{div, img, prelude::*, px, AnyElement, ClipboardItem, Context, HighlightStyle, MouseButton, ObjectFit, StyledImage, StyledText};
use os_ui::icons::{icon, tip, Icon};
use os_ui::motion::{Animated, Mode, Preset, Spring};
use os_ui::reveal::{paced, Phase, Reveal, Side};
use os_ui::{dotmatrix, style};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::SystemTime;

/// The pane's default width, and what a double-click on its edge returns to.
pub const PANEL_W: f32 = 340.0;
const MIN_W: f32 = 280.0;
/// The pane never takes more than this share of the window.
const MAX_SHARE: f32 = 0.6;
/// The draggable strip on the pane's left edge.
const GRIP_W: f32 = 8.0;

/// `w` held between the minimum and 60% of the window (the minimum wins in a very narrow one).
pub fn clamp_width(w: f32, window_w: f32) -> f32 {
    w.min(window_w * MAX_SHARE).max(MIN_W)
}
const PREVIEW_H: f32 = 220.0;
/// The text sniff looks at this much of a file's head.
const SNIFF: usize = 8 * 1024;
/// A text preview never reads more than this, however large the file.
const TEXT_CAP: usize = 64 * 1024;
const TEXT_LINES: usize = 200;
const LINE_CHARS: usize = 200;
/// Details kept for items visited a moment ago, so moving back and forth costs no reads.
const CACHE: usize = 6;

pub enum Preview {
    /// The head of a text file; `truncated` when the cap or the line limit cut it.
    /// `spans` are the syntax tone runs of each line, None when the syntax is unknown or
    /// highlighting ran out of time.
    Text { lines: Vec<String>, spans: Option<Vec<Spans>>, truncated: bool },
    Folder { dirs: usize, files: usize, bytes: u64, more: bool },
    /// A picture: the file itself (images) or its thumbnail (PDF, video).
    Picture,
    /// A typed card for what has no preview (audio, archives, binaries); `entries` for zips.
    Card { entries: Option<u64> },
    /// The file or folder cannot be read.
    Denied,
}

/// How an item is previewed, from its kind alone (text is confirmed by a sniff).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Class {
    Folder,
    Picture,
    Card,
    Sniff,
}

fn class_of(kind: Kind) -> Class {
    match kind {
        Kind::Folder => Class::Folder,
        Kind::Image | Kind::Pdf | Kind::Video => Class::Picture,
        Kind::Audio | Kind::Archive => Class::Card,
        Kind::Text | Kind::Code | Kind::Executable | Kind::Other => Class::Sniff,
    }
}

use crate::picture::draws_direct;

/// True when a file's head reads as text: no NUL, few control bytes, and UTF-8 apart from a
/// sequence cut at the sample's end and a few stray bytes (more are allowed when the extension
/// already says text, so a Latin-1 note still previews).
fn looks_text(head: &[u8], known_text: bool) -> bool {
    if head.contains(&0) {
        return false;
    }
    let control = head.iter().filter(|&&b| (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b)) || b == 0x7f).count();
    if control * 20 > head.len() {
        return false;
    }
    let (mut bad, mut rest) = (0usize, head);
    while let Err(e) = std::str::from_utf8(rest) {
        let Some(len) = e.error_len() else { break };
        bad += 1;
        rest = &rest[e.valid_up_to() + len..];
    }
    let allowed = if known_text { head.len() / 4 } else { head.len() / 256 };
    bad <= allowed.max(if known_text { 8 } else { 0 })
}

/// The first lines of `buf` for the preview. `cut` says the read stopped at the cap, so a
/// character split at the end is dropped and the result is marked truncated.
fn text_lines(buf: &[u8], cut: bool) -> (Vec<String>, bool) {
    let end = match std::str::from_utf8(buf) {
        Err(e) if cut && e.error_len().is_none() => e.valid_up_to(),
        _ => buf.len(),
    };
    let text = String::from_utf8_lossy(&buf[..end]);
    let mut lines = text.lines();
    let out: Vec<String> = lines.by_ref().take(TEXT_LINES).map(|l| l.replace('\t', "    ").chars().take(LINE_CHARS).collect()).collect();
    let more = lines.next().is_some();
    (out, cut || more)
}

/// Entries in a zip, from the end-of-central-directory record in the file's tail (None for
/// ZIP64 or a tail without the record).
fn zip_entries(tail: &[u8]) -> Option<u64> {
    let last = tail.len().checked_sub(22)?;
    (0..=last)
        .rev()
        .find_map(|i| {
            let r = &tail[i..];
            let comment = u16::from_le_bytes([r[20], r[21]]) as usize;
            (r[..4] == *b"PK\x05\x06" && 22 + comment == r.len()).then(|| u16::from_le_bytes([r[10], r[11]]))
        })
        .filter(|&n| n != u16::MAX)
        .map(u64::from)
}

pub struct Detail {
    pub path: PathBuf,
    name: String,
    kind: Kind,
    is_dir: bool,
    size: u64,
    mime: String,
    app: Option<String>,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    accessed: Option<SystemTime>,
    mode: u32,
    owner: String,
    link: Option<PathBuf>,
    /// Pixel size of an image, read from its header.
    dims: Option<(u32, u32)>,
    preview: Preview,
    /// The entry's mtime and size when built; a cached detail is reused only while they match.
    stamp: (Option<SystemTime>, u64),
}

pub struct Panel {
    pub open: bool,
    /// The slide: progress 0 = off the right edge (view at full width), 1 = docked (view narrowed).
    pub reveal: Reveal,
    /// This frame of the slide.
    pub phase: Phase,
    /// Content presence (reset when the item changes, so content crossfades in place).
    pub c: Spring,
    pub detail: Option<Detail>,
    /// The item whose detail is being built.
    want: Option<PathBuf>,
    pub stale: bool,
    /// Recently shown details, newest last.
    cache: Vec<Detail>,
    /// The pane's width in px: dragged directly, eased back by a double-click.
    pub w: Spring,
    /// An edge drag in progress: the pointer's x and the width when it began.
    pub grip: Option<(f32, f32)>,
}

impl Panel {
    pub fn new(width: f32) -> Self {
        Self {
            open: false,
            reveal: Reveal::new(),
            phase: Phase::GONE,
            c: Spring::ratio(Preset::Snap, 1.0),
            detail: None,
            want: None,
            stale: false,
            cache: Vec::new(),
            w: Spring::px(Preset::Glide, width),
            grip: None,
        }
    }

    /// Already docked (the window opens with the pane shown).
    pub fn shown(&mut self) {
        self.open = true;
        self.reveal.snap(true);
        self.phase = Phase::SHOWN;
    }

    pub fn show(&mut self) {
        self.open = true;
        self.reveal.open();
    }

    /// The content leaves first, the pane tucks away without a bounce.
    pub fn hide(&mut self) {
        self.open = false;
        self.reveal.close();
    }

    /// Steps the slide, the crossfade and the width; true while any of them moves.
    pub fn step(&mut self, dt: f32, m: Mode) -> bool {
        self.phase = self.reveal.step_with(dt, m);
        let dt = paced(dt, m);
        let c = self.c.step(dt, m.reduce);
        let w = self.w.step(dt, m.reduce);
        if !self.phase.visible && !self.open {
            self.detail = None;
        }
        self.phase.moving || c || w
    }

    /// How far the view's right edge has moved in for a pane `width` wide.
    pub fn shift(&self, width: f32) -> f32 {
        self.phase.progress.clamp(0.0, 1.05) * (width + GAP)
    }
}

fn denied(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied
}

/// Reads the head of a file (8 KB sniff, then up to the 64 KB cap if it is text).
fn read_text(path: &std::path::Path, ext: &str, known_text: bool) -> Preview {
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if denied(&e) => return Preview::Denied,
        Err(_) => return Preview::Card { entries: None },
    };
    let mut buf = Vec::with_capacity(SNIFF);
    if (&mut f).take(SNIFF as u64).read_to_end(&mut buf).is_err() || !looks_text(&buf, known_text) {
        return Preview::Card { entries: None };
    }
    if buf.len() == SNIFF && (&mut f).take((TEXT_CAP - SNIFF) as u64 + 1).read_to_end(&mut buf).is_err() {
        return Preview::Card { entries: None };
    }
    let cut = buf.len() > TEXT_CAP;
    buf.truncate(TEXT_CAP);
    let (lines, truncated) = text_lines(&buf, cut);
    let spans = highlight::highlight(ext, &lines, highlight::BUDGET);
    Preview::Text { lines, spans, truncated }
}

/// The entry count of a zip archive, read from the last 64 KB at most.
fn read_zip_entries(path: &std::path::Path, size: u64) -> Option<u64> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = size.min(22 + u16::MAX as u64);
    f.seek(SeekFrom::Start(size - len)).ok()?;
    let mut tail = Vec::with_capacity(len as usize);
    f.take(len).read_to_end(&mut tail).ok()?;
    zip_entries(&tail)
}

/// Builds the detail for one entry (blocking: run off the UI thread).
fn build(e: &Entry) -> Detail {
    let meta = std::fs::metadata(&e.path).ok();
    let link = std::fs::read_link(&e.path).ok();
    let ext = fsops::ext_of(&e.name);
    let preview = match class_of(e.kind) {
        Class::Folder => match std::fs::read_dir(&e.path) {
            Ok(rd) => {
                let (mut dirs, mut files, mut bytes, mut more) = (0, 0, 0u64, false);
                for d in rd.flatten() {
                    if dirs + files >= 20_000 {
                        more = true;
                        break;
                    }
                    match d.metadata() {
                        Ok(m) if m.is_dir() => dirs += 1,
                        Ok(m) => {
                            files += 1;
                            bytes += m.len();
                        }
                        Err(_) => files += 1,
                    }
                }
                Preview::Folder { dirs, files, bytes, more }
            }
            Err(err) if denied(&err) => Preview::Denied,
            Err(_) => Preview::Card { entries: None },
        },
        Class::Picture => Preview::Picture,
        Class::Card => Preview::Card { entries: if ext == "zip" { read_zip_entries(&e.path, e.size) } else { None } },
        Class::Sniff if e.size == 0 => Preview::Text { lines: Vec::new(), spans: None, truncated: false },
        Class::Sniff => read_text(&e.path, &ext, matches!(e.kind, Kind::Text | Kind::Code)),
    };
    let dims = (e.kind == Kind::Image).then(|| crate::picture::dims(&e.path, &ext)).flatten();
    let mime = fsops::mime_of(&e.path, e.is_dir);
    Detail {
        path: e.path.clone(),
        name: e.name.clone(),
        kind: e.kind,
        is_dir: e.is_dir,
        size: e.size,
        app: crate::apps::default_name(&mime),
        mime,
        modified: e.modified,
        created: meta.as_ref().and_then(|m| m.created().ok()),
        accessed: meta.as_ref().and_then(|m| m.accessed().ok()),
        mode: meta.as_ref().map(|m| m.permissions().mode()).unwrap_or(0),
        owner: meta.as_ref().map(fsops::owner_of).unwrap_or_default(),
        link,
        dims,
        preview,
        stamp: (e.modified, e.size),
    }
}

fn perm_string(mode: u32) -> String {
    let bits = ['r', 'w', 'x'];
    let s: String = (0..9).map(|i| if mode & (1 << (8 - i)) != 0 { bits[i % 3] } else { '-' }).collect();
    format!("{s}  {:03o}", mode & 0o777)
}

/// "4.2 MB" -> ("4.2", "MB")
fn split_size(n: u64) -> (String, String) {
    let s = fsops::human_size(n);
    match s.split_once(' ') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (s, String::new()),
    }
}

fn ago(at: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(at).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..=59 => t("just_now").to_string(),
        60..=3599 => tf("ago_min", secs / 60),
        3600..=86_399 => tf("ago_hour", secs / 3600),
        _ => tf("ago_day", secs / 86_400),
    }
}

impl Files {
    pub fn show_panel(&mut self) {
        self.panel.show();
    }

    pub fn hide_panel(&mut self) {
        self.panel.hide();
    }

    /// Keeps the detail in step with the cursor: a new item is built off-thread, then crossfades in.
    pub fn sync_panel(&mut self, cx: &mut Context<Self>) {
        if !self.panel.open {
            return;
        }
        let Some(e) = self.cursor_entry().cloned() else {
            self.panel.detail = None;
            self.panel.want = None;
            return;
        };
        let have = self.panel.detail.as_ref().map(|d| &d.path) == Some(&e.path);
        if have && !self.panel.stale {
            // Back on the shown item: a build still running for another one is stale now.
            self.panel.want = None;
            return;
        }
        if self.panel.want.as_ref() == Some(&e.path) {
            return;
        }
        if self.panel.stale {
            // Something on disk changed: nothing cached can be trusted.
            self.panel.stale = false;
            self.panel.cache.clear();
        } else if let Some(i) = self.panel.cache.iter().position(|d| d.path == e.path && d.stamp == (e.modified, e.size)) {
            let d = self.panel.cache.remove(i);
            self.panel.want = None;
            self.show_detail(d, true);
            return;
        }
        self.panel.want = Some(e.path.clone());
        let crossfade = !have && self.panel.detail.is_some();
        cx.spawn(async move |this, cx| {
            let d = cx.background_executor().spawn(async move { build(&e) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.panel.want.as_ref() != Some(&d.path) {
                    return;
                }
                v.panel.want = None;
                v.show_detail(d, crossfade);
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows `d`, keeping the detail it replaces in the small cache.
    fn show_detail(&mut self, d: Detail, crossfade: bool) {
        if let Some(old) = self.panel.detail.replace(d) {
            self.panel.cache.retain(|c| c.path != old.path);
            self.panel.cache.push(old);
            if self.panel.cache.len() > CACHE {
                self.panel.cache.remove(0);
            }
        }
        if crossfade {
            self.panel.c.snap(0.0);
            self.panel.c.to(1.0);
        }
    }

    pub fn panel_step(&mut self, dt: f32, m: Mode) -> bool {
        self.panel.step(dt, m)
    }

    /// The pane's width in a window `vw` wide.
    pub fn panel_width(&self, vw: f32) -> f32 {
        clamp_width(self.panel.w.get(), vw)
    }

    /// How far the view's right edge has moved in for the pane.
    pub fn panel_shift(&self, vw: f32) -> f32 {
        self.panel.shift(self.panel_width(vw))
    }

    /// A drag on the pane's edge moves it live (no spring: the pane follows the pointer).
    pub fn drag_panel(&mut self, x: f32, vw: f32) {
        if let Some((x0, w0)) = self.panel.grip {
            self.panel.w.snap(clamp_width(w0 + (x0 - x), vw));
        }
    }

    /// Ends an edge drag and keeps the width.
    pub fn drop_panel(&mut self) {
        if self.panel.grip.take().is_some() {
            self.prefs.preview_w = self.panel.w.get();
            self.prefs.save();
        }
    }

    /// The edge strip: drag to resize, double-click to go back to the default width.
    fn render_grip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dragging = self.panel.grip.is_some();
        div()
            .id("panel-grip")
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(GRIP_W))
            .cursor_ew_resize()
            .group("grip")
            .child(
                div()
                    .absolute()
                    .top(px(style::RADIUS_PANEL))
                    .bottom(px(style::RADIUS_PANEL))
                    .left(px(1.0))
                    .w(px(2.0))
                    .rounded(px(1.0))
                    .when(dragging, |s| s.bg(style::accent()))
                    .group_hover("grip", |s| s.bg(style::accent())),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _w, cx| {
                    if e.click_count >= 2 {
                        this.panel.grip = None;
                        this.panel.w.to(PANEL_W);
                        this.prefs.preview_w = PANEL_W;
                        this.prefs.save();
                    } else {
                        this.panel.grip = Some((f32::from(e.position.x), this.panel.w.get()));
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    fn panel_key(&self, id: &'static str, ic: Icon, tip_key: &'static str, act: Act, danger: bool, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(id)
            .flex_1()
            .h(px(36.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.0))
            .bg(style::key())
            .border_1()
            .border_color(style::edge())
            .cursor_pointer()
            .group(id)
            .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
            .tooltip(tip(t(tip_key)))
            .child(icon(ic, 16.0, style::text()).when(danger, |s| s.group_hover(id, |s| s.text_color(style::red())))) // red: DESTRUCTIVE (hovered only)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, window, cx| {
                    this.run(act.clone(), window, cx);
                    cx.stop_propagation();
                }),
            )
    }

    pub fn render_panel(&mut self, vw: f32, body_h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ph = self.panel.phase;
        if !ph.visible && !self.panel.open {
            return None;
        }
        // Locked one GAP right of the view's right edge, so the pair moves as one piece.
        let width = self.panel_width(vw);
        let x = vw - PAD - self.panel_shift(vw) + GAP;
        let fh = body_h - PAD * 2.0;
        let c = self.panel.c.get().clamp(0.0, 1.0);
        let opacity = (c * ph.content).clamp(0.0, 1.0);
        let (dx, _) = ph.offset(Side::Right);
        let multi = self.selected.len() > 1;
        let content = if multi { self.render_multi(fh, width, cx) } else { self.render_detail(fh, width, cx) };
        let grip = self.render_grip(cx);
        Some(
            div()
                .id("detail-panel")
                .absolute()
                .left(px(x))
                .top(px(PAD))
                .w(px(width))
                .h(px(fh))
                .rounded(px(style::RADIUS_PANEL))
                .bg(style::tile())
                .border_1()
                .border_color(style::edge())
                .overflow_hidden()
                .opacity(ph.glass)
                .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                .on_mouse_down(MouseButton::Right, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                .child(div().absolute().top_0().left(px(style::RADIUS_PANEL)).right(px(style::RADIUS_PANEL)).h(px(1.0)).bg(style::bevel()))
                .child(div().size_full().opacity(opacity).ml(px(dx)).mt(px((1.0 - c) * 6.0)).children(content))
                .child(grip)
                .into_any_element(),
        )
    }

    /// Several items selected: their count, total size and the actions that take many.
    fn render_multi(&mut self, fh: f32, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let targets = self.targets();
        let n = targets.len();
        let bytes: u64 = targets.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
        let folders = targets.iter().filter(|e| e.is_dir).count();
        let (num, unit) = split_size(bytes);
        let mut kinds: Vec<Kind> = targets.iter().map(|e| e.kind).collect();
        kinds.sort();
        kinds.dedup();
        let in_trash = self.loc == Location::Trash;
        Some(
            div()
                .w(px(width - 2.0))
                .h(px(fh - 2.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(label(t("selection"), style::faint()))
                .child(
                    div()
                        .h(px(PREVIEW_H.min((fh * 0.3).max(90.0))))
                        .flex_none()
                        .rounded(px(12.0))
                        .bg(style::bg())
                        .border_1()
                        .border_color(style::edge())
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(14.0))
                        .children(kinds.into_iter().take(5).map(|k| icon(k.icon(), 28.0, style::muted()))),
                )
                .child(div().flex().items_end().gap(px(8.0)).child(dotmatrix::dot_text(&n.to_string(), 3.0, style::text(), style::dot_off_tile())).child(label(items_word(n), style::muted())))
                .child(label(format!("{num} {unit}, {}", tf("n_folders", folders)), style::muted()))
                .child(div().flex_1())
                .child(if in_trash {
                    div()
                        .flex()
                        .gap(px(6.0))
                        .child(self.panel_key("pk-restore", Icon::Restore, "m_restore", Act::Restore, false, cx))
                        .child(self.panel_key("pk-delete", Icon::Trash, "m_delete_forever", Act::DeleteForever, true, cx))
                } else {
                    div()
                        .flex()
                        .gap(px(6.0))
                        .child(self.panel_key("pk-attach", Icon::Paperclip, "m_attach", Act::Attach, false, cx))
                        .child(self.panel_key("pk-ask", Icon::Ask, "m_ask", Act::Ask, false, cx))
                        .child(self.panel_key("pk-sum", Icon::ScrollText, "m_summarize", Act::Summarize, false, cx))
                        .child(self.panel_key("pk-ren", Icon::Wand, "m_ai_rename", Act::AiRename, false, cx))
                        .child(self.panel_key("pk-trash", Icon::Trash, "m_trash", Act::Trash, true, cx))
                })
                .into_any_element(),
        )
    }

    fn render_detail(&mut self, fh: f32, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.panel.detail.as_ref()?;
        let path = d.path.clone();
        let preview_h = PREVIEW_H.min((fh * 0.34).max(90.0));
        let picture = match d.kind {
            // Small stills are decoded whole; bigger ones use the 512 px thumbnail (memory).
            Kind::Image if draws_direct(&fsops::ext_of(&d.name)) && d.size < 4 << 20 => Some(d.path.clone()),
            Kind::Image | Kind::Pdf | Kind::Video => {
                let e = self.entries.iter().find(|e| e.path == path).cloned();
                e.and_then(|e| self.thumbs.get(&e, thumbs::X_LARGE))
            }
            _ => None,
        };
        let d = self.panel.detail.as_ref()?;
        let preview: AnyElement = match (&d.preview, picture) {
            (Preview::Picture, Some(p)) => img(p).size_full().object_fit(ObjectFit::Contain).into_any_element(),
            (Preview::Text { lines, .. }, _) if lines.is_empty() => label(t("empty_file"), style::faint()).into_any_element(),
            (Preview::Text { lines, spans, truncated }, _) => {
                let digits = lines.len().to_string().len();
                // Each file gets its own scroll state, so a new item starts at its first line.
                let key = d.path.to_string_lossy().bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
                let body = div()
                    .id(("text-preview", key))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(10.0))
                    .font_family(style::mono())
                    .text_size(px(10.5))
                    .line_height(px(14.0))
                    .children(lines.iter().enumerate().map(|(i, l)| {
                        div()
                            .h(px(14.0))
                            .flex()
                            .gap(px(8.0))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(div().flex_none().text_color(style::faint()).child(format!("{:>digits$}", i + 1)))
                            .child(match spans.as_ref().and_then(|s| s.get(i)).filter(|s| !s.is_empty()) {
                                Some(runs) => {
                                    let runs = runs.iter().map(|(r, t)| (r.clone(), HighlightStyle { color: Some(highlight::color(*t).into()), ..Default::default() }));
                                    div().text_color(style::text()).child(StyledText::new(l.clone()).with_highlights(runs))
                                }
                                None => div().text_color(style::text()).child(if l.is_empty() { " ".to_string() } else { l.clone() }),
                            })
                    }));
                // Lines clipped at the right edge fade out instead of ending on a cut glyph.
                let bg = style::bg();
                let fade = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(24.0))
                    .bg(gpui::linear_gradient(90.0, gpui::linear_color_stop(gpui::Rgba { a: 0.0, ..bg }, 0.0), gpui::linear_color_stop(bg, 1.0)));
                // A cut preview says so in a footer that stays in view.
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(div().relative().flex_1().min_h_0().flex().flex_col().child(body).child(fade))
                    .when(*truncated, |s| {
                        s.child(
                            div()
                                .flex_none()
                                .px(px(10.0))
                                .py(px(6.0))
                                .border_t_1()
                                .border_color(style::edge())
                                .child(label(format!("{} {}", tf("n_lines", lines.len()), t("truncated")), style::faint())),
                        )
                    })
                    .into_any_element()
            }
            (Preview::Folder { dirs, files, bytes, more }, _) => {
                let plus = if *more { "+" } else { "" };
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.0))
                    .child(icon(Icon::Folder, 48.0, style::text()))
                    .child(label(format!("{}{plus}, {}{plus}", tf("n_folders", dirs), tf("n_files", files)), style::muted()))
                    .child(label(fsops::human_size(*bytes), style::faint()))
                    .into_any_element()
            }
            (Preview::Denied, _) => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(icon(Icon::Lock, 40.0, style::muted()))
                .child(label(t("no_access"), style::muted()))
                .into_any_element(),
            (preview, _) => {
                // A typed card: what it is, how big, when it changed (and a zip's entry count).
                let kind = match (d.kind, preview) {
                    (Kind::Other, Preview::Card { .. }) => t("k_binary"),
                    (k, _) => t(k.key()),
                };
                let when = d.modified.map(ago).unwrap_or_default();
                let entries = match preview {
                    Preview::Card { entries: Some(n) } => Some(tf("n_entries", n)),
                    _ => None,
                };
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(icon(d.kind.icon(), 40.0, style::muted()))
                    .child(label(kind, style::text()))
                    .child(label(format!("{} · {when}", fsops::human_size(d.size)), style::faint()))
                    .children(entries.map(|n| label(n, style::faint())))
                    .into_any_element()
            }
        };

        let (num, unit) = match (&d.preview, d.is_dir) {
            (Preview::Folder { dirs, files, .. }, true) => ((dirs + files).to_string(), items_word(dirs + files).to_string()),
            (_, true) => ("0".into(), items_word(0).to_string()),
            _ => split_size(d.size),
        };
        let size_el = if dotmatrix::supports(&num) {
            dotmatrix::dot_text(&num, 3.0, style::text(), style::dot_off_tile())
        } else {
            div().font_family(style::mono()).text_size(px(style::size::TITLE)).child(num.clone()).into_any_element()
        };
        let row = |k: &'static str, v: String| {
            div().flex().justify_between().gap(px(10.0)).child(label(t(k), style::faint()).flex_none()).child(label(v, style::muted()).min_w_0().truncate())
        };
        let time = |t: Option<SystemTime>| t.map(|t| format!("{}, {}", fsops::format_time(t), ago(t))).unwrap_or_default();
        let mut meta = div().flex().flex_col().gap(px(6.0)).pt(px(8.0)).border_t_1().border_color(style::edge());
        meta = meta.child(row("kind", t(d.kind.key()).to_string()));
        if let Some((w, h)) = d.dims {
            meta = meta.child(row("dimensions", format!("{w} × {h} px")));
        }
        meta = meta.child(row("mime", d.mime.clone()));
        if let Some(app) = &d.app {
            meta = meta.child(row("opens_with", app.clone()));
        }
        meta = meta.child(row("modified", time(d.modified))).child(row("created", time(d.created))).child(row("accessed", time(d.accessed)));
        meta = meta.child(row("permissions", perm_string(d.mode))).child(row("owner", d.owner.clone()));
        if let Some(l) = &d.link {
            meta = meta.child(row("link_to", l.display().to_string()));
        }
        let path_str = fsops::display_path(&d.path);
        let copy_path = d.path.clone();
        let is_dir = d.is_dir;
        let name = d.name.clone();
        let in_trash = self.loc == Location::Trash;

        let keys = if in_trash {
            div()
                .flex()
                .gap(px(6.0))
                .child(self.panel_key("pk-restore", Icon::Restore, "m_restore", Act::Restore, false, cx))
                .child(self.panel_key("pk-delete", Icon::Trash, "m_delete_forever", Act::DeleteForever, true, cx))
        } else {
            let mut k = div().flex().gap(px(6.0)).child(self.panel_key("pk-open", Icon::ExternalLink, "m_open", Act::Open, false, cx));
            if !is_dir {
                k = k.child(self.panel_key("pk-with", Icon::AppWindow, "m_open_with", Act::OpenWith, false, cx));
            }
            k.child(self.panel_key("pk-attach", Icon::Paperclip, "m_attach", Act::Attach, false, cx))
                .child(self.panel_key("pk-ask", Icon::Ask, "m_ask", Act::Ask, false, cx))
                .child(self.panel_key("pk-sum", Icon::ScrollText, "m_summarize", Act::Summarize, false, cx))
                .child(self.panel_key("pk-trash", Icon::Trash, "m_trash", Act::Trash, true, cx))
        };

        Some(
            div()
                .w(px(width - 2.0))
                .h(px(fh - 2.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                // The preview takes the pane's spare height (meta and keys keep theirs).
                .child(
                    div()
                        .flex_1()
                        .min_h(px(preview_h))
                        .rounded(px(12.0))
                        .bg(style::bg())
                        .border_1()
                        .border_color(style::edge())
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(preview),
                )
                .child(
                    div()
                        .font_family(style::sans())
                        .text_size(px(style::size::LEAD))
                        .text_color(style::text())
                        .line_height(px(22.0))
                        .max_h(px(44.0))
                        .overflow_hidden()
                        .child(name),
                )
                .child(div().flex().items_end().gap(px(8.0)).child(size_el).child(label(unit, style::muted())))
                .child(meta)
                .child(
                    div()
                        .id("panel-path")
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .p(px(8.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(style::key()))
                        .tooltip(tip(t("m_copy_path")))
                        .child(icon(Icon::Link, 14.0, style::faint()))
                        .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.5)).text_color(style::muted()).child(path_str))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_path.to_string_lossy().into_owned()));
                                this.set_status(t("copied_path"), false, cx);
                                cx.stop_propagation();
                            }),
                        ),
                )
                .child(keys)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_clamps_to_min_and_window_share() {
        assert_eq!(clamp_width(340.0, 1200.0), 340.0);
        assert_eq!(clamp_width(100.0, 1200.0), MIN_W);
        assert_eq!(clamp_width(2000.0, 1000.0), 600.0);
        // A very narrow window keeps the minimum.
        assert_eq!(clamp_width(340.0, 400.0), MIN_W);
    }

    #[test]
    fn the_pane_slides_in_on_the_shared_reveal_and_tucks_away() {
        let full = Mode { lean: false, reduce: false };
        let mut p = Panel::new(PANEL_W);
        assert!(!p.step(1.0 / 60.0, full), "closed costs nothing");
        p.show();
        assert!(p.step(1.0 / 60.0, full));
        let first = p.shift(PANEL_W);
        assert!(first > 0.0 && first < PANEL_W, "the view narrows over frames: {first}");
        let mut n = 1;
        while p.step(1.0 / 60.0, full) {
            n += 1;
            assert!(n < 120);
        }
        assert!(n > 6, "it glides: {n} frames");
        assert!((p.shift(PANEL_W) - (PANEL_W + GAP)).abs() < 0.5);
        assert_eq!(p.phase.content, 1.0);
        p.hide();
        p.step(1.0 / 60.0, full);
        assert!(p.phase.visible && p.phase.content < 1.0, "the content leaves first");
        let mut m = 1;
        while p.step(1.0 / 60.0, full) {
            m += 1;
        }
        assert!(m < n, "closing is quicker than opening");
        assert!(!p.phase.visible && p.shift(PANEL_W) == 0.0);
    }

    #[test]
    fn the_pane_steps_on_lean_and_lands_at_once_with_reduce_motion() {
        let mut p = Panel::new(PANEL_W);
        p.show();
        // A slow llvmpipe frame is a step, not the whole slide.
        let mut frames = 0;
        while p.step(0.25, Mode { lean: true, reduce: false }) {
            frames += 1;
            assert!(p.phase.progress < 1.2);
        }
        assert!(frames >= 4, "{frames} frames on Lean");
        let mut q = Panel::new(PANEL_W);
        q.show();
        q.step(1.0 / 60.0, Mode { lean: false, reduce: true });
        assert_eq!(q.shift(PANEL_W), PANEL_W + GAP);
        assert_eq!(q.phase.content, 1.0);
    }

    #[test]
    fn kinds_map_to_preview_classes() {
        assert_eq!(class_of(Kind::Folder), Class::Folder);
        assert_eq!(class_of(Kind::Image), Class::Picture);
        assert_eq!(class_of(Kind::Pdf), Class::Picture);
        assert_eq!(class_of(Kind::Audio), Class::Card);
        assert_eq!(class_of(Kind::Archive), Class::Card);
        // Text is confirmed by the sniff, and unknown files may still turn out to be text.
        for k in [Kind::Text, Kind::Code, Kind::Executable, Kind::Other] {
            assert_eq!(class_of(k), Class::Sniff);
        }
        assert!(draws_direct("png") && draws_direct("jpeg") && draws_direct("svg"));
        assert!(!draws_direct("gif") && !draws_direct("webp") && !draws_direct("tiff"));
    }

    #[test]
    fn sniff_tells_text_from_binary() {
        assert!(looks_text(b"fn main() {}\n", false));
        assert!(looks_text("Merhaba dünya, ağaç\n".as_bytes(), false));
        assert!(looks_text(b"", false));
        assert!(looks_text(b"\x1b[31mred\x1b[0m\tok\r\n", false));
        // NUL bytes and dense control bytes are binary.
        assert!(!looks_text(b"\x7fELF\x02\x01\x01\0\0\0", false));
        assert!(!looks_text(&[1, 2, 3, 4, 5, 6, b'a', b'b'], false));
        // A UTF-8 sequence cut by the sample's end is still text.
        let s = "ağaç".as_bytes();
        assert!(looks_text(&s[..s.len() - 1], false));
        // Latin-1: binary when nothing says text, text when the extension does.
        let latin1 = b"caf\xe9 cr\xe8me, \xe0 la carte\n".repeat(4);
        assert!(!looks_text(&latin1, false));
        assert!(looks_text(&latin1, true));
        let noise: Vec<u8> = (0..4096u32).map(|i| (i * 7919 % 251) as u8 | 0x80).collect();
        assert!(!looks_text(&noise, true));
    }

    #[test]
    fn text_preview_truncates_lines_and_cut_characters() {
        let (lines, truncated) = text_lines(b"a\n\tb\r\nc", false);
        assert_eq!(lines, vec!["a", "    b", "c"]);
        assert!(!truncated);

        let long: String = (0..TEXT_LINES + 5).map(|i| format!("{i}\n")).collect();
        let (lines, truncated) = text_lines(long.as_bytes(), false);
        assert_eq!(lines.len(), TEXT_LINES);
        assert!(truncated);

        let (lines, _) = text_lines("x".repeat(LINE_CHARS * 2).as_bytes(), false);
        assert_eq!(lines[0].chars().count(), LINE_CHARS);

        // Cut at the cap mid-character: the half character goes, the preview says truncated.
        let s = "ağaç".as_bytes();
        let (lines, truncated) = text_lines(&s[..s.len() - 1], true);
        assert_eq!(lines, vec!["ağa"]);
        assert!(truncated);
    }

    #[test]
    fn zip_entries_come_from_the_end_record() {
        let eocd = |n: u16, comment: &[u8]| {
            let mut r = b"PK\x05\x06".to_vec();
            r.extend_from_slice(&[0, 0, 0, 0]);
            r.extend_from_slice(&n.to_le_bytes());
            r.extend_from_slice(&n.to_le_bytes());
            r.extend_from_slice(&[0; 8]);
            r.extend_from_slice(&(comment.len() as u16).to_le_bytes());
            r.extend_from_slice(comment);
            r
        };
        let mut file = vec![0x55; 300];
        file.extend(eocd(12, b""));
        assert_eq!(zip_entries(&file), Some(12));
        let mut file = vec![0x55; 10];
        file.extend(eocd(3, b"a comment PK\x05\x06 inside"));
        assert_eq!(zip_entries(&file), Some(3));
        assert_eq!(zip_entries(&eocd(u16::MAX, b"")), None);
        assert_eq!(zip_entries(b"not a zip at all, just some bytes"), None);
        assert_eq!(zip_entries(b"PK"), None);
    }
}
