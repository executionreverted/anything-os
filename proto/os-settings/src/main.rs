//! os-settings: system settings of the LLM-first OS.
//!
//! Search first: the window opens on a search field (typing goes there) above a grid of section
//! keys. Typing lists matching sections and settings, and settings change right in the results.
//! Opening a section morphs its key into the page (os-ui springs); Esc morphs back. Frames run only
//! while a morph moves; otherwise the window redraws only when state changes.
//!
//! Every system call runs on the background executor and comes back with one notify. Sections that
//! mirror live state (sound, network, bluetooth, power) re-read it on a slow timer only while open,
//! and redraw only when the snapshot differs.
//!
//! `os-settings <section id>` (or OS_SETTINGS_SECTION) opens a section directly; any other argument
//! starts a search with it.
mod account;
mod agent;
mod apps;
mod audio;
mod bt;
mod catalog;
mod firewall;
mod grants;
mod i18n;
mod keyboard;
mod notify;
mod power;
mod prefs;
mod sections;
mod snapshots;
mod sys;
mod theme;
mod timedate;
mod ui;
mod wifi;

use catalog::{Hit, SECTIONS};
use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, ClickEvent, Context, FocusHandle, KeyDownEvent, ScrollHandle, SharedString, Task, TitlebarOptions, Window,
    WindowBounds, WindowOptions,
};
use i18n::Upper;
use os_ui::icons::{icon, tip, Icon};
use os_ui::motion::{Animated, Clock, Preset, RectSpring, Spring};
use os_ui::{chrome, style};
use sections::picker::Picker;
use sections::Nav;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

pub const HEADER_H: f32 = 44.0;
/// Home layout (relative to the area under the header).
const PAD: f32 = 24.0;
const SEARCH_H: f32 = 52.0;
const GRID_Y: f32 = 20.0 + SEARCH_H + 20.0;
const TILE_H: f32 = 92.0;
const GAP: f32 = 10.0;
const TILE_MIN_W: f32 = 168.0;

pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(v) => Some(v),
            _ => None,
        }
    }
}

impl<T: PartialEq> Load<T> {
    /// Replaces the value; false when it is the same as before (no redraw needed).
    pub fn replace(&mut self, v: T) -> bool {
        if matches!(self, Load::Ready(old) if *old == v) {
            return false;
        }
        *self = Load::Ready(v);
        true
    }
}

impl<T, E: std::fmt::Display> From<Result<T, E>> for Load<T> {
    fn from(r: Result<T, E>) -> Self {
        match r {
            Ok(v) => Load::Ready(v),
            Err(e) => Load::Failed(e.to_string()),
        }
    }
}

impl std::fmt::Display for sys::CmdErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

/// Text field that currently receives typing (the home search has its own buffer).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field {
    Password,
    HiddenSsid,
    AgentCmd,
    Secret,
    Picker,
    Ws(sections::workspaces::WsText),
}

/// Pending display change per monitor.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pick {
    pub w: u32,
    pub h: u32,
    pub rate: f64,
    pub scale: f64,
}

pub type Msg = Option<Result<String, String>>;

/// A section key growing into the page (or shrinking back).
struct Morph {
    rect: RectSpring,
    /// Content presence 0..1.
    fade: Spring,
    closing: bool,
}

