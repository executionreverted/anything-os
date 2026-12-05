//! Context menus (pointer and keyboard) on everything the disk shows: map blocks, list rows, clean-up
//! suggestions and the places in the left column. The look is os-files' menu (it grows from the
//! pointer, its rows share one highlight slab, a danger row turns red only when armed); the rows
//! depend only on what the menu is about (`rows`), so they are tested without a window.
use crate::cleanup::Act as CleanAct;
use crate::i18n::t;
use crate::{fsops, label, Disk};
use gpui::{div, prelude::*, px, AnyElement, ClipboardItem, Context, MouseButton, SharedString, Window};
use os_ui::icons::{icon, Icon};
use os_ui::motion::{Animated, Preset, Spring};
use os_ui::style;
use std::path::{Path, PathBuf};

pub const MENU_W: f32 = 264.0;
const ITEM_H: f32 = 30.0;
const HEAD_H: f32 = 28.0;
const SEP_H: f32 = 9.0;

/// What a menu row does.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Opens the file with its default app.
    Open(PathBuf),
    /// os-files at the path (a file is selected in its folder).
    Reveal(PathBuf),
    /// Scans this folder: it becomes the scan root.
    Scan(PathBuf),
    CopyPath(PathBuf),
    CopyText(String),
    /// Hands the agent this prompt.
    Ask(String),
    /// The confirm for these items (a permanent delete takes a second one).
    Trash(Vec<PathBuf>, String),
    Forever(Vec<PathBuf>, String),
    /// A clean-up suggestion's own action (by index in the list).
    Clean(usize),
    AddPlace(PathBuf),
    RemovePlace(PathBuf),
    /// The path field in the left column.
    AddFolder,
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
    pub fn new(x: f32, y: f32, title: String, items: Vec<MenuItem>) -> Menu {
        let mut m = Menu { x, y, title, items, hl: None, pop: Spring::ratio(Preset::Pop, 0.0), slab: Spring::px(Preset::Slab, 0.0) };
        m.pop.to(1.0);
        m
    }

    /// Lands every spring (the shots).
    #[allow(dead_code)]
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

    pub fn step_hl(&mut self, delta: isize) {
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
    MenuItem { icon, text: Text::Key(key), hint, act: Some(act), danger: false }
}

fn danger(icon: Icon, key: &'static str, hint: Option<&'static str>, act: Act) -> MenuItem {
    MenuItem { danger: true, ..item(icon, key, hint, act) }
}

fn sep() -> MenuItem {
    MenuItem { icon: Icon::Minus, text: Text::Raw(String::new()), hint: None, act: None, danger: false }
}

/// What a menu is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Subject {
    /// A file or folder of the scanned tree.
    Item { path: PathBuf, dir: bool, ask: String, listed: bool },
    /// A suggestion in the reclaimable view.
    Clean { index: usize, act: CleanAct, first: Option<PathBuf>, ask: String },
    /// A place in the left column (`custom`: one the user added).
    Place { path: PathBuf, custom: bool },
}

