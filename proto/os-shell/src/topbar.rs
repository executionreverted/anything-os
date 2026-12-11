//! The top bar: clock, date and the workspace tabs on the left; status modules (network, sound,
//! battery, weather, the agent key with its state glyph, bar/agentkey.rs), the EDIT key and the power
//! menu (lock, log out, suspend, restart, shut down; Super+Escape) on the right.
//!
//! It is its own view. Under Hyprland it is its own layer-shell surface (`os-bar`, top layer, the
//! strip's height reserved), so the minute tick and status changes repaint only this strip, never the
//! full-screen desktop; in the single dev window it is embedded over the desktop. The bar redraws when
//! the minute turns, when a status source wakes it (bar/), when the shell's agent state, usage or edit
//! mode change, at the agent key's frames while the agent connects or works, and every frame only while
//! its dropdown morphs.
//!
//! One dropdown at a time. It grows out of its module (a RectSpring from the module's rect to the
//! panel's), morphs across when another module is clicked (the old rows fade out as the new ones
//! fade in), and tucks back into the module on Esc, a click outside, or when the surface loses focus
//! (os_ui::motion "Morphing containers"). The surface is always tall enough for the tallest panel
//! (`SURFACE_H`, only the strip's height reserved) and never changes size: a layer surface that
//! resizes as a dropdown opens can present a frame before it is painted at the new size (a flash
//! in the bar). Only its input region changes: while a dropdown is open the whole surface takes
//! the pointer (a click beside the panel closes it); closed, and from the moment it starts closing,
//! only the strip does, so clicks never land on a panel that is going away and the transparent
//! rest passes them to the windows below.
//!
//! Z-order of the surface, bottom to top: the scrim (only when the backdrop tone works against the
//! theme, bar/scrim.rs), the click catcher, the dropdown, the strip. The dropdown grows
//! out from under its module, whose key stays on top while the glass forms beneath it. A workspace
//! cartridge's card and the shelf are drawn in the cartridge's notched 1 px outline (bar/cartridge.rs).
use crate::bar::{self, net, Hub, Status};
use crate::{i18n, style, AgentState, Shell};
use gpui::{
    canvas, div, point, prelude::*, px, size, AnyElement, Bounds, Context, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseMoveEvent,
    Pixels, Subscription, Window,
};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::motion::{conceal, melt, reveal, Animated, Clock, Preset, RectSpring, REVEAL_SHIFT};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// Height of the strip (and of the space it reserves at the top of the screen).
pub const BAR_H: f32 = 56.0;
/// Below this output width the status keys fold to their glyphs (`Bar::narrow`).
pub(crate) const NARROW: f32 = 1024.0;
/// Height of the bar's layer surface: the strip and room for the tallest panel and its shadow.
pub const SURFACE_H: f32 = 700.0;
/// The radius a module's highlight has (the panel starts as this pill).
pub(crate) const MODULE_R: f32 = 10.0;
/// A panel target that moved less than this (sum of the edges' travel, px) is not a new target.
const RETARGET_EPS: f32 = 0.5;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Module {
    Net,
    Sound,
    Battery,
    Weather,
    Agent,
    /// Lock, log out, suspend, restart, shut down (also Super+Escape).
    Power,
    /// The notification center (bar/bell.rs).
    Bell,
    /// The clock and date: the month and the day's agenda (bar/calendar.rs).
    Calendar,
    /// A player's track, only while one plays or is paused (bar/media.rs).
    Media,
    /// A workspace's layout, grown from its tab while the tab is hovered (bar/wstabs.rs).
    Peek(i64),
    /// A workspace's tile history, grown from its tab (its menu's History row; bar/history.rs).
    History(i64),
    /// The shelf of saved and suggested cartridges, grown from the `+` slot (bar/cartridge.rs).
    Shelf,
    /// Bluetooth's radio and paired devices (bar/bt.rs).
    Bluetooth,
    /// Processor, memory, temperature and the busiest processes (bar/meter.rs).
    Meter,
    /// The keyboard layouts; the key's click switches to the next (bar/more.rs).
    Layout,
    /// What is using the microphone, the camera or the screen (bar/more.rs).
    Privacy,
    /// Screenshot and recording modes; the key's click opens os-snap (bar/more.rs).
    Capture,
    /// A ready OS release: Update now or Later (bar/more.rs).
    Updates,
    /// A workspace's settings menu, grown from its tab (its right click; wsmenu.rs, the rows are the
    /// shell's context menu).
    WsMenu(i64),
}

/// What the agent dropdown opens on when the shell asks for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AgentView {
    Models,
    Ledger,
}

/// What the agent reported about its usage (ACP).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// Tokens in the context now, and the context window.
    pub used: u64,
    pub size: u64,
    /// The session's cost so far (amount, currency).
    pub cost: Option<(f64, String)>,
    /// Input and output tokens of the last turn.
    pub turn: Option<(u64, u64)>,
}

impl Usage {
    /// A `usage_update` session update (OpenCode sends one after each turn): used, size, cost.
    pub fn on_update(&mut self, u: &Value) {
        if let Some(v) = u["used"].as_u64() {
            self.used = v;
        }
        if let Some(v) = u["size"].as_u64() {
            self.size = v;
        }
        if let Some(a) = u["cost"]["amount"].as_f64() {
            self.cost = Some((a, u["cost"]["currency"].as_str().unwrap_or("USD").to_string()));
        }
    }

