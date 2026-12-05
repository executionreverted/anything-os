//! os-scroll: the floating reader for a document the agent wrote (a scroll; os-docs keeps it in
//! ~/artifacts/docs/<id>/). `os-scroll <id>` opens the newest version on a paper sheet: a calm reading
//! column (headings, lists, checklists, quotes, code, tables) under a small header with the title, the
//! version and its time, and four icon keys: pin to keep, show in Files, copy the Markdown, close.
//! Esc or the close key dismisses it; the document stays (the artifacts key on the orb lists it).
//!
//! It watches the document's meta.json (inotify, no polling): a new version shows at once and the
//! blocks it brought are marked for a moment (a still mark under reduce motion or turbo). One window per
//! document: a second `os-scroll <id>` exits while the first is open. Hyprland floats and centres it
//! (window rule `os-scroll` in /etc/os/hypr/hyprland.lua). Frames are drawn only while a mark fades.
mod i18n;
mod sheet;
#[cfg(test)]
mod shot;

use gpui::{
    div, point, prelude::*, px, size, App, Bounds, ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseButton, ScrollHandle, TitlebarOptions,
    Window, WindowBounds, WindowOptions,
};
use i18n::t;
use os_ui::md;
use os_docs::{Meta, Store};
use os_ui::icons::Icon;
use os_ui::kit::{self, Key};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long the blocks a new version brought stay marked.
const MARK: Duration = Duration::from_millis(2400);
/// How long the copy key shows its check.
const COPIED: Duration = Duration::from_millis(1200);
/// One arrow key's scroll (px).
const STEP: f32 = 64.0;

struct Scroll {
    store: Store,
    id: String,
    meta: Meta,
    version: u32,
    text: String,
    blocks: Vec<md::Block>,
    /// Which blocks the last update brought, and when it came.
    marks: Vec<bool>,
    marked: Option<Instant>,
    copied: Option<Instant>,
    /// A timer will redraw (a still mark or the copy check ends).
    timer: bool,
    /// The document is gone: the window closes at the next frame.
    gone: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl Scroll {
    fn new(store: Store, id: String, meta: Meta, version: u32, text: String, cx: &mut Context<Self>) -> Self {
        let blocks = md::parse(&text);
        Scroll { store, id, meta, version, text, marks: vec![false; blocks.len()], blocks, marked: None, copied: None, timer: false, gone: false, focus: cx.focus_handle(), scroll: ScrollHandle::new() }
    }

    /// The document changed on disk: a new version is shown with what it brought marked; a pin or a
    /// rename only updates the header.
    fn reload(&mut self, cx: &mut Context<Self>) {
        match self.store.read(&self.id, None) {
            Ok((meta, version, text)) => {
                if version != self.version || text != self.text {
                    let blocks = md::parse(&text);
                    self.marks = md::changed(&self.blocks, &blocks);
                    self.marked = self.marks.iter().any(|m| *m).then(Instant::now);
                    self.blocks = blocks;
                    self.text = text;
                    self.version = version;
                }
                self.meta = meta;
            }
            Err(_) => self.gone = !self.store.dir(&self.id).is_ok_and(|d| d.join("meta.json").exists()),
        }
        cx.notify();
    }

    fn still() -> bool {
        let look = os_ui::look::look();
        look.reduce_motion || look.turbo
    }

    /// The mark's strength now (0 when none): it fades out, or holds still and then goes at once.
    fn mark_alpha(&self) -> f32 {
        let Some(at) = self.marked else { return 0.0 };
        let p = at.elapsed().as_secs_f32() / MARK.as_secs_f32();
        if p >= 1.0 {
            0.0
        } else if Self::still() {
            1.0
        } else {
            // Holds for the first third, then eases out.
            let q = ((p - 0.33) / 0.67).clamp(0.0, 1.0);
            1.0 - q * q * (3.0 - 2.0 * q)
        }
    }

    /// Redraws once after `after` (no frames meanwhile).
    fn wake_in(&mut self, after: Duration, cx: &mut Context<Self>) {
        if self.timer {
            return;
        }
        self.timer = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |v, cx| {
                v.timer = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        if let Ok(meta) = self.store.set_pinned(&self.id, !self.meta.pinned) {
            self.meta = meta;
            tell_shell("/artifacts-reload");
        }
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.text.clone()));
        self.copied = Some(Instant::now());
        cx.notify();
    }

    fn show_in_files(&self) {
        if let Ok(path) = self.store.version_path(&self.id, self.version) {
            spawn(Command::new("os-files").arg(path));
        }
    }

