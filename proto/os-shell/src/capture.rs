//! Screenshots and screen recordings after the take: the post-capture card in the Island and the
//! recording's state (the top bar and the Island's Live Activity show it). Picking and saving
//! screenshots is grab.rs; os-ctl records.
//!
//! Inbox commands: `/captured <path>` (a screenshot or recording was saved: its card), `/rec` (the
//! recording state file changed: `$XDG_RUNTIME_DIR/os/recording`, written by `os-ctl rec`: "<pid> <unix
//! start> <path>" while a segment records, "paused <seconds> <path>", "stopping <seconds> <path>") and
//! `/capture-error <reason>` (a capture failed: why, in the caption).
//!
//! The card: a thumbnail, what was saved (size, length), where, and keys: COPY, SAVE AS (the portal's
//! file chooser; the file moves there), FOLDER (os-files with the file selected), EDIT (satty, images),
//! ASK (an image goes to the composer as an image) and DELETE (to the trash). It hides by itself after
//! 8 s, stays while the pointer is on it and lingers 3 s after.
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
    /// "1920 × 1080 · 412 KB", "00:42 · 12.3 MB".
    pub detail: String,
    /// Hidden at this instant; None while the pointer is on it.
    pub until: Option<Instant>,
}

/// A screen recording: running, or paused between segments.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Recording {
    /// Unix seconds when it started (shifted by the time it was paused).
    pub since: u64,
    /// Paused, with this many seconds recorded.
    pub paused: Option<u64>,
}

impl Recording {
    /// Seconds recorded at `now` (unix seconds).
    pub fn seconds(&self, now: u64) -> u64 {
        self.paused.unwrap_or_else(|| now.saturating_sub(self.since))
    }
}

pub(crate) struct Capture {
    pub toast: Option<Toast>,
    pub recording: Option<Recording>,
    /// The length of the recording that is being finished ("stopping"), for its card.
    finished_secs: Option<u64>,
    /// The recording dot over everything (recdot.rs).
    pub dot: crate::recdot::Dot,
}

impl Capture {
    pub fn new() -> Self {
        let (recording, finished_secs) = read_state();
        Capture { toast: None, recording, finished_secs, dot: crate::recdot::Dot::new() }
    }
}

fn state_file() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("os/recording"))
}

/// What the state line says: a recording (if its recorder still runs, or it is paused), and the length
/// of one being finished.
fn parse_state(line: &str, alive: impl Fn(u32) -> bool, now: u64) -> (Option<Recording>, Option<u64>) {
    let mut it = line.split_whitespace();
    let (Some(first), Some(second)) = (it.next(), it.next().and_then(|s| s.parse::<u64>().ok())) else { return (None, None) };
    match first {
        "paused" => (Some(Recording { since: now.saturating_sub(second), paused: Some(second) }), None),
        "stopping" => (None, Some(second)),
        pid => match pid.parse::<u32>() {
            Ok(pid) if alive(pid) => (Some(Recording { since: second, paused: None }), None),
            _ => (None, None),
        },
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn read_state() -> (Option<Recording>, Option<u64>) {
    let Some(text) = state_file().and_then(|f| std::fs::read_to_string(f).ok()) else { return (None, None) };
    parse_state(&text, |pid| Path::new(&format!("/proc/{pid}")).exists(), unix_now())
}

/// "MM:SS" (hours roll into minutes).
fn mmss(s: u64) -> String {
    format!("{:02}:{:02}", (s / 60).min(999), s % 60)
}

/// The recording's time, as "MM:SS".
pub(crate) fn elapsed(rec: Recording) -> String {
    mmss(rec.seconds(unix_now()))
}

/// "413 KB", "12.3 MB", "1.1 GB".
fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    if b < 1e6 {
        format!("{} KB", (b / 1e3).ceil() as u64)
    } else if b < 1e9 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{:.1} GB", b / 1e9)
    }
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

/// A path quoted for sh.
pub(crate) fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// Where Save As puts the file: the chosen path, with the capture's extension when it has none.
fn save_target(chosen: &Path, from: &Path) -> PathBuf {
    match (chosen.extension(), from.extension()) {
        (None, Some(ext)) => chosen.with_extension(ext),
        _ => chosen.to_path_buf(),
    }
}

/// Moves a file (a copy and a delete across file systems). The file chooser already asked before
/// replacing a file that is there.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    std::fs::remove_file(from)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Copy,
    SaveAs,
    Folder,
    Edit,
    Ask,
    Delete,
}

