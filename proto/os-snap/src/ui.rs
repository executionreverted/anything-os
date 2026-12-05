//! The small parts every os-snap window shares: the toolbar key, labels, the status line's message,
//! side effects run off the UI thread (the clipboard, a program started and reaped).
use gpui::{div, prelude::*, px, SharedString};
use os_ui::icons::{icon, tip_keys, Icon};
use os_ui::style;
use std::io::Write;
use std::process::{Command, Stdio};

pub const KEY: f32 = 30.0;

pub fn label(text: impl Into<SharedString>, color: gpui::Rgba) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

/// An icon key of a toolbar (os-view's): its words and keys in the tooltip. `on`: the selected tool.
pub fn key(id: impl Into<gpui::ElementId>, ic: Icon, tip: &'static str, keys: &'static str, enabled: bool, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(KEY))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.0))
        .when(on, |d| d.bg(style::key()))
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
        .tooltip(tip_keys(tip, keys))
        .child(icon(ic, 16.0, if on { style::text() } else if enabled { style::muted() } else { style::faint() }))
}

/// A thin gap between groups of keys.
pub fn gap() -> gpui::Div {
    div().flex_none().w(px(8.0))
}

/// A text key (the confirm row's): sans, the key's well; `strong` takes the action fill.
pub fn text_key(id: impl Into<gpui::ElementId>, text: &'static str, strong: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(26.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(8.0))
        .cursor_pointer()
        .font_family(style::sans())
        .text_size(px(style::size::SMALL))
        .when(strong, |d| d.bg(style::accent()).text_color(style::accent_ink()))
        .when(!strong, |d| d.bg(style::key()).text_color(style::text()).hover(|s| s.bg(style::key_hover())))
        .child(text)
}

/// Starts a program and reaps it on its own thread (nothing waits on the UI thread).
pub fn spawn(prog: &str, args: &[&std::ffi::OsStr]) -> std::io::Result<()> {
    let mut child = Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Puts `bytes` on the clipboard as `mime` (wl-copy keeps serving it after we are gone).
pub fn copy(bytes: Vec<u8>, mime: &str) -> Result<(), &'static str> {
    let mut child = Command::new("wl-copy").args(["--type", mime]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "no_wl_copy",
        _ => "failed",
    })?;
    let mut stdin = child.stdin.take().ok_or("failed")?;
    std::thread::spawn(move || {
        let _ = stdin.write_all(&bytes);
        drop(stdin);
        let _ = child.wait();
    });
    Ok(())
}

/// The shell's process runs (it draws the capture picker and the recording dot).
pub fn shell_up() -> bool {
    let uid = unsafe { libc::getuid() };
    Command::new("pgrep").args(["-u", &uid.to_string(), "-x", "os-shell"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// A home path shown with `~`.
pub fn tilde(p: &std::path::Path) -> String {
    let home = crate::fsops::home();
    match p.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}
