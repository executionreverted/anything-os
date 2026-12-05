//! Offscreen shots of the picker for review, no display needed (GPUI's headless app on wgpu):
//!   OS_PICKER_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes picker-{folder,file,filtered,typed,save}-{paper,graphite}.png over a made-up home (a temp
//! folder with fixed names, sizes and times), so the shots are the same everywhere.
use super::*;
use crate::places::{Group, Place};
use gpui::{div, prelude::*, px, size, AnyWindowHandle, AppContext, Context, Entity, HeadlessAppContext, PlatformTextSystem, Render, Window};
use os_ui::icons::Icon;
use os_ui::{chrome, kit, style};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

fn text_system() -> Arc<dyn PlatformTextSystem> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let n = n.replace([' ', '_'], "");
                (n.starts_with("Inter") || n.starts_with("JetBrainsMono") || n.starts_with("Geist")) && (n.ends_with(".ttf") || n.ends_with(".otf"))
            }) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(Path::new("/usr/share/fonts"), &mut files);
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

const MB: u64 = 1 << 20;

/// A believable home: user folders, a few videos and downloads, a model, dotfiles.
fn fake_home(root: &Path) -> PathBuf {
    let home = root.join("home/cnr");
    let _ = std::fs::remove_dir_all(root);
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_950_000);
    let file = |rel: &str, bytes: u64, hours: u64| {
        let p = home.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(bytes).unwrap();
        f.set_modified(now - Duration::from_secs(hours * 3600)).unwrap();
    };
    for d in ["Desktop", "Documents/thesis", "Downloads", "Pictures/2026", "Videos/Raw footage", "Videos/Exports", "Music", "Models", "code/os", ".config", ".cache"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    file("Videos/talk-2026.mkv", 6300 * MB, 30);
    file("Videos/holiday.mp4", 3600 * MB, 200);
    file("Videos/screen-rec-12-04.webm", 1400 * MB, 20);
    file("Videos/clip 2.mov", 600 * MB, 74);
    file("Videos/clip 10.mov", 410 * MB, 73);
    file("Videos/notes.txt", 2_400, 5);
    file("Videos/cover.png", 3 * MB, 6);
    file("Videos/.thumbs.db", 40_000, 3);
    file("Downloads/archlinux-2026.12.01-x86_64.iso", 1200 * MB, 96);
    file("Downloads/Qwen3-8B-Q4_K_M.gguf", 4900 * MB, 26);
    file("Downloads/paper.pdf", 14 * MB, 50);
    file("Downloads/dataset.tar.zst", 2100 * MB, 120);
    file("Downloads/invoice-1124.pdf", 180_000, 400);
    file("Downloads/Tool.AppImage", 180 * MB, 700);
    file("Downloads/song.flac", 32 * MB, 10);
    file("Downloads/README.md", 6_100, 2);
    file("Models/gemma-3-4b-it-Q8_0.gguf", 4100 * MB, 300);
    file("Documents/cv.pdf", 230_000, 900);
    file("Documents/budget.csv", 18_000, 48);
    file(".bashrc", 3_900, 2000);
    file(".profile", 800, 2000);
    home
}

struct Host {
    picker: Option<Entity<Picker>>,
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // An app window behind the sheet: its strip and an empty pane.
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .child(kit::title_strip(true).child(kit::doc_name(Icon::Film, "Cutter")).child(kit::spacer()))
            .child(div().flex_1().p(px(kit::m::BODY_PAD)).child(kit::pane().size_full()))
            .children(self.picker.clone())
    }
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, opts: Options, setup: impl Fn(&mut Picker, &mut Window, &mut Context<Picker>) + 'static) -> anyhow::Result<()> {
    let window = cx.open_window(size(px(1240.0), px(820.0)), move |window, cx| {
        cx.new(|cx| {
            let picker = open(opts, window, cx, |_h: &mut Host, _p, _w, _cx| {});
            picker.update(cx, |p, cx| setup(p, window, cx));
            Host { picker: Some(picker) }
        })
    })?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    for _ in 0..3 {
        cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))?;
        cx.run_until_parked();
    }
    let image = cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image();
        window.remove_window();
        image
    })??;
    image.save(out.join(format!("{name}.png")))?;
    Ok(())
}

