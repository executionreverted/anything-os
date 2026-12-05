//! os-files: the LLM-first OS file manager.
//! Keyboard-first and mono: places sidebar, breadcrumb path bar, list and grid views with
//! thumbnails, a quick-look pane that slides in from the right, deep search, trash, copy/move jobs
//! with progress and undo, and agent actions that hand the selection to the OS agent.
//! Listing, thumbnails, search and copies run off the UI thread; the current folder is watched
//! with inotify, so an idle window draws no frames and wakes no timers.
mod apps;
mod archive;
mod config;
mod fsops;
mod highlight;
mod i18n;
mod jobs;
mod layout;
mod menu;
mod panel;
mod picture;
mod places;
mod program;
mod search;
mod thumbs;
mod trash;
#[cfg(test)]
mod shot;
mod ui;

use config::{FolderView, Prefs, View};
use fsops::{Entry, SortKey};
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt;
use gpui::{
    px, size, App, AppContext, Bounds, ClipboardItem, Context, Entity, Focusable, FocusHandle, KeyDownEvent, ScrollStrategy,
    TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use i18n::{t, tf};
use menu::{Act, Dialog, Menu};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::motion::{self, Animated, Clock, Preset, Spring};
use places::{Drive, Location, Place};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// The text field that currently owns the keyboard.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Path,
    Rename(PathBuf),
    Search,
    Ask(Vec<PathBuf>),
}

pub struct SearchState {
    pub root: PathBuf,
    pub query: String,
    pub content: bool,
    pub running: bool,
    pub truncated: bool,
    handle: Option<search::Search>,
    gen: u64,
}

