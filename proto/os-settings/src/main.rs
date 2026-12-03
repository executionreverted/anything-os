//! os-settings: system settings of the LLM-first OS.
//! Left: numbered sections. Right: modules for the selected section. Every system call (hyprctl,
//! pw-dump/wpctl, nmcli, busctl/bluetoothctl, file walks) runs on the background executor; results come
//! back with a single notify, so the window only redraws when something changed. Sections that mirror
//! live state (sound, network, bluetooth) re-read it on a slow timer only while they are visible, and
//! only redraw when the snapshot differs.
mod agent;
mod audio;
mod bt;
mod i18n;
mod sections;
mod sys;
mod ui;
mod wifi;

use gpui::{
    div, prelude::*, px, size, App, Bounds, ClickEvent, Context, FocusHandle, KeyDownEvent, SharedString, Task, TitlebarOptions, Window,
    WindowBounds, WindowOptions,
};
use i18n::Upper;
use os_ui::{chrome, style};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

pub const HEADER_H: f32 = 40.0;
pub const NAV_W: f32 = 232.0;

/// (id, i18n key for the nav label, i18n key for the title). The id is also the deep-link name.
pub const SECTIONS: [(&str, &str, &str); 8] = [
    ("language", "sec_language", "title_language"),
    ("display", "sec_display", "title_display"),
    ("sound", "sec_sound", "title_sound"),
    ("network", "sec_network", "title_network"),
    ("bluetooth", "sec_bluetooth", "title_bluetooth"),
    ("agent", "sec_agent", "title_agent"),
    ("data", "sec_data", "title_data"),
    ("about", "sec_about", "title_about"),
];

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

/// Text field that currently receives typing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field {
    Password,
    HiddenSsid,
    AgentCmd,
    Secret,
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

pub struct Settings {
    pub focus: FocusHandle,
    pub section: usize,
    pub field: Option<Field>,
    /// A destructive key pressed once ("press again"): its id.
    pub armed: Option<String>,
    /// Live re-read of the visible section; dropping it stops the timer.
    poll: Option<Task<()>>,
    /// Background reads in flight (no overlapping polls).
    inflight: HashSet<&'static str>,
    // language
    pub lang_msg: Msg,
    // display
    pub monitors: Load<Vec<sys::Monitor>>,
    pub picks: HashMap<String, Pick>,
    pub display_busy: bool,
    pub display_msg: Msg,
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
    // bluetooth
    pub bt: Load<Result<bt::Bt, bt::Missing>>,
    /// What is running: "power", "discoverable", "scan" or a device address.
    pub bt_busy: Option<String>,
    pub bt_msg: Msg,
    // agent
    pub agent: Load<agent::AgentCfg>,
    pub cmd_edit: String,
    pub secret_name: Option<String>,
    pub secret_edit: String,
    pub agent_msg: Msg,
    /// Agent module (1-based) that shows `agent_msg`.
    pub agent_msg_at: usize,
    // data
    pub attic_days: u64,
    pub data: Load<(sys::DirInfo, sys::DirInfo)>,
    pub data_msg: Msg,
    // about
    pub about: Load<sys::About>,
}

impl Settings {
    fn new(cx: &mut Context<Self>) -> Self {
        // Optional deep link: OS_SETTINGS_SECTION=1..8 or a section id (e.g. "bluetooth"), or argv[1].
        let start = std::env::args().nth(1).or_else(|| std::env::var("OS_SETTINGS_SECTION").ok()).and_then(|s| {
            let s = s.to_lowercase();
            s.parse::<usize>().ok().map(|n| n.saturating_sub(1)).or_else(|| SECTIONS.iter().position(|(id, _, _)| *id == s))
        });
        let mut s = Self {
            focus: cx.focus_handle(),
            section: start.unwrap_or(0).min(SECTIONS.len() - 1),
            field: None,
            armed: None,
            poll: None,
            inflight: HashSet::new(),
            lang_msg: None,
            monitors: Load::Loading,
            picks: HashMap::new(),
            display_busy: false,
            display_msg: None,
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
            bt: Load::Loading,
            bt_busy: None,
            bt_msg: None,
            agent: Load::Loading,
            cmd_edit: String::new(),
            secret_name: None,
            secret_edit: String::new(),
            agent_msg: None,
            agent_msg_at: 0,
            attic_days: 7,
            data: Load::Loading,
            data_msg: None,
            about: Load::Loading,
        };
        s.load_display(cx);
        s.load_sound(cx);
        s.load_network(None, cx);
        s.load_bt(cx);
        s.load_agent(cx);
        s.load_data(cx);
        s.load_about(cx);
        s.start_poll(cx);
        s
    }

