//! The sections and the setting rows they share with search. A setting is described once: `ctl(id)`
//! reads its control from the loaded state, `set(id, value)` changes it (live, no save step), and
//! `setting_row` draws it the same way in its section and in the search results, with an ASK key
//! that hands the setting to the OS agent. Lists and pickers (Wi-Fi networks, devices, keys, grants,
//! time zones) are custom modules in their section; search finds them as rows that open the section.
mod about;
mod agent;
mod appearance;
mod apps;
mod bluetooth;
pub mod calendar;
pub mod collections;
mod data;
mod datetime;
pub mod dictation;
pub mod display;
mod input;
pub mod installed;
mod language;
pub mod memory;
pub mod automations;
pub mod jobs;
mod network;
mod night;
mod notifications;
mod permissions;
pub mod picker;
mod power;
mod remote;
pub mod shortcuts;
mod snapshots;
pub mod timeline;
mod sound;
mod uisounds;
mod updates;
pub mod user;
pub mod workspaces;

use crate::catalog::{self, SECTIONS};
use crate::i18n::{self, Sentence};
use crate::{sys, ui, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Div, Entity, SharedString, Stateful};
use os_ui::icons::Icon;
use os_ui::input::TextInput;
use os_ui::style;

/// The control of one setting, as currently loaded.
#[derive(Clone, Debug, PartialEq)]
pub enum Ctl {
    Toggle(bool),
    /// Options (value, label) and the current value.
    Choice(Vec<(String, String)>, String),
    /// A number stepped by `step`; `text` is how the current value reads.
    Level { v: f64, min: f64, max: f64, step: f64, text: String },
    /// A key: its icon, then its few words (sentence case). `value` is the state, shown quietly before it
    /// ("" = nothing; a few words, never a sentence); `danger` keys arm first.
    Action { icon: Icon, label: String, value: String, danger: bool },
    Info(String),
    /// Text an installed app's section edits (text, path, colour): shown with an EDIT key, typed in place;
    /// `masked` (tokens, keys, passwords) never shows the value.
    Text { value: String, masked: bool, color: bool },
    /// A custom module in the section; search shows it as a row that opens the section.
    Open(String),
    Loading,
    /// Not available here (the reason).
    Off(String),
    /// Not shown at all (e.g. touchpad options without a touchpad, battery without a battery).
    Hidden,
}

impl Ctl {
    /// The value as words (for the agent prompt).
    fn value_text(&self) -> Option<String> {
        match self {
            Ctl::Toggle(b) => Some(i18n::t(if *b { "on" } else { "off" }).to_string()),
            Ctl::Choice(opts, cur) => opts.iter().find(|(v, _)| v == cur).map(|(_, l)| l.clone()),
            Ctl::Level { text, .. } => Some(text.clone()),
            Ctl::Info(s) | Ctl::Open(s) | Ctl::Action { value: s, .. } | Ctl::Text { value: s, masked: false, .. } if !s.is_empty() => Some(s.clone()),
            _ => None,
        }
    }
}

/// A value a control sends.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Bool(bool),
    Pick(String),
    Num(f64),
    Press,
}

/// A row the keyboard can reach: its setting and the index of the module (scroll child) it sits in.
#[derive(Clone, Copy, Debug)]
pub struct Nav {
    pub id: &'static str,
    pub module: usize,
    /// A section hit in the search results (then `id` is empty).
    pub sec: Option<usize>,
}

/// A section's content: modules in order (the scroll container's children).
#[derive(Default)]
pub struct Body {
    pub out: Vec<AnyElement>,
}

impl Body {
    pub fn push(&mut self, e: impl IntoElement) {
        self.out.push(e.into_any_element());
    }
}

