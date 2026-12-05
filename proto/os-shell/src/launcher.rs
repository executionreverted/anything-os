//! The launcher: the Island's top segment for starting apps (the catalog key, Super+Space via
//! `os-ctl launcher`). It lists the installed .desktop applications (~/.local/share, /usr/local/share
//! and /usr/share, in that priority; NoDisplay and Hidden respected; Name[tr] in Turkish), with icons
//! from the OS-Mono theme only (a dot when an app has none there), recent apps first. The apps mode is
//! the Verb Launcher (verbui.rs): a keypad of pinned apps, an instant answer, the DO row and grouped
//! results.
//!
//! Parsing runs on a worker thread at start and again when the launcher opens and an application or
//! icon folder changed (mtime); the UI thread only reads the parsed list.
//!
//! Two more modes share the segment: the clipboard history (Super+Ctrl+V, clipboard.rs; Enter pastes,
//! Delete forgets an entry) and the emoji and symbol picker (Super+., emoji.rs; a grid, Enter copies).
//! `os-ctl launcher [clipboard|emoji]` opens a mode; the same mode again closes the launcher.
use crate::fx::Fx;
use crate::island::{slab_el, Slab, Target};
use crate::{apps, clipboard, emoji, findex, home_dir, i18n, keypad, sense, style, Shell};
use gpui::{div, img, prelude::*, px, AnyElement, Context, MouseButton, StyledImage};
use std::cell::RefCell;
use std::rc::Rc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

pub(crate) const ICON_THEME: &str = "/usr/share/icons/OS-Mono";
/// The key sound for an edit: Backspace and Delete sound like taking away, Space like a space.
pub(crate) fn key_fx(key: &str) -> Fx {
    match key {
        "backspace" | "delete" => Fx::KeyBack,
        "space" => Fx::KeySpace,
        _ => Fx::Key,
    }
}

/// Apps a query lists at most (the all-apps list scrolls through them).
pub(crate) const MAX_MATCHES: usize = 60;
const ROW_H: f32 = 40.0;
const HEAD_H: f32 = 44.0;
const PAD: f32 = 6.0;
/// Recent apps (and recent emoji) remembered.
const RECENT: usize = 24;
/// Clipboard rows shown at most.
const CLIP_ROWS: usize = 8;
/// The emoji grid: columns, visible rows, a cell's height, and the line naming the selected one.
const GRID_COLS: usize = 10;
const GRID_ROWS: usize = 5;
const CELL_H: f32 = 46.0;
const FOOT_H: f32 = 30.0;
/// The action chips' strip under the query line.
const CHIP_STRIP_H: f32 = 40.0;

/// What the launcher lists.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Apps,
    Clipboard,
    Emoji,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "" | "apps" => Some(Mode::Apps),
            "clipboard" => Some(Mode::Clipboard),
            "emoji" => Some(Mode::Emoji),
            _ => None,
        }
    }
}

/// One application.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    /// The desktop file id ("org.gnome.Calculator.desktop").
    pub id: String,
    pub name: String,
    pub generic: String,
    /// The command line, field codes removed.
    pub exec: String,
    pub terminal: bool,
    pub icon: Option<PathBuf>,
    /// Lowercased window classes this app's windows may carry (StartupWMClass, the desktop id, its last
    /// dotted part, the program), for the window switcher's icons.
    classes: Vec<String>,
    /// Lowercased name, and everything else that matches a query (generic name, keywords, command).
    name_l: String,
    hay: String,
}

#[derive(Default)]
struct Shared {
    entries: Vec<Arc<Entry>>,
    /// Desktop ids, most recent first.
    recent: Vec<String>,
    /// Modification times of the folders the list was built from (None: not read yet).
    stamp: Option<Vec<Option<SystemTime>>>,
}

pub(crate) struct Launcher {
    pub open: bool,
    pub mode: Mode,
    pub query: os_ui::keyfield::KeyField,
    pub sel: usize,
    pub slab: Slab,
    shared: Arc<Mutex<Shared>>,
    busy: Arc<AtomicBool>,
    /// The clipboard history, read when the clipboard mode opens.
    clips: Vec<clipboard::Clip>,
    /// Emoji copied lately, most recent first.
    emoji_recent: Vec<String>,
    /// The emoji grid's first visible row.
    scroll: usize,
    /// The chips of the text last analysed (the text they came from, so a frame reuses them).
    chip_cache: RefCell<(String, Vec<sense::Chip>)>,
    /// The keypad's pins (read when the apps mode first opens).
    pub pins: keypad::Pins,
    pins_loaded: bool,
    /// FILES: the home index and the recent files.
    pub files: findex::Index,
    /// WINDOWS: the open windows when the launcher opened.
    pub windows: Vec<apps::OpenWindow>,
    /// The Verb Launcher's rows for the last query (and what they were built from).
    pub view_cache: RefCell<Option<(String, Rc<crate::verbui::View>)>>,
    /// The recents under the pads (read when the apps mode opens), and the one the keyboard is on (Left
    /// moves there, Right back to the results).
    pub recents: Vec<crate::recents::Recent>,
    pub recent_sel: Option<usize>,
    /// The all-apps list is shown in place of the results (Tab on an empty query, or its row).
    pub all_apps: bool,
    /// The all-apps list's first visible row, and the part of a wheel step not yet a whole row.
    pub apps_top: usize,
    pub wheel_rest: f32,
    /// The all-apps list for the last query (and what it was built from).
    apps_cache: RefCell<Option<(String, usize, Rc<Vec<Arc<Entry>>>)>>,
}