    /// The `usage` of a session/prompt result: the turn's tokens.
    pub fn on_turn(&mut self, u: &Value) {
        if let (Some(i), Some(o)) = (u["inputTokens"].as_u64(), u["outputTokens"].as_u64()) {
            self.turn = Some((i, o));
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Usage::default()
    }
}

/// The open dropdown.
struct Panel {
    module: Module,
    rect: RectSpring,
    /// Where the current morph started (the content is revealed over the travel from here).
    from: Bounds<Pixels>,
    /// The content reached full opacity once; later size changes don't fade it again.
    shown: bool,
    /// After a morph across: the module shown before, where its rows were laid out and their
    /// opacity then. They fade out over the start of the new travel.
    prev: Option<(Module, Bounds<Pixels>, f32)>,
    /// Tucking back into its module: the rect and the content's opacity when the collapse began.
    closing: Option<(Bounds<Pixels>, f32)>,
    /// The content's opacity in the last frame.
    alpha: f32,
}

impl Panel {
    /// 0 at `from`, 1 at the rect's target.
    fn travel(&self) -> f32 {
        let target = self.rect.target_bounds();
        let total = distance(self.from, target);
        if total < 1.0 {
            1.0
        } else {
            (1.0 - distance(self.rect.bounds(), target) / total).clamp(0.0, 1.0)
        }
    }
}

/// What the bar shows from the shell; the bar redraws only when this changes.
#[derive(Clone, PartialEq)]
pub(crate) struct Snap {
    pub(crate) state: AgentState,
    pub(crate) edit: bool,
    pub(crate) usage: Usage,
    pub(crate) model: String,
    /// The harness's program ("opencode").
    pub(crate) harness: String,
    /// The harness's model and effort choices (ACP config options), when it offers them.
    pub(crate) models: Option<crate::settings::ConfigOption>,
    pub(crate) effort: Option<crate::settings::ConfigOption>,
    /// The intent workspaces (tabs after the clock).
    pub(crate) workspaces: Vec<crate::wsui::WsTab>,
    /// A screen recording is running (os-ctl rec).
    pub(crate) recording: Option<crate::capture::Recording>,
    /// The notification center (the bell and its dropdown).
    pub(crate) bell: crate::notices::BellView,
    /// What the agent did today, newest first (the agent dropdown's TODAY tab).
    pub(crate) ledger: Vec<crate::ledger::Row>,
    /// The provider refused the agent (quota, balance, auth).
    pub(crate) offline: Option<crate::offline::Offline>,
    /// The tile history changed (the history dropdown reads it again).
    pub(crate) hist_rev: u64,
    /// The tool calls of the agent's current (or last) turn: the dial's orange ticks.
    pub(crate) tools: usize,
    /// A focus session's time left and progress (focus.rs, bar/focus.rs).
    pub(crate) focus: Option<crate::focus::View>,
    /// A ready OS release waiting in the Queue (the updates key).
    pub(crate) update: Option<crate::queue::UpdateOffer>,
    /// A fullscreen window covers the bar (no scrim then, bar/scrim.rs). Tiled windows start under the
    /// bar, so the bar always sits on the backdrop otherwise.
    pub(crate) fullscreen: bool,
    /// The cartridge a tile dragged up from the desktop would go to (tilews.rs), lit like a window's.
    pub(crate) tile_drop: Option<i64>,
}

pub struct Bar {
    pub(crate) shell: Entity<Shell>,
    pub(crate) hub: Hub,
    focus: FocusHandle,
    /// The bar has its own layer-shell surface (false: embedded in the single dev window).
    own_surface: bool,
    /// The output is narrower than `NARROW`: the status keys show their glyphs only (values in their
    /// dropdowns), so the right modules never run into the workspace tabs.
    narrow: bool,
    panel: Option<Panel>,
    clock: Clock,
    /// Where each module was drawn (window coordinates), for the morph's start and end.
    pub(crate) rects: Rc<RefCell<HashMap<Module, Bounds<Pixels>>>>,
    /// Wi-Fi password entry: the network it is for, and the input.
    pub(crate) password_for: Option<String>,
    pub(crate) password: Entity<TextInput>,
    pub(crate) focus_password: bool,
    /// The agent dropdown shows the model list.
    pub(crate) model_pick: bool,
    /// The agent dropdown shows its TODAY tab (the activity ledger).
    pub(crate) agent_ledger: bool,
    /// The volume track's bounds, and whether it is being dragged.
    pub(crate) track: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) dragging: bool,
    /// The workspace cartridges: their seats and hover card (bar/wstabs.rs).
    pub(crate) ws_tabs: crate::bar::wstabs::Tabs,
    /// The calendar dropdown's month and picked day (bar/calendar.rs).
    pub(crate) cal: crate::bar::calendar::Cal,
    /// The calendar dropdown's add field ("Dentist 14:30 1h").
    pub(crate) cal_input: Entity<TextInput>,
    /// The media module's marquee, wake-ups and progress (bar/media.rs).
    pub(crate) media: crate::bar::media::MediaView,
    /// A wake-up is scheduled for the recording's next second.
    rec_tick: bool,
    /// The agent key's frame grid starts here; the timer set for its next frame (bar/agentkey.rs).
    agent_epoch: std::time::Instant,
    agent_armed: Option<std::time::Instant>,
    /// A module the shell asked to open (Super+Escape), opened at the next frame.
    request: Option<Module>,
    /// The power menu's keyboard row, and a destructive row pressed once (it runs on the second press).
    pub(crate) power_sel: Option<usize>,
    pub(crate) power_armed: Option<usize>,
    /// The scrim's strength, 0..1 (bar/scrim.rs).
    scrim: f32,
    /// The workspace menu's slab slides (another frame); its last height (it tucks away at that size
    /// after its rows have gone with the shell's menu).
    pub(crate) menu_moving: bool,
    pub(crate) menu_h: f32,
    snap: Option<Snap>,
    _subs: Vec<Subscription>,
}

fn snap(shell: &Shell) -> Snap {
    let harness = shell.agent_cmd.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
    let option = |id: &str| shell.config.iter().find(|o| o.id == id && !o.options.is_empty()).cloned();
    Snap { state: shell.state, edit: shell.desk.edit, usage: shell.usage.clone(), model: model_name(shell), harness, models: option("model"), effort: option("effort"), workspaces: shell.ws_tabs(), recording: shell.capture.recording, bell: shell.bell_view(), ledger: shell.ledger.rows(), offline: shell.offline.clone(), hist_rev: shell.hist.rev, tools: shell.desk.orb.tools(), focus: shell.focus_view(), update: shell.island.queue.update.clone(), fullscreen: shell.running.fullscreen(), tile_drop: shell.desk.ws_drop }
}

/// The harness's current model, by its display name.
pub(crate) fn model_name(shell: &Shell) -> String {
    shell
        .config
        .iter()
        .find(|o| o.id == "model")
        .map(|o| o.options.iter().find(|(v, _)| *v == o.current).map_or(o.current.clone(), |(_, n)| n.clone()))
        .unwrap_or_default()
}

