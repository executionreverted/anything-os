//! Detail panel: a right-hand column that slides in from the window's right edge while the list
//! narrows to make room. One critically damped spring (~280 ms settle) drives both the panel's x and
//! the list's width, so they move as one piece; a second spring fades the content (and crossfades it
//! when the selection changes). Frames are requested only while a spring is moving.
use crate::fsops::{self, Entry, Kind};
use crate::i18n::t;
use crate::{icons, label, Act, Files, GAP, PAD};
use gpui::{div, img, prelude::*, px, AnyElement, ClipboardItem, Context, MouseButton, ObjectFit, SharedString, StyledImage, Window};
use os_ui::{dotmatrix, style};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

pub const PANEL_W: f32 = 340.0;
const PREVIEW_H: f32 = 210.0;
/// Natural frequency for a critically damped spring that settles (2%) in ~280 ms: 5.8 / 0.28.
const OMEGA: f32 = 20.7;

#[derive(Clone, Copy)]
pub struct Spring {
    pub x: f32,
    v: f32,
    pub target: f32,
}

impl Spring {
    fn new(x: f32) -> Self {
        Self { x, v: 0.0, target: x }
    }

    /// Exact critically damped step; returns true while still moving.
    fn step(&mut self, dt: f32) -> bool {
        let d = self.x - self.target;
        if d.abs() < 0.0015 && self.v.abs() < 0.01 {
            self.x = self.target;
            self.v = 0.0;
            return false;
        }
        let e = (-OMEGA * dt).exp();
        let k = self.v + OMEGA * d;
        self.x = self.target + (d + k * dt) * e;
        self.v = (self.v - OMEGA * k * dt) * e;
        true
    }

    fn snap(&mut self, x: f32) {
        self.x = x;
        self.v = 0.0;
        self.target = x;
    }
}

pub enum Preview {
    Image(PathBuf),
    Text(Vec<String>),
    Folder { count: usize, bytes: u64, more: bool },
    Icon,
}

pub struct Detail {
    pub path: PathBuf,
    name: String,
    kind: Kind,
    is_dir: bool,
    size: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    mode: u32,
    preview: Preview,
}

pub struct Panel {
    pub open: bool,
    /// Slide progress: 0 = off the right edge (list at full width), 1 = docked (list narrowed).
    pub p: Spring,
    /// Content opacity (reset to 0 when the selection changes, so content crossfades in place).
    c: Spring,
    last: Option<Instant>,
    pub detail: Option<Detail>,
    pub stale: bool,
}

impl Panel {
    pub fn new() -> Self {
        Self { open: false, p: Spring::new(0.0), c: Spring::new(0.0), last: None, detail: None, stale: false }
    }
}

fn read_text_preview(path: &std::path::Path) -> Option<Vec<String>> {
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(16 * 1024).read_to_end(&mut buf).ok()?;
    if buf.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(&buf);
    if text.chars().filter(|c| *c == '\u{fffd}').count() > 8 {
        return None;
    }
    Some(text.lines().take(40).map(|l| l.replace('\t', "    ").chars().take(160).collect()).collect())
}

fn build_detail(e: &Entry) -> Detail {
    let meta = std::fs::metadata(&e.path).ok();
    let created = meta.as_ref().and_then(|m| m.created().ok());
    let mode = meta.as_ref().map(|m| m.permissions().mode()).unwrap_or(0);
    let ext = e.name.rsplit_once('.').map(|(_, x)| x.to_lowercase()).unwrap_or_default();
    let preview = match e.kind {
        Kind::Folder => match std::fs::read_dir(&e.path) {
            Ok(rd) => {
                let (mut count, mut bytes, mut more) = (0usize, 0u64, false);
                for d in rd.flatten() {
                    if count >= 5000 {
                        more = true;
                        break;
                    }
                    count += 1;
                    if let Ok(m) = d.metadata() {
                        if m.is_file() {
                            bytes += m.len();
                        }
                    }
                }
                Preview::Folder { count, bytes, more }
            }
            Err(_) => Preview::Icon,
        },
        Kind::Image if ext != "svg" && e.size < 40 * 1024 * 1024 => Preview::Image(e.path.clone()),
        Kind::Archive => Preview::Icon,
        _ if e.size == 0 => Preview::Text(Vec::new()),
        _ => read_text_preview(&e.path).map(Preview::Text).unwrap_or(Preview::Icon),
    };
    Detail { path: e.path.clone(), name: e.name.clone(), kind: e.kind, is_dir: e.is_dir, size: e.size, modified: e.modified, created, mode, preview }
}

