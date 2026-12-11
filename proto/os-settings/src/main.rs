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
//! starts a search with it. `os-settings key-set|key-test <provider>` are commands (cli.rs).
#[path = "../../prefix.rs"]
mod prefix;
mod account;
mod agent;
mod apps;
mod audio;
mod cli;
mod ext;
mod bt;
mod catalog;
mod firewall;
mod grants;
mod home;
mod i18n;
mod keyboard;
mod notify;
mod osupdate;
mod power;
mod prefs;
mod providers;
mod pwcode;
mod region;
mod sections;
mod snapshots;
mod sttmodel;
mod sys;
mod theme;
mod timedate;
mod ui;
mod wifi;
#[cfg(test)]
mod shot;

use catalog::{Hit, SECTIONS};
use gpui::{
    div, point, prelude::*, px, size, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, KeyDownEvent, ScrollHandle, SharedString, Task,
    TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use i18n::Sentence;
use os_ui::icons::{icon, Icon};
use os_ui::input::{self, TextInput, TextInputEvent};
use os_ui::motion::{Animated, Clock, Preset, RectSpring, Spring};
use os_ui::kit::{self, Key};
use os_ui::{chrome, style};
use sections::picker::Picker;
use sections::Nav;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

pub const HEADER_H: f32 = os_ui::kit::m::HEADER_H;
/// The argument that opens User with the password sheet up (os-lock's notice after an open unlock).
pub const PASSWORD_ARG: &str = "password";
/// Home layout (relative to the area under the header).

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

/// Text field that currently receives typing (the home search has its own input). Each is an os-ui
/// TextInput; its text is mirrored in the view state (`Settings::text_mut`), which stays the truth.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Field {
    Password,
    HiddenSsid,
    AgentCmd,
    /// The local model endpoint (Agent page).
    LocalUrl,
    Secret,
    Picker,
    Ws(sections::workspaces::WsText),
    /// The name and the command or prompt of a new keyboard shortcut.
    KeyName,
    KeyText,
    /// The memory search and the text of the memory being edited.
    MemQuery,
    MemEdit,
    /// The scheduled job form (sections/jobs.rs).
    Job(sections::jobs::JobText),
    /// A text row of an installed app's section (ext.rs).
    Ext,
    /// The path of a custom speech model (sections/dictation.rs).
    SttPath,
    /// The Connect account sheet (sections/calendar.rs).
    Cal(sections::calendar::CalText),
    /// The password sheet (sections/user.rs).
    Pw(sections::user::PwText),
}

/// Fields that take several lines.
fn multi_line(f: Field) -> bool {
    matches!(f, Field::Job(sections::jobs::JobText::Prompt) | Field::Ws(sections::workspaces::WsText::Brief) | Field::MemEdit | Field::KeyText)
}