impl Bar {
    pub fn new(shell: Entity<Shell>, own_surface: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (hub, wake) = Hub::start();
        // A status source changed.
        cx.spawn(async move |this, cx| {
            while wake.recv().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        // The clock shows minutes: wake once when the minute turns.
        cx.spawn(async move |this, cx| loop {
            use chrono::Timelike;
            let now = chrono::Local::now();
            let ms = (60 - now.second() as u64) * 1000 - (now.timestamp_subsec_millis() as u64).min(999) + 20;
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        })
        .detach();
        let password = cx.new(|cx| {
            let mut input = TextInput::new(cx, bar::ui::t("password"));
            input.set_single_line(cx);
            input.set_masked(true, cx);
            input
        });
        let cal_input = cx.new(|cx| {
            let mut input = TextInput::new(cx, bar::calendar::placeholder());
            input.set_single_line(cx);
            input
        });
        let mut subs = vec![
            cx.observe(&shell, |bar, shell, cx| {
                let (m, view, drag) = shell.update(cx, |shell, _| (shell.bar_request.take(), shell.bar_agent.take(), shell.bar_drag.take()));
                if let Some(start) = drag {
                    bar.window_drag(start, cx);
                }
                if let Some(view) = view {
                    bar.request_agent(view, cx);
                } else if let Some(m) = m {
                    bar.request(m, cx);
                }
                // The workspace menu lives in the shell: its hover and pages redraw the bar, and the menu
                // gone (a row ran, a click elsewhere) tucks the dropdown away.
                if let Some(Module::WsMenu(ws)) = bar.open_module() {
                    if shell.read(cx).desk.menu.as_ref().and_then(|m| m.bar) == Some(ws) {
                        cx.notify();
                    } else {
                        bar.close(cx);
                    }
                }
                let next = snap(shell.read(cx));
                if bar.snap.as_ref() != Some(&next) {
                    bar.snap = Some(next);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&password, window, |bar, input, ev: &TextInputEvent, window, cx| match ev {
                TextInputEvent::Submit(text) => {
                    if let Some(ssid) = bar.password_for.take() {
                        net::connect(&bar.hub, ssid, false, text.clone());
                    }
                    input.update(cx, |i, cx| i.clear(window, cx));
                    window.focus(&bar.focus, cx);
                    cx.notify();
                }
                TextInputEvent::Cancel => {
                    bar.password_for = None;
                    input.update(cx, |i, cx| i.clear(window, cx));
                    window.focus(&bar.focus, cx);
                    cx.notify();
                }
                _ => {}
            }),
            // The calendar's add field (bar/calendar.rs): Enter saves the line, Esc closes the field.
            cx.subscribe_in(&cal_input, window, |bar, _, ev: &TextInputEvent, window, cx| match ev {
                TextInputEvent::Submit(text) => {
                    bar.calendar_submit(text, window, cx);
                    if bar.cal.form.is_none() {
                        window.focus(&bar.focus, cx);
                    }
                }
                TextInputEvent::Cancel => {
                    bar.calendar_escape(window, cx);
                    window.focus(&bar.focus, cx);
                }
                _ => {}
            }),
        ];
        if own_surface {
            // Clicking a window or another surface takes the keyboard from the bar: close the dropdown.
            subs.push(cx.observe_window_activation(window, |bar, window, cx| {
                if !window.is_window_active() {
                    bar.close(cx);
                }
            }));
        }
        // The cartridges' seats are kept where the desktop reads them too (tilews.rs).
        let seats = shell.read(cx).desk.bar_tabs.clone();
        Self {
            shell,
            hub,
            focus: cx.focus_handle(),
            own_surface,
            panel: None,
            clock: Clock::new(),
            rects: Rc::new(RefCell::new(HashMap::new())),
            password_for: None,
            model_pick: false,
            agent_ledger: false,
            password,
            focus_password: false,
            cal_input,
            track: Rc::new(Cell::new(None)),
            dragging: false,
            ws_tabs: crate::bar::wstabs::Tabs::new(seats),
            cal: Default::default(),
            media: crate::bar::media::MediaView::new(),
            rec_tick: false,
            agent_epoch: std::time::Instant::now(),
            agent_armed: None,
            narrow: false,
            request: None,
            power_sel: None,
            power_armed: None,
            scrim: 0.0,
            menu_moving: false,
            menu_h: 0.0,
            snap: None,
            _subs: subs,
        }
    }

    fn module_rect(&self, m: Module) -> Bounds<Pixels> {
        self.rects.borrow().get(&m).copied().unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(1.0), px(BAR_H))))
    }

    /// Opens a module's dropdown, morphs the open one across to it, or closes it (same module).
    pub(crate) fn toggle(&mut self, m: Module, window: &mut Window, cx: &mut Context<Self>) {
        // A bar module taking the click closes the shell's context menu (the workspace tab menu, unless
        // it is the one opening).
        if !matches!(m, Module::WsMenu(_)) {
            self.shell.update(cx, |s, cx| {
                if s.desk.menu.take().is_some() {
                    cx.notify();
                }
            });
        }
        if self.open_module() == Some(m) {
            return self.close(cx);
        }
        self.open(m, cx);
        window.focus(&self.focus, cx);
    }

    /// The bar takes the keys (a cartridge drag listens for Esc).
    pub(crate) fn focus_bar(&self, window: &mut Window, cx: &mut gpui::App) {
        window.focus(&self.focus, cx);
    }

    /// A dropdown is on screen (also while it tucks away).
    pub(crate) fn dropdown_shown(&self) -> bool {
        self.panel.is_some()
    }

    /// The module whose dropdown is open (not tucking away).
    pub(crate) fn open_module(&self) -> Option<Module> {
        self.panel.as_ref().filter(|p| p.closing.is_none()).map(|p| p.module)
    }

    /// Opens a module's dropdown, or morphs the open one across to it, without taking the keyboard (a
    /// hover opens the workspace peek).
    pub(crate) fn open(&mut self, m: Module, cx: &mut Context<Self>) {
        match self.panel.as_mut() {
            Some(p) if p.closing.is_none() && p.module == m => return,
            // Morph across from wherever the panel is (also from mid-collapse).
            Some(p) => {
                if p.module == Module::Bell && p.closing.is_none() {
                    self.bell_seen(cx);
                }
                let p = self.panel.as_mut().expect("panel");
                // Rows still on show cross-fade out; a panel that was tucking away has none.
                p.prev = (p.closing.is_none() && p.module != m && p.alpha > 0.0).then(|| (p.module, p.rect.target_bounds(), p.alpha));
                p.module = m;
                p.from = p.rect.bounds();
                p.shown = false;
                p.closing = None;
            }
            None => {
                let start = self.module_rect(m);
                self.panel = Some(Panel { module: m, rect: RectSpring::new(Preset::Morph, start, MODULE_R), from: start, shown: false, prev: None, closing: None, alpha: 0.0 });
            }
        }
        self.password_for = None;
        self.power_sel = None;
        self.power_armed = None;
        if m == Module::Net {
            net::scan(&self.hub);
        }
        if m == Module::Calendar {
            self.calendar_opened();
        }
        // The state loop moves Esc to the shell while a dropdown is open (escape.rs).
        crate::wake::poke();
        cx.notify();
    }

    /// Collapses the dropdown back into its module.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.panel.as_mut() else { return };
        if p.closing.is_some() {
            return;
        }
        p.closing = Some((p.rect.bounds(), p.alpha));
        p.prev = None;
        crate::wake::poke();
        let bell = p.module == Module::Bell;
        // The workspace menu's rows are the shell's: it closes there too.
        if let Module::WsMenu(ws) = p.module {
            self.shell.update(cx, |s, cx| {
                if s.desk.menu.as_ref().and_then(|m| m.bar) == Some(ws) {
                    s.desk.menu = None;
                    cx.notify();
                }
            });
        }
        let p = self.panel.as_mut().expect("panel");
        self.model_pick = false;
        self.power_armed = None;
        let home = self.rects.borrow().get(&p.module).copied().unwrap_or(p.from);
        p.rect.to_with(home, MODULE_R, Preset::Tuck);
        self.password_for = None;
        self.dragging = false;
        if bell {
            self.bell_seen(cx);
        }
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        // Esc during a cartridge drag cancels it (bar/wsorder.rs); the dropdown stays as it is.
        if key == "escape" && self.order_cancel(cx) {
            cx.stop_propagation();
            return;
        }
        // The workspace menu: a row being renamed takes every key (Esc leaves the field first), the
        // arrows and Enter pick a row.
        if matches!(self.open_module(), Some(Module::WsMenu(_))) {
            let m = ev.keystroke.modifiers;
            // Text only without Ctrl, Alt or Super (those are shortcuts), never a control character.
            let typed = ev.keystroke.key_char.clone().filter(|c| !(m.control || m.alt || m.platform) && !c.chars().any(char::is_control));
            if self.shell.update(cx, |s, cx| s.bar_menu_key(key, typed.as_deref(), &m, cx)) {
                cx.stop_propagation();
                return;
            }
        }
        // Esc closes the calendar's add field before the dropdown.
        if key == "escape" && self.cal.form.is_some() {
            self.cal.form = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "escape" {
            self.close(cx);
            cx.stop_propagation();
            return;
        }
        // The calendar's keys: arrows, Page Up/Down, Home, Enter (bar/calendar.rs).
        if self.panel.as_ref().map_or(false, |p| p.module == Module::Calendar && p.closing.is_none()) && self.calendar_key_down(key, cx) {
            cx.stop_propagation();
            return;
        }
        // The power menu works from the keyboard: Up/Down pick a row, Enter presses it.
        if self.panel.as_ref().map_or(false, |p| p.module == Module::Power && p.closing.is_none()) {
            let n = bar::panels::POWER_ROWS.len();
            match key {
                "up" => self.power_sel = Some(self.power_sel.map_or(n - 1, |i| (i + n - 1) % n)),
                "down" => self.power_sel = Some(self.power_sel.map_or(0, |i| (i + 1) % n)),
                "enter" => {
                    if let Some(i) = self.power_sel {
                        self.press_power(i, cx);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Opens a module from outside the bar (the shell's inbox): it opens at the next frame, which has
    /// the window; the same module again closes it.
    pub(crate) fn request(&mut self, m: Module, cx: &mut Context<Self>) {
        self.request = Some(m);
        cx.notify();
    }

    /// Opens the agent dropdown on its model list (the offline SWITCH MODEL chip) or its TODAY tab; an
    /// open one switches to it, or closes when it already shows it.
    pub(crate) fn request_agent(&mut self, view: AgentView, cx: &mut Context<Self>) {
        let open = self.panel.as_ref().map_or(false, |p| p.module == Module::Agent && p.closing.is_none());
        let showing = match view {
            AgentView::Ledger => self.agent_ledger,
            AgentView::Models => self.model_pick && !self.agent_ledger,
        };
        if open && showing {
            return self.close(cx);
        }
        self.agent_ledger = view == AgentView::Ledger;
        self.model_pick = view == AgentView::Models;
        if !open {
            self.request = Some(Module::Agent);
        }
        cx.notify();
    }

    /// The volume under the pointer while the track is pressed.
    fn drag_volume(&mut self, x: Pixels) {
        if let Some(b) = self.track.get() {
            let f = ((x - b.origin.x) / b.size.width).clamp(0.0, 1.0);
            bar::sound::set_volume(&self.hub, (f * 100.0).round() as u32);
        }
    }

    // ----- the strip ---------------------------------------------------------------------------

    fn render_left(&mut self, shell: &Snap, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use chrono::{Datelike, Timelike};
        let now = chrono::Local::now();
        let days = i18n::weekdays_short();
        let months = i18n::months_short();
        let date = format!("{} {:02} {}", days[now.weekday().num_days_from_monday() as usize], now.day(), months[now.month0() as usize]);
        let clock = format!("{:02}:{:02}", now.hour(), now.minute());
        let rule = || div().w(px(1.0)).h(px(10.0)).bg(style::edge());
        let tabs = self.render_ws_tabs(&shell.workspaces, window, cx);
        div()
            .flex()
            .items_center()
            .gap(px(18.0))
            // The clock and the date open the calendar (bar/calendar.rs).
            .child(self.calendar_key(clock, date, cx))
            // The intent workspaces (bar/wstabs.rs).
            .when_some(tabs, |d, tabs| d.child(rule()).child(tabs))
            .into_any_element()
    }

    /// One module: a glyph and a short value; clicking opens its dropdown.
    pub(crate) fn module(&self, m: Module, icon: AnyElement, text: Option<(String, gpui::Rgba)>, cx: &mut Context<Self>) -> AnyElement {
        self.module_key(m, icon, text, cx).into_any_element()
    }

    /// `module` before it is type-erased (the agent key adds its tooltip).
    pub(crate) fn module_key(&self, m: Module, icon: AnyElement, text: Option<(String, gpui::Rgba)>, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let active = self.panel.as_ref().map_or(false, |p| p.module == m && p.closing.is_none());
        let rects = self.rects.clone();
        key_frame(gpui::ElementId::Name(format!("bar-{m:?}").into()), active)
            .child(icon)
            // Narrow: the glyph alone, unless the value needs the user (red).
            .children(text.filter(|(_, c)| !self.narrow || *c == style::red()).map(|(t, c)| key_text(t, c)))
            .child(canvas(move |b, _, _| rects.borrow_mut().insert(m, b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, window, cx| {
                    cx.stop_propagation();
                    if !bar.press_module(m, cx) {
                        bar.toggle(m, window, cx);
                    }
                }),
            )
            // A key whose click does something else opens its dropdown on a right click.
            .when(has_press(m), |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |bar, _, window, cx| {
                        cx.stop_propagation();
                        bar.toggle(m, window, cx);
                    }),
                )
            })
    }

    /// A key's own click, for the keys whose dropdown is on the right click: the bell opens the Queue
    /// above the dock (queue.rs), the layout key switches to the next layout, the capture key opens
    /// os-snap. False: the click opens the dropdown.
    fn press_module(&mut self, m: Module, cx: &mut Context<Self>) -> bool {
        match m {
            Module::Bell => {
                self.close(cx);
                self.shell.update(cx, |shell, cx| {
                    shell.toggle_queue();
                    cx.notify();
                });
            }
            Module::Layout => bar::context::next_layout(),
            Module::Capture => self.launch("os-snap", cx),
            _ => return false,
        }
        true
    }

    /// The agent key: the agent's dial at frame `n` (bar/agentkey.rs), the token count or the offline
    /// cause, and the state word in its tooltip.
    fn agent_key(&self, shell: &Snap, n: usize, cx: &mut Context<Self>) -> AnyElement {
        use bar::agentkey::{motion, reading, SIZE};
        let state = agent_state(shell);
        let icon = crate::orb::dial_canvas(reading(state, shell.tools), motion(state, n), SIZE).into_any_element();
        let used = match &shell.offline {
            Some(off) => Some((off.cause.word().to_string(), style::red())), // red: NEEDS-YOU (the provider refused)
            None => (shell.usage.used > 0).then(|| (bar::ui::tokens(shell.usage.used), style::muted())),
        };
        let (word, _) = agent_word(shell);
        self.module_key(Module::Agent, icon, used, cx).tooltip(os_ui::icons::tip(word)).into_any_element()
    }

    fn render_right(&self, shell: &Snap, st: &Status, agent_frame: usize, cx: &mut Context<Self>) -> AnyElement {
        use bar::ui::{bars, dim, glyph, or, t, Rows, CHECK, PENCIL};
        use os_ui::barmods::BarModule;
        let on = style::text();
        let g = |lit: Rows, shape: Rows, c: gpui::Rgba| glyph(lit, shape, c, dim()).into_any_element();
        let mut row = div().flex().items_center().gap(px(KEY_GAP));
        if let Some(rec) = shell.recording {
            row = row.child(self.render_recording(rec));
        }
        // A player's track, only while one plays or is paused (bar/media.rs).
        if let Some(m) = &st.media {
            row = row.child(self.media_module(m, cx));
        }
        // The optional modules (Settings › Appearance › Top bar, bar/more.rs).
        let prefs = bar::more::prefs();
        let open = self.open_module();
        bar::meter::set_visible(prefs.on(BarModule::Meter), open == Some(Module::Meter));
        // Privacy (mic, camera, screen share), keyboard layout, keep awake: only while in use (bar/context.rs).
        row = row.children(self.context_modules(st, shell.recording.is_some(), &prefs, cx));
        if let Some(u) = shell.update.as_ref().filter(|_| prefs.on(BarModule::Updates)) {
            row = row.child(self.updates_module(u, cx));
        }
        if prefs.on(BarModule::Capture) {
            row = row.child(self.capture_module(cx));
        }
        if prefs.on(BarModule::Clipboard) {
            row = row.child(self.clipboard_key());
        }
        if prefs.on(BarModule::Meter) {
            row = row.child(self.meter_module(st.meter.as_ref(), cx));
        }
        if let Some(b) = st.bt.as_ref().filter(|_| prefs.on(BarModule::Bluetooth)) {
            row = row.child(self.bt_module(b, cx));
        }
        if let Some(n) = &st.net {
            let (icon, text) = match &n.link {
                net::Link::Wifi { ssid, signal } => {
                    let (lit, shape) = bars(signal_level(*signal));
                    (g(lit, shape, on), Some((short(ssid, 12), style::muted())))
                }
                net::Link::Wired(_) => (g(bar::ui::ETHERNET, bar::ui::ETHERNET, on), None),
                net::Link::None if n.has_wifi && !n.radio_on => {
                    let (_, shape) = bars(0);
                    (g([0; 7], shape, on), Some((t("off").to_string(), style::muted())))
                }
                net::Link::None => {
                    let (_, shape) = bars(0);
                    (g([0; 7], shape, on), Some((t("no_net").to_string(), style::red()))) // red: NEEDS-YOU
                }
            };
            row = row.child(self.module(Module::Net, icon, text, cx));
        }
        if let Some(s) = &st.sound {
            let waves = match (s.muted, s.volume) {
                (true, _) | (_, 0) => [0; 7],
                (_, 1..=50) => bar::ui::WAVE_NEAR,
                _ => or(bar::ui::WAVE_NEAR, bar::ui::WAVE_FAR),
            };
            let shape = or(bar::ui::SPEAKER, or(bar::ui::WAVE_NEAR, bar::ui::WAVE_FAR));
            let text = if s.muted { t("mute").to_string() } else { format!("{}%", s.volume) };
            row = row.child(self.module(Module::Sound, g(or(bar::ui::SPEAKER, waves), shape, on), Some((text, style::muted())), cx));
        }
        if let Some(p) = &st.power {
            let (lit, shape) = bar::ui::battery(p.percent, p.ac);
            let color = if p.critical() { style::red() } else { style::muted() }; // red: NEEDS-YOU (battery almost empty)
            let text = format!("{}%{}", p.percent, if p.charging { "↑" } else { "" });
            row = row.child(self.module(Module::Battery, g(lit, shape, on), Some((text, color)), cx));
        }
        if let Some(w) = &st.weather {
            let icon = sky_glyph(w.code, w.day);
            row = row.child(self.module(Module::Weather, g(icon, icon, on), Some((format!("{:.0}°", w.temp), style::muted())), cx));
        }
        if let Some(f) = &shell.focus {
            row = row.child(self.focus_module(f, cx));
        }
        row = row.child(self.bell_module(&shell.bell, cx));
        row = row.child(self.agent_key(shell, agent_frame, cx));
        let edit = shell.edit;
        let shell_entity = self.shell.clone();
        let power = self.module(Module::Power, g(bar::ui::POWER, bar::ui::POWER, on), None, cx);
        row.child(div().w(px(8.0)))
            .child(
                div()
                    .id("edit-key")
                    .size(px(KEY_H))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(MODULE_R))
                    .bg(if edit { style::text() } else { style::key() })
                    .border_1()
                    .border_color(style::edge())
                    .cursor_pointer()
                    .tooltip(os_ui::icons::tip(if edit { i18n::t("done") } else { i18n::t("edit") }))
                    .child(if edit { g(CHECK, CHECK, style::bg()) } else { g(PENCIL, PENCIL, style::text()) })
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        shell_entity.update(cx, |shell, cx| {
                            shell.toggle_edit();
                            cx.notify();
                        });
                    }),
            )
            .child(div().w(px(4.0)))
            .child(power)
            .into_any_element()
    }

    /// The running recording: a red dot and its time (paused: a hollow dot, the time held); a click stops
    /// it (os-ctl saves it and shows the card).
    fn render_recording(&self, rec: crate::capture::Recording) -> AnyElement {
        let dot = div().size(px(8.0)).rounded_full();
        // red: RECORDING; paused it is an outline (nothing is being recorded).
        let dot = if rec.paused.is_some() { dot.border_1().border_color(style::red()) } else { dot.bg(style::red()) };
        div()
            .id("bar-rec")
            .h(px(30.0))
            .px(px(9.0))
            .rounded(px(MODULE_R))
            .flex()
            .items_center()
            .gap(px(7.0))
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .tooltip(os_ui::icons::tip(i18n::t("rec_stop")))
            .child(dot)
            .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(crate::capture::elapsed(rec)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
                crate::apps::spawn("os-ctl rec stop");
            })
            .into_any_element()
    }

    // ----- the dropdown ------------------------------------------------------------------------

    /// Steps the morph and draws the panel. Returns it and whether it still moves.
    fn render_panel(&mut self, shell: &Snap, st: &Status, vw: f32, dt: f32, cx: &mut Context<Self>) -> (Option<AnyElement>, bool) {
        let Some((module, prev)) = self.panel.as_ref().map(|p| (p.module, p.prev)) else { return (None, false) };
        let Some((rows, w, h)) = self.panel_content(module, shell, st, cx) else {
            // The module went away (no battery any more, the place was removed).
            return (None, self.finish_close());
        };
        // The rows of the module this panel morphs away from, at their old place.
        let prev_rows = prev.and_then(|(m, at, _)| self.panel_content(m, shell, st, cx).map(|(rows, _, _)| (rows, at)));
        let anchor = self.module_rect(module);
        let x = panel_x(f32::from(anchor.origin.x), f32::from(anchor.size.width), w, vw);
        let target = Bounds::new(point(px(x), px(BAR_H - 6.0)), size(px(w), px(h)));
        let reduce = os_ui::look::look().reduce_motion;
        let p = self.panel.as_mut().expect("panel");
        if p.closing.is_none() && distance(p.rect.target_bounds(), target) > RETARGET_EPS {
            // Out of its module: MORPH. Across to another module, or a later change of size (a scan's
            // networks): LAYOUT, which never swings past the new place.
            let preset = if p.prev.is_some() || p.shown { Preset::Layout } else { Preset::Morph };
            p.rect.to_with(target, style::RADIUS_PANEL, preset);
        }
        // Lean: no frame steps the morph past `reveal::LEAN_DT` (a slow frame is a step, not the end).
        let moving = p.rect.step(os_ui::reveal::paced(dt, os_ui::motion::mode()), reduce);
        let cur = p.rect.bounds();
        let travel = p.travel();
        // The rows' opacity and the glass's own (it melts into the module at the end of a tuck).
        let (alpha, glass_alpha) = match p.closing {
            Some((start, from_alpha)) => {
                let home = p.rect.target_bounds();
                let total = distance(start, home);
                let done = if total < 1.0 { 1.0 } else { (1.0 - distance(cur, home) / total).clamp(0.0, 1.0) };
                (from_alpha * conceal(done), melt(done))
            }
            None if p.shown || reduce => (1.0, 1.0),
            None => (reveal(travel), 1.0),
        };
        p.shown |= p.closing.is_none() && alpha >= 1.0;
        p.alpha = alpha;
        let prev_alpha = p.prev.map_or(0.0, |(_, _, a)| a * conceal(travel));
        if prev_alpha <= 0.0 {
            p.prev = None;
        }
        let radius = p.rect.radius();
        if p.closing.is_some() && !moving {
            return (None, self.finish_close());
        }
        let glass = style::g2(os_ui::look::look().tier, false);
        let mut el = div()
            .id("bar-panel")
            .absolute()
            .left(cur.origin.x)
            .top(cur.origin.y)
            .w(cur.size.width)
            .h(cur.size.height)
            .rounded(px(radius))
            .overflow_hidden()
            .bg(glass.fill)
            .border_1()
            .border_color(glass.edge)
            .when(glass_alpha < 1.0, |d| d.opacity(glass_alpha))
            // The workspace peek stays while the pointer is on it (bar/wstabs.rs).
            .on_hover(cx.listener(|bar, over: &bool, _, cx| bar.hover_panel(*over, cx)))
            // Clicks inside the panel never reach the catcher behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        if let Some(s) = style::shadow_island(os_ui::look::look().tier) {
            el = el.shadow(vec![gpui::BoxShadow {
                color: style::shadow_color(s.alpha),
                offset: point(px(s.x), px(s.y)),
                blur_radius: px(s.blur),
                spread_radius: px(0.0),
                inset: false,
            }]);
        }
        // Rows are laid out at their final place and size; the growing rect reveals them as they come
        // down the last few px into place.
        let layer = |rows: Vec<AnyElement>, at: Bounds<Pixels>, alpha: f32| {
            div()
                .absolute()
                .left(at.origin.x - cur.origin.x)
                .top(at.origin.y - cur.origin.y - px((1.0 - alpha) * REVEAL_SHIFT))
                .w(at.size.width)
                .h(at.size.height)
                .p(px(PAD))
                .flex()
                .flex_col()
                .opacity(alpha)
                .children(rows)
        };
        if let Some((rows, at)) = prev_rows.filter(|_| prev_alpha > 0.0) {
            el = el.child(layer(rows, at, prev_alpha));
        }
        let bevel = div()
            .absolute()
            .top_0()
            .left(px(radius))
            .right(px(radius))
            .h(px(1.0))
            .bg(gpui::linear_gradient(90.0, gpui::linear_color_stop(glass.bevel_l, 0.0), gpui::linear_color_stop(glass.bevel_r, 1.0)));
        (Some(el.child(layer(rows, target, alpha)).child(bevel).into_any_element()), moving)
    }