fn kind_key(k: Kind) -> &'static str {
    match k {
        Kind::Folder => "k_folder",
        Kind::Text => "k_text",
        Kind::Image => "k_image",
        Kind::Code => "k_code",
        Kind::Archive => "k_archive",
        Kind::Executable => "k_exec",
        Kind::Other => "k_other",
    }
}

fn perm_string(mode: u32) -> String {
    let bits = ['r', 'w', 'x'];
    let s: String = (0..9).map(|i| if mode & (1 << (8 - i)) != 0 { bits[i % 3] } else { '-' }).collect();
    format!("{s} · {:03o}", mode & 0o777)
}

/// "4.2 MB" -> ("4.2", "MB")
fn split_size(n: u64) -> (String, String) {
    let s = fsops::human_size(n);
    match s.split_once(' ') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (s, String::new()),
    }
}

impl Files {
    /// Opens the panel for the selected item (or keeps it and lets the content crossfade).
    pub fn show_panel(&mut self) {
        if self.sel.is_none() {
            return;
        }
        if !self.panel.open && self.panel.p.x < 0.02 {
            self.panel.c.snap(0.0);
        }
        self.panel.open = true;
        self.panel.p.target = 1.0;
        self.panel.c.target = 1.0;
        self.panel.last = None;
    }

    /// Slides the panel out to the right while the list widens back (Esc / click on empty space).
    pub fn hide_panel(&mut self) {
        if !self.panel.open {
            return;
        }
        self.panel.open = false;
        self.panel.p.target = 0.0;
        self.panel.c.target = 0.0;
        self.panel.last = None;
    }

    /// Closes without motion (the item is gone, e.g. after navigating elsewhere).
    pub fn drop_panel(&mut self) {
        self.panel.open = false;
        self.panel.p.snap(0.0);
        self.panel.c.snap(0.0);
        self.panel.detail = None;
        self.panel.last = None;
    }

    /// Advances the springs and keeps the detail in sync with the selection.
    pub fn panel_frame(&mut self, window: &mut Window) {
        // Keep the content in sync with the selection; a new item morphs in (content fades from 0).
        if self.panel.open {
            let sel = self.selected().cloned();
            let current = self.panel.detail.as_ref().map(|d| d.path.clone());
            match sel {
                Some(e) if current.as_ref() == Some(&e.path) => {
                    if self.panel.stale {
                        self.panel.detail = Some(build_detail(&e));
                    }
                }
                Some(e) => {
                    self.panel.detail = Some(build_detail(&e));
                    if current.is_some() {
                        self.panel.c.x = 0.0;
                        self.panel.c.v = 0.0;
                        self.panel.last = None;
                    }
                }
                None => {
                    // Nothing selected (e.g. filtered away): retract in place.
                    self.panel.open = false;
                    self.panel.p.target = 0.0;
                    self.panel.c.target = 0.0;
                }
            }
            self.panel.stale = false;
        }

        let now = Instant::now();
        let dt = self.panel.last.map(|l| (now - l).as_secs_f32().clamp(0.0, 0.05)).unwrap_or(1.0 / 60.0);
        let a = self.panel.p.step(dt);
        let b = self.panel.c.step(dt);
        if a || b {
            self.panel.last = Some(now);
            window.request_animation_frame();
        } else {
            self.panel.last = None;
            if !self.panel.open {
                self.panel.detail = None;
            }
        }
    }

    /// How far the list's right edge has moved in for the panel (the list's right margin).
    pub fn panel_shift(&self) -> f32 {
        self.panel.p.x.clamp(0.0, 1.0) * (PANEL_W + GAP)
    }