impl Shell {
    /// `/captured <path>`: shows the card for a saved screenshot or recording.
    pub(crate) fn captured(&mut self, arg: &str) {
        let path = PathBuf::from(arg.trim());
        if !path.is_absolute() || !path.is_file() {
            log::warn!("[capture] no such file: {}", path.display());
            return;
        }
        let kind = kind_of(&path);
        let size = std::fs::metadata(&path).map(|m| size_text(m.len())).unwrap_or_default();
        let detail = match kind {
            Kind::Image => match image::image_dimensions(&path) {
                Ok((w, h)) => format!("{w} × {h} · {size}"),
                Err(_) => size,
            },
            Kind::Video => match self.capture.finished_secs.take() {
                Some(s) => format!("{} · {size}", mmss(s)),
                None => size,
            },
        };
        self.capture.toast = Some(Toast { path, kind, detail, until: Some(Instant::now() + TOAST_TTL) });
        self.fx(Fx::Notify, None);
    }

    /// `/rec`: re-reads the recording state (the top bar and the Island show it).
    pub(crate) fn recording_changed(&mut self) {
        let (rec, finishing) = read_state();
        self.capture.recording = rec;
        if finishing.is_some() {
            self.capture.finished_secs = finishing;
        }
    }

    /// `/capture-error <reason>` (os-ctl, grab.rs): why a capture did not happen, in the caption.
    pub(crate) fn capture_error(&mut self, reason: &str) {
        let key = match reason.trim() {
            "locked" => "cap_err_locked",
            "disk_full" => "cap_err_disk_full",
            "no_folder" => "cap_err_no_folder",
            "no_grim" => "cap_err_no_grim",
            "no_recorder" => "cap_err_no_recorder",
            "no_window" => "cap_err_no_window",
            "rec_failed" => "cap_err_rec_failed",
            "rec_died" => "cap_err_rec_died",
            "rec_empty" => "cap_err_rec_empty",
            "rec_join" => "cap_err_rec_join",
            "rec_busy" => "cap_err_rec_busy",
            _ => "cap_err_shot_failed",
        };
        self.show_caption(i18n::t("cap_err"), i18n::t(key), true, 6.0);
        self.fx(Fx::Error, None);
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

    /// The card's keys: EDIT only for images when satty is installed; ASK only for images.
    fn toast_actions(&self) -> Vec<Action> {
        let image = self.capture.toast.as_ref().map_or(false, |t| t.kind == Kind::Image);
        let mut out = vec![Action::Copy, Action::SaveAs, Action::Folder];
        if image && crate::bar::has("satty") {
            out.push(Action::Edit);
        }
        if image {
            out.push(Action::Ask);
        }
        out.push(Action::Delete);
        out
    }

    fn toast_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some((p, kind)) = self.capture.toast.as_ref().map(|t| (t.path.clone(), t.kind)) else { return };
        self.fx(Fx::MenuSelect, None);
        if action != Action::SaveAs {
            self.capture.toast = None;
        }
        match action {
            Action::Copy => {
                // An image goes in as image data, a recording as a file (pasted into file managers and chats).
                let cmd = match kind {
                    Kind::Image => format!("wl-copy --type image/png < {}", quote(&p)),
                    Kind::Video => format!("printf 'file://%s\\n' {} | wl-copy --type text/uri-list", quote(&p)),
                };
                apps::spawn(&cmd);
                self.show_caption(i18n::t("copied"), "", false, 1.5);
            }
            Action::SaveAs => self.save_capture_as(p, cx),
            Action::Folder if crate::bar::has("os-files") => apps::spawn(&format!("os-files {}", quote(&p))),
            Action::Folder => apps::spawn(&format!("xdg-open {}", quote(p.parent().unwrap_or(Path::new("/"))))),
            // satty saves over the screenshot and copies the result on save.
            Action::Edit => apps::spawn(&format!("satty --filename {f} --output-filename {f} --early-exit --copy-command wl-copy", f = quote(&p))),
            Action::Ask => self.attach(p),
            Action::Delete => {
                // To the trash (undoable in Files); removed only where there is no trash.
                let trashed = std::process::Command::new("gio").arg("trash").arg(&p).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
                if !trashed {
                    let _ = std::fs::remove_file(&p);
                }
                if kind == Kind::Video {
                    let _ = std::fs::remove_file(thumb_of(&p, kind));
                }
                self.show_caption(i18n::t(if trashed { "capture_trashed" } else { "capture_deleted" }), "", false, 2.0);
            }
        }
    }

