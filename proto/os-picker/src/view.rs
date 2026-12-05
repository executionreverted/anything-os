//! The picker sheet: a head with the title and the close key, a path bar (up, crumbs that turn into
//! a path field, the typed filter, hidden files), the places column beside the list in os-files'
//! look, and a foot with the filters (or the name to save under) and the keys. The folder is read on
//! a worker thread; the model (model.rs) decides what every key and click does.
use crate::fsops::{self, Entry, SortKey};
use crate::i18n::{t, tf};
use crate::model::{self, Act, Browser, Filter, Memory, Mode, SaveStep};
use crate::places::{self, Group, Place};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, Rgba, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window,
};
use os_ui::icons::{icon, tip, Icon};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::kit::{self, Key};
use os_ui::{dotmatrix, style};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// os-files' measures: list rows, the column head, the size and modified columns.
const ROW_H: f32 = 30.0;
const COLS_H: f32 = 28.0;
const SIZE_W: f32 = 76.0;
const MODIFIED_W: f32 = 116.0;
/// The places column (os-files' sidebar is 196; the sheet is narrower than a window).
const PLACES_W: f32 = 184.0;
/// The sheet's largest size and its margin to the window's edges.
const SHEET_W: f32 = 920.0;
const SHEET_H: f32 = 620.0;
const SHEET_MARGIN: f32 = 24.0;
/// Below these list widths the modified, then the size column give way.
const MODIFIED_MIN: f32 = 470.0;
const SIZE_MIN: f32 = 330.0;
/// The foot (a well of filters or the name field, and the keys).
const FOOT_H: f32 = 56.0;
/// The fields' words: the crumbs' sans 13.
const FIELD_TEXT: f32 = 13.0;
const FIELD_LINE: f32 = 20.0;

/// What the caller asks for.
#[derive(Clone, Debug)]
pub struct Options {
    pub mode: Mode,
    pub title: Option<String>,
    pub filters: Vec<Filter>,
    pub start: Option<PathBuf>,
    /// Save mode: the name proposed.
    pub name: String,
    /// The primary key's words instead of Open / Save ("Add clips").
    pub action: Option<String>,
    /// The memory file (under the app's state folder) and the purpose remembered in it.
    pub memory: Option<(PathBuf, String)>,
}

impl Options {
    fn of(mode: Mode) -> Options {
        Options { mode, title: None, filters: Vec::new(), start: None, name: String::new(), action: None, memory: None }
    }
    /// One file.
    pub fn open() -> Options {
        Options::of(Mode::Open)
    }
    /// One or more files.
    pub fn open_many() -> Options {
        Options::of(Mode::OpenMany)
    }
    /// A folder.
    pub fn folder() -> Options {
        Options::of(Mode::Folder)
    }
    /// A name to save under, `name` proposed.
    pub fn save(name: impl Into<String>) -> Options {
        Options { name: name.into(), ..Options::of(Mode::Save) }
    }
    pub fn title(mut self, title: impl Into<String>) -> Options {
        self.title = Some(title.into());
        self
    }
    /// A kind of file offered (the first is chosen; "All files" is always added).
    pub fn filter(mut self, f: Filter) -> Options {
        self.filters.push(f);
        self
    }
    pub fn start(mut self, dir: impl Into<PathBuf>) -> Options {
        self.start = Some(dir.into());
        self
    }
    pub fn action(mut self, words: impl Into<String>) -> Options {
        self.action = Some(words.into());
        self
    }
    /// Remembers the last folder for `key` (and the recent folders) in `file`, a small JSON under the
    /// app's own state folder.
    pub fn remember(mut self, file: impl Into<PathBuf>, key: impl Into<String>) -> Options {
        self.memory = Some((file.into(), key.into()));
        self
    }
}

/// What the picker ends with.
#[derive(Clone, Debug, PartialEq)]
pub enum PickerEvent {
    Picked(Vec<PathBuf>),
    Cancelled,
}

