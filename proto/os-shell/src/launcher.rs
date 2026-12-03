//! The launcher: the Island's top segment for starting apps (the catalog key, Super+Space via
//! `os-ctl launcher`). It lists the installed .desktop applications (~/.local/share, /usr/local/share
//! and /usr/share, in that priority; NoDisplay and Hidden respected; Name[tr] in Turkish), with icons
//! from the OS-Mono theme only (a dot when an app has none there), recent apps first. Typing filters
//! (fuzzy), Up/Down move, Enter starts, Esc closes. The last row always asks the agent instead.
//!
//! Parsing runs on a worker thread at start and again when the launcher opens and an application or
//! icon folder changed (mtime); the UI thread only reads the parsed list.
use crate::fx::Fx;
use crate::i18n::{self, Upper};
use crate::island::{slab_el, Slab, Target};
use crate::{apps, home_dir, style, Shell};
use gpui::{div, img, prelude::*, px, AnyElement, Context, MouseButton, StyledImage};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

const ICON_THEME: &str = "/usr/share/icons/OS-Mono";
/// App rows shown at most (the "ask the agent" row comes after them).
const ROWS: usize = 7;
const ROW_H: f32 = 40.0;
const HEAD_H: f32 = 44.0;
const PAD: f32 = 6.0;
/// Recent apps remembered.
const RECENT: usize = 24;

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
    pub query: String,
    pub sel: usize,
    pub slab: Slab,
    shared: Arc<Mutex<Shared>>,
    busy: Arc<AtomicBool>,
}

fn app_dirs() -> Vec<PathBuf> {
    vec![home_dir().join(".local/share/applications"), PathBuf::from("/usr/local/share/applications"), PathBuf::from("/usr/share/applications")]
}

fn recent_file() -> PathBuf {
    crate::session_file().with_file_name("launcher-recent")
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
        let l = Self { open: false, query: String::new(), sel: 0, slab: Slab::new(), shared: Arc::default(), busy: Arc::default() };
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

    /// The rows for the current query: best matches (recent apps first when the query is empty).
    pub fn results(&self) -> Vec<Arc<Entry>> {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        rank(&s.entries, &s.recent, &i18n::lower(self.query.trim()))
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
    scored.into_iter().take(ROWS).map(|(_, e)| e.clone()).collect()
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
fn subsequence(q: &str, text: &str) -> Option<usize> {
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
fn icon_index(theme: &Path) -> HashMap<String, PathBuf> {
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
    Some(Entry {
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
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

impl Shell {
    pub(crate) fn toggle_launcher(&mut self) {
        if self.island.launcher.open {
            self.close_launcher();
        } else {
            self.open_launcher();
        }
    }

    /// Opens the launcher with an empty query; the keyboard goes to it (the composer closes).
    pub(crate) fn open_launcher(&mut self) {
        let l = &mut self.island.launcher;
        l.refresh();
        l.open = true;
        l.query.clear();
        l.sel = 0;
        self.close_input();
        self.settings_open = false;
        self.desk.menu = None;
        self.desk.focus_input = Some(false);
        self.fx(Fx::MenuOpen, None);
    }

    pub(crate) fn close_launcher(&mut self) {
        self.island.launcher.open = false;
    }

    /// Keys while the launcher is open (it takes every key).
    pub(crate) fn launcher_key(&mut self, key: &str, typed: Option<&str>) {
        let rows = self.island.launcher.results().len() + 1;
        let sel = self.island.launcher.sel.min(rows - 1);
        let l = &mut self.island.launcher;
        match key {
            "escape" => self.close_launcher(),
            "enter" => self.activate_launcher(sel),
            "up" => l.sel = (sel + rows - 1) % rows,
            "down" | "tab" => l.sel = (sel + 1) % rows,
            "backspace" => {
                l.query.pop();
                l.sel = 0;
            }
            _ => {
                if let Some(ch) = typed {
                    l.query.push_str(ch);
                    l.sel = 0;
                    self.fx(if ch == " " { Fx::KeySpace } else { Fx::Key }, None);
                }
            }
        }
    }

    /// Starts the app in row `i`, or (the last row) hands the query to the agent.
    fn activate_launcher(&mut self, i: usize) {
        let results = self.island.launcher.results();
        let query = self.island.launcher.query.trim().to_string();
        self.close_launcher();
        self.fx(Fx::MenuSelect, None);
        match results.get(i) {
            Some(e) => {
                let cmd = if e.terminal { format!("os-term -e {}", quote(&e.exec)) } else { e.exec.clone() };
                apps::spawn(&cmd);
                self.island.launcher.remember(&e.id);
                self.show_caption(&e.name.upper(), i18n::t("opening"), false, 1.5);
            }
            None if query.is_empty() => self.open_input(),
            None => self.user_prompt(query),
        }
    }

    /// The launcher's size in the Island.
    pub(crate) fn launcher_target(&self, vw: f32) -> Target {
        let rows = self.island.launcher.results().len() + 1;
        Target::new((vw - 120.0).min(520.0), PAD * 2.0 + HEAD_H + rows as f32 * ROW_H, style::RADIUS_PANEL)
    }

    /// The launcher's content: the query line, the app rows and the "ask the agent" row, with the
    /// shared slab on the selected row.
    pub(crate) fn render_launcher(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let results = self.island.launcher.results();
        let rows = results.len() + 1;
        let l = &mut self.island.launcher;
        l.sel = l.sel.min(rows - 1);
        let sel = l.sel;
        if l.slab.to(Some(sel), PAD + HEAD_H + sel as f32 * ROW_H) {
            self.island.wake();
        }
        let l = &self.island.launcher;
        let slab_y = l.slab.y();
        let query = l.query.clone();
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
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
                    .child(mono(11.0, style::muted(), i18n::t("launcher_placeholder").to_string()))
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .child(div().truncate().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(query.clone()))
                    .child(div().flex_none().w(px(2.0)).h(px(16.0)).bg(style::text()))
            })
            .child(mono(10.0, style::faint(), i18n::t("esc_close").to_string()));
        let row = |i: usize| {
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
        };
        let mut list = div().relative().flex().flex_col();
        for (i, e) in results.iter().enumerate() {
            let dot = || div().size(px(5.0)).rounded_full().bg(style::muted()).into_any_element();
            let icon = div().flex_none().size(px(22.0)).flex().items_center().justify_center().child(match &e.icon {
                Some(path) => img(path.clone()).size(px(22.0)).with_fallback(dot).into_any_element(),
                None => dot(),
            });
            list = list.child(
                row(i)
                    .child(icon)
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(e.name.clone()))
                    .child(div().flex_none().max_w(px(180.0)).truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::faint()).child(e.generic.clone())),
            );
        }
        let ask = if query.trim().is_empty() { i18n::t("launcher_ask_empty").to_string() } else { i18n::tf("launcher_ask", query.trim()) };
        list = list.child(
            row(results.len())
                .child(div().flex_none().size(px(22.0)).flex().items_center().justify_center().child(div().size(px(7.0)).rounded_full().border_1().border_color(style::text())))
                .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::muted()).child(ask))
                .child(mono(10.0, style::faint(), "↵".into())),
        );
        div()
            .size_full()
            .relative()
            .p(px(PAD))
            .child(slab_el(PAD, PAD, slab_y, ROW_H, false))
            .child(head)
            .child(list)
            .into_any_element()
    }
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
}
