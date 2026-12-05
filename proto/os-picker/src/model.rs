//! The picker without GPUI: what is listed and in which order, the cursor and the selection, what a
//! key or a click asks for, the type filters, path completion, the save checks (and the second Enter
//! that replaces a file), and the remembered folders. The view (view.rs) only draws this and carries
//! out its `Act`s, so all of it is tested here.
use crate::fsops::{self, Entry, SortKey};
use crate::i18n::t;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// What the picker returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// One file.
    Open,
    /// One or more files (Ctrl and Shift select, Ctrl+A selects all).
    OpenMany,
    /// A folder: the list shows folders only.
    Folder,
    /// A new or existing file name in a folder (a replace asks first).
    Save,
}

impl Mode {
    pub fn multi(self) -> bool {
        self == Mode::OpenMany
    }
}

/// A kind of file the caller asks for: extensions and MIME types (`video/*` takes a whole family).
/// No extension and no type: every file.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub name: String,
    pub exts: Vec<String>,
    pub mimes: Vec<String>,
}

impl Filter {
    /// `exts` without the dot ("gguf"; "*.gguf" and ".gguf" are taken too), case ignored.
    pub fn new(name: impl Into<String>, exts: &[&str], mimes: &[&str]) -> Filter {
        let exts = exts.iter().map(|e| e.trim().trim_start_matches('*').trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect();
        let mimes = mimes.iter().map(|m| m.trim().to_lowercase()).filter(|m| !m.is_empty()).collect();
        Filter { name: name.into(), exts, mimes }
    }

    pub fn all() -> Filter {
        Filter::new(t("f_all"), &[], &[])
    }

    pub fn videos() -> Filter {
        Filter::new(t("f_video"), &["mkv", "mp4", "webm", "mov", "avi", "m4v", "mpg", "mpeg", "ogv", "wmv", "flv", "ts", "mts", "m2ts", "3gp"], &["video/*"])
    }

    pub fn audio() -> Filter {
        Filter::new(t("f_audio"), &["mp3", "flac", "ogg", "opus", "wav", "m4a", "aac", "wma", "aiff"], &["audio/*"])
    }

    pub fn images() -> Filter {
        Filter::new(t("f_image"), &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff", "avif", "heic", "jxl"], &["image/*"])
    }

    pub fn gguf() -> Filter {
        Filter::new(t("f_gguf"), &["gguf"], &[])
    }

    pub fn is_all(&self) -> bool {
        self.exts.is_empty() && self.mimes.is_empty()
    }

    /// Whether a file of this name is of the kind (folders are always shown; the caller checks).
    pub fn matches(&self, name: &str) -> bool {
        if self.is_all() {
            return true;
        }
        let lower = name.to_lowercase();
        if self.exts.iter().any(|e| lower.len() > e.len() + 1 && lower.ends_with(e.as_str()) && lower[..lower.len() - e.len()].ends_with('.')) {
            return true;
        }
        if self.mimes.is_empty() {
            return false;
        }
        mime_guess::from_path(&lower).iter().any(|m| {
            let m = m.essence_str();
            self.mimes.iter().any(|p| match p.strip_suffix("/*") {
                Some(family) => m.split('/').next() == Some(family),
                None => p == m,
            })
        })
    }

    /// The extension a saved name gets when it has none.
    pub fn first_ext(&self) -> Option<&str> {
        self.exts.first().map(String::as_str)
    }
}

/// The caller's filters with "All files" at the end (unless one of them already takes everything).
pub fn with_all(mut filters: Vec<Filter>) -> Vec<Filter> {
    if !filters.iter().any(Filter::is_all) {
        filters.push(Filter::all());
    }
    filters
}

/// What a key, a click or a field asks the view to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    None,
    /// Something shown changed.
    Redraw,
    /// Open this folder.
    Enter(PathBuf),
    /// Open the folder above.
    Up,
    /// The picker is done: these paths.
    Pick(Vec<PathBuf>),
    /// Save mode: save under this name in the current folder (the save checks follow).
    Save(String),
    /// Go to a folder and put a name in the name field (save mode, a typed file path).
    Name(PathBuf, String),
    Cancel,
    /// The path field takes the keyboard.
    EditPath,
    /// The name field takes the keyboard (save mode).
    FocusName,
}

/// One folder as the picker shows it: its entries, the visible ones, the cursor and the selection.
pub struct Browser {
    pub mode: Mode,
    pub dir: PathBuf,
    /// Every entry of the folder, sorted.
    pub entries: Vec<Entry>,
    /// Indices into `entries` of what is shown, in order.
    pub visible: Vec<usize>,
    pub sort: SortKey,
    pub desc: bool,
    pub show_hidden: bool,
    pub filters: Vec<Filter>,
    pub filter: usize,
    /// Typed to filter the names (case ignored).
    pub typed: String,
    /// The cursor, an index into `visible`.
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    pub selected: HashSet<PathBuf>,
}

impl Browser {
    pub fn new(mode: Mode, dir: PathBuf, filters: Vec<Filter>) -> Browser {
        Browser {
            mode,
            dir,
            entries: Vec::new(),
            visible: Vec::new(),
            sort: SortKey::Name,
            desc: false,
            show_hidden: false,
            filters: with_all(filters),
            filter: 0,
            typed: String::new(),
            cursor: None,
            anchor: None,
            selected: HashSet::new(),
        }
    }

    pub fn current_filter(&self) -> &Filter {
        &self.filters[self.filter.min(self.filters.len() - 1)]
    }

    /// A new listing of `dir`; the cursor goes to `focus` (the folder we came up from) when it is there.
    pub fn set_entries(&mut self, dir: PathBuf, mut entries: Vec<Entry>, focus: Option<PathBuf>) {
        fsops::sort(&mut entries, self.sort, self.desc);
        self.dir = dir;
        self.entries = entries;
        self.typed.clear();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.refilter(focus.clone());
        if let (Some(c), Some(_)) = (self.cursor, focus) {
            self.set_cursor(c, false, false);
        }
    }

    /// Whether an entry is listed: hidden ones on request, folders only in folder mode, files of the
    /// filter's kind, names holding the typed text.
    pub fn shows(&self, e: &Entry) -> bool {
        if e.hidden && !self.show_hidden {
            return false;
        }
        if !e.is_dir && (self.mode == Mode::Folder || !self.current_filter().matches(&e.name)) {
            return false;
        }
        self.typed.is_empty() || e.name.to_lowercase().contains(&self.typed.to_lowercase())
    }

    /// Recomputes what is shown; the cursor stays on `keep` (or its own entry) when still shown, the
    /// selection keeps what is still shown.
    pub fn refilter(&mut self, keep: Option<PathBuf>) {
        let keep = keep.or_else(|| self.cursor_entry().map(|e| e.path.clone()));
        self.visible = (0..self.entries.len()).filter(|&i| self.shows(&self.entries[i])).collect();
        let shown: HashSet<&PathBuf> = self.visible.iter().map(|&i| &self.entries[i].path).collect();
        self.selected.retain(|p| shown.contains(p));
        self.cursor = keep.and_then(|k| self.visible.iter().position(|&i| self.entries[i].path == k));
        self.anchor = self.cursor;
    }

    pub fn entry(&self, vis: usize) -> Option<&Entry> {
        self.visible.get(vis).map(|&i| &self.entries[i])
    }

    pub fn cursor_entry(&self) -> Option<&Entry> {
        self.cursor.and_then(|c| self.entry(c))
    }

    /// Sorts by `key`; the same key again turns the order around.
    pub fn set_sort(&mut self, key: SortKey) {
        if self.sort == key {
            self.desc = !self.desc;
        } else {
            self.sort = key;
            self.desc = false;
        }
        let keep = self.cursor_entry().map(|e| e.path.clone());
        fsops::sort(&mut self.entries, self.sort, self.desc);
        self.refilter(keep);
    }

    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.refilter(None);
    }

    pub fn set_filter(&mut self, i: usize) {
        self.filter = i.min(self.filters.len() - 1);
        self.refilter(None);
    }

    /// Puts the cursor on `vis`: plain replaces the selection, `extend` selects the range from the
    /// anchor, `toggle` flips one item (both only when many can be picked).
    pub fn set_cursor(&mut self, vis: usize, extend: bool, toggle: bool) {
        let Some(path) = self.entry(vis).map(|e| e.path.clone()) else { return };
        let multi = self.mode.multi();
        if extend && multi {
            let anchor = self.anchor.or(self.cursor).unwrap_or(vis);
            let (a, b) = (anchor.min(vis), anchor.max(vis));
            self.selected = (a..=b).filter_map(|i| self.entry(i).map(|e| e.path.clone())).collect();
            self.anchor = Some(anchor);
        } else if toggle && multi {
            if !self.selected.remove(&path) {
                self.selected.insert(path);
            }
            self.anchor = Some(vis);
        } else {
            self.selected.clear();
            self.selected.insert(path);
            self.anchor = Some(vis);
        }
        self.cursor = Some(vis);
    }

    pub fn move_cursor(&mut self, delta: isize, extend: bool) {
        if self.visible.is_empty() {
            return;
        }
        let max = self.visible.len() as isize - 1;
        let next = match self.cursor {
            None if delta < 0 => max,
            None => 0,
            Some(c) => (c as isize + delta).clamp(0, max),
        } as usize;
        self.set_cursor(next, extend, false);
    }

    pub fn select_all(&mut self) {
        if self.mode.multi() {
            self.selected = self.visible.iter().map(|&i| &self.entries[i]).filter(|e| !e.is_dir).map(|e| e.path.clone()).collect();
        }
    }

    /// The selected files in the listed order.
    pub fn picked_files(&self) -> Vec<PathBuf> {
        self.visible.iter().map(|&i| &self.entries[i]).filter(|e| !e.is_dir && self.selected.contains(&e.path)).map(|e| e.path.clone()).collect()
    }

    /// Folder mode: the one selected folder, which the primary key chooses instead of the current one.
    pub fn chosen_folder(&self) -> Option<&Entry> {
        if self.selected.len() != 1 {
            return None;
        }
        self.visible.iter().map(|&i| &self.entries[i]).find(|e| e.is_dir && self.selected.contains(&e.path))
    }

    /// A click on a row: select (Ctrl toggles, Shift extends); a double click opens it.
    pub fn click(&mut self, vis: usize, ctrl: bool, shift: bool, count: usize) -> Act {
        if count >= 2 && !ctrl && !shift {
            self.set_cursor(vis, false, false);
            return self.activate(vis);
        }
        self.set_cursor(vis, shift, ctrl);
        Act::Redraw
    }

    /// Enter or a double click on a row: a folder opens, a file is picked (with the rest of the
    /// selection when it is part of it), or named for saving.
    pub fn activate(&mut self, vis: usize) -> Act {
        let Some(e) = self.entry(vis).cloned() else { return Act::None };
        if e.is_dir {
            return Act::Enter(e.path);
        }
        match self.mode {
            Mode::Save => Act::Save(e.name),
            Mode::Folder => Act::None,
            Mode::Open | Mode::OpenMany => {
                let many = self.picked_files();
                if many.len() > 1 && self.selected.contains(&e.path) {
                    Act::Pick(many)
                } else {
                    Act::Pick(vec![e.path])
                }
            }
        }
    }

    /// The primary key (Ctrl+Enter): the selected folder or this one; the selected files.
    pub fn choose(&self) -> Act {
        match self.mode {
            Mode::Folder => Act::Pick(vec![self.chosen_folder().map(|e| e.path.clone()).unwrap_or_else(|| self.dir.clone())]),
            Mode::Open | Mode::OpenMany => {
                let files = self.picked_files();
                if files.is_empty() {
                    Act::None
                } else {
                    Act::Pick(files)
                }
            }
            Mode::Save => Act::FocusName,
        }
    }

    /// A key while the list has the keyboard. `typed` is the text the key types (None for keys that
    /// type nothing, and with Ctrl or Alt held).
    pub fn key(&mut self, key: &str, ctrl: bool, alt: bool, shift: bool, typed: Option<&str>) -> Act {
        match key {
            "up" if alt => Act::Up,
            "up" => self.moved(-1, shift),
            "down" => self.moved(1, shift),
            "pageup" => self.moved(-10, shift),
            "pagedown" => self.moved(10, shift),
            "home" => self.moved(-(self.visible.len() as isize), shift),
            "end" => self.moved(self.visible.len() as isize, shift),
            "enter" if ctrl => self.choose(),
            "enter" => match self.cursor {
                Some(c) => self.activate(c),
                None => self.choose(),
            },
            "backspace" if !self.typed.is_empty() => {
                self.typed.pop();
                self.refilter(None);
                self.cursor_to_first();
                Act::Redraw
            }
            "backspace" => Act::Up,
            "left" if alt => Act::Up,
            "escape" if !self.typed.is_empty() => {
                self.typed.clear();
                self.refilter(None);
                Act::Redraw
            }
            "escape" => Act::Cancel,
            "l" if ctrl => Act::EditPath,
            "h" if ctrl => {
                self.toggle_hidden();
                Act::Redraw
            }
            "a" if ctrl && self.mode.multi() => {
                self.select_all();
                Act::Redraw
            }
            "space" if ctrl && self.mode.multi() => match self.cursor {
                Some(c) => {
                    self.set_cursor(c, false, true);
                    Act::Redraw
                }
                None => Act::None,
            },
            "tab" if self.mode == Mode::Save => Act::FocusName,
            _ => match typed.filter(|s| !ctrl && !alt && !s.is_empty() && !s.chars().any(char::is_control)) {
                Some(s) => {
                    self.typed.push_str(s);
                    self.refilter(None);
                    self.cursor_to_first();
                    Act::Redraw
                }
                None => Act::None,
            },
        }
    }

    fn moved(&mut self, delta: isize, shift: bool) -> Act {
        self.move_cursor(delta, shift);
        Act::Redraw
    }

    /// While filtering, the cursor sits on the first name that matches.
    fn cursor_to_first(&mut self) {
        if !self.visible.is_empty() {
            self.set_cursor(0, false, false);
        } else {
            self.cursor = None;
            self.selected.clear();
        }
    }

    /// Enter in the path field: a folder opens; a file is picked (open modes, of the filter's kind) or
    /// named (save mode). The error is an i18n key.
    pub fn path_submit(&self, text: &str) -> Result<Act, &'static str> {
        let p = resolve(text, &self.dir);
        if p.is_dir() {
            return Ok(Act::Enter(p));
        }
        let parent = p.parent().filter(|d| d.is_dir()).map(Path::to_path_buf);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
        match self.mode {
            Mode::Save => match (parent, name) {
                (Some(d), Some(n)) if fsops::valid_name(&n) => Ok(Act::Name(d, n)),
                _ => Err("no_folder"),
            },
            Mode::Open | Mode::OpenMany if p.is_file() => {
                if self.current_filter().matches(&p.to_string_lossy()) {
                    Ok(Act::Pick(vec![p]))
                } else {
                    Err("not_matching")
                }
            }
            _ => Err("no_folder"),
        }
    }
}

/// A typed path: `~` expanded, a relative one taken from `base`.
pub fn resolve(text: &str, base: &Path) -> PathBuf {
    let p = fsops::expand_home(text.trim());
    if p.is_absolute() {
        p
    } else {
        base.join(p)
    }
}

/// Tab in the path field: the longest common start of the names that begin with what is typed after
/// the last `/` (a single folder gets its `/`). Names starting with a dot only once one is typed;
/// `dirs_only` skips files. A text without `/` completes in `base`. None when nothing is added.
pub fn complete(text: &str, base: &Path, dirs_only: bool) -> Option<String> {
    if text == "~" {
        return Some("~/".into());
    }
    let (dir_text, stem) = match text.rfind('/') {
        Some(i) => (&text[..=i], &text[i + 1..]),
        None => ("", text),
    };
    let dir = if dir_text.is_empty() { base.to_path_buf() } else { resolve(dir_text, base) };
    let mut names: Vec<(String, bool)> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false) || e.path().is_dir();
            (name.starts_with(stem) && (stem.starts_with('.') || !name.starts_with('.')) && (is_dir || !dirs_only)).then_some((name, is_dir))
        })
        .collect();
    names.sort();
    let (first, _) = names.first()?.clone();
    let common: String = names.iter().fold(first, |acc, (n, _)| {
        let mut out = String::new();
        for (a, b) in acc.chars().zip(n.chars()) {
            if a != b {
                break;
            }
            out.push(a);
        }
        out
    });
    let done = match names.as_slice() {
        [(_, true)] => format!("{common}/"),
        _ => common,
    };
    (done.len() > stem.len()).then(|| format!("{dir_text}{done}"))
}

/// Where a name typed to save under leads.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveCheck {
    Empty,
    Invalid,
    /// It names a folder: open it.
    Folder(PathBuf),
    Exists(PathBuf),
    New(PathBuf),
}

/// Checks a name to save under in `dir`. A name without an extension gets the filter's first one; a
/// name with `/` is a path.
pub fn save_check(dir: &Path, name: &str, filter: &Filter) -> SaveCheck {
    let name = name.trim();
    if name.is_empty() {
        return SaveCheck::Empty;
    }
    let (dir, name) = if name.contains('/') {
        let p = resolve(name, dir);
        if p.is_dir() {
            return SaveCheck::Folder(p);
        }
        match (p.parent(), p.file_name()) {
            (Some(d), Some(n)) => (d.to_path_buf(), n.to_string_lossy().into_owned()),
            _ => return SaveCheck::Invalid,
        }
    } else {
        (dir.to_path_buf(), name.to_string())
    };
    if !fsops::valid_name(&name) {
        return SaveCheck::Invalid;
    }
    if dir.join(&name).is_dir() {
        return SaveCheck::Folder(dir.join(&name));
    }
    let name = match filter.first_ext() {
        Some(ext) if Path::new(&name).extension().is_none() => format!("{name}.{ext}"),
        _ => name,
    };
    let p = dir.join(&name);
    if p.is_dir() {
        SaveCheck::Folder(p)
    } else if std::fs::symlink_metadata(&p).is_ok() {
        SaveCheck::Exists(p)
    } else if dir.is_dir() {
        SaveCheck::New(p)
    } else {
        SaveCheck::Invalid
    }
}

/// What saving does next.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveStep {
    None,
    Pick(PathBuf),
    /// The file exists: ask; the same save again replaces it.
    Ask(PathBuf),
    Enter(PathBuf),
    /// An i18n key.
    Error(&'static str),
}

/// The overwrite rule: an existing file is replaced only on a second save of the same path while
/// asked (`confirm`); any other answer drops the question.
pub fn save_step(confirm: &mut Option<PathBuf>, check: SaveCheck) -> SaveStep {
    let asked = confirm.take();
    match check {
        SaveCheck::Exists(p) if asked.as_ref() == Some(&p) => SaveStep::Pick(p),
        SaveCheck::Exists(p) => {
            *confirm = Some(p.clone());
            SaveStep::Ask(p)
        }
        SaveCheck::New(p) => SaveStep::Pick(p),
        SaveCheck::Folder(p) => SaveStep::Enter(p),
        SaveCheck::Empty => SaveStep::None,
        SaveCheck::Invalid => SaveStep::Error("bad_name"),
    }
}

/// How many recent folders are kept.
pub const RECENT: usize = 5;

/// What an app's picker remembers: the last folder per purpose ("video", "gguf") and the folders
/// picked from lately. A small JSON file under the app's state folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    pub last: BTreeMap<String, PathBuf>,
    pub recent: Vec<PathBuf>,
}

impl Memory {
    pub fn load(file: &Path) -> Memory {
        let Ok(text) = std::fs::read_to_string(file) else { return Memory::default() };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return Memory::default() };
        let last = v["last"].as_object().map(|o| o.iter().filter_map(|(k, p)| Some((k.clone(), PathBuf::from(p.as_str()?)))).collect()).unwrap_or_default();
        let recent = v["recent"].as_array().map(|a| a.iter().filter_map(|p| p.as_str().map(PathBuf::from)).take(RECENT).collect()).unwrap_or_default();
        Memory { last, recent }
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let last: serde_json::Map<String, serde_json::Value> = self.last.iter().map(|(k, p)| (k.clone(), p.to_string_lossy().into_owned().into())).collect();
        let recent: Vec<serde_json::Value> = self.recent.iter().map(|p| p.to_string_lossy().into_owned().into()).collect();
        let text = serde_json::to_string_pretty(&serde_json::json!({ "last": last, "recent": recent }))?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, file)
    }

    /// Notes a folder picked from (or chosen) for `key`.
    pub fn remember(&mut self, key: &str, dir: &Path) {
        self.last.insert(key.to_string(), dir.to_path_buf());
        self.recent.retain(|p| p != dir);
        self.recent.insert(0, dir.to_path_buf());
        self.recent.truncate(RECENT);
    }

    /// Where the picker for `key` opens: the last folder, while it exists.
    pub fn start(&self, key: &str) -> Option<PathBuf> {
        self.last.get(key).filter(|p| p.is_dir()).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    struct Temp(PathBuf);
    impl Temp {
        fn new(tag: &str) -> Temp {
            let p = std::env::temp_dir().join(format!("os-picker-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Temp(std::fs::canonicalize(&p).unwrap())
        }
        fn file(&self, name: &str, bytes: usize) -> PathBuf {
            let p = self.0.join(name);
            std::fs::write(&p, vec![b'x'; bytes]).unwrap();
            p
        }
        fn dir(&self, name: &str) -> PathBuf {
            let p = self.0.join(name);
            std::fs::create_dir_all(&p).unwrap();
            p
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn entry(name: &str, dir: bool, size: u64, age_s: u64) -> Entry {
        Entry {
            name: name.into(),
            path: PathBuf::from("/x").join(name),
            is_dir: dir,
            is_link: false,
            size,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - age_s)),
            kind: fsops::kind_of(name, dir, 0o644),
            hidden: name.starts_with('.'),
            items: None,
            note: None,
            trash_id: None,
        }
    }

    fn sample() -> Vec<Entry> {
        vec![
            entry("b.mp4", false, 300, 10),
            entry("a.mkv", false, 900, 30),
            entry("notes.txt", false, 10, 5),
            entry("Clips", true, 0, 50),
            entry(".hidden.mp4", false, 1, 1),
            entry(".config", true, 0, 1),
            entry("model-q4.GGUF", false, 5000, 2),
            entry("clip10.webm", false, 20, 40),
            entry("clip2.webm", false, 20, 40),
        ]
    }

    fn browser(mode: Mode, filters: Vec<Filter>) -> Browser {
        let mut b = Browser::new(mode, PathBuf::from("/x"), filters);
        b.set_entries(PathBuf::from("/x"), sample(), None);
        b
    }

    fn names(b: &Browser) -> Vec<&str> {
        b.visible.iter().map(|&i| b.entries[i].name.as_str()).collect()
    }

    #[test]
    fn filters_by_extension_and_type() {
        let v = Filter::videos();
        assert!(v.matches("a.MKV") && v.matches("x.webm") && v.matches("y.mov"));
        assert!(!v.matches("notes.txt") && !v.matches("mkv"));
        let g = Filter::gguf();
        assert!(g.matches("Qwen3-8B-Q4_K_M.gguf") && g.matches("M.GGUF"));
        assert!(!g.matches("gguf") && !g.matches("x.gguf.part"));
        // A family by MIME type alone.
        let by_type = Filter::new("Pictures", &[], &["image/*"]);
        assert!(by_type.matches("a.png") && !by_type.matches("a.mp4"));
        let exact = Filter::new("PDF", &[], &["application/pdf"]);
        assert!(exact.matches("x.pdf") && !exact.matches("x.png"));
        assert!(Filter::new("x", &["*.Tar.GZ", ".md"], &[]).matches("a.tar.gz"));
        assert!(Filter::all().matches("anything"));
        // "All files" is always offered, once.
        assert_eq!(with_all(vec![Filter::videos()]).len(), 2);
        assert_eq!(with_all(vec![Filter::all()]).len(), 1);
        assert_eq!(with_all(vec![]).len(), 1);
    }

    #[test]
    fn listing_hides_dotfiles_and_other_kinds() {
        let mut b = browser(Mode::OpenMany, vec![Filter::videos()]);
        assert_eq!(names(&b), ["Clips", "a.mkv", "b.mp4", "clip2.webm", "clip10.webm"]);
        b.toggle_hidden();
        assert_eq!(names(&b), [".config", "Clips", ".hidden.mp4", "a.mkv", "b.mp4", "clip2.webm", "clip10.webm"]);
        b.toggle_hidden();
        b.set_filter(1);
        assert_eq!(b.current_filter().name, Filter::all().name);
        assert_eq!(names(&b), ["Clips", "a.mkv", "b.mp4", "clip2.webm", "clip10.webm", "model-q4.GGUF", "notes.txt"]);
        let f = browser(Mode::Folder, vec![]);
        assert_eq!(names(&f), ["Clips"]);
        let g = browser(Mode::Open, vec![Filter::gguf()]);
        assert_eq!(names(&g), ["Clips", "model-q4.GGUF"]);
    }

    #[test]
    fn sorting_keeps_folders_first_and_flips() {
        let mut b = browser(Mode::Open, vec![Filter::all()]);
        b.set_sort(SortKey::Size);
        assert_eq!(names(&b), ["Clips", "notes.txt", "clip2.webm", "clip10.webm", "b.mp4", "a.mkv", "model-q4.GGUF"]);
        b.set_sort(SortKey::Size);
        assert!(b.desc);
        assert_eq!(names(&b), ["Clips", "model-q4.GGUF", "a.mkv", "b.mp4", "clip10.webm", "clip2.webm", "notes.txt"]);
        b.set_sort(SortKey::Modified);
        assert!(!b.desc);
        assert_eq!(names(&b)[0], "Clips");
        assert_eq!(names(&b)[1], "clip2.webm");
        assert_eq!(*names(&b).last().unwrap(), "model-q4.GGUF");
        // The cursor follows its entry through a sort.
        b.set_sort(SortKey::Name);
        b.set_cursor(2, false, false);
        let at = b.cursor_entry().unwrap().name.clone();
        b.set_sort(SortKey::Size);
        assert_eq!(b.cursor_entry().unwrap().name, at);
    }

    #[test]
    fn keyboard_moves_opens_and_picks() {
        let mut b = browser(Mode::Open, vec![Filter::videos()]);
        assert_eq!(b.key("down", false, false, false, None), Act::Redraw);
        assert_eq!(b.cursor_entry().unwrap().name, "Clips");
        assert_eq!(b.key("enter", false, false, false, None), Act::Enter(PathBuf::from("/x/Clips")));
        b.key("down", false, false, false, None);
        assert_eq!(b.key("enter", false, false, false, None), Act::Pick(vec![PathBuf::from("/x/a.mkv")]));
        b.key("end", false, false, false, None);
        assert_eq!(b.cursor_entry().unwrap().name, "clip10.webm");
        b.key("pageup", false, false, false, None);
        assert_eq!(b.cursor, Some(0));
        // Up from nothing lands on the last row.
        b.cursor = None;
        b.key("up", false, false, false, None);
        assert_eq!(b.cursor, Some(4));
        assert_eq!(b.key("backspace", false, false, false, None), Act::Up);
        assert_eq!(b.key("up", false, true, false, None), Act::Up);
        assert_eq!(b.key("escape", false, false, false, None), Act::Cancel);
        assert_eq!(b.key("l", true, false, false, Some("l")), Act::EditPath);
        assert_eq!(b.key("h", true, false, false, Some("h")), Act::Redraw);
        assert!(b.show_hidden);
        // Shift does not extend when one file is asked for.
        b.set_cursor(1, false, false);
        b.key("down", false, false, true, None);
        assert_eq!(b.selected.len(), 1);
        assert_eq!(b.key("a", true, false, false, Some("a")), Act::None);
    }

    #[test]
    fn typing_filters_names() {
        let mut b = browser(Mode::Open, vec![Filter::videos()]);
        b.key("c", false, false, false, Some("c"));
        b.key("l", false, false, false, Some("l"));
        assert_eq!(b.typed, "cl");
        assert_eq!(names(&b), ["Clips", "clip2.webm", "clip10.webm"]);
        assert_eq!(b.cursor, Some(0));
        b.key("i", false, false, false, Some("I"));
        b.key("p", false, false, false, Some("p"));
        b.key("1", false, false, false, Some("1"));
        assert_eq!(names(&b), ["clip10.webm"]);
        assert_eq!(b.key("enter", false, false, false, None), Act::Pick(vec![PathBuf::from("/x/clip10.webm")]));
        assert_eq!(b.key("backspace", false, false, false, None), Act::Redraw);
        assert_eq!(b.typed, "clIp", "kept as typed, matched without case");
        assert_eq!(b.key("escape", false, false, false, None), Act::Redraw);
        assert!(b.typed.is_empty());
        assert_eq!(names(&b).len(), 5);
        // Control text and Ctrl keys never type.
        assert_eq!(b.key("x", true, false, false, Some("x")), Act::None);
        assert_eq!(b.key("tab", false, false, false, Some("\t")), Act::None);
        // Nothing matches: no cursor, Enter picks nothing.
        for c in ["z", "z"] {
            b.key(c, false, false, false, Some(c));
        }
        assert!(b.visible.is_empty() && b.cursor.is_none());
        assert_eq!(b.key("enter", false, false, false, None), Act::None);
    }

    #[test]
    fn many_files_select_with_ctrl_and_shift() {
        let mut b = browser(Mode::OpenMany, vec![Filter::videos()]);
        // Clips, a.mkv, b.mp4, clip2.webm, clip10.webm
        b.click(1, false, false, 1);
        b.click(3, false, true, 1);
        assert_eq!(b.picked_files(), [PathBuf::from("/x/a.mkv"), PathBuf::from("/x/b.mp4"), PathBuf::from("/x/clip2.webm")]);
        b.click(2, true, false, 1);
        assert_eq!(b.picked_files(), [PathBuf::from("/x/a.mkv"), PathBuf::from("/x/clip2.webm")]);
        // Enter on a selected file picks the whole selection, in the listed order.
        b.cursor = Some(3);
        assert_eq!(b.key("enter", false, false, false, None), Act::Pick(vec![PathBuf::from("/x/a.mkv"), PathBuf::from("/x/clip2.webm")]));
        // Shift+Down grows it from the anchor.
        b.click(1, false, false, 1);
        b.key("down", false, false, true, None);
        b.key("down", false, false, true, None);
        assert_eq!(b.picked_files().len(), 3);
        // Ctrl+A takes every file, never a folder.
        assert_eq!(b.key("a", true, false, false, Some("a")), Act::Redraw);
        assert_eq!(b.picked_files().len(), 4);
        assert!(!b.selected.contains(Path::new("/x/Clips")));
        assert_eq!(b.choose(), Act::Pick(b.picked_files()));
        // Ctrl+Space flips the cursor's row.
        b.cursor = Some(4);
        b.key("space", true, false, false, Some(" "));
        assert_eq!(b.picked_files().len(), 3);
        // A double click on a folder opens it.
        assert_eq!(b.click(0, false, false, 2), Act::Enter(PathBuf::from("/x/Clips")));
        assert_eq!(b.click(2, false, false, 2), Act::Pick(vec![PathBuf::from("/x/b.mp4")]));
    }

    #[test]
    fn folder_mode_chooses_the_selected_or_current_folder() {
        let mut b = browser(Mode::Folder, vec![]);
        assert_eq!(b.key("enter", true, false, false, None), Act::Pick(vec![PathBuf::from("/x")]));
        assert_eq!(b.key("enter", false, false, false, None), Act::Pick(vec![PathBuf::from("/x")]), "no cursor: this folder");
        b.click(0, false, false, 1);
        assert_eq!(b.chosen_folder().unwrap().name, "Clips");
        assert_eq!(b.choose(), Act::Pick(vec![PathBuf::from("/x/Clips")]));
        assert_eq!(b.key("enter", false, false, false, None), Act::Enter(PathBuf::from("/x/Clips")));
    }

    #[test]
    fn going_up_puts_the_cursor_on_the_folder_we_left() {
        let mut b = Browser::new(Mode::Open, PathBuf::from("/x/Clips"), vec![]);
        b.set_entries(PathBuf::from("/x"), sample(), Some(PathBuf::from("/x/Clips")));
        assert_eq!(b.cursor_entry().unwrap().name, "Clips");
        assert!(b.selected.contains(Path::new("/x/Clips")));
        b.set_entries(PathBuf::from("/x"), sample(), Some(PathBuf::from("/x/gone")));
        assert_eq!(b.cursor, None);
    }

    #[test]
    fn a_big_folder_stays_quick() {
        let many: Vec<Entry> = (0..50_000).map(|i| entry(&format!("clip{i}.mp4"), i % 50 == 0, i as u64, i as u64 % 999)).collect();
        let t = std::time::Instant::now();
        let mut b = Browser::new(Mode::OpenMany, PathBuf::from("/x"), vec![Filter::videos()]);
        b.set_entries(PathBuf::from("/x"), many, None);
        assert_eq!(b.visible.len(), 50_000);
        for c in ["1", "2", "3"] {
            b.key(c, false, false, false, Some(c));
        }
        b.key("a", true, false, false, Some("a"));
        b.set_sort(SortKey::Size);
        assert!(!b.visible.is_empty() && b.picked_files().len() > 1);
        assert!(t.elapsed().as_millis() < 4000, "{:?}", t.elapsed());
    }

    #[test]
    fn save_mode_names_and_tab() {
        let mut b = browser(Mode::Save, vec![]);
        assert_eq!(b.key("tab", false, false, false, None), Act::FocusName);
        let i = b.visible.iter().position(|&i| b.entries[i].name == "notes.txt").unwrap();
        b.set_cursor(i, false, false);
        assert_eq!(b.key("enter", false, false, false, None), Act::Save("notes.txt".into()));
    }

    #[test]
    fn completes_paths() {
        let tmp = Temp::new("complete");
        tmp.dir("Videos");
        tmp.dir("Video edits");
        tmp.dir(".secret");
        tmp.dir("Music");
        tmp.file("Vacation.mkv", 1);
        let base = tmp.0.display().to_string();
        assert_eq!(complete(&format!("{base}/Vi"), &tmp.0, false), Some(format!("{base}/Video")));
        assert_eq!(complete(&format!("{base}/Videos"), &tmp.0, false), Some(format!("{base}/Videos/")));
        assert_eq!(complete(&format!("{base}/Va"), &tmp.0, false), Some(format!("{base}/Vacation.mkv")));
        assert_eq!(complete(&format!("{base}/Va"), &tmp.0, true), None, "folders only");
        assert_eq!(complete(&format!("{base}/V"), &tmp.0, true), Some(format!("{base}/Video")));
        assert_eq!(complete(&format!("{base}/"), &tmp.0, true), None, "two names share nothing");
        assert_eq!(complete(&format!("{base}/.s"), &tmp.0, true), Some(format!("{base}/.secret/")));
        // Relative to the folder shown.
        assert_eq!(complete("Vid", &tmp.0, false), Some("Video".into()));
        assert_eq!(complete("~", &tmp.0, false), Some("~/".into()));
        assert_eq!(complete(&format!("{base}/none/x"), &tmp.0, false), None);
    }

    #[test]
    fn path_field_opens_folders_and_picks_files() {
        let tmp = Temp::new("submit");
        let clips = tmp.dir("clips");
        let video = tmp.file("clips/a.mp4", 1);
        let text = tmp.file("notes.txt", 1);
        let b = Browser::new(Mode::Open, tmp.0.clone(), vec![Filter::videos()]);
        assert_eq!(b.path_submit("clips"), Ok(Act::Enter(clips.clone())));
        assert_eq!(b.path_submit(&video.display().to_string()), Ok(Act::Pick(vec![video.clone()])));
        assert_eq!(b.path_submit(&text.display().to_string()), Err("not_matching"));
        assert_eq!(b.path_submit("nope/x"), Err("no_folder"));
        let f = Browser::new(Mode::Folder, tmp.0.clone(), vec![]);
        assert_eq!(f.path_submit(&video.display().to_string()), Err("no_folder"));
        let s = Browser::new(Mode::Save, tmp.0.clone(), vec![]);
        assert_eq!(s.path_submit("clips/new.mp4"), Ok(Act::Name(clips, "new.mp4".into())));
    }

    #[test]
    fn saving_asks_before_replacing() {
        let tmp = Temp::new("save");
        let old = tmp.file("cut.mp4", 3);
        let sub = tmp.dir("renders");
        let mp4 = Filter::new("MP4", &["mp4"], &[]);
        assert_eq!(save_check(&tmp.0, "  ", &mp4), SaveCheck::Empty);
        assert_eq!(save_check(&tmp.0, "..", &mp4), SaveCheck::Invalid);
        assert_eq!(save_check(&tmp.0, "renders", &mp4), SaveCheck::Folder(sub.clone()));
        assert_eq!(save_check(&tmp.0, "cut", &mp4), SaveCheck::Exists(old.clone()), "the filter's extension is added");
        assert_eq!(save_check(&tmp.0, "new.mkv", &mp4), SaveCheck::New(tmp.0.join("new.mkv")));
        assert_eq!(save_check(&tmp.0, "renders/a", &mp4), SaveCheck::New(sub.join("a.mp4")));
        assert_eq!(save_check(&tmp.0, "missing/a", &mp4), SaveCheck::Invalid);

        let mut confirm = None;
        assert_eq!(save_step(&mut confirm, save_check(&tmp.0, "cut.mp4", &mp4)), SaveStep::Ask(old.clone()));
        assert_eq!(confirm, Some(old.clone()));
        // The same name again replaces it.
        assert_eq!(save_step(&mut confirm, save_check(&tmp.0, "cut.mp4", &mp4)), SaveStep::Pick(old.clone()));
        assert_eq!(confirm, None);
        // Asked, then a different answer: the question is dropped, and the old name asks again.
        save_step(&mut confirm, save_check(&tmp.0, "cut.mp4", &mp4));
        assert_eq!(save_step(&mut confirm, save_check(&tmp.0, "other.mp4", &mp4)), SaveStep::Pick(tmp.0.join("other.mp4")));
        assert_eq!(save_step(&mut confirm, save_check(&tmp.0, "cut.mp4", &mp4)), SaveStep::Ask(old));
        assert_eq!(save_step(&mut confirm, SaveCheck::Invalid), SaveStep::Error("bad_name"));
        assert_eq!(confirm, None);
        assert_eq!(save_step(&mut confirm, SaveCheck::Folder(sub.clone())), SaveStep::Enter(sub));
    }

    #[test]
    fn remembers_the_last_folder_per_purpose() {
        let tmp = Temp::new("memory");
        let a = tmp.dir("a");
        let b = tmp.dir("b");
        let file = tmp.0.join("state/picker.json");
        let mut m = Memory::load(&file);
        assert_eq!(m, Memory::default());
        m.remember("video", &a);
        m.remember("gguf", &b);
        m.remember("video", &b);
        m.save(&file).unwrap();
        let back = Memory::load(&file);
        assert_eq!(back.start("video"), Some(b.clone()));
        assert_eq!(back.start("gguf"), Some(b.clone()));
        assert_eq!(back.start("other"), None);
        assert_eq!(back.recent, [b.clone(), a.clone()], "newest first, no repeats");
        for i in 0..8 {
            m.remember("x", &tmp.dir(&format!("d{i}")));
        }
        assert_eq!(m.recent.len(), RECENT);
        // A folder that is gone is not opened.
        std::fs::remove_dir_all(&a).unwrap();
        let mut gone = Memory::default();
        gone.remember("k", &a);
        assert_eq!(gone.start("k"), None);
        // A broken file is an empty memory.
        std::fs::write(&file, "{not json").unwrap();
        assert_eq!(Memory::load(&file), Memory::default());
    }
}