    /// The panel finished collapsing: drop it.
    fn finish_close(&mut self) -> bool {
        self.panel = None;
        self.track.set(None);
        false
    }
}

/// Where a dropdown `w` wide hangs from its key at `left`, `key_w` wide, on an output `vw` wide: a key
/// on the right half hangs it from its right edge, one on the left from its left, always 8 px inside
/// the output.
pub(crate) fn panel_x(left: f32, key_w: f32, w: f32, vw: f32) -> f32 {
    let right = left + key_w;
    let x = if right < vw / 2.0 { left - 8.0 } else { right - w + 8.0 };
    x.clamp(8.0, (vw - w - 8.0).max(8.0))
}

/// The keys whose click does something of its own; their dropdown opens on a right click.
fn has_press(m: Module) -> bool {
    matches!(m, Module::Bell | Module::Layout | Module::Capture)
}

/// Inner padding of a panel.
pub(crate) const PAD: f32 = 8.0;

/// A bar key's height, side padding, the gap between its glyph and text, and the gap between keys:
/// the modules', the workspace cartridges' and the shelf slot's (bar/wstabs.rs, bar/cartridge.rs), so
/// they all sit on one axis.
pub(crate) const KEY_H: f32 = 30.0;
const KEY_PX: f32 = 9.0;
pub(crate) const KEY_INNER_GAP: f32 = 7.0;
pub(crate) const KEY_GAP: f32 = 4.0;
/// A bar key's text size (the date's, the modules' values, the cartridges' labels).
pub(crate) const KEY_TEXT: f32 = 11.0;

