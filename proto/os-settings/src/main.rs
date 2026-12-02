//! os-settings: system settings of the LLM-first OS.
//! Left: numbered sections. Right: modules for the selected section. Every system call (hyprctl, wpctl,
//! nmcli, file walks) runs on the background executor; results come back with a single notify, so the
//! window only redraws when something changed (CPU rendering in the VM: no continuous animation).
mod i18n;
mod sections;
mod sys;
mod ui;

use gpui::{
    div, prelude::*, px, size, App, Bounds, ClickEvent, Context, FocusHandle, KeyDownEvent, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowOptions,
};
use i18n::Upper;
use os_ui::style;
use std::collections::HashMap;

pub const HEADER_H: f32 = 40.0;
pub const NAV_W: f32 = 232.0;

/// (i18n key for the nav label, i18n key for the title)
pub const SECTIONS: [(&str, &str); 7] = [
    ("sec_language", "title_language"),
    ("sec_display", "title_display"),
    ("sec_sound", "title_sound"),
    ("sec_network", "title_network"),
    ("sec_agent", "title_agent"),
    ("sec_data", "title_data"),
    ("sec_about", "title_about"),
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
    AgentCmd,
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
    // 01 language
    pub restart_armed: bool,
    pub lang_msg: Msg,
    // 02 display
    pub monitors: Load<Vec<sys::Monitor>>,
    pub picks: HashMap<String, Pick>,
    pub display_busy: bool,
    pub display_msg: Msg,
    // 03 sound
    pub sound: Load<sys::Sound>,
    pub sound_msg: Msg,
    // 04 network
    pub net: Load<sys::Net>,
    pub net_scanning: bool,
    pub wifi_sel: Option<String>,
    pub password: String,
    pub net_busy: bool,
    pub net_msg: Msg,
    // 05 agent
    pub agent: Load<sys::AgentCfg>,
    pub cmd_edit: String,
    pub agent_msg: Msg,
    // 06 data
    pub attic_days: u64,
    pub data: Load<(sys::DirInfo, sys::DirInfo)>,
    pub data_msg: Msg,
    // 07 about
    pub about: Load<sys::About>,
}

impl Settings {
    fn new(cx: &mut Context<Self>) -> Self {
        // Optional deep link: OS_SETTINGS_SECTION=1..7 or a section name (e.g. "network"), or argv[1].
        let start = std::env::args().nth(1).or_else(|| std::env::var("OS_SETTINGS_SECTION").ok()).and_then(|s| {
            let s = s.to_lowercase();
            s.parse::<usize>().ok().map(|n| n.saturating_sub(1)).or_else(|| SECTIONS.iter().position(|(k, _)| k.trim_start_matches("sec_") == s))
        });
        let mut s = Self {
            focus: cx.focus_handle(),
            section: start.unwrap_or(0).min(SECTIONS.len() - 1),
            field: None,
            restart_armed: false,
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
            password: String::new(),
            net_busy: false,
            net_msg: None,
            agent: Load::Loading,
            cmd_edit: String::new(),
            agent_msg: None,
            attic_days: 7,
            data: Load::Loading,
            data_msg: None,
            about: Load::Loading,
        };
        s.load_display(cx);
        s.load_sound(cx);
        s.load_network(false, cx);
        s.load_agent(cx);
        s.load_data(cx);
        s.load_about(cx);
        s
    }

