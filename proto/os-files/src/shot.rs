//! Offscreen shots of the file manager for review, no display needed (GPUI's headless app on wgpu):
//!   OS_FILES_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes files-<state>.png for the list and grid views, a selection, the quick-look pane, the
//! menus, the places, an empty folder, a search, an error, the confirm dialogs, a rename and
//! three window sizes. The folder tree is made up under the temp directory (with its own HOME and
//! trash), so the shots are the same on every machine and nothing real is read or written.
use super::*;
use gpui::{AnyWindowHandle, HeadlessAppContext, PlatformTextSystem};
use std::borrow::Cow;
use std::time::SystemTime;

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
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(os_ui::style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

/// 2026-12-01 00:00 UTC, the made-up "now" of the tree's modified times.
const BASE: u64 = 1_796_083_200;
const DAY: u64 = 86_400;

/// A file of `size` bytes (sparse past `text`), modified `days` before BASE.
fn file(path: &Path, text: &str, size: u64, days: u64) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    let f = std::fs::File::create(path).unwrap();
    std::io::Write::write_all(&mut &f, text.as_bytes()).unwrap();
    if size > text.len() as u64 {
        f.set_len(size).unwrap();
    }
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(BASE - days * DAY)).unwrap();
}

/// A small gradient picture, different per `seed`.
fn picture(path: &Path, seed: u32, days: u64) {
    let (w, h) = (320u32, 220u32);
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let s = seed as f32;
        let r = ((fx * (1.0 + s * 0.3) + fy * 0.4).sin() * 0.5 + 0.5) * 255.0;
        let g = ((fy * (2.0 + s * 0.2) + s).cos() * 0.5 + 0.5) * 255.0;
        let b = (((fx + fy) * (1.5 + s * 0.15)).sin() * 0.5 + 0.5) * 255.0;
        image::Rgb([r as u8, g as u8, b as u8])
    });
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    img.save(path).unwrap();
    std::fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(BASE - days * DAY)).unwrap();
}

const MAIN_RS: &str = "use std::collections::HashMap;\n\n/// Counts how often each word appears.\nfn count(text: &str) -> HashMap<&str, usize> {\n    let mut words = HashMap::new();\n    for w in text.split_whitespace() {\n        *words.entry(w).or_insert(0) += 1;\n    }\n    words\n}\n\nfn main() {\n    let text = std::fs::read_to_string(\"notes.txt\").unwrap_or_default();\n    let mut top: Vec<_> = count(&text).into_iter().collect();\n    top.sort_by(|a, b| b.1.cmp(&a.1));\n    for (word, n) in top.iter().take(10) {\n        println!(\"{n:>4}  {word}\");\n    }\n}\n";
const NOTES_MD: &str = "# Meeting notes\n\nThursday sync with the design team.\n\n- Ship the new sidebar this week\n- Move the icon set to one stroke width\n- Review the budget before Friday\n\nNext meeting: 10:00, room 4.\n";