    pub fn section_id(&self) -> &'static str {
        SECTIONS[self.section].0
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

    /// (Re)starts the slow timer for the visible section, if it shows live state.
    fn start_poll(&mut self, cx: &mut Context<Self>) {
        self.poll = None;
        let every = match self.section_id() {
            "sound" | "bluetooth" => 2,
            "network" => 4,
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
            _ => {}
        }
    }

    // ----- input -----------------------------------------------------------------------------

    fn go(&mut self, section: usize, cx: &mut Context<Self>) {
        if section != self.section {
            self.section = section;
            self.field = None;
            self.armed = None;
            self.start_poll(cx);
            // Fresh state when arriving.
            self.poll_tick(cx);
            if self.section_id() == "agent" {
                self.load_agent(cx);
            }
        }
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

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        if let Some(field) = self.field {
            let buf = match field {
                Field::Password => &mut self.password,
                Field::HiddenSsid => &mut self.ssid_edit,
                Field::AgentCmd => &mut self.cmd_edit,
                Field::Secret => &mut self.secret_edit,
            };
            match key {
                "backspace" => {
                    if m.control || m.alt {
                        buf.clear();
                    } else {
                        buf.pop();
                    }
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
                },
                "v" if m.control || m.platform => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        buf.push_str(t.lines().next().unwrap_or("").trim_end());
                    }
                }
                _ => {
                    if let Some(c) = ks.key_char.as_ref().filter(|_| !m.control && !m.platform) {
                        buf.push_str(c);
                    } else {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match key {
            "up" | "k" => self.go(self.section.saturating_sub(1), cx),
            "down" | "j" => self.go((self.section + 1).min(SECTIONS.len() - 1), cx),
            "escape" if self.armed.is_some() => self.armed = None,
            k if k.len() == 1 && k.chars().next().is_some_and(|c| ('1'..='9').contains(&c)) => {
                let n = k.parse::<usize>().unwrap_or(1);
                if n > SECTIONS.len() {
                    return;
                }
                self.go(n - 1, cx)
            }
            _ => return,
        }
        cx.notify();
    }

    // ----- frame -----------------------------------------------------------------------------

    fn header(&self, focused: bool) -> impl IntoElement {
        div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(16.0))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(style::edge())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(div().size(px(6.0)).rounded_full().bg(if focused { style::red() } else { style::faint() }))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(i18n::t("settings")))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(i18n::t(SECTIONS[self.section].1))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
                            .gap(px(14.0))
                            .font_family(style::mono())
                            .text_size(px(10.0))
                            .text_color(style::faint())
                            .child(i18n::t("nav_hint"))
                            .child(format!("{:02}/{:02}", self.section + 1, SECTIONS.len())),
                    )
                    .child(chrome::window_controls()),
            )
    }

    fn nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(NAV_W))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(12.0))
            .border_r_1()
            .border_color(style::edge())
            .children(SECTIONS.iter().enumerate().map(|(i, (_, k, _))| {
                let on = i == self.section;
                div()
                    .id(SharedString::from(format!("nav-{i}")))
                    .h(px(40.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .rounded(px(10.0))
                    .border_1()
                    .font_family(style::mono())
                    .text_size(px(11.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(style::tile()).border_color(style::edge_lit()))
                    .when(!on, |d| d.border_color(style::bg()).hover(|s| s.bg(style::tile_hover())).active(|s| s.bg(style::key())))
                    .child(div().text_color(style::faint()).child(format!("{:02}", i + 1)))
                    .child(div().flex_1().text_color(if on { style::text() } else { style::muted() }).child(i18n::t(k).upper()))
                    .when(on, |d| d.child(ui::dot(true)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.go(i, cx);
                        cx.notify();
                    }))
            }))
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let body = self.section_body(cx);
        let (_, _, title_key) = SECTIONS[self.section];
        div()
            .id("os-settings")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(style::bg())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| this.on_key(ev, cx)))
            .child(self.header(focused))
            .child(
                div().flex_1().min_h_0().flex().child(self.nav(cx)).child(
                    div()
                        .id("content")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(16.0))
                                .px(px(28.0))
                                .py(px(24.0))
                                .max_w(px(820.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_end()
                                        .gap(px(14.0))
                                        .pb(px(6.0))
                                        .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::faint()).pb(px(5.0)).child(format!("{:02}", self.section + 1)))
                                        .child(div().font_family(style::sans()).text_size(px(style::size::TITLE)).text_color(style::text()).child(i18n::t(title_key))),
                                )
                                .children(body),
                        ),
                ),
            )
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