    /// Runs `work` on the background executor, then `done` on the UI thread followed by one redraw.
    pub fn bg<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |view, cx| {
                done(view, r, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ----- loaders ---------------------------------------------------------------------------

    pub fn load_display(&mut self, cx: &mut Context<Self>) {
        self.monitors = Load::Loading;
        self.bg(cx, sys::monitors, |this, r, _| {
            if let Ok(list) = &r {
                this.picks = list.iter().map(|m| (m.name.clone(), Pick { w: m.width, h: m.height, rate: m.refresh, scale: m.scale })).collect();
            }
            this.monitors = r.into();
        });
    }

    pub fn load_sound(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, sys::sound, |this, r, _| this.sound = r.into());
    }

    pub fn load_network(&mut self, rescan: bool, cx: &mut Context<Self>) {
        self.net_scanning = true;
        self.bg(cx, move || sys::network(rescan), |this, r, _| {
            this.net_scanning = false;
            this.net = r.into();
        });
    }

    pub fn load_agent(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, sys::agent_cfg, |this, r, _| {
            if let Ok(c) = &r {
                if this.field != Some(Field::AgentCmd) {
                    this.cmd_edit = c.cmd.clone();
                }
            }
            this.agent = r.into();
        });
    }

    pub fn load_data(&mut self, cx: &mut Context<Self>) {
        self.bg(
            cx,
            || (sys::attic_days(), sys::dir_info(&sys::attic_dir()), sys::dir_info(&sys::artifacts_dir())),
            |this, (days, attic, artifacts), _| {
                this.attic_days = days;
                this.data = Load::Ready((attic, artifacts));
            },
        );
    }