impl Subject {
    pub fn title(&self, clean_name: &str) -> String {
        match self {
            Subject::Item { path, .. } | Subject::Place { path, .. } => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| fsops::display_path(path)),
            Subject::Clean { .. } => clean_name.to_string(),
        }
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// The rows for a subject.
pub fn rows(s: &Subject) -> Vec<MenuItem> {
    match s {
        Subject::Item { path, dir, ask, listed } => {
            let mut v = Vec::new();
            if *dir {
                v.push(item(Icon::Search, "m_scan_folder", None, Act::Scan(path.clone())));
                v.push(item(Icon::FolderOpen, "open_files", None, Act::Reveal(path.clone())));
                if !listed {
                    v.push(item(Icon::FolderPlus, "m_add_place", None, Act::AddPlace(path.clone())));
                }
            } else {
                v.push(item(Icon::ExternalLink, "m_open", None, Act::Open(path.clone())));
                v.push(item(Icon::FolderOpen, "open_files", None, Act::Reveal(path.clone())));
            }
            v.push(item(Icon::Copy, "m_copy_path", None, Act::CopyPath(path.clone())));
            v.push(item(Icon::Sparkles, "m_ask", None, Act::Ask(ask.clone())));
            v.push(sep());
            v.push(item(Icon::Trash, "to_trash", Some("DEL"), Act::Trash(vec![path.clone()], name_of(path))));
            v.push(danger(Icon::Erase, "m_delete", Some("SHIFT DEL"), Act::Forever(vec![path.clone()], name_of(path))));
            v
        }
        Subject::Clean { index, act, first, ask } => {
            let mut v = Vec::new();
            match act {
                CleanAct::Suggest(cmd) => v.push(item(Icon::Copy, "copy_cmd", None, Act::CopyText(cmd.to_string()))),
                CleanAct::EmptyTrash => v.push(danger(Icon::Erase, "empty_trash", None, Act::Clean(*index))),
                CleanAct::TrashContents | CleanAct::TrashEach => v.push(item(Icon::Trash, "to_trash", None, Act::Clean(*index))),
            }
            if let Some(p) = first {
                v.push(item(Icon::FolderOpen, "open_files", None, Act::Reveal(p.clone())));
                v.push(item(Icon::Copy, "m_copy_path", None, Act::CopyPath(p.clone())));
            }
            v.push(item(Icon::Sparkles, "m_ask", None, Act::Ask(ask.clone())));
            v
        }
        Subject::Place { path, custom } => {
            let mut v = vec![
                item(Icon::Search, "m_scan_folder", None, Act::Scan(path.clone())),
                item(Icon::FolderOpen, "open_files", None, Act::Reveal(path.clone())),
                item(Icon::Copy, "m_copy_path", None, Act::CopyPath(path.clone())),
            ];
            if *custom {
                v.push(sep());
                v.push(item(Icon::Close, "m_remove_place", None, Act::RemovePlace(path.clone())));
            }
            v
        }
    }
}

/// What the agent is asked about a file or folder.
pub fn ask_prompt(path: &Path, dir: bool, size: u64, items: u32) -> String {
    let shown = fsops::display_path(path);
    let what = if dir { format!("The folder '{shown}' ({}, {items} items)", fsops::human_size(size)) } else { format!("The file '{shown}' ({})", fsops::human_size(size)) };
    format!("{what} takes space on my disk. What is it, what uses it, and is it safe to delete or move? Do not delete or run anything without asking me.")
}

/// What the agent is asked about a reclaimable place.
pub fn ask_clean_prompt(name: &str, size: Option<u64>, paths: &[PathBuf]) -> String {
    let at = paths.iter().take(4).map(|p| fsops::display_path(p)).collect::<Vec<_>>().join(", ");
    let how_big = size.map(fsops::human_size).unwrap_or_else(|| "size unknown, it needs root".into());
    format!("My disk's reclaimable place '{name}' ({how_big}; {at}): what does it hold and is it safe to clean up? Do not delete or run anything as root without asking me.")
}

impl Disk {
    pub fn open_menu(&mut self, subject: &Subject, clean_name: &str, x: f32, y: f32) {
        self.confirm.cancel();
        let mut m = Menu::new(x, y, subject.title(clean_name), rows(subject));
        m.step_hl(1);
        self.menu = Some(m);
        self.clock.rest();
    }