const FIELDS: [Field; 31] = {
    use sections::calendar::CalText;
    use sections::jobs::JobText;
    use sections::user::PwText;
    use sections::workspaces::WsText;
    [
        Field::Password,
        Field::HiddenSsid,
        Field::AgentCmd,
        Field::LocalUrl,
        Field::Secret,
        Field::Picker,
        Field::Ws(WsText::LabelEn),
        Field::Ws(WsText::LabelTr),
        Field::Ws(WsText::Brief),
        Field::Ws(WsText::Hints),
        Field::Ws(WsText::Urls),
        Field::KeyName,
        Field::KeyText,
        Field::MemQuery,
        Field::MemEdit,
        Field::Job(JobText::Name),
        Field::Job(JobText::Prompt),
        Field::Job(JobText::Date),
        Field::Job(JobText::Time),
        Field::Job(JobText::Cron),
        Field::Job(JobText::Target),
        Field::Job(JobText::Quiet),
        Field::Ext,
        Field::SttPath,
        Field::Cal(CalText::Url),
        Field::Cal(CalText::User),
        Field::Cal(CalText::Password),
        Field::Cal(CalText::Google),
        Field::Pw(PwText::Current),
        Field::Pw(PwText::New),
        Field::Pw(PwText::Confirm),
    ]
};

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
    /// The home grid scrolls when the window is shorter than it.
    grid_scroll: ScrollHandle,
    pub picker_scroll: ScrollHandle,
    pub field: Option<Field>,
    /// The home search, and an input per field.
    search: Entity<TextInput>,
    inputs: HashMap<Field, Entity<TextInput>>,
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
    /// The colour themes for the picker: shipped and the user's own (os_ui::theme_file), with their colours.
    pub themes: Vec<theme::Card>,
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
    /// The speech model download in progress (sound.rs).
    pub stt_dl: Option<std::sync::Arc<sttmodel::Download>>,
    /// Dictation: free disk space, the typed model path (sections/dictation.rs).
    pub stt: sections::dictation::SttUi,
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
    /// The picker arriving (os_ui::reveal), and this frame's phase of it.
    pub picker_reveal: os_ui::reveal::Reveal,
    pub picker_phase: os_ui::reveal::Phase,
    pub notify: Load<notify::Notify>,
    pub apps: Load<Vec<apps::Kind>>,
    // agent, permissions
    pub agent: Load<agent::AgentCfg>,
    pub cmd_edit: String,
    /// The local endpoint field, its Test result (Some(None): running) and whether a saved change waits for a reconnect.
    pub local_edit: String,
    pub local_test: Option<Option<Result<usize, String>>>,
    pub local_changed: bool,
    pub secret_name: Option<String>,
    pub secret_edit: String,
    /// The provider row (CATALOG index) the key field opened from; None: the API KEYS module.
    pub secret_row: Option<usize>,
    /// Provider TEST results by CATALOG index (None while the request runs).
    pub provider_tests: HashMap<usize, Option<Result<u64, String>>>,
    /// The model picker's list: (model id, label).
    pub models: Load<Vec<(String, String)>>,
    pub agent_msg: Msg,
    /// Agent module that shows `agent_msg`.
    pub agent_msg_at: usize,
    pub grants: Load<Vec<grants::Grant>>,
    // workspaces
    pub ws: sections::workspaces::WsPage,
    // keyboard shortcuts
    pub keys: sections::shortcuts::KeysPage,
    // the agent's memory
    pub mem: sections::memory::MemPage,
    /// Automations (sections/automations.rs).
    pub auto: sections::automations::AutoPage,
    // collections (os-collections)
    pub coll: sections::collections::CollPage,
    /// Settings > Calendar (sections/calendar.rs).
    pub cal: sections::calendar::CalPage,
    // user, updates
    pub user: Load<account::User>,
    /// The password sheet (sections/user.rs).
    pub pw: sections::user::PwSheet,
    /// None until checked.
    pub updates: Option<Load<usize>>,
    /// os-update's status (sections/updates.rs) and the os-update verb running now.
    pub osup: Option<Load<serde_json::Value>>,
    pub osup_busy: Option<&'static str>,
    // data
    pub attic_days: u64,
    pub data: Load<(sys::DirInfo, sys::DirInfo)>,
    pub data_msg: Msg,
    pub snapshots: Load<Vec<snapshots::Snapshot>>,
    /// Settings > Data > Timeline (sections/timeline.rs).
    pub tl: sections::timeline::Tl,
    /// Sections installed apps added (ext.rs, sections/installed.rs).
    pub ext: ext::ExtPage,
    // about
    pub about: Load<sys::About>,
}