fn app_dirs() -> Vec<PathBuf> {
    vec![home_dir().join(".local/share/applications"), PathBuf::from("/usr/local/share/applications"), PathBuf::from("/usr/share/applications")]
}

fn recent_file() -> PathBuf {
    crate::session_file().with_file_name("launcher-recent")
}

fn pins_file() -> PathBuf {
    crate::session_file().with_file_name("launcher-pins")
}

/// When the recents were last cleared (unix seconds): anything used before is not listed.
fn recents_cleared_file() -> PathBuf {
    crate::session_file().with_file_name("launcher-recents-cleared")
}

/// When the recents were last cleared (0: never).
pub(crate) fn recents_cleared() -> i64 {
    std::fs::read_to_string(recents_cleared_file()).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

fn emoji_recent_file() -> PathBuf {
    crate::session_file().with_file_name("emoji-recent")
}

/// Every folder whose change means a re-read: the application folders and the icon theme's folders.
fn watched_dirs() -> Vec<PathBuf> {
    let mut dirs = app_dirs();
    let mut stack = vec![(PathBuf::from(ICON_THEME), 0)];
    while let Some((dir, depth)) = stack.pop() {
        dirs.push(dir.clone());
        if depth < 3 {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                stack.extend(rd.flatten().filter(|e| e.file_type().map_or(false, |t| t.is_dir())).map(|e| (e.path(), depth + 1)));
            }
        }
    }
    dirs
}

fn stamp(dirs: &[PathBuf]) -> Vec<Option<SystemTime>> {
    dirs.iter().map(|d| std::fs::metadata(d).and_then(|m| m.modified()).ok()).collect()
}

impl Launcher {
    pub fn new() -> Self {
        let l = Self {
            open: false,
            mode: Mode::Apps,
            query: os_ui::keyfield::KeyField::new(),
            sel: 0,
            slab: Slab::new(),
            shared: Arc::default(),
            busy: Arc::default(),
            clips: Vec::new(),
            emoji_recent: Vec::new(),
            scroll: 0,
            chip_cache: RefCell::default(),
            pins: keypad::Pins::default(),
            pins_loaded: false,
            files: findex::Index::default(),
            windows: Vec::new(),
            view_cache: RefCell::default(),
            recents: Vec::new(),
            recent_sel: None,
            all_apps: false,
            apps_top: 0,
            wheel_rest: 0.0,
            apps_cache: RefCell::default(),
        };
        l.refresh();
        l
    }

    /// Re-reads the applications on a worker thread when a watched folder changed since the last read.
    fn refresh(&self) {
        if cfg!(not(target_os = "linux")) || self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let (shared, busy) = (self.shared.clone(), self.busy.clone());
        std::thread::spawn(move || {
            let dirs = watched_dirs();
            let now = stamp(&dirs);
            let fresh = shared.lock().unwrap_or_else(|e| e.into_inner()).stamp.as_ref() == Some(&now);
            if !fresh {
                let icons = icon_index(Path::new(ICON_THEME));
                let entries = read_entries(&app_dirs(), &icons, i18n::lang() == i18n::Lang::Tr);
                let recent: Vec<String> =
                    std::fs::read_to_string(recent_file()).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
                let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                s.entries = entries.into_iter().map(Arc::new).collect();
                if s.stamp.is_none() {
                    s.recent = recent;
                }
                s.stamp = Some(now);
            }
            busy.store(false, Ordering::Release);
        });
    }

    /// The best apps for a lowercased query, at most `n` (recent apps first when it is empty).
    pub fn rank_apps(&self, q: &str, n: usize) -> Vec<Arc<Entry>> {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        let mut v = rank(&s.entries, &s.recent, q);
        v.truncate(n);
        v
    }

    /// The all-apps list: every app by name for an empty query, otherwise every match best first (at
    /// most `MAX_MATCHES`; a leading verb is not part of the name). Cached until the query or the apps
    /// change.
    pub fn all_apps_list(&self) -> Rc<Vec<Arc<Entry>>> {
        let q = i18n::lower(crate::verbs::parse(self.query.text().trim_start()).1.trim());
        let len = self.entries_len();
        if let Some((k, n, v)) = self.apps_cache.borrow().as_ref() {
            if *k == q && *n == len {
                return v.clone();
            }
        }
        let list = Rc::new(if q.is_empty() {
            alphabetical(&self.shared.lock().unwrap_or_else(|e| e.into_inner()).entries)
        } else {
            self.rank_apps(&q, MAX_MATCHES)
        });
        *self.apps_cache.borrow_mut() = Some((q, len, list.clone()));
        list
    }

    /// Opens or leaves the all-apps list, from its first row.
    pub fn show_all_apps(&mut self, on: bool) {
        self.all_apps = on;
        self.sel = 0;
        self.apps_top = 0;
        self.wheel_rest = 0.0;
        self.recent_sel = None;
    }