    /// The Add button's menu: the mounted filesystems not listed yet, then the path field.
    pub fn open_add_menu(&mut self, x: f32, y: f32) {
        let mut items: Vec<MenuItem> = self
            .mounts
            .iter()
            .filter(|m| !self.places.has(&m.point))
            .map(|m| MenuItem {
                icon: if m.point.starts_with("/run/media") || m.point.starts_with("/media") { Icon::Usb } else { Icon::HardDrive },
                text: Text::Raw(format!("{} · {} {}", m.point.display(), fsops::human_size(m.avail), t("free"))),
                hint: None,
                act: Some(Act::AddPlace(m.point.clone())),
                danger: false,
            })
            .collect();
        if !items.is_empty() {
            items.push(sep());
        }
        items.push(item(Icon::FolderPlus, "pick_folder", None, Act::AddFolder));
        let mut m = Menu::new(x, y, t("add_folder").to_string(), items);
        m.step_hl(1);
        self.menu = Some(m);
        self.clock.rest();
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
                    Some(act) => self.run_act(act, window, cx),
                    None => self.menu = None,
                }
            }
            _ => {
                if let Some(d) = key.parse::<usize>().ok().filter(|d| *d >= 1) {
                    if let Some(act) = menu.items.iter().filter_map(|i| i.act.clone()).nth(d - 1) {
                        self.run_act(act, window, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn run_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        match act {
            Act::Open(p) => {
                if let Err(e) = fsops::open_file(&p) {
                    self.set_status(e.to_string(), true, cx);
                }
            }
            Act::Reveal(p) => {
                if !fsops::have("os-files") {
                    self.set_status(t("no_files"), true, cx);
                } else if let Err(e) = fsops::spawn_detached("os-files", &[p.as_os_str()]) {
                    self.set_status(e.to_string(), true, cx);
                }
            }
            Act::Scan(p) => self.scan_folder(p, cx),
            Act::CopyPath(p) => {
                cx.write_to_clipboard(ClipboardItem::new_string(p.to_string_lossy().into_owned()));
                self.set_status(t("copied_path"), false, cx);
            }
            Act::CopyText(s) => {
                cx.write_to_clipboard(ClipboardItem::new_string(s.clone()));
                self.set_status(format!("{}: {s}", t("copied")), false, cx);
            }
            Act::Ask(prompt) => self.send_agent(&prompt, cx),
            Act::Trash(paths, name) => self.ask_paths(paths, name, false, cx),
            Act::Forever(paths, name) => self.ask_paths(paths, name, true, cx),
            Act::Clean(i) => {
                if let crate::Clean::Ready(list) = &self.clean {
                    if let Some(c) = list.get(i).cloned() {
                        self.ask_clean(&c, cx);
                    }
                }
            }
            Act::AddPlace(p) => {
                self.add_place(&p.to_string_lossy(), cx);
            }
            Act::RemovePlace(p) => self.remove_place(&p, cx),
            Act::AddFolder => self.begin_add(window, cx),
        }
        cx.notify();
    }

    // ------------------------------------------------------------------ drawing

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
                    .when_some(it.hint, |d, h| d.child(label(h, style::faint())))
                    .when(it.hint.is_none() && n <= 9, |d| d.child(label(format!("{n}"), style::faint())))
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        if *hovered {
                            if let Some(m) = this.menu.as_mut() {
                                m.highlight(i);
                            }
                            this.clock.rest();
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, window, cx| {
                            this.run_act(act.clone(), window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let slab = m.hl.map(|_| div().absolute().left_0().right_0().top(px(m.slab.get())).h(px(ITEM_H)).rounded(px(10.0)).bg(style::key_hover()));
        Some(
            div()
                .id("menu-catcher")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _e, _w, cx| {
                        this.menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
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
                                .child(div().h(px(HEAD_H)).px(px(10.0)).flex().items_center().child(label(m.title.clone(), style::faint()).min_w_0().truncate()))
                                .child(div().relative().flex().flex_col().children(slab).children(rows)),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acts(rows: &[MenuItem]) -> Vec<Act> {
        rows.iter().filter_map(|r| r.act.clone()).collect()
    }
    fn keys(rows: &[MenuItem]) -> Vec<&'static str> {
        rows.iter().filter_map(|r| match (&r.act, &r.text) {
            (Some(_), Text::Key(k)) => Some(*k),
            _ => None,
        }).collect()
    }
    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn a_file_opens_reveals_copies_asks_trashes_and_deletes() {
        let s = Subject::Item { path: p("/home/cnr/Videos/talk.mkv"), dir: false, ask: "q".into(), listed: false };
        let r = rows(&s);
        assert_eq!(keys(&r), vec!["m_open", "open_files", "m_copy_path", "m_ask", "to_trash", "m_delete"]);
        let a = acts(&r);
        assert_eq!(a[0], Act::Open(p("/home/cnr/Videos/talk.mkv")));
        assert_eq!(a[1], Act::Reveal(p("/home/cnr/Videos/talk.mkv")));
        assert_eq!(a[4], Act::Trash(vec![p("/home/cnr/Videos/talk.mkv")], "talk.mkv".into()));
        assert_eq!(a[5], Act::Forever(vec![p("/home/cnr/Videos/talk.mkv")], "talk.mkv".into()));
        assert!(r.iter().filter(|r| r.danger).count() == 1 && r.last().unwrap().danger, "only the permanent delete is a danger row, and it is last");
        assert!(r.iter().position(|r| r.act.is_none()) == Some(4), "a separator sets the deletes apart");
    }

    #[test]
    fn a_folder_can_be_scanned_and_added_unless_it_is_listed() {
        let mut s = Subject::Item { path: p("/home/cnr/code"), dir: true, ask: "q".into(), listed: false };
        assert_eq!(keys(&rows(&s)), vec!["m_scan_folder", "open_files", "m_add_place", "m_copy_path", "m_ask", "to_trash", "m_delete"]);
        assert_eq!(acts(&rows(&s))[0], Act::Scan(p("/home/cnr/code")));
        if let Subject::Item { listed, .. } = &mut s {
            *listed = true;
        }
        assert!(!keys(&rows(&s)).contains(&"m_add_place"));
        assert!(!keys(&rows(&s)).contains(&"m_open"), "a folder opens in Files, not in an app");
    }

    #[test]
    fn clean_suggestions_offer_what_their_action_allows() {
        let s = |act: CleanAct| Subject::Clean { index: 2, act, first: Some(p("/home/cnr/.cache")), ask: "q".into() };
        let r = rows(&s(CleanAct::TrashContents));
        assert_eq!(keys(&r), vec!["to_trash", "open_files", "m_copy_path", "m_ask"]);
        assert_eq!(acts(&r)[0], Act::Clean(2));
        let r = rows(&s(CleanAct::EmptyTrash));
        assert!(r[0].danger && acts(&r)[0] == Act::Clean(2), "emptying the trash is the danger row");
        let r = rows(&s(CleanAct::Suggest("sudo paccache -rk2")));
        assert_eq!(acts(&r)[0], Act::CopyText("sudo paccache -rk2".into()), "root's commands are copied, never run");
        assert!(!acts(&r).iter().any(|a| matches!(a, Act::Clean(_) | Act::Trash(..) | Act::Forever(..))));
    }

    #[test]
    fn places_can_be_scanned_and_added_ones_removed() {
        let root = rows(&Subject::Place { path: p("/"), custom: false });
        assert_eq!(keys(&root), vec!["m_scan_folder", "open_files", "m_copy_path"]);
        let own = rows(&Subject::Place { path: p("/home/cnr/Music"), custom: true });
        assert_eq!(keys(&own), vec!["m_scan_folder", "open_files", "m_copy_path", "m_remove_place"]);
        assert_eq!(acts(&own).last(), Some(&Act::RemovePlace(p("/home/cnr/Music"))));
    }

    #[test]
    fn the_highlight_walks_the_rows_and_skips_separators() {
        let r = rows(&Subject::Place { path: p("/x"), custom: true });
        let mut m = Menu::new(0.0, 0.0, "x".into(), r);
        m.step_hl(1);
        assert_eq!(m.hl, Some(0));
        m.step_hl(-1);
        assert_eq!(m.hl, Some(4), "wraps to the last row (the separator is row 3)");
        m.step_hl(1);
        assert_eq!(m.hl, Some(0));
    }

    #[test]
    fn the_ask_prompts_name_the_path_and_forbid_acting() {
        let a = ask_prompt(Path::new("/home/cnr/.cache"), true, 5 << 30, 1200);
        assert!(a.contains("/.cache") && a.contains("1200 items") && a.contains("Do not delete"));
        let c = ask_clean_prompt("Your cache", None, &[p("/home/cnr/.cache")]);
        assert!(c.contains("needs root") && c.contains("Do not delete"));
    }
}