    /// SAVE AS: the portal's file chooser at the capture's folder; the file moves where the user says.
    fn save_capture_as(&mut self, from: PathBuf, cx: &mut Context<Self>) {
        if let Some(t) = self.capture.toast.as_mut() {
            t.until = None;
        }
        let dir = from.parent().map(Path::to_path_buf).unwrap_or_else(crate::home_dir);
        let name = from.file_name().map(|n| n.to_string_lossy().into_owned());
        let chosen = cx.prompt_for_new_path(&dir, name.as_deref());
        cx.spawn(async move |this, cx| {
            let picked = chosen.await.ok().and_then(Result::ok).flatten();
            let _ = this.update(cx, |shell, cx| {
                let linger = Some(Instant::now() + TOAST_LINGER);
                let moved = picked.map(|to| save_target(&to, &from)).map(|to| move_file(&from, &to).map(|()| to));
                match moved {
                    Some(Ok(to)) => {
                        if kind_of(&from) == Kind::Video {
                            let _ = std::fs::rename(thumb_of(&from, Kind::Video), thumb_of(&to, Kind::Video));
                        }
                        if let Some(t) = shell.capture.toast.as_mut().filter(|t| t.path == from) {
                            t.path = to.clone();
                        }
                        shell.show_caption(i18n::t("capture_saved"), &crate::mention::display_path(&to, &crate::home_dir()), false, 2.5);
                    }
                    Some(Err(e)) => shell.capture_error(crate::grab::io_reason(&e)),
                    None => {}
                }
                if let Some(t) = shell.capture.toast.as_mut() {
                    t.until = linger;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The card: thumbnail, what was saved and where, and the action keys.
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
                Action::SaveAs => (Icon::Download, "capture_save_as"),
                Action::Folder => (Icon::FolderOpen, "capture_folder"),
                Action::Edit => (Icon::Rename, "capture_annotate"),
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
                // ASK hands it to the agent: the agent's blue.
                .child(icon(glyph, 15.0, if a == Action::Ask { style::agent() } else { style::muted() }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.toast_action(a, cx);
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
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(t.detail.clone()))
                            .child(div().truncate().font_family(style::sans()).text_size(px(11.0)).text_color(style::faint()).child(folder)),
                    ),
            )
            .child(div().flex_none().flex().items_center().gap(px(4.0)).children(self.toast_actions().into_iter().enumerate().map(|(i, a)| key(i, a))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_state_running_paused_stopping() {
        let now = 1764770100;
        assert_eq!(parse_state("4242 1764770000 /home/u/Videos/Recordings/a.mp4\n", |_| true, now), (Some(Recording { since: 1764770000, paused: None }), None));
        assert_eq!(parse_state("4242 1764770000 /x.mp4", |_| false, now), (None, None));
        let (paused, _) = parse_state("paused 75 /x.mp4", |_| false, now);
        assert_eq!(paused.map(|r| r.seconds(now + 30)), Some(75));
        assert_eq!(parse_state("stopping 42 /x.mp4", |_| true, now), (None, Some(42)));
        assert_eq!(parse_state("garbage", |_| true, now), (None, None));
        assert_eq!(parse_state("", |_| true, now), (None, None));
        assert_eq!(Recording { since: now - 61, paused: None }.seconds(now), 61);
        assert_eq!(mmss(61), "01:01");
        assert_eq!(elapsed(Recording { since: u64::MAX, paused: None }), "00:00");
    }

    #[test]
    fn kinds_thumbnails_sizes() {
        assert_eq!(kind_of(Path::new("/p/Screenshot.png")), Kind::Image);
        assert_eq!(kind_of(Path::new("/v/Recording.MP4")), Kind::Video);
        assert_eq!(kind_of(Path::new("/v/Recording.mkv")), Kind::Video);
        assert_eq!(thumb_of(Path::new("/p/a.png"), Kind::Image), PathBuf::from("/p/a.png"));
        assert!(thumb_of(Path::new("/v/Recording_1.mp4"), Kind::Video).ends_with("os/capture/Recording_1.png"));
        assert_eq!(size_text(412_300), "413 KB");
        assert_eq!(size_text(12_340_000), "12.3 MB");
        assert_eq!(size_text(1_100_000_000), "1.1 GB");
    }

    #[test]
    fn save_as_keeps_the_extension_and_moves() {
        assert_eq!(save_target(Path::new("/d/notes"), Path::new("/p/a.png")), PathBuf::from("/d/notes.png"));
        assert_eq!(save_target(Path::new("/d/notes.jpg"), Path::new("/p/a.png")), PathBuf::from("/d/notes.jpg"));
        let dir = std::env::temp_dir().join(format!("os-capture-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&a, b"x").unwrap();
        move_file(&a, &b).unwrap();
        assert!(!a.exists() && std::fs::read(&b).unwrap() == b"x");
        std::fs::remove_file(&b).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn quoting_survives_quotes() {
        assert_eq!(quote(Path::new("/a/it's.png")), r"'/a/it'\''s.png'");
    }
}