/// A bar key: `KEY_H` tall, the module radius, filled while `active`, the hover fill under the pointer.
pub(crate) fn key_frame(id: gpui::ElementId, active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .flex_none()
        .h(px(KEY_H))
        .px(px(KEY_PX))
        .rounded(px(MODULE_R))
        .flex()
        .items_center()
        .gap(px(KEY_INNER_GAP))
        .cursor_pointer()
        .when(active, |d| d.bg(style::key()))
        .hover(|s| s.bg(style::key_hover()))
}

/// A bar key's text in mono at `KEY_TEXT`.
pub(crate) fn key_text(text: impl Into<gpui::SharedString>, color: gpui::Rgba) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(KEY_TEXT)).text_color(color).child(text.into())
}

fn distance(a: Bounds<Pixels>, b: Bounds<Pixels>) -> f32 {
    f32::from((a.origin.x - b.origin.x).abs() + (a.origin.y - b.origin.y).abs() + (a.size.width - b.size.width).abs() + (a.size.height - b.size.height).abs())
}

/// The agent state word and its ink. A permission ask is shown by the orb and the caption, so here it
/// stays ink; red only when there is no agent at all.
pub(crate) fn state_word(state: AgentState) -> (&'static str, gpui::Rgba) {
    match state {
        AgentState::Idle => (i18n::t("state_idle"), style::faint()),
        AgentState::Thinking => (i18n::t("state_thinking"), style::text()),
        AgentState::Connecting => (i18n::t("state_connecting"), style::muted()),
        AgentState::Permission => (i18n::t("state_alert"), style::text()),
        AgentState::Offline => (i18n::t("state_offline"), style::red()), // red: NEEDS-YOU
    }
}