pub struct Clip {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

pub struct Job {
    pub kind: jobs::Kind,
    pub progress: Arc<jobs::Progress>,
    pub count: usize,
    /// The progress bar's fill, eased toward the real fraction.
    pub bar: Spring,
}

pub struct Status {
    pub text: String,
    pub bad: bool,
    token: u64,
}

pub struct Inputs {
    pub path: Entity<TextInput>,
    pub rename: Entity<TextInput>,
    pub search: Entity<TextInput>,
    pub ask: Entity<TextInput>,
}

pub struct Files {
    pub loc: Location,
    back: Vec<Location>,
    fwd: Vec<Location>,
    pub entries: Vec<Entry>,
    /// Indices into `entries` after the hidden/filter pass.
    pub visible: Vec<usize>,
    pub selected: HashSet<PathBuf>,
    /// Keyboard focus, an index into `visible`.
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    /// Selected after the next listing (the folder we came from, a new item).
    pending_select: Option<PathBuf>,
    pub filter: String,
    /// Typing filters the view ("/" starts it explicitly, so h/j/k/l can be typed too).
    pub filtering: bool,
    /// An item took the current mouse press (the view's own handler then keeps the selection).
    pub pressed_item: bool,
    pub fv: FolderView,
    pub prefs: Prefs,
    pub loading: bool,
    pub error: Option<String>,
    list_gen: u64,
    pub places: Vec<Place>,
    pub drives: Vec<Drive>,
    pub edit: Option<Edit>,
    pub inputs: Inputs,
    pub search: Option<SearchState>,
    pub menu: Option<Menu>,
    pub dialog: Option<Dialog>,
    pub clip: Option<Clip>,
    undo: Vec<jobs::Undo>,
    pub job: Option<Job>,
    pub status: Option<Status>,
    status_token: u64,
    pub thumbs: thumbs::Thumbs,
    watcher: Option<notify::RecommendedWatcher>,
    watch_tx: UnboundedSender<()>,
    pub grid_cols: usize,
    /// The view for the window's current size (layout.rs), set each frame.
    pub lay: layout::Layout,
    pub scroll: UniformListScrollHandle,
    pub focus: FocusHandle,
    pub panel: panel::Panel,
    clock: Clock,
    wake_pending: bool,
}

impl Files {
    fn new(start: PathBuf, select: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prefs = Prefs::load();
        let preview_w = prefs.preview_w;
        let input = |cx: &mut Context<Self>, key: &'static str| cx.new(|cx| TextInput::new(cx, t(key)));
        let inputs = Inputs { path: input(cx, "ph_path"), rename: input(cx, "ph_rename"), search: input(cx, "ph_search"), ask: input(cx, "ph_ask") };
        // A path, a name and a search are one line (they slide sideways); the ask to the agent wraps.
        for e in [&inputs.path, &inputs.rename, &inputs.search] {
            e.update(cx, |i, cx| i.set_single_line(cx));
        }
        for e in [&inputs.path, &inputs.rename, &inputs.search, &inputs.ask] {
            cx.subscribe_in(e, window, |this, entity, ev, window, cx| this.on_input(entity.clone(), ev, window, cx)).detach();
        }

        // Live updates: inotify events on the shown folder, coalesced over 150 ms.
        let (watch_tx, mut watch_rx) = unbounded::<()>();
        cx.spawn(async move |this, cx| {
            while watch_rx.next().await.is_some() {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                while watch_rx.try_recv().is_ok() {}
                if this.update(cx, |v, cx| v.on_fs_change(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // Thumbnails arrive from the workers; one redraw per burst.
        let (thumbs, mut thumb_rx) = thumbs::Thumbs::new();
        cx.spawn(async move |this, cx| {
            while let Some(first) = thumb_rx.next().await {
                let mut batch = vec![first];
                while let Ok(d) = thumb_rx.try_recv() {
                    batch.push(d);
                }
                let ok = this.update(cx, |v, cx| {
                    for d in batch {
                        v.thumbs.apply(d);
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        let mut me = Self {
            loc: Location::Dir(start.clone()),
            back: Vec::new(),
            fwd: Vec::new(),
            entries: Vec::new(),
            visible: Vec::new(),
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            pending_select: select,
            filter: String::new(),
            filtering: false,
            pressed_item: false,
            fv: FolderView::default(),
            prefs,
            loading: false,
            error: None,
            list_gen: 0,
            places: places::places(),
            drives: Vec::new(),
            edit: None,
            inputs,
            search: None,
            menu: None,
            dialog: None,
            clip: None,
            undo: Vec::new(),
            job: None,
            status: None,
            status_token: 0,
            thumbs,
            watcher: None,
            watch_tx,
            grid_cols: 4,
            lay: layout::Layout::default(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            panel: panel::Panel::new(preview_w),
            clock: Clock::new(),
            wake_pending: false,
        };
        if me.prefs.preview {
            me.panel.shown();
        }
        me.enter(Location::Dir(start), cx);
        me.refresh_drives(cx);
        me
    }

    // ---------- locations ----------

    pub fn loc_key(&self) -> String {
        match &self.loc {
            Location::Dir(p) => p.to_string_lossy().into_owned(),
            Location::Recent => "recent".into(),
            Location::Trash => "trash".into(),
        }
    }

    pub fn cwd(&self) -> Option<&Path> {
        match &self.loc {
            Location::Dir(p) => Some(p),
            _ => None,
        }
    }

    /// Goes to `loc`, recording history.
    pub fn navigate(&mut self, loc: Location, select: Option<PathBuf>, cx: &mut Context<Self>) {
        if loc == self.loc && self.search.is_none() {
            return;
        }
        let prev = std::mem::replace(&mut self.loc, loc.clone());
        self.back.push(prev);
        self.fwd.clear();
        self.pending_select = select;
        self.enter(loc, cx);
    }

    fn enter(&mut self, loc: Location, cx: &mut Context<Self>) {
        self.loc = loc;
        self.fv = self.prefs.folder(&self.loc_key());
        self.filter.clear();
        self.filtering = false;
        self.search = None;
        self.menu = None;
        self.edit = None;
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.entries.clear();
        self.visible.clear();
        self.thumbs.cancel_pending();
        self.watch();
        self.reload(cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(loc) = self.back.pop() {
            let from = std::mem::replace(&mut self.loc, loc.clone());
            self.pending_select = match &from {
                Location::Dir(p) if matches!(&loc, Location::Dir(l) if p.parent() == Some(l)) => Some(p.clone()),
                _ => None,
            };
            self.fwd.push(from);
            self.enter(loc, cx);
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(loc) = self.fwd.pop() {
            let from = std::mem::replace(&mut self.loc, loc.clone());
            self.back.push(from);
            self.enter(loc, cx);
        }
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.fwd.is_empty()
    }

    pub fn go_up(&mut self, cx: &mut Context<Self>) {
        if self.search.is_some() {
            self.close_search(cx);
            return;
        }
        let Some(cwd) = self.cwd().map(Path::to_path_buf) else {
            self.navigate(Location::Dir(fsops::home()), None, cx);
            return;
        };
        if let Some(parent) = cwd.parent() {
            self.navigate(Location::Dir(parent.to_path_buf()), Some(cwd), cx);
        }
    }

    /// Re-reads the current location off the UI thread; the newest request wins.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.search.is_some() {
            return;
        }
        self.list_gen += 1;
        let gen = self.list_gen;
        let loc = self.loc.clone();
        self.loading = true;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    match &loc {
                        Location::Dir(p) => fsops::list(p).map_err(|e| e.to_string()),
                        Location::Recent => Ok(places::recent()),
                        Location::Trash => Ok(trash::list()),
                    }
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.list_gen == gen {
                    v.apply_listing(res);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn apply_listing(&mut self, res: Result<Vec<Entry>, String>) {
        self.loading = false;
        let keep = self.cursor_entry().map(|e| e.path.clone());
        match res {
            Ok(list) => {
                self.entries = list;
                self.error = None;
            }
            Err(e) => {
                self.entries.clear();
                self.error = Some(e);
            }
        }
        fsops::sort(&mut self.entries, self.fv.sort, self.fv.desc);
        let want = self.pending_select.take().or(keep);
        self.refilter(want);
        // Items that are gone leave the selection.
        let present: HashSet<&PathBuf> = self.entries.iter().map(|e| &e.path).collect();
        self.selected.retain(|p| present.contains(p));
        self.reveal();
    }

    pub fn refilter(&mut self, keep: Option<PathBuf>) {
        let needle = self.filter.to_lowercase();
        let show_hidden = self.prefs.hidden || self.search.is_some();
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| (show_hidden || !e.hidden) && (needle.is_empty() || e.name.to_lowercase().contains(&needle)))
            .map(|(i, _)| i)
            .collect();
        let kept = keep.and_then(|p| self.visible.iter().position(|&i| self.entries[i].path == p));
        self.cursor = kept.or(if self.visible.is_empty() { None } else { Some(0) });
        if kept.is_some() && self.selected.is_empty() {
            if let Some(e) = self.cursor_entry() {
                let p = e.path.clone();
                self.selected.insert(p);
            }
        }
    }

    fn resort(&mut self) {
        let keep = self.cursor_entry().map(|e| e.path.clone());
        fsops::sort(&mut self.entries, self.fv.sort, self.fv.desc);
        self.refilter(keep);
        self.reveal();
    }

    pub fn set_view(&mut self, fv: FolderView) {
        let resort = fv.sort != self.fv.sort || fv.desc != self.fv.desc;
        self.fv = fv;
        let key = self.loc_key();
        self.prefs.set_folder(&key, fv);
        if resort {
            self.resort();
        } else {
            self.reveal();
        }
    }

    /// Sorting by the same key again flips the direction.
    pub fn sort_by(&mut self, key: SortKey) {
        let desc = if self.fv.sort == key { !self.fv.desc } else { matches!(key, SortKey::Modified | SortKey::Size) };
        self.set_view(FolderView { sort: key, desc, ..self.fv });
    }

    pub fn toggle_hidden(&mut self) {
        self.prefs.hidden = !self.prefs.hidden;
        self.prefs.save();
        let keep = self.cursor_entry().map(|e| e.path.clone());
        self.refilter(keep);
        self.reveal();
    }

    /// Watches the shown folder (or the trash) for changes; recent and search are not watched.
    fn watch(&mut self) {
        use notify::Watcher;
        self.watcher = None;
        let dir = match &self.loc {
            Location::Dir(p) => p.clone(),
            Location::Trash => trash::home_trash().join("files"),
            Location::Recent => return,
        };
        let tx = self.watch_tx.clone();
        let w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if res.map_or(false, |e| !e.kind.is_access()) {
                let _ = tx.unbounded_send(());
            }
        });
        match w {
            Ok(mut w) => match w.watch(&dir, notify::RecursiveMode::NonRecursive) {
                Ok(()) => self.watcher = Some(w),
                Err(e) => log::warn!("[watch] {}: {e}", dir.display()),
            },
            Err(e) => log::warn!("[watch] {e}"),
        }
    }

    fn on_fs_change(&mut self, cx: &mut Context<Self>) {
        if let Some(mut up) = self.cwd().filter(|p| !p.is_dir()).map(Path::to_path_buf) {
            // The folder went away: fall back to the nearest existing ancestor.
            while !up.is_dir() && up.pop() {}
            let up = if up.is_dir() { up } else { fsops::home() };
            self.enter(Location::Dir(up), cx);
            return;
        }
        // Files that changed get a fresh thumbnail.
        for e in &self.entries {
            if e.kind.has_thumb() {
                let changed = std::fs::metadata(&e.path).and_then(|m| m.modified()).ok() != e.modified;
                if changed {
                    self.thumbs.invalidate(&e.path);
                }
            }
        }
        self.reload(cx);
        self.panel.stale = true;
    }

    pub fn refresh_drives(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let drives = cx.background_executor().spawn(async { places::drives() }).await;
            let _ = this.update(cx, |v, cx| {
                v.drives = drives;
                v.places = places::places();
                cx.notify();
            });
        })
        .detach();
    }

    // ---------- selection ----------

    pub fn entry_at(&self, vis: usize) -> Option<&Entry> {
        self.visible.get(vis).map(|&i| &self.entries[i])
    }

    pub fn cursor_entry(&self) -> Option<&Entry> {
        self.cursor.and_then(|c| self.entry_at(c))
    }

    /// What an action applies to: the selection in view order, else the cursor's item.
    pub fn targets(&self) -> Vec<Entry> {
        if !self.selected.is_empty() {
            let v: Vec<Entry> = self.visible.iter().map(|&i| &self.entries[i]).filter(|e| self.selected.contains(&e.path)).cloned().collect();
            if !v.is_empty() {
                return v;
            }
        }
        self.cursor_entry().cloned().into_iter().collect()
    }

    pub fn target_paths(&self) -> Vec<PathBuf> {
        self.targets().into_iter().map(|e| e.path).collect()
    }

    pub fn reveal(&self) {
        if let Some(c) = self.cursor {
            let row = if self.fv.view == View::Grid { c / self.grid_cols.max(1) } else { c };
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// Moves the cursor; `extend` grows the selection from the anchor (Shift).
    pub fn move_cursor(&mut self, delta: isize, extend: bool) {
        if self.visible.is_empty() {
            return;
        }
        let max = self.visible.len() as isize - 1;
        let next = match self.cursor {
            None => 0,
            Some(c) => (c as isize + delta).clamp(0, max),
        } as usize;
        self.set_cursor(next, extend, false);
        self.reveal();
    }

    /// Puts the cursor on `vis`: plain replaces the selection, `extend` selects the range from the
    /// anchor, `toggle` flips one item (Ctrl).
    pub fn set_cursor(&mut self, vis: usize, extend: bool, toggle: bool) {
        let Some(path) = self.entry_at(vis).map(|e| e.path.clone()) else { return };
        if extend {
            let anchor = self.anchor.or(self.cursor).unwrap_or(vis);
            let (a, b) = (anchor.min(vis), anchor.max(vis));
            self.selected = (a..=b).filter_map(|i| self.entry_at(i).map(|e| e.path.clone())).collect();
            self.anchor = Some(anchor);
        } else if toggle {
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

    pub fn select_all(&mut self) {
        self.selected = self.visible.iter().map(|&i| self.entries[i].path.clone()).collect();
    }

    // ---------- status ----------

    pub fn set_status(&mut self, text: impl Into<String>, bad: bool, cx: &mut Context<Self>) {
        self.status_token += 1;
        let token = self.status_token;
        self.status = Some(Status { text: text.into(), bad, token });
        let ms = if bad { 4500 } else { 2400 };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let _ = this.update(cx, |v, cx| {
                if v.status.as_ref().map_or(false, |s| s.token == token) {
                    v.status = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn fail(&mut self, e: impl std::fmt::Display, cx: &mut Context<Self>) {
        self.set_status(format!("{}: {e}", t("error")), true, cx);
    }

    // ---------- text fields ----------

    pub fn input_of(&self, edit: &Edit) -> Entity<TextInput> {
        match edit {
            Edit::Path => self.inputs.path.clone(),
            Edit::Rename(_) => self.inputs.rename.clone(),
            Edit::Search => self.inputs.search.clone(),
            Edit::Ask(_) => self.inputs.ask.clone(),
        }
    }

    pub fn begin_edit(&mut self, edit: Edit, text: String, select: Option<std::ops::Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let input = self.input_of(&edit);
        input.update(cx, |i, cx| {
            i.set_text(text, window, cx);
            if let Some(r) = select {
                i.select_range(r, window, cx);
            }
        });
        window.focus(&input.focus_handle(cx), cx);
        self.edit = Some(edit);
        cx.notify();
    }

    pub fn end_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn start_rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // The stem is selected, so typing keeps the extension.
        let stem = if path.is_dir() { name.len() } else { name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len()) };
        self.begin_edit(Edit::Rename(path), name, Some(0..stem), window, cx);
    }

    fn on_input(&mut self, input: Entity<TextInput>, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.clone() else { return };
        if self.input_of(&edit) != input {
            return;
        }
        match ev {
            TextInputEvent::Submit(text) => {
                let text = text.trim().to_string();
                match edit {
                    Edit::Path => {
                        self.end_edit(window, cx);
                        self.go_to_typed(&text, cx);
                    }
                    Edit::Rename(path) => {
                        self.end_edit(window, cx);
                        self.commit_rename(&path, &text, cx);
                    }
                    Edit::Search => {
                        // Enter hands the keyboard to the results.
                        self.end_edit(window, cx);
                    }
                    Edit::Ask(paths) => {
                        self.end_edit(window, cx);
                        if !text.is_empty() {
                            self.send_agent(menu::ask_prompt(&paths, &text), cx);
                        }
                    }
                }
            }
            TextInputEvent::Cancel => {
                self.end_edit(window, cx);
                if edit == Edit::Search {
                    self.close_search(cx);
                }
            }
            TextInputEvent::Changed if edit == Edit::Search => {
                let q = input.read(cx).text().to_string();
                self.run_search(q, cx);
            }
            _ => {}
        }
    }

    fn go_to_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let base = self.cwd().map(Path::to_path_buf).unwrap_or_else(fsops::home);
        let p = fsops::expand_home(text);
        let p = if p.is_absolute() { p } else { base.join(p) };
        if p.is_dir() {
            self.navigate(Location::Dir(p), None, cx);
        } else if p.exists() {
            let parent = p.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("/"));
            self.navigate(Location::Dir(parent), Some(p), cx);
        } else {
            self.set_status(format!("{}: {}", t("no_such"), fsops::display_path(&p)), true, cx);
        }
    }

    fn commit_rename(&mut self, path: &Path, name: &str, cx: &mut Context<Self>) {
        match fsops::rename(path, name) {
            Ok(to) if to != path => {
                self.undo.push(jobs::Undo::Renamed { from: path.to_path_buf(), to: to.clone() });
                self.selected.clear();
                self.selected.insert(to.clone());
                self.pending_select = Some(to);
                self.reload(cx);
                self.set_status(t("renamed"), false, cx);
            }
            Ok(_) => {}
            Err(fsops::RenameError::Invalid) => self.set_status(t("bad_name"), true, cx),
            Err(fsops::RenameError::Exists) => self.set_status(t("exists"), true, cx),
            Err(fsops::RenameError::Io(e)) => self.fail(e, cx),
        }
    }

    // ---------- search ----------

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.cwd().map(Path::to_path_buf).unwrap_or_else(fsops::home);
        if self.search.is_none() {
            self.search = Some(SearchState { root, query: String::new(), content: false, running: false, truncated: false, handle: None, gen: 0 });
        }
        let q = self.search.as_ref().map(|s| s.query.clone()).unwrap_or_default();
        let len = q.len();
        self.begin_edit(Edit::Search, q, Some(0..len), window, cx);
    }

    pub fn toggle_search_content(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.search.as_mut() else { return };
        s.content = !s.content;
        let q = s.query.clone();
        s.query.clear();
        self.run_search(q, cx);
    }

    /// Restarts the deep search for `query` after a short pause in typing.
    fn run_search(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(s) = self.search.as_mut() else { return };
        if s.query == query {
            return;
        }
        s.query = query.clone();
        s.gen += 1;
        s.handle = None;
        s.truncated = false;
        let gen = s.gen;
        self.entries.clear();
        self.visible.clear();
        self.selected.clear();
        self.cursor = None;
        self.thumbs.cancel_pending();
        if query.trim().is_empty() {
            s.running = false;
            cx.notify();
            return;
        }
        s.running = true;
        let (root, content, hidden) = (s.root.clone(), s.content, self.prefs.hidden);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let started = this.update(cx, |v, _| {
                let s = v.search.as_mut().filter(|s| s.gen == gen)?;
                let (handle, rx) = search::start(root, query, content, hidden);
                s.handle = Some(handle);
                Some(rx)
            });
            let Ok(Some(mut rx)) = started else { return };
            while let Some(batch) = rx.next().await {
                let done = batch.is_empty();
                let entries: Vec<Entry> = cx
                    .background_executor()
                    .spawn(async move {
                        batch
                            .iter()
                            .filter_map(|p| {
                                let mut e = fsops::entry_of(p)?;
                                e.note = p.parent().map(fsops::display_path);
                                Some(e)
                            })
                            .collect()
                    })
                    .await;
                let alive = this.update(cx, |v, cx| {
                    let Some(s) = v.search.as_mut().filter(|s| s.gen == gen) else { return false };
                    if done {
                        s.running = false;
                        s.truncated = v.entries.len() + entries.len() >= search::LIMIT;
                    }
                    let keep = v.cursor_entry().map(|e| e.path.clone());
                    v.entries.extend(entries);
                    fsops::sort(&mut v.entries, v.fv.sort, v.fv.desc);
                    v.refilter(keep);
                    cx.notify();
                    true
                });
                if done || !matches!(alive, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn close_search(&mut self, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            let loc = self.loc.clone();
            self.enter(loc, cx);
        }
    }

    // ---------- operations ----------

    pub fn open_entry(&mut self, e: &Entry, cx: &mut Context<Self>) {
        if e.trash_id.is_some() {
            self.set_status(t("restore_first"), false, cx);
        } else if e.is_dir {
            self.navigate(Location::Dir(e.path.clone()), None, cx);
        } else if matches!(program::inspect(&e.path), Some(program::Program::Elf | program::Program::AppImage)) {
            // A program runs like `./app` (asking first when it is not executable yet); a script
            // opens in its editor and runs from the menu.
            self.run_program(e.path.clone(), None, cx);
        } else {
            self.open_file(e.path.clone(), cx);
        }
    }

    /// Opens a file in its app off the UI thread. A type no app takes is said in the status line
    /// instead of going to xdg-open, which would hand it to the browser as a download.
    pub fn open_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { fsops::open_checked(&path, crate::apps::default_for) }).await;
            let _ = this.update(cx, |v, cx| {
                match r {
                    Ok(()) => v.set_status(format!("{} {name}", t("opening")), false, cx),
                    Err(fsops::OpenError::NoApp(mime)) => v.set_status(tf("no_app_for", mime), true, cx),
                    Err(fsops::OpenError::Io(e)) => v.fail(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs a program: at once when it has its executable bit, else after the confirm (which makes
    /// it executable). `how` None picks the window or the terminal from the program itself.
    pub fn run_program(&mut self, path: PathBuf, how: Option<program::How>, cx: &mut Context<Self>) {
        use std::os::unix::fs::PermissionsExt;
        let mode = match std::fs::metadata(&path) {
            Ok(m) => m.permissions().mode(),
            Err(e) => return self.fail(e, cx),
        };
        match program::gate(mode) {
            program::Gate::Run => self.start_program(path, how, false, cx),
            program::Gate::Confirm => {
                self.dialog = Some(Dialog::run_program(path, how));
                cx.notify();
            }
        }
    }

    /// Starts a program off the UI thread (`chmod`: make it executable first, after the confirm).
    pub fn start_program(&mut self, path: PathBuf, how: Option<program::How>, chmod: bool, cx: &mut Context<Self>) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.background_op(
            cx,
            move || -> std::io::Result<()> {
                if chmod {
                    program::make_executable(&path)?;
                }
                let kind = program::inspect(&path).ok_or_else(|| std::io::Error::other(t("not_program")))?;
                program::run(&path, how.unwrap_or_else(|| program::how(&path, kind)))
            },
            move |v, r, cx| match r {
                Ok(()) => v.set_status(format!("{} {name}", t("running")), false, cx),
                Err(e) => v.fail(e, cx),
            },
        );
    }

    /// Extracts an archive into a new folder beside it (named after it, never over anything).
    pub fn extract_here(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return self.set_status(t("busy"), true, cx);
        }
        let Some(dest) = path.parent().map(Path::to_path_buf) else { return };
        self.start_job(jobs::Kind::Extract, vec![path], dest, jobs::Conflict::KeepBoth, cx);
    }

    /// Zips the selection into a new archive in the shown folder (or beside the first item).
    pub fn compress_targets(&mut self, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return self.set_status(t("busy"), true, cx);
        }
        let paths: Vec<PathBuf> = self.targets().into_iter().filter(|e| e.trash_id.is_none()).map(|e| e.path).collect();
        let Some(first) = paths.first() else { return };
        let dest = self.cwd().map(Path::to_path_buf).or_else(|| first.parent().map(Path::to_path_buf)).unwrap_or_else(fsops::home);
        self.start_job(jobs::Kind::Compress, paths, dest, jobs::Conflict::KeepBoth, cx);
    }

    pub fn open_targets(&mut self, cx: &mut Context<Self>) {
        let targets = self.targets();
        match targets.as_slice() {
            [] => {}
            [one] => self.open_entry(&one.clone(), cx),
            many => {
                // Several items: files open in their apps; folders are not entered and programs
                // are not started (each runs on its own, from its menu or a double click).
                for e in many.iter().filter(|e| !e.is_dir && e.trash_id.is_none() && program::inspect(&e.path).is_none()) {
                    self.open_file(e.path.clone(), cx);
                }
                self.set_status(tf("opening_n", many.len()), false, cx);
            }
        }
    }

    pub fn copy_to_clip(&mut self, cut: bool, cx: &mut Context<Self>) {
        let paths = self.target_paths();
        if paths.is_empty() || self.loc == Location::Trash {
            return;
        }
        // The system clipboard gets the paths as text, for terminals and editors.
        cx.write_to_clipboard(ClipboardItem::new_string(paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n")));
        self.set_status(tf(if cut { "cut_n" } else { "copied_n" }, paths.len()), false, cx);
        self.clip = Some(Clip { paths, cut });
    }

    /// Pastes the internal clipboard, else absolute paths or file:// URIs from the system clipboard.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(dest) = self.cwd().map(Path::to_path_buf) else { return };
        let (paths, cut) = match &self.clip {
            Some(c) => (c.paths.clone(), c.cut),
            None => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                let paths: Vec<PathBuf> = text
                    .lines()
                    .map(|l| l.trim())
                    .map(|l| l.strip_prefix("file://").map(fsops::uri_decode).unwrap_or_else(|| PathBuf::from(l)))
                    .filter(|p| p.is_absolute() && p.exists())
                    .collect();
                (paths, false)
            }
        };
        if paths.is_empty() {
            return;
        }
        if cut {
            self.clip = None;
        }
        self.transfer(if cut { jobs::Kind::Move } else { jobs::Kind::Copy }, paths, dest, cx);
    }

    /// Copies or moves `paths` into `dest`, asking first when names collide.
    pub fn transfer(&mut self, kind: jobs::Kind, paths: Vec<PathBuf>, dest: PathBuf, cx: &mut Context<Self>) {
        if self.job.is_some() {
            self.set_status(t("busy"), true, cx);
            return;
        }
        let clashes = jobs::conflicts(&paths, &dest);
        if clashes.is_empty() {
            self.start_job(kind, paths, dest, jobs::Conflict::KeepBoth, cx);
        } else {
            let names = clashes.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
            self.dialog = Some(Dialog::conflict(kind, paths, dest, names));
        }
        cx.notify();
    }

    pub fn start_job(&mut self, kind: jobs::Kind, paths: Vec<PathBuf>, dest: PathBuf, policy: jobs::Conflict, cx: &mut Context<Self>) {
        let count = paths.len();
        let progress = match kind {
            jobs::Kind::Copy | jobs::Kind::Move => jobs::start(kind, paths, dest, policy),
            jobs::Kind::Extract => archive::start_extract(paths.into_iter().next().unwrap_or_default(), dest),
            jobs::Kind::Compress => archive::start_compress(paths, dest),
        };
        self.watch_job(kind, count, progress, cx);
    }

    /// Shows a running job's progress in the status line and finishes it when it ends.
    fn watch_job(&mut self, kind: jobs::Kind, count: usize, progress: Arc<jobs::Progress>, cx: &mut Context<Self>) {
        self.job = Some(Job { kind, progress: progress.clone(), count, bar: Spring::ratio(Preset::Data, 0.0) });
        // Polls the job ten times a second while it runs; nothing runs once it ends.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let finished = progress.finished.load(std::sync::atomic::Ordering::Acquire);
            let alive = this.update(cx, |v, cx| {
                if finished {
                    v.finish_job(cx);
                } else if let Some(j) = v.job.as_mut() {
                    j.bar.to(progress.fraction());
                }
                cx.notify();
            });
            if finished || alive.is_err() {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    fn finish_job(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.job.take() else { return };
        let Some(outcome) = job.progress.outcome.lock().unwrap().take() else { return };
        if let Some(u) = jobs::Undo::from_outcome(job.kind, &outcome) {
            self.undo.push(u);
        }
        if let Some(e) = &outcome.error {
            self.fail(e, cx);
        } else if outcome.canceled {
            self.set_status(t("canceled"), false, cx);
        } else {
            let done = tf(job.kind.done_key(), outcome.done.len());
            // Links that pointed outside an extracted folder were left out: said, not hidden.
            let text = if outcome.dropped_links > 0 { format!("{done}, {}", tf("links_dropped", outcome.dropped_links)) } else { done };
            self.set_status(text, false, cx);
        }
        if let Some((_, first)) = outcome.done.first() {
            if Some(first.parent().unwrap_or(Path::new("/"))) == self.cwd() {
                self.selected = outcome.done.iter().map(|(_, d)| d.clone()).collect();
                self.pending_select = Some(first.clone());
            }
        }
        self.reload(cx);
    }

    pub fn cancel_job(&mut self) {
        if let Some(j) = &self.job {
            j.progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Runs a blocking filesystem operation off the UI thread, then reloads and reports.
    fn background_op<R: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        op: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(&mut Self, R, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { op() }).await;
            let _ = this.update(cx, |v, cx| {
                done(v, r, cx);
                v.reload(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn trash_targets(&mut self, cx: &mut Context<Self>) {
        let paths = self.target_paths();
        self.trash_paths(paths, cx);
    }

    pub fn trash_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() || self.loc == Location::Trash {
            return;
        }
        // The cursor lands on the item after the trashed ones.
        let next = self
            .cursor
            .and_then(|c| (c..self.visible.len()).chain((0..c).rev()).filter_map(|i| self.entry_at(i)).find(|e| !self.selected.contains(&e.path)))
            .map(|e| e.path.clone());
        self.pending_select = next;
        self.selected.clear();
        self.background_op(
            cx,
            move || {
                let mut done = Vec::new();
                for p in &paths {
                    match trash::trash(p) {
                        Ok(t) => done.push(t),
                        Err(e) => return (done, Some(e.to_string())),
                    }
                }
                (done, None)
            },
            |v, (done, err), cx| {
                let n = done.len();
                if !done.is_empty() {
                    v.undo.push(jobs::Undo::Trashed(done));
                }
                match err {
                    Some(e) => v.fail(e, cx),
                    None => v.set_status(tf("trashed_n", n), false, cx),
                }
            },
        );
    }

    pub fn restore_targets(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.targets().into_iter().filter_map(|e| e.trash_id).collect();
        if ids.is_empty() {
            return;
        }
        self.background_op(
            cx,
            move || ids.iter().filter_map(|id| trash::record(id)).map(|t| trash::restore(&t)).collect::<std::io::Result<Vec<PathBuf>>>(),
            |v, r, cx| match r {
                Ok(paths) => v.set_status(tf("restored_n", paths.len()), false, cx),
                Err(e) => v.fail(e, cx),
            },
        );
    }

    pub fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        self.dialog = Some(Dialog::delete_forever(&targets));
        cx.notify();
    }

    pub fn delete_forever(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.selected.clear();
        self.background_op(
            cx,
            move || paths.iter().map(|p| trash::delete_forever(p)).collect::<std::io::Result<Vec<()>>>().map(|v| v.len()),
            |v, r, cx| match r {
                Ok(n) => v.set_status(tf("deleted_n", n), false, cx),
                Err(e) => v.fail(e, cx),
            },
        );
    }

    pub fn empty_trash(&mut self, cx: &mut Context<Self>) {
        self.background_op(cx, trash::empty, |v, r, cx| match r {
            Ok(()) => v.set_status(t("trash_emptied"), false, cx),
            Err(e) => v.fail(e, cx),
        });
    }

    pub fn undo_last(&mut self, cx: &mut Context<Self>) {
        let Some(u) = self.undo.pop() else {
            self.set_status(t("nothing_to_undo"), false, cx);
            return;
        };
        self.background_op(cx, move || u.run(), |v, r, cx| match r {
            Ok(()) => v.set_status(t("undone"), false, cx),
            Err(e) => v.fail(e, cx),
        });
    }

    pub fn create(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.cwd().map(Path::to_path_buf) else { return };
        match fsops::create(&dir, t(if folder { "new_folder_name" } else { "new_file_name" }), folder) {
            Ok(p) => {
                self.undo.push(jobs::Undo::Created(p.clone()));
                self.filter.clear();
                // The new item shows up right away and its name is ready to type over.
                if let Some(e) = fsops::entry_of(&p) {
                    self.entries.push(e);
                    fsops::sort(&mut self.entries, self.fv.sort, self.fv.desc);
                    self.selected.clear();
                    self.refilter(Some(p.clone()));
                    self.reveal();
                }
                self.start_rename(p, window, cx);
            }
            Err(e) => self.fail(e, cx),
        }
    }

    pub fn send_agent(&mut self, line: String, cx: &mut Context<Self>) {
        match fsops::write_inbox(&line) {
            Ok(()) => self.set_status(t("sent_agent"), false, cx),
            Err(e) => self.fail(e, cx),
        }
    }

    pub fn attach_targets(&mut self, cx: &mut Context<Self>) {
        let paths = self.target_paths();
        let paths = if paths.is_empty() { self.cwd().map(Path::to_path_buf).into_iter().collect() } else { paths };
        for p in &paths {
            if let Err(e) = fsops::write_inbox(&format!("/attach {}", p.display())) {
                self.fail(e, cx);
                return;
            }
        }
        self.set_status(tf("attached_n", paths.len()), false, cx);
    }

    pub fn mount(&mut self, device: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { places::mount(&device) }).await;
            let _ = this.update(cx, |v, cx| {
                match r {
                    Ok(p) => v.navigate(Location::Dir(p), None, cx),
                    Err(e) => v.fail(e, cx),
                }
                v.refresh_drives(cx);
            });
        })
        .detach();
    }

    // ---------- keyboard ----------

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();

        if self.dialog.is_some() {
            self.dialog_key(key, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.menu.is_some() {
            self.menu_key(key, window, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // A text field owns the keyboard; Tab flips the search between names and contents.
        if let Some(edit) = &self.edit {
            if *edit == Edit::Search && key == "tab" {
                self.toggle_search_content(cx);
                cx.stop_propagation();
            } else if *edit == Edit::Search && key == "down" {
                self.end_edit(window, cx);
                cx.stop_propagation();
            }
            return;
        }

        let typed = ks.key_char.clone().filter(|c| !m.control && !m.alt && !m.platform && !c.chars().any(char::is_control));
        let grid = self.fv.view == View::Grid;
        let cols = self.grid_cols.max(1) as isize;
        let shift = m.shift;
        // Vim keys move when no filter is being typed; "/" starts a filter that takes any letter.
        let vim = !self.filtering && !m.control && !m.alt && !shift;
        match key {
            "up" if m.alt => self.go_up(cx),
            "left" if m.alt => self.go_back(cx),
            "right" if m.alt => self.go_forward(cx),
            "up" => self.move_cursor(if grid { -cols } else { -1 }, shift),
            "down" => self.move_cursor(if grid { cols } else { 1 }, shift),
            "k" if vim => self.move_cursor(if grid { -cols } else { -1 }, false),
            "j" if vim => self.move_cursor(if grid { cols } else { 1 }, false),
            "left" if grid => self.move_cursor(-1, shift),
            "right" if grid => self.move_cursor(1, shift),
            "h" if vim && grid => self.move_cursor(-1, false),
            "l" if vim && grid => self.move_cursor(1, false),
            "h" if vim => self.go_up(cx),
            "l" if vim => {
                if self.cursor_entry().map_or(false, |e| e.is_dir) {
                    self.open_targets(cx)
                }
            }
            "pageup" => self.move_cursor(if grid { -cols * 4 } else { -12 }, shift),
            "pagedown" => self.move_cursor(if grid { cols * 4 } else { 12 }, shift),
            "home" => self.move_cursor(-(self.visible.len() as isize), shift),
            "end" => self.move_cursor(self.visible.len() as isize, shift),
            "enter" => self.open_targets(cx),
            "f10" if shift => self.key_menu(cx),
            "menu" | "contextmenu" | "apps" => self.key_menu(cx),
            "f2" => {
                if let Some(p) = self.cursor_entry().filter(|e| e.trash_id.is_none()).map(|e| e.path.clone()) {
                    self.start_rename(p, window, cx);
                }
            }
            "f5" => self.reload(cx),
            "backspace" if self.filtering => {
                self.filter.pop();
                self.filtering = !self.filter.is_empty();
                let keep = self.cursor_entry().map(|e| e.path.clone());
                self.refilter(keep);
                self.reveal();
            }
            "backspace" => self.go_up(cx),
            "delete" if shift => self.confirm_delete(cx),
            "delete" if self.loc == Location::Trash => self.confirm_delete(cx),
            "delete" => self.trash_targets(cx),
            "escape" => self.escape(cx),
            "space" if !self.filtering => self.toggle_panel(),
            "a" if m.control => self.select_all(),
            "c" if m.control && shift => self.run(Act::CopyPath, window, cx),
            "c" if m.control => self.copy_to_clip(false, cx),
            "x" if m.control => self.copy_to_clip(true, cx),
            "v" if m.control => self.paste(cx),
            "z" if m.control => self.undo_last(cx),
            "h" if m.control => self.toggle_hidden(),
            "f" if m.control => self.open_search(window, cx),
            "l" if m.control => {
                let text = self.cwd().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| fsops::home().to_string_lossy().into_owned());
                let len = text.len();
                self.begin_edit(Edit::Path, text, Some(0..len), window, cx);
            }
            "n" if m.control && shift => self.create(true, window, cx),
            "n" if m.control && m.alt => self.create(false, window, cx),
            "1" if m.control => self.set_view(FolderView { view: View::List, ..self.fv }),
            "2" if m.control => self.set_view(FolderView { view: View::Grid, ..self.fv }),
            "i" if m.control => self.toggle_panel(),
            "/" if !self.filtering => self.filtering = true,
            "~" if !self.filtering => self.begin_edit(Edit::Path, "~/".into(), None, window, cx),
            _ => {
                let Some(c) = typed else { return };
                if c == " " && !self.filtering {
                    return;
                }
                self.filtering = true;
                self.filter.push_str(&c);
                self.refilter(None);
                self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Esc peels one layer: filter, selection, preview.
    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.filtering {
            self.filter.clear();
            self.filtering = false;
            let keep = self.cursor_entry().map(|e| e.path.clone());
            self.refilter(keep);
            self.reveal();
        } else if self.search.is_some() {
            self.close_search(cx);
        } else if self.panel.open {
            self.toggle_panel();
        } else {
            self.selected.clear();
        }
    }

    pub fn toggle_panel(&mut self) {
        if self.panel.open {
            self.hide_panel();
        } else {
            self.show_panel();
        }
        self.prefs.preview = self.panel.open;
        self.prefs.save();
    }

    /// Steps every spring of the window. Returns when to draw again: `Some(0.0)` at the next
    /// vsync, `Some(s)` after `s` seconds (Lean draws a step every `LEAN_DT`), `None` at rest.
    /// On Lean every step is paced to at most `LEAN_DT`, so a slow frame is one step of the
    /// motion rather than its end.
    fn animate(&mut self) -> Option<f32> {
        let mode = motion::mode();
        let reduce = mode.reduce;
        let raw = self.clock.tick();
        let mut moving = self.panel_step(raw, mode);
        let dt = os_ui::reveal::paced(raw, mode);
        if let Some(m) = self.menu.as_mut() {
            moving |= m.step(dt, reduce);
        }
        if let Some(d) = self.dialog.as_mut() {
            moving |= d.pop.step(dt, reduce);
        }
        if let Some(j) = self.job.as_mut() {
            moving |= j.bar.step(dt, reduce);
        }
        if !moving {
            self.clock.rest();
            return None;
        }
        Some(if mode.lean { os_ui::reveal::LEAN_DT } else { 0.0 })
    }
}

impl gpui::Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        self.sync_panel(cx);
        match self.animate() {
            Some(s) if s <= 0.0 => window.request_animation_frame(),
            Some(s) if !self.wake_pending => {
                self.wake_pending = true;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs_f32(s)).await;
                    let _ = this.update(cx, |v, cx| {
                        v.wake_pending = false;
                        cx.notify();
                    });
                })
                .detach();
            }
            _ => {}
        }
        self.render_root(window, cx)
    }
}

/// Start location from the first CLI argument (a file is selected in its folder); default $HOME.
fn start_location() -> (PathBuf, Option<PathBuf>) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The first argument that is not an option (nor the value of --class).
    let arg = args.iter().enumerate().find(|(i, a)| !a.starts_with("--") && (*i == 0 || args[i - 1] != "--class")).map(|(_, a)| a.clone());
    if let Some(a) = arg {
        let a = a.strip_prefix("file://").map(|s| fsops::uri_decode(s).to_string_lossy().into_owned()).unwrap_or(a);
        let p = PathBuf::from(&a);
        let p = if p.is_absolute() { p } else { std::env::current_dir().unwrap_or_else(|_| fsops::home()).join(p) };
        let p = std::fs::canonicalize(&p).unwrap_or(p);
        if p.is_dir() {
            return (p, None);
        }
        if p.exists() {
            if let Some(parent) = p.parent() {
                return (parent.to_path_buf(), Some(p.clone()));
            }
        }
        eprintln!("os-files: no such directory: {a}");
    }
    (fsops::home(), None)
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "usage: os-files [--class NAME] [--run] [DIRECTORY | FILE]\n  Opens the file manager at DIRECTORY (default: $HOME); a FILE is selected in its folder.\n  --run runs FILE when it is a program (asking first when it is not executable).\n  --class sets the Wayland app id (default os-files)."
        );
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let (start, select) = start_location();
    let args: Vec<String> = std::env::args().collect();
    // `--run FILE` (os-run.desktop: what xdg-open does with a program): the file is shown in its
    // folder and run through the same gate as a double click.
    let run = args.iter().any(|a| a == "--run").then(|| select.clone()).flatten();
    let app_id = args.iter().position(|a| a == "--class").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| "os-files".into());
    gpui_platform::application().run(move |cx: &mut App| {
        // A theme change in Settings redraws every window at once (look.rs).
        os_ui::look::watch(cx);
        os_ui::input::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1120.0), px(700.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Files".into()), ..Default::default() }),
            app_id: Some(app_id.clone()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| Files::new(start.clone(), select.clone(), window, cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            view.update(cx, |this, cx| {
                if let Some(path) = run.clone() {
                    if program::inspect(&path).is_some() {
                        this.run_program(path, None, cx);
                    }
                }
                // Drives may have come or gone while the window was in the background.
                cx.observe_window_activation(window, |this: &mut Files, window, cx| {
                    if window.is_window_active() {
                        this.refresh_drives(cx);
                    }
                    cx.notify();
                })
                .detach();
            });
            view
        })
        .expect("could not open the files window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
