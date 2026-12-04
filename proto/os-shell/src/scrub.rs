//! The desktop time scrubber. Desktop snapshots live in ~/artifacts/.history (os-mcp desktop.rs: the
//! agent's, arrange's, and the shell's "auto" ones, taken here a while after the desktop changed and
//! kept 7 days). Holding Super+Alt+` (`os-ctl scrub back`, repeating while held; with Shift forward)
//! opens the scrubber in the Island and steps back through them; the desktop shows each snapshot's tiles
//! in place of the live ones, so the grid's LAYOUT springs carry every tile to where it was and the
//! content steps (Lean: the grid's own steps). The strip shows the last 7 days, a tick per snapshot;
//! dragging on it or Left/Right picks one. Enter (RESTORE) runs `os-mcp desktop-revert` (which snapshots
//! the live desktop first, so a restore can be scrubbed back too); Esc (CANCEL) puts the live desktop
//! back. While a snapshot shows, the canvas is frozen: no scans, no layout writes.
use crate::canvas::{view_from, ArtifactView};
use crate::fx::Fx;
use crate::i18n::Upper;
use crate::island::Target;
use crate::{i18n, style, Shell};
use gpui::{canvas, div, prelude::*, px, AnyElement, Context, MouseButton, MouseMoveEvent};
use serde_json::Value;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// The scrubber reaches this far back.
const SPAN: i64 = 7 * 86_400;
/// An auto snapshot waits this long after a change (a burst of changes is one snapshot)...
const SETTLE: Duration = Duration::from_secs(30);
/// ...and comes at most this often.
const AUTO_GAP: Duration = Duration::from_secs(300);
const HEAD_H: f32 = 44.0;
const STRIP_H: f32 = 52.0;
const FOOT_H: f32 = 40.0;
const PAD: f32 = 6.0;
const MAX_W: f32 = 720.0;

/// One snapshot on the strip.
#[derive(Clone, Debug, PartialEq)]
struct Snap {
    name: String,
    at: i64,
    label: String,
}

/// The live desktop, put aside while a snapshot shows.
struct Live {
    views: BTreeMap<String, ArtifactView>,
    order: Vec<String>,
    sizes: HashMap<String, (u32, u32)>,
    pins: HashMap<String, (u32, u32)>,
    cells: crate::layout::WsCells,
}

pub(crate) struct Scrub {
    pub open: bool,
    /// Snapshots of the last 7 days, oldest first; `idx == list.len()` is now (the live desktop).
    list: Vec<Snap>,
    idx: usize,
    live: Option<Live>,
    /// A restore in flight: 0 running, 1 done, 2 failed.
    restoring: Option<Arc<AtomicU8>>,
    /// The strip's left edge and width on screen (for a drag), as last laid out.
    strip: Rc<Cell<(f32, f32)>>,
    dragging: bool,
    /// Auto snapshots: the desktop as last seen, when the next one is due, when the last one ran.
    seen: Option<(usize, Option<SystemTime>, Option<SystemTime>)>,
    due: Option<Instant>,
    last: Option<Instant>,
}

fn history_dir() -> PathBuf {
    crate::artifacts_dir().join(".history")
}

/// Snapshot folders "NNN-label" of the last SPAN seconds before `now`, oldest first.
fn snapshots(root: &Path, now: i64) -> Vec<Snap> {
    let mut v: Vec<(u32, Snap)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (num, label) = name.split_once('-')?;
            let num = num.parse::<u32>().ok()?;
            let meta: Value = std::fs::read_to_string(e.path().join("meta.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            let at = meta["at"].as_i64().or_else(|| {
                e.metadata().and_then(|m| m.modified()).ok()?.duration_since(SystemTime::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
            })?;
            let label = label.to_string();
            (now - at <= SPAN).then(|| (num, Snap { name, at, label }))
        })
        .collect();
    v.sort_by_key(|(n, _)| *n);
    v.into_iter().map(|(_, s)| s).collect()
}