/// The agent key's state: offline whenever the provider refused.
pub(crate) fn agent_state(shell: &Snap) -> AgentState {
    if shell.offline.is_some() { AgentState::Offline } else { shell.state }
}

/// The agent's word in the agent key's tooltip and the dropdown: the state word, or OFFLINE: QUOTA when
/// the provider refused.
pub(crate) fn agent_word(shell: &Snap) -> (String, gpui::Rgba) {
    match &shell.offline {
        Some(off) => (format!("{}: {}", i18n::t("state_offline"), off.cause.word()), style::red()), // red: NEEDS-YOU
        None => {
            let (w, c) = state_word(shell.state);
            (w.to_string(), c)
        }
    }
}

/// Signal percent → 0–4 bars.
pub(crate) fn signal_level(signal: u32) -> usize {
    match signal {
        0 => 0,
        1..=29 => 1,
        30..=54 => 2,
        55..=79 => 3,
        _ => 4,
    }
}

pub(crate) fn sky_glyph(code: u32, day: bool) -> bar::ui::Rows {
    use bar::weather::Sky;
    match bar::weather::sky(code) {
        Sky::Clear if day => bar::ui::SUN,
        Sky::Clear => bar::ui::MOON,
        Sky::Partly => bar::ui::PARTLY,
        Sky::Cloudy => bar::ui::CLOUD,
        Sky::Fog => bar::ui::FOG,
        Sky::Rain => bar::ui::RAIN,
        Sky::Snow => bar::ui::SNOW,
        Sky::Storm => bar::ui::STORM,
    }
}

