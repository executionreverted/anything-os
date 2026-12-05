//! Actions, context menus (pointer and keyboard), the confirm and conflict dialogs, and the
//! prompts that hand the selection to the OS agent. Menus grow from the pointer (POP) and share
//! one highlight slab that slides between rows (SLAB); dialogs pop over a scrim.
use crate::fsops::{self, Entry, SortKey};
use crate::i18n::{t, tf, Sentence};
use crate::places::Location;
use crate::ui::label;
use crate::{apps, archive, jobs, program, Edit, Files};
use gpui::{div, prelude::*, px, AnyElement, ClipboardItem, Context, MouseButton, SharedString, Window};
use os_ui::icons::{icon, Icon};
use os_ui::motion::{Animated, Preset, Spring};
use os_ui::style;
use std::path::PathBuf;

pub const MENU_W: f32 = 264.0;
const ITEM_H: f32 = 30.0;
const HEAD_H: f32 = 28.0;
const SEP_H: f32 = 9.0;

#[derive(Clone)]
pub enum Act {
    Open,
    /// A script's own "Open": its editor, never the run flow.
    OpenFile(PathBuf),
    /// Runs a program (None: in a window or the terminal, as the program is).
    Run(PathBuf, Option<program::How>),
    ExtractHere(PathBuf),
    Compress,
    OpenWith,
    Launch(apps::App, Vec<PathBuf>),
    Edit(Tool, PathBuf),
    Reveal(PathBuf),
    Terminal(PathBuf),
    CopyPath,
    Rename,
    NewFolder,
    NewFile,
    Copy,
    Cut,
    Paste,
    Trash,
    DeleteForever,
    Restore,
    EmptyTrash,
    Attach,
    Ask,
    Summarize,
    Organize,
    AiRename,
    Undo,
    Mount(String),
    Sort(SortKey),
    ToggleHidden,
    SelectAll,
    // Header keys that a small window folds into its More menu.
    Navigate(Location),
    Back,
    Forward,
    Up,
    Search,
    ToggleView,
    TogglePanel,
    SortMenu,
    AgentMenu,
}

/// An editor the menu opens a picture or a video in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// os-cut, the video editor (Cutter).
    Cutter,
    /// os-snap, the annotation editor (saves `<name>_edited.png` beside the original).
    Snap,
    Gimp,
}

impl Tool {
    pub fn program(self) -> &'static str {
        match self {
            Tool::Cutter => "os-cut",
            Tool::Snap => "os-snap",
            Tool::Gimp => "gimp",
        }
    }

    fn row(self) -> (Icon, &'static str) {
        match self {
            Tool::Cutter => (Icon::Cut, "m_edit_video"),
            Tool::Snap => (Icon::Pen, "m_edit_picture"),
            Tool::Gimp => (Icon::Palette, "m_open_gimp"),
        }
    }
}

/// The editors offered for a single file: videos open in Cutter; pictures in os-snap (the formats
/// it decodes) and, when it is installed, in GIMP.
pub fn editors(name: &str, kind: fsops::Kind, gimp: bool) -> Vec<Tool> {
    match kind {
        fsops::Kind::Video => vec![Tool::Cutter],
        fsops::Kind::Image => {
            let mut v = Vec::new();
            if matches!(fsops::ext_of(name).as_str(), "png" | "jpg" | "jpeg" | "webp") {
                v.push(Tool::Snap);
            }
            if gimp {
                v.push(Tool::Gimp);
            }
            v
        }
        _ => Vec::new(),
    }
}

pub enum Text {
    Key(&'static str),
    Raw(String),
}

pub struct MenuItem {
    pub icon: Icon,
    pub text: Text,
    /// Shortcut shown at the right edge.
    pub hint: Option<&'static str>,
    /// None draws a separator.
    pub act: Option<Act>,
    pub danger: bool,
    pub checked: bool,
}

pub struct Menu {
    pub x: f32,
    pub y: f32,
    pub title: String,
    pub items: Vec<MenuItem>,
    /// Highlighted row (an index into `items`).
    pub hl: Option<usize>,
    pop: Spring,
    slab: Spring,
}

impl Menu {
    fn new(x: f32, y: f32, title: String, items: Vec<MenuItem>) -> Menu {
        Menu { x, y, title, items, hl: None, pop: Spring::ratio(Preset::Pop, 0.0), slab: Spring::px(Preset::Slab, 0.0) }
            .opened()
    }

    fn opened(mut self) -> Menu {
        self.pop.to(1.0);
        self
    }

    pub fn settle(&mut self) {
        self.pop.settle();
        self.slab.settle();
    }

    pub fn step(&mut self, dt: f32, reduce: bool) -> bool {
        let a = self.pop.step(dt, reduce);
        let b = self.slab.step(dt, reduce);
        a || b
    }