    /// Forgets the recents: the recent apps (the pads keep what they show) and, from now on, every
    /// recent project, session and file used before this moment. Their sources (git folders,
    /// recently-used.xbel, the sessions) are left as they are.
    pub fn clear_recents(&mut self) {
        if !self.pins.saved {
            self.pins.saved = true;
            self.save_pins();
        }
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).recent.clear();
        let now = chrono::Utc::now().timestamp();
        std::thread::spawn(move || {
            let _ = std::fs::write(recent_file(), "");
            let _ = std::fs::write(recents_cleared_file(), now.to_string());
        });
        self.recents.clear();
        self.recent_sel = None;
        self.view_cache.take();
        self.apps_cache.take();
    }

    /// How many apps are known (a new read changes the Verb Launcher's rows).
    pub fn entries_len(&self) -> usize {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).entries.len()
    }

    /// Reads the pins once; until the user pins anything the pads follow the recent apps.
    pub fn load_pins(&mut self) {
        if !self.pins_loaded {
            if let Ok(text) = std::fs::read_to_string(pins_file()) {
                self.pins = keypad::Pins::parse(&text);
            }
            self.pins_loaded = true;
        }
        if !self.pins.saved {
            let recent = self.shared.lock().unwrap_or_else(|e| e.into_inner()).recent.clone();
            self.pins = keypad::Pins::from_recent(&recent);
        }
    }

    /// Saves the pins off the UI thread.
    pub fn save_pins(&self) {
        let text = self.pins.text();
        std::thread::spawn(move || {
            let _ = std::fs::write(pins_file(), text);
        });
    }

    /// The app on a pad, if it is still installed.
    pub fn pin_entry(&self, pad: usize) -> Option<Arc<Entry>> {
        self.app_by_id(self.pins.get(pad)?)
    }

    /// Starts an app (in a terminal when it asks for one) and puts it first in the recent list.
    pub fn launch(&self, e: &Entry) {
        let cmd = if e.terminal { format!("os-term -e {}", quote(&e.exec)) } else { e.exec.clone() };
        apps::spawn(&cmd);
        self.remember(&e.id);
    }

    /// The app whose windows carry this class (the window switcher shows its name and icon).
    pub fn app_for_class(&self, class: &str) -> Option<Arc<Entry>> {
        let class = class.to_lowercase();
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.entries.iter().find(|e| e.classes.iter().any(|c| *c == class)).cloned()
    }

    /// The app with this desktop id ("org.gnome.Calculator", with or without ".desktop").
    pub fn app_by_id(&self, id: &str) -> Option<Arc<Entry>> {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.entries.iter().find(|e| e.id == id || e.id.strip_suffix(".desktop") == Some(id)).cloned()
    }

    /// The clipboard rows for the current query (indices into `clips`).
    fn clip_results(&self) -> Vec<usize> {
        let mut out = clipboard::search(&self.clips, &i18n::lower(self.query.text().trim()));
        out.truncate(CLIP_ROWS);
        out
    }

    /// The emoji for the current query (indices into the table).
    fn emoji_results(&self) -> Vec<usize> {
        emoji::search(&i18n::lower(self.query.text().trim()), &self.emoji_recent)
    }

    /// The action chips for what the user typed (apps), or for the clipboard entry selected in the list.
    /// Only that text is analysed: the history is never scanned, and images have no chips.
    fn chips(&self) -> Vec<sense::Chip> {
        let text = match self.mode {
            Mode::Apps => self.query.text().trim().to_string(),
            Mode::Clipboard => self.clip_results().get(self.sel).map(|i| &self.clips[*i]).filter(|c| !c.image).map(|c| c.line.clone()).unwrap_or_default(),
            Mode::Emoji => String::new(),
        };
        let mut cache = self.chip_cache.borrow_mut();
        if cache.0 != text {
            let chips = if text.is_empty() { Vec::new() } else { sense::chips(&text, chrono::Local::now().naive_local()) };
            *cache = (text, chips);
        }
        cache.1.clone()
    }

    /// The strip's height: one row when there are chips.
    pub(crate) fn strip_h(&self) -> f32 {
        if self.chips().is_empty() {
            0.0
        } else {
            CHIP_STRIP_H
        }
    }

    /// Rows the keyboard moves over: apps and the "ask the agent" row, clipboard entries (at least the
    /// one line that says why the list is empty), or emoji cells.
    fn count(&self) -> usize {
        match self.mode {
            Mode::Apps => 1,
            Mode::Clipboard => self.clip_results().len().max(1),
            Mode::Emoji => self.emoji_results().len().max(1),
        }
    }

    /// Puts an emoji first in its recent list and saves the list off the UI thread.
    fn remember_emoji(&mut self, ch: &str) {
        self.emoji_recent.retain(|r| r != ch);
        self.emoji_recent.insert(0, ch.to_string());
        self.emoji_recent.truncate(RECENT);
        let text = self.emoji_recent.join("\n");
        std::thread::spawn(move || {
            let _ = std::fs::write(emoji_recent_file(), text);
        });
    }

    /// Keeps the selected emoji's row in the visible part of the grid.
    fn follow_sel(&mut self) {
        let row = self.sel / GRID_COLS;
        if row < self.scroll {
            self.scroll = row;
        } else if row >= self.scroll + GRID_ROWS {
            self.scroll = row + 1 - GRID_ROWS;
        }
    }

    /// Puts an app first in the recent list and saves the list off the UI thread.
    fn remember(&self, id: &str) {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.recent.retain(|r| r != id);
        s.recent.insert(0, id.to_string());
        s.recent.truncate(RECENT);
        let text = s.recent.join("\n");
        std::thread::spawn(move || {
            let _ = std::fs::write(recent_file(), text);
        });
    }
}

impl Entry {
    /// The query starts the app's name or one of its words: typing it means this app.
    pub fn strong(&self, q: &str) -> bool {
        !q.is_empty() && (self.name_l.starts_with(q) || self.name_l.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)))
    }
}