/// Choice options from (value, i18n key) pairs.
pub(crate) fn opts(list: &[(&str, &'static str)]) -> Vec<(String, String)> {
    list.iter().map(|(v, k)| (v.to_string(), i18n::t(k).to_string())).collect()
}

impl Settings {
    pub fn section_body(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut b = Body::default();
        match self.section_id() {
            "network" => self.network(&mut b, cx),
            "bluetooth" => self.bluetooth(&mut b, cx),
            "display" => self.display(&mut b, cx),
            "sound" => self.sound_section(&mut b, cx),
            "uisounds" => self.uisounds(&mut b, cx),
            "appearance" => self.appearance(&mut b, cx),
            "input" => self.input_section(&mut b, cx),
            "shortcuts" => self.shortcuts_section(&mut b, cx),
            "power" => self.power_section(&mut b, cx),
            "notifications" => self.notifications(&mut b, cx),
            "datetime" => self.datetime(&mut b, cx),
            "calendar" => self.calendar_section(&mut b, cx),
            "language" => self.language(&mut b, cx),
            "apps" => self.apps_section(&mut b, cx),
            "workspaces" => b.out.extend(self.workspaces_section(cx)),
            "agent" => self.agent_section(&mut b, cx),
            "memory" => self.memory_section(&mut b, cx),
            "automations" => self.automations_section(&mut b, cx),
            "collections" => self.collections_section(&mut b, cx),
            "permissions" => self.permissions(&mut b, cx),
            "user" => self.user_section(&mut b, cx),
            "data" => self.data_section(&mut b, cx),
            "updates" => self.updates_section(&mut b, cx),
            "installed" => self.installed_section(&mut b, cx),
            _ => self.about_section(&mut b, cx),
        }
        b.out
    }

    /// Fresh state when a section opens (live sections also poll; see `start_poll`).
    pub fn on_enter(&mut self, cx: &mut Context<Self>) {
        match self.section_id() {
            "agent" => self.load_agent(cx),
            "memory" => self.load_memory(cx),
            "automations" => self.load_automations(cx),
            "collections" => self.load_collections(cx),
            "calendar" => self.load_calendar(cx),
            "shortcuts" => self.load_shortcuts(cx),
            "data" => self.load_data(cx),
            "display" => self.load_display(cx),
            "permissions" => self.load_grants(cx),
            "workspaces" => self.load_workspaces(cx),
            "updates" => self.enter_updates(cx),
            "installed" => self.load_ext(cx),
            _ => {}
        }
    }

    pub fn ctl(&self, id: &str) -> Ctl {
        if crate::ext::split(id).is_some() {
            return self.ext_ctl(id);
        }
        let Some(item) = catalog::item(id) else { return Ctl::Hidden };
        match item.section {
            "network" => self.network_ctl(id),
            "bluetooth" => self.bluetooth_ctl(id),
            "display" => self.display_ctl(id),
            "sound" => self.sound_ctl(id),
            "uisounds" => self.uisounds_ctl(id),
            "appearance" => self.appearance_ctl(id),
            "input" => self.input_ctl(id),
            "shortcuts" => self.shortcuts_ctl(id),
            "power" => self.power_ctl(id),
            "notifications" => self.notifications_ctl(id),
            "datetime" => self.datetime_ctl(id),
            "calendar" => self.calendar_ctl(id),
            "language" => self.language_ctl(id),
            "apps" => self.apps_ctl(id),
            "workspaces" => Ctl::Open(String::new()),
            "agent" => self.agent_ctl(id),
            "memory" => self.memory_ctl(id),
            "automations" => Ctl::Open(self.auto.list.as_ref().map(|l| i18n::tf("n_items", l.len())).unwrap_or_default()),
            "collections" => self.collections_ctl(id),
            "permissions" => self.permissions_ctl(id),
            "user" => self.user_ctl(id),
            "data" => self.data_ctl(id),
            "updates" => self.updates_ctl(id),
            _ => self.about_ctl(id),
        }
    }

    pub fn set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        self.row_msg = None;
        if crate::ext::split(id).is_some() {
            return self.ext_set(id, v, cx);
        }
        let Some(item) = catalog::item(id) else { return };
        match item.section {
            "network" => self.network_set(id, v, cx),
            "bluetooth" => self.bluetooth_set(id, v, cx),
            "display" => self.display_set(id, v, cx),
            "sound" => self.sound_set(id, v, cx),
            "uisounds" => self.uisounds_set(id, v, cx),
            "appearance" => self.appearance_set(id, v, cx),
            "input" => self.input_set(id, v, cx),
            "shortcuts" => self.shortcuts_set(id, v, cx),
            "power" => self.power_set(id, v, cx),
            "notifications" => self.notifications_set(id, v, cx),
            "datetime" => self.datetime_set(id, v, cx),
            "calendar" => self.calendar_set(id, v, cx),
            "language" => self.language_set(id, v, cx),
            "apps" => self.apps_set(id, v, cx),
            "agent" => self.agent_set(id, v, cx),
            "memory" => self.memory_set(id, v, cx),
            "collections" => self.collections_set(id, v, cx),
            "permissions" => self.permissions_set(id, v, cx),
            "user" => self.user_set(id, v, cx),
            "data" => self.data_set(id, v, cx),
            "updates" => self.updates_set(id, v, cx),
            "about" => self.about_set(id, v, cx),
            _ => {}
        }
    }

    /// Keyboard: `dir` 0 = activate (Enter/Space), -1 / +1 = left / right.
    pub fn nudge(&mut self, id: &'static str, dir: i32, cx: &mut Context<Self>) {
        match self.ctl(id) {
            Ctl::Toggle(b) => {
                let to = if dir == 0 { !b } else { dir > 0 };
                if to != b {
                    self.set(id, Val::Bool(to), cx);
                }
            }
            Ctl::Choice(options, cur) => {
                let n = options.len() as i32;
                if n == 0 {
                    return;
                }
                let at = options.iter().position(|(v, _)| *v == cur).map_or(-1, |i| i as i32);
                let to = if dir == 0 { (at + 1).rem_euclid(n) } else { (at + dir).clamp(0, n - 1) };
                if to != at {
                    self.set(id, Val::Pick(options[to as usize].0.clone()), cx);
                }
            }
            Ctl::Level { v, min, max, step, .. } if dir != 0 => {
                let to = (v + step * dir as f64).clamp(min, max);
                if (to - v).abs() > f64::EPSILON {
                    self.set(id, Val::Num(to), cx);
                }
            }
            Ctl::Action { danger, .. } if dir == 0 => {
                if !danger || self.confirm(id) {
                    self.set(id, Val::Press, cx);
                }
            }
            Ctl::Text { .. } if dir == 0 => self.ext_edit(id, cx),
            Ctl::Open(_) if dir == 0 => {
                if let Some(i) = catalog::item(id).and_then(|it| catalog::section_index(it.section)) {
                    self.open_section(i, cx);
                }
            }
            _ => {}
        }
    }

    /// Hands the setting to the OS agent: "Help me with … (Settings › …). It is now …".
    pub fn ask(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let Some((label, _, section)) = self.row_meta(id) else { return };
        let mut prompt = i18n::t("ask_prompt").replacen("{}", &label, 1).replacen("{}", &section, 1);
        if let Some(v) = self.ctl(id).value_text() {
            prompt.push(' ');
            prompt.push_str(&i18n::tf("ask_now", v));
        }
        self.bg(cx, move || sys::ask_agent(&prompt), move |this, r, _| {
            this.row_msg = Some((id, r.map(|_| i18n::t("asked").to_string()).map_err(|e| e.text())));
        });
    }

    /// A row's label, hint ("" for none) and section title, built-in or from an installed app's section.
    pub(crate) fn row_meta(&self, id: &str) -> Option<(String, String, String)> {
        if crate::ext::split(id).is_some() {
            return self.ext_meta(id);
        }
        let item = catalog::item(id)?;
        let section = SECTIONS.iter().find(|s| s.id == item.section).map(|s| i18n::t(s.title)).unwrap_or("");
        let hint = if item.hint.is_empty() { "" } else { i18n::t(item.hint) };
        Some((i18n::t(item.label).to_string(), hint.to_string(), section.to_string()))
    }

    /// A module of generic rows (`title` optional).
    pub(crate) fn rows(&mut self, b: &mut Body, title: Option<&str>, ids: &[&'static str], cx: &mut Context<Self>) {
        let module = b.out.len();
        let rows: Vec<AnyElement> = ids.iter().filter_map(|id| self.setting_row(id, module, false, cx)).collect();
        if rows.is_empty() {
            return;
        }
        b.push(
            ui::module()
                .p(px(8.0))
                .gap(px(2.0))
                .when_some(title, |d, t| d.child(div().px(px(if self.narrow() { 6.0 } else { 12.0 })).pt(px(10.0)).pb(px(4.0)).child(ui::label(t).text_color(style::faint()))))
                .children(rows),
        );
    }

    /// One setting: label and hint on the left, its control, the ASK key. Registers for keyboard focus.
    /// `in_search` adds the section name and keeps "open" rows (which a section leaves to its module).
    pub(crate) fn setting_row(&mut self, id: &'static str, module: usize, in_search: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (label, hint, section_title) = self.row_meta(id)?;
        let ctl = self.ctl(id);
        if ctl == Ctl::Hidden || (!in_search && matches!(ctl, Ctl::Open(_))) {
            return None;
        }
        let index = self.nav.len();
        self.nav.push(Nav { id, module, sec: None });
        let focused = self.kbd && self.cursor == index;
        let control = self.control(id, &ctl, cx);
        let msg = self.row_msg.as_ref().filter(|(r, _)| *r == id).map(|(_, m)| m.clone());
        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .when(in_search, |d| d.child(ui::label(section_title).text_color(style::faint())))
            .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::text()).child(label))
            .when(!hint.is_empty(), |d| d.child(div().font_family(style::sans()).text_size(px(12.0)).line_height(px(17.0)).text_color(style::muted()).child(hint)));
        let ask = ui::icon_key(SharedString::from(format!("ask-{id}")), Icon::Ask, i18n::t("ask")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.ask(id, cx);
            cx.notify();
        }));
        // A narrow page puts a wide control under its words instead of squeezing them.
        let stack = self.narrow() && !matches!(ctl, Ctl::Toggle(_));
        let line = if stack {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(div().flex().items_center().gap(px(12.0)).min_h(px(KEY_ROW)).child(left).child(ask))
                .child(div().flex().min_w_0().overflow_hidden().child(control))
        } else {
            div().flex().items_center().gap(px(16.0)).min_h(px(KEY_ROW)).child(left).child(control).child(ask)
        };
        let row = div()
            .id(SharedString::from(format!("row-{id}")))
            .flex()
            .flex_col()
            .gap(px(8.0))
            // The words line up with a plain module's (its 20 or 14 px pad): 8 module pad + 1 border + this.
            .px(px(if self.narrow() { 5.0 } else { 11.0 }))
            .py(px(10.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(if focused { gpui::Hsla::from(style::edge_lit()) } else { gpui::transparent_black() })
            .when(focused, |d| d.bg(style::tile_hover()))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.cursor = index;
                cx.notify();
            }))
            .child(line)
            .when_some(msg.and_then(|m| ui::message(&Some(m))), |d, m| d.child(m));
        Some(row.into_any_element())
    }

    /// The window is a quarter of a screen or less: controls get compact forms.
    pub(crate) fn narrow(&self) -> bool {
        ui::narrow()
    }

    /// The control element of a row.
    fn control(&self, id: &'static str, ctl: &Ctl, cx: &mut Context<Self>) -> AnyElement {
        let narrow = self.narrow();
        match ctl.clone() {
            Ctl::Toggle(on) => ui::switch(SharedString::from(format!("sw-{id}")), on)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set(id, Val::Bool(!on), cx);
                    cx.notify();
                }))
                .into_any_element(),
            Ctl::Choice(options, cur) => {
                let wide: usize = options.iter().map(|(_, l)| l.chars().count() + 3).sum();
                if options.len() <= 5 && wide <= if narrow { 26 } else { 44 } {
                    ui::segmented()
                        .flex_nowrap()
                        .children(options.into_iter().map(|(v, l)| {
                            let on = v == cur;
                            ui::segment(SharedString::from(format!("ch-{id}-{v}")), l, on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if !on {
                                    this.set(id, Val::Pick(v.clone()), cx);
                                }
                                cx.notify();
                            }))
                        }))
                        .into_any_element()
                } else {
                    let at = options.iter().position(|(v, _)| *v == cur);
                    let label = at.map(|i| options[i].1.clone()).unwrap_or_else(|| cur.clone());
                    let step = |dir: i32| {
                        let options = options.clone();
                        move |this: &mut Self, _: &ClickEvent, _: &mut gpui::Window, cx: &mut Context<Self>| {
                            let n = options.len() as i32;
                            let to = at.map_or(0, |i| (i as i32 + dir).rem_euclid(n)) as usize;
                            this.set(id, Val::Pick(options[to].0.clone()), cx);
                            cx.notify();
                        }
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(ui::icon_key(SharedString::from(format!("prev-{id}")), Icon::ChevronLeft, i18n::t("previous")).on_click(cx.listener(step(-1))))
                        .child(ui::mono(label).w(px(if narrow { 120.0 } else { 170.0 })).truncate().text_center())
                        .child(ui::icon_key(SharedString::from(format!("next-{id}")), Icon::ChevronRight, i18n::t("next")).on_click(cx.listener(step(1))))
                        .into_any_element()
                }
            }
            Ctl::Level { v, min, max, step, text } => {
                let cells = 10;
                let lit = (((v - min) / (max - min).max(f64::EPSILON)) * cells as f64).round() as usize;
                let snap = move |x: f64| ((x - min) / step).round() * step + min;
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::icon_key(SharedString::from(format!("dn-{id}")), Icon::Minus, i18n::t("less")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.nudge(id, -1, cx);
                        cx.notify();
                    })))
                    .child(div().flex().gap(px(3.0)).children((0..cells).map(|i| {
                        let to = snap(min + (max - min) * (i + 1) as f64 / cells as f64).clamp(min, max);
                        div()
                            .id(SharedString::from(format!("lv-{id}-{i}")))
                            .w(px(if narrow { 6.0 } else { 9.0 }))
                            .h(px(18.0))
                            .rounded(px(2.0))
                            .cursor_pointer()
                            .bg(if i < lit { style::text() } else { style::key() })
                            .border_1()
                            .border_color(if i < lit { style::bg() } else { style::cap() })
                            .hover(|s| s.border_color(style::edge_lit()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set(id, Val::Num(to), cx);
                                cx.notify();
                            }))
                    })))
                    .child(ui::mono(text).w(px(if narrow { 48.0 } else { 64.0 })).text_center())
                    .child(ui::icon_key(SharedString::from(format!("up-{id}")), Icon::Plus, i18n::t("more")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.nudge(id, 1, cx);
                        cx.notify();
                    })))
                    .into_any_element()
            }
            Ctl::Action { icon, label, value, danger } => {
                let key = if danger {
                    self.armed_key_with(id.to_string(), Some(icon), &label, cx, move |this, cx| this.set(id, Val::Press, cx))
                } else {
                    ui::text_key(SharedString::from(format!("act-{id}")), icon, &label).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set(id, Val::Press, cx);
                        cx.notify();
                    }))
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .min_w_0()
                    .when(!value.is_empty(), |d| d.child(ui::mono(value).min_w_0().max_w(px(if narrow { 160.0 } else { 260.0 })).truncate().text_color(style::muted())))
                    .child(key)
                    .into_any_element()
            }
            Ctl::Info(s) => ui::mono(s).min_w_0().max_w(px(420.0)).truncate().into_any_element(),
            Ctl::Text { value, masked, color } => {
                if let Some((_, _)) = self.ext.edit.as_ref().filter(|(e, _)| *e == id) {
                    return div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(text_box(SharedString::from(format!("tx-{id}")), self.input(crate::Field::Ext), true).w(px(if narrow { 200.0 } else { 280.0 })))
                        .child(ui::icon_key(SharedString::from(format!("txok-{id}")), Icon::Check, i18n::t("save")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.save_ext_text(cx);
                            cx.notify();
                        })))
                        .into_any_element();
                }
                let shown = if value.is_empty() {
                    i18n::t("ext_not_set").to_string()
                } else if masked {
                    "••••••••".to_string()
                } else {
                    value.clone()
                };
                let swatch = color.then(|| u32::from_str_radix(value.trim_start_matches('#'), 16).ok()).flatten().filter(|_| value.len() == 7);
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .when_some(swatch, |d, c| d.child(div().size(px(18.0)).rounded(px(4.0)).border_1().border_color(style::cap()).bg(gpui::rgb(c))))
                    .child(ui::mono(shown).max_w(px(260.0)).truncate().text_color(if value.is_empty() { style::faint() } else { style::text() }))
                    .child(ui::icon_key(SharedString::from(format!("edit-{id}")), Icon::Rename, i18n::t("ext_edit")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.ext_edit(id, cx);
                        cx.notify();
                    })))
                    .into_any_element()
            }
            Ctl::Open(value) => div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .when(!value.is_empty(), |d| d.child(ui::mono(value).max_w(px(260.0)).truncate().text_color(style::muted())))
                .child(ui::icon_key(SharedString::from(format!("open-{id}")), Icon::ChevronRight, i18n::t("open")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.nudge(id, 0, cx);
                    cx.notify();
                })))
                .into_any_element(),
            Ctl::Loading => ui::status(i18n::t("loading")).into_any_element(),
            Ctl::Off(reason) => ui::label(if reason.is_empty() { i18n::t("not_available").to_string() } else { reason }).max_w(px(360.0)).truncate().text_color(style::faint()).into_any_element(),
            Ctl::Hidden => div().into_any_element(),
        }
    }

    /// A destructive key: the first press arms it (red, "press again"), the second runs `run`.
    pub(crate) fn armed_key(
        &self,
        id: String,
        label: &str,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.armed_key_with(id, None, label, cx, run)
    }

    /// `armed_key` with its icon first (a setting row's action).
    pub(crate) fn armed_key_with(
        &self,
        id: String,
        glyph: Option<Icon>,
        label: &str,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let armed = self.armed.as_deref() == Some(id.as_str());
        let words = if armed { i18n::t("press_again") } else { label };
        let key_id = SharedString::from(format!("armed-{id}"));
        match glyph {
            Some(g) => ui::text_key(key_id, g, words),
            None => ui::key(key_id, words, false),
        }
            .when(armed, |d| d.border_color(style::red()).text_color(style::red())) // red: DESTRUCTIVE
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.confirm(&id) {
                    run(this, cx);
                }
                cx.notify();
            }))
    }

    /// Runs a change in the background; the outcome lands under the row (errors only, unless `ok`).
    pub(crate) fn row_work(&mut self, id: &'static str, ok: Option<String>, cx: &mut Context<Self>, work: impl FnOnce() -> Result<(), String> + Send + 'static, then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        self.bg(cx, work, move |this, r, cx| {
            match r {
                Ok(()) => this.row_msg = ok.map(|m| (id, Ok(m))),
                Err(e) => this.row_msg = Some((id, Err(e))),
            }
            then(this, cx);
        });
    }
}

