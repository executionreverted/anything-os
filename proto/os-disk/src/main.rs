//! os-disk: the storage manager. Every mounted filesystem as an instrument (used and free, its type
//! and device, btrfs compression and subvolume), and one of them scanned: a parallel walk that
//! streams into the view (files per second, bytes so far, Esc stops it), then shown as a
//! cushion-shaded treemap or a ring, with the type breakdown, the largest files and folders, and the
//! known reclaimable places (caches, the trash, old build folders; root's places as suggestions).
//! Deletes go to the freedesktop trash; a permanent delete takes a second confirm. The ask key hands
//! the agent a summary of where the space goes.
//!
//! The last scan of each filesystem is cached (~/.cache/os-disk), so the view opens on it at once.
//! Nothing is scanned unasked: a filesystem without a cached scan opens on the idle screen (a slowly
//! turning platter of dots, its used and free space, and a Scan key);
//! each finished scan also writes the biggest growth since the previous one
//! (~/.local/state/os-disk/growth.json) for the disk tile.
//!
//! The left column lists the scan places: "/" and the folders the user added (~/.config/os/disk.json;
//! the Add key suggests the mounted filesystems). Right click (or the menu key, Shift+F10) opens a
//! context menu on a block, a row, a suggestion or a place.
//!
//! Keys: click a block or arc to zoom in, Backspace to zoom out, the breadcrumb to jump, right click
//! for the item's menu (on empty space it zooms out); 1 2 3 4 treemap, ring, largest, reclaimable;
//! Delete trash the selected item, Shift+Delete delete it for good (two confirms); Enter confirm;
//! Esc cancel, stop the scan, zoom out, close; F5 or R scan (Enter too on the idle screen).
#[path = "../../os-files/src/fsops.rs"]
#[allow(dead_code)]
mod fsops;
#[path = "../../os-files/src/trash.rs"]
#[allow(dead_code)]
mod trash;

/// trash.rs moves with os-files' `jobs::move_path`; a trash is always on the item's own filesystem
/// (trash.rs picks it), so a rename is all os-disk needs.
mod jobs {
    pub fn move_path(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        std::fs::rename(from, to)
    }
}

mod cleanup;
mod draw;
mod idle;
mod i18n;
mod kinds;
mod layout;
mod menu;
mod mounts;
mod places;
mod safety;
mod scan;
#[cfg(test)]
mod shot;