impl Settings {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut i = TextInput::new(cx, i18n::t("search_placeholder"));
            i.set_single_line(cx);
            i.set_text_style(style::sans(), style::size::LEAD, 20.0, cx);
            i
        });
        cx.subscribe(&search, |this, input, ev: &TextInputEvent, cx| this.search_event(input, ev, cx)).detach();
        let mut inputs = HashMap::new();
        for f in FIELDS {
            let input = cx.new(|cx| {
                let mut i = TextInput::new(cx, match f {
                    Field::SttPath => "/path/to/ggml-small.bin",
                    Field::LocalUrl => "http://localhost:11434/v1",
                    _ => "",
                });
                // Text people write more than a line of (a job's prompt, a workspace's brief, a memory, a
                // shortcut's prompt) wraps and grows to four rows; Enter still saves, Shift+Enter breaks the line.
                if multi_line(f) {
                    i.set_max_rows(4, cx);
                } else {
                    i.set_single_line(cx);
                }
                match f {
                    Field::Picker => i.set_text_style(style::sans(), 14.0, 16.0, cx),
                    _ => i.set_text_style(style::mono(), 13.0, 16.0, cx),
                }
                i.set_masked(matches!(f, Field::Password | Field::Secret | Field::Cal(sections::calendar::CalText::Password) | Field::Pw(_)), cx);
                i
            });
            cx.subscribe(&input, move |this, input, ev: &TextInputEvent, cx| this.field_event(f, input, ev, cx)).detach();
            // A click in the field makes it the one typing goes to.
            cx.on_focus(&input.focus_handle(cx), window, move |this, _w, cx| {
                if this.field != Some(f) {
                    this.field = Some(f);
                    cx.notify();
                }
            })
            .detach();
            inputs.insert(f, input);
        }
        let arg = std::env::args().nth(1).or_else(|| std::env::var("OS_SETTINGS_SECTION").ok()).unwrap_or_default();
        // `os-settings password` (the lock's "no password" notice): User, with the password sheet open.
        let want_pw = arg.trim().eq_ignore_ascii_case(PASSWORD_ARG);
        let start = {
            let a = if want_pw { "user".to_string() } else { arg.trim().to_lowercase() };
            a.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|n| *n < SECTIONS.len()).or_else(|| catalog::section_index(&a))
        };
        let arg = if want_pw { String::new() } else { arg };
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
            grid_scroll: ScrollHandle::new(),
            picker_scroll: ScrollHandle::new(),
            field: None,
            search,
            inputs,
            armed: None,
            row_msg: None,
            poll: None,
            inflight: HashSet::new(),
            debounces: HashMap::new(),
            prefs: prefs::load(),
            theme: Load::Loading,
            themes: theme::cards(),
            monitors: Load::Loading,
            picks: HashMap::new(),
            display_busy: false,
            display_msg: None,
            revert: None,
            revert_task: None,
            sound: Load::Loading,
            sound_msg: None,
            stt_dl: None,
            stt: sections::dictation::SttUi::new(),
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
            picker_reveal: os_ui::reveal::Reveal::new(),
            picker_phase: os_ui::reveal::Phase::GONE,
            notify: Load::Loading,
            apps: Load::Loading,
            agent: Load::Loading,
            cmd_edit: String::new(),
            local_edit: String::new(),
            local_test: None,
            local_changed: false,
            secret_name: None,
            secret_edit: String::new(),
            secret_row: None,
            provider_tests: HashMap::new(),
            models: Load::Loading,
            agent_msg: None,
            agent_msg_at: 0,
            grants: Load::Loading,
            ws: Default::default(),
            keys: Default::default(),
            mem: Default::default(),
            auto: Default::default(),
            coll: Default::default(),
            cal: Default::default(),
            user: Load::Loading,
            pw: sections::user::PwSheet { on_load: want_pw, ..Default::default() },
            updates: None,
            osup: None,
            osup_busy: None,
            attic_days: 7,
            data: Load::Loading,
            data_msg: None,
            snapshots: Load::Loading,
            tl: Default::default(),
            ext: Default::default(),
            about: Load::Loading,
        };
        // Everything the grid's keys and the search rows show.
        s.load_display(cx);
        s.load_sound(cx);
        s.load_network(None, cx);
        s.load_bt(cx);
        s.load_theme(cx);
        s.watch_themes(cx);
        s.load_input(cx);
        s.load_power(cx);
        s.load_time(cx);
        s.load_notify(cx);
        s.load_apps(cx);
        s.load_agent(cx);
        s.load_grants(cx);
        s.load_workspaces(cx);
        s.load_shortcuts(cx);
        s.load_memory(cx);
        s.load_collections(cx);
        s.load_calendar(cx);
        s.load_user(cx);
        s.load_data(cx);
        s.load_about(cx);
        s.load_ext(cx);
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
            // The password can also be set elsewhere (setup); the row follows.
            "user" => 4,
            "power" => 15,
            // The agent saves memories while the section is open.
            "memory" => 4,
            // Tiles and the agent write collections while the section is open.
            "collections" => 4,
            // A sync finishes (or fails) while the section is open.
            "calendar" => 4,
            // The engine runs rules while the section is open.
            "automations" => 4,
            // Status lines of installed apps' sections (each at most as often as it asks).
            "installed" => 5,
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
            "memory" => self.load_memory(cx),
            "collections" => self.load_collections(cx),
            "calendar" => self.load_calendar(cx),
            "automations" => self.load_automations(cx),
            "installed" => self.refresh_status(cx),
            _ => {}
        }
    }

    // ----- navigation ------------------------------------------------------------------------

    /// The home geometry for the current window (home.rs).
    fn geo(&self) -> home::Home {
        home::home(self.viewport.0)
    }

    /// The grid key of section `i`, relative to the area under the header (as scrolled).
    fn tile_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let g = self.geo();
        let (x, y, w, h) = g.tile(self.viewport.0, i);
        (x, g.grid_y + y + f32::from(self.grid_scroll.offset().y), w, h)
    }

    /// Scrolls the grid so the selected key is in view.
    fn reveal_sel(&self) {
        let g = self.geo();
        let (_, y, _, h) = g.tile(self.viewport.0, self.sel);
        let view_h = self.viewport.1 - HEADER_H - g.grid_y;
        let top = -f32::from(self.grid_scroll.offset().y);
        let to = if y < top {
            y
        } else if y + h > top + view_h {
            y + h + g.pad - view_h
        } else {
            return;
        };
        self.grid_scroll.set_offset(point(px(0.0), px(-to.max(0.0))));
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
        self.stop_recording();
        self.keys.clash = None;
        self.keys.note = None;
        self.keys.focus = None;
        self.cursor = 0;
        self.kbd = false;
        self.field = None;
        self.armed = None;
        self.row_msg = None;
        self.close_picker();
        self.mem.editing = None;
        self.ext.edit = None;
        self.cal.form = None;
        self.close_pw();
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
        // Recording a shortcut takes every key.
        if self.recording() {
            self.record_key(ks, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // A focused input takes typing (its own keys, Enter and Esc arrive as its events); Tab moves
        // between the hidden network's two fields, Space on the empty search opens the selected key.
        // The password sheet holds the keyboard while it is open: Tab moves between its fields, Enter
        // saves, Esc cancels (in a field they arrive as its events).
        if self.pw.open {
            match (key, self.field) {
                ("tab", Some(Field::Pw(t))) => self.field = Some(Field::Pw(self.pw.next(t))),
                ("tab", _) => self.field = Some(Field::Pw(self.pw.fields()[0])),
                ("escape", None) => self.close_pw(),
                ("enter", None) => self.save_pw(cx),
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(field) = self.field {
            if key == "tab" && self.hidden_open {
                self.field = Some(if field == Field::HiddenSsid { Field::Password } else { Field::HiddenSsid });
                cx.stop_propagation();
                cx.notify();
            } else if key == "tab" && matches!(field, Field::Cal(_)) {
                self.cal_tab();
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.search_focused() {
            if key == "space" && self.home && self.query.is_empty() {
                self.open_section(self.sel, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        self.section_key(key, typed, cx);
        cx.notify();
    }

    /// The home search has the keyboard: home (or on the way back to it) and no field is typing.
    fn search_focused(&self) -> bool {
        self.field.is_none() && !self.recording() && (self.home || self.morph.as_ref().is_some_and(|m| m.closing))
    }

    /// The buffer behind a field (None while its form is closed).
    pub fn text_mut(&mut self, field: Field) -> Option<&mut String> {
        match field {
            Field::Password => Some(&mut self.password),
            Field::HiddenSsid => Some(&mut self.ssid_edit),
            Field::AgentCmd => Some(&mut self.cmd_edit),
            Field::LocalUrl => Some(&mut self.local_edit),
            Field::Secret => Some(&mut self.secret_edit),
            Field::Picker => self.picker.as_mut().map(|p| &mut p.query),
            Field::Ws(t) => Some(&mut self.ws.texts[t as usize]),
            Field::KeyName => self.keys.form.as_mut().map(|f| &mut f.name),
            Field::KeyText => self.keys.form.as_mut().map(|f| &mut f.text),
            Field::MemQuery => Some(&mut self.mem.query),
            Field::MemEdit => self.mem.editing.is_some().then_some(&mut self.mem.edit),
            Field::Job(t) => self.auto.form.as_mut().map(|f| f.text_mut(t)),
            Field::Ext => self.ext.edit.as_mut().map(|(_, t)| t),
            Field::SttPath => Some(&mut self.stt.typed),
            Field::Cal(t) => self.cal.form.as_mut().map(|f| f.text_mut(t)),
            Field::Pw(t) if self.pw.open => Some(&mut self.pw.texts[t as usize]),
            Field::Pw(_) => None,
        }
    }

    /// The input of a field.
    pub fn input(&self, field: Field) -> Entity<TextInput> {
        self.inputs[&field].clone()
    }

    fn field_event(&mut self, field: Field, input: Entity<TextInput>, ev: &TextInputEvent, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Changed => {
                let text = input.read(cx).text().to_string();
                let mut typed = false;
                if let Some(buf) = self.text_mut(field) {
                    // The view setting an input to its own buffer is no change.
                    typed = *buf != text;
                    *buf = text;
                }
                // Typing again clears what the password helper said.
                if typed && matches!(field, Field::Pw(_)) {
                    self.pw.outcome = None;
                }
                if let Some(p) = self.picker.as_mut().filter(|_| field == Field::Picker) {
                    p.sel = 0;
                    self.picker_scroll.scroll_to_item(0);
                }
            }
            TextInputEvent::Submit(_) => match field {
                Field::Password if self.hidden_open => self.connect_hidden(cx),
                Field::Password => self.connect_wifi(cx),
                Field::HiddenSsid => self.field = Some(Field::Password),
                Field::AgentCmd => self.save_agent_cmd(cx),
                Field::LocalUrl => self.save_local_url(cx),
                Field::Secret => self.save_secret(cx),
                Field::Ws(_) => self.save_ws(cx),
                Field::KeyName | Field::KeyText => self.add_custom(cx),
                Field::MemQuery => self.field = None,
                Field::MemEdit => self.save_memory_edit(cx),
                Field::Job(_) => self.save_job(cx),
                Field::Ext => self.save_ext_text(cx),
                Field::SttPath => self.add_custom_model(cx),
                Field::Cal(t) => self.cal_submit(t, cx),
                Field::Pw(t) => self.pw_enter(t, cx),
                Field::Picker => {
                    let sel = self.picker.as_ref().map_or(0, |p| p.sel);
                    if let Some((value, _)) = self.picker_items().into_iter().nth(sel) {
                        self.picker_pick(value, cx);
                    }
                }
            },
            TextInputEvent::Cancel => match field {
                Field::Password | Field::HiddenSsid => self.close_connect(),
                Field::AgentCmd => {
                    self.field = None;
                    if let Some(a) = self.agent.ready() {
                        self.cmd_edit = a.cmd.clone();
                    }
                }
                Field::LocalUrl => {
                    self.field = None;
                    if let Some(a) = self.agent.ready() {
                        self.local_edit = a.providers.local_url.clone();
                    }
                }
                Field::Secret => self.close_secret(),
                Field::KeyName | Field::KeyText => self.close_form(),
                Field::MemQuery => {
                    self.mem.query.clear();
                    self.field = None;
                }
                Field::MemEdit => self.close_memory_edit(),
                Field::Picker => self.close_picker(),
                Field::Ws(_) => self.field = None,
                Field::Job(_) => self.close_job(),
                Field::Ext => self.close_ext_edit(),
                Field::SttPath => self.field = None,
                Field::Cal(_) => self.close_cal_form(),
                Field::Pw(_) => self.close_pw(),
            },
            TextInputEvent::Mention(_) => return,
        }
        cx.notify();
    }

    fn search_event(&mut self, input: Entity<TextInput>, ev: &TextInputEvent, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Changed => {
                self.query = input.read(cx).text().to_string();
                self.cursor = 0;
                self.kbd = false;
            }
            TextInputEvent::Submit(_) if self.query.is_empty() => self.open_section(self.sel, cx),
            TextInputEvent::Submit(_) => {
                if let Some(n) = self.nav.get(self.cursor).copied() {
                    match n.sec {
                        Some(i) => self.open_section(i, cx),
                        None => self.nudge(n.id, 0, cx),
                    }
                }
            }
            // Esc clears the search first; on the home screen with nothing typed it closes Settings
            // (it was the innermost thing open).
            TextInputEvent::Cancel if esc_closes(self.home, &self.query) => cx.quit(),
            TextInputEvent::Cancel => {
                self.query.clear();
                self.cursor = 0;
            }
            TextInputEvent::Mention(_) => return,
        }
        cx.notify();
    }

    /// An arrow key in an input, before the input moves its caret: the picker's list and the home
    /// search's grid and results take it. Left/Right step a setting row only once the keyboard moved
    /// through the results; otherwise they move the caret.
    fn arrow(&mut self, key: &str, cx: &mut Context<Self>) {
        let handled = match self.field {
            Some(Field::Picker) if matches!(key, "up" | "down") => {
                let n = self.picker_items().len();
                if let Some(p) = self.picker.as_mut() {
                    p.sel = if key == "up" { p.sel.saturating_sub(1) } else { (p.sel + 1).min(n.saturating_sub(1)) };
                    self.picker_scroll.scroll_to_item(p.sel);
                }
                true
            }
            None if self.search_focused() && self.home => self.home_arrow(key, cx),
            _ => false,
        };
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn home_arrow(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.query.is_empty() {
            if matches!(key, "up" | "down") {
                self.kbd = true;
                self.move_cursor(if key == "up" { -1 } else { 1 });
                return true;
            }
            let row = self.nav.get(self.cursor).copied().filter(|n| self.kbd && n.sec.is_none());
            if let Some(n) = row {
                self.nudge(n.id, if key == "left" { -1 } else { 1 }, cx);
            }
            return row.is_some();
        }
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
            self.reveal_sel();
        }
        true
    }

    /// Brings the inputs in line with the view state (text set or cleared by the view) and gives the
    /// keyboard to the field that types, the home search, or the window.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut all: Vec<(Option<Field>, Entity<TextInput>)> = self.inputs.iter().map(|(f, i)| (Some(*f), i.clone())).collect();
        all.push((None, self.search.clone()));
        for (field, input) in all {
            let want = match field {
                Some(f) => self.text_mut(f).map(|t| t.clone()).unwrap_or_default(),
                None => self.query.clone(),
            };
            if input.read(cx).text() != want {
                input.update(cx, |i, cx| i.set_text(want, window, cx));
            }
        }
        if let Some(p) = self.picker.as_ref() {
            let placeholder = i18n::t(match p.kind {
                sections::picker::PickKind::Zone => "zone_search",
                sections::picker::PickKind::Layout => "layout_search",
                sections::picker::PickKind::Model(_) | sections::picker::PickKind::Task(_) => "model_search",
            });
            self.inputs[&Field::Picker].update(cx, |i, cx| i.set_placeholder(placeholder, cx));
        }
        let handle = match self.field.filter(|_| !self.recording()) {
            Some(f) => self.inputs[&f].focus_handle(cx),
            None if self.search_focused() => self.search.focus_handle(cx),
            None => self.focus.clone(),
        };
        if !handle.is_focused(window) {
            window.focus(&handle, cx);
        }
    }

    fn section_key(&mut self, key: &str, typed: Option<String>, cx: &mut Context<Self>) {
        let at = self.nav.get(self.cursor).map(|n| n.id);
        match key {
            "escape" if self.armed.is_some() => self.armed = None,
            "escape" if self.keys.clash.is_some() => self.keys.clash = None,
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

    /// os-files' header: the focus dot, back (in a section), the open section as the document (or
    /// Settings on the home screen), the window keys.
    fn header(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let in_section = !self.home;
        kit::title_strip(focused)
            .when(in_section, |d| {
                d.child(Key::new("back", Icon::ArrowLeft, i18n::t("back").sentence()).keys("ESC").el().on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_home(cx))))
            })
            .map(|d| {
                if in_section {
                    let s = &SECTIONS[self.section];
                    d.child(kit::doc_name(s.icon, i18n::t(s.title).sentence())).child(kit::quiet(i18n::t("settings").sentence()))
                } else {
                    d.child(kit::doc_name(Icon::Settings, i18n::t("settings").sentence()))
                }
            })
            .child(kit::spacer())
            .child(kit::window_keys())
    }

    fn search_box(&self) -> impl IntoElement {
        let g = self.geo();
        div()
            .absolute()
            .left(px(g.pad))
            .right(px(g.pad))
            .top(px(g.search_top))
            .h(px(g.search_h))
            .px(px(if g.rows { 12.0 } else { 16.0 }))
            .flex()
            .items_center()
            .gap(px(12.0))
            // The field being typed in: sunken on the desk (os-files' editing crumb).
            .rounded(px(14.0))
            .bg(style::bg())
            .border_1()
            .border_color(style::edge())
            .cursor_text()
            .child(icon(Icon::Search, 18.0, style::muted()))
            .child(div().flex_1().min_w_0().child(self.search.clone()))
    }

    fn grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let g = self.geo();
        let vw = self.viewport.0;
        let mut tiles = div().relative().w_full().h(px(g.grid_h(SECTIONS.len())));
        for (i, s) in SECTIONS.iter().enumerate() {
            let (x, y, w, h) = g.tile(vw, i);
            let on = self.kbd && self.sel == i;
            let key = div()
                .id(SharedString::from(format!("tile-{}", s.id)))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .rounded(px(style::RADIUS))
                .bg(if on { style::card_hover() } else { style::card() })
                .border_1()
                .border_color(if on { style::edge_lit() } else { style::edge() })
                .cursor_pointer()
                .hover(|st| st.bg(style::card_hover()).border_color(style::edge_lit()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.open_section(i, cx);
                    cx.notify();
                }));
            let summary = self.summary(s.id).sentence();
            tiles = tiles.child(if g.rows {
                // An eighth of a screen: one line per section, the title first.
                key.px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(icon(s.icon, 16.0, style::muted()).flex_none())
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(i18n::t(s.title)))
                    .child(div().flex_none().max_w(px(w * 0.4)).truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(style::muted()).child(summary))
            } else {
                let narrow = g.width == os_ui::fit::Width::Narrow;
                key.p(px(if narrow { 12.0 } else { 16.0 }))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(icon(s.icon, if narrow { 18.0 } else { 20.0 }, style::muted()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(if narrow { 4.0 } else { 6.0 }))
                            .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(if narrow { 14.0 } else { 15.0 })).text_color(style::text()).child(i18n::t(s.title)))
                            .child(div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(style::muted()).truncate().child(summary)),
                    )
            });
        }
        div()
            .id("grid")
            .absolute()
            .left_0()
            .right_0()
            .top(px(g.grid_y))
            .bottom_0()
            .overflow_y_scroll()
            .track_scroll(&self.grid_scroll)
            .child(tiles)
    }

    fn results(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let exts: Vec<os_setext::Ext> = self.ext.valid().cloned().collect();
        let hits = catalog::search(&self.query, &exts);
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
                            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(i18n::t(SECTIONS[i].title)))
                            .child(ui::label(self.summary(SECTIONS[i].id)).text_color(style::faint()).flex_none().max_w(px(140.0)).truncate())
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
                Hit::ExtRow(s, r) => {
                    if let Some(r) = self.setting_row(ext::rid(&exts[s].id, &exts[s].rows[r].key), n, true, cx) {
                        rows.push(r);
                    }
                }
                Hit::ExtSection(s) => {
                    let installed = catalog::section_index("installed").unwrap_or(0);
                    let index = self.nav.len();
                    self.nav.push(Nav { id: "", module: n, sec: Some(installed) });
                    let on = self.kbd && self.cursor == index;
                    let x = &exts[s];
                    let target = x.id.clone();
                    rows.push(
                        div()
                            .id(SharedString::from(format!("hit-x-{}", x.id)))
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
                            .child(icon(sections::installed::ext_icon(&x.icon), 16.0, style::muted()))
                            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(x.title.get(i18n::lang() == i18n::Lang::Tr).to_string()))
                            .child(ui::label(i18n::t("sec_installed")).text_color(style::faint()))
                            .child(icon(Icon::ChevronRight, 16.0, style::muted()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.ext.focus = Some(target.clone());
                                this.open_section(installed, cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
            }
        }
        for (owner, label, keys) in self.shortcut_hits(&self.query) {
            let n = rows.len();
            rows.push(self.shortcut_hit_row(n, owner, label, keys, cx));
        }
        if self.cursor >= self.nav.len() {
            self.cursor = 0;
        }
        let empty = rows.is_empty();
        let g = self.geo();
        div()
            .id("results")
            .absolute()
            .left(px(g.pad))
            .right(px(g.pad))
            .top(px(g.grid_y))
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
        // From the key's colour (a raised card) to the page's, the window body the modules stand on as
        // raised panes (os-files' tone ladder); at rest the body itself shows through.
        let shade = style::blend(style::card(), chrome::window_fill(), fade);
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .rounded(px(radius))
            .overflow_hidden()
            .when(fade < 1.0, |d| d.bg(shade))
            .when(fade < 1.0, |d| d.border_1().border_color(style::edge()))
            .child(
                div().absolute().left(px(-x)).top(px(-y)).w(px(pw)).h(px(ph)).opacity(fade).child(
                    // A centred column: on a wide screen the page reads as a sheet, not a strip on the left.
                    div().id("content").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(
                        div().w_full().flex().justify_center().child(
                            div()
                                .w_full()
                                .max_w(px(900.0))
                                .flex()
                                .flex_col()
                                .gap(px(14.0))
                                .px(px(self.geo().page_pad))
                                .pt(px(if self.geo().rows { 14.0 } else { 22.0 }))
                                .pb(px(28.0))
                                .child(div().font_family(style::sans()).text_size(px(style::size::TITLE)).text_color(style::text()).child(i18n::t(SECTIONS[self.section].title)))
                                .children(body),
                        ),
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
            "display" => self.monitors.ready().and_then(|l| l.first()).map(|m| format!("{}×{} {:.0} Hz", m.width, m.height, m.refresh)).unwrap_or_default(),
            "sound" => match self.ctl("mute") {
                Ctl::Toggle(true) => i18n::t("muted").to_string(),
                _ => ctl_text("volume"),
            },
            "uisounds" => ctl_text("ui_sounds"),
            "appearance" => ctl_text("theme"),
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
            "calendar" => self.calendar_summary(),
            "language" => ctl_text("lang"),
            "apps" => ctl_text("app_browser"),
            "workspaces" => i18n::tf("count_workspaces", self.ws.list.len()),
            "shortcuts" => self.shortcuts_summary(),
            "agent" => ctl_text("harness"),
            "permissions" => ctl_text("approvals"),
            "user" => ctl_text("user_name"),
            "data" => ctl_text("attic_days"),
            "updates" => ctl_text("updates_check"),
            "installed" => self.installed_summary(),
            _ => ctl_text("hostname"),
        }
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        self.viewport = (vp.width.as_f32(), vp.height.as_f32());
        self.sync_inputs(window, cx);
        self.cols = self.geo().cols;
        ui::set_narrow(os_ui::fit::Width::of(self.viewport.0) <= os_ui::fit::Width::Narrow);
        self.nav.clear();

        // The searchable picker comes in on the shared reveal (frames only while it moves).
        self.picker_phase = self.picker_reveal.step();
        if self.picker_phase.moving {
            window.request_animation_frame();
        }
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
            let home_fade = morph_state.map_or(1.0, |(_, _, f, _)| 1.0 - f);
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
        // The password sheet rises over the window (frames only while it moves).
        let pw_p = self.pw.presence.step(self.pw.open, os_ui::look::look().reduce_motion);
        if self.pw.presence.moving() {
            window.request_animation_frame();
        }
        let pw_sheet = self.pw.presence.visible().then(|| self.pw_sheet(pw_p, cx));

        div()
            .id("os-settings")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(os_ui::chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| this.on_key(ev, cx)))
            // The inputs' arrows pass here first (the home grid and results, the picker's list).
            .capture_action(cx.listener(|this, _: &input::Up, _w, cx| this.arrow("up", cx)))
            .capture_action(cx.listener(|this, _: &input::Down, _w, cx| this.arrow("down", cx)))
            .capture_action(cx.listener(|this, _: &input::Left, _w, cx| this.arrow("left", cx)))
            .capture_action(cx.listener(|this, _: &input::Right, _w, cx| this.arrow("right", cx)))
            .child(self.header(window.is_window_active(), cx))
            .child(area)
            .children(pw_sheet)
    }
}

/// Esc in the search: on the home screen with nothing typed, Settings closes; otherwise the query clears.
fn esc_closes(home: bool, query: &str) -> bool {
    home && query.is_empty()
}

#[cfg(test)]
mod esc_tests {
    #[test]
    fn esc_clears_the_search_then_closes() {
        assert!(!super::esc_closes(true, "wifi"));
        assert!(super::esc_closes(true, ""));
        // Leaving a section's closing morph is not the home screen yet.
        assert!(!super::esc_closes(false, ""));
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    if let Some(code) = cli::run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    gpui_platform::application().run(|cx: &mut App| {
        // A theme change in Settings redraws every window at once (look.rs).
        os_ui::look::watch(cx);
        input::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1040.0), px(720.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Settings".into()), ..Default::default() }),
            app_id: Some("os-settings".into()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| Settings::new(window, cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            view
        })
        .expect("could not open the settings window");
        cx.on_window_closed(|cx, _| {
            sections::shortcuts::window_closed();
            cx.quit();
        })
        .detach();
    });
}
