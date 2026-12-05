//! Offscreen shots of the storage manager for review, no display needed (GPUI's headless app on wgpu):
//!   OS_DISK_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes disk-map.png, disk-ring.png, disk-top.png, disk-clean.png, disk-scan.png,
//! disk-confirm.png and disk-idle.png (never scanned); OS_DISK_SHOT_FRAMES=N adds N frames of the
//! idle screen's platter a third of a second apart (disk-idle-f00.png ...). The tree and the
//! filesystems are made up, so the shots are the same everywhere.
use super::*;
use gpui::{size, AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem};
use std::borrow::Cow;
use std::sync::Arc;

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
const GB: u64 = 1 << 30;

/// A believable laptop: a home with a few big places, the system under /usr and /var.
fn fake_tree() -> Tree {
    let mut t = Tree::new(Path::new("/"));
    let dir = |t: &mut Tree, p: u32, n: &str| t.add(p, n, 0, Kind::Other, scan::DIR);
    let file = |t: &mut Tree, p: u32, n: &str, b: u64| t.add(p, n, b, kinds::classify(n, false), 0);
    let cache = |t: &mut Tree, p: u32, n: &str, b: u64| t.add(p, n, b, Kind::Cache, 0);
    let home = dir(&mut t, 0, "home");
    let cnr = dir(&mut t, home, "cnr");
    let videos = dir(&mut t, cnr, "Videos");
    file(&mut t, videos, "talk-2026.mkv", 6 * GB + 300 * MB);
    file(&mut t, videos, "holiday.mp4", 3 * GB + 600 * MB);
    file(&mut t, videos, "screen-rec.webm", 1400 * MB);
    file(&mut t, videos, "clip.mov", 600 * MB);
    let pics = dir(&mut t, cnr, "Pictures");
    for y in 2019..2027u64 {
        let d = dir(&mut t, pics, &format!("{y}"));
        for i in 0..14u64 {
            file(&mut t, d, &format!("IMG_{y}{i:03}.jpg"), (90 + (i * 37 + y) % 140) * MB / 10);
        }
    }
    file(&mut t, pics, "panorama.tiff", 820 * MB);
    let code = dir(&mut t, cnr, "code");
    for (name, src, tgt) in [("os", 180u64, 14u64), ("game", 60, 6), ("site", 40, 0), ("tools", 25, 3)] {
        let d = dir(&mut t, code, name);
        let s = dir(&mut t, d, "src");
        for i in 0..20u64 {
            file(&mut t, s, &format!("mod{i}.rs"), src * MB / 40 + i * 30_000);
        }
        if tgt > 0 {
            let target = dir(&mut t, d, "target");
            let dbg = dir(&mut t, target, "debug");
            file(&mut t, dbg, "app", tgt * GB / 3);
            let deps = dir(&mut t, dbg, "deps");
            for i in 0..30u64 {
                file(&mut t, deps, &format!("libcrate{i}.rlib"), tgt * GB / 50 + i * MB);
            }
        }
    }
    let dl = dir(&mut t, cnr, "Downloads");
    file(&mut t, dl, "archlinux-2026.12.01-x86_64.iso", 1200 * MB);
    file(&mut t, dl, "dataset.tar.zst", 2 * GB + 100 * MB);
    file(&mut t, dl, "paper.pdf", 14 * MB);
    file(&mut t, dl, "Tool.AppImage", 180 * MB);
    let docs = dir(&mut t, cnr, "Documents");
    for i in 0..24u64 {
        file(&mut t, docs, &format!("notes-{i}.md"), 40_000 + i * 9_000);
    }
    file(&mut t, docs, "thesis.pdf", 48 * MB);
    let music = dir(&mut t, cnr, "Music");
    for i in 0..40u64 {
        file(&mut t, music, &format!("track{i:02}.flac"), (24 + i % 9) * MB);
    }
    let dc = dir(&mut t, cnr, ".cache");
    for (n, b) in [("yay", 3 * GB), ("mozilla", 900 * MB), ("pip", 420 * MB), ("thumbnails", 260 * MB), ("fontconfig", 8 * MB)] {
        let d = dir(&mut t, dc, n);
        for i in 0..8u64 {
            cache(&mut t, d, &format!("blob{i}"), b / 8);
        }
    }
    let cargo = dir(&mut t, cnr, ".cargo");
    let reg = dir(&mut t, cargo, "registry");
    let rc = dir(&mut t, reg, "cache");
    for i in 0..30u64 {
        file(&mut t, rc, &format!("crate-{i}.crate"), 22 * MB + i * MB);
    }
    let usr = dir(&mut t, 0, "usr");
    for (n, b) in [("lib", 6 * GB), ("share", 2 * GB + 400 * MB), ("bin", 900 * MB), ("include", 300 * MB)] {
        let d = dir(&mut t, usr, n);
        for i in 0..16u64 {
            file(&mut t, d, &format!("{n}{i}.so"), b / 16);
        }
    }
    let var = dir(&mut t, 0, "var");
    let vc = dir(&mut t, var, "cache");
    let pac = dir(&mut t, vc, "pacman");
    let pkg = dir(&mut t, pac, "pkg");
    for i in 0..24u64 {
        file(&mut t, pkg, &format!("linux-6.{i}-1-x86_64.pkg.tar.zst"), 140 * MB);
    }
    let log = dir(&mut t, var, "log");
    let j = dir(&mut t, log, "journal");
    file(&mut t, j, "system.journal", 900 * MB);
    let snaps = t.add(0, ".snapshots", 0, Kind::Other, scan::DIR | scan::MOUNT);
    let _ = snaps;
    let opt = dir(&mut t, 0, "opt");
    file(&mut t, opt, "google-chrome.tar", 400 * MB);
    t.at = 1_764_950_000;
    t
}

