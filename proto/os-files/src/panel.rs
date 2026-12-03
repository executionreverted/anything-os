//! Quick look: a right-hand pane that slides in from the window's edge while the view narrows to
//! make room. One spring drives both (GLIDE in, CLOSE out), so they move as one piece; the content
//! fades and settles a few px (SNAP) and crossfades when the cursor moves to another item.
//! The detail (preview text, folder counts, MIME, default app) is built off the UI thread.
use crate::fsops::{self, Entry, Kind};
use crate::i18n::{t, tf};
use crate::menu::Act;
use crate::places::Location;
use crate::thumbs;
use crate::ui::{label, GAP, PAD};
use crate::Files;
use gpui::{div, img, prelude::*, px, AnyElement, ClipboardItem, Context, MouseButton, ObjectFit, StyledImage};
use os_ui::icons::{icon, tip, Icon};
use os_ui::motion::{Animated, Preset, Spring};
use os_ui::{dotmatrix, style};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::SystemTime;

pub const PANEL_W: f32 = 340.0;
const PREVIEW_H: f32 = 220.0;
const TEXT_LINES: usize = 200;

pub enum Preview {
    Text(Vec<String>),
    Folder { dirs: usize, files: usize, bytes: u64, more: bool },
    /// A picture: the file itself (images) or its thumbnail (PDF, video).
    Picture,
    Icon,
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
    preview: Preview,
}

pub struct Panel {
    pub open: bool,
    /// Slide progress: 0 = off the right edge (view at full width), 1 = docked (view narrowed).
    pub p: Spring,
    /// Content presence (reset when the item changes, so content crossfades in place).
    pub c: Spring,
    pub detail: Option<Detail>,
    /// The item whose detail is being built.
    want: Option<PathBuf>,
    pub stale: bool,
}

impl Panel {
    pub fn new() -> Self {
        Self { open: false, p: Spring::ratio(Preset::Glide, 0.0), c: Spring::ratio(Preset::Snap, 0.0), detail: None, want: None, stale: false }
    }
}

fn read_text(path: &std::path::Path) -> Option<Vec<String>> {
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(64 * 1024).read_to_end(&mut buf).ok()?;
    if buf.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(&buf);
    if text.chars().filter(|c| *c == '\u{fffd}').count() > 8 {
        return None;
    }
    Some(text.lines().take(TEXT_LINES).map(|l| l.replace('\t', "    ").chars().take(200).collect()).collect())
}