pub struct Settings {
    pub focus: FocusHandle,
    /// The home view (search + grid) is showing; otherwise `section` is open.
    pub home: bool,
    pub section: usize,
    pub query: String,
    /// Home: the selected key of the grid.
    pub sel: usize,
    /// The keyboard-focused row (index into `nav`); drawn only after keyboard use (`kbd`).
    pub cursor: usize,
    pub kbd: bool,
    /// Rows the keyboard can reach, collected while drawing the current view.
    pub nav: Vec<Nav>,
    morph: Option<Morph>,
    clock: Clock,
    /// Window size at the last draw (the grid's geometry for morphs).
    viewport: (f32, f32),
    cols: usize,
    pub scroll: ScrollHandle,
    pub picker_scroll: ScrollHandle,
    pub field: Option<Field>,
    /// A destructive key pressed once ("press again"): its id.
    pub armed: Option<String>,
    /// Outcome of the last change, shown under that setting's row.
    pub row_msg: Option<(&'static str, Result<String, String>)>,
    /// Live re-read of the open section; dropping it stops the timer.
    poll: Option<Task<()>>,
    /// Background reads in flight (no overlapping polls).
    inflight: HashSet<&'static str>,
    /// Generation per debounced write (a newer change cancels the pending one).
    debounces: HashMap<&'static str, u64>,
    // look, sounds
    pub prefs: prefs::Prefs,
    pub theme: Load<theme::Theme>,
    // display
    pub monitors: Load<Vec<sys::Monitor>>,
    pub picks: HashMap<String, Pick>,
    pub display_busy: bool,
    pub display_msg: Msg,
    pub revert: Option<sections::display::Revert>,
    pub revert_task: Option<Task<()>>,
    // sound
    pub sound: Load<Result<audio::Audio, audio::Missing>>,
    pub sound_msg: Msg,
    // network
    pub net: Load<wifi::Net>,
    pub net_scanning: bool,
    pub wifi_sel: Option<String>,
    pub hidden_open: bool,
    pub ssid_edit: String,
    pub password: String,
    pub net_busy: bool,
    pub net_msg: Msg,
    pub firewall: Load<Option<firewall::Firewall>>,
    // bluetooth
    pub bt: Load<Result<bt::Bt, bt::Missing>>,
    /// What is running: "power", "discoverable", "scan" or a device address.
    pub bt_busy: Option<String>,
    pub bt_msg: Msg,
    // keyboard, power, time, notifications, apps
    pub input: Load<keyboard::Input>,
    pub layouts: Vec<(String, String)>,
    pub power: Load<power::Power>,
    pub time: Load<timedate::TimeInfo>,
    pub zones: Vec<String>,
    pub picker: Option<Picker>,
    pub notify: Load<notify::Notify>,
    pub apps: Load<Vec<apps::Kind>>,
    // agent, permissions
    pub agent: Load<agent::AgentCfg>,
    pub cmd_edit: String,
    pub secret_name: Option<String>,
    pub secret_edit: String,
    pub agent_msg: Msg,
    /// Agent module that shows `agent_msg`.
    pub agent_msg_at: usize,
    pub grants: Load<Vec<grants::Grant>>,
    // workspaces
    pub ws: sections::workspaces::WsPage,
    // user, updates
    pub user: Load<account::User>,
    /// None until checked.
    pub updates: Option<Load<usize>>,
    // data
    pub attic_days: u64,
    pub data: Load<(sys::DirInfo, sys::DirInfo)>,
    pub data_msg: Msg,
    pub snapshots: Load<Vec<snapshots::Snapshot>>,
    // about
    pub about: Load<sys::About>,
}

impl Settings {
    fn new(cx: &mut Context<Self>) -> Self {
        let arg = std::env::args().nth(1).or_else(|| std::env::var("OS_SETTINGS_SECTION").ok()).unwrap_or_default();
        let start = {
            let a = arg.trim().to_lowercase();
            a.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|n| *n < SECTIONS.len()).or_else(|| catalog::section_index(&a))
        };
        let mut s = Self {
            focus: cx.focus_handle(),
            home: start.is_none(),
            section: start.unwrap_or(0),
            query: if start.is_none() { arg.trim().to_string() } else { String::new() },
            sel: 0,
            cursor: 0,
            kbd: false,
            nav: Vec::new(),
            morph: None,
            clock: Clock::new(),
            viewport: (1040.0, 720.0),
            cols: 5,
            scroll: ScrollHandle::new(),
            picker_scroll: ScrollHandle::new(),
            field: None,
            armed: None,
            row_msg: None,
            poll: None,
            inflight: HashSet::new(),
            debounces: HashMap::new(),
            prefs: prefs::load(),
            theme: Load::Loading,
            monitors: Load::Loading,
            picks: HashMap::new(),
            display_busy: false,
            display_msg: None,
            revert: None,
            revert_task: None,
            sound: Load::Loading,
            sound_msg: None,
            net: Load::Loading,
            net_scanning: false,
            wifi_sel: None,
            hidden_open: false,
            ssid_edit: String::new(),
            password: String::new(),
            net_busy: false,
            net_msg: None,
            firewall: Load::Loading,
            bt: Load::Loading,
            bt_busy: None,
            bt_msg: None,
            input: Load::Loading,
            layouts: Vec::new(),
            power: Load::Loading,
            time: Load::Loading,
            zones: Vec::new(),
            picker: None,
            notify: Load::Loading,
            apps: Load::Loading,
            agent: Load::Loading,
            cmd_edit: String::new(),
            secret_name: None,
            secret_edit: String::new(),
            agent_msg: None,
            agent_msg_at: 0,
            grants: Load::Loading,
            ws: Default::default(),
            user: Load::Loading,
            updates: None,
            attic_days: 7,
            data: Load::Loading,
            data_msg: None,
            snapshots: Load::Loading,
            about: Load::Loading,
        };
        // Everything the grid's keys and the search rows show.
        s.load_display(cx);
        s.load_sound(cx);
        s.load_network(None, cx);
        s.load_bt(cx);
        s.load_theme(cx);
        s.load_input(cx);
        s.load_power(cx);
        s.load_time(cx);
        s.load_notify(cx);
        s.load_apps(cx);
        s.load_agent(cx);
        s.load_grants(cx);
        s.load_workspaces(cx);
        s.load_user(cx);
        s.load_data(cx);
        s.load_about(cx);
        if !s.home {
            s.on_enter(cx);
            s.start_poll(cx);
        }
        s
    }