    fn row_y(&self, i: usize) -> f32 {
        self.items[..i].iter().map(|it| if it.act.is_some() { ITEM_H } else { SEP_H }).sum()
    }

    /// Highlights row `i`: the slab slides there (it appears in place the first time).
    fn highlight(&mut self, i: usize) {
        let y = self.row_y(i);
        if self.hl.is_none() {
            self.slab.snap(y);
        } else {
            self.slab.to(y);
        }
        self.hl = Some(i);
    }

    fn step_hl(&mut self, delta: isize) {
        let rows: Vec<usize> = self.items.iter().enumerate().filter(|(_, it)| it.act.is_some()).map(|(i, _)| i).collect();
        if rows.is_empty() {
            return;
        }
        let pos = self.hl.and_then(|h| rows.iter().position(|&r| r == h));
        let next = match pos {
            None if delta > 0 => 0,
            None => rows.len() - 1,
            Some(p) => (p as isize + delta).rem_euclid(rows.len() as isize) as usize,
        };
        self.highlight(rows[next]);
    }
}

fn item(icon: Icon, key: &'static str, hint: Option<&'static str>, act: Act) -> MenuItem {
    MenuItem { icon, text: Text::Key(key), hint, act: Some(act), danger: false, checked: false }
}

fn sep() -> MenuItem {
    MenuItem { icon: Icon::Minus, text: Text::Raw(String::new()), hint: None, act: None, danger: false, checked: false }
}

pub enum Confirm {
    DeleteForever(Vec<PathBuf>),
    EmptyTrash,
    /// A program without its executable bit: made executable, then run.
    Run(PathBuf, Option<program::How>),
}

impl Confirm {
    /// The confirm key's glyph and word (drawn red: the one dangerous word of the dialog).
    pub fn key(&self) -> (Icon, &'static str) {
        match self {
            Confirm::DeleteForever(_) | Confirm::EmptyTrash => (Icon::Trash, "delete"),
            Confirm::Run(..) => (Icon::Play, "m_run"),
        }
    }
}

pub enum DialogKind {
    Confirm { title: &'static str, body: String, act: Confirm },
    Conflict { kind: jobs::Kind, sources: Vec<PathBuf>, dest: PathBuf, names: Vec<String> },
}

pub struct Dialog {
    pub kind: DialogKind,
    pub pop: Spring,
}

impl Dialog {
    fn new(kind: DialogKind) -> Dialog {
        let mut pop = Spring::ratio(Preset::Pop, 0.0);
        pop.to(1.0);
        Dialog { kind, pop }
    }

    pub fn conflict(kind: jobs::Kind, sources: Vec<PathBuf>, dest: PathBuf, names: Vec<String>) -> Dialog {
        Dialog::new(DialogKind::Conflict { kind, sources, dest, names })
    }

    pub fn delete_forever(targets: &[Entry]) -> Dialog {
        let body = match targets {
            [one] => one.name.clone(),
            many => tf("n_items", many.len()),
        };
        // Items in the trash are deleted from there.
        let paths = targets
            .iter()
            .map(|e| match &e.trash_id {
                Some(id) => crate::trash::home_trash().join("files").join(id),
                None => e.path.clone(),
            })
            .collect();
        Dialog::new(DialogKind::Confirm { title: "confirm_delete", body, act: Confirm::DeleteForever(paths) })
    }

    pub fn empty_trash() -> Dialog {
        Dialog::new(DialogKind::Confirm { title: "confirm_empty", body: t("cant_undo").into(), act: Confirm::EmptyTrash })
    }