/// Orders entries for a lowercased query; recent apps win ties and lead an empty query.
fn rank(entries: &[Arc<Entry>], recent: &[String], q: &str) -> Vec<Arc<Entry>> {
    let recency = |e: &Entry| recent.iter().position(|r| *r == e.id);
    let mut scored: Vec<(i32, &Arc<Entry>)> = entries
        .iter()
        .filter_map(|e| {
            let base = if q.is_empty() { Some(0) } else { score(q, e) }?;
            let bonus = recency(e).map_or(0, |i| if q.is_empty() { 10_000 - i as i32 } else { 60 - (i as i32).min(30) * 2 });
            Some((base + bonus, e))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name_l.cmp(&b.1.name_l)));
    scored.into_iter().map(|(_, e)| e.clone()).collect()
}

/// Every app by name (then by id, so two apps of one name keep an order).
fn alphabetical(entries: &[Arc<Entry>]) -> Vec<Arc<Entry>> {
    let mut v = entries.to_vec();
    v.sort_by(|a, b| a.name_l.cmp(&b.name_l).then_with(|| a.id.cmp(&b.id)));
    v
}

/// The first visible row of a list of `len` rows showing `visible` at once, so that `sel` is in view
/// (moving as little as possible from `top`).
pub(crate) fn keep_in_view(sel: usize, top: usize, visible: usize, len: usize) -> usize {
    let visible = visible.max(1);
    let top = if sel < top {
        sel
    } else if sel >= top + visible {
        sel + 1 - visible
    } else {
        top
    };
    top.min(len.saturating_sub(visible))
}

/// The first visible row after a wheel of `rows` (negative: up), kept inside the list.
pub(crate) fn scrolled(top: usize, rows: i32, visible: usize, len: usize) -> usize {
    (top as i64 + rows as i64).clamp(0, len.saturating_sub(visible.max(1)) as i64) as usize
}

/// How well a lowercased query matches: name prefix, word start, substring, other fields, then
/// characters in order (fewer gaps first). None: no match.
fn score(q: &str, e: &Entry) -> Option<i32> {
    let n = &e.name_l;
    if n.starts_with(q) {
        return Some(1000 - (n.chars().count() - q.chars().count()).min(200) as i32);
    }
    if n.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
        return Some(800);
    }
    if n.contains(q) {
        return Some(600);
    }
    if e.hay.contains(q) {
        return Some(400);
    }
    if let Some(gaps) = subsequence(q, n) {
        return Some(300 - gaps.min(250) as i32);
    }
    subsequence(q, &e.hay).map(|gaps| 40 - gaps.min(39) as i32)
}

/// The query's characters appear in order in `text`: the number of skipped characters between them.
pub(crate) fn subsequence(q: &str, text: &str) -> Option<usize> {
    let mut it = text.chars();
    let mut gaps = 0;
    let mut started = false;
    for qc in q.chars() {
        loop {
            let c = it.next()?;
            if c == qc {
                started = true;
                break;
            }
            if started {
                gaps += 1;
            }
        }
    }
    Some(gaps)
}

/// Icon name → file in the theme (SVG preferred, otherwise the largest PNG).
pub(crate) fn icon_index(theme: &Path) -> HashMap<String, PathBuf> {
    let mut best: HashMap<String, (u32, PathBuf)> = HashMap::new();
    let mut stack = vec![(theme.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            if e.file_type().map_or(false, |t| t.is_dir()) {
                if depth < 3 {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let (Some(stem), Some(ext)) = (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|s| s.to_str())) else { continue };
            let rank = match ext {
                "svg" => u32::MAX,
                // "48x48/apps/x.png" or "48/apps/x.png": the size folder decides.
                "png" => dir
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.split('x').next())
                    .and_then(|n| n.split('@').next())
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(1),
                _ => continue,
            };
            if best.get(stem).map_or(true, |(r, _)| rank > *r) {
                best.insert(stem.to_string(), (rank, path));
            }
        }
    }
    best.into_iter().map(|(k, (_, p))| (k, p)).collect()
}

/// Reads every application, the first folder's copy of a desktop id winning (a hidden or NoDisplay
/// copy hides the ones below it).
fn read_entries(dirs: &[PathBuf], icons: &HashMap<String, PathBuf>, tr: bool) -> Vec<Entry> {
    let desktops: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().split(':').map(str::to_lowercase).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        let mut stack = vec![dir.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let path = e.path();
                if e.file_type().map_or(false, |t| t.is_dir()) {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|x| x.to_str()) != Some("desktop") {
                    continue;
                }
                // The desktop id: the path under the folder, '/' becoming '-'.
                let id = path.strip_prefix(dir).unwrap_or(&path).to_string_lossy().replace('/', "-");
                if !seen.insert(id.clone()) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else { continue };
                if let Some(entry) = parse_entry(&text, &id, tr, &desktops, icons) {
                    out.push(entry);
                }
            }
        }
    }
    out
}