    pub fn section_id(&self) -> &'static str {
        SECTIONS[self.section].id
    }

    pub fn view_home(&self) -> bool {
        self.home
    }

    /// Runs `work` on the background executor, then `done` on the UI thread followed by one redraw.
    pub fn bg<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.bg_if(cx, work, move |this, r, cx| {
            done(this, r, cx);
            true
        });
    }

    /// Like `bg`, but redraws only when `done` returns true.
    pub fn bg_if<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) -> bool + 'static,
    ) {
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |view, cx| {
                if done(view, r, cx) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A background read that never overlaps itself (polls skip a tick while the last one runs).
    pub fn read_once<T: Send + 'static>(
        &mut self,
        key: &'static str,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) -> bool + 'static,
    ) {
        if !self.inflight.insert(key) {
            return;
        }
        self.bg_if(cx, work, move |this, r, cx| {
            this.inflight.remove(key);
            done(this, r, cx)
        });
    }

    /// Runs `run` after `ms` unless another call with the same key comes first (stepping a value
    /// writes once, when the user stops).
    pub fn debounce(&mut self, key: &'static str, ms: u64, cx: &mut Context<Self>, run: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        let gen = self.debounces.entry(key).or_insert(0);
        *gen += 1;
        let mine = *gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let _ = this.update(cx, |view, cx| {
                if view.debounces.get(key) == Some(&mine) {
                    run(view, cx);
                }
            });
        })
        .detach();
    }

    /// (Re)starts the slow timer for the open section, if it shows live state.
    fn start_poll(&mut self, cx: &mut Context<Self>) {
        self.poll = None;
        if self.home {
            return;
        }
        let every = match self.section_id() {
            "sound" | "bluetooth" => 2,
            "network" | "notifications" => 4,
            // The password is set in a terminal; the row follows when it is done.
            "user" => 4,
            "power" => 15,
            _ => return,
        };
        self.poll = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(every)).await;
            if this.update(cx, |view, cx| view.poll_tick(cx)).is_err() {
                break;
            }
        }));
    }

    fn poll_tick(&mut self, cx: &mut Context<Self>) {
        match self.section_id() {
            "sound" => self.load_sound(cx),
            "bluetooth" => self.load_bt(cx),
            "network" if !self.net_busy => self.load_network(Some(false), cx),
            "notifications" => self.load_notify(cx),
            "power" => self.load_power(cx),
            "user" => self.load_user(cx),
            _ => {}
        }
    }

    // ----- navigation ------------------------------------------------------------------------

    /// The grid key of section `i`, relative to the area under the header.
    fn tile_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (vw, _) = self.viewport;
        let cols = self.cols.max(1);
        let w = (vw - PAD * 2.0 - GAP * (cols as f32 - 1.0)) / cols as f32;
        let (r, c) = (i / cols, i % cols);
        (PAD + c as f32 * (w + GAP), GRID_Y + r as f32 * (TILE_H + GAP), w, TILE_H)
    }

    fn page_rect(&self) -> (f32, f32, f32, f32) {
        (0.0, 0.0, self.viewport.0, self.viewport.1 - HEADER_H)
    }

    /// Opens a section: from home its key grows into the page.
    pub fn open_section(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.home {
            let mut rect = RectSpring::at(Preset::Open, self.tile_rect(i), style::RADIUS);
            rect.to_rect(self.page_rect(), 0.0, Preset::Open);
            let mut fade = Spring::ratio(Preset::Open, 0.0);
            fade.to(1.0);
            self.morph = Some(Morph { rect, fade, closing: false });
        }
        self.home = false;
        self.section = i;
        self.sel = i;
        self.reset_view();
        self.scroll = ScrollHandle::new();
        self.on_enter(cx);
        self.start_poll(cx);
        self.poll_tick(cx);
    }

    /// Back to the grid: the page shrinks into its key.
    pub fn go_home(&mut self, cx: &mut Context<Self>) {
        if self.home {
            return;
        }
        let mut rect = match self.morph.take() {
            Some(m) => m.rect,
            None => RectSpring::at(Preset::Close, self.page_rect(), 0.0),
        };
        rect.to_rect(self.tile_rect(self.section), style::RADIUS, Preset::Close);
        let mut fade = Spring::ratio(Preset::Close, 1.0);
        fade.to(0.0);
        self.morph = Some(Morph { rect, fade, closing: true });
        self.sel = self.section;
        self.reset_view();
        self.poll = None;
        cx.notify();
    }

    fn reset_view(&mut self) {
        self.cursor = 0;
        self.kbd = false;
        self.field = None;
        self.armed = None;
        self.row_msg = None;
        self.picker = None;
    }

    /// Arms a destructive key; returns true on the second press (then disarms).
    pub fn confirm(&mut self, id: &str) -> bool {
        if self.armed.as_deref() == Some(id) {
            self.armed = None;
            true
        } else {
            self.armed = Some(id.to_string());
            false
        }
    }

    // ----- keys ------------------------------------------------------------------------------

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        let typed = ks.key_char.clone().filter(|c| !m.control && !m.platform && !m.alt && !c.chars().any(char::is_control));
        if let Some(field) = self.field {
            self.field_key(field, key, m.control || m.platform, m.alt, typed, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.home {
            self.home_key(key, m.control || m.platform, typed, cx);
        } else {
            self.section_key(key, typed, cx);
        }
        cx.notify();
    }

    fn field_key(&mut self, field: Field, key: &str, ctrl: bool, alt: bool, typed: Option<String>, cx: &mut Context<Self>) {
        if field == Field::Picker {
            let n = self.picker_items().len();
            let Some(p) = self.picker.as_mut() else {
                self.field = None;
                return;
            };
            match key {
                "up" => p.sel = p.sel.saturating_sub(1),
                "down" => p.sel = (p.sel + 1).min(n.saturating_sub(1)),
                "escape" => return self.close_picker(),
                "enter" => {
                    if let Some((value, _)) = self.picker_items().into_iter().nth(self.picker.as_ref().map_or(0, |p| p.sel)) {
                        self.picker_pick(value, cx);
                    }
                    return;
                }
                "backspace" if ctrl || alt => p.query.clear(),
                "backspace" => {
                    p.query.pop();
                }
                _ => match typed {
                    Some(c) => {
                        p.query.push_str(&c);
                        p.sel = 0;
                    }
                    None => return,
                },
            }
            let sel = p.sel;
            self.picker_scroll.scroll_to_item(sel);
            return;
        }
        let buf = match field {
            Field::Password => &mut self.password,
            Field::HiddenSsid => &mut self.ssid_edit,
            Field::AgentCmd => &mut self.cmd_edit,
            Field::Secret => &mut self.secret_edit,
            Field::Ws(t) => &mut self.ws.texts[t as usize],
            Field::Picker => return,
        };
        match key {
            "backspace" if ctrl || alt => buf.clear(),
            "backspace" => {
                buf.pop();
            }
            "tab" if self.hidden_open => {
                self.field = Some(if field == Field::HiddenSsid { Field::Password } else { Field::HiddenSsid });
            }
            "enter" => match field {
                Field::Password if self.hidden_open => self.connect_hidden(cx),
                Field::Password => self.connect_wifi(cx),
                Field::HiddenSsid => self.field = Some(Field::Password),
                Field::AgentCmd => self.save_agent_cmd(cx),
                Field::Secret => self.save_secret(cx),
                Field::Ws(_) => self.save_ws(cx),
                Field::Picker => {}
            },
            "escape" => match field {
                Field::Password | Field::HiddenSsid => self.close_connect(),
                Field::AgentCmd => {
                    self.field = None;
                    if let Some(a) = self.agent.ready() {
                        self.cmd_edit = a.cmd.clone();
                    }
                }
                Field::Secret => self.close_secret(),
                Field::Ws(_) | Field::Picker => self.field = None,
            },
            "v" if ctrl => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    buf.push_str(t.lines().next().unwrap_or("").trim_end());
                }
            }
            _ => {
                if let Some(c) = typed {
                    buf.push_str(&c);
                }
            }
        }
    }

    fn home_key(&mut self, key: &str, ctrl: bool, typed: Option<String>, cx: &mut Context<Self>) {
        let searching = !self.query.is_empty();
        match key {
            "escape" => {
                self.query.clear();
                self.cursor = 0;
            }
            "backspace" if ctrl => self.query.clear(),
            "backspace" => {
                self.query.pop();
                self.cursor = 0;
            }
            "v" if ctrl => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.query.push_str(t.lines().next().unwrap_or("").trim());
                    self.cursor = 0;
                }
            }
            "up" | "down" if searching => {
                self.kbd = true;
                self.move_cursor(if key == "up" { -1 } else { 1 });
            }
            "left" | "right" if searching => {
                self.kbd = true;
                if let Some(n) = self.nav.get(self.cursor).copied().filter(|n| n.sec.is_none()) {
                    self.nudge(n.id, if key == "left" { -1 } else { 1 }, cx);
                }
            }
            "enter" if searching => {
                if let Some(n) = self.nav.get(self.cursor).copied() {
                    match n.sec {
                        Some(i) => self.open_section(i, cx),
                        None => self.nudge(n.id, 0, cx),
                    }
                }
            }
            "left" | "right" | "up" | "down" => {
                self.kbd = true;
                let (c, n) = (self.cols as i32, SECTIONS.len() as i32);
                let d = match key {
                    "left" => -1,
                    "right" => 1,
                    "up" => -c,
                    _ => c,
                };
                let to = self.sel as i32 + d;
                if (0..n).contains(&to) {
                    self.sel = to as usize;
                }
            }
            "enter" | "space" if !searching => self.open_section(self.sel, cx),
            _ => {
                if let Some(c) = typed {
                    self.query.push_str(&c);
                    self.cursor = 0;
                    self.kbd = false;
                }
            }
        }
    }

    fn section_key(&mut self, key: &str, typed: Option<String>, cx: &mut Context<Self>) {
        let at = self.nav.get(self.cursor).map(|n| n.id);
        match key {
            "escape" if self.armed.is_some() => self.armed = None,
            "escape" | "backspace" => self.go_home(cx),
            "up" | "k" => {
                self.kbd = true;
                self.move_cursor(-1);
            }
            "down" | "j" => {
                self.kbd = true;
                self.move_cursor(1);
            }
            "left" | "h" | "right" | "l" => {
                self.kbd = true;
                if let Some(id) = at {
                    self.nudge(id, if matches!(key, "left" | "h") { -1 } else { 1 }, cx);
                }
            }
            "enter" | "space" => {
                self.kbd = true;
                if let Some(id) = at {
                    self.nudge(id, 0, cx);
                }
            }
            "?" => {
                if let Some(id) = at {
                    self.ask(id, cx);
                }
            }
            // Typing anywhere searches.
            _ => {
                if let Some(c) = typed {
                    self.go_home(cx);
                    self.query = if c == "/" { String::new() } else { c };
                }
            }
        }
    }

    fn move_cursor(&mut self, d: i32) {
        if self.nav.is_empty() {
            return;
        }
        self.cursor = (self.cursor as i32 + d).clamp(0, self.nav.len() as i32 - 1) as usize;
        let module = self.nav[self.cursor].module;
        self.scroll.scroll_to_item(module);
    }

    // ----- drawing ---------------------------------------------------------------------------

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let in_section = !self.home;
        div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(14.0))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(style::edge())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .when(in_section, |d| {
                        d.child(
                            div()
                                .id("back")
                                .size(px(28.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(style::key()))
                                .tooltip(tip(i18n::t("back").upper()))
                                .child(icon(Icon::ArrowLeft, 16.0, style::text()))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_home(cx))),
                        )
                    })
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(i18n::t("settings").upper()))
                    .when(in_section, |d| d.child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(i18n::t(SECTIONS[self.section].title).upper()))),
            )
            .child(chrome::window_controls())
    }

    fn search_box(&self) -> impl IntoElement {
        let empty = self.query.is_empty();
        div()
            .absolute()
            .left(px(PAD))
            .right(px(PAD))
            .top(px(20.0))
            .h(px(SEARCH_H))
            .px(px(16.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .rounded(px(14.0))
            .bg(style::tile())
            .border_1()
            .border_color(style::edge_lit())
            .child(icon(Icon::Search, 18.0, style::muted()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .font_family(style::sans())
                    .text_size(px(style::size::LEAD))
                    .text_color(style::text())
                    .when(!empty, |d| d.child(self.query.clone()))
                    .child(sections::caret(20.0)),
            )
            .when(empty, |d| d.child(div().font_family(style::mono()).text_size(px(12.0)).text_color(style::faint()).child(i18n::t("search_placeholder").upper())))
    }

    fn grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut g = div().absolute().top_0().left_0().size_full();
        for (i, s) in SECTIONS.iter().enumerate() {
            let (x, y, w, h) = self.tile_rect(i);
            let on = self.kbd && self.sel == i;
            g = g.child(
                div()
                    .id(SharedString::from(format!("tile-{}", s.id)))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .rounded(px(style::RADIUS))
                    .bg(if on { style::tile_hover() } else { style::tile() })
                    .border_1()
                    .border_color(if on { style::edge_lit() } else { style::edge() })
                    .cursor_pointer()
                    .hover(|st| st.bg(style::tile_hover()).border_color(style::edge_lit()))
                    .child(div().absolute().top_0().left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(style::bevel()))
                    .child(icon(s.icon, 20.0, style::muted()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(div().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(i18n::t(s.title)))
                            .child(div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(style::muted()).truncate().child(self.summary(s.id).upper())),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_section(i, cx);
                        cx.notify();
                    })),
            );
        }
        g
    }

    fn results(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let hits = catalog::search(&self.query);
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        for h in hits {
            let n = rows.len();
            match h {
                Hit::Section(i) => {
                    let index = self.nav.len();
                    self.nav.push(Nav { id: "", module: n, sec: Some(i) });
                    let on = self.kbd && self.cursor == index;
                    rows.push(
                        div()
                            .id(SharedString::from(format!("hit-{i}")))
                            .flex()
                            .items_center()
                            .gap(px(16.0))
                            .px(px(14.0))
                            .py(px(12.0))
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(if on { gpui::Hsla::from(style::edge_lit()) } else { gpui::transparent_black() })
                            .when(on, |d| d.bg(style::tile_hover()))
                            .cursor_pointer()
                            .hover(|s| s.bg(style::tile_hover()))
                            .child(icon(SECTIONS[i].icon, 16.0, style::muted()))
                            .child(div().flex_1().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(i18n::t(SECTIONS[i].title)))
                            .child(ui::label(self.summary(SECTIONS[i].id)).text_color(style::faint()))
                            .child(icon(Icon::ChevronRight, 16.0, style::muted()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_section(i, cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                Hit::Item(i) => {
                    if let Some(r) = self.setting_row(catalog::ITEMS[i].id, n, true, cx) {
                        rows.push(r);
                    }
                }
            }
        }
        if self.cursor >= self.nav.len() {
            self.cursor = 0;
        }
        let empty = rows.is_empty();
        div()
            .id("results")
            .absolute()
            .left(px(PAD))
            .right(px(PAD))
            .top(px(GRID_Y))
            .bottom_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(2.0))
            .pb(px(24.0))
            .children(rows)
            .when(empty, |d| d.child(div().px(px(14.0)).py(px(12.0)).child(ui::status(i18n::t("no_results")))))
    }

    /// The open section: a slab at `rect` (the page at rest, a growing key while morphing) whose
    /// content sits at its final place and fades with the morph.
    fn page(&mut self, rect: (f32, f32, f32, f32), radius: f32, fade: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let (x, y, w, h) = rect;
        let (pw, ph) = (self.viewport.0, self.viewport.1 - HEADER_H);
        let body = self.section_body(cx);
        // From the key's colour to the page's as the slab grows.
        let ink = (0x0f as f32 * (1.0 - fade)).round() as u32;
        let shade = ink << 16 | ink << 8 | ink;
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .rounded(px(radius))
            .overflow_hidden()
            .bg(rgb(shade))
            .when(fade < 1.0, |d| d.border_1().border_color(style::edge()))
            .child(
                div().absolute().left(px(-x)).top(px(-y)).w(px(pw)).h(px(ph)).opacity(fade).child(
                    div().id("content").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(14.0))
                            .px(px(28.0))
                            .pt(px(22.0))
                            .pb(px(28.0))
                            .max_w(px(900.0))
                            .child(div().font_family(style::sans()).text_size(px(style::size::TITLE)).text_color(style::text()).child(i18n::t(SECTIONS[self.section].title)))
                            .children(body),
                    ),
                ),
            )
    }

    /// One line on a grid key: the section's state at a glance.
    fn summary(&self, id: &str) -> String {
        use sections::Ctl;
        let ctl_text = |row: &str| match self.ctl(row) {
            Ctl::Choice(o, cur) => o.into_iter().find(|(v, _)| *v == cur).map(|(_, l)| l).unwrap_or_default(),
            Ctl::Info(s) | Ctl::Open(s) => s,
            Ctl::Action { value, .. } => value,
            Ctl::Level { text, .. } => text,
            Ctl::Toggle(b) => i18n::t(if b { "on" } else { "off" }).to_string(),
            _ => String::new(),
        };
        match id {
            "network" => match self.net.ready() {
                Some(n) => n.wifi.iter().find(|w| w.in_use).map(|w| w.ssid.clone()).or_else(|| n.devices.iter().find(|d| d.up() && d.kind != "loopback").map(|d| d.connection.clone())).unwrap_or_else(|| i18n::t("no_connection").to_string()),
                None => String::new(),
            },
            "bluetooth" => match &self.bt {
                Load::Ready(Ok(b)) => i18n::t(if b.adapter.powered { "on" } else { "off" }).to_string(),
                Load::Ready(Err(_)) => i18n::t("not_available").to_string(),
                _ => String::new(),
            },
            "display" => self.monitors.ready().and_then(|l| l.first()).map(|m| format!("{}×{} {:.0} HZ", m.width, m.height, m.refresh)).unwrap_or_default(),
            "sound" => match self.ctl("mute") {
                Ctl::Toggle(true) => i18n::t("muted").to_string(),
                _ => ctl_text("volume"),
            },
            "uisounds" => ctl_text("ui_sounds"),
            "appearance" => ctl_text("look"),
            "input" => ctl_text("kb_layouts"),
            "power" => match self.ctl("battery") {
                Ctl::Info(s) => s,
                _ => ctl_text("idle_lock"),
            },
            "notifications" => match self.ctl("dnd") {
                Ctl::Toggle(true) => i18n::t("l_dnd").to_string(),
                Ctl::Toggle(false) => i18n::t("on").to_string(),
                _ => i18n::t("not_available").to_string(),
            },
            "datetime" => ctl_text("timezone"),
            "language" => ctl_text("lang"),
            "apps" => ctl_text("app_browser"),
            "workspaces" => i18n::tf("count_workspaces", self.ws.list.len()),
            "agent" => ctl_text("harness"),
            "permissions" => ctl_text("approvals"),
            "user" => ctl_text("user_name"),
            "data" => ctl_text("attic_days"),
            "updates" => ctl_text("updates_check"),
            _ => ctl_text("hostname"),
        }
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        self.viewport = (vp.width.as_f32(), vp.height.as_f32());
        self.cols = (((self.viewport.0 - PAD * 2.0 + GAP) / (TILE_MIN_W + GAP)).floor() as usize).clamp(3, 6);
        self.nav.clear();

        // Step the morph; frames are requested only while it moves.
        let mut morph_state = None;
        if let Some(m) = self.morph.as_mut() {
            let dt = self.clock.tick();
            let reduce = os_ui::look::look().reduce_motion;
            let moving = m.rect.step(dt, reduce) | m.fade.step(dt, reduce);
            if moving {
                window.request_animation_frame();
                morph_state = Some((m.rect.rect(), m.rect.radius(), m.fade.get().clamp(0.0, 1.0), m.closing));
            } else {
                self.clock.rest();
                if m.closing {
                    self.home = true;
                }
                self.morph = None;
            }
        }

        let show_home = self.home || morph_state.is_some();
        let searching = !self.query.is_empty();
        let mut area = div().id("area").relative().flex_1().min_h_0().overflow_hidden();
        if show_home {
            let home_fade = morph_state.map_or(1.0, |(_, _, f, _)| 1.0 - f * 0.6);
            let mut layer = div().absolute().top_0().left_0().size_full().opacity(home_fade).child(self.search_box());
            // While a page is open (or morphing) its rows own the keyboard list.
            if self.home && morph_state.is_none() && searching {
                layer = layer.child(self.results(cx));
            } else if searching {
                layer = layer.child(div());
            } else {
                layer = layer.child(self.grid(cx));
            }
            area = area.child(layer);
        }
        if !self.home || morph_state.is_some() {
            let (rect, radius, fade) = match morph_state {
                Some((r, rad, f, _)) => (r, rad, f),
                None => (self.page_rect(), 0.0, 1.0),
            };
            area = area.child(self.page(rect, radius, fade, cx));
        }
        if self.cursor >= self.nav.len() {
            self.cursor = self.nav.len().saturating_sub(1);
        }

        div()
            .id("os-settings")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(style::bg())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| this.on_key(ev, cx)))
            .child(self.header(cx))
            .child(area)
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    gpui_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1040.0), px(720.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Settings".into()), ..Default::default() }),
            app_id: Some("os-settings".into()),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(Settings::new);
            window.focus(&view.read(cx).focus.clone(), cx);
            view
        })
        .expect("could not open the settings window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