    pub fn render_panel(&self, vw: f32, body_h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.panel.p.x.clamp(0.0, 1.0);
        let d = self.panel.detail.as_ref()?;
        if p < 0.003 && !self.panel.open {
            return None;
        }
        // Locked one GAP to the right of the list's right edge, so the pair moves as one piece;
        // at p = 0 the panel sits past the window's right edge.
        let x = vw - PAD - self.panel_shift() + GAP;
        let fh = body_h - PAD * 2.0;
        // Content fades in over the second half of the slide (and out over the first half of the close).
        let opacity = (self.panel.c.x * ((p - 0.5) / 0.5).clamp(0.0, 1.0)).clamp(0.0, 1.0);

        let preview: AnyElement = match &d.preview {
            Preview::Image(path) => img(path.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
            Preview::Text(lines) if lines.is_empty() => label(t("empty_file"), style::faint()).into_any_element(),
            Preview::Text(lines) => div()
                .size_full()
                .p(px(10.0))
                .flex()
                .flex_col()
                .font_family(style::mono())
                .text_size(px(10.5))
                .line_height(px(14.0))
                .text_color(style::muted())
                .children(lines.iter().map(|l| div().h(px(14.0)).whitespace_nowrap().overflow_hidden().child(if l.is_empty() { " ".to_string() } else { l.clone() })))
                .into_any_element(),
            Preview::Folder { count, bytes, more } => {
                let n = if *more { format!("{count}+") } else { count.to_string() };
                let (num, unit) = split_size(*bytes);
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(14.0))
                    .child(icons::icon(Kind::Folder, 6.0, style::text(), style::dot_off_tile()))
                    .child(label(format!("{n} {} · {num} {unit}", t("items_word")), style::muted()))
                    .into_any_element()
            }
            Preview::Icon => icons::icon(d.kind, 11.0, style::text(), style::dot_off_tile()).into_any_element(),
        };

        let (num, unit) = if d.is_dir {
            match &d.preview {
                Preview::Folder { count, .. } => (count.to_string(), t("items_word").to_string()),
                _ => ("0".into(), t("items_word").to_string()),
            }
        } else {
            split_size(d.size)
        };
        let size_el = if dotmatrix::supports(&num) {
            dotmatrix::dot_text(&num, 3.0, style::text(), style::dot_off_tile())
        } else {
            div().font_family(style::mono()).text_size(px(style::size::TITLE)).child(num.clone()).into_any_element()
        };

        let meta_row = |k: &'static str, v: String| {
            div()
                .flex()
                .justify_between()
                .gap(px(10.0))
                .child(label(t(k), style::faint()).flex_none())
                .child(label(v, style::muted()).min_w_0().truncate())
        };
        let time = |t: Option<SystemTime>| t.map(fsops::format_time).unwrap_or_else(|| "—".into());

        let path_str = d.path.to_string_lossy().into_owned();
        let copy_path = d.path.clone();
        let mut keys: Vec<(&'static str, Act, bool)> = vec![("m_open", Act::Open(d.path.clone()), false)];
        if d.is_dir {
            keys.push(("m_terminal", Act::Terminal(d.path.clone()), false));
        }
        keys.push(("k_ask", Act::Ask(d.path.clone()), false));
        keys.push(("k_attach", Act::Attach(d.path.clone()), false));
        keys.push(("m_attic", Act::Attic(d.path.clone()), true));
        let key_els = keys.into_iter().enumerate().map(|(i, (k, act, danger))| {
            div()
                .id(SharedString::from(format!("pkey-{i}")))
                .h(px(34.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .rounded(px(10.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
                .active(|s| s.bg(style::faint()))
                .child(label(format!("{:02}", i + 1), style::faint()))
                .child(
                    div()
                        .font_family(style::mono())
                        .text_size(px(11.0))
                        .text_color(if danger { style::red() } else { style::text() })
                        .child(t(k)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.run(act.clone(), cx);
                        cx.stop_propagation();
                    }),
                )
        });

        let content = div()
            .w(px(PANEL_W - 2.0))
            .h(px(fh - 2.0))
            .flex_none()
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .opacity(opacity)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(label(t("details"), style::faint()))
                    .child(label(t(kind_key(d.kind)), style::muted())),
            )
            .child(
                div()
                    .h(px(PREVIEW_H.min((fh * 0.32).max(90.0))))
                    .flex_none()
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
                    .child(d.name.clone()),
            )
            .child(div().flex().items_end().gap(px(8.0)).child(size_el).child(label(unit, style::muted())))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .pt(px(4.0))
                    .border_t_1()
                    .border_color(style::edge())
                    .child(meta_row("modified", time(d.modified)))
                    .child(meta_row("created", time(d.created)))
                    .child(meta_row("permissions", perm_string(d.mode))),
            )
            .child(
                div()
                    .id("panel-path")
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p(px(8.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key()))
                    .active(|s| s.bg(style::key_hover()))
                    .child(label(t("path_copy"), style::faint()))
                    .child(div().font_family(style::mono()).text_size(px(10.5)).text_color(style::muted()).max_h(px(42.0)).overflow_hidden().child(path_str))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_path.to_string_lossy().into_owned()));
                            this.set_status(t("copied"), false);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .child(div().flex_1().min_h_0())
            .child(div().flex().flex_col().gap(px(6.0)).children(key_els));

        Some(
            div()
                .id("detail-panel")
                .absolute()
                .left(px(x))
                .top(px(PAD))
                .w(px(PANEL_W))
                .h(px(fh))
                .rounded(px(style::RADIUS))
                .bg(style::tile())
                .border_1()
                .border_color(style::edge())
                .overflow_hidden()
                // Clicks inside the panel must not reach the list behind it.
                .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                .on_mouse_down(MouseButton::Right, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                .child(div().absolute().top_0().left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(style::bevel()))
                .child(content)
                .into_any_element(),
        )
    }
}