/// At most `n` characters, with an ellipsis.
pub(crate) fn short(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        text.to_string()
    } else {
        text.chars().take(n - 1).collect::<String>() + "…"
    }
}

impl Render for Bar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(m) = self.request.take() {
            self.toggle(m, window, cx);
            // Opened from the keyboard: its first row is picked.
            if m == Module::Power && self.panel.as_ref().map_or(false, |p| p.closing.is_none()) {
                self.power_sel = Some(0);
            }
        }
        let dt = self.clock.tick();
        let vw = f32::from(window.viewport_size().width);
        self.narrow = vw < NARROW;
        let st = self.hub.read().clone();
        let shell = snap(self.shell.read(cx));
        self.snap = Some(shell.clone());
        let left = self.render_left(&shell, window, cx);
        let look = os_ui::look::look();
        let (agent_frame, agent_next) = bar::agentkey::tick(agent_state(&shell), look.tier, look.reduce_motion, self.agent_epoch, std::time::Instant::now());
        let right = self.render_right(&shell, &st, agent_frame, cx);
        let (panel, moving) = self.render_panel(&shell, &st, vw, dt, cx);
        // The scrim behind the strip when the backdrop's tone is the ink's (bar/scrim.rs).
        let fading = bar::scrim::step(&mut self.scrim, bar::scrim::wanted_now() && !shell.fullscreen, dt, look.reduce_motion);
        let scrim = bar::scrim::element(self.scrim);
        // The media dropdown's progress eases on its own spring; the workspace menu's slab slides.
        if moving || fading || std::mem::take(&mut self.media.moving) | std::mem::take(&mut self.menu_moving) {
            window.request_animation_frame();
        } else {
            self.clock.rest();
        }
        // A recording's time: one redraw when its second turns (nothing in between).
        if shell.recording.is_some_and(|r| r.paused.is_none()) && !self.rec_tick {
            self.rec_tick = true;
            let ms = 1000 - (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_millis()) as u64) + 10;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(ms)).await;
                let _ = this.update(cx, |bar, cx| {
                    bar.rec_tick = false;
                    cx.notify();
                });
            })
            .detach();
        }
        // The agent key's next frame: one timer, none while its state is still (bar/agentkey.rs).
        if let crate::wake::Pace::At(at) = crate::wake::pace(false, agent_next, self.agent_armed) {
            self.agent_armed = Some(at);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(at.saturating_duration_since(std::time::Instant::now())).await;
                let _ = this.update(cx, |bar, cx| {
                    // A timer for a frame since replaced (the state changed) draws nothing.
                    if bar.agent_armed == Some(at) {
                        bar.agent_armed = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if self.focus_password && self.password_for.is_some() {
            self.focus_password = false;
            window.focus(&self.password.focus_handle(cx), cx);
        }
        if self.cal.focus_input {
            self.cal.focus_input = false;
            window.focus(&self.cal_input.focus_handle(cx), cx);
        }
        // Open: the whole (grown) surface takes the pointer, so a click beside the panel closes it.
        // Closed, and from the moment it starts tucking away: only the strip.
        let open = self.panel.as_ref().map_or(false, |p| p.closing.is_none());
        if self.own_surface {
            let strip = Bounds::new(point(px(0.0), px(0.0)), size(px(vw), px(BAR_H)));
            // A hover peek takes only its own rect too: the pointer leaving it (onto a window) closes it.
            let peek = self.panel.as_ref().filter(|p| open && matches!(p.module, Module::Peek(_))).map(|p| [strip, p.rect.target_bounds()]);
            window.set_input_region(match (&peek, open) {
                (Some(both), _) => Some(&both[..]),
                (None, true) => None,
                (None, false) => Some(std::slice::from_ref(&strip)),
            });
        }
        let strip = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(BAR_H))
            .px(px(28.0))
            .flex()
            .items_center()
            .justify_between()
            .child(left)
            .child(right);
        let catcher = open.then(|| {
            div()
                .id("bar-catcher")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(MouseButton::Left, cx.listener(|bar, _, _, cx| bar.close(cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(|bar, _, _, cx| bar.close(cx)))
        });
        let mut root = div()
            .id("os-bar")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|bar, ev: &KeyDownEvent, _, cx| bar.on_key(ev, cx)))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .font_family(style::sans())
            .text_color(style::text())
            // Z-order: scrim, catcher, dropdown, strip (module doc).
            .children(scrim)
            .children(catcher)
            .children(panel)
            .child(strip);
        if self.dragging {
            root = root
                .on_mouse_move(cx.listener(|bar, e: &MouseMoveEvent, _, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        bar.drag_volume(e.position.x);
                    } else {
                        bar.dragging = false;
                    }
                    cx.notify();
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|bar, _, _, cx| {
                    bar.dragging = false;
                    cx.notify();
                }));
        }
        root
    }
}