use cleanup::{Act, Candidate, Confirm, Order};
use draw::{Cell, Seg};
use gpui::{
    canvas, div, prelude::*, px, App, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Rgba, SharedString,
    Subscription, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use i18n::t;
use kinds::{Kind, KINDS};
use layout::Rect;
use menu::{Menu, Subject};
use mounts::Mount;
use os_ui::icons::{icon, tip, tip_keys, Icon};
use os_ui::motion::{self, Animated, Clock, Preset, Spring};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::kit::{self, Key};
use os_ui::{chrome, dotmatrix, style};
use places::Places;
use scan::{Scan, Tree};
use std::cell::Cell as StdCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

const PAD: f32 = 12.0;
const SIDE_W: f32 = 280.0;
const ROW_H: f32 = 30.0;
/// How often a running scan is drawn.
const TICK: Duration = Duration::from_millis(200);
/// Rows in the largest-files and largest-folders lists.
const TOP_N: usize = 40;

fn label(text: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

fn body(text: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    div().font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(color).child(text.into())
}

fn size_text(n: u64) -> String {
    fsops::human_size(n)
}

/// 1234567 as "1,234,567" (English) or "1.234.567" (Turkish).
fn count_text(n: u64) -> String {
    let sep = if i18n::lang() == i18n::Lang::Tr { '.' } else { ',' };
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

fn kind_icon(k: Kind) -> Icon {
    match k {
        Kind::Video => Icon::Film,
        Kind::Image => Icon::Image,
        Kind::Audio => Icon::Music,
        Kind::Document => Icon::FileText,
        Kind::Code => Icon::Code,
        Kind::Archive => Icon::Archive,
        Kind::Package => Icon::Package,
        Kind::Cache => Icon::Database,
        Kind::Other => Icon::File,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    Map,
    Ring,
    Top,
    Clean,
}

struct Status {
    text: String,
    bad: bool,
    token: u64,
}

/// The zoom camera: where the new focus starts (the clicked block, or the whole view seen from
/// inside the old focus) and the spring that carries it home.
struct Camera {
    p: Spring,
    map_from: Rect,
    /// The ring: the laid-out turn range that starts as the whole turn (0..1 at rest).
    ring_from: (f32, f32),
}

/// Measured cleanup places.
enum Clean {
    None,
    Measuring,
    Ready(Vec<Candidate>),
}

struct Disk {
    focus_handle: FocusHandle,
    home: PathBuf,
    mounts: Vec<Mount>,
    walls: std::collections::HashSet<PathBuf>,
    /// The folder scanned (a mount point).
    target: PathBuf,
    tree: Arc<RwLock<Tree>>,
    /// Bumped whenever the tree changed (the layouts are cached against it).
    gen: u64,
    scan: Option<Scan>,
    scan_started: Instant,
    rate: f64,
    last_files: (u64, Instant),
    /// The tree came from the cache (its scan time is shown).
    cached: bool,
    loading: bool,
    focus: u32,
    selected: Option<u32>,
    hover: Option<u32>,
    view: View,
    cam: Camera,
    clock: Clock,
    /// The canvas's size and origin at the last paint (layouts are made for it; hits use it).
    canvas: Rc<StdCell<Option<Bounds<Pixels>>>>,
    map_cache: Option<(u32, u64, (i32, i32), Rc<Vec<Cell>>)>,
    ring_cache: Option<(u32, u64, Rc<Vec<Seg>>)>,
    kinds_cache: Option<(u32, u64, [u64; KINDS])>,
    top_cache: Option<(u32, u64, Rc<(Vec<u32>, Vec<u32>)>)>,
    clean: Clean,
    confirm: Confirm,
    busy: bool,
    status: Option<Status>,
    status_token: u64,
    /// When the idle screen's scene started, and whether its frame loop is running.
    idle_clock: Instant,
    idle_loop: bool,
    /// A fixed scene time for the idle screen (the shots).
    idle_pin: Option<f32>,
    /// The scan places in the left column: "/" and the folders the user added.
    places: Places,
    /// The open context menu.
    menu: Option<Menu>,
    /// The path field of the Add key (open while a folder is being typed).
    add: Option<Add>,
    /// Where the pointer last was (window px): the keyboard's menu opens there.
    pointer: (f32, f32),
    /// The reclaimable row last under the pointer (the keyboard's menu is about it).
    clean_hot: Option<usize>,
}

/// The path field and what keeps its events coming.
struct Add {
    input: Entity<TextInput>,
    _sub: Subscription,
}

/// Where the view stands: reading the cache, never scanned (the idle screen), scanning, or showing
/// a tree (cached, finished or stopped).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Loading,
    Idle,
    Scanning,
    Ready,
}

impl Disk {
    fn new(home: PathBuf, mounts: Vec<Mount>, walls: std::collections::HashSet<PathBuf>, cx: &mut Context<Self>) -> Self {
        let target = PathBuf::from("/");
        Self {
            focus_handle: cx.focus_handle(),
            home,
            mounts,
            walls,
            tree: Arc::new(RwLock::new(Tree::new(&target))),
            target,
            gen: 0,
            scan: None,
            scan_started: Instant::now(),
            rate: 0.0,
            last_files: (0, Instant::now()),
            cached: false,
            loading: false,
            focus: 0,
            selected: None,
            hover: None,
            view: View::Map,
            cam: Camera { p: Spring::ratio(Preset::Glide, 1.0), map_from: Rect::default(), ring_from: (0.0, 1.0) },
            clock: Clock::new(),
            canvas: Rc::new(StdCell::new(None)),
            map_cache: None,
            ring_cache: None,
            kinds_cache: None,
            top_cache: None,
            clean: Clean::None,
            confirm: Confirm::Idle,
            busy: false,
            status: None,
            status_token: 0,
            idle_clock: Instant::now(),
            idle_loop: false,
            idle_pin: None,
            places: Places::default(),
            menu: None,
            add: None,
            pointer: (400.0, 300.0),
            clean_hot: None,
        }
    }

    fn phase(&self) -> Phase {
        if self.scanning() {
            Phase::Scanning
        } else if self.loading {
            Phase::Loading
        } else if self.scan.is_none() && !self.cached {
            Phase::Idle
        } else {
            Phase::Ready
        }
    }

    fn scanning(&self) -> bool {
        self.scan.as_ref().is_some_and(|s| !s.done())
    }

    fn set_status(&mut self, text: impl Into<String>, bad: bool, cx: &mut Context<Self>) {
        self.status_token += 1;
        let token = self.status_token;
        self.status = Some(Status { text: text.into(), bad, token });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(if bad { 4500 } else { 2400 })).await;
            let _ = this.update(cx, |v, cx| {
                if v.status.as_ref().is_some_and(|s| s.token == token) {
                    v.status = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    // -------------------------------------------------------------------------------- scanning

    fn options_for(&self, root: &Path) -> scan::Options {
        let mount = mounts::holding(&self.mounts, root);
        let btrfs = mount.is_some_and(|m| m.fstype == "btrfs");
        // Other subvolumes of the same btrfs filesystem mounted under the root are the same
        // filesystem: entered, except snapshots (they would count everything twice).
        let same_fs: Vec<&Path> = match mount {
            Some(m) if btrfs => self
                .mounts
                .iter()
                .filter(|o| o.device == m.device && o.fstype == "btrfs" && !o.subvol.as_deref().unwrap_or("").contains("snapshot") && !o.point.ends_with(".snapshots"))
                .map(|o| o.point.as_path())
                .collect(),
            _ => Vec::new(),
        };
        let walls = self.walls.iter().filter(|w| w.as_path() != root && !same_fs.contains(&w.as_path())).cloned().collect();
        scan::Options { one_fs: true, btrfs, mounts: walls, threads: 0 }
    }

    /// Opens a filesystem: its cached scan if there is one, the idle screen otherwise (no scan
    /// starts by itself).
    fn open(&mut self, target: PathBuf, cx: &mut Context<Self>) {
        if let Some(s) = self.scan.take() {
            s.cancel();
        }
        self.target = target.clone();
        self.reset_view();
        self.tree = Arc::new(RwLock::new(Tree::new(&target)));
        self.cached = false;
        self.loading = true;
        self.gen += 1;
        let file = scan::cache_path(&self.home, &target);
        cx.spawn(async move |this, cx| {
            let tree = cx.background_executor().spawn(async move { scan::load(&file) }).await;
            let _ = this.update(cx, |v, cx| {
                // A scan started meanwhile has the view; its cache must not replace it.
                if v.target != target || !v.loading {
                    return;
                }
                v.loaded(tree);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The cache read for the target: its tree is shown, or the view goes idle.
    fn loaded(&mut self, tree: Option<Tree>) {
        self.loading = false;
        match tree {
            Some(t) if t.root == self.target => {
                self.tree = Arc::new(RwLock::new(t));
                self.cached = true;
                self.gen += 1;
            }
            _ => self.idle_clock = Instant::now(),
        }
    }

    fn reset_view(&mut self) {
        self.focus = 0;
        self.selected = None;
        self.hover = None;
        self.cam.p.snap(1.0);
        self.map_cache = None;
        self.ring_cache = None;
        self.kinds_cache = None;
        self.top_cache = None;
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.scan.take() {
            s.cancel();
        }
        let target = self.target.clone();
        let s = scan::start(&target, self.options_for(&target));
        self.tree = s.tree.clone();
        self.scan = Some(s);
        self.cached = false;
        self.scan_started = Instant::now();
        self.last_files = (0, Instant::now());
        self.rate = 0.0;
        self.reset_view();
        self.gen += 1;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let go_on = this.update(cx, |v, cx| {
                let Some(s) = v.scan.as_ref() else { return false };
                if !Arc::ptr_eq(&s.tree, &v.tree) {
                    return false;
                }
                let files = s.progress.files.load(Ordering::Relaxed);
                let (f0, t0) = v.last_files;
                let dt = t0.elapsed().as_secs_f64();
                if dt > 0.0 {
                    let now = (files.saturating_sub(f0)) as f64 / dt;
                    v.rate = if v.rate == 0.0 { now } else { v.rate * 0.6 + now * 0.4 };
                }
                v.last_files = (files, Instant::now());
                v.gen += 1;
                let done = s.done();
                if done {
                    v.finish(cx);
                }
                cx.notify();
                !done
            });
            if !matches!(go_on, Ok(true)) {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    fn stop_scan(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.scan.as_ref() {
            s.cancel();
            cx.notify();
        }
    }

    /// A scan ended: a finished one is cached and compared with the previous for the tile.
    fn finish(&mut self, cx: &mut Context<Self>) {
        let tree = self.tree.clone();
        let (home, target) = (self.home.clone(), self.target.clone());
        let elapsed = self.scan_started.elapsed();
        if let Some(s) = self.scan.as_ref() {
            let p = &s.progress;
            log::info!(
                "[scan] {}: {} files, {} folders, {} in {:.2}s ({:.0} files/s), {} unreadable",
                target.display(),
                p.files.load(Ordering::Relaxed),
                p.dirs.load(Ordering::Relaxed),
                size_text(p.bytes.load(Ordering::Relaxed)),
                elapsed.as_secs_f64(),
                p.files.load(Ordering::Relaxed) as f64 / elapsed.as_secs_f64().max(1e-3),
                p.errors.load(Ordering::Relaxed)
            );
        }
        cx.background_executor()
            .spawn(async move {
                let t = tree.read().unwrap();
                if t.at == 0 {
                    return; // stopped: a partial tree is not cached
                }
                let file = scan::cache_path(&home, &target);
                let old = scan::load(&file);
                if let Err(e) = scan::save(&t, &file) {
                    log::warn!("[cache] {}: {e}", file.display());
                }
                if let Some((path, by)) = old.as_ref().and_then(|o| scan::growth(o, &t)) {
                    write_growth(&home, &path, by);
                }
            })
            .detach();
    }

    // -------------------------------------------------------------------------------- the views

    fn set_view(&mut self, v: View, cx: &mut Context<Self>) {
        self.view = v;
        self.hover = None;
        if v == View::Clean && matches!(self.clean, Clean::None) {
            self.measure(cx);
        }
        cx.notify();
    }

    fn measure(&mut self, cx: &mut Context<Self>) {
        self.clean = Clean::Measuring;
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { cleanup::detect(&cleanup::Places::system(), fsops::have) }).await;
            let _ = this.update(cx, |v, cx| {
                v.clean = Clean::Ready(found);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn canvas_size(&self) -> (f32, f32) {
        self.canvas.get().map(|b| (b.size.width / px(1.0), b.size.height / px(1.0))).unwrap_or((800.0, 520.0))
    }

    fn map_cells(&mut self) -> Rc<Vec<Cell>> {
        let (w, h) = self.canvas_size();
        let key = (w.round() as i32, h.round() as i32);
        if let Some((f, g, k, cells)) = &self.map_cache {
            if *f == self.focus && *g == self.gen && *k == key {
                return cells.clone();
            }
        }
        let cells = Rc::new(draw::map_cells(&self.tree.read().unwrap(), self.focus, Rect::new(0.0, 0.0, w, h)));
        self.map_cache = Some((self.focus, self.gen, key, cells.clone()));
        cells
    }

    fn ring_segs(&mut self) -> Rc<Vec<Seg>> {
        if let Some((f, g, segs)) = &self.ring_cache {
            if *f == self.focus && *g == self.gen {
                return segs.clone();
            }
        }
        let segs = Rc::new(draw::ring_arcs(&self.tree.read().unwrap(), self.focus));
        self.ring_cache = Some((self.focus, self.gen, segs.clone()));
        segs
    }

    fn kinds(&mut self) -> [u64; KINDS] {
        if let Some((f, g, k)) = &self.kinds_cache {
            if *f == self.focus && *g == self.gen {
                return *k;
            }
        }
        let k = self.tree.read().unwrap().kinds_under(self.focus);
        self.kinds_cache = Some((self.focus, self.gen, k));
        k
    }

    fn tops(&mut self) -> Rc<(Vec<u32>, Vec<u32>)> {
        if let Some((f, g, k)) = &self.top_cache {
            if *f == self.focus && *g == self.gen {
                return k.clone();
            }
        }
        let t = self.tree.read().unwrap();
        let k = Rc::new((t.top_files(self.focus, TOP_N), t.top_dirs(self.focus, TOP_N)));
        drop(t);
        self.top_cache = Some((self.focus, self.gen, k.clone()));
        k
    }

    /// Zooms into `id` (a folder under the focus); `from` is where it is drawn now.
    fn zoom_in(&mut self, id: u32, cx: &mut Context<Self>) {
        let tree = self.tree.clone();
        let t = tree.read().unwrap();
        if id == self.focus || !t.get(id).is_dir() || t.get(id).first == scan::NONE {
            return;
        }
        // The child of the focus on the way to `id`: the block that grows.
        let chain = t.chain(id);
        let Some(at) = chain.iter().position(|n| *n == self.focus) else { return };
        let step = chain[(at + 1).min(chain.len() - 1)];
        drop(t);
        let (w, h) = self.canvas_size();
        let full = Rect::new(0.0, 0.0, w, h);
        self.cam.map_from = self.map_cells().iter().find(|c| c.id == step).map(|c| c.r).unwrap_or(full);
        self.cam.ring_from = self.ring_segs().iter().find(|c| c.id == step).map(|s| (s.arc.a0, s.arc.a1)).unwrap_or((0.0, 1.0));
        // The ring zooms by turning the clicked arc's span into the whole turn: start the new
        // layout inside that span.
        self.focus = id;
        self.hover = None;
        self.kick();
        cx.notify();
    }

    fn zoom_to(&mut self, id: u32, cx: &mut Context<Self>) {
        if id == self.focus {
            return;
        }
        if self.tree.read().unwrap().under(id, self.focus) {
            self.zoom_in(id, cx);
        } else {
            self.zoom_out_to(id, cx);
        }
    }

    fn zoom_out(&mut self, cx: &mut Context<Self>) {
        if self.focus == 0 {
            return;
        }
        let parent = self.tree.read().unwrap().get(self.focus).parent;
        self.zoom_out_to(parent, cx);
    }

    /// Zooms out to an ancestor: the old focus starts as the whole view and shrinks to its place.
    fn zoom_out_to(&mut self, id: u32, cx: &mut Context<Self>) {
        let tree = self.tree.clone();
        let t = tree.read().unwrap();
        let chain = t.chain(self.focus);
        let Some(at) = chain.iter().position(|n| *n == id) else { return };
        // The old focus's ancestor that is a child of the new focus.
        let step = chain.get(at + 1).copied().unwrap_or(self.focus);
        drop(t);
        let old = self.focus;
        self.focus = id;
        self.hover = None;
        self.selected = Some(old);
        let (w, h) = self.canvas_size();
        let full = Rect::new(0.0, 0.0, w, h);
        let r = self.map_cells().iter().find(|c| c.id == step).map(|c| c.r).filter(|r| r.area() > 1.0);
        // The camera that shows only `r` across the whole view.
        self.cam.map_from = r.map(|r| full.through(r, full)).unwrap_or(full);
        let span = self.ring_segs().iter().find(|c| c.id == step).map(|s| (s.arc.a0, s.arc.a1)).filter(|s| s.1 - s.0 > 1e-4);
        self.cam.ring_from = span.map(|(a0, a1)| (-a0 / (a1 - a0), (1.0 - a0) / (a1 - a0))).unwrap_or((0.0, 1.0));
        self.kick();
        cx.notify();
    }

    /// Starts the zoom spring (calm, no overshoot); reduce motion and the lean tier land at once.
    fn kick(&mut self) {
        let mode = motion::mode();
        self.cam.p.snap(0.0);
        self.cam.p.to(1.0);
        if mode.reduce || mode.lean {
            self.cam.p.snap(1.0);
        }
        self.clock.rest();
    }

    fn animate(&mut self) -> bool {
        let dt = self.clock.tick();
        let reduce = motion::mode().reduce;
        let mut moving = self.cam.p.step(dt, reduce);
        if let Some(m) = self.menu.as_mut() {
            moving |= m.step(dt, reduce);
        }
        if !moving {
            self.clock.rest();
        }
        moving
    }

    fn map_view(&self) -> Rect {
        let (w, h) = self.canvas_size();
        Rect::lerp(self.cam.map_from, Rect::new(0.0, 0.0, w, h), self.cam.p.get())
    }

    // -------------------------------------------------------------------------------- pointer

    fn local(&self, p: Point<Pixels>) -> Option<(f32, f32)> {
        let b = self.canvas.get()?;
        Some(((p.x - b.origin.x) / px(1.0), (p.y - b.origin.y) / px(1.0)))
    }

    fn hit_at(&mut self, p: Point<Pixels>) -> Option<u32> {
        let (x, y) = self.local(p)?;
        match self.view {
            View::Map => {
                let cells = self.map_cells();
                draw::hit(&cells, x, y).map(|c| c.id)
            }
            View::Ring => {
                let (w, h) = self.canvas_size();
                let (cx_, cy_, radius) = draw::ring_geometry(w, h);
                let (r, turn) = layout::polar(x, y, cx_, cy_, radius);
                if r < draw::HOLE {
                    return Some(self.focus);
                }
                let segs = self.ring_segs();
                draw::ring_hit(&segs, r, turn).map(|s| s.id)
            }
            _ => None,
        }
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let h = self.hit_at(ev.position);
        if h != self.hover {
            self.hover = h;
            cx.notify();
        }
    }

    fn on_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        if ev.button == MouseButton::Right {
            match self.hit_at(ev.position) {
                Some(id) => self.item_menu(id, ev.position, cx),
                None => self.zoom_out(cx),
            }
            return;
        }
        let Some(id) = self.hit_at(ev.position) else { return };
        if id == self.focus {
            // The ring's centre: back out.
            self.zoom_out(cx);
            return;
        }
        self.selected = Some(id);
        let tree = self.tree.clone();
        let t = tree.read().unwrap();
        let chain = t.chain(id);
        let step = chain.iter().position(|n| *n == self.focus).and_then(|i| chain.get(i + 1)).copied();
        drop(t);
        if let Some(step) = step {
            self.zoom_in(step, cx);
        }
        cx.notify();
    }

    // -------------------------------------------------------------------------------- deleting

    fn ask_delete(&mut self, forever: bool, cx: &mut Context<Self>) {
        let Some(id) = self.selected.or(self.hover).filter(|i| *i != 0) else { return };
        let t = self.tree.read().unwrap();
        let (path, name) = (t.path(id), t.get(id).name.to_string());
        drop(t);
        self.ask_paths(vec![path], name, forever, cx);
    }

    /// The confirm for these items, unless one of them is a place that is never touched (the root, a
    /// filesystem's own folder, home, system files): then a message says why and nothing is asked.
    fn ask_paths(&mut self, paths: Vec<PathBuf>, name: String, forever: bool, cx: &mut Context<Self>) {
        let guard = safety::Guard::new(self.home.clone(), self.walls.clone());
        for p in &paths {
            if let Err(no) = guard.check(p) {
                self.set_status(format!("{}: {}", fsops::display_path(p), t(no.key())), true, cx);
                return;
            }
        }
        self.confirm = if forever { Confirm::forever(paths, name) } else { Confirm::trash(paths, name) };
        cx.notify();
    }

    fn ask_clean(&mut self, c: &Candidate, cx: &mut Context<Self>) {
        let name = t(c.key).to_string();
        match &c.act {
            Act::Suggest(cmd) => {
                cx.write_to_clipboard(ClipboardItem::new_string(cmd.to_string()));
                self.set_status(format!("{}: {cmd}", t("copied")), false, cx);
            }
            Act::EmptyTrash => {
                self.confirm = Confirm::empty_trash(name);
                cx.notify();
            }
            Act::TrashContents | Act::TrashEach => {
                let own = self.home.join(".cache/os-disk");
                self.confirm = Confirm::trash(cleanup::items(c, &own), name);
                cx.notify();
            }
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(order) = self.confirm.confirm() else {
            cx.notify();
            return;
        };
        self.run(order, cx);
    }

    fn run(&mut self, order: Order, cx: &mut Context<Self>) {
        self.busy = true;
        let o = order.clone();
        cx.spawn(async move |this, cx| {
            let (done, error) = cx.background_executor().spawn(async move { cleanup::perform(&o) }).await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                {
                    let mut t = v.tree.write().unwrap();
                    for p in &done {
                        if let Some(id) = t.find(p) {
                            t.remove(id);
                        }
                    }
                }
                if v.selected.is_some_and(|s| v.tree.read().unwrap().get(s).flags & scan::GONE != 0) {
                    v.selected = None;
                }
                if v.tree.read().unwrap().get(v.focus).flags & scan::GONE != 0 {
                    v.reset_view();
                }
                v.hover = None;
                v.gen += 1;
                match error {
                    Some(e) => v.set_status(e, true, cx),
                    None => v.set_status(t(if order.forever { "deleted" } else { "trashed" }), false, cx),
                }
                if !matches!(v.clean, Clean::None) {
                    v.measure(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    // -------------------------------------------------------------------------------- places and menus

    /// Scans a folder as the scan root, now (a menu's choice is asked for).
    fn scan_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(s) = self.scan.take() {
            s.cancel();
        }
        self.tree = Arc::new(RwLock::new(Tree::new(&path)));
        self.target = path;
        self.cached = false;
        self.loading = false;
        if self.view == View::Clean {
            self.view = View::Map;
        }
        self.start_scan(cx);
    }

    /// Adds a folder to the places (typed, suggested or from a menu) and opens it.
    fn add_place(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        match self.places.add(text) {
            Ok(p) => {
                if let Err(e) = self.places.save() {
                    log::warn!("[places] {}: {e}", places::file().display());
                    self.set_status(e.to_string(), true, cx);
                }
                self.open(p, cx);
                true
            }
            Err(e) => {
                self.set_status(t(e.key()), true, cx);
                false
            }
        }
    }

    fn remove_place(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.places.remove(path) {
            return;
        }
        if let Err(e) = self.places.save() {
            log::warn!("[places] {}: {e}", places::file().display());
            self.set_status(e.to_string(), true, cx);
        }
        if self.target == path {
            self.open(PathBuf::from("/"), cx);
        }
        cx.notify();
    }

    /// Opens the path field in the left column.
    fn begin_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("ph_folder"));
            i.set_single_line(cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, |this, _i, ev: &TextInputEvent, window, cx| this.on_add_input(ev, window, cx));
        input.update(cx, |i, cx| i.set_text("~/", window, cx));
        window.focus(&input.focus_handle(cx), cx);
        self.add = Some(Add { input, _sub: sub });
        cx.notify();
    }

    fn end_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn on_add_input(&mut self, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Submit(text) => {
                if self.add_place(text, cx) {
                    self.end_add(window, cx);
                }
            }
            TextInputEvent::Cancel => self.end_add(window, cx),
            _ => {}
        }
    }

    /// Tab in the path field: completes the folder name.
    fn complete_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.add else { return };
        let input = a.input.clone();
        if let Some(done) = places::complete(input.read(cx).text()) {
            input.update(cx, |i, cx| i.set_text(done, window, cx));
        }
    }

    /// The menu of an item of the tree. The scan root and a filesystem's own folder get a place's
    /// menu: scanning, showing and copying them, never deleting.
    fn item_subject(&self, id: u32) -> Subject {
        let t = self.tree.read().unwrap();
        let n = t.get(id);
        let path = t.path(id);
        if id == 0 || n.flags & scan::MOUNT != 0 {
            return Subject::Place { path, custom: false };
        }
        let dir = n.is_dir();
        let ask = menu::ask_prompt(&path, dir, n.size, n.items as u32);
        Subject::Item { ask, listed: self.places.has(&path), dir, path }
    }

    fn clean_subject(&self, i: usize) -> Option<(Subject, String)> {
        let Clean::Ready(list) = &self.clean else { return None };
        let c = list.get(i)?;
        let name = t(c.key).to_string();
        let ask = menu::ask_clean_prompt(&name, c.size, &c.paths);
        Some((Subject::Clean { index: i, act: c.act.clone(), first: c.paths.first().cloned(), ask }, name))
    }

    fn item_menu(&mut self, id: u32, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.selected = Some(id).filter(|i| *i != 0);
        let s = self.item_subject(id);
        self.open_menu(&s, "", at.x / px(1.0), at.y / px(1.0));
        cx.notify();
    }

    fn clean_menu(&mut self, i: usize, at: (f32, f32), cx: &mut Context<Self>) {
        if let Some((s, name)) = self.clean_subject(i) {
            self.open_menu(&s, &name, at.0, at.1);
            cx.notify();
        }
    }

    /// The menu key (Shift+F10): the menu of the selected item, else the one under the pointer, else
    /// the folder shown; in the reclaimable view the row under the pointer.
    fn key_menu(&mut self, cx: &mut Context<Self>) {
        let mut at = self.pointer;
        if self.view == View::Clean {
            let i = self.clean_hot.unwrap_or(0);
            self.clean_menu(i, at, cx);
            return;
        }
        let id = self.selected.or(self.hover).unwrap_or(self.focus);
        // A map block: the menu opens on the block itself.
        if self.view == View::Map {
            if let (Some(b), Some(c)) = (self.canvas.get(), self.map_cells().iter().find(|c| c.id == id)) {
                at = (b.origin.x / px(1.0) + c.r.x + c.r.w / 2.0, b.origin.y / px(1.0) + c.r.y + c.r.h / 2.0);
            }
        }
        let s = self.item_subject(id);
        self.open_menu(&s, "", at.0, at.1);
        cx.notify();
    }

    // -------------------------------------------------------------------------------- the agent

    fn summary(&mut self) -> String {
        let kinds = self.kinds();
        let tops = self.tops();
        let tree = self.tree.read().unwrap();
        let focus = fsops::display_path(&tree.path(self.focus));
        let mut s = String::new();
        if let Some(m) = mounts::holding(&self.mounts, &self.target) {
            s += &format!("My {} filesystem at {} ({}) is {:.0}% full: {} used, {} free. ", m.fstype, m.point.display(), m.device, m.frac() * 100.0, size_text(m.used()), size_text(m.avail));
        }
        s += &format!("Disk usage under {focus}: {} in {} items", size_text(tree.get(self.focus).size), count_text(tree.get(self.focus).items as u64));
        let mut by: Vec<(Kind, u64)> = Kind::ALL.iter().map(|k| (*k, kinds[*k as usize])).filter(|x| x.1 > 0).collect();
        by.sort_by(|a, b| b.1.cmp(&a.1));
        s += &format!(". By type: {}", by.iter().map(|(k, b)| format!("{} {}", k.english(), size_text(*b))).collect::<Vec<_>>().join(", "));
        s += &format!(
            ". Largest folders: {}",
            tops.1.iter().take(8).map(|i| format!("{} {}", fsops::display_path(&tree.path(*i)), size_text(tree.get(*i).size))).collect::<Vec<_>>().join("; ")
        );
        s += &format!(
            ". Largest files: {}",
            tops.0.iter().take(8).map(|i| format!("{} {}", fsops::display_path(&tree.path(*i)), size_text(tree.get(*i).size))).collect::<Vec<_>>().join("; ")
        );
        if let Clean::Ready(c) = &self.clean {
            s += &format!(
                ". Reclaimable: {}",
                c.iter().map(|c| format!("{} {}", t(c.key), c.size.map(size_text).unwrap_or_else(|| "needs root".into()))).collect::<Vec<_>>().join(", ")
            );
        }
        s += ". Explain where my space goes and what I could safely clean up; do not delete or run anything as root without asking me.";
        s
    }

    fn ask_agent(&mut self, cx: &mut Context<Self>) {
        let s = self.summary();
        self.send_agent(&s, cx);
    }

    fn send_agent(&mut self, s: &str, cx: &mut Context<Self>) {
        match fsops::write_inbox(s) {
            Ok(()) => self.set_status(t("sent_agent"), false, cx),
            Err(e) => self.set_status(e.to_string(), true, cx),
        }
    }

    // -------------------------------------------------------------------------------- keys

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if self.menu.is_some() {
            self.menu_key(&ks.key, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.add.is_some() {
            // The path field has the keyboard; Tab completes.
            if ks.key == "tab" {
                self.complete_add(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        let asking = self.confirm.asking();
        match ks.key.as_str() {
            "f10" if ks.modifiers.shift => self.key_menu(cx),
            "menu" | "contextmenu" | "apps" => self.key_menu(cx),
            "enter" | "y" if asking => self.confirm(cx),
            "escape" | "n" if asking => {
                self.confirm.cancel();
                cx.notify();
            }
            "escape" if self.scanning() => self.stop_scan(cx),
            "escape" if self.focus != 0 && matches!(self.view, View::Map | View::Ring | View::Top) => self.zoom_out(cx),
            "escape" => window.remove_window(),
            "backspace" => self.zoom_out(cx),
            "delete" => self.ask_delete(ks.modifiers.shift, cx),
            "f5" | "r" if !self.scanning() => self.start_scan(cx),
            "enter" if self.phase() == Phase::Idle => self.start_scan(cx),
            "1" => self.set_view(View::Map, cx),
            "2" => self.set_view(View::Ring, cx),
            "3" => self.set_view(View::Top, cx),
            "4" => self.set_view(View::Clean, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    // -------------------------------------------------------------------------------- drawing

    /// A header key: the kit's (os-files' look).
    fn key(&self, id: &'static str, ic: Icon, tip_key: &'static str, keys: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
        Key::new(id, ic, t(tip_key)).keys(keys).on(on).el()
    }

    /// os-files' header: the focus dot, the filesystem being looked at, the views, scan and ask.
    fn render_header(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let view_key = |this: &Self, id: &'static str, ic: Icon, tip: &'static str, keys: &'static str, v: View| {
            this.key(id, ic, tip, keys, this.view == v).on_click(cx.listener(move |this, _e, _w, cx| this.set_view(v, cx)))
        };
        let scanning = self.scanning();
        kit::title_strip(focused)
            .child(kit::doc_name(Icon::HardDrive, fsops::display_path(&self.target)))
            .child(kit::spacer())
            .child(
                kit::cluster()
                    .child(view_key(self, "v-map", Icon::Grid, "view_map", "1", View::Map))
                    .child(view_key(self, "v-ring", Icon::ChartPie, "view_ring", "2", View::Ring))
                    .child(view_key(self, "v-top", Icon::List, "view_top", "3", View::Top))
                    .child(view_key(self, "v-clean", Icon::Erase, "view_clean", "4", View::Clean)),
            )
            .child(kit::divider())
            .child(
                kit::cluster()
                    .child(if scanning {
                        self.key("d-stop", Icon::Stop, "stop", "ESC", false).on_click(cx.listener(|this, _e, _w, cx| this.stop_scan(cx)))
                    } else {
                        let idle = self.phase() == Phase::Idle;
                        self.key("d-scan", if idle { Icon::Search } else { Icon::Refresh }, if idle { "scan_this" } else { "rescan" }, "F5", false).on_click(cx.listener(|this, _e, _w, cx| this.start_scan(cx)))
                    })
                    .child(Key::new("d-ask", Icon::Sparkles, t("ask")).agent().el().on_click(cx.listener(|this, _e, _w, cx| this.ask_agent(cx)))),
            )
            .child(kit::window_keys())
    }

    /// A place's card in the left column: bare until hovered, the open one latched (a key cap with
    /// the lit seam); a click opens it, a right click is its menu.
    fn place_card(&self, i: usize, path: &Path, custom: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let on = path == self.target;
        let (open, menu_path) = (path.to_path_buf(), path.to_path_buf());
        div()
            .id(("place", i))
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(style::RADIUS))
            .border_1()
            .border_color(if on { style::edge_lit() } else { style::edge() })
            .when(on, |d| d.bg(style::key()))
            .cursor_pointer()
            .when(!on, |d| d.hover(|s| s.bg(style::key_hover())))
            .on_click(cx.listener(move |this, _e, _w, cx| {
                if this.target != open || this.scan.is_none() && !this.cached {
                    this.open(open.clone(), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                    this.open_menu(&Subject::Place { path: menu_path.clone(), custom }, "", ev.position.x / px(1.0), ev.position.y / px(1.0));
                    cx.notify();
                }),
            )
    }

    /// A mounted filesystem as an instrument: the used share in dots, a meter, the numbers, what it is.
    fn render_mount(&self, i: usize, m: &Mount, custom: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let frac = m.frac();
        let full = frac >= 0.9;
        let pct = format!("{:.0}%", frac * 100.0);
        let readout = if dotmatrix::supports(&pct) { dotmatrix::dot_text(&pct, 2.0, if full { style::red() } else { style::text() }, style::dot_off_tile()) } else { body(pct, style::text()).into_any_element() }; // red: NEEDS-YOU (almost full)
        let mut notes = vec![m.fstype.clone()];
        if let Some(c) = &m.compress {
            notes.push(c.clone());
        }
        if let Some(s) = &m.subvol {
            notes.push(s.clone());
        }
        if m.read_only {
            notes.push(t("read_only").to_lowercase());
        }
        self.place_card(i, &m.point, custom, cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon(if m.point.starts_with("/run/media") || m.point.starts_with("/media") { Icon::Usb } else { Icon::HardDrive }, 14.0, style::muted()))
                    .child(body(m.point.display().to_string(), style::text()).min_w_0().truncate()),
            )
            .child(div().flex().items_end().justify_between().child(readout).child(label(format!("{} {}", size_text(m.avail), t("free")), style::muted()).font_features(style::tabular())))
            .child(div().h(px(6.0)).w_full().rounded_full().bg(style::dot_off_tile()).child(div().h_full().w(gpui::relative(frac.clamp(0.0, 1.0))).rounded_full().bg(if full { style::red() } else { style::text() }))) // red: NEEDS-YOU
            .child(label(format!("{} / {} {}", size_text(m.used()), size_text(m.total), t("used")), style::muted()).font_features(style::tabular()))
            .child(label(notes.join(" · "), style::faint()).truncate())
            .child(label(m.device.clone(), style::faint()).truncate())
    }

    /// A folder the user added (or "/" when the mounts are unknown): its name and where it lives.
    fn render_folder(&self, i: usize, path: &Path, custom: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let on = mounts::holding(&self.mounts, path).map(|m| format!("{} · {} {}", m.fstype, size_text(m.avail), t("free")));
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        self.place_card(i, path, custom, cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon(if path == self.home { Icon::Home } else { Icon::Folder }, 14.0, style::muted()))
                    .child(body(name, style::text()).min_w_0().truncate()),
            )
            .child(label(fsops::display_path(path), style::faint()).truncate())
            .children(on.map(|n| label(n, style::muted()).truncate().font_features(style::tabular())))
    }

    /// The left column: "/" and the folders the user added, then the Add key (or its path field).
    fn render_side(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cards: Vec<_> = self
            .places
            .entries()
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let custom = i > 0;
                match self.mounts.iter().find(|m| m.point == *p) {
                    Some(m) => self.render_mount(i, m, custom, cx).into_any_element(),
                    None => self.render_folder(i, p, custom, cx).into_any_element(),
                }
            })
            .collect();
        let bottom = match &self.add {
            Some(a) => div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .h(px(32.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(10.0))
                        .bg(style::bg())
                        .border_1()
                        .border_color(style::edge_lit())
                        .child(icon(Icon::FolderPlus, 14.0, style::muted()))
                        .child(div().flex_1().min_w_0().child(a.input.clone())),
                )
                .child(label(t("add_hint"), style::faint()).px(px(4.0)))
                .into_any_element(),
            None => kit::text_key("add-place", Some(Icon::FolderPlus), t("add_folder"), false)
                .w_full()
                .justify_center()
                .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _w, cx| {
                    let at = ev.position();
                    this.open_add_menu(at.x / px(1.0), at.y / px(1.0));
                    cx.notify();
                }))
                .into_any_element(),
        };
        div()
            .id("side")
            .w(px(SIDE_W))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(div().flex().items_center().gap(px(6.0)).px(px(4.0)).h(px(22.0)).child(icon(Icon::HardDrive, 12.0, style::muted())).child(label(t("places"), style::muted())))
            .child(div().id("side-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(8.0)).children(cards))
            .child(bottom)
    }

    fn render_crumbs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t_ = self.tree.read().unwrap();
        let chain = t_.chain(self.focus);
        let node = t_.get(self.focus);
        let (size, items) = (node.size, node.items);
        let names: Vec<(u32, String)> = chain.iter().map(|i| (*i, if *i == 0 { fsops::display_path(&t_.root) } else { t_.get(*i).name.to_string() })).collect();
        drop(t_);
        let last = names.len() - 1;
        let mut row = div().flex().items_center().gap(px(2.0)).min_w_0().overflow_hidden();
        for (k, (id, name)) in names.into_iter().enumerate() {
            if k > 0 {
                row = row.child(icon(Icon::ChevronRight, 12.0, style::faint()));
            }
            let here = k == last;
            row = row.child(
                div()
                    .id(("crumb", k))
                    .flex_none()
                    .h(px(24.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .rounded(px(6.0))
                    .when(!here, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
                    .child(body(name, if here { style::text() } else { style::muted() }))
                    .on_click(cx.listener(move |this, _e, _w, cx| this.zoom_to(id, cx))),
            );
        }
        let when = {
            let at = self.tree.read().unwrap().at;
            if self.scanning() {
                None
            } else if at == 0 && self.scan.is_some() {
                Some(t("stopped").to_string())
            } else if at > 0 {
                Some(format!("{} {}", t(if self.cached { "from_cache" } else { "scanned" }), fsops::format_time(std::time::UNIX_EPOCH + Duration::from_secs(at))))
            } else {
                None
            }
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id("up")
                    .flex_none()
                    .size(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .when(self.focus != 0, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
                    .tooltip(tip_keys(t("up"), "BACKSPACE"))
                    .child(icon(Icon::ArrowUp, 14.0, if self.focus != 0 { style::muted() } else { style::faint() }))
                    .on_click(cx.listener(|this, _e, _w, cx| this.zoom_out(cx))),
            )
            .child(row)
            .child(div().flex_1())
            .children(when.map(|w| label(w, style::faint()).flex_none()))
            .child(label(format!("{} · {} {}", size_text(size), count_text(items as u64), t("items")), style::muted()).flex_none().font_features(style::tabular()))
    }

    /// The treemap or the ring, with the labels of the larger blocks over it.
    fn render_picture(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let empty = self.tree.read().unwrap().get(self.focus).size == 0;
        if empty {
            let scanning = self.scanning() || self.loading;
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .child(icon(if scanning { Icon::Loader } else { Icon::HardDrive }, 20.0, style::faint()))
                .when(!self.loading, |d| d.child(label(t(if scanning { "scanning" } else { "empty" }), style::faint())))
                .into_any_element();
        }
        let at_rest = self.cam.p.at_rest();
        let canvas_cell = self.canvas.clone();
        let (hover, selected) = (self.hover, self.selected);
        let (picture, labels): (gpui::AnyElement, Vec<gpui::AnyElement>) = match self.view {
            View::Ring => {
                let segs = self.ring_segs();
                let p = self.cam.p.get();
                let (f0, f1) = self.cam.ring_from;
                let map = move |turn: f32| {
                    let from = f0 + (f1 - f0) * turn;
                    from + (turn - from) * p
                };
                let s2 = segs.clone();
                let pic = canvas(
                    move |b, window, _| {
                        let changed = canvas_cell.get().map(|o| o.size != b.size).unwrap_or(true);
                        canvas_cell.set(Some(b));
                        if changed {
                            window.refresh();
                        }
                    },
                    move |b, (), window, _| draw::paint_ring(window, b, &s2, map, hover, selected),
                )
                .size_full()
                .into_any_element();
                let t_ = self.tree.read().unwrap();
                let n = t_.get(self.focus);
                let centre = div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .child(div().font_family(style::sans()).text_size(px(style::size::LEAD)).text_color(style::text()).font_features(style::tabular()).child(size_text(n.size)))
                    .child(label(if self.focus == 0 { fsops::display_path(&t_.root) } else { n.name.to_string() }, style::muted()).max_w(px(140.0)).truncate());
                (pic, if at_rest { vec![centre.into_any_element()] } else { Vec::new() })
            }
            _ => {
                let cells = self.map_cells();
                let view = self.map_view();
                let c2 = cells.clone();
                let pic = canvas(
                    move |b, window, _| {
                        let changed = canvas_cell.get().map(|o| o.size != b.size).unwrap_or(true);
                        canvas_cell.set(Some(b));
                        if changed {
                            window.refresh();
                        }
                    },
                    move |b, (), window, _| draw::paint_map(window, b, &c2, view, hover, selected),
                )
                .size_full()
                .into_any_element();
                let labels = if at_rest { self.map_labels(&cells) } else { Vec::new() };
                (pic, labels)
            }
        };
        div()
            .id("picture")
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .rounded(px(style::RADIUS))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| this.on_move(ev, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _w, cx| this.on_down(ev, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _w, cx| this.on_down(ev, cx)))
            .on_hover(cx.listener(|this, inside: &bool, _w, cx| {
                if !*inside && this.hover.is_some() {
                    this.hover = None;
                    cx.notify();
                }
            }))
            .child(picture)
            .children(labels)
            .into_any_element()
    }

    /// Names and sizes on the blocks that have room: folders in their strip, files at their corner.
    fn map_labels(&self, cells: &[Cell]) -> Vec<gpui::AnyElement> {
        let t_ = self.tree.read().unwrap();
        let mut out = Vec::new();
        for c in cells {
            // A folder's name goes in its strip; one drawn whole (too small to open) is labelled like a file.
            let roomy = if c.head { c.r.w > 70.0 } else { !c.open && c.r.w > 70.0 && c.r.h > 34.0 };
            if !roomy || out.len() >= 160 {
                continue;
            }
            let n = t_.get(c.id);
            let ink = if c.head { style::text() } else { draw::ink_on(if c.dir { draw::CLOSED } else { draw::tone(c.kind) }) };
            let line = div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .overflow_hidden()
                .child(div().font_family(style::sans()).text_size(px(11.0)).text_color(ink).min_w_0().truncate().child(n.name.to_string()))
                .child(label(size_text(n.size), if c.head { style::muted() } else { ink }).flex_none().font_features(style::tabular()));
            out.push(div().absolute().left(px(c.r.x + 5.0)).top(px(c.r.y + 2.0)).w(px((c.r.w - 10.0).max(0.0))).h(px(14.0)).child(line).into_any_element());
        }
        out
    }

    /// The type breakdown of the focus as one bar with its legend.
    fn render_types(&mut self) -> impl IntoElement {
        let kinds = self.kinds();
        let total: u64 = kinds.iter().sum();
        let mut by: Vec<(Kind, u64)> = Kind::ALL.iter().map(|k| (*k, kinds[*k as usize])).filter(|x| x.1 > 0).collect();
        by.sort_by(|a, b| b.1.cmp(&a.1));
        let hover_kind = self.hover.and_then(|h| {
            let t_ = self.tree.read().unwrap();
            let n = t_.get(h);
            (!n.is_dir()).then_some(n.kind)
        });
        let bar = div().h(px(10.0)).w_full().flex().gap(px(2.0)).children(by.iter().map(|(k, b)| {
            let f = *b as f32 / total.max(1) as f32;
            let ink = if hover_kind == Some(*k) { style::blend(draw::kind_color(*k), style::accent(), 0.35) } else { draw::kind_color(*k) };
            div().h_full().flex_basis(gpui::relative(f)).flex_grow(f.max(0.0001)).min_w(px(2.0)).rounded(px(2.0)).bg(ink)
        }));
        let legend = div().flex().flex_wrap().gap_x(px(14.0)).gap_y(px(4.0)).children(by.iter().map(|(k, b)| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().size(px(8.0)).rounded(px(2.0)).bg(draw::kind_color(*k)))
                .child(label(t(k.key()), if hover_kind == Some(*k) { style::text() } else { style::muted() }))
                .child(label(size_text(*b), style::faint()).font_features(style::tabular()))
        }));
        div().flex().flex_col().gap(px(8.0)).child(bar).child(legend)
    }

    fn render_top(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let tops = self.tops();
        let t_ = self.tree.clone();
        let tree = t_.read().unwrap();
        let list = |this: &Self, title: &'static str, ids: &[u32], cx: &mut Context<Self>| {
            let max = ids.first().map(|i| tree.get(*i).size).unwrap_or(1).max(1);
            let rows: Vec<gpui::AnyElement> = ids
                .iter()
                .enumerate()
                .map(|(k, id)| {
                    let id = *id;
                    let n = tree.get(id);
                    let sel = this.selected == Some(id);
                    let parent = tree.path(n.parent);
                    let gid = SharedString::from(format!("{title}-{k}"));
                    let dir = n.is_dir();
                    div()
                        .id((title, k))
                        .group(gid.clone())
                        .h(px(ROW_H + 6.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .when(sel, |d| d.bg(style::key()))
                        .when(!sel, |d| d.hover(|s| s.bg(style::key_hover())))
                        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _w, cx| {
                            this.selected = Some(id);
                            if dir && ev.click_count() >= 2 {
                                this.view = View::Map;
                                this.zoom_to(id, cx);
                            }
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _w, cx| this.item_menu(id, ev.position, cx)))
                        .child(icon(if dir { Icon::Folder } else { kind_icon(n.kind) }, 14.0, style::muted()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(body(n.name.to_string(), style::text()).truncate())
                                .child(label(fsops::display_path(&parent), style::faint()).truncate()),
                        )
                        .child(div().w(px(80.0)).flex_none().h(px(4.0)).rounded_full().bg(style::dot_off_tile()).child(div().h_full().w(gpui::relative(n.size as f32 / max as f32)).rounded_full().bg(style::muted())))
                        .child(label(size_text(n.size), style::text()).w(px(64.0)).flex_none().flex().justify_end().font_features(style::tabular()))
                        .child(
                            div()
                                .id((if dir { "trash-d" } else { "trash-f" }, k))
                                .w(px(28.0))
                                .h(px(24.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.0))
                                .invisible()
                                .when(sel, |d| d.visible())
                                .group_hover(gid.clone(), |s| s.visible())
                                .hover(|s| s.bg(style::key_hover()))
                                .tooltip(tip_keys(t("to_trash"), "DEL"))
                                .child(icon(Icon::Trash, 14.0, style::muted()))
                                .on_click(cx.listener(move |this, _e, _w, cx| {
                                    cx.stop_propagation();
                                    this.selected = Some(id);
                                    this.ask_delete(false, cx);
                                })),
                        )
                        .into_any_element()
                })
                .collect();
            div()
                .flex_1()
                .min_w_0()
                .p(px(14.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .rounded(px(style::RADIUS))
                .bg(style::card()).border_1().border_color(style::edge()) // os-files' main pane (kit::pane)
                .child(div().flex().items_center().gap(px(6.0)).child(icon(if title == "largest_dirs" { Icon::Folder } else { Icon::File }, 14.0, style::muted())).child(label(t(title), style::muted())))
                .child(div().id(title).flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows))
        };
        let files = list(self, "largest_files", &tops.0, cx);
        let dirs = list(self, "largest_dirs", &tops.1, cx);
        div().flex_1().min_h_0().flex().gap(px(PAD)).child(files).child(dirs)
    }

    fn render_clean(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<gpui::AnyElement> = match &self.clean {
            Clean::Ready(list) => list
                .iter()
                .enumerate()
                .map(|(k, c)| {
                    let c2 = c.clone();
                    let (ic, tip_key) = match &c.act {
                        Act::Suggest(_) => (Icon::Copy, "copy_cmd"),
                        Act::EmptyTrash => (Icon::Erase, "empty_trash"),
                        _ => (Icon::Trash, "to_trash"),
                    };
                    let destructive = c.act == Act::EmptyTrash;
                    let gid = SharedString::from(format!("clean-{k}"));
                    let size = match c.size {
                        Some(b) => label(size_text(b), style::text()),
                        None => label(t("needs_root"), style::faint()),
                    };
                    div()
                        .id(("clean", k))
                        .min_h(px(52.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .hover(|s| s.bg(style::key_hover()))
                        .on_hover(cx.listener(move |this, hovered: &bool, _w, _cx| {
                            if *hovered {
                                this.clean_hot = Some(k);
                            }
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _w, cx| this.clean_menu(k, (ev.position.x / px(1.0), ev.position.y / px(1.0)), cx)))
                        .child(icon(
                            match c.key {
                                "c_pacman" => Icon::Package,
                                "c_trash" => Icon::Trash,
                                "c_journal" => Icon::ScrollText,
                                "c_targets" => Icon::FolderTree,
                                "c_docker" => Icon::Archive,
                                _ => Icon::Database,
                            },
                            16.0,
                            style::muted(),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(body(t(c.key), style::text()))
                                .child(label(t(c.note), style::faint()))
                                .when_some(
                                    match &c.act {
                                        Act::Suggest(cmd) => Some(cmd.to_string()),
                                        Act::TrashEach => Some(c.paths.iter().map(|p| fsops::display_path(p)).collect::<Vec<_>>().join("  ")),
                                        _ => None,
                                    },
                                    |d, line| d.child(label(line, style::muted()).truncate()),
                                ),
                        )
                        .child(size.w(px(150.0)).flex_none().flex().justify_end().font_features(style::tabular()))
                        .child(
                            div()
                                .id(("clean-act", k))
                                .group(gid.clone())
                                .size(px(30.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(9.0))
                                .bg(style::key())
                                .cursor_pointer()
                                .hover(|s| s.bg(style::key_hover()))
                                .tooltip(tip(t(tip_key)))
                                .child(icon(ic, 16.0, style::muted()).when(destructive, |i| i.group_hover(gid.clone(), |s| s.text_color(style::red())))) // red: DESTRUCTIVE, only while hovered
                                .on_click(cx.listener(move |this, _e, _w, cx| this.ask_clean(&c2, cx))),
                        )
                        .into_any_element()
                })
                .collect(),
            _ => Vec::new(),
        };
        let total: u64 = match &self.clean {
            Clean::Ready(l) => l.iter().filter(|c| !matches!(c.act, Act::Suggest(_)) && c.key != "c_pip").filter_map(|c| c.size).sum(),
            _ => 0,
        };
        let measuring = matches!(self.clean, Clean::Measuring | Clean::None);
        div()
            .flex_1()
            .min_h_0()
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(style::RADIUS))
            .bg(style::card()).border_1().border_color(style::edge()) // os-files' main pane (kit::pane)
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .child(div().flex().items_center().gap(px(6.0)).child(icon(Icon::Erase, 14.0, style::muted())).child(label(t(if measuring { "measuring" } else { "reclaimable" }), style::muted())))
                    .when(!measuring, |d| d.child(div().font_family(style::sans()).text_size(px(style::size::LEAD)).text_color(style::text()).font_features(style::tabular()).child(size_text(total)))),
            )
            .child(div().id("clean-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.0)).children(rows))
    }

    /// The idle screen is on (a filesystem never scanned, not the reclaimable view).
    fn idle_shown(&self) -> bool {
        self.phase() == Phase::Idle && self.view != View::Clean
    }

    /// The idle scene's time: a still frame under reduce motion and the lean tier.
    fn idle_time(&self) -> f32 {
        let m = motion::mode();
        match self.idle_pin {
            Some(t) => t,
            None if m.reduce || m.lean => idle::STILL,
            None => idle::STILL + self.idle_clock.elapsed().as_secs_f32(),
        }
    }

    /// Redraws the idle screen at `idle::FPS` while it is shown and allowed to move.
    fn idle_frames(&mut self, cx: &mut Context<Self>) {
        let still = |v: &Self| {
            let m = motion::mode();
            m.reduce || m.lean || v.idle_pin.is_some()
        };
        if self.idle_loop || still(self) {
            return;
        }
        self.idle_loop = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(1000 / idle::FPS)).await;
            let go_on = this.update(cx, |v, cx| {
                let on = v.idle_shown() && !still(v);
                if on {
                    cx.notify();
                } else {
                    v.idle_loop = false;
                }
                on
            });
            if !matches!(go_on, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    /// Never scanned: the turning platter, the filesystem's numbers and the Scan key.
    fn render_idle(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.idle_frames(cx);
        let mount = mounts::holding(&self.mounts, &self.target);
        let used = mount.map(|m| m.frac()).unwrap_or(0.5);
        let dots = idle::frame(self.idle_time(), used);
        let (w, h) = idle::extent();
        let picture = canvas(|_, _, _| {}, move |b, (), window, _| idle::paint(window, b, &dots, style::dot_off_tile(), style::muted())).w(px(w)).h(px(h)).flex_none();
        let numbers = mount.map(|m| format!("{} {} · {} {} · {}", size_text(m.used()), t("used"), size_text(m.avail), t("free"), size_text(m.total)));
        let scan_key = div()
            .id("idle-scan")
            .flex_none()
            .h(px(30.0))
            .pl(px(10.0))
            .pr(px(12.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(9.0))
            .bg(style::key())
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .tooltip(tip_keys(t("scan_this"), "F5"))
            .child(icon(Icon::Search, 16.0, style::text()))
            .child(body(t("scan"), style::text()))
            .on_click(cx.listener(|this, _e, _w, cx| this.start_scan(cx)));
        div()
            .flex_1()
            .min_h_0()
            .p(px(14.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .rounded(px(style::RADIUS))
            .bg(style::card()).border_1().border_color(style::edge()) // os-files' main pane (kit::pane)
            .child(picture)
            .child(div().h(px(28.0)).flex_none())
            .child(div().font_family(style::sans()).text_size(px(style::size::LEAD)).text_color(style::text()).child(self.target.display().to_string()))
            .child(div().h(px(6.0)).flex_none())
            .children(numbers.map(|n| label(n, style::muted()).font_features(style::tabular())))
            .child(div().h(px(4.0)).flex_none())
            .child(body(t("no_scan"), style::faint()))
            .child(div().h(px(20.0)).flex_none())
            .child(scan_key)
            .into_any_element()
    }

    fn render_main(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        if self.idle_shown() {
            return self.render_idle(cx);
        }
        match self.view {
            View::Clean => self.render_clean(cx).into_any_element(),
            View::Top => div().flex_1().min_h_0().flex().flex_col().gap(px(PAD)).child(self.render_crumbs(cx)).child(self.render_top(cx)).into_any_element(),
            View::Map | View::Ring => {
                let crumbs = self.render_crumbs(cx).into_any_element();
                let picture = self.render_picture(cx);
                let types = self.render_types().into_any_element();
                div()
                    .flex_1()
                    .min_h_0()
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .rounded(px(style::RADIUS))
                    .bg(style::card()).border_1().border_color(style::edge()) // os-files' main pane (kit::pane)
                    .child(crumbs)
                    .child(picture)
                    .child(types)
                    .into_any_element()
            }
        }
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let base = kit::status_bar();
        let action = |id: &'static str, ic: Icon, text: &'static str, ink: Rgba| {
            div()
                .id(id)
                .h(px(22.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(6.0))
                .bg(style::key())
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .child(icon(ic, 12.0, ink))
                .child(label(t(text), ink))
        };
        match &self.confirm {
            Confirm::Idle => {}
            c => {
                let (question, what, yes, forever) = match c {
                    Confirm::Trash { label: l, targets } => (t("ask_trash"), what_of(l, targets.len()), "trash_short", false),
                    Confirm::Forever { label: l, second, empty_trash, targets } => (
                        if *second {
                            t("ask_forever_2")
                        } else if *empty_trash {
                            t("ask_empty")
                        } else {
                            t("ask_forever")
                        },
                        what_of(l, targets.len()),
                        "delete_short",
                        true,
                    ),
                    Confirm::Idle => unreachable!(),
                };
                return base
                    .child(icon(Icon::Alert, 14.0, style::red())) // red: NEEDS-YOU (a confirm)
                    .child(body(format!("{question} {what}?"), style::text()).min_w_0().truncate())
                    .child(div().flex_1())
                    .child(action("c-yes", if forever { Icon::Erase } else { Icon::Trash }, yes, if forever { style::red() } else { style::text() }).on_click(cx.listener(|this, _e, _w, cx| this.confirm(cx)))) // red: DESTRUCTIVE
                    .child(action("c-no", Icon::Close, "cancel", style::muted()).on_click(cx.listener(|this, _e, _w, cx| {
                        this.confirm.cancel();
                        cx.notify();
                    })))
                    .into_any_element();
            }
        }
        let mut left = div().flex().items_center().gap(px(8.0)).min_w_0();
        if let Some(s) = self.scan.as_ref().filter(|s| !s.done()) {
            let p = &s.progress;
            let errors = p.errors.load(Ordering::Relaxed);
            left = left
                .child(icon(Icon::Loader, 14.0, style::text()))
                .child(body(t("scanning"), style::text()))
                .child(
                    label(
                        format!(
                            "{} {} · {} · {} {}{}",
                            count_text(p.files.load(Ordering::Relaxed)),
                            t("files"),
                            size_text(p.bytes.load(Ordering::Relaxed)),
                            count_text(self.rate as u64),
                            t("per_s"),
                            if errors > 0 { format!(" · {} {}", count_text(errors), t("unreadable")) } else { String::new() }
                        ),
                        style::muted(),
                    )
                    .font_features(style::tabular()),
                );
        } else if let Some(h) = self.hover {
            let t_ = self.tree.read().unwrap();
            let n = t_.get(h);
            let what = if n.flags & scan::MOUNT != 0 {
                t("mount").to_string()
            } else if n.flags & scan::DENIED != 0 {
                t("denied").to_string()
            } else if n.is_dir() {
                format!("{} {}", count_text(n.items as u64), t("items"))
            } else {
                t(n.kind.key()).to_string()
            };
            left = left
                .child(icon(if n.is_dir() { Icon::Folder } else { kind_icon(n.kind) }, 14.0, style::muted()))
                .child(body(fsops::display_path(&t_.path(h)), style::text()).min_w_0().truncate())
                .child(label(format!("{} · {what}", size_text(n.size)), style::muted()).flex_none().font_features(style::tabular()));
        } else {
            let errors = self.tree.read().unwrap().errors;
            if errors > 0 {
                left = left.child(icon(Icon::Lock, 14.0, style::faint())).child(label(format!("{} {}", count_text(errors), t("unreadable")), style::faint()));
            }
        }
        let status = self.status.as_ref().map(|s| {
            let ink = if s.bad { style::red() } else { style::text() }; // red: NEEDS-YOU (an operation failed)
            div().flex().items_center().gap(px(6.0)).flex_none().child(icon(if s.bad { Icon::Info } else { Icon::Check }, 14.0, ink)).child(label(s.text.clone(), ink))
        });
        base.child(left).child(div().flex_1()).children(status).into_any_element()
    }
}

/// "name" for one item, "name (N items)" for many.
fn what_of(label: &str, n: usize) -> String {
    if n > 1 {
        format!("{label} ({} {})", count_text(n as u64), t("items"))
    } else {
        label.to_string()
    }
}

/// Writes the biggest growth for the disk tile: ~/.local/state/os-disk/growth.json, one line.
fn write_growth(home: &Path, path: &Path, by: i64) {
    let dir = home.join(".local/state/os-disk");
    let shown = match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    };
    let line = serde_json::json!({ "path": shown, "text": format!("+{}", size_text(by.max(0) as u64)), "delta": by, "at": scan::now() }).to_string();
    let tmp = dir.join("growth.json.part");
    let r = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&tmp, line + "\n")).and_then(|_| std::fs::rename(&tmp, dir.join("growth.json")));
    if let Err(e) = r {
        log::warn!("[growth] {e}");
    }
}

impl Render for Disk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.animate() {
            window.request_animation_frame();
        }
        let main = self.render_main(cx);
        let vp = window.viewport_size();
        let menu = self.render_menu(vp.width / px(1.0), vp.height / px(1.0), cx);
        div()
            .id("os-disk")
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, _cx| this.pointer = (ev.position.x / px(1.0), ev.position.y / px(1.0))))
            .child(self.render_header(window.is_window_active(), cx))
            .child(div().flex_1().min_h_0().p(px(PAD)).flex().gap(px(PAD)).child(self.render_side(cx)).child(div().flex_1().min_w_0().flex().flex_col().child(main)))
            .child(self.render_status(cx))
            .children(menu)
    }
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("usage: os-disk [PATH] [--class NAME]\n  The storage manager. PATH opens that folder (default /). The left column lists / and the folders added in ~/.config/os/disk.json. --class sets the Wayland app id (default os-disk).");
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().collect();
    let app_id = args.iter().position(|a| a == "--class").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| "os-disk".into());
    let class_at = args.iter().position(|a| a == "--class").map(|i| i + 1);
    let start = args.iter().enumerate().skip(1).find(|(i, a)| !a.starts_with("--") && Some(*i) != class_at).map(|(_, a)| PathBuf::from(a));
    gpui_platform::application().run(move |cx: &mut App| {
        os_ui::look::watch(cx);
        os_ui::input::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1240.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Disk".into()), ..Default::default() }),
            app_id: Some(app_id.clone()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let start = start.clone();
        cx.open_window(options, |window, cx| {
            let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
            let all = mounts::read();
            let target = start.as_deref().and_then(|p| std::fs::canonicalize(p).ok()).filter(|p| p.is_dir());
            let view = cx.new(|cx| {
                let mut d = Disk::new(fsops::home(), all, mounts::points(&mountinfo), cx);
                d.places = Places::load();
                d
            });
            view.update(cx, |d, cx| {
                let t = target.unwrap_or_else(|| d.target.clone());
                d.open(t, cx);
            });
            window.focus(&view.read(cx).focus_handle.clone(), cx);
            view
        })
        .expect("could not open the disk window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, HeadlessAppContext};

    /// A home of its own under the temp folder (for the cache), and the view opened on `target`.
    fn opened(home: &Path, target: &Path) -> Phase {
        let mut cx = HeadlessAppContext::new(Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans())));
        let (home, target) = (home.to_path_buf(), target.to_path_buf());
        let view = cx.update(|cx| cx.new(|cx| Disk::new(home, Vec::new(), Default::default(), cx)));
        cx.update(|cx| view.update(cx, |d, cx| d.open(target, cx)));
        assert_eq!(cx.update(|cx| view.read(cx).phase()), Phase::Loading);
        cx.run_until_parked();
        cx.update(|cx| {
            let d = view.read(cx);
            assert!(d.scan.is_none(), "no scan starts by itself");
            d.phase()
        })
    }

    fn headless_disk(home: &str) -> (HeadlessAppContext, gpui::Entity<Disk>) {
        let mut cx = HeadlessAppContext::new(Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans())));
        let home = PathBuf::from(home);
        let view = cx.update(|cx| cx.new(|cx| Disk::new(home, Vec::new(), Default::default(), cx)));
        (cx, view)
    }

    #[test]
    fn the_left_column_lists_only_the_root_by_default() {
        let (mut cx, view) = headless_disk("/home/cnr");
        cx.update(|cx| {
            let d = view.read(cx);
            assert_eq!(d.places.entries(), vec![PathBuf::from("/")]);
            assert_eq!(d.target, PathBuf::from("/"), "the view starts on the root");
        });
    }

    #[test]
    fn protected_items_get_a_message_not_a_confirm() {
        let (mut cx, view) = headless_disk("/home/cnr");
        cx.update(|cx| {
            view.update(cx, |d, cx| {
                for (path, forever) in [("/", false), ("/usr/lib", true), ("/etc/fstab", false), ("/home/cnr", true), ("/var/lib/pacman", true)] {
                    d.ask_paths(vec![PathBuf::from(path)], "x".into(), forever, cx);
                    assert!(!d.confirm.asking(), "{path} must not reach a confirm");
                    assert!(d.status.as_ref().is_some_and(|s| s.bad), "{path}: a message says why");
                }
                d.status = None;
                // An ordinary file is asked about: one confirm for the trash, two for a permanent delete.
                d.ask_paths(vec![PathBuf::from("/home/cnr/Videos/clip.mkv")], "clip.mkv".into(), false, cx);
                assert!(matches!(d.confirm, Confirm::Trash { .. }));
                d.ask_paths(vec![PathBuf::from("/home/cnr/Videos/clip.mkv")], "clip.mkv".into(), true, cx);
                assert!(matches!(d.confirm, Confirm::Forever { second: false, .. }));
                assert!(d.status.is_none());
            });
        });
    }

    #[test]
    fn a_mount_root_from_the_scan_walls_is_refused_too() {
        let mut cx = HeadlessAppContext::new(Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans())));
        let walls: std::collections::HashSet<PathBuf> = ["/", "/run/media/cnr/Archive"].iter().map(PathBuf::from).collect();
        let view = cx.update(|cx| cx.new(|cx| Disk::new(PathBuf::from("/home/cnr"), Vec::new(), walls, cx)));
        cx.update(|cx| {
            view.update(cx, |d, cx| {
                d.ask_paths(vec![PathBuf::from("/run/media/cnr/Archive")], "Archive".into(), true, cx);
                assert!(!d.confirm.asking());
                d.ask_paths(vec![PathBuf::from("/run/media/cnr/Archive/old.iso")], "old.iso".into(), true, cx);
                assert!(d.confirm.asking(), "what is inside a drive is the user's to delete");
            });
        });
    }

    #[test]
    fn without_a_cache_the_view_goes_idle_and_scans_nothing() {
        let home = std::env::temp_dir().join(format!("os-disk-idle-test-{}", std::process::id()));
        let target = PathBuf::from("/nowhere/never-scanned");
        assert_eq!(opened(&home, &target), Phase::Idle);
        // With a cached scan the view shows it.
        let mut t = Tree::new(&target);
        t.at = 1_764_950_000;
        scan::save(&t, &scan::cache_path(&home, &target)).unwrap();
        assert_eq!(opened(&home, &target), Phase::Ready);
        let _ = std::fs::remove_dir_all(&home);
    }
}