    fn scroll_by(&mut self, dy: f32, cx: &mut Context<Self>) {
        let (now, max) = (self.scroll.offset(), self.scroll.max_offset());
        let y = (f32::from(now.y) - dy).clamp(-f32::from(max.y), 0.0);
        self.scroll.set_offset(point(now.x, px(y)));
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let page = f32::from(self.scroll.bounds().size.height) - 2.0 * STEP;
        match ks.key.as_str() {
            "escape" => window.remove_window(),
            "w" if ks.modifiers.control => window.remove_window(),
            "c" if ks.modifiers.control => self.copy(cx),
            "up" | "k" => self.scroll_by(-STEP, cx),
            "down" | "j" => self.scroll_by(STEP, cx),
            "pageup" => self.scroll_by(-page.max(STEP), cx),
            "pagedown" | "space" => self.scroll_by(if ks.modifiers.shift { -page.max(STEP) } else { page.max(STEP) }, cx),
            "home" => self.scroll_by(f32::MIN / 4.0, cx),
            "end" => self.scroll_by(f32::MAX / 4.0, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// os-files' header: the focus dot, the document with its version and time as quiet info, pin
    /// (latched while pinned), show in Files, copy (latched for a moment once copied), the window keys.
    /// Dragging the strip moves the window.
    fn header(&self, focused: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let copied = self.copied.is_some_and(|c| c.elapsed() < COPIED);
        let pinned = self.meta.pinned;
        kit::title_strip(focused)
            .id("head")
            .on_mouse_down(MouseButton::Left, |_e, window, _cx| window.start_window_move())
            .child(kit::doc_name(Icon::ScrollText, self.meta.title.clone()))
            .child(kit::quiet(format!("v{}", self.version)))
            .child(kit::quiet(stamp(self.meta.updated)))
            .child(kit::spacer())
            .child(
                kit::cluster()
                    .child(Key::new("pin", if pinned { Icon::PinOff } else { Icon::Pin }, if pinned { t("unpin") } else { t("pin") }).on(pinned).el().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            cx.stop_propagation();
                            this.toggle_pin(cx);
                        }),
                    ))
                    .child(Key::new("files", Icon::FolderOpen, t("files")).el().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            cx.stop_propagation();
                            this.show_in_files();
                        }),
                    ))
                    .child(Key::new("copy", if copied { Icon::Check } else { Icon::Copy }, if copied { t("copied") } else { t("copy") }).keys("CTRL C").on(copied).el().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            cx.stop_propagation();
                            this.copy(cx);
                        }),
                    )),
            )
            .child(kit::window_keys())
    }
}

impl gpui::Render for Scroll {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.gone {
            window.remove_window();
        }
        let alpha = self.mark_alpha();
        if alpha <= 0.0 {
            self.marked = None;
        } else if Self::still() {
            let left = MARK.saturating_sub(self.marked.map_or(MARK, |m| m.elapsed()));
            self.wake_in(left + Duration::from_millis(20), cx);
        } else {
            window.request_animation_frame();
        }
        if let Some(c) = self.copied {
            match COPIED.checked_sub(c.elapsed()) {
                Some(left) => self.wake_in(left + Duration::from_millis(20), cx),
                None => self.copied = None,
            }
        }
        let body = sheet::render(&self.blocks, &self.marks, alpha);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(os_ui::chrome::window_fill())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(self.header(window.is_window_active(), cx))
            .child(
                // The sheet: os-files' pane on the padded body, printed paper in every theme.
                div().flex_1().min_h_0().p(px(kit::m::BODY_PAD)).child(kit::pane().size_full().overflow_hidden().bg(sheet::paper()).border_color(sheet::seam()).child(
                    div().id("sheet").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(div().w_full().flex().justify_center().child(body)),
                )),
            )
    }
}

/// "14:05" today, "4 Dec 14:05" before.
fn stamp(ts: u64) -> String {
    use chrono::{Datelike, Local};
    let Some(d) = chrono::DateTime::from_timestamp(ts as i64, 0).map(|d| d.with_timezone(&Local)) else { return String::new() };
    if d.date_naive() == Local::now().date_naive() {
        d.format("%H:%M").to_string()
    } else {
        format!("{} {} {}", d.day(), i18n::months_short()[d.month0() as usize], d.format("%H:%M"))
    }
}

/// Starts a program and reaps it on its own thread (no zombie, the UI never waits).
fn spawn(cmd: &mut Command) {
    if let Ok(mut child) = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Appends a slash command to the shell's inbox (under its lock, as os-mcp does).
fn tell_shell(line: &str) {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let path = home().join(".local/state/os-shell/inbox");
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else { return };
    // SAFETY: flock on a file descriptor this function owns.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0 {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// Holds this document's lock for the life of the process; false when another window has it.
fn only_window(id: &str) -> bool {
    use std::os::fd::AsRawFd;
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("os")).unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&dir);
    let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(format!("scroll-{id}.lock"))) else { return true };
    // SAFETY: flock on a file descriptor this function owns; the file is leaked to keep the lock.
    let held = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    if held {
        std::mem::forget(f);
    }
    held
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let Some(id) = std::env::args().nth(1).filter(|a| !a.starts_with('-')) else {
        eprintln!("{}", t("usage"));
        std::process::exit(2);
    };
    let store = Store::open_default();
    let (meta, version, text) = match store.read(&id, None) {
        Ok(doc) => doc,
        Err(e) => {
            eprintln!("os-scroll: {e}");
            std::process::exit(1);
        }
    };
    if !only_window(&id) {
        return;
    }
    let watched = store.meta_path(&id).ok();
    gpui_platform::application().run(move |cx: &mut App| {
        os_ui::look::watch(cx);
        let bounds = Bounds::centered(None, size(px(720.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some(format!("{}: {}", t("title"), meta.title).into()), ..Default::default() }),
            app_id: Some("os-scroll".into()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let window = cx
            .open_window(options, |window, cx| {
                let view = cx.new(|cx| Scroll::new(store, id.clone(), meta.clone(), version, text.clone(), cx));
                window.focus(&view.read(cx).focus.clone(), cx);
                view
            })
            .expect("could not open the scroll window");
        // A new version (or a pin, a rename, a delete) wakes the view; nothing runs in between.
        if let Some(path) = watched.clone() {
            let (tx, rx) = async_channel::bounded::<()>(1);
            if os_ui::fswatch::spawn(vec![path], move || {
                let _ = tx.try_send(());
            })
            .is_ok()
            {
                cx.spawn(async move |cx| {
                    while rx.recv().await.is_ok() {
                        // Let a burst of writes settle (the version file, then meta.json).
                        cx.background_executor().timer(Duration::from_millis(60)).await;
                        let _ = window.update(cx, |view, _w, cx| view.reload(cx));
                    }
                })
                .detach();
            }
        }
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