impl PickerEvent {
    /// The picked paths, None when cancelled.
    pub fn paths(&self) -> Option<Vec<PathBuf>> {
        match self {
            PickerEvent::Picked(p) => Some(p.clone()),
            PickerEvent::Cancelled => None,
        }
    }
}

/// Opens a picker over the caller's window and takes the keyboard. `done` gets the paths (None when
/// cancelled): drop the picker there and focus your own view again. Keep the entity in an `Option`,
/// render it as the root's last child (`.children(self.picker.clone())`), and let your own key
/// handler return early while it is open (its text fields pass typed keys on).
pub fn open<T: 'static>(opts: Options, window: &mut Window, cx: &mut Context<T>, done: impl Fn(&mut T, Option<Vec<PathBuf>>, &mut Window, &mut Context<T>) + 'static) -> Entity<Picker> {
    let picker = cx.new(|cx| Picker::new(opts, window, cx));
    cx.subscribe_in(&picker, window, move |this, _p, ev: &PickerEvent, window, cx| done(this, ev.paths(), window, cx)).detach();
    let focus = picker.read(cx).focus.clone();
    window.focus(&focus, cx);
    // Saving starts in the name field, its stem selected.
    if picker.read(cx).opts.mode == Mode::Save {
        picker.update(cx, |p, cx| p.focus_name(window, cx));
    }
    picker
}