impl Bar {
    /// Starts a volume drag at the pointer.
    pub(crate) fn start_drag(&mut self, x: Pixels, cx: &mut Context<Self>) {
        self.dragging = true;
        self.drag_volume(x);
        cx.notify();
    }

    /// Runs an app and closes the dropdown.
    pub(crate) fn launch(&mut self, cmd: &str, cx: &mut Context<Self>) {
        crate::apps::spawn(cmd);
        self.close(cx);
    }
}

impl Shell {
    /// The bar drawn inside the single dev window (with layer-shell it has its own surface).
    pub(crate) fn embedded_bar(&self, part: crate::desktop::Part) -> Option<AnyElement> {
        (part == crate::desktop::Part::All).then(|| self.bar.clone().map(|b| b.into_any_element())).flatten()
    }

    /// Opens (or closes) a bar module's dropdown from the inbox: the bar picks it up when it sees the
    /// shell change.
    pub(crate) fn open_bar_module(&mut self, m: Module) {
        self.bar_request = Some(m);
    }

    /// A click on the desktop or the dock surface closes the bar's dropdown.
    pub(crate) fn close_bar_panel(&self, cx: &mut Context<Self>) {
        if let Some(bar) = self.bar.clone() {
            bar.update(cx, |bar, cx| bar.close(cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn usage_from_acp() {
        let mut u = Usage::default();
        assert!(u.is_empty());
        u.on_update(&json!({ "sessionUpdate": "usage_update", "used": 12400, "size": 200000, "cost": { "amount": 0.04, "currency": "USD" } }));
        u.on_turn(&json!({ "inputTokens": 1200, "outputTokens": 340, "totalTokens": 1540 }));
        assert_eq!(u, Usage { used: 12400, size: 200000, cost: Some((0.04, "USD".into())), turn: Some((1200, 340)) });
    }

    #[test]
    fn a_dropdown_hangs_under_its_key_inside_the_output() {
        // A tab on the left: the menu starts 8 px left of the tab, under it.
        assert_eq!(panel_x(300.0, 90.0, 248.0, 1920.0), 292.0);
        // A key on the right half hangs it from its right edge.
        assert_eq!(panel_x(1700.0, 40.0, 248.0, 1920.0), 1740.0 + 8.0 - 248.0);
        // Never past the output's edges.
        assert_eq!(panel_x(2.0, 30.0, 248.0, 1920.0), 8.0);
        assert_eq!(panel_x(1900.0, 30.0, 248.0, 1920.0), 1920.0 - 248.0 - 8.0);
        assert_eq!(panel_x(100.0, 30.0, 600.0, 500.0), 8.0, "wider than the output: from its left edge");
    }

    #[test]
    fn helpers() {
        assert_eq!(signal_level(72), 3);
        assert_eq!(short("Very long network name", 8), "Very lo…");
        assert_eq!(short("Home", 8), "Home");
    }
}
