//! The desktop's past: snapshots in ~/artifacts/.history (os-mcp desktop.rs: the agent's, arrange's,
//! and the shell's "auto" ones, taken here a while after the desktop changed and kept 7 days). The Tape
//! (tape_ui.rs) is its only UI: as its playhead moves, the desktop shows the snapshot of that moment in
//! place of the live tiles, so the grid's LAYOUT springs carry every tile to where it was and the
//! content steps (Lean: the grid's own steps). Its restore key runs `os-mcp desktop-revert` (which
//! snapshots the live desktop first, so a restore can be rewound too); closing the Tape puts the live
//! desktop back. While a snapshot shows, the canvas is frozen: no scans, no layout writes.
use crate::canvas::{view_from, ArtifactView};
use crate::fx::Fx;
use crate::{i18n, Shell};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Snapshots reach this far back.
const SPAN: i64 = 7 * 86_400;
/// An auto snapshot waits this long after a change (a burst of changes is one snapshot)...
const SETTLE: Duration = Duration::from_secs(30);
/// ...and comes at most this often.
const AUTO_GAP: Duration = Duration::from_secs(300);

/// One snapshot: its folder, when it was taken and what made it ("auto", "arrange", the agent's label).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Snap {
    pub name: String,
    pub at: i64,
    pub label: String,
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
    /// Snapshots of the last 7 days, oldest first (read when the Tape opens).
    list: Vec<Snap>,
    /// The snapshot on the canvas (None: the live desktop).
    idx: Option<usize>,
    live: Option<Live>,
    /// A restore in flight: 0 running, 1 done, 2 failed.
    restoring: Option<Arc<AtomicU8>>,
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

impl Scrub {
    pub fn new() -> Self {
        Self {
            list: Vec::new(),
            idx: None,
            live: None,
            restoring: None,
            seen: None,
            due: None,
            last: None,
        }
    }

    /// When the state loop must look again (an auto snapshot is due).
    pub fn wake_at(&self) -> Option<Instant> {
        self.due
    }

    /// The snapshots, oldest first.
    pub(crate) fn snaps(&self) -> &[Snap] {
        &self.list
    }

    /// The snapshot the canvas shows (None: the live desktop).
    pub(crate) fn shown(&self) -> Option<&Snap> {
        self.idx.and_then(|i| self.list.get(i))
    }

    pub(crate) fn restoring(&self) -> bool {
        self.restoring.is_some()
    }
}

impl Shell {
    /// Reads the snapshots again (the Tape opens).
    pub(crate) fn scrub_begin(&mut self) {
        if self.island.scrub.restoring.is_some() {
            return;
        }
        self.island.scrub.list = snapshots(&history_dir(), os_timeline::now());
    }

    /// Shows snapshot `idx` on the desktop (None: the live one).
    pub(crate) fn scrub_show(&mut self, idx: Option<usize>) {
        let s = &mut self.island.scrub;
        let idx = idx.filter(|i| *i < s.list.len());
        if s.restoring.is_some() || (idx == s.idx && idx.is_some() == s.live.is_some()) {
            return;
        }
        s.idx = idx;
        let Some(idx) = idx else {
            self.show_live();
            return;
        };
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
        self.island.scrub.idx = None;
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

    /// Ends the rewind: `restore` makes the shown snapshot the desktop (os-mcp), else the live desktop
    /// comes back. False when there was nothing to restore.
    pub(crate) fn scrub_end(&mut self, restore: bool) -> bool {
        let s = &mut self.island.scrub;
        if s.restoring.is_some() {
            return false;
        }
        let pick = s.idx.and_then(|i| s.list.get(i)).cloned().filter(|_| restore);
        let Some(snap) = pick else {
            self.show_live();
            return false;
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
        true
    }

    /// A restore that finished, and the auto snapshot after the desktop changed. True when visible.
    pub(crate) fn tick_scrub(&mut self) -> bool {
        let mut changed = false;
        let done = self.island.scrub.restoring.as_ref().map(|r| r.load(Ordering::Acquire)).filter(|r| *r != 0);
        if let Some(r) = done {
            let s = &mut self.island.scrub;
            s.restoring = None;
            let when = s.shown().map(|snap| when_label(snap.at)).unwrap_or_default();
            if r == 1 {
                // The canvas reads the restored files (and their layout) at the next scan.
                s.live = None;
                s.idx = None;
                self.canvas.frozen = false;
                self.canvas.scan_soon();
                let text = format!("{} {when}", i18n::t("scrub_restored"));
                self.show_caption(i18n::t("tape_title"), &text, false, 3.0);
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
}

/// A snapshot's grid on workspace `ws` (else its fullest one) as cells (col, row, w, h): the Tape's
/// DESK thumbnails.
pub(crate) fn snap_cells(name: &str, ws: &str) -> Vec<(u32, u32, u32, u32)> {
    let layout: Value = std::fs::read_to_string(history_dir().join(name).join("layout.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let cells = crate::layout::cells_from_json(&layout["cells"]);
    let pick = cells.get(ws).or_else(|| cells.values().max_by_key(|m| m.len()));
    let mut out: Vec<(u32, u32, u32, u32)> = pick.into_iter().flatten().map(|(_, c)| (c.col, c.row, c.w, c.h)).collect();
    out.sort();
    out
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
pub(crate) fn label_of(label: &str) -> String {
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
        assert_eq!(list[0].label, "arrange");
        let _ = std::fs::remove_dir_all(&root);
    }
}