/// The places as the made-up machine has them (no drives from the build host's mount table).
fn stage(p: &mut Picker, home: &Path, dir: &str) {
    p.places.retain(|pl| pl.group != Group::Drives);
    let at = p.places.iter().position(|pl| pl.path == Path::new("/")).unwrap_or(p.places.len());
    p.places.insert(at, Place { name: "Archive".into(), icon: Icon::Usb, path: PathBuf::from("/run/media/cnr/Archive"), group: Group::Drives });
    p.places.push(Place { name: "Exports".into(), icon: Icon::Clock, path: home.join("Videos/Exports"), group: Group::Recent });
    p.places.push(Place { name: "os".into(), icon: Icon::Clock, path: home.join("code/os"), group: Group::Recent });
    p.go_now(if dir.is_empty() { home.to_path_buf() } else { home.join(dir) });
}

fn select(p: &mut Picker, names: &[&str]) {
    let b = &mut p.browser;
    let mut first = true;
    for n in names {
        if let Some(v) = (0..b.visible.len()).find(|&v| b.entry(v).is_some_and(|e| e.name == *n)) {
            b.set_cursor(v, false, !first);
            first = false;
        }
    }
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_PICKER_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let root = std::env::temp_dir().join(format!("os-picker-shot-{}", std::process::id()));
    let home = fake_home(&root);
    std::env::set_var("HOME", &home);
    std::env::set_var("OS_MOTION", "off");
    std::env::set_var("OS_LANG", "en");
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    cx.update(|cx| os_ui::input::bind_keys(cx));
    for theme in ["paper", "graphite"] {
        std::env::set_var("OS_THEME", theme);
        os_ui::look::invalidate();
        let h = home.clone();
        shoot(&mut cx, &out, &format!("picker-folder-{theme}"), Options::folder().title("Add a folder to scan"), move |p, _w, _cx| {
            stage(p, &h, "");
            select(p, &["Videos"]);
        })
        .unwrap();
        let h = home.clone();
        shoot(&mut cx, &out, &format!("picker-file-{theme}"), Options::open(), move |p, _w, _cx| {
            stage(p, &h, "Downloads");
            p.browser.set_sort(fsops::SortKey::Modified);
            p.browser.set_sort(fsops::SortKey::Modified);
            select(p, &["paper.pdf"]);
        })
        .unwrap();
        let h = home.clone();
        shoot(&mut cx, &out, &format!("picker-filtered-{theme}"), Options::open_many().title("Add clips").filter(Filter::videos()).action("Add clips"), move |p, _w, _cx| {
            stage(p, &h, "Videos");
            select(p, &["clip 2.mov", "clip 10.mov", "talk-2026.mkv"]);
        })
        .unwrap();
        let h = home.clone();
        shoot(&mut cx, &out, &format!("picker-gguf-{theme}"), Options::open().title("Import a GGUF file").filter(Filter::gguf()), move |p, _w, _cx| {
            stage(p, &h, "Downloads");
            for c in ["q", "w"] {
                p.browser.key(c, false, false, false, Some(c));
            }
        })
        .unwrap();
        let h = home.clone();
        shoot(&mut cx, &out, &format!("picker-path-{theme}"), Options::open_many().filter(Filter::videos()), move |p, window, cx| {
            stage(p, &h, "Videos");
            p.begin_path(window, cx);
        })
        .unwrap();
        let h = home.clone();
        shoot(&mut cx, &out, &format!("picker-save-{theme}"), Options::save("holiday.mp4").filter(Filter::new("MP4 video", &["mp4"], &[])), move |p, window, cx| {
            stage(p, &h, "Videos");
            p.save("holiday.mp4", window, cx);
        })
        .unwrap();
    }
    let _ = std::fs::remove_dir_all(&root);
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