/// One `.desktop` file. None when it is not a launchable, visible application here.
fn parse_entry(text: &str, id: &str, tr: bool, desktops: &[String], icons: &HashMap<String, PathBuf>) -> Option<Entry> {
    let mut fields: HashMap<String, String> = HashMap::new();
    let mut in_entry = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            fields.entry(k.trim().to_string()).or_insert_with(|| unescape(v.trim()));
        }
    }
    let get = |k: &str| fields.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let truthy = |k: &str| get(k) == Some("true");
    if get("Type") != Some("Application") || truthy("NoDisplay") || truthy("Hidden") {
        return None;
    }
    let listed = |k: &str| get(k).map(|v| v.split(';').any(|d| !d.is_empty() && desktops.contains(&d.to_lowercase())));
    if listed("OnlyShowIn") == Some(false) || listed("NotShowIn") == Some(true) {
        return None;
    }
    if let Some(try_exec) = get("TryExec") {
        if !on_path(try_exec) {
            return None;
        }
    }
    let local = |k: &str| {
        let tr_value = if tr { get(&format!("{k}[tr_TR]")).or_else(|| get(&format!("{k}[tr]"))) } else { None };
        tr_value.or_else(|| get(k)).unwrap_or("").to_string()
    };
    let name = local("Name");
    let exec = strip_field_codes(get("Exec")?);
    if name.is_empty() || exec.is_empty() {
        return None;
    }
    let generic = local("GenericName");
    let keywords = local("Keywords");
    let icon = get("Icon").and_then(|i| {
        let stem = Path::new(i).file_stem().and_then(|s| s.to_str()).unwrap_or(i);
        icons.get(stem).cloned()
    });
    let bin = exec.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
    let stem = id.trim_end_matches(".desktop").to_lowercase();
    let mut classes: Vec<String> = get("StartupWMClass").map(str::to_lowercase).into_iter().collect();
    classes.extend([stem.rsplit('.').next().unwrap_or("").to_string(), stem.clone(), bin.to_lowercase()]);
    classes.retain(|c| !c.is_empty());
    Some(Entry {
        classes,
        id: id.to_string(),
        name_l: i18n::lower(&name),
        hay: i18n::lower(&format!("{generic} {keywords} {bin} {}", id.trim_end_matches(".desktop"))),
        name,
        generic,
        exec,
        terminal: truthy("Terminal"),
        icon,
    })
}

/// Value escapes of the desktop entry spec.
fn unescape(v: &str) -> String {
    let mut out = String::new();
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Removes the Exec field codes (%f %U %i ...; "%%" is a literal %), and arguments left empty by them.
fn strip_field_codes(exec: &str) -> String {
    let mut out = String::new();
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            if chars.next() == Some('%') {
                out.push('%');
            }
            continue;
        }
        out.push(c);
    }
    out.split_whitespace().filter(|a| *a != "\"\"" && *a != "''").collect::<Vec<_>>().join(" ")
}

fn on_path(prog: &str) -> bool {
    if prog.starts_with('/') {
        return Path::new(prog).exists();
    }
    std::env::var_os("PATH").map_or(false, |p| std::env::split_paths(&p).any(|d| d.join(prog).exists()))
}

/// A single-quoted shell word.
pub(crate) fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

impl Shell {
    /// `/launcher [mode]`: opens the launcher in a mode, switches an open one to it, or closes it
    /// (the same mode again).
    pub(crate) fn toggle_launcher(&mut self, mode: Mode) {
        let l = &self.island.launcher;
        if l.open && l.mode == mode {
            self.close_launcher();
        } else {
            self.open_launcher(mode);
        }
    }

    /// Opens the launcher with an empty query; the keyboard goes to it (the composer closes).
    pub(crate) fn open_launcher(&mut self, mode: Mode) {
        let l = &mut self.island.launcher;
        match mode {
            Mode::Apps => l.refresh(),
            Mode::Clipboard => l.clips = if clipboard::enabled() { clipboard::load(&clipboard::dir()) } else { Vec::new() },
            Mode::Emoji if l.emoji_recent.is_empty() => {
                l.emoji_recent = std::fs::read_to_string(emoji_recent_file()).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
            }
            Mode::Emoji => {}
        }
        l.open = true;
        l.mode = mode;
        l.query.clear();
        l.sel = 0;
        l.scroll = 0;
        l.show_all_apps(false);
        self.close_input();
        self.settings_open = false;
        self.island.keysheet.open = false;
        self.island.catalog.open = false;
        self.island.sessions.close();
        self.desk.menu = None;
        self.desk.focus_input = Some(false);
        if mode == Mode::Apps {
            self.verb_open();
        }
        self.fx(Fx::MenuOpen, None);
    }

    pub(crate) fn close_launcher(&mut self) {
        let l = &mut self.island.launcher;
        l.open = false;
        l.clips.clear();
        l.chip_cache.take();
        l.view_cache.take();
        l.apps_cache.take();
        l.windows.clear();
    }