    /// The one confirm before a program without its executable bit runs.
    pub fn run_program(path: PathBuf, how: Option<program::How>) -> Dialog {
        let body = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Dialog::new(DialogKind::Confirm { title: "confirm_run", body, act: Confirm::Run(path, how) })
    }
}

/// `"a", "b"` for a prompt line.
fn quoted(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join(", ")
}

pub fn ask_prompt(paths: &[PathBuf], question: &str) -> String {
    format!("About {}: {question}", quoted(paths))
}

fn summarize_prompt(paths: &[PathBuf]) -> String {
    format!("Summarize {} for me: read them and reply with a short summary of each.", quoted(paths))
}

fn organize_prompt(dir: &std::path::Path) -> String {
    format!(
        "Look at the folder \"{}\" and propose a plan to organize it (new folders, moves, renames), one line per change with the reason. Do not move, rename or delete anything until I confirm the plan.",
        dir.display()
    )
}

fn rename_prompt(paths: &[PathBuf]) -> String {
    format!(
        "Suggest clearer names for {}, based on their contents. Show a preview of old -> new names, and rename nothing until I confirm.",
        quoted(paths)
    )
}

impl Files {
    /// The menu for the item under the pointer (Some) or for the shown folder (None).
    pub fn open_menu(&mut self, target: Option<Entry>, x: f32, y: f32) {
        self.edit = None;
        let mut items = Vec::new();
        let trash = self.loc == Location::Trash;
        let title;
        match target {
            Some(e) if trash => {
                title = e.name.clone();
                items.push(item(Icon::Restore, "m_restore", None, Act::Restore));
                items.push(sep());
                items.push(MenuItem { danger: true, ..item(Icon::Trash, "m_delete_forever", Some("DEL"), Act::DeleteForever) });
            }
            Some(e) => {
                let n = self.targets().len();
                title = if n > 1 { tf("n_items", n) } else { e.name.clone() };
                // A program runs (in a window or the terminal, as it is) or runs in the terminal; a
                // script opens in its editor. An archive extracts beside itself.
                let prog = if !e.is_dir && n == 1 { program::inspect(&e.path) } else { None };
                match prog {
                    Some(program::Program::Script) => {
                        items.push(item(Icon::ExternalLink, "m_open", Some("ENTER"), Act::OpenFile(e.path.clone())));
                        items.push(item(Icon::Terminal, "m_run_terminal", None, Act::Run(e.path.clone(), Some(program::How::Terminal))));
                    }
                    Some(_) => {
                        items.push(item(Icon::Play, "m_run", Some("ENTER"), Act::Run(e.path.clone(), None)));
                        items.push(item(Icon::Terminal, "m_run_terminal", None, Act::Run(e.path.clone(), Some(program::How::Terminal))));
                    }
                    None => items.push(item(Icon::ExternalLink, "m_open", Some("ENTER"), Act::Open)),
                }
                if !e.is_dir && n == 1 && archive::detect(&e.path).is_some() {
                    items.push(item(Icon::FolderOpen, "m_extract_here", None, Act::ExtractHere(e.path.clone())));
                }
                if !e.is_dir && n == 1 {
                    items.push(item(Icon::AppWindow, "m_open_with", None, Act::OpenWith));
                    for tool in editors(&e.name, e.kind, fsops::have("gimp")) {
                        let (ic, key) = tool.row();
                        items.push(item(ic, key, None, Act::Edit(tool, e.path.clone())));
                    }
                }
                if e.note.is_some() {
                    items.push(item(Icon::FolderOpen, "m_reveal", None, Act::Reveal(e.path.clone())));
                }
                let term_dir = if e.is_dir { e.path.clone() } else { e.path.parent().map(PathBuf::from).unwrap_or_default() };
                items.push(item(Icon::Terminal, "m_terminal", None, Act::Terminal(term_dir)));
                items.push(sep());
                items.push(item(Icon::Copy, "m_copy", Some("CTRL C"), Act::Copy));
                items.push(item(Icon::Cut, "m_cut", Some("CTRL X"), Act::Cut));
                items.push(item(Icon::Link, "m_copy_path", Some("CTRL ⇧ C"), Act::CopyPath));
                if n == 1 {
                    items.push(item(Icon::Rename, "m_rename", Some("F2"), Act::Rename));
                }
                items.push(item(Icon::FileArchive, "m_compress", None, Act::Compress));
                items.push(sep());
                items.push(item(Icon::Paperclip, "m_attach", None, Act::Attach));
                items.push(item(Icon::Ask, "m_ask", None, Act::Ask));
                items.push(item(Icon::ScrollText, "m_summarize", None, Act::Summarize));
                items.push(item(Icon::Wand, "m_ai_rename", None, Act::AiRename));
                items.push(sep());
                items.push(MenuItem { danger: true, ..item(Icon::Trash, "m_trash", Some("DEL"), Act::Trash) });
            }
            None => {
                title = match &self.loc {
                    Location::Dir(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into()),
                    Location::Recent => t("recent").into(),
                    Location::Trash => t("trash").into(),
                };
                if trash {
                    items.push(MenuItem { danger: true, ..item(Icon::Trash, "m_empty_trash", None, Act::EmptyTrash) });
                } else if let Some(dir) = self.cwd().map(PathBuf::from) {
                    items.push(item(Icon::FolderPlus, "m_new_folder", Some("CTRL ⇧ N"), Act::NewFolder));
                    items.push(item(Icon::FilePlus, "m_new_file", Some("CTRL ALT N"), Act::NewFile));
                    if self.clip.is_some() {
                        items.push(item(Icon::Paste, "m_paste", Some("CTRL V"), Act::Paste));
                    }
                    items.push(item(Icon::Terminal, "m_terminal", None, Act::Terminal(dir)));
                    items.push(item(Icon::Link, "m_copy_path", None, Act::CopyPath));
                    items.push(sep());
                    items.push(item(Icon::Paperclip, "m_attach", None, Act::Attach));
                    items.push(item(Icon::FolderTree, "m_organize", None, Act::Organize));
                }
                items.push(sep());
                items.push(MenuItem { checked: self.prefs.hidden, ..item(Icon::Eye, "m_hidden", Some("CTRL H"), Act::ToggleHidden) });
                items.push(item(Icon::Undo, "m_undo", Some("CTRL Z"), Act::Undo));
            }
        }
        self.menu = Some(Menu::new(x, y, title, items));
    }