/// The picker sheet. Make one with [`open`].
pub struct Picker {
    opts: Options,
    pub(crate) browser: Browser,
    pub(crate) places: Vec<Place>,
    memory: Memory,
    focus: FocusHandle,
    path: Entity<TextInput>,
    name: Entity<TextInput>,
    pub(crate) editing_path: bool,
    pub(crate) loading: bool,
    /// The folder could not be read.
    unreadable: bool,
    /// A short notice in the foot (an i18n key's words).
    pub(crate) notice: Option<String>,
    /// Save mode: the existing file a second save replaces.
    pub(crate) confirm: Option<PathBuf>,
    gen: u64,
    scroll: UniformListScrollHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PickerEvent> for Picker {}

impl Focusable for Picker {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn transparent() -> Rgba {
    Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }
}

impl Picker {
    fn new(opts: Options, window: &mut Window, cx: &mut Context<Self>) -> Picker {
        let home = fsops::home();
        let memory = opts.memory.as_ref().map(|(f, _)| Memory::load(f)).unwrap_or_default();
        let start = opts
            .start
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| opts.memory.as_ref().and_then(|(_, k)| memory.start(k)))
            .unwrap_or_else(|| places::default_start(&home, opts.filters.first()));
        let path = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("ph_path"));
            i.set_single_line(cx);
            i.set_text_style(style::sans(), FIELD_TEXT, FIELD_LINE, cx);
            i
        });
        let name = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("ph_name"));
            i.set_single_line(cx);
            i.set_text_style(style::sans(), FIELD_TEXT, FIELD_LINE, cx);
            i
        });
        if !opts.name.is_empty() {
            let n = opts.name.clone();
            name.update(cx, |i, cx| i.replace_text(n, cx));
        }
        let subs = vec![
            cx.subscribe_in(&path, window, |this, _i, ev: &TextInputEvent, window, cx| this.on_path(ev, window, cx)),
            cx.subscribe_in(&name, window, |this, _i, ev: &TextInputEvent, window, cx| this.on_name(ev, window, cx)),
        ];
        let places = places::places(&home, &memory.recent);
        let mut p = Picker {
            browser: Browser::new(opts.mode, start.clone(), opts.filters.clone()),
            opts,
            places,
            memory,
            focus: cx.focus_handle(),
            path,
            name,
            editing_path: false,
            loading: false,
            unreadable: false,
            notice: None,
            confirm: None,
            gen: 0,
            scroll: UniformListScrollHandle::new(),
            _subs: subs,
        };
        p.go(start, None, cx);
        p
    }

    // ------------------------------------------------------------------ the folder

    /// Lists `dir` on a worker thread; the cursor goes to `focus` once it is read.
    pub fn go(&mut self, dir: PathBuf, focus: Option<PathBuf>, cx: &mut Context<Self>) {
        self.gen += 1;
        let gen = self.gen;
        self.loading = true;
        self.notice = None;
        self.confirm = None;
        let read = dir.clone();
        let (sort, desc) = (self.browser.sort, self.browser.desc);
        cx.spawn(async move |this, cx| {
            // Sorted on the worker too: the UI thread's sort of an already sorted list is one pass.
            let listed = cx
                .background_executor()
                .spawn(async move {
                    list(&read).map(|mut v| {
                        fsops::sort(&mut v, sort, desc);
                        v
                    })
                })
                .await;
            let _ = this.update(cx, |p, cx| {
                if p.gen == gen {
                    p.listed(dir, listed, focus);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Lists `dir` now (the shots).
    #[cfg(test)]
    pub(crate) fn go_now(&mut self, dir: PathBuf) {
        self.gen += 1;
        let listed = list(&dir);
        self.listed(dir, listed, None);
    }

    fn listed(&mut self, dir: PathBuf, listed: std::io::Result<Vec<Entry>>, focus: Option<PathBuf>) {
        self.loading = false;
        self.unreadable = listed.is_err();
        self.browser.set_entries(dir, listed.unwrap_or_default(), focus);
        if let Some(c) = self.browser.cursor {
            self.scroll.scroll_to_item(c, ScrollStrategy::Center);
        } else {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        let here = self.browser.dir.clone();
        if let Some(parent) = here.parent() {
            self.go(parent.to_path_buf(), Some(here), cx);
        }
    }

    // ------------------------------------------------------------------ acts

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::None => return,
            Act::Redraw => {}
            Act::Enter(dir) => self.go(dir, None, cx),
            Act::Up => self.up(cx),
            Act::Pick(paths) => self.finish(paths, cx),
            Act::Save(name) => {
                self.name.update(cx, |i, cx| i.replace_text(name.clone(), cx));
                self.save(&name, window, cx);
            }
            Act::Name(dir, name) => {
                self.name.update(cx, |i, cx| i.replace_text(name, cx));
                self.end_path(window, cx);
                self.go(dir, None, cx);
                self.focus_name(window, cx);
            }
            Act::Cancel => cx.emit(PickerEvent::Cancelled),
            Act::EditPath => self.begin_path(window, cx),
            Act::FocusName => self.focus_name(window, cx),
        }
        if let Some(c) = self.browser.cursor {
            self.scroll.scroll_to_item(c, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Ends with these paths: the folder is remembered, then the caller hears of them.
    fn finish(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if let Some((file, key)) = &self.opts.memory {
            // The folder the pick was made in (a chosen folder's own parent, so it is in view next time).
            let dir = paths[0].parent().map(Path::to_path_buf).unwrap_or_else(|| self.browser.dir.clone());
            self.memory.remember(key, &dir);
            let _ = self.memory.save(file);
        }
        cx.emit(PickerEvent::Picked(paths));
    }

    /// Save mode: checks the name; an existing file asks first, a second save replaces it.
    pub(crate) fn save(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let check = model::save_check(&self.browser.dir, name, self.browser.current_filter());
        match model::save_step(&mut self.confirm, check) {
            SaveStep::None => {}
            SaveStep::Pick(p) => self.finish(vec![p], cx),
            SaveStep::Ask(_) => self.notice = None,
            SaveStep::Enter(dir) => {
                self.name.update(cx, |i, cx| i.replace_text(String::new(), cx));
                self.go(dir, None, cx);
                self.focus_name(window, cx);
            }
            SaveStep::Error(k) => self.notice = Some(t(k).to_string()),
        }
        cx.notify();
    }

    /// The primary key.
    fn primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opts.mode == Mode::Save {
            let name = self.name.read(cx).text().to_string();
            self.save(&name, window, cx);
        } else {
            let act = self.browser.choose();
            self.act(act, window, cx);
        }
    }

    // ------------------------------------------------------------------ fields

    pub(crate) fn begin_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut text = self.browser.dir.to_string_lossy().into_owned();
        if !text.ends_with('/') {
            text.push('/');
        }
        self.editing_path = true;
        self.path.update(cx, |i, cx| i.set_text(text, window, cx));
        let fh = self.path.focus_handle(cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    fn end_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_path {
            self.editing_path = false;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn focus_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opts.mode == Mode::Save {
            let fh = self.name.focus_handle(cx);
            window.focus(&fh, cx);
            // The name without its extension is selected, ready to be typed over.
            let text = self.name.read(cx).text().to_string();
            let stem = text.rfind('.').filter(|&i| i > 0).unwrap_or(text.len());
            self.name.update(cx, |i, cx| i.select_range(0..stem, window, cx));
        }
    }

    fn on_path(&mut self, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Submit(text) => match self.browser.path_submit(text) {
                Ok(act @ Act::Enter(_)) => {
                    self.end_path(window, cx);
                    self.act(act, window, cx);
                }
                Ok(act) => self.act(act, window, cx),
                Err(k) => {
                    self.notice = Some(t(k).to_string());
                    cx.notify();
                }
            },
            TextInputEvent::Cancel => self.end_path(window, cx),
            TextInputEvent::Changed => {
                if self.notice.take().is_some() {
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn on_name(&mut self, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Submit(text) => {
                let text = text.clone();
                self.save(&text, window, cx);
            }
            TextInputEvent::Cancel => cx.emit(PickerEvent::Cancelled),
            TextInputEvent::Changed => {
                let asked = self.confirm.take().is_some();
                let noted = self.notice.take().is_some();
                if asked || noted {
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    /// Tab in the path field completes the name after the last `/`.
    fn complete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.path.read(cx).text().to_string();
        if let Some(done) = model::complete(&text, &self.browser.dir, self.opts.mode == Mode::Folder) {
            self.path.update(cx, |i, cx| i.set_text(done, window, cx));
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        // A field has the keyboard: it types; Tab completes the path, or leaves the name for the list.
        if self.path.focus_handle(cx).is_focused(window) {
            if key == "tab" {
                self.complete(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.name.focus_handle(cx).is_focused(window) {
            if key == "tab" {
                window.focus(&self.focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        cx.stop_propagation();
        if self.loading && !matches!(key, "escape" | "l" | "backspace") {
            return;
        }
        let typed = ks.key_char.as_deref().filter(|_| !m.control && !m.alt && !m.platform);
        let act = self.browser.key(key, m.control, m.alt, m.shift, typed);
        self.act(act, window, cx);
    }

    // ------------------------------------------------------------------ drawing

    fn title(&self) -> String {
        self.opts.title.clone().unwrap_or_else(|| {
            t(match self.opts.mode {
                Mode::Open => "t_open",
                Mode::OpenMany => "t_open_many",
                Mode::Folder => "t_folder",
                Mode::Save => "t_save",
            })
            .to_string()
        })
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> Div {
        let dir = self.browser.dir.clone();
        let can_up = dir.parent().is_some();
        let crumbs: AnyElement = if self.editing_path {
            kit::sunken()
                .flex_1()
                .min_w_0()
                .h(px(kit::m::FIELD_H))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(kit::m::FIELD_R))
                .border_color(style::edge_lit())
                .child(icon(Icon::FolderInput, kit::m::ICON_SMALL, style::muted()))
                .child(div().flex_1().min_w_0().child(self.path.clone()))
                .into_any_element()
        } else {
            self.render_crumbs(&dir, cx)
        };
        let typed = (!self.browser.typed.is_empty()).then(|| {
            div()
                .id("picker-typed")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .max_w(px(160.0))
                .px(px(8.0))
                .rounded(px(8.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge_lit())
                .cursor_pointer()
                .tooltip(tip(t("clear_filter")))
                .child(icon(Icon::Search, kit::m::ICON_SMALL, style::muted()))
                .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(self.browser.typed.clone()))
                .on_click(cx.listener(|this, _e, _w, cx| {
                    this.browser.typed.clear();
                    this.browser.refilter(None);
                    cx.notify();
                }))
        });
        let hidden = self.browser.show_hidden;
        div()
            .flex_none()
            .h(px(kit::m::HEADER_H))
            .px(px(kit::m::STRIP_PX))
            .flex()
            .items_center()
            .gap(px(kit::m::STRIP_GAP))
            .child(Key::new("picker-up", Icon::ArrowUp, t("up")).keys("BACKSPACE").enabled(can_up).el().when(can_up, |d| d.on_click(cx.listener(|this, _e, _w, cx| this.up(cx)))))
            .child(crumbs)
            .children(typed)
            .child(
                Key::new("picker-hidden", if hidden { Icon::Eye } else { Icon::EyeOff }, t(if hidden { "hide_hidden" } else { "show_hidden" }))
                    .keys("CTRL H")
                    .on(hidden)
                    .el()
                    .on_click(cx.listener(|this, _e, _w, cx| {
                        this.browser.toggle_hidden();
                        cx.notify();
                    })),
            )
    }

    /// os-files' crumbs: home or the root as an icon, then the folders; a click on a crumb opens it,
    /// a click on the free part edits the path as text.
    fn render_crumbs(&self, dir: &Path, cx: &mut Context<Self>) -> AnyElement {
        let home = fsops::home();
        let mut crumbs: Vec<(String, PathBuf, Option<Icon>)> = Vec::new();
        let rest = if let Ok(rel) = dir.strip_prefix(&home) {
            crumbs.push((String::new(), home.clone(), Some(Icon::Home)));
            rel.to_path_buf()
        } else {
            crumbs.push((String::new(), PathBuf::from("/"), Some(Icon::HardDrive)));
            dir.strip_prefix("/").map(Path::to_path_buf).unwrap_or_default()
        };
        let mut acc = crumbs[0].1.clone();
        for c in rest.components() {
            acc.push(c);
            crumbs.push((c.as_os_str().to_string_lossy().into_owned(), acc.clone(), None));
        }
        // Long paths keep the root and their last folders.
        const KEEP: usize = 5;
        let n = crumbs.len();
        let skip = if n > KEEP { 1..n - (KEEP - 1) } else { 0..0 };
        let last = n - 1;
        let mut row = div()
            .id("picker-crumbs")
            .flex_1()
            .min_w_0()
            .h(px(kit::m::FIELD_H))
            .px(px(4.0))
            .flex()
            .items_center()
            .gap(px(1.0))
            .overflow_hidden()
            .rounded(px(kit::m::FIELD_R))
            .cursor_text()
            .hover(|s| s.bg(style::bg()))
            .tooltip(tip(t("path")));
        let mut first = true;
        for (i, (name, path, ic)) in crumbs.into_iter().enumerate() {
            if skip.contains(&i) {
                if i == skip.start {
                    row = row.child(icon(Icon::ChevronRight, 14.0, style::faint()).flex_none()).child(div().flex_none().px(px(4.0)).text_color(style::faint()).child("…"));
                }
                continue;
            }
            if !first {
                row = row.child(icon(Icon::ChevronRight, 14.0, style::faint()).flex_none());
            }
            first = false;
            let is_last = i == last;
            let ink = if is_last { style::text() } else { style::muted() };
            let crumb = div()
                .id(SharedString::from(format!("picker-crumb-{i}")))
                .h(px(26.0))
                .px(px(7.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .when(is_last, |d| d.flex_shrink(1.0).min_w_0())
                .when(!is_last, |d| d.flex_none())
                .when_some(ic, |d, ic| d.child(icon(ic, 14.0, ink).flex_none()))
                .when(!name.is_empty(), |d| {
                    d.child(
                        div()
                            .font_family(style::sans())
                            .text_size(px(13.0))
                            .text_color(ink)
                            .when(is_last, |d| d.font_weight(FontWeight::MEDIUM).min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis_middle())
                            .when(!is_last, |d| d.max_w(px(160.0)).truncate())
                            .child(name),
                    )
                })
                .on_click(cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                    this.go(path.clone(), None, cx);
                    cx.stop_propagation();
                }));
            row = row.child(crumb);
        }
        row.child(div().flex_1().h_full())
            .on_click(cx.listener(|this, _e, window, cx| this.begin_path(window, cx)))
            .into_any_element()
    }

    /// The places column, os-files' sidebar: sections of rows, the folder shown latched.
    fn render_places(&self, cx: &mut Context<Self>) -> AnyElement {
        let here = self.browser.dir.clone();
        let mut col = div().id("picker-places").w(px(PLACES_W)).flex_none().h_full().flex().flex_col().gap(px(2.0)).overflow_y_scroll();
        for (group, key) in [(Group::Places, "places"), (Group::Drives, "drives"), (Group::Recent, "recent")] {
            let rows: Vec<(usize, &Place)> = self.places.iter().enumerate().filter(|(_, p)| p.group == group).collect();
            if rows.is_empty() {
                continue;
            }
            col = col.child(kit::label(t(key), style::faint()).px(px(10.0)).pt(px(if group == Group::Places { 4.0 } else { 14.0 })).pb(px(6.0)));
            for (i, p) in rows {
                let active = p.path == here;
                let ink = if active { style::text() } else { style::muted() };
                let path = p.path.clone();
                col = col.child(
                    div()
                        .id(SharedString::from(format!("picker-place-{i}")))
                        .flex_none()
                        .h(px(ROW_H))
                        .px(px(10.0))
                        .rounded(px(kit::m::KEY_R))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .cursor_pointer()
                        .when(active, |d| d.bg(style::key()))
                        .hover(|s| s.bg(style::key_hover()))
                        .when(p.group != Group::Places, |d| d.tooltip(tip(fsops::display_path(&p.path))))
                        .child(icon(p.icon, kit::m::ICON, ink))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(style::sans())
                                .text_size(px(13.0))
                                .text_color(ink)
                                .when(active, |d| d.font_weight(FontWeight::MEDIUM))
                                .child(p.name.clone()),
                        )
                        .on_click(cx.listener(move |this, _e, window, cx| {
                            this.end_path(window, cx);
                            this.go(path.clone(), None, cx);
                        })),
                );
            }
        }
        col.into_any_element()
    }

    fn columns(list_w: f32) -> (bool, bool) {
        (list_w >= SIZE_MIN, list_w >= MODIFIED_MIN)
    }

    fn render_list(&mut self, list_w: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (show_size, show_mod) = Self::columns(list_w);
        let body: AnyElement = if self.loading && self.browser.entries.is_empty() {
            kit::loading(t("loading"), window).into_any_element()
        } else if self.unreadable {
            kit::failed(t("unreadable"), fsops::display_path(&self.browser.dir), None).into_any_element()
        } else if self.browser.visible.is_empty() && !self.browser.typed.is_empty() {
            kit::empty(dotmatrix::FILES, t("no_match"), t("no_match_hint"), None).into_any_element()
        } else if self.browser.visible.is_empty() {
            let hint = match self.opts.mode {
                Mode::Folder => t("empty_folder_hint"),
                _ if self.browser.current_filter().is_all() => "",
                _ => t("empty_hint"),
            };
            kit::empty(dotmatrix::FILES, t("empty"), hint, None).into_any_element()
        } else {
            gpui::uniform_list("picker-list", self.browser.visible.len(), cx.processor(move |this, range: Range<usize>, _window, cx| this.rows(range, show_size, show_mod, cx)))
                .track_scroll(&self.scroll)
                .flex_1()
                .pt(px(4.0))
                .into_any_element()
        };
        let (sort, desc) = (self.browser.sort, self.browser.desc);
        let col = |id: &'static str, key: &'static str, k: SortKey, w: Option<f32>, cx: &mut Context<Self>| {
            let on = sort == k;
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(4.0))
                .when_some(w, |d, w| d.flex_none().w(px(w)).justify_end())
                .when(w.is_none(), |d| d.flex_1())
                .cursor_pointer()
                .child(kit::label(t(key), if on { style::text() } else { style::faint() }))
                .when(on, |d| d.child(icon(if desc { Icon::ArrowDown } else { Icon::ArrowUp }, 12.0, style::text())))
                .on_click(cx.listener(move |this, _e, _w, cx| {
                    this.browser.set_sort(k);
                    cx.notify();
                }))
        };
        kit::pane()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .p(px(6.0))
            .child(
                div()
                    .h(px(COLS_H))
                    .flex_none()
                    .px(px(11.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .border_b_1()
                    .border_color(style::edge())
                    .child(div().w(px(16.0)).flex_none())
                    .child(col("picker-col-name", "name", SortKey::Name, None, cx))
                    .when(show_size, |d| d.child(col("picker-col-size", "size", SortKey::Size, Some(SIZE_W), cx)))
                    .when(show_mod, |d| d.child(col("picker-col-mod", "modified", SortKey::Modified, Some(MODIFIED_W), cx))),
            )
            .child(body)
            .into_any_element()
    }

    fn rows(&mut self, range: Range<usize>, show_size: bool, show_mod: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        range
            .filter_map(|vis| {
                let e = self.browser.entry(vis)?.clone();
                let selected = self.browser.selected.contains(&e.path);
                let cursor = self.browser.cursor == Some(vis);
                let size = if e.is_dir { String::new() } else { fsops::human_size(e.size) };
                let modified = e.modified.map(fsops::format_time).unwrap_or_default();
                Some(
                    div()
                        .id(SharedString::from(format!("picker-row-{vis}")))
                        .w_full()
                        .h(px(ROW_H))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(if cursor { style::edge_lit() } else { transparent() })
                        .when(selected, |d| d.bg(style::key_hover()))
                        .when(!selected, |d| d.hover(|s| s.bg(style::key())))
                        .child(icon(e.kind.icon(), 16.0, if selected || e.is_dir { style::text() } else { style::muted() }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis_middle()
                                        .font_family(style::sans())
                                        .text_size(px(13.0))
                                        .text_color(if e.hidden { style::muted() } else { style::text() })
                                        .child(e.name.clone()),
                                )
                                .when(e.is_link, |d| d.child(icon(Icon::Link, 14.0, style::faint()))),
                        )
                        .when(show_size, |d| d.child(kit::label(size, style::muted()).flex_none().w(px(SIZE_W)).text_right()))
                        .when(show_mod, |d| d.child(kit::label(modified, style::faint()).flex_none().w(px(MODIFIED_W)).text_right()))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            if this.loading {
                                return;
                            }
                            this.end_path(window, cx);
                            window.focus(&this.focus, cx);
                            let m = ev.modifiers();
                            let act = this.browser.click(vis, m.control, m.shift, ev.click_count());
                            // Save mode: a click on a file proposes its name.
                            if this.opts.mode == Mode::Save {
                                if let Some(e) = this.browser.entry(vis).filter(|e| !e.is_dir) {
                                    let n = e.name.clone();
                                    this.name.update(cx, |i, cx| i.replace_text(n, cx));
                                    this.confirm = None;
                                }
                            }
                            this.act(act, window, cx);
                        }))
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn render_foot(&self, cx: &mut Context<Self>) -> Div {
        let b = &self.browser;
        let mode = self.opts.mode;
        // The filter steps aside while a question or notice needs the line, so it reads whole.
        let filters = (mode != Mode::Folder && b.filters.len() > 1 && self.confirm.is_none() && self.notice.is_none()).then(|| {
            let segs = b.filters.iter().map(|f| kit::Seg::Text(SharedString::from(f.name.clone()))).collect();
            let picker = cx.entity().downgrade();
            div().flex_none().w(px((b.filters.len() as f32 * 110.0).min(330.0))).child(kit::choice("picker-filter", segs, Some(b.filter), true, move |i, _w, cx| {
                let _ = picker.update(cx, |p, cx| {
                    p.browser.set_filter(*i);
                    cx.notify();
                });
            }))
        });
        let name_field = (mode == Mode::Save).then(|| {
            div()
                .flex_1()
                .min_w(px(160.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(kit::label(t("file_name"), style::faint()).flex_none())
                .child(kit::sunken().flex_1().min_w_0().h(px(kit::m::FIELD_H)).px(px(10.0)).flex().items_center().child(div().flex_1().min_w_0().child(self.name.clone())))
        });
        // The line between: a notice, the replace question, or how many are selected.
        let note: Option<(String, Rgba)> = if let Some(n) = &self.notice {
            Some((n.clone(), style::red())) // red: NEEDS-YOU (the typed path or name can't be used)
        } else if let Some(p) = &self.confirm {
            Some((format!("“{}” {}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), t("exists")), style::text()))
        } else if mode.multi() && b.selected.len() > 1 {
            Some((tf("n_selected", b.picked_files().len()), style::muted()))
        } else {
            None
        };
        let (words, enabled): (String, bool) = match mode {
            Mode::Save if self.confirm.is_some() => (t("replace").to_string(), true),
            Mode::Save => (self.opts.action.clone().unwrap_or_else(|| t("save").to_string()), true),
            Mode::Folder => match b.chosen_folder() {
                Some(e) => (format!("{} “{}”", t("choose"), e.name), true),
                None => (self.opts.action.clone().unwrap_or_else(|| t("choose_here").to_string()), !self.unreadable),
            },
            Mode::Open | Mode::OpenMany => (self.opts.action.clone().unwrap_or_else(|| t("open").to_string()), !b.picked_files().is_empty()),
        };
        let primary = kit::text_key("picker-go", Some(if mode == Mode::Folder { Icon::FolderOpen } else { Icon::Check }), words, true)
            .when(!enabled, |d| d.opacity(0.5).cursor_default())
            .when(enabled, |d| d.on_click(cx.listener(|this, _e, window, cx| this.primary(window, cx))));
        div()
            .flex_none()
            .h(px(FOOT_H))
            .px(px(kit::m::SECTION_PAD))
            .flex()
            .items_center()
            .gap(px(10.0))
            .border_t_1()
            .border_color(style::edge())
            .children(name_field)
            .children(filters)
            .child(match note {
                Some((text, ink)) => kit::label(text, ink).flex_1().min_w_0().truncate(),
                None => div().flex_1().min_w_0(),
            })
            .child(kit::text_key("picker-cancel", None, t("cancel"), false).on_click(cx.listener(|_this, _e, _w, cx| cx.emit(PickerEvent::Cancelled))))
            .child(primary)
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let w = (vw - SHEET_MARGIN * 2.0).min(SHEET_W).max(320.0);
        let h = (vh - SHEET_MARGIN * 2.0).min(SHEET_H).max(300.0);
        // Narrow windows lose the places column first.
        let places = w >= 640.0;
        let list_w = w - kit::m::BODY_PAD * 2.0 - if places { PLACES_W + kit::m::BODY_PAD } else { 0.0 };
        let (scrim, body) = kit::sheet("os-picker", w, 1.0);
        let title = self.title();
        let close = cx.listener(|_this, _e: &ClickEvent, _w, cx| cx.emit(PickerEvent::Cancelled));
        let list = self.render_list(list_w, window, cx);
        scrim
            .key_context("OsPicker")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.emit(PickerEvent::Cancelled)))
            .child(
                body.h(px(h))
                    .overflow_hidden()
                    .child(kit::sheet_head(title, t("close"), close))
                    .child(self.render_bar(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .px(px(kit::m::BODY_PAD))
                            .pb(px(kit::m::BODY_PAD))
                            .flex()
                            .gap(px(kit::m::BODY_PAD))
                            .when(places, |d| d.child(self.render_places(cx)))
                            .child(list),
                    )
                    .child(self.render_foot(cx)),
            )
    }
}

/// Reads a folder (unsorted, no item counts: a big folder stays quick). Runs on a worker thread.
pub(crate) fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    Ok(std::fs::read_dir(dir)?.flatten().filter_map(|e| fsops::entry_of(&e.path())).collect())
}
