//! Screenshots and screen recordings (`os-ctl shot|rec|ask`). os-ctl does the capturing; the shell shows
//! the result as a toast segment in the Island (thumbnail and actions: copy, open, annotate, ask, delete)
//! and the recording state in the top bar.
//!
//! Inbox commands: `/captured <path>` (a screenshot or recording was saved) and `/rec` (the recording
//! state file changed: `$XDG_RUNTIME_DIR/os/recording`, "<pid> <unix start> <path>", written by
//! `os-ctl rec` while a recorder runs).
use crate::fx::Fx;
use crate::island::Target;
use crate::{apps, i18n, style, Shell};
use gpui::{div, img, prelude::*, px, AnyElement, Context, MouseButton, ObjectFit, StyledImage};
use os_ui::icons::{icon, tip, Icon};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const TOAST_H: f32 = 76.0;
const THUMB_W: f32 = 96.0;
const THUMB_H: f32 = 56.0;
const ACTION: f32 = 30.0;
/// How long a toast stays without the pointer on it, and after the pointer leaves it.
const TOAST_TTL: Duration = Duration::from_secs(8);
const TOAST_LINGER: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Kind {
    Image,
    Video,
}

/// A capture that was just saved.
pub(crate) struct Toast {
    pub path: PathBuf,
    pub kind: Kind,
    /// Hidden at this instant; None while the pointer is on it.
    pub until: Option<Instant>,
}

/// A running screen recording.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Recording {
    /// Unix seconds when it started.
    pub since: u64,
}

pub(crate) struct Capture {
    pub toast: Option<Toast>,
    pub recording: Option<Recording>,
}

fn state_file() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("os/recording"))
}

/// The recording state file's line, if the recorder process still runs.
fn parse_state(line: &str, alive: impl Fn(u32) -> bool) -> Option<Recording> {
    let mut it = line.split_whitespace();
    let pid: u32 = it.next()?.parse().ok()?;
    let since: u64 = it.next()?.parse().ok()?;
    alive(pid).then_some(Recording { since })
}

/// Reads the recording state (at start and on `/rec`).
pub(crate) fn read_recording() -> Option<Recording> {
    let text = std::fs::read_to_string(state_file()?).ok()?;
    parse_state(&text, |pid| Path::new(&format!("/proc/{pid}")).exists())
}

/// Seconds since a recording started, as "MM:SS" (hours roll into minutes).
pub(crate) fn elapsed(rec: Recording) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let s = now.saturating_sub(rec.since);
    format!("{:02}:{:02}", (s / 60).min(999), s % 60)
}

fn kind_of(path: &Path) -> Kind {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("mp4" | "mkv" | "webm") => Kind::Video,
        _ => Kind::Image,
    }
}

/// A recording's thumbnail (os-ctl writes it with ffmpeg); an image is its own thumbnail.
fn thumb_of(path: &Path, kind: Kind) -> PathBuf {
    match kind {
        Kind::Image => path.to_path_buf(),
        Kind::Video => {
            let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::home_dir().join(".cache"));
            cache.join("os/capture").join(path.file_stem().unwrap_or_default()).with_extension("png")
        }
    }
}

fn q(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Copy,
    Open,
    Annotate,
    Ask,
    Delete,
}

impl Shell {
    /// `/captured <path>`: shows the toast for a saved screenshot or recording.
    pub(crate) fn captured(&mut self, arg: &str) {
        let path = PathBuf::from(arg.trim());
        if !path.is_absolute() || !path.exists() {
            log::warn!("[capture] no such file: {}", path.display());
            return;
        }
        let kind = kind_of(&path);
        self.capture.toast = Some(Toast { path, kind, until: Some(Instant::now() + TOAST_TTL) });
        self.fx(Fx::Notify, None);
    }

    /// `/rec`: re-reads the recording state (the top bar shows it).
    pub(crate) fn recording_changed(&mut self) {
        self.capture.recording = read_recording();
    }

    pub(crate) fn toast_visible(&self) -> bool {
        self.capture.toast.as_ref().map_or(false, |t| t.until.map_or(true, |u| Instant::now() < u))
    }

    /// When a toast hides by itself (the dock wakes then): the capture's or a notification's.
    pub(crate) fn toast_wake(&self) -> Option<Instant> {
        [self.capture.toast.as_ref().and_then(|t| t.until), self.note_toast_wake()].into_iter().flatten().min()
    }

    /// The Island's toast segment holds a fresh capture, else a notification (notices.rs).
    pub(crate) fn toast_target(&self) -> Option<Target> {
        if !self.toast_visible() {
            return self.note_toast_target();
        }
        Some(Target::new(self.toast_actions().len() as f32 * (ACTION + 4.0) + THUMB_W + 300.0, TOAST_H, style::RADIUS))
    }