fn fake_mounts() -> Vec<Mount> {
    let m = |point: &str, fstype: &str, device: &str, total: u64, free: u64, subvol: Option<&str>, compress: Option<&str>| Mount {
        point: PathBuf::from(point),
        fstype: fstype.into(),
        device: device.into(),
        options: String::new(),
        subvol: subvol.map(str::to_string),
        compress: compress.map(str::to_string),
        total,
        free,
        avail: free,
        read_only: false,
    };
    vec![
        m("/", "btrfs", "/dev/nvme0n1p2", 476 * GB, 302 * GB, Some("/@"), Some("zstd:3")),
        m("/home", "btrfs", "/dev/nvme0n1p2", 476 * GB, 302 * GB, Some("/@home"), Some("zstd:3")),
        m("/boot/efi", "vfat", "/dev/nvme0n1p1", 1 * GB, 840 * MB, None, None),
        m("/run/media/cnr/Archive", "exfat", "/dev/sda1", 931 * GB, 51 * GB, None, None),
    ]
}

fn fake_clean() -> Vec<Candidate> {
    let c = |key: &'static str, note: &'static str, size: Option<u64>, act: Act, paths: &[&str]| Candidate { key, note, size, act, paths: paths.iter().map(PathBuf::from).collect() };
    vec![
        c("c_pacman", "n_pacman", Some(3 * GB + 300 * MB), Act::Suggest("sudo paccache -rk2"), &["/var/cache/pacman/pkg"]),
        c("c_cache", "n_cache", Some(4 * GB + 600 * MB), Act::TrashContents, &["/home/cnr/.cache"]),
        c("c_trash", "n_trash", Some(1 * GB + 200 * MB), Act::EmptyTrash, &["/home/cnr/.local/share/Trash/files"]),
        c("c_journal", "n_journal", None, Act::Suggest("sudo journalctl --vacuum-size=200M"), &["/var/log/journal"]),
        c("c_cargo", "n_cargo", Some(1 * GB + 100 * MB), Act::TrashContents, &["/home/cnr/.cargo/registry/cache"]),
        c("c_pip", "n_pip", Some(420 * MB), Act::TrashContents, &["/home/cnr/.cache/pip"]),
        c("c_targets", "n_targets", Some(9 * GB), Act::TrashEach, &["/home/cnr/code/game/target", "/home/cnr/code/tools/target"]),
    ]
}