/// Makes the tree and returns its home folder.
fn tree(root: &Path) -> PathBuf {
    let _ = std::fs::remove_dir_all(root);
    let home = root.join("home");
    let docs = home.join("Documents");
    for (name, text, size, days) in [
        ("Q3 budget.xlsx", "PK", 48_200, 3),
        ("Project proposal.pdf", "%PDF-1.4\n", 2_400_000, 5),
        ("Meeting notes.md", NOTES_MD, 0, 1),
        ("Resume.docx", "PK", 36_400, 40),
        ("Travel itinerary.txt", "Flight 214, gate B12, departs 07:45.\n", 0, 9),
        ("Lease agreement.pdf", "%PDF-1.4\n", 860_000, 120),
        ("Taxes 2025.zip", "PK", 12_800_000, 210),
        ("Receipt - bookstore.pdf", "%PDF-1.4\n", 54_000, 14),
        ("Budget forecast.csv", "month,income,spend\njan,4200,3100\nfeb,4200,2900\n", 0, 6),
        ("Reading list.txt", "Dune\nThe Dispossessed\nSolaris\n", 0, 22),
        (".hidden-cache", "x", 0, 2),
    ] {
        file(&docs.join(name), text, size, days);
    }
    for (dir, inner) in [("Reports", ["Annual report.pdf", "Summary.md", "Figures.xlsx"]), ("Invoices", ["2026-10.pdf", "2026-11.pdf", "2026-12.pdf"]), ("Notes", ["Ideas.md", "Todo.md", "Journal.md"])] {
        for (i, n) in inner.iter().enumerate() {
            file(&docs.join(dir).join(n), "text\n", 0, 4 + i as u64);
        }
    }
    std::fs::create_dir_all(docs.join("Archive")).unwrap();
    std::fs::create_dir_all(home.join("Empty folder")).unwrap();

    let pics = home.join("Pictures");
    for (i, n) in ["beach-sunset", "mountain-trail", "city-night", "forest-fog", "harbour", "market", "winter-lake", "desert-road", "old-bridge", "garden", "skyline", "snow-peak"].iter().enumerate() {
        picture(&pics.join(format!("{n}.png")), i as u32 + 1, 2 + i as u64 * 7);
    }
    file(&pics.join("Screenshots").join("shot.png"), "x", 0, 1);

    let code = home.join("Code").join("word-count");
    file(&code.join("src").join("main.rs"), MAIN_RS, 0, 2);
    file(&code.join("Cargo.toml"), "[package]\nname = \"word-count\"\nversion = \"0.1.0\"\nedition = \"2021\"\n", 0, 2);
    file(&code.join("README.md"), "# word-count\n\nCounts words.\n", 0, 12);
    file(&code.join("notes.txt"), "the quick brown fox jumps over the lazy dog\n", 0, 12);
    file(&code.join("build.sh"), "#!/bin/sh\ncargo build --release\n", 0, 30);
    std::fs::create_dir_all(code.join("target")).unwrap();
    file(&home.join("Code").join("dotfiles").join("init.lua"), "vim.opt.number = true\n", 0, 50);

    for (name, size, days) in [("debian-13.iso", 3_400_000_000u64, 18), ("setup.tar.gz", 84_000_000, 7), ("photos-export.zip", 410_000_000, 11), ("manual.pdf", 5_200_000, 60)] {
        file(&home.join("Downloads").join(name), "x", size, days);
    }
    for (name, size, days) in [("holiday-2025.mp4", 1_450_000_000u64, 90), ("screen-recording.mkv", 220_000_000, 4)] {
        file(&home.join("Videos").join(name), "x", size, days);
    }
    for (name, size, days) in [("album-one.flac", 38_000_000u64, 70), ("album-two.mp3", 9_200_000, 33)] {
        file(&home.join("Music").join(name), "x", size, days);
    }
    std::fs::create_dir_all(home.join("Desktop")).unwrap();

    // A trash with three items, and a recent list.
    let trash = home.join(".local/share/Trash");
    for (i, (name, text)) in [("Old draft.md", "draft\n"), ("backup-2024.zip", "PK"), ("screenshot-old.png", "x")].iter().enumerate() {
        file(&trash.join("files").join(name), text, 0, 30 + i as u64);
        std::fs::create_dir_all(trash.join("info")).unwrap();
        let info = format!("[Trash Info]\nPath={}\nDeletionDate=2026-11-2{}T10:15:00\n", docs.join(name).display(), i + 1);
        std::fs::write(trash.join("info").join(format!("{name}.trashinfo")), info).unwrap();
    }
    let mut xbel = String::from("<?xml version=\"1.0\"?>\n<xbel version=\"1.0\">\n");
    for (i, p) in [docs.join("Meeting notes.md"), docs.join("Project proposal.pdf"), pics.join("harbour.png"), code.join("src").join("main.rs")].iter().enumerate() {
        xbel.push_str(&format!("<bookmark href=\"file://{}\" visited=\"2026-11-30T1{}:00:00Z\"></bookmark>\n", p.display(), i));
    }
    xbel.push_str("</xbel>\n");
    std::fs::write(home.join(".local/share/recently-used.xbel"), xbel).unwrap();
    // Folders get a made-up time too (deepest first, so adding their files did not change it).
    fn stamp(dir: &Path) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                stamp(&e.path());
            }
        }
        std::fs::File::open(dir).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(BASE - 3 * DAY)).unwrap();
    }
    stamp(&home);
    home
}