    /// The agent menu (the sparkles key).
    pub fn ai_menu(&mut self, x: f32, y: f32) {
        let mut items = vec![
            item(Icon::Paperclip, "m_attach", None, Act::Attach),
            item(Icon::Ask, "m_ask", None, Act::Ask),
            item(Icon::ScrollText, "m_summarize", None, Act::Summarize),
            item(Icon::Wand, "m_ai_rename", None, Act::AiRename),
        ];
        if self.cwd().is_some() {
            items.push(item(Icon::FolderTree, "m_organize", None, Act::Organize));
        }
        let n = self.targets().len();
        let title = if n == 0 { t("agent").to_string() } else { format!("{}, {}", t("agent"), tf("n_items", n)) };
        self.menu = Some(Menu::new(x, y, title, items));
    }

    pub fn sort_menu(&mut self, x: f32, y: f32) {
        let mut items: Vec<MenuItem> = [(SortKey::Name, "name"), (SortKey::Size, "size"), (SortKey::Modified, "modified"), (SortKey::Kind, "kind")]
            .into_iter()
            .map(|(k, key)| {
                let on = self.fv.sort == k;
                let ic = if on && self.fv.desc { Icon::SortDesc } else if on { Icon::SortAsc } else { Icon::Sort };
                MenuItem { checked: on, ..item(ic, key, None, Act::Sort(k)) }
            })
            .collect();
        items.push(sep());
        items.push(MenuItem { checked: self.prefs.hidden, ..item(Icon::Eye, "m_hidden", Some("CTRL H"), Act::ToggleHidden) });
        self.menu = Some(Menu::new(x, y, t("sort").into(), items));
    }

    /// The places (and drives) as a menu: the sidebar of a window too narrow for one.
    pub fn places_menu(&mut self, x: f32, y: f32) {
        let mut items: Vec<MenuItem> = self
            .places
            .iter()
            .map(|pl| MenuItem {
                checked: self.search.is_none() && self.loc == pl.location,
                text: Text::Raw(t(pl.key).sentence()),
                ..item(pl.icon, "places", None, Act::Navigate(pl.location.clone()))
            })
            .collect();
        if !self.drives.is_empty() {
            items.push(sep());
        }
        for d in &self.drives {
            let ic = if d.removable { Icon::Usb } else { Icon::HardDrive };
            let act = match &d.mount {
                Some(m) => Act::Navigate(Location::Dir(m.clone())),
                None => Act::Mount(d.device.clone()),
            };
            let on = d.mount.as_ref().map_or(false, |m| self.search.is_none() && self.loc == Location::Dir(m.clone()));
            items.push(MenuItem { checked: on, text: Text::Raw(d.label.sentence()), ..item(ic, "drives", None, act) });
        }
        self.menu = Some(Menu::new(x, y, t("places").into(), items));
    }

    /// The folders a folded breadcrumb hides, outermost first.
    pub fn crumbs_menu(&mut self, x: f32, y: f32, hidden: Vec<(String, PathBuf, Option<Icon>)>) {
        let items = hidden
            .into_iter()
            .map(|(name, path, ic)| {
                let text = if name.is_empty() { fsops::display_path(&path) } else { name };
                MenuItem { text: Text::Raw(text), ..item(ic.unwrap_or(Icon::Folder), "path", None, Act::Navigate(Location::Dir(path))) }
            })
            .collect();
        self.menu = Some(Menu::new(x, y, t("path").into(), items));
    }

