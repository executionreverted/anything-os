//! os-snap: the OS screenshot and screen-recording tool.
//!
//!   os-snap FILE                    annotate a shot (the shell opens its region shots here)
//!   os-snap                         the launcher: region, window or screen, now or after a delay; record
//!   os-snap --capture MODE [--delay SECONDS]   capture (region | window | screen), then annotate
//!   os-snap --pin FILE              a shot pinned over every workspace
//!   os-snap --rec-control           the recording's floating control (without the shell)
//!   os-snap --rec-engine            prints the recorder os-ctl rec uses (exit 1: none installed)
//!   os-snap --rec-exec ...          becomes the recorder for one segment (os-ctl rec runs it)
//!
//! Editor keys: A R E P T H B N C O tools (arrow, box, ellipse, pen, text, highlight, pixelate, step,
//! crop, read text), 1-4 colours, Q find codes, Ctrl+Z / Ctrl+Shift+Z undo and redo, Ctrl+C copy,
//! Ctrl+S save, Ctrl+P pin, Shift+A ask the agent, Esc close.
#[path = "../../os-files/src/fsops.rs"]
#[allow(dead_code)]
mod fsops;

mod capture;
mod control;
mod editor;
mod i18n;
mod launcher;
mod model;
mod ocr;
mod paths;
mod pin;
mod qr;
mod rec;
mod render;
#[cfg(test)]
mod shot;
mod ui;

use gpui::{prelude::*, px, App, Bounds, RenderImage, TitlebarOptions, WindowBounds, WindowOptions};
use std::path::PathBuf;
use std::sync::Arc;

fn options(cx: &App, w: f32, h: f32, app_id: &str, title: &str) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, gpui::size(px(w), px(h)), cx))),
        titlebar: Some(TitlebarOptions { title: Some(title.to_string().into()), ..Default::default() }),
        app_id: Some(app_id.to_string()),
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}

/// A picture as straight RGBA.
fn load(path: &std::path::Path) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::open(path).map_err(|e| e.to_string())?.to_rgba8();
    let (w, h) = img.dimensions();
    Ok((img.into_raw(), w, h))
}

/// The editor's window size for a `w`×`h` shot.
fn editor_size(w: u32, h: u32) -> (f32, f32) {
    let (w, h) = (w as f32, h as f32);
    // The shot, its stage margin, the padded body with the rail, the strip and the status bar.
    ((w + 40.0 + 30.0 + 12.0 * 3.0 + 2.0).clamp(960.0, 1440.0), (h + 40.0 + editor::HEADER_H + editor::STATUS_H + 12.0 * 2.0 + 2.0).clamp(560.0, 920.0))
}

/// Opens the editor on a picture in a new window.
pub fn open_editor(path: PathBuf, cx: &mut App) -> Result<(), String> {
    let (rgba, w, h) = load(&path)?;
    let (ww, wh) = editor_size(w, h);
    let mut o = options(cx, ww, wh, "os-snap", &path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Screenshot".into()));
    o.window_min_size = Some(gpui::size(px(760.0), px(420.0)));
    cx.open_window(o, move |window, cx| {
        let view = cx.new(|cx| editor::Editor::new(Some(path), rgba, w, h, window, cx));
        window.focus(&view.read(cx).focus.clone(), cx);
        view
    })
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn open_pin(path: PathBuf, cx: &mut App) -> Result<(), String> {
    let (rgba, w, h) = load(&path)?;
    let mut bgra = rgba;
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let img = image::RgbaImage::from_raw(w, h, bgra).ok_or("bad picture")?;
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(img)]));
    let (pw, ph) = pin::size_for(w, h);
    cx.open_window(options(cx, pw, ph, "os-snap-pin", "Pinned shot"), move |window, cx| {
        let view = cx.new(|cx| pin::Pin::new(image.clone(), cx));
        window.focus(&view.read(cx).focus.clone(), cx);
        view
    })
    .map(|_| ())
    .map_err(|e| e.to_string())
}

enum Start {
    Launcher,
    Edit(PathBuf),
    Pin(PathBuf),
    Control,
}

fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(String::as_str)
}

/// The picture to edit: the first plain argument (`os-snap FILE`, a path or a file:// URI; os-files'
/// "Edit picture" and "Open with" start it this way).
fn file_arg(args: &[String]) -> Option<PathBuf> {
    args.iter().skip(1).find(|a| !a.starts_with("--")).map(|a| a.strip_prefix("file://").map(fsops::uri_decode).unwrap_or_else(|| PathBuf::from(a)))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "usage: os-snap [FILE]\n       os-snap --capture region|window|screen [--delay SECONDS]\n       os-snap --pin FILE\n       os-snap --rec-control | --rec-engine\n  Annotates a screenshot (arrows, boxes, text, steps, highlight, pixelate, crop), reads its text and codes,\n  copies, saves to ~/Pictures/Screenshots, pins it or asks the agent about it."
        );
        return;
    }
    if args.iter().any(|a| a == "--rec-exec") {
        std::process::exit(rec::exec(&args));
    }
    if args.iter().any(|a| a == "--rec-engine") {
        match rec::choose(std::env::var("OS_SNAP_RECORDER").ok().as_deref(), rec::on_path) {
            Some(e) => println!("{}", e.program()),
            None => std::process::exit(1),
        }
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let start = if let Some(mode) = arg_after(&args, "--capture") {
        let Some(mode) = capture::Mode::parse(mode) else {
            eprintln!("os-snap: --capture region|window|screen");
            std::process::exit(2);
        };
        let delay = arg_after(&args, "--delay").and_then(|d| d.parse::<u64>().ok()).unwrap_or(0).min(60);
        match capture::take(mode, std::time::Duration::from_secs(delay)) {
            Ok(capture::Taken::Shot(p)) => Start::Edit(p),
            Ok(_) => return,
            Err(e) => {
                eprintln!("os-snap: {e}");
                std::process::exit(1);
            }
        }
    } else if let Some(p) = arg_after(&args, "--pin") {
        Start::Pin(PathBuf::from(p))
    } else if args.iter().any(|a| a == "--rec-control") {
        Start::Control
    } else {
        match file_arg(&args) {
            Some(p) => Start::Edit(p),
            None => Start::Launcher,
        }
    };
    gpui_platform::application().run(move |cx: &mut App| {
        os_ui::look::watch(cx);
        os_ui::input::bind_keys(cx);
        let opened = match &start {
            Start::Edit(p) => open_editor(p.clone(), cx),
            Start::Pin(p) => open_pin(p.clone(), cx),
            Start::Control => cx
                .open_window(options(cx, control::W, control::H, "os-snap-rec", "Recording"), |window, cx| cx.new(|cx| control::Control::new(window, cx)))
                .map(|_| ())
                .map_err(|e| e.to_string()),
            Start::Launcher => cx
                .open_window(options(cx, launcher::W, launcher::H, "os-snap", i18n::t("title")), |window, cx| {
                    let view = cx.new(launcher::Launcher::new);
                    window.focus(&view.read(cx).focus.clone(), cx);
                    view
                })
                .map(|_| ())
                .map_err(|e| e.to_string()),
        };
        if let Err(e) = opened {
            eprintln!("os-snap: {e}");
            cx.quit();
            return;
        }
        // The launcher hands over to an editor: the app ends with its last window.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_windows_fit_the_shot() {
        assert_eq!(editor_size(300, 200), (960.0, 560.0));
        assert_eq!(editor_size(1100, 600), (1208.0, 744.0));
        assert_eq!(editor_size(3840, 2160), (1440.0, 920.0));
    }

    #[test]
    fn a_plain_argument_opens_that_picture() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(file_arg(&a(&["os-snap", "/h/Pictures/cat.jpg"])), Some(PathBuf::from("/h/Pictures/cat.jpg")));
        assert_eq!(file_arg(&a(&["os-snap", "file:///h/My%20Pics/cat.png"])), Some(PathBuf::from("/h/My Pics/cat.png")));
        assert_eq!(file_arg(&a(&["os-snap"])), None);
    }
}