/// Minimum height of a row's control line.
const KEY_ROW: f32 = 32.0;

pub(crate) fn loading() -> AnyElement {
    ui::module().child(ui::status(i18n::t("loading"))).into_any_element()
}

pub(crate) fn failed(title: &str, e: &str) -> AnyElement {
    ui::module()
        .child(ui::head(title))
        .child(div().flex().items_center().gap(px(12.0)).child(ui::status(i18n::t("not_available"))))
        .child(ui::error(e))
        .into_any_element()
}

/// "Not available" module with a checklist of what is installed / running and the tool's error.
pub(crate) fn missing(title: &str, note: &str, checks: &[(&str, bool)], detail: &str) -> AnyElement {
    ui::module()
        .child(ui::head(title))
        .child(div().flex().items_center().gap(px(12.0)).child(ui::dots("--", 4.0)).child(ui::status(i18n::t("not_available"))))
        .child(ui::note(note.to_string()))
        .child(div().flex().flex_col().children(checks.iter().map(|(name, ok)| {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .py(px(7.0))
                .border_t_1()
                .border_color(style::edge())
                .child(div().w(px(180.0)).child(ui::label(*name)))
                .child(ui::label(if *ok { i18n::t("present") } else { i18n::t("absent") }).text_color(if *ok { style::text() } else { style::faint() }))
        })))
        .when(!detail.is_empty(), |d| d.child(ui::error(detail)))
        .into_any_element()
}