/// Builds the detail for one entry (blocking: run off the UI thread).
fn build(e: &Entry) -> Detail {
    let meta = std::fs::metadata(&e.path).ok();
    let link = std::fs::read_link(&e.path).ok();
    let preview = match e.kind {
        Kind::Folder => match std::fs::read_dir(&e.path) {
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
            Err(_) => Preview::Icon,
        },
        Kind::Image | Kind::Pdf | Kind::Video => Preview::Picture,
        Kind::Archive | Kind::Audio => Preview::Icon,
        _ if e.size == 0 => Preview::Text(Vec::new()),
        _ => read_text(&e.path).map(Preview::Text).unwrap_or(Preview::Icon),
    };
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
        preview,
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
        if !self.panel.open && self.panel.p.get() < 0.02 {
            self.panel.c.snap(0.0);
        }
        self.panel.open = true;
        self.panel.p.to_with(1.0, Preset::Glide);
        self.panel.c.to(1.0);
    }

    pub fn hide_panel(&mut self) {
        self.panel.open = false;
        // Content leaves first (SNAP), the pane closes without a bounce (CLOSE).
        self.panel.p.to_with(0.0, Preset::Close);
        self.panel.c.to(0.0);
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
        if (have && !self.panel.stale) || self.panel.want.as_ref() == Some(&e.path) {
            return;
        }
        self.panel.stale = false;
        self.panel.want = Some(e.path.clone());
        let crossfade = !have && self.panel.detail.is_some();
        cx.spawn(async move |this, cx| {
            let d = cx.background_executor().spawn(async move { build(&e) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.panel.want.as_ref() != Some(&d.path) {
                    return;
                }
                v.panel.want = None;
                v.panel.detail = Some(d);
                if crossfade {
                    v.panel.c.snap(0.0);
                    v.panel.c.to(1.0);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn panel_step(&mut self, dt: f32, reduce: bool) -> bool {
        let a = self.panel.p.step(dt, reduce);
        let b = self.panel.c.step(dt, reduce);
        if !a && !self.panel.open {
            self.panel.detail = None;
        }
        a || b
    }

    pub fn panel_settle(&mut self) {
        self.panel.p.settle();
        self.panel.c.settle();
    }

    /// How far the view's right edge has moved in for the pane.
    pub fn panel_shift(&self) -> f32 {
        self.panel.p.get().clamp(0.0, 1.05) * (PANEL_W + GAP)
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
        let p = self.panel.p.get().clamp(0.0, 1.05);
        if p < 0.003 && !self.panel.open {
            return None;
        }
        // Locked one GAP right of the view's right edge, so the pair moves as one piece.
        let x = vw - PAD - self.panel_shift() + GAP;
        let fh = body_h - PAD * 2.0;
        let c = self.panel.c.get().clamp(0.0, 1.0);
        let opacity = (c * ((p - 0.4) / 0.6).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        let multi = self.selected.len() > 1;
        let content = if multi { self.render_multi(fh, cx) } else { self.render_detail(fh, cx) };
        Some(
            div()
                .id("detail-panel")
                .absolute()
                .left(px(x))
                .top(px(PAD))
                .w(px(PANEL_W))
                .h(px(fh))
                .rounded(px(style::RADIUS_PANEL))
                .bg(style::tile())
                .border_1()
                .border_color(style::edge())
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                .on_mouse_down(MouseButton::Right, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                .child(div().absolute().top_0().left(px(style::RADIUS_PANEL)).right(px(style::RADIUS_PANEL)).h(px(1.0)).bg(style::bevel()))
                .child(div().size_full().opacity(opacity).mt(px((1.0 - c) * 6.0)).children(content))
                .into_any_element(),
        )
    }

    /// Several items selected: their count, total size and the actions that take many.
    fn render_multi(&mut self, fh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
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
                .w(px(PANEL_W - 2.0))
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
                .child(div().flex().items_end().gap(px(8.0)).child(dotmatrix::dot_text(&n.to_string(), 3.0, style::text(), style::dot_off_tile())).child(label(t("items_word"), style::muted())))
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

    fn render_detail(&mut self, fh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.panel.detail.as_ref()?;
        let path = d.path.clone();
        let preview_h = PREVIEW_H.min((fh * 0.34).max(90.0));
        let picture = match d.kind {
            Kind::Image if fsops::ext_of(&d.name) == "svg" || d.size < 40 << 20 => Some(d.path.clone()),
            Kind::Image | Kind::Pdf | Kind::Video => {
                let e = self.entries.iter().find(|e| e.path == path).cloned();
                e.and_then(|e| self.thumbs.get(&e, thumbs::X_LARGE))
            }
            _ => None,
        };
        let d = self.panel.detail.as_ref()?;
        let preview: AnyElement = match (&d.preview, picture) {
            (Preview::Picture, Some(p)) => img(p).size_full().object_fit(ObjectFit::Contain).into_any_element(),
            (Preview::Text(lines), _) if lines.is_empty() => label(t("empty_file"), style::faint()).into_any_element(),
            (Preview::Text(lines), _) => div()
                .id("text-preview")
                .size_full()
                .overflow_y_scroll()
                .p(px(10.0))
                .font_family(style::mono())
                .text_size(px(10.5))
                .line_height(px(14.0))
                .text_color(style::muted())
                .children(lines.iter().map(|l| div().h(px(14.0)).whitespace_nowrap().overflow_hidden().child(if l.is_empty() { " ".to_string() } else { l.clone() })))
                .into_any_element(),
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
            _ => icon(d.kind.icon(), 56.0, style::muted()).into_any_element(),
        };

        let (num, unit) = match (&d.preview, d.is_dir) {
            (Preview::Folder { dirs, files, .. }, true) => ((dirs + files).to_string(), t("items_word").to_string()),
            (_, true) => ("0".into(), t("items_word").to_string()),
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
        meta = meta.child(row("kind", t(d.kind.key()).to_string())).child(row("mime", d.mime.clone()));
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
                .w(px(PANEL_W - 2.0))
                .h(px(fh - 2.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .h(px(preview_h))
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
                .child(div().flex_1().min_h_0())
                .child(keys)
                .into_any_element(),
        )
    }
}