type Step<'a> = &'a dyn Fn(&mut Files, &mut Window, &mut Context<Files>);

/// Draws and lets the background work (listings, thumbnails, the pane's detail) land.
fn settle(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
    for _ in 0..6 {
        cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))?;
        std::thread::sleep(Duration::from_millis(80));
        cx.run_until_parked();
    }
    Ok(())
}

/// Opens the window on `start`, runs each step (settling between them) and saves the picture.
fn shoot(cx: &mut HeadlessAppContext, out: &Path, home: &Path, name: &str, (w, h): (f32, f32), start: &str, steps: &[Step]) -> anyhow::Result<()> {
    // Every shot begins from the preferences of a fresh install.
    let _ = std::fs::remove_file(home.join(".config/os/files.json"));
    let start = home.join(start);
    let window = cx.open_window(size(px(w), px(h)), move |window, cx| {
        let view = cx.new(|cx| Files::new(start.clone(), None, window, cx));
        window.focus(&view.read(cx).focus.clone(), cx);
        view
    })?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    settle(cx, handle)?;
    for step in steps {
        cx.update_window(handle, |root, window, cx| {
            let view = root.downcast::<Files>().expect("the window shows the file manager");
            view.update(cx, |f, cx| step(f, window, cx));
        })?;
        settle(cx, handle)?;
    }
    let image = cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image();
        window.remove_window();
        image
    })??;
    cx.run_until_parked();
    image.save(out.join(format!("files-{name}.png")))?;
    Ok(())
}

/// Puts the cursor on the visible item called `name` (selecting it alone).
fn pick(f: &mut Files, name: &str) {
    let at = f.visible.iter().position(|&i| f.entries[i].name == name).unwrap_or_else(|| panic!("no item {name} in the folder"));
    f.set_cursor(at, false, false);
}