/// A snapshot's tiles (state empty: snapshots keep views, not what the user set in them) and layout.
fn load(root: &Path, name: &str) -> (BTreeMap<String, ArtifactView>, Value) {
    let dir = root.join(name);
    let mut views = BTreeMap::new();
    for e in std::fs::read_dir(dir.join("views")).into_iter().flatten().flatten() {
        let file = e.file_name().to_string_lossy().into_owned();
        let Some(id) = file.strip_suffix(".json") else { continue };
        let Some(v) = std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { continue };
        let modified = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        views.insert(id.to_string(), view_from(&v, id, modified, Value::Null));
    }
    let layout = std::fs::read_to_string(dir.join("layout.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    (views, layout)
}

/// Where a moment sits on the strip (0 = 7 days ago, 1 = now).
fn frac(at: i64, now: i64) -> f32 {
    (1.0 - (now - at) as f32 / SPAN as f32).clamp(0.0, 1.0)
}

/// The snapshot (or now, `list.len()`) nearest to a point of the strip.
fn nearest(list: &[Snap], x: f32, now: i64) -> usize {
    let mut best = (list.len(), (x - 1.0).abs());
    for (i, s) in list.iter().enumerate() {
        let d = (x - frac(s.at, now)).abs();
        if d < best.1 {
            best = (i, d);
        }
    }
    best.0
}

impl Scrub {
    pub fn new() -> Self {
        Self {
            open: false,
            list: Vec::new(),
            idx: 0,
            live: None,
            restoring: None,
            strip: Rc::new(Cell::new((0.0, 0.0))),
            dragging: false,
            seen: None,
            due: None,
            last: None,
        }
    }

    /// When the state loop must look again (an auto snapshot is due).
    pub fn wake_at(&self) -> Option<Instant> {
        self.due
    }
}

impl Shell {
    /// `/scrub back|forward|cancel|restore` (the held key repeats back or forward).
    pub(crate) fn scrub_command(&mut self, arg: &str) {
        if self.island.scrub.restoring.is_some() {
            return;
        }
        match arg {
            "back" | "forward" => {
                if !self.island.scrub.open {
                    self.open_scrub();
                }
                let s = &self.island.scrub;
                let to = if arg == "back" { s.idx.saturating_sub(1) } else { (s.idx + 1).min(s.list.len()) };
                self.scrub_to(to);
            }
            "cancel" => self.end_scrub(false),
            "restore" => self.end_scrub(true),
            _ => log::warn!("[scrub] unknown: {arg}"),
        }
    }

    fn open_scrub(&mut self) {
        self.close_launcher();
        self.close_input();
        self.settings_open = false;
        self.island.keysheet.open = false;
        self.island.sessions.close();
        self.island.timeline.open = false;
        self.desk.menu = None;
        let s = &mut self.island.scrub;
        s.list = snapshots(&history_dir(), os_timeline::now());
        s.idx = s.list.len();
        s.open = true;
        self.desk.focus_input = Some(false);
        self.fx(Fx::DockOpen, None);
    }

    /// Shows snapshot `idx` on the desktop (the live one at `list.len()`).
    fn scrub_to(&mut self, idx: usize) {
        let s = &mut self.island.scrub;
        if idx == s.idx && (idx == s.list.len()) == s.live.is_none() {
            return;
        }
        s.idx = idx;
        if idx >= s.list.len() {
            self.show_live();
            return;
        }
        let name = s.list[idx].name.clone();
        if s.live.is_none() {
            let c = &mut self.canvas;
            s.live = Some(Live {
                views: std::mem::take(&mut c.views),
                order: std::mem::take(&mut c.order),
                sizes: std::mem::take(&mut c.user_sizes),
                pins: std::mem::take(&mut c.pins),
                cells: std::mem::take(&mut c.cells),
            });
            c.frozen = true;
        }
        let (views, layout) = load(&history_dir(), &name);
        let c = &mut self.canvas;
        c.views = views;
        c.order.clear();
        c.user_sizes.clear();
        c.pins.clear();
        c.cells.clear();
        c.apply_layout(&layout);
        let ids: Vec<String> = c.views.keys().filter(|id| !c.order.contains(id)).cloned().collect();
        c.order.extend(ids);
    }

    /// The live desktop back on the canvas; scans and layout writes resume.
    fn show_live(&mut self) {
        let Some(live) = self.island.scrub.live.take() else { return };
        let c = &mut self.canvas;
        c.views = live.views;
        c.order = live.order;
        c.user_sizes = live.sizes;
        c.pins = live.pins;
        c.cells = live.cells;
        c.frozen = false;
        c.scan_soon();
    }

    /// Closes the scrubber: RESTORE makes the shown snapshot the desktop (os-mcp), CANCEL goes back.
    fn end_scrub(&mut self, restore: bool) {
        let s = &mut self.island.scrub;
        if !s.open {
            return;
        }
        s.open = false;
        s.dragging = false;
        let pick = s.list.get(s.idx).cloned().filter(|_| restore);
        let Some(snap) = pick else {
            self.show_live();
            return;
        };
        // The snapshot stays on the canvas until os-mcp has written it, so nothing flickers back.
        let state = Arc::new(AtomicU8::new(0));
        s.restoring = Some(state.clone());
        let exe = crate::os_mcp_path();
        std::thread::spawn(move || {
            let ok = std::process::Command::new(exe).args(["desktop-revert", &snap.name]).output().is_ok_and(|o| o.status.success());
            state.store(if ok { 1 } else { 2 }, Ordering::Release);
            crate::wake::poke();
        });
        self.fx(Fx::MenuSelect, None);
    }

    /// A restore that finished, and the auto snapshot after the desktop changed. True when visible.
    pub(crate) fn tick_scrub(&mut self) -> bool {
        let mut changed = false;
        let done = self.island.scrub.restoring.as_ref().map(|r| r.load(Ordering::Acquire)).filter(|r| *r != 0);
        if let Some(r) = done {
            let s = &mut self.island.scrub;
            s.restoring = None;
            let when = s.list.get(s.idx).map(|snap| when_label(snap.at)).unwrap_or_default();
            if r == 1 {
                // The canvas reads the restored files (and their layout) at the next scan.
                s.live = None;
                self.canvas.frozen = false;
                self.canvas.scan_soon();
                let text = format!("{} {when}", i18n::t("scrub_restored"));
                self.show_caption(i18n::t("scrub_title"), &text, false, 3.0);
            } else {
                self.show_live();
                self.show_caption(i18n::t("error"), i18n::t("scrub_failed"), true, 4.0);
                self.fx(Fx::Error, None);
            }
            changed = true;
        }
        if self.canvas.frozen {
            return changed;
        }
        let sig = self.canvas.signature();
        let s = &mut self.island.scrub;
        if s.seen != Some(sig) {
            s.seen = Some(sig);
            let earliest = s.last.map_or(Instant::now(), |l| l + AUTO_GAP);
            s.due.get_or_insert((Instant::now() + SETTLE).max(earliest));
        }
        if s.due.is_some_and(|d| Instant::now() >= d) {
            s.due = None;
            s.last = Some(Instant::now());
            let exe = crate::os_mcp_path();
            std::thread::spawn(move || {
                if let Ok(o) = std::process::Command::new(exe).args(["desktop-snapshot", "auto"]).output() {
                    if !o.status.success() {
                        log::warn!("[scrub] snapshot: {}", String::from_utf8_lossy(&o.stderr).trim());
                    }
                }
            });
        }
        changed
    }

    /// Keys while the scrubber is open.
    pub(crate) fn scrub_key(&mut self, key: &str) {
        let s = &self.island.scrub;
        let (idx, n) = (s.idx, s.list.len());
        match key {
            "escape" => self.end_scrub(false),
            "enter" => self.end_scrub(true),
            "left" => self.scrub_to(idx.saturating_sub(1)),
            "right" => self.scrub_to((idx + 1).min(n)),
            "home" => self.scrub_to(0),
            "end" => self.scrub_to(n),
            _ => {}
        }
    }

    fn scrub_drag(&mut self, x: f32) {
        let (left, w) = self.island.scrub.strip.get();
        if w <= 0.0 {
            return;
        }
        let at = nearest(&self.island.scrub.list, (x - left) / w, os_timeline::now());
        self.scrub_to(at);
    }

    pub(crate) fn scrub_target(&self, vw: f32) -> Option<Target> {
        (self.island.scrub.open || self.island.scrub.restoring.is_some())
            .then(|| Target::new((vw - 120.0).min(MAX_W), PAD * 2.0 + HEAD_H + STRIP_H + FOOT_H, style::RADIUS_PANEL))
    }

    pub(crate) fn render_scrub(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.island.scrub;
        let now = os_timeline::now();
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let shown = s.list.get(s.idx);
        let (when, what) = match shown {
            Some(snap) => (when_label(snap.at), label_of(&snap.label)),
            None => (i18n::t("scrub_now").to_string(), String::new()),
        };
        let head = div()
            .h(px(HEAD_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(os_ui::icons::icon(os_ui::icons::Icon::Undo, 13.0, style::faint()))
            .child(mono(11.0, style::muted(), i18n::t("scrub_title").to_string()))
            .child(mono(13.0, style::text(), when.upper()))
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::faint()).child(what))
            .child(mono(10.0, style::faint(), format!("{}/{}", s.idx.min(s.list.len()) + 1, s.list.len() + 1)));

        // The track: day bands, a tick per snapshot, the cursor on the shown one.
        let measured = s.strip.clone();
        let cursor = shown.map_or(1.0, |snap| frac(snap.at, now));
        let mut track = div().relative().h(px(24.0)).w_full();
        let today = chrono::Local::now().date_naive();
        for d in 0..7 {
            let start = day_start_frac(today, d, now);
            if d % 2 == 0 {
                let end = day_start_frac(today, d + 1, now).max(start);
                track = track.child(div().absolute().top_0().bottom_0().left(gpui::relative(start)).w(gpui::relative((end - start).max(0.0))).bg(style::key()));
            }
        }
        for snap in &s.list {
            let x = frac(snap.at, now);
            let named = snap.label != "auto";
            track = track.child(div().absolute().top(px(if named { 4.0 } else { 8.0 })).bottom(px(if named { 4.0 } else { 8.0 })).left(gpui::relative(x)).w(px(2.0)).bg(if named { style::text() } else { style::faint() }));
        }
        track = track
            .child(div().absolute().top(px(-2.0)).bottom(px(-2.0)).left(gpui::relative(cursor)).ml(px(-1.5)).w(px(3.0)).rounded(px(1.5)).bg(style::accent()))
            .child(canvas(move |b, _, _| measured.set((f32::from(b.origin.x), f32::from(b.size.width))), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        let mut days = div().relative().h(px(14.0)).w_full();
        for d in 0..7 {
            let date = today - chrono::Duration::days(d);
            use chrono::Datelike;
            let x = day_start_frac(today, d, now);
            let name = if d == 0 { i18n::t("tl_today").to_string() } else { i18n::weekdays_short()[date.weekday().num_days_from_monday() as usize].to_string() };
            days = days.child(div().absolute().left(gpui::relative(x)).ml(px(4.0)).child(mono(8.0, style::faint(), name)));
        }
        let strip = div()
            .id("scrub-strip")
            .h(px(STRIP_H))
            .px(px(14.0))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(4.0))
            .cursor_pointer()
            .child(track)
            .child(days)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _w, cx| {
                    this.island.scrub.dragging = true;
                    this.scrub_drag(f32::from(e.position.x));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                if this.island.scrub.dragging && e.pressed_button == Some(MouseButton::Left) {
                    this.scrub_drag(f32::from(e.position.x));
                    cx.notify();
                } else {
                    this.island.scrub.dragging = false;
                }
            }));

        let key = |id: &'static str, label: String, primary: bool, cmd: &'static str| {
            div()
                .id(id)
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(8.0))
                .border_1()
                .cursor_pointer()
                .when(primary, |d| d.bg(style::accent()).border_color(style::accent()))
                .when(!primary, |d| d.bg(style::key()).border_color(style::edge()).hover(|h| h.border_color(style::edge_lit())))
                .child(mono(10.0, if primary { style::accent_ink() } else { style::text() }, label))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.scrub_command(cmd);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        };
        let busy = s.restoring.is_some();
        let foot = div()
            .h(px(FOOT_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(mono(10.0, style::faint(), i18n::t("scrub_keys").to_string()))
            .child(div().flex_1())
            .when(busy, |d| d.child(mono(10.0, style::muted(), i18n::t("scrub_restoring").to_string())))
            .when(!busy, |d| {
                d.child(key("scrub-cancel", format!("{} ESC", i18n::t("scrub_cancel")), false, "cancel"))
                    .child(key("scrub-restore", format!("{} ↵", i18n::t("scrub_restore")), shown.is_some(), "restore"))
            });
        div().size_full().p(px(PAD)).flex().flex_col().child(head).child(strip).child(foot).into_any_element()
    }
}

/// Where local midnight `d` days before today sits on the strip.
pub(crate) fn day_start_frac(today: chrono::NaiveDate, d: i64, now: i64) -> f32 {
    use chrono::TimeZone;
    let day = today - chrono::Duration::days(d);
    let t = chrono::Local.from_local_datetime(&day.and_hms_opt(0, 0, 0).unwrap_or_default()).earliest().map_or(now, |t| t.timestamp());
    frac(t, now)
}

/// "14:05", "TUE 14:05" or "1 DEC 14:05".
fn when_label(at: i64) -> String {
    use chrono::Datelike;
    let now = os_timeline::now();
    let Some(d) = chrono::DateTime::from_timestamp(at, 0).map(|d| d.with_timezone(&chrono::Local)) else { return String::new() };
    let time = d.format("%H:%M").to_string();
    if os_timeline::day_of(at) == os_timeline::day_of(now) {
        time
    } else {
        format!("{} {} {time}", i18n::weekdays_short()[d.weekday().num_days_from_monday() as usize], d.day())
    }
}

/// A snapshot's label in words: the shell's own are "the desktop then", others say what made them.
fn label_of(label: &str) -> String {
    match label {
        "auto" => String::new(),
        "arrange" => i18n::t("scrub_arrange").to_string(),
        "before-revert" => i18n::t("scrub_before_restore").to_string(),
        other => other.replace('-', " "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_of_the_last_week_in_number_order() {
        let root = std::env::temp_dir().join(format!("os-scrub-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let now = 1_000_000_000;
        for (name, at) in [("010-auto", now - 100), ("009-arrange", now - 3600), ("1000-auto", now - 10), ("002-auto", now - SPAN - 5), ("notes", now)] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join("meta.json"), format!("{{\"at\": {at}}}")).unwrap();
        }
        let list = snapshots(&root, now);
        assert_eq!(list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["009-arrange", "010-auto", "1000-auto"]);
        assert_eq!(nearest(&list, 1.0, now), 3, "the right end is now");
        assert_eq!(nearest(&list, frac(now - 10, now), now), 2);
        assert_eq!(nearest(&[], 0.3, now), 0, "no snapshots: now");
        assert_eq!(nearest(&list, 0.0, now), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn strip_positions() {
        assert_eq!(frac(100, 100), 1.0);
        assert_eq!(frac(100 - SPAN, 100), 0.0);
        assert_eq!(frac(100 - SPAN * 2, 100), 0.0);
        assert!((frac(100 - SPAN / 2, 100) - 0.5).abs() < 1e-6);
    }
}