    pub fn load_about(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, sys::about, |this, a, _| this.about = Load::Ready(a));
    }

    // ----- actions ---------------------------------------------------------------------------

    pub fn set_lang(&mut self, lang: i18n::Lang, cx: &mut Context<Self>) {
        i18n::set_lang(lang);
        self.bg(cx, move || sys::save_lang(lang.code()), move |this, r, _| {
            this.lang_msg = Some(r.map(|_| i18n::tf("lang_saved", lang.code().to_uppercase())));
        });
    }

    pub fn restart_shell(&mut self, cx: &mut Context<Self>) {
        if !self.restart_armed {
            self.restart_armed = true;
            self.lang_msg = Some(Ok(i18n::t("restart_confirm").to_string()));
            return;
        }
        self.restart_armed = false;
        self.bg(cx, sys::restart_shell, |this, r, _| {
            this.lang_msg = Some(match r {
                Ok(true) => Ok(i18n::t("restart_done").to_string()),
                Ok(false) => Err(i18n::t("restart_none").to_string()),
                Err(e) => Err(e),
            });
        });
    }

    pub fn apply_display(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(p) = self.picks.get(&name).copied() else { return };
        self.display_busy = true;
        self.display_msg = None;
        let n = name.clone();
        self.bg(cx, move || sys::apply_monitor(&n, p.w, p.h, p.rate, p.scale), move |this, r, cx| {
            this.display_busy = false;
            this.display_msg = Some(r.map(|_| i18n::tf("display_applied", format!("{name} {}x{} @ {:.0} · {}", p.w, p.h, p.rate, sys::fmt_scale(p.scale)))));
            this.load_display(cx);
        });
    }

    pub fn set_volume(&mut self, pct: u32, cx: &mut Context<Self>) {
        let Load::Ready(s) = &mut self.sound else { return };
        let backend = s.backend;
        s.volume = pct.min(100);
        self.bg(cx, move || sys::set_volume(backend, pct), |this, r, cx| {
            this.sound_msg = r.err().map(|e| Err(e.text()));
            this.load_sound(cx);
        });
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let Load::Ready(s) = &mut self.sound else { return };
        let backend = s.backend;
        s.muted = !s.muted;
        let mute = s.muted;
        self.bg(cx, move || sys::set_mute(backend, mute), |this, r, cx| {
            this.sound_msg = r.err().map(|e| Err(e.text()));
            this.load_sound(cx);
        });
    }

    pub fn select_wifi(&mut self, ssid: Option<String>) {
        self.password.clear();
        self.net_msg = None;
        self.field = if ssid.is_some() { Some(Field::Password) } else { None };
        self.wifi_sel = ssid;
    }

    pub fn connect_wifi(&mut self, cx: &mut Context<Self>) {
        let Some(ssid) = self.wifi_sel.clone() else { return };
        // Take the password out of the view state right away; it only lives in the nmcli call.
        let pw = std::mem::take(&mut self.password);
        self.field = None;
        self.net_busy = true;
        self.net_msg = Some(Ok(i18n::t("connecting").to_string()));
        let s = ssid.clone();
        self.bg(cx, move || sys::wifi_connect(&s, Some(pw)), move |this, r, cx| {
            this.net_busy = false;
            match r {
                Ok(()) => {
                    this.wifi_sel = None;
                    this.net_msg = Some(Ok(i18n::tf("connected_to", &ssid)));
                }
                Err(e) => this.net_msg = Some(Err(e.text())),
            }
            this.load_network(false, cx);
        });
    }

    pub fn save_agent_cmd(&mut self, cx: &mut Context<Self>) {
        let cmd = self.cmd_edit.trim().to_string();
        if cmd.is_empty() {
            return;
        }
        self.field = None;
        self.bg(cx, move || sys::save_agent_cmd(&cmd), |this, r, cx| {
            this.agent_msg = Some(r.map(|_| i18n::t("saved").to_string()));
            this.load_agent(cx);
        });
    }

    pub fn set_heartbeat(&mut self, secs: u64, cx: &mut Context<Self>) {
        if let Load::Ready(a) = &mut self.agent {
            a.heartbeat_secs = secs;
        }
        self.bg(cx, move || sys::save_heartbeat(secs), |this, r, _| {
            this.agent_msg = Some(r.map(|_| i18n::t("saved").to_string()));
        });
    }

    pub fn set_attic_days(&mut self, days: u64, cx: &mut Context<Self>) {
        let days = days.clamp(1, 30);
        if days == self.attic_days {
            return;
        }
        self.attic_days = days;
        self.bg(cx, move || sys::save_attic_days(days), |this, r, _| {
            this.data_msg = Some(r.map(|_| i18n::t("saved").to_string()));
        });
    }

    pub fn open_attic(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, sys::open_attic, |this, r, _| {
            this.data_msg = r.err().map(|e| Err(e.text()));
        });
    }

    // ----- input -----------------------------------------------------------------------------

    fn go(&mut self, section: usize) {
        if section != self.section {
            self.section = section;
            self.field = None;
            self.restart_armed = false;
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        if let Some(field) = self.field {
            let buf = match field {
                Field::Password => &mut self.password,
                Field::AgentCmd => &mut self.cmd_edit,
            };
            match key {
                "backspace" => {
                    if m.control || m.alt {
                        buf.clear();
                    } else {
                        buf.pop();
                    }
                }
                "enter" => match field {
                    Field::Password => self.connect_wifi(cx),
                    Field::AgentCmd => self.save_agent_cmd(cx),
                },
                "escape" => match field {
                    Field::Password => self.select_wifi(None),
                    Field::AgentCmd => {
                        self.field = None;
                        if let Some(a) = self.agent.ready() {
                            self.cmd_edit = a.cmd.clone();
                        }
                    }
                },
                "v" if m.control || m.platform => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        buf.push_str(t.lines().next().unwrap_or(""));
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
            "up" | "k" => self.go(self.section.saturating_sub(1)),
            "down" | "j" => self.go((self.section + 1).min(SECTIONS.len() - 1)),
            k if k.len() == 1 && ('1'..='7').contains(&k.chars().next().unwrap()) => self.go(k.parse::<usize>().unwrap() - 1),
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
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(i18n::t(SECTIONS[self.section].0))),
            )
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
            .children(SECTIONS.iter().enumerate().map(|(i, (k, _))| {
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
                        this.go(i);
                        cx.notify();
                    }))
            }))
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let body = self.section_body(cx);
        let (_, title_key) = SECTIONS[self.section];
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
        let bounds = Bounds::centered(None, size(px(1040.0), px(700.0)), cx);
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