fn entry(f: &Files, name: &str) -> Entry {
    f.entries.iter().find(|e| e.name == name).cloned().unwrap_or_else(|| panic!("no item {name} in the folder"))
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_FILES_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let root = std::env::temp_dir().join("os-files-shot");
    let home = tree(&root);
    // The app reads $HOME for the folders, the preferences and the trash: point all of it at the made-up tree.
    std::env::set_var("HOME", &home);
    std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
    std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    let (o, h) = (out.as_path(), home.as_path());
    let full = (1120.0, 700.0);

    // Views.
    shoot(&mut cx, o, h, "list", full, "Documents", &[&|f, _, _| pick(f, "Meeting notes.md")]).unwrap();
    shoot(&mut cx, o, h, "grid", full, "Pictures", &[&|f, _, _| f.set_view(FolderView { view: View::Grid, ..f.fv }), &|f, _, _| pick(f, "harbour.png")]).unwrap();
    shoot(&mut cx, o, h, "list-sorted-size", full, "Downloads", &[&|f, _, _| f.sort_by(SortKey::Size)]).unwrap();

    // Selection and the quick-look pane.
    shoot(
        &mut cx,
        o,
        h,
        "selection",
        full,
        "Documents",
        &[&|f, _, _| {
            pick(f, "Meeting notes.md");
            let to = f.visible.iter().position(|&i| f.entries[i].name == "Resume.docx").unwrap();
            f.set_cursor(to, false, true);
            let to = f.visible.iter().position(|&i| f.entries[i].name == "Travel itinerary.txt").unwrap();
            f.set_cursor(to, false, true);
        }],
    )
    .unwrap();
    shoot(&mut cx, o, h, "preview-text", full, "Code/word-count/src", &[&|f, _, _| {
        pick(f, "main.rs");
        f.panel.shown();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "preview-picture", full, "Pictures", &[&|f, _, _| {
        pick(f, "mountain-trail.png");
        f.panel.shown();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "preview-folder", full, "Documents", &[&|f, _, _| {
        pick(f, "Reports");
        f.panel.shown();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "preview-grid", full, "Pictures", &[&|f, _, _| f.set_view(FolderView { view: View::Grid, ..f.fv }), &|f, _, _| {
        pick(f, "city-night.png");
        f.panel.shown();
    }])
    .unwrap();

    // Menus.
    shoot(&mut cx, o, h, "menu-item", full, "Documents", &[&|f, _, _| {
        pick(f, "Project proposal.pdf");
        let e = entry(f, "Project proposal.pdf");
        f.open_menu(Some(e), 520.0, 200.0);
        f.menu.as_mut().unwrap().settle();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "menu-folder", full, "Documents", &[&|f, _, _| {
        pick(f, "Reports");
        let e = entry(f, "Reports");
        f.open_menu(Some(e), 520.0, 150.0);
        f.menu.as_mut().unwrap().settle();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "menu-background", full, "Documents", &[&|f, _, _| {
        f.open_menu(None, 700.0, 300.0);
        f.menu.as_mut().unwrap().settle();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "menu-sort", full, "Documents", &[&|f, _, _| {
        f.sort_menu(760.0, 90.0);
        f.menu.as_mut().unwrap().settle();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "menu-agent", full, "Documents", &[&|f, _, _| {
        pick(f, "Meeting notes.md");
        f.ai_menu(900.0, 90.0);
        f.menu.as_mut().unwrap().settle();
    }])
    .unwrap();

    // Places: the sidebar in the full window, the rail and the places menu in narrower ones, the trash and recent views.
    shoot(&mut cx, o, h, "places", full, "Downloads", &[]).unwrap();
    shoot(&mut cx, o, h, "menu-places", (400.0, 640.0), "Documents", &[&|f, _, _| {
        f.places_menu(8.0, 44.0);
        f.menu.as_mut().unwrap().settle();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "trash", full, "Documents", &[&|f, _, cx| f.navigate(Location::Trash, None, cx), &|f, _, _| {
        pick(f, "Old draft.md");
    }])
    .unwrap();
    shoot(&mut cx, o, h, "recent", full, "Documents", &[&|f, _, cx| f.navigate(Location::Recent, None, cx)]).unwrap();

    // Empty, search, error.
    shoot(&mut cx, o, h, "empty-folder", full, "Empty folder", &[]).unwrap();
    shoot(&mut cx, o, h, "empty-trash", full, "Documents", &[&|f, _, cx| f.navigate(Location::Trash, None, cx), &|f, _, cx| {
        f.entries.clear();
        f.refilter(None);
        cx.notify();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "search-results", full, "Documents", &[&|f, window, cx| {
        f.open_search(window, cx);
        let root = f.search.as_ref().unwrap().root.clone();
        let found: Vec<Entry> = ["Meeting notes.md", "Reports/Annual report.pdf", "Reports/Summary.md", "Notes/Ideas.md"]
            .iter()
            .filter_map(|n| {
                let mut e = fsops::entry_of(&root.join(n))?;
                e.note = root.join(n).parent().map(fsops::display_path);
                Some(e)
            })
            .collect();
        f.search.as_mut().unwrap().query = "md".into();
        f.entries = found;
        fsops::sort(&mut f.entries, f.fv.sort, f.fv.desc);
        f.refilter(None);
    }])
    .unwrap();
    shoot(&mut cx, o, h, "search-empty", full, "Documents", &[&|f, window, cx| {
        f.open_search(window, cx);
        f.search.as_mut().unwrap().query = "zzqxv".into();
        f.entries.clear();
        f.refilter(None);
    }])
    .unwrap();
    shoot(&mut cx, o, h, "filter-empty", full, "Documents", &[&|f, _, _| {
        f.filter = "zzqxv".into();
        f.filtering = true;
        f.refilter(None);
    }])
    .unwrap();
    shoot(&mut cx, o, h, "error", full, "Documents", &[&|f, _, cx| {
        f.apply_listing(Err("Permission denied (os error 13)".into()));
        cx.notify();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "status-error", full, "Documents", &[&|f, _, cx| f.set_status("Could not move Taxes 2025.zip: no space left on device", true, cx)]).unwrap();

    // Dialogs and editing.
    shoot(&mut cx, o, h, "confirm-delete", full, "Documents", &[&|f, _, cx| {
        pick(f, "Reading list.txt");
        f.confirm_delete(cx);
        f.dialog.as_mut().unwrap().pop.settle();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "confirm-delete-many", full, "Documents", &[&|f, _, cx| {
        pick(f, "Resume.docx");
        let to = f.visible.iter().position(|&i| f.entries[i].name == "Lease agreement.pdf").unwrap();
        f.set_cursor(to, true, false);
        f.confirm_delete(cx);
        f.dialog.as_mut().unwrap().pop.settle();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "confirm-empty-trash", full, "Documents", &[&|f, _, cx| {
        f.dialog = Some(Dialog::empty_trash());
        f.dialog.as_mut().unwrap().pop.settle();
        cx.notify();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "rename", full, "Documents", &[&|f, window, cx| {
        pick(f, "Meeting notes.md");
        let p = entry(f, "Meeting notes.md").path;
        f.start_rename(p, window, cx);
    }])
    .unwrap();
    shoot(&mut cx, o, h, "path-edit", full, "Documents", &[&|f, window, cx| f.begin_edit(Edit::Path, "~/Documents/Rep".into(), None, window, cx)]).unwrap();
    shoot(&mut cx, o, h, "ask", full, "Documents", &[&|f, window, cx| {
        pick(f, "Project proposal.pdf");
        let paths = f.target_paths();
        f.begin_edit(Edit::Ask(paths), "Summarize this in three lines".into(), None, window, cx);
    }])
    .unwrap();

    // Window sizes: wide, a half screen, a narrow window, a very narrow one.
    shoot(&mut cx, o, h, "wide", (1680.0, 900.0), "Documents", &[&|f, _, _| pick(f, "Meeting notes.md")]).unwrap();
    shoot(&mut cx, o, h, "wide-preview", (1680.0, 900.0), "Pictures", &[&|f, _, _| f.set_view(FolderView { view: View::Grid, ..f.fv }), &|f, _, _| {
        pick(f, "garden.png");
        f.panel.shown();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "narrow", (720.0, 700.0), "Documents", &[&|f, _, _| pick(f, "Meeting notes.md")]).unwrap();
    shoot(&mut cx, o, h, "narrow-grid", (720.0, 700.0), "Pictures", &[&|f, _, _| f.set_view(FolderView { view: View::Grid, ..f.fv })]).unwrap();
    shoot(&mut cx, o, h, "narrow-preview", (720.0, 700.0), "Documents", &[&|f, _, _| {
        pick(f, "Meeting notes.md");
        f.panel.shown();
    }])
    .unwrap();
    shoot(&mut cx, o, h, "tiny", (420.0, 640.0), "Documents", &[&|f, _, _| pick(f, "Meeting notes.md")]).unwrap();

    // Leave nothing behind: the tree is this literal path under the temp directory.
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("os-files-shot"));
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