    /// What the header has no room for, by toolbar level.
    pub fn more_menu(&mut self, x: f32, y: f32) {
        use crate::layout::Toolbar;
        let tb = self.lay.toolbar;
        let grid = self.fv.view == crate::config::View::Grid;
        let mut items = Vec::new();
        if tb <= Toolbar::Tiny {
            items.push(item(Icon::ChevronLeft, "back", Some("ALT ←"), Act::Back));
        }
        if tb <= Toolbar::Narrow {
            items.push(item(Icon::ArrowUp, "up", Some("ALT ↑"), Act::Up));
        }
        if tb <= Toolbar::Medium {
            items.push(item(Icon::ChevronRight, "forward", Some("ALT →"), Act::Forward));
        }
        if tb <= Toolbar::Tiny {
            items.push(item(Icon::Search, "search", Some("CTRL F"), Act::Search));
        }
        items.push(sep());
        if tb <= Toolbar::Narrow {
            let (ic, key, hint) = if grid { (Icon::List, "view_list", "CTRL 1") } else { (Icon::Grid, "view_grid", "CTRL 2") };
            items.push(item(ic, key, Some(hint), Act::ToggleView));
        }
        items.push(item(if self.fv.desc { Icon::SortDesc } else { Icon::SortAsc }, "sort", None, Act::SortMenu));
        items.push(MenuItem { checked: self.prefs.hidden, ..item(Icon::Eye, "m_hidden", Some("CTRL H"), Act::ToggleHidden) });
        if self.cwd().is_some() {
            items.push(item(Icon::FolderPlus, "m_new_folder", Some("CTRL ⇧ N"), Act::NewFolder));
        }
        if self.lay.panel {
            items.push(MenuItem { checked: self.panel.open, ..item(Icon::PanelRight, "preview", None, Act::TogglePanel) });
        }
        if tb <= Toolbar::Narrow {
            items.push(sep());
            items.push(item(Icon::Sparkles, "agent", None, Act::AgentMenu));
        }
        self.menu = Some(Menu::new(x, y, t("more").into(), items));
    }

    fn open_with_menu(&mut self, x: f32, y: f32) {
        let Some(e) = self.cursor_entry().cloned() else { return };
        let mime = fsops::mime_of(&e.path, e.is_dir);
        let list = apps::for_mime(&mime);
        let mut items: Vec<MenuItem> = list
            .into_iter()
            .enumerate()
            .map(|(i, a)| MenuItem {
                icon: Icon::AppWindow,
                text: Text::Raw(a.name.clone()),
                hint: (i == 0).then_some("ENTER"),
                act: Some(Act::Launch(a, vec![e.path.clone()])),
                danger: false,
                checked: false,
            })
            .collect();
        if items.is_empty() {
            items.push(MenuItem { icon: Icon::Info, text: Text::Key("no_apps"), hint: None, act: Some(Act::Open), danger: false, checked: false });
        }
        let mut m = Menu::new(x, y, format!("{} {mime}", t("m_open_with")), items);
        m.highlight(0);
        self.menu = Some(m);
    }

    /// The context menu from the keyboard (Shift+F10 / Menu key), near the cursor's item.
    pub fn key_menu(&mut self, cx: &mut Context<Self>) {
        let (x, y) = self.cursor_point();
        let target = self.cursor_entry().cloned();
        if let Some(e) = &target {
            if !self.selected.contains(&e.path) {
                self.selected.clear();
                self.selected.insert(e.path.clone());
            }
        }
        self.open_menu(target, x, y);
        if let Some(m) = self.menu.as_mut() {
            m.step_hl(1);
        }
        cx.notify();
    }

    pub fn menu_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_mut() else { return };
        match key {
            "escape" => self.menu = None,
            "down" | "j" | "tab" => menu.step_hl(1),
            "up" | "k" => menu.step_hl(-1),
            "enter" | "space" => {
                let act = menu.hl.and_then(|h| menu.items[h].act.clone());
                match act {
                    Some(act) => self.run(act, window, cx),
                    None => self.menu = None,
                }
            }
            _ => {
                if let Some(d) = key.parse::<usize>().ok().filter(|d| *d >= 1) {
                    if let Some(act) = menu.items.iter().filter_map(|i| i.act.clone()).nth(d - 1) {
                        self.run(act, window, cx);
                    }
                }
            }
        }
    }

    pub fn dialog_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(d) = &self.dialog else { return };
        let conflict = matches!(d.kind, DialogKind::Conflict { .. });
        match key {
            "escape" => self.dialog = None,
            "enter" if !conflict => self.confirm(cx),
            "enter" | "k" if conflict => self.resolve(jobs::Conflict::KeepBoth, cx),
            "r" if conflict => self.resolve(jobs::Conflict::Replace, cx),
            "s" if conflict => self.resolve(jobs::Conflict::Skip, cx),
            _ => {}
        }
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.dialog.take() else { return };
        if let DialogKind::Confirm { act, .. } = d.kind {
            match act {
                Confirm::DeleteForever(paths) => self.delete_forever(paths, cx),
                Confirm::EmptyTrash => self.empty_trash(cx),
                Confirm::Run(path, how) => self.start_program(path, how, true, cx),
            }
        }
    }