fn stage(d: &mut Disk) {
    d.home = PathBuf::from("/home/cnr");
    d.mounts = fake_mounts();
    d.target = PathBuf::from("/");
    d.tree = Arc::new(RwLock::new(fake_tree()));
    d.cached = true;
    d.loading = false;
    d.gen += 1;
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, setup: impl Fn(&mut Disk) + 'static) -> anyhow::Result<()> {
    let window = cx.open_window(size(px(1240.0), px(820.0)), |_window, cx| {
        cx.new(|cx| {
            let mut d = Disk::new(PathBuf::from("/home/cnr"), Vec::new(), Default::default(), cx);
            stage(&mut d);
            setup(&mut d);
            d
        })
    })?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    // Three frames: the first measures the canvas, the next lay out for it.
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

fn node(d: &Disk, path: &str) -> u32 {
    d.tree.read().unwrap().find(Path::new(path)).unwrap()
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_DISK_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    std::env::set_var("OS_MOTION", "off");
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    shoot(&mut cx, &out, "disk-map", |d| {
        d.hover = Some(node(d, "/home/cnr/Videos/holiday.mp4"));
    })
    .unwrap();
    shoot(&mut cx, &out, "disk-map-home", |d| {
        d.focus = node(d, "/home/cnr");
        d.selected = Some(node(d, "/home/cnr/code"));
    })
    .unwrap();
    shoot(&mut cx, &out, "disk-ring", |d| {
        d.view = View::Ring;
        d.hover = Some(node(d, "/home/cnr/.cache"));
    })
    .unwrap();
    shoot(&mut cx, &out, "disk-top", |d| {
        d.view = View::Top;
        d.selected = Some(node(d, "/home/cnr/Videos/talk-2026.mkv"));
    })
    .unwrap();
    shoot(&mut cx, &out, "disk-clean", |d| {
        d.view = View::Clean;
        d.clean = Clean::Ready(fake_clean());
    })
    .unwrap();
    shoot(&mut cx, &out, "disk-confirm", |d| {
        d.view = View::Clean;
        d.clean = Clean::Ready(fake_clean());
        d.confirm = Confirm::forever(vec![PathBuf::from("/home/cnr/Downloads/dataset.tar.zst")], "dataset.tar.zst".into());
        d.confirm.confirm();
    })
    .unwrap();
    // Right click on a list row: the item's menu, with the largest files behind it.
    shoot(&mut cx, &out, "disk-menu-list", |d| {
        d.view = View::Top;
        let id = node(d, "/home/cnr/Videos/holiday.mp4");
        d.selected = Some(id);
        let s = d.item_subject(id);
        d.open_menu(&s, "", 300.0, 250.0);
        d.menu.as_mut().unwrap().settle();
    })
    .unwrap();
    shoot(&mut cx, &out, "disk-menu-folder", |d| {
        d.view = View::Top;
        let id = node(d, "/home/cnr/code");
        d.selected = Some(id);
        let s = d.item_subject(id);
        d.open_menu(&s, "", 760.0, 250.0);
        d.menu.as_mut().unwrap().settle();
    })
    .unwrap();
    // The left column: "/" and two folders the user added.
    shoot(&mut cx, &out, "disk-places", |d| {
        d.places = Places { folders: vec![PathBuf::from("/home/cnr/Music"), PathBuf::from("/home/cnr/code/game")] };
        d.target = PathBuf::from("/home/cnr/code/game");
    })
    .unwrap();
    // The Add key's menu: the mounted filesystems not listed yet, and the path field.
    shoot(&mut cx, &out, "disk-add-menu", |d| {
        d.open_add_menu(150.0, 780.0);
        d.menu.as_mut().unwrap().settle();
    })
    .unwrap();
    // A scan running, caught mid-way.
    shoot(&mut cx, &out, "disk-scan", |d| {
        let mut t = fake_tree();
        t.at = 0;
        let s = Scan::staged(t);
        s.progress.files.store(812_400, Ordering::Relaxed);
        s.progress.bytes.store(41 * GB, Ordering::Relaxed);
        s.progress.errors.store(3, Ordering::Relaxed);
        d.tree = s.tree.clone();
        d.rate = 96_500.0;
        d.cached = false;
        d.scan = Some(s);
    })
    .unwrap();
    // Never scanned: the idle screen, still (as under reduce motion), then its frames.
    let idle_at = |at: f32| {
        move |d: &mut Disk| {
            d.tree = Arc::new(RwLock::new(Tree::new(Path::new("/"))));
            d.cached = false;
            d.scan = None;
            d.idle_pin = Some(at);
        }
    };
    shoot(&mut cx, &out, "disk-idle", idle_at(idle::STILL)).unwrap();
    let frames: usize = std::env::var("OS_DISK_SHOT_FRAMES").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    for k in 0..frames {
        shoot(&mut cx, &out, &format!("disk-idle-f{k:02}"), idle_at(idle::STILL + k as f32 / 3.0)).unwrap();
    }
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