    /// The toast's keys: annotate only for images and when an annotator (satty) is installed.
    fn toast_actions(&self) -> Vec<Action> {
        let image = self.capture.toast.as_ref().map_or(false, |t| t.kind == Kind::Image);
        let mut out = vec![Action::Copy, Action::Open];
        if image && crate::bar::has("satty") {
            out.push(Action::Annotate);
        }
        out.extend([Action::Ask, Action::Delete]);
        out
    }

    fn toast_action(&mut self, action: Action) {
        let Some(toast) = self.capture.toast.take() else { return };
        let (p, kind) = (toast.path, toast.kind);
        self.fx(Fx::MenuSelect, None);
        match action {
            Action::Copy => {
                // An image goes in as image data, a recording as a file (pasted into file managers and chats).
                let cmd = match kind {
                    Kind::Image => format!("wl-copy --type image/png < {}", q(&p)),
                    Kind::Video => format!("printf 'file://%s\\n' {} | wl-copy --type text/uri-list", q(&p)),
                };
                apps::spawn(&cmd);
                self.show_caption(i18n::t("copied"), "", false, 1.5);
            }
            Action::Open => apps::spawn(&format!("xdg-open {}", q(&p))),
            // satty saves over the screenshot and copies the result on save.
            Action::Annotate => apps::spawn(&format!("satty --filename {f} --output-filename {f} --early-exit --copy-command wl-copy", f = q(&p))),
            Action::Ask => self.attach(p),
            Action::Delete => {
                let _ = std::fs::remove_file(&p);
                if kind == Kind::Video {
                    let _ = std::fs::remove_file(thumb_of(&p, kind));
                }
            }
        }
    }

    /// The toast: thumbnail, what was saved and where, and the action keys.
    pub(crate) fn render_toast(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.capture.toast.as_ref().filter(|_| self.toast_visible()) else { return self.render_note_toast(cx) };
        let thumb = thumb_of(&t.path, t.kind);
        let placeholder = move || div().size_full().flex().items_center().justify_center().child(icon(Icon::Video, 18.0, style::faint())).into_any_element();
        let title = i18n::t(if t.kind == Kind::Image { "capture_shot" } else { "capture_recording" });
        let name = t.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let folder = t.path.parent().map(|d| crate::mention::display_path(d, &crate::home_dir())).unwrap_or_default();
        let key = |i: usize, a: Action| {
            let (glyph, label) = match a {
                Action::Copy => (Icon::Copy, "capture_copy"),
                Action::Open => (Icon::ExternalLink, "capture_open"),
                Action::Annotate => (Icon::Rename, "capture_annotate"),
                Action::Ask => (Icon::Ask, "capture_ask"),
                Action::Delete => (Icon::Trash, "capture_delete"),
            };
            div()
                .id(("toast-key", i))
                .flex_none()
                .size(px(ACTION))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.0))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .tooltip(tip(i18n::t(label)))
                .child(icon(glyph, 15.0, style::muted()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.toast_action(a);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        };
        div()
            .id("capture-toast")
            .size_full()
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            // The pointer on the toast keeps it; it lingers a moment after the pointer leaves.
            .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                if let Some(t) = this.capture.toast.as_mut() {
                    t.until = if *hovered { None } else { Some(Instant::now() + TOAST_LINGER) };
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(THUMB_W))
                    .h(px(THUMB_H))
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .bg(style::key())
                    .border_1()
                    .border_color(style::edge())
                    .child(img(thumb).size_full().object_fit(ObjectFit::Cover).with_fallback(placeholder)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(title))
                    .child(div().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(name))
                    .child(div().truncate().font_family(style::sans()).text_size(px(11.0)).text_color(style::faint()).child(folder)),
            )
            .child(div().flex_none().flex().items_center().gap(px(4.0)).children(self.toast_actions().into_iter().enumerate().map(|(i, a)| key(i, a))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_state_needs_a_live_recorder() {
        assert_eq!(parse_state("4242 1764770000 /home/u/Videos/Recordings/a.mp4\n", |_| true), Some(Recording { since: 1764770000 }));
        assert_eq!(parse_state("4242 1764770000 /x.mp4", |_| false), None);
        assert_eq!(parse_state("garbage", |_| true), None);
    }

    #[test]
    fn kinds_and_thumbnails() {
        assert_eq!(kind_of(Path::new("/p/Screenshot.png")), Kind::Image);
        assert_eq!(kind_of(Path::new("/v/Recording.MP4")), Kind::Video);
        assert_eq!(thumb_of(Path::new("/p/a.png"), Kind::Image), PathBuf::from("/p/a.png"));
        assert!(thumb_of(Path::new("/v/Recording_1.mp4"), Kind::Video).ends_with("os/capture/Recording_1.png"));
        assert_eq!(elapsed(Recording { since: u64::MAX }), "00:00");
    }
}