    pub fn resolve(&mut self, policy: jobs::Conflict, cx: &mut Context<Self>) {
        let Some(d) = self.dialog.take() else { return };
        if let DialogKind::Conflict { kind, sources, dest, .. } = d.kind {
            self.start_job(kind, sources, dest, policy, cx);
        }
    }

    /// Window position just below the cursor's item (for keyboard-opened menus).
    pub fn cursor_point(&self) -> (f32, f32) {
        use crate::ui::{COLS_H, HEADER_H, ROW_H};
        let l = &self.lay;
        let side = if l.sidebar_w > 0.0 { l.sidebar_w + l.pad } else { 0.0 };
        let x = l.pad + side + 40.0;
        let cols_h = if l.col_header { COLS_H } else { 0.0 };
        let y = match (self.fv.view, self.cursor) {
            (crate::config::View::List, Some(c)) => HEADER_H + l.pad + cols_h + (c.min(14) as f32 + 1.0) * ROW_H,
            (crate::config::View::Grid, Some(c)) => HEADER_H + l.pad + ((c / self.grid_cols.max(1)).min(3) as f32 + 0.9) * l.grid.row_h(),
            _ => HEADER_H + l.pad + 40.0,
        };
        (x, y.min(l.vh - 40.0))
    }

    pub fn run(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let menu_at = self.menu.as_ref().map(|m| (m.x, m.y));
        self.menu = None;
        match act {
            Act::Open => self.open_targets(cx),
            Act::OpenFile(path) => self.open_file(path, cx),
            Act::Run(path, how) => self.run_program(path, how, cx),
            Act::ExtractHere(path) => self.extract_here(path, cx),
            Act::Compress => self.compress_targets(cx),
            Act::OpenWith => {
                let (x, y) = menu_at.unwrap_or_else(|| self.cursor_point());
                self.open_with_menu(x, y);
            }
            Act::Launch(app, paths) => {
                if let Err(e) = apps::launch(&app, &paths) {
                    self.set_status(format!("{}: {e}", t("error")), true, cx);
                } else {
                    self.set_status(format!("{} {}", t("opening"), app.name), false, cx);
                }
            }
            Act::Edit(tool, path) => match fsops::spawn_detached(tool.program(), &[path.as_os_str()]) {
                Ok(()) => self.set_status(format!("{} {}", t("opening"), tool.program()), false, cx),
                Err(e) => self.set_status(format!("{}: {e}", t("error")), true, cx),
            },
            Act::Reveal(p) => {
                let parent = p.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
                self.search = None;
                self.navigate(Location::Dir(parent), Some(p), cx);
            }
            Act::Terminal(dir) => {
                if let Err(e) = fsops::open_terminal(&dir) {
                    self.set_status(format!("{}: {e}", t("error")), true, cx);
                }
            }
            Act::CopyPath => {
                let paths = self.target_paths();
                let paths = if paths.is_empty() { self.cwd().map(PathBuf::from).into_iter().collect() } else { paths };
                let text = paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n");
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.set_status(t("copied_path"), false, cx);
            }
            Act::Rename => {
                if let Some(p) = self.cursor_entry().map(|e| e.path.clone()) {
                    self.start_rename(p, window, cx);
                }
            }
            Act::NewFolder => self.create(true, window, cx),
            Act::NewFile => self.create(false, window, cx),
            Act::Copy => self.copy_to_clip(false, cx),
            Act::Cut => self.copy_to_clip(true, cx),
            Act::Paste => self.paste(cx),
            Act::Trash => self.trash_targets(cx),
            Act::DeleteForever => self.confirm_delete(cx),
            Act::Restore => self.restore_targets(cx),
            Act::EmptyTrash => {
                if !crate::trash::is_empty() {
                    self.dialog = Some(Dialog::empty_trash());
                }
            }
            Act::Attach => self.attach_targets(cx),
            Act::Ask => {
                let paths = self.ai_paths();
                self.begin_edit(Edit::Ask(paths), String::new(), None, window, cx);
            }
            Act::Summarize => {
                let paths = self.ai_paths();
                self.send_agent(summarize_prompt(&paths), cx);
            }
            Act::Organize => {
                if let Some(dir) = self.cwd().map(PathBuf::from) {
                    self.send_agent(organize_prompt(&dir), cx);
                }
            }
            Act::AiRename => {
                let paths = self.ai_paths();
                self.send_agent(rename_prompt(&paths), cx);
            }
            Act::Undo => self.undo_last(cx),
            Act::Mount(dev) => self.mount(dev, cx),
            Act::Sort(k) => self.sort_by(k),
            Act::ToggleHidden => self.toggle_hidden(),
            Act::SelectAll => self.select_all(),
            Act::Navigate(loc) => self.navigate(loc, None, cx),
            Act::Back => self.go_back(cx),
            Act::Forward => self.go_forward(cx),
            Act::Up => self.go_up(cx),
            Act::Search => self.open_search(window, cx),
            Act::ToggleView => {
                use crate::config::{FolderView, View};
                let view = if self.fv.view == View::Grid { View::List } else { View::Grid };
                self.set_view(FolderView { view, ..self.fv });
            }
            Act::TogglePanel => self.toggle_panel(),
            Act::SortMenu => {
                let (x, y) = menu_at.unwrap_or_else(|| self.cursor_point());
                self.sort_menu(x, y);
            }
            Act::AgentMenu => {
                let (x, y) = menu_at.unwrap_or_else(|| self.cursor_point());
                self.ai_menu(x, y);
            }
        }
        cx.notify();
    }