    /// Keys while the launcher is open (it takes every key).
    pub(crate) fn launcher_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut Context<Self>) {
        if self.island.launcher.mode == Mode::Apps {
            return self.verb_key(key, typed, m, cx);
        }
        let plain = crate::field::plain(m);
        let l = &mut self.island.launcher;
        let rows = l.count();
        let sel = l.sel.min(rows - 1);
        let grid = l.mode == Mode::Emoji;
        match key {
            "escape" => self.close_launcher(),
            "enter" => self.activate_launcher(sel),
            "left" if grid && plain => l.sel = sel.saturating_sub(1),
            "right" if grid && plain => l.sel = (sel + 1).min(rows - 1),
            "up" if grid => l.sel = sel.saturating_sub(GRID_COLS),
            "down" if grid => l.sel = (sel + GRID_COLS).min(rows - 1),
            "tab" if grid => l.sel = (sel + 1) % rows,
            "up" => l.sel = (sel + rows - 1) % rows,
            "down" | "tab" => l.sel = (sel + 1) % rows,
            // Forgets a clipboard entry.
            "delete" if l.mode == Mode::Clipboard && plain => {
                if let Some(i) = l.clip_results().get(sel).copied() {
                    let clip = l.clips.remove(i);
                    let _ = std::fs::remove_file(clip.path);
                    self.fx(Fx::KeyBack, None);
                }
            }
            _ => {
                if crate::field::key(&mut l.query, key, typed, m, cx) == os_ui::keyfield::Keyed::Changed {
                    l.sel = 0;
                    l.scroll = 0;
                    self.fx(key_fx(key), None);
                }
            }
        }
        let l = &mut self.island.launcher;
        if l.mode == Mode::Emoji {
            l.follow_sel();
        }
    }

    /// Row `i` of the clipboard or emoji mode: pastes the clipboard entry, or copies the emoji (the
    /// apps mode is verbui.rs).
    fn activate_launcher(&mut self, i: usize) {
        let l = &self.island.launcher;
        match l.mode {
            Mode::Apps => {}
            Mode::Clipboard => {
                let Some(idx) = l.clip_results().get(i).copied() else { return };
                clipboard::paste(&l.clips[idx]);
                self.close_launcher();
                self.fx(Fx::MenuSelect, None);
            }
            Mode::Emoji => {
                let Some(e) = l.emoji_results().get(i).map(|n| &emoji::table()[*n]) else { return };
                apps::spawn(&format!("wl-copy -- {}", quote(e.ch)));
                self.island.launcher.remember_emoji(e.ch);
                self.close_launcher();
                self.fx(Fx::MenuSelect, None);
                self.show_caption(i18n::t("copied"), e.ch, false, 1.5);
            }
        }
    }

    /// The launcher's size in the Island.
    pub(crate) fn launcher_target(&self, vw: f32) -> Target {
        let l = &self.island.launcher;
        if l.mode == Mode::Apps {
            return self.verb_target(vw);
        }
        // Clearly wider than the dock under it, so the morph reads as a panel growing out of the Island
        // rather than a ledge a few pixels wider than the dock.
        let w = (vw - 120.0).min(660.0);
        let body = match l.mode {
            Mode::Apps | Mode::Clipboard => l.count() as f32 * ROW_H,
            Mode::Emoji => l.count().div_ceil(GRID_COLS).clamp(1, GRID_ROWS) as f32 * CELL_H + FOOT_H,
        };
        Target::new(w, PAD * 2.0 + HEAD_H + l.strip_h() + body, style::RADIUS_PANEL)
    }

    /// The launcher's content: the query line and the current mode's rows, with the shared slab on the
    /// selected row (the emoji grid marks its cell instead).
    pub(crate) fn render_launcher(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.island.launcher.mode == Mode::Apps {
            return self.render_verb(cx);
        }
        let l = &mut self.island.launcher;
        let rows = l.count();
        l.sel = l.sel.min(rows - 1);
        let (sel, mode) = (l.sel, l.mode);
        // The slab marks list rows only (not the emoji grid, nor the line of an empty clipboard list).
        let slab = match mode {
            Mode::Apps => false,
            Mode::Clipboard => !l.clip_results().is_empty(),
            Mode::Emoji => false,
        };
        let slab_row = slab.then_some(sel);
        let strip_h = l.strip_h();
        if l.slab.to(slab_row, PAD + HEAD_H + strip_h + sel as f32 * ROW_H) {
            self.island.wake();
        }
        let l = &self.island.launcher;
        let slab_y = l.slab.y();
        let query = l.query.text().to_string();
        let placeholder = match mode {
            Mode::Apps => "launcher_placeholder",
            Mode::Clipboard => "launcher_clip_placeholder",
            Mode::Emoji => "launcher_emoji_placeholder",
        };
        let head = div()
            .h(px(HEAD_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(mono(11.0, style::faint(), "›".into()))
            .child(if query.is_empty() {
                // The caret is solid (no blink) and sits before the placeholder.
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().w(px(2.0)).h(px(16.0)).bg(style::text()))
                    .child(mono(11.0, style::muted(), i18n::t(placeholder).to_string()))
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .child(crate::field::view(&l.query, style::sans(), 15.0, style::text(), Some(div().flex_none().w(px(2.0)).h(px(16.0)).bg(style::text()).into_any_element())))
            })
            .child(mono(10.0, style::faint(), i18n::t("esc_close").to_string()));
        let body = match mode {
            Mode::Apps => div().into_any_element(),
            Mode::Clipboard => self.render_clip_rows(cx),
            Mode::Emoji => self.render_emoji_grid(cx),
        };
        div()
            .size_full()
            .relative()
            .p(px(PAD))
            .when(slab, |d| d.child(slab_el(PAD, PAD, slab_y, ROW_H)))
            .child(head)
            .when(strip_h > 0.0, |d| d.child(self.render_chips(cx)))
            .child(body)
            .into_any_element()
    }

    /// The chips' strip: the first (the answer, the code, the link) filled in the action colour, each
    /// with its Alt+number key. A guess says so.
    pub(crate) fn render_chips(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut strip = div().h(px(CHIP_STRIP_H)).px(px(8.0)).flex().items_center().gap(px(8.0)).overflow_hidden();
        for (i, c) in self.island.launcher.chips().into_iter().enumerate() {
            let first = i == 0;
            let ink = if first { style::accent_ink() } else { style::text() };
            let faint = if first { style::accent_ink() } else { style::faint() };
            strip = strip.child(
                div()
                    .id(("chip", i))
                    .min_w_0()
                    .overflow_hidden()
                    .h(px(28.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .rounded(px(8.0))
                    .border_1()
                    .cursor_pointer()
                    .when(first, |d| d.bg(style::accent()).border_color(style::accent()))
                    .when(!first, |d| d.bg(style::key()).border_color(style::edge()).hover(|s| s.border_color(style::edge_lit())))
                    .child(mono(10.0, ink, c.label.clone()))
                    .when(!c.detail.is_empty(), |d| d.child(div().max_w(px(150.0)).truncate().font_family(style::mono()).text_size(px(10.0)).text_color(faint).child(c.detail.clone())))
                    .when(c.guess, |d| d.child(mono(9.0, faint, i18n::t("sense_guess").to_string())))
                    .child(mono(9.0, faint, format!("⌥{}", i + 1)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.launcher_chip(i, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        strip.into_any_element()
    }

    /// Runs chip `i` of the strip and closes the launcher; the caption says what happened. A chip that
    /// waits for a program (an os-mcp tool) runs off the UI thread and captions when it is done.
    pub(crate) fn launcher_chip(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(chip) = self.island.launcher.chips().get(i).cloned() else { return };
        self.close_launcher();
        self.fx(Fx::MenuSelect, None);
        if !sense::waits(&chip) {
            self.chip_ran(&chip, sense::run(&chip));
            return;
        }
        cx.spawn(async move |this, cx| {
            let (chip, key) = cx.background_executor().spawn(async move { let key = sense::run(&chip); (chip, key) }).await;
            let _ = this.update(cx, |shell, cx| {
                shell.chip_ran(&chip, key);
                cx.notify();
            });
        })
        .detach();
    }

    fn chip_ran(&mut self, chip: &sense::Chip, key: Option<&'static str>) {
        if let Some(key) = key {
            let text = if key == "copied" { chip.arg.as_str() } else { chip.note.as_str() };
            self.show_caption(i18n::t(key), text, false, 1.8);
        }
    }

    /// A list row: hovering selects it, a click activates it.
    fn launcher_row(&self, i: usize, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div()
            .id(("launch", i))
            .h(px(ROW_H))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                if *hovered && this.island.launcher.sel != i {
                    this.island.launcher.sel = i;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.activate_launcher(i);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    /// Clipboard entries: text on one line, images as a thumbnail; the age on the right. Empty: one
    /// line that says why (history off, nothing copied yet, no match).
    fn render_clip_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        let l = &self.island.launcher;
        let results = l.clip_results();
        let mut list = div().relative().flex().flex_col();
        if results.is_empty() {
            let why = if !clipboard::enabled() {
                "clip_off"
            } else if l.clips.is_empty() {
                "clip_empty"
            } else {
                "launcher_no_match"
            };
            return list
                .child(div().h(px(ROW_H)).px(px(12.0)).flex().items_center().font_family(style::sans()).text_size(px(13.0)).text_color(style::muted()).child(i18n::t(why)))
                .into_any_element();
        }
        for (i, idx) in results.into_iter().enumerate() {
            let c = &l.clips[idx];
            let glyph = |g| div().flex_none().size(px(22.0)).flex().items_center().justify_center().child(os_ui::icons::icon(g, 14.0, style::faint()));
            let row = self.launcher_row(i, cx);
            let row = if c.image {
                let fallback = || os_ui::icons::icon(os_ui::icons::Icon::Image, 14.0, style::faint()).into_any_element();
                row.child(glyph(os_ui::icons::Icon::Image))
                    .child(
                        div().flex_1().min_w_0().h(px(30.0)).child(
                            img(c.path.clone()).h(px(30.0)).max_w(px(160.0)).rounded(px(4.0)).object_fit(gpui::ObjectFit::Contain).with_fallback(fallback),
                        ),
                    )
                    .child(mono(10.0, style::faint(), clipboard::size(c.bytes)))
            } else {
                row.child(glyph(os_ui::icons::Icon::FileText))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(c.line.clone()))
            };
            list = list.child(row.child(mono(10.0, style::faint(), clipboard::age(c.when))));
        }
        list.into_any_element()
    }

    /// The emoji grid (the visible rows around the selection) and the selected one's name.
    fn render_emoji_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let l = &self.island.launcher;
        let results = l.emoji_results();
        let table = emoji::table();
        if results.is_empty() {
            return div()
                .h(px(CELL_H + FOOT_H))
                .px(px(12.0))
                .flex()
                .items_center()
                .font_family(style::sans())
                .text_size(px(13.0))
                .text_color(style::muted())
                .child(i18n::t("launcher_no_match"))
                .into_any_element();
        }
        let first = l.scroll * GRID_COLS;
        let mut grid = div().flex().flex_col();
        for r in 0..GRID_ROWS {
            let start = first + r * GRID_COLS;
            if start >= results.len() {
                break;
            }
            let mut row = div().h(px(CELL_H)).flex();
            for (k, n) in results[start..(start + GRID_COLS).min(results.len())].iter().enumerate() {
                let i = start + k;
                let on = i == l.sel;
                row = row.child(
                    div()
                        .id(("emoji", i))
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.0))
                        .cursor_pointer()
                        .when(on, |d| d.bg(style::key_hover()))
                        .text_size(px(24.0))
                        .child(table[*n].ch)
                        .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                            if *hovered && this.island.launcher.sel != i {
                                this.island.launcher.sel = i;
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.activate_launcher(i);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                );
            }
            // A short last row keeps its cells at the grid's width.
            for _ in results.len().min(start + GRID_COLS)..start + GRID_COLS {
                row = row.child(div().flex_1());
            }
            grid = grid.child(row);
        }
        let name = results.get(l.sel).map_or("", |n| table[*n].name());
        grid.child(
            div()
                .h(px(FOOT_H))
                .px(px(12.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::muted()).child(name))
                .child(mono(10.0, style::faint(), format!("{}/{}", l.sel + 1, results.len()))),
        )
        .into_any_element()
    }
}

pub(crate) fn mono(size: f32, color: gpui::Rgba, text: String) -> gpui::Div {
    div().flex_none().font_family(style::mono()).text_size(px(size)).text_color(color).child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str) -> Option<Entry> {
        parse_entry(text, "x.desktop", false, &["hyprland".into()], &HashMap::new())
    }

    #[test]
    fn desktop_entries_parse_and_respect_visibility() {
        let e = entry("[Desktop Entry]\nType=Application\nName=Text Editor\nName[tr]=Metin Düzenleyici\nExec=mousepad %U\nIcon=mousepad\n").unwrap();
        assert_eq!((e.name.as_str(), e.exec.as_str()), ("Text Editor", "mousepad"));
        let tr = parse_entry("[Desktop Entry]\nType=Application\nName=Text Editor\nName[tr]=Metin Düzenleyici\nExec=mousepad\n", "x", true, &[], &HashMap::new());
        assert_eq!(tr.unwrap().name, "Metin Düzenleyici");
        assert!(entry("[Desktop Entry]\nType=Application\nName=A\nExec=a\nNoDisplay=true\n").is_none());
        assert!(entry("[Desktop Entry]\nType=Application\nName=A\nExec=a\nHidden=true\n").is_none());
        assert!(entry("[Desktop Entry]\nType=Application\nName=A\nExec=a\nOnlyShowIn=GNOME;\n").is_none());
        assert!(entry("[Desktop Entry]\nType=Application\nName=A\nExec=a\nOnlyShowIn=Hyprland;\n").is_some());
        assert!(entry("[Desktop Entry]\nType=Link\nName=A\nURL=x\n").is_none());
        // Keys of other groups (actions) never override the entry.
        let e = entry("[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\n[Desktop Action new]\nName=New Window\nExec=firefox --new-window\n").unwrap();
        assert_eq!((e.name.as_str(), e.exec.as_str()), ("Firefox", "firefox"));
    }

    #[test]
    fn window_classes_of_an_entry() {
        let e = parse_entry("[Desktop Entry]
Type=Application
Name=Files
Exec=/usr/bin/nautilus --new-window
StartupWMClass=Org.Gnome.Nautilus
", "org.gnome.Nautilus.desktop", false, &[], &HashMap::new()).unwrap();
        assert_eq!(e.classes, ["org.gnome.nautilus", "nautilus", "org.gnome.nautilus", "nautilus"]);
    }

    #[test]
    fn field_codes_are_removed() {
        assert_eq!(strip_field_codes("app --file \"%f\" %i %%done"), "app --file %done");
        assert_eq!(strip_field_codes("env A=1 app %U"), "env A=1 app");
    }

    #[test]
    fn ranking_prefers_name_prefix_then_recent() {
        let mk = |id: &str, name: &str| Arc::new(entry(&format!("[Desktop Entry]\nType=Application\nName={name}\nExec={id}\n")).map(|e| Entry { id: id.into(), ..e }).unwrap());
        let all = vec![mk("files", "Files"), mk("firefox", "Firefox"), mk("term", "Terminal"), mk("set", "System Settings")];
        let names = |v: Vec<Arc<Entry>>| v.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(rank(&all, &[], "fi"))[..2], ["Files", "Firefox"]);
        assert_eq!(names(rank(&all, &["firefox".into()], "fi"))[0], "Firefox");
        assert_eq!(names(rank(&all, &[], "set"))[0], "System Settings");
        assert_eq!(names(rank(&all, &["term".into()], ""))[0], "Terminal");
        assert_eq!(names(rank(&all, &[], "trm")), ["Terminal"]);
        assert!(rank(&all, &[], "zzz").is_empty());
    }

    fn app(id: &str, name: &str) -> Arc<Entry> {
        Arc::new(entry(&format!("[Desktop Entry]\nType=Application\nName={name}\nExec={id}\n")).map(|e| Entry { id: id.into(), ..e }).unwrap())
    }

    #[test]
    fn all_apps_are_listed_by_name_whatever_was_used_lately() {
        let all = vec![app("term", "Terminal"), app("disk", "Disk"), app("cut", "Cut"), app("b2", "about"), app("b1", "About")];
        let ids: Vec<String> = alphabetical(&all).iter().map(|e| e.id.clone()).collect();
        // Case does not split the order; one name twice keeps its ids in order.
        assert_eq!(ids, ["b1", "b2", "cut", "disk", "term"]);
    }

    #[test]
    fn a_query_ranks_every_match_not_only_twelve() {
        let all: Vec<Arc<Entry>> = (0..40).map(|i| app(&format!("a{i}"), &format!("Tool {i:02}"))).collect();
        assert_eq!(rank(&all, &[], "tool").len(), 40);
        assert_eq!(rank(&all, &[], "").len(), 40);
    }

    #[test]
    fn the_selection_is_kept_in_view() {
        // Ten rows visible of fifty.
        assert_eq!(keep_in_view(3, 0, 10, 50), 0);
        assert_eq!(keep_in_view(10, 0, 10, 50), 1);
        assert_eq!(keep_in_view(25, 0, 10, 50), 16);
        assert_eq!(keep_in_view(4, 16, 10, 50), 4);
        assert_eq!(keep_in_view(49, 30, 10, 50), 40);
        // Wrapping to the first row from the last.
        assert_eq!(keep_in_view(0, 40, 10, 50), 0);
        // A short list never scrolls.
        assert_eq!(keep_in_view(5, 3, 10, 6), 0);
        assert_eq!(scrolled(0, -3, 10, 50), 0);
        assert_eq!(scrolled(38, 5, 10, 50), 40);
        assert_eq!(scrolled(5, 2, 10, 50), 7);
    }
}