/// Label above a control.
pub(crate) fn row(label: &str, control: Div) -> Div {
    div().flex().flex_col().gap(px(8.0)).child(ui::label(label)).child(div().flex().child(control))
}

/// Label, big value, small caption.
pub(crate) fn value_block(label: &str, value: AnyElement, caption: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(ui::label(label).text_color(style::faint()))
        .child(value)
        .when(!caption.is_empty(), |d| d.child(ui::label(caption)))
}

/// A list row: top hairline, items centered.
pub(crate) fn list_row() -> Div {
    div().flex().items_center().gap(px(12.0)).py(px(8.0)).border_t_1().border_color(style::edge())
}

/// Four signal bars (dot style), lit by strength.
pub(crate) fn signal_bars(signal: u32) -> Div {
    let lit = match signal {
        0..=24 => 1,
        25..=49 => 2,
        50..=74 => 3,
        _ => 4,
    };
    div().flex().items_end().gap(px(2.0)).children((0..4).map(move |i| {
        div().w(px(3.0)).h(px(4.0 + i as f32 * 3.0)).rounded(px(1.0)).bg(if i < lit { style::text() } else { style::dot_off_tile() })
    }))
}

/// Single-line text box around a field's input; its caret marks where typing goes (no blinking).
pub(crate) fn text_box(id: impl Into<SharedString>, input: Entity<TextInput>, editing: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        // One row at 38 px; a field of several rows grows the box with it.
        .min_h(px(38.0))
        .py(px(10.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .rounded(px(10.0))
        .bg(style::bg())
        .border_1()
        .border_color(if editing { style::edge_lit() } else { style::edge() })
        .cursor_text()
        .hover(|s| s.border_color(style::edge_lit()))
        .child(div().flex_1().min_w_0().child(input))
}

/// Seconds as a short duration ("NEVER", "5 MIN", "1 H").
pub(crate) fn fmt_secs(s: i64) -> String {
    match s {
        0 => i18n::t("never").to_string(),
        s if s % 3600 == 0 => format!("{} {}", s / 3600, i18n::t("hour_short")),
        s if s % 60 == 0 => format!("{} {}", s / 60, i18n::t("min")),
        s => format!("{s} s"),
    }
    .sentence()
}