    /// The selection for an agent action, else the shown folder.
    pub fn ai_paths(&self) -> Vec<PathBuf> {
        let p = self.target_paths();
        if p.is_empty() {
            self.cwd().map(PathBuf::from).into_iter().collect()
        } else {
            p
        }
    }

    // ---------- rendering ----------

    pub fn render_menu(&self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.menu.as_ref()?;
        let body_h: f32 = m.items.iter().map(|i| if i.act.is_some() { ITEM_H } else { SEP_H }).sum();
        let h = 12.0 + HEAD_H + body_h;
        let menu_w = MENU_W.min(vw - 16.0).max(120.0);
        let x = m.x.min(vw - menu_w - 8.0).max(8.0);
        let below = m.y + h + 8.0 < vh;
        let y = if below { m.y } else { (m.y - h).max(8.0) };
        let p = m.pop.get().clamp(0.0, 1.2);
        // Grows from the pointer: height and opacity follow POP, content is laid out at full size.
        let shown_h = (h * p).max(1.0);
        let top = if below { y } else { y + h - shown_h };
        let mut n = 0;
        let rows: Vec<AnyElement> = m
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let Some(act) = it.act.clone() else {
                    return div().h(px(SEP_H)).flex().items_center().px(px(10.0)).child(div().h(px(1.0)).w_full().bg(style::edge())).into_any_element();
                };
                n += 1;
                let hl = m.hl == Some(i);
                let danger_lit = it.danger && hl;
                let ink = if danger_lit { style::red() } else { style::text() }; // red: DESTRUCTIVE (armed row only)
                let text = match &it.text {
                    Text::Key(k) => t(k).to_string(),
                    Text::Raw(s) => s.clone(),
                };
                div()
                    .id(SharedString::from(format!("menu-{i}")))
                    .relative()
                    .h(px(ITEM_H))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .child(icon(it.icon, 14.0, if danger_lit { style::red() } else { style::muted() })) // red: DESTRUCTIVE (armed row only)
                    .child(div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(11.0)).text_color(ink).child(text))
                    .when(it.checked, |d| d.child(icon(Icon::Check, 14.0, style::text())))
                    .when_some(it.hint.filter(|_| !it.checked), |d, h| d.child(label(h, style::faint())))
                    .when(it.hint.is_none() && !it.checked && n <= 9, |d| d.child(label(format!("{n}"), style::faint())))
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        if *hovered {
                            if let Some(m) = this.menu.as_mut() {
                                m.highlight(i);
                            }
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, window, cx| {
                            this.run(act.clone(), window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let slab = m.hl.map(|_| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(m.slab.get()))
                .h(px(ITEM_H))
                .rounded(px(10.0))
                .bg(style::key_hover())
        });
        Some(
            div()
                .id("menu-catcher")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _e, _w, cx| {
                    this.menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _e, _w, cx| {
                    this.menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    div()
                        .id("context-menu")
                        .absolute()
                        .left(px(x))
                        .top(px(top))
                        .w(px(menu_w))
                        .h(px(shown_h))
                        .overflow_hidden()
                        .opacity(p.min(1.0))
                        .rounded(px(style::RADIUS))
                        .bg(style::tile())
                        .border_1()
                        .border_color(style::edge_lit())
                        .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                        .on_mouse_down(MouseButton::Right, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                        .child(div().absolute().top_0().left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(style::bevel()))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .w(px(menu_w - 2.0))
                                .when(below, |d| d.top_0())
                                .when(!below, |d| d.bottom_0())
                                .p(px(6.0))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .h(px(HEAD_H))
                                        .px(px(10.0))
                                        .flex()
                                        .items_center()
                                        .child(label(m.title.sentence(), style::faint()).min_w_0().truncate()),
                                )
                                .child(div().relative().flex().flex_col().children(slab).children(rows)),
                        ),
                )
                .into_any_element(),
        )
    }

    pub fn render_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        let p = d.pop.get().clamp(0.0, 1.2);
        let key = |id: &'static str, ic: Icon, text: String, hint: &'static str, armed_red: bool, primary: bool| {
            let ink = if armed_red { style::red() } else { style::text() }; // red: DESTRUCTIVE (the armed confirm key)
            div()
                .id(id)
                .h(px(34.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(10.0))
                .bg(if primary { style::key_hover() } else { style::key() })
                .border_1()
                .border_color(if primary { style::edge_lit() } else { style::edge() })
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
                .child(icon(ic, 14.0, ink))
                .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(ink).child(text))
                .child(label(hint, style::faint()))
        };
        let (title, body, keys): (String, String, Vec<AnyElement>) = match &d.kind {
            DialogKind::Confirm { title, body, act } => {
                let (ok_icon, ok_word) = act.key();
                (
                    t(title).to_string(),
                    body.clone(),
                    vec![
                        key("dlg-cancel", Icon::Close, t("cancel").into(), "ESC", false, false)
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _e, _w, cx| {
                                this.dialog = None;
                                cx.notify();
                            }))
                            .into_any_element(),
                        key("dlg-ok", ok_icon, t(ok_word).into(), "ENTER", true, true)
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _e, _w, cx| {
                                this.confirm(cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    ],
                )
            }
            DialogKind::Conflict { names, .. } => {
                let body = match names.as_slice() {
                    [one] => one.clone(),
                    many => format!("{}: {}", tf("n_items", many.len()), many.iter().take(3).cloned().collect::<Vec<_>>().join(", ")),
                };
                let choice = |id: &'static str, ic: Icon, k: &'static str, hint: &'static str, policy: jobs::Conflict, primary: bool| {
                    key(id, ic, t(k).into(), hint, false, primary)
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _e, _w, cx| {
                            this.resolve(policy, cx);
                            cx.notify();
                        }))
                        .into_any_element()
                };
                (
                    t("conflict").to_string(),
                    body,
                    vec![
                        choice("dlg-skip", Icon::ChevronRight, "skip", "S", jobs::Conflict::Skip, false),
                        choice("dlg-replace", Icon::Refresh, "replace", "R", jobs::Conflict::Replace, false),
                        choice("dlg-both", Icon::Files, "keep_both", "ENTER", jobs::Conflict::KeepBoth, true),
                    ],
                )
            }
        };
        Some(
            div()
                .id("dialog-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(style::scrim())
                .opacity(p.min(1.0))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _e, _w, cx| {
                    this.dialog = None;
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    div()
                        .id("dialog")
                        .relative()
                        .w(px(460.0))
                        .mt(px((1.0 - p.min(1.0)) * 16.0))
                        .p(px(18.0))
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .rounded(px(style::RADIUS_PANEL))
                        .bg(style::tile())
                        .border_1()
                        .border_color(style::edge_lit())
                        .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                        .child(div().absolute().top_0().left(px(style::RADIUS_PANEL)).right(px(style::RADIUS_PANEL)).h(px(1.0)).bg(style::bevel()))
                        .child(label(title, style::muted()))
                        .child(
                            div()
                                .font_family(style::sans())
                                .text_size(px(style::size::BODY))
                                .text_color(style::text())
                                .max_h(px(66.0))
                                .overflow_hidden()
                                .child(body),
                        )
                        .child(div().flex().justify_end().gap(px(8.0)).children(keys)),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fsops::Kind;

    #[test]
    fn a_video_opens_in_cutter() {
        assert_eq!(editors("a.mp4", Kind::Video, false), vec![Tool::Cutter]);
        assert_eq!(editors("a.mkv", Kind::Video, true), vec![Tool::Cutter]);
    }

    #[test]
    fn a_picture_opens_in_snap_and_gimp_only_when_installed() {
        assert_eq!(editors("a.png", Kind::Image, false), vec![Tool::Snap]);
        assert_eq!(editors("a.JPG", Kind::Image, true), vec![Tool::Snap, Tool::Gimp]);
        // os-snap does not decode these; GIMP does.
        assert_eq!(editors("a.svg", Kind::Image, true), vec![Tool::Gimp]);
        assert!(editors("a.heic", Kind::Image, false).is_empty());
    }

    #[test]
    fn other_kinds_have_no_editor() {
        for k in [Kind::Folder, Kind::Text, Kind::Pdf, Kind::Audio, Kind::Code, Kind::Archive, Kind::Executable, Kind::Other] {
            assert!(editors("a.png", k, true).is_empty());
        }
    }

    #[test]
    fn programs_and_rows() {
        assert_eq!((Tool::Cutter.program(), Tool::Snap.program(), Tool::Gimp.program()), ("os-cut", "os-snap", "gimp"));
        assert_eq!(Tool::Gimp.row().1, "m_open_gimp");
    }
}
