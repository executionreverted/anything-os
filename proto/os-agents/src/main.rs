//! os-agents: the agent app of the LLM-first OS. A sidebar switches between the Overview (accounts,
//! plan windows and usage of Claude Code, Codex, OpenCode and the OS agent), Sessions (every session of
//! every harness, searchable, filterable by harness and project) and Live (the agents running right now,
//! with their current tool, stoppable). A session opens in a reader that grows out of its row; any session
//! of a harness with an ACP agent can be continued right there (the in-app chat), resumed in a terminal,
//! renamed, exported or deleted; new sessions start from Ctrl+N.
//! A background thread scans (every 2 s while visible, 15 s hidden); the UI redraws only when a new
//! snapshot differs, a chat streams, or springs move. Transcript content never reaches the log.
mod acp;
mod actions;
mod bays;
mod chat;
mod claude;
mod codex;
mod composer;
mod i18n;
mod jsonl;
mod live;
mod model;
mod opencode;
mod overview;
mod procs;
mod reader;
mod sessions;
mod sheet;
mod signin;
mod usage;
mod worker;

use gpui::{
    div, prelude::*, px, rgba, size, AnyElement, App, Bounds, Context, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton, ScrollStrategy, SharedString,
    Stateful, TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use i18n::t;
use model::*;
use os_ui::icons::{icon, tip, Icon};
use os_ui::motion::{Animated, Clock, Preset, Spring};
use os_ui::{chrome, look, style};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const HEADER_H: f32 = 44.0;
pub const SIDE_W: f32 = 196.0;
/// The sidebar as an icon rail: a window of a quarter of a screen or less.
pub const RAIL_W: f32 = 48.0;

/// The sidebar's width in a window `vw` wide (names in a full window, icons in a narrow one).
pub fn side_w(vw: f32) -> f32 {
    if os_ui::fit::Width::of(vw) <= os_ui::fit::Width::Narrow {
        RAIL_W
    } else {
        SIDE_W
    }
}
pub const PAD: f32 = 14.0;
pub const GAP: f32 = 10.0;
pub const INNER: f32 = 8.0;
pub const ROW_H: f32 = 34.0;
/// Top bar of the sessions module (search, project filter, count).
pub const BAR_H: f32 = 44.0;
/// The account strip above a harness's sessions.
pub const STRIP_H: f32 = 92.0;
pub const SIDE_ROW_H: f32 = 32.0;
/// Left edge of a row's title inside the row: padding 10 + keycap column 70 + gap 12 + live dot 6 + gap 12.
pub const TITLE_X: f32 = 110.0;
/// Indent of a group member row.
pub const MEMBER_LEAD: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Overview,
    Sessions,
    Live,
}

pub struct Status {
    text: String,
    bad: bool,
}

pub struct Hub {
    pub snap: Snapshot,
    pub loaded: bool,
    pub view: View,
    pub rows: Vec<sessions::Row>,
    pub filter: String,
    /// The search field has the keyboard (Ctrl+F): typed text filters, Enter/Down return to the list.
    pub searching: bool,
    /// None = all harnesses.
    pub harness: Option<Harness>,
    /// Only sessions in this folder.
    pub project: Option<String>,
    pub project_menu: bool,
    /// Selected session (stable across refreshes).
    pub sel: Option<(Harness, String)>,
    pub scroll: UniformListScrollHandle,
    pub focus: FocusHandle,
    pub reader: reader::Reader,
    pub composer: composer::Composer,
    pub chats: Vec<chat::Chat>,
    pub chat_tok: u64,
    pub sheet: Option<sheet::Sheet>,
    /// A permission ask arrived: the keyboard goes back to the hub at the next frame.
    pub perm_wants_focus: bool,
    /// A message's right-click menu (COPY).
    pub copy_menu: os_ui::textmenu::CopyMenu,
    /// A session the in-app chat just opened, shown at the next frame.
    pub pending_open: Option<Session>,
    /// `--session <id>`: the OS agent session to open once the first scan is in (the shell's recent conversations).
    open_at_start: Option<(Harness, String)>,
    /// Selected live card (Live view).
    pub live_sel: usize,
    /// Pressed-key feedback on a live card: (pid, i18n key, bad, token).
    pub card_flash: Option<(i32, &'static str, bool, u64)>,
    flash_tok: u64,
    /// Agents asked to stop: pid -> when (a second stop is a forced kill).
    pub stopping: HashMap<i32, Instant>,
    status: Option<Status>,
    status_tok: u64,
    ctl: Arc<worker::Ctl>,
    /// Main area size (right of the sidebar, below the header) at the last frame.
    pub main_w: f32,
    pub main_h: f32,
    /// The sidebar's width at the last frame (SIDE_W, or RAIL_W in a narrow window).
    pub side_w: f32,
    /// Width of a list row right now (narrows while the reader is open).
    pub row_w: f32,
    /// Main-area y of the first list row (below the strip and the bar), at the last frame.
    pub list_top: f32,
    /// Open/close springs of session groups, keyed by the group's newest session.
    pub groups: HashMap<(Harness, String), Spring>,
    /// Group member -> its group's newest session.
    pub heads: HashMap<(Harness, String), (Harness, String)>,
    /// The sidebar's highlight slab (y) and the view's content fade.
    side_y: Spring,
    fade: Spring,
    clock: Clock,
}

/// A chunky module: card background, 1px edge, 1px lit top bevel.
pub fn module() -> Div {
    div()
        .relative()
        .rounded(px(style::RADIUS))
        .bg(style::card())
        .border_1()
        .border_color(style::edge())
        .child(div().absolute().top(px(-1.0)).left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(style::bevel()))
}

pub fn label(text: impl Into<SharedString>, color: gpui::Rgba) -> Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

pub fn transparent() -> gpui::Rgba {
    rgba(0x00000000)
}

/// Harness keycap: a small outlined key with the product name.
pub fn keycap(h: Harness, lit: bool) -> Div {
    div()
        .flex_none()
        .h(px(18.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .border_1()
        .border_color(if lit { style::edge_lit() } else { style::cap() })
        .bg(if lit { style::key_hover() } else { style::key() })
        .font_family(style::mono())
        .text_size(px(9.0))
        .font_weight(FontWeight::BOLD)
        .text_color(if lit { style::text() } else { style::muted() })
        .child(h.cap())
}

/// An icon-only key with its words as the tooltip. Disabled keys keep their place, faint.
pub fn icon_key(id: impl Into<SharedString>, ic: Icon, words: impl Into<SharedString>, enabled: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_none()
        .size(px(30.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.0))
        .border_1()
        .border_color(style::edge())
        .tooltip(tip(words.into()))
        .child(icon(ic, 16.0, if enabled { style::text() } else { style::faint() }))
        .when(enabled, |d| d.bg(style::key()).cursor_pointer().hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit())).active(|s| s.bg(style::faint())))
}

/// A key with an icon and words (the one primary action of a place, or where the words matter).
pub fn word_key(id: impl Into<SharedString>, ic: Icon, words: impl Into<SharedString>, enabled: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_none()
        .h(px(30.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(9.0))
        .border_1()
        .border_color(style::edge())
        .child(icon(ic, 14.0, if enabled { style::text() } else { style::faint() }))
        .child(div().font_family(style::mono()).text_size(px(10.5)).text_color(if enabled { style::text() } else { style::faint() }).child(words.into()))
        .when(enabled, |d| d.bg(style::key()).cursor_pointer().hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit())).active(|s| s.bg(style::faint())))
}

/// Day header text for a local day number.
pub fn day_label(ms: i64, today: i64) -> String {
    let (y, m, d, _, _, day) = local(ms);
    let (ty, ..) = local(now_ms());
    if day == today {
        t("today").to_string()
    } else if day == today - 1 {
        t("yesterday").to_string()
    } else if y == ty {
        format!("{d:02} {}", i18n::month(m))
    } else {
        format!("{d:02} {} {y}", i18n::month(m))
    }
}

/// Display title: the session's own, the OS agent's fixed name, or "new session" for a fresh chat.
pub fn title_of(s: &Session) -> String {
    if !s.title.is_empty() {
        s.title.clone()
    } else if s.harness == Harness::Os {
        t("os_title").to_string()
    } else if s.messages == 0 {
        t("new_session_title").to_string()
    } else {
        s.id.clone()
    }
}

pub fn hhmm(ms: i64) -> String {
    let (_, _, _, h, m, _) = local(ms);
    format!("{h:02}:{m:02}")
}

/// The sidebar entries, top to bottom.
const SIDE: [(View, Option<Harness>); 7] = [
    (View::Overview, None),
    (View::Sessions, None),
    (View::Live, None),
    (View::Sessions, Some(Harness::Claude)),
    (View::Sessions, Some(Harness::Codex)),
    (View::Sessions, Some(Harness::OpenCode)),
    (View::Sessions, Some(Harness::Os)),
];

/// The sidebar's y of entry `i` (a label row separates views from harnesses).
fn side_y(i: usize) -> f32 {
    PAD + i as f32 * SIDE_ROW_H + if i >= 3 { 34.0 } else { 0.0 }
}

impl Hub {
    fn new(rx: async_channel::Receiver<Snapshot>, ctl: Arc<worker::Ctl>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Snapshots wake the UI; nothing polls.
        cx.spawn(async move |this, cx| {
            while let Ok(s) = rx.recv().await {
                if this.update(cx, |v, cx| v.apply(s, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // Day labels and ages read in minutes: one wake per minute.
        cx.spawn(async move |this, cx| loop {
            let ms = 60_000 - (now_ms() % 60_000) as u64 + 20;
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        })
        .detach();
        Self {
            snap: Snapshot::default(),
            loaded: false,
            view: View::Overview,
            rows: Vec::new(),
            filter: String::new(),
            searching: false,
            harness: None,
            project: None,
            project_menu: false,
            sel: None,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            reader: reader::Reader::new(),
            composer: composer::Composer::new(window, cx),
            chats: Vec::new(),
            chat_tok: 0,
            sheet: None,
            perm_wants_focus: false,
            copy_menu: os_ui::textmenu::CopyMenu::new(),
            pending_open: None,
            open_at_start: start_session(std::env::args()),
            live_sel: 0,
            card_flash: None,
            flash_tok: 0,
            stopping: HashMap::new(),
            status: None,
            status_tok: 0,
            ctl,
            main_w: 900.0,
            side_w: SIDE_W,
            main_h: 600.0,
            row_w: 900.0,
            list_top: PAD + BAR_H,
            groups: HashMap::new(),
            heads: HashMap::new(),
            side_y: Spring::px(Preset::Slab, side_y(0)),
            fade: Spring::ratio(Preset::Snap, 1.0),
            clock: Clock::new(),
        }
    }

    fn apply(&mut self, snap: Snapshot, cx: &mut Context<Self>) {
        let first = !self.loaded;
        self.snap = snap;
        self.loaded = true;
        let alive: Vec<i32> = self.snap.live.iter().map(|l| l.pid).collect();
        self.stopping.retain(|p, _| alive.contains(p));
        self.live_sel = self.live_sel.min(self.snap.live.len().saturating_sub(1));
        self.rebuild_rows();
        if first {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.reader_sync(cx);
        cx.notify();
    }

    pub fn session(&self, key: &(Harness, String)) -> Option<&Session> {
        self.snap.sessions.iter().find(|s| s.harness == key.0 && s.id == key.1)
    }

    pub fn selected(&self) -> Option<&Session> {
        self.sel.as_ref().and_then(|k| self.session(k))
    }

    pub fn account(&self, h: Harness) -> Option<&usage::Account> {
        self.snap.accounts.iter().find(|a| a.harness == h)
    }

    /// A status line in the header; it clears itself.
    pub fn set_status(&mut self, text: impl Into<String>, bad: bool, cx: &mut Context<Self>) {
        self.status = Some(Status { text: text.into(), bad });
        self.status_tok += 1;
        let tok = self.status_tok;
        let ms = if bad { 4000 } else { 2600 };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let _ = this.update(cx, |v, cx| {
                if v.status_tok == tok {
                    v.status = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Runs `work` off the UI thread, then `done` on it followed by one redraw.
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

    pub fn card_flash(&mut self, pid: i32, text: &'static str, bad: bool, cx: &mut Context<Self>) {
        self.flash_tok += 1;
        let tok = self.flash_tok;
        self.card_flash = Some((pid, text, bad, tok));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1200)).await;
            let _ = this.update(cx, |v, cx| {
                if v.card_flash.map_or(false, |f| f.3 == tok) {
                    v.card_flash = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.ctl.refresh();
        self.set_status(t("refreshing"), false, cx);
    }

    /// Switches the main area; the content fades in on a SNAP spring.
    pub fn go(&mut self, view: View, harness: Option<Harness>, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.view != view || (view == View::Sessions && self.harness != harness);
        if !changed {
            return;
        }
        if self.reader.open && (view != View::Sessions || self.harness != harness) {
            self.hide_reader_now(window, cx);
        }
        self.view = view;
        self.project_menu = false;
        if view == View::Sessions {
            self.harness = harness;
            self.project = None;
            self.rebuild_rows();
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.fade.snap(0.0);
        self.fade.to(1.0);
        self.clock.rest();
        window.focus(&self.focus, cx);
    }

    fn side_index(&self) -> usize {
        SIDE.iter().position(|(v, h)| *v == self.view && (self.view != View::Sessions || *h == self.harness)).unwrap_or(0)
    }

    // ---------- input ----------

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The composer and the sheets' inputs get their keys first.
        if self.composer_focused(window) || self.sheet.as_ref().map_or(false, |s| s.has_focus(window, cx)) {
            return;
        }
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        let typed = ks.key_char.clone().filter(|c| !m.control && !m.alt && !m.platform && !c.chars().any(char::is_control));
        // A permission ask of the open chat outranks everything.
        if !m.control && !m.alt && matches!(key, "enter" | "s" | "a" | "escape") && self.perm_key(key) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.sheet.is_some() {
            self.sheet_key(key, m.shift, window, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if m.control {
            match key {
                "n" => self.open_new_sheet(None, window, cx),
                "f" => {
                    if self.view != View::Sessions {
                        self.go(View::Sessions, None, window, cx);
                    }
                    self.searching = true;
                }
                "r" => self.refresh(cx),
                "1" => self.go(View::Overview, None, window, cx),
                "2" => self.go(View::Sessions, None, window, cx),
                "3" => self.go(View::Live, None, window, cx),
                "e" if self.view == View::Sessions => self.export_selected(cx),
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let handled = match self.view {
            View::Sessions => self.sessions_key(key, m.alt, m.shift, typed, window, cx),
            View::Live => self.live_key(key, window, cx),
            View::Overview => self.overview_key(key, window, cx),
        };
        if !handled {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Tab cycles the sidebar from anywhere.
    pub fn cycle_side(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = SIDE.len() as isize;
        let i = (self.side_index() as isize + if back { -1 } else { 1 }).rem_euclid(n) as usize;
        let (v, h) = SIDE[i];
        self.go(v, h, window, cx);
    }

    // ---------- animation ----------

    /// Steps every spring of the view. Requests the next frame only while something moves.
    fn animate(&mut self, window: &mut Window) {
        let dt = self.clock.tick();
        let reduce = look::look().reduce_motion;
        let mut moving = self.reader_frame(dt, reduce);
        self.side_y.to(side_y(self.side_index()));
        moving |= self.side_y.step(dt, reduce);
        moving |= self.fade.step(dt, reduce);
        let mut groups_moved = false;
        for s in self.groups.values_mut() {
            groups_moved |= s.step(dt, reduce);
        }
        let before = self.groups.len();
        self.groups.retain(|_, s| s.target() > 0.5 || s.get() > 0.0005);
        if groups_moved || self.groups.len() != before {
            self.rebuild_rows();
        }
        moving |= groups_moved;
        if moving {
            window.request_animation_frame();
        } else {
            self.clock.rest();
        }
    }

    // ---------- rendering ----------

    fn render_header(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let working = self.snap.live.iter().filter(|l| l.activity == Activity::Working).count() + self.chats.iter().filter(|c| c.busy()).count();
        let right = match &self.status {
            // red: NEEDS-YOU (an action failed)
            Some(s) => label(s.text.clone(), if s.bad { style::red() } else { style::muted() }),
            None => label(if self.loaded { String::new() } else { t("scanning").to_string() }, style::faint()),
        };
        let narrow = self.side_w < SIDE_W;
        div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(if narrow { PAD - 4.0 } else { PAD + 2.0 }))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .border_b_1()
            .border_color(style::edge())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(div().flex_none().size(px(6.0)).rounded_full().bg(if focused { style::text() } else { style::faint() }))
                    .when(!narrow, |d| d.child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(t("agents"))))
                    .when(working > 0, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(icon(Icon::Loader, 12.0, style::text()))
                                .child(label(format!("{working} {}", t("working")), style::text())),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(right.mr(px(6.0)).min_w_0().max_w(px(if narrow { 90.0 } else { 360.0 })).truncate())
                    .child(icon_key("tb-refresh", Icon::Refresh, t("refresh_tip"), true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.refresh(cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ))
                    .child(icon_key("tb-search", Icon::Search, t("search_tip"), true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, w, cx| {
                            this.go(View::Sessions, this.harness, w, cx);
                            this.searching = true;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ))
                    .child(if narrow { icon_key("tb-new", Icon::Plus, t("new_session"), true) } else { word_key("tb-new", Icon::Plus, t("new_session"), true) }.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, w, cx| {
                            this.open_new_sheet(None, w, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ))
                    .child(div().w(px(6.0)))
                    .child(chrome::window_controls()),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let live_n = self.snap.live.len() + self.chats.iter().filter(|c| !self.snap.live.iter().any(|l| l.pid == c.pid() as i32)).count();
        let count = |h: Option<Harness>| self.snap.sessions.iter().filter(|s| h.map_or(true, |h| s.harness == h)).count();
        let current = self.side_index();
        let rail = self.side_w < SIDE_W;
        // The key hints leave when the rows need their room (a short window).
        let hints = !rail && side_y(SIDE.len()) + 48.0 + PAD <= self.main_h;
        let rows = SIDE.iter().enumerate().map(|(i, &(v, h))| {
            let on = i == current;
            let (lead, name, n): (AnyElement, String, String) = match (v, h) {
                (View::Overview, _) => (icon(Icon::Grid, 16.0, if on { style::text() } else { style::muted() }).into_any_element(), t("overview").into(), String::new()),
                (View::Live, _) => (icon(Icon::Sparkles, 16.0, if on { style::text() } else { style::muted() }).into_any_element(), t("live").into(), if self.loaded { live_n.to_string() } else { String::new() }),
                (_, None) => (icon(Icon::List, 16.0, if on { style::text() } else { style::muted() }).into_any_element(), t("sessions_h").into(), if self.loaded { count(None).to_string() } else { String::new() }),
                (_, Some(h)) => {
                    let installed = self.snap.installed.has(h) || !self.loaded;
                    let dot = self.account(h).map_or(style::faint(), |a| match a.signin {
                        usage::SignIn::Yes | usage::SignIn::ApiKey if a.installed => style::text(),
                        _ => style::faint(),
                    });
                    (
                        div().w(px(16.0)).flex().justify_center().child(div().size(px(6.0)).rounded_full().bg(dot)).into_any_element(),
                        h.name().to_string(),
                        if !installed { String::new() } else if self.loaded { count(Some(h)).to_string() } else { String::new() },
                    )
                }
            };
            div()
                .id(SharedString::from(format!("side-{i}")))
                .absolute()
                .left(px(INNER))
                .right(px(INNER))
                .top(px(side_y(i)))
                .h(px(SIDE_ROW_H - 2.0))
                .px(px(if rail { 0.0 } else { 10.0 }))
                .flex()
                .items_center()
                .when(rail, |d| d.justify_center().tooltip(tip(if n.is_empty() { name.clone() } else { format!("{name}  {n}") })))
                .gap(px(10.0))
                .rounded(px(9.0))
                .cursor_pointer()
                .when(!on, |d| d.hover(|s| s.bg(style::key())))
                .child(lead)
                .when(!rail, |d| {
                    d.child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(if on { style::text() } else { style::muted() }).child(name))
                        .child(label(n, style::faint()))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, w, cx| {
                        this.go(v, h, w, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });
        div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(self.side_w))
            .border_r_1()
            .border_color(style::edge())
            // The slab slides between entries (SLAB spring); hover and press stay instant.
            .child(div().absolute().left(px(INNER)).right(px(INNER)).top(px(self.side_y.get())).h(px(SIDE_ROW_H - 2.0)).rounded(px(9.0)).bg(style::key_hover()).border_1().border_color(style::edge_lit()))
            .when(!rail, |d| d.child(div().absolute().left(px(INNER + 10.0)).top(px(side_y(3) - 26.0)).child(label(t("harnesses"), style::faint()))))
            .when(rail, |d| d.child(div().absolute().left(px(INNER + 8.0)).right(px(INNER + 8.0)).top(px(side_y(3) - 18.0)).h(px(1.0)).bg(style::edge())))
            .children(rows)
            .when(hints, |d| d.child(
                div()
                    .absolute()
                    .left(px(INNER + 10.0))
                    .right(px(INNER))
                    .bottom(px(PAD))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(label(t("keys_hint_1"), style::faint()))
                    .child(label(t("keys_hint_2"), style::faint())),
            ))
    }
}

impl Render for Hub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        self.side_w = side_w(vw);
        self.main_w = vw - self.side_w;
        self.main_h = vh - HEADER_H;
        if let Some(key) = self.open_at_start.take_if(|_| self.loaded) {
            self.open_session(key, window, cx);
        }
        if let Some(s) = self.pending_open.take() {
            self.open_new_session(s, window, cx);
        }
        if std::mem::take(&mut self.perm_wants_focus) {
            window.focus(&self.focus, cx);
        }
        self.animate(window);
        let focused = self.focus.contains_focused(window, cx);
        let header = self.render_header(focused, cx);
        let sidebar = self.render_sidebar(cx);
        let fade = self.fade.get().clamp(0.0, 1.0);
        let (content, panel): (AnyElement, Option<AnyElement>) = match self.view {
            View::Overview => (self.render_overview(cx).into_any_element(), None),
            View::Live => (self.render_live(cx).into_any_element(), None),
            View::Sessions => {
                // A narrow window opens the reader over the list instead of beside it.
                let shift = if reader::overlays(self.main_w) { 0.0 } else { self.reader.progress() * (reader::reader_w(self.main_w) + GAP) };
                self.row_w = (self.main_w - PAD * 2.0 - shift - 2.0 - INNER * 2.0).max(0.0);
                let list = self.render_sessions(shift, window, cx);
                (list.into_any_element(), self.render_reader(self.main_w, self.main_h, window, cx))
            }
        };
        let sheet = self.render_sheet(window, cx);
        let copy_menu = self.copy_menu.render(cx.entity().downgrade(), |hub| Some(&mut hub.copy_menu));
        if self.copy_menu.moving() {
            window.request_animation_frame();
        }
        div()
            .id("os-agents")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(os_ui::chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| this.on_key(ev, w, cx)))
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(sidebar)
                    .child(
                        div()
                            .absolute()
                            .left(px(self.side_w))
                            .top_0()
                            .right_0()
                            .bottom_0()
                            .child(div().absolute().size_full().opacity(fade).child(content))
                            .children(panel),
                    ),
            )
            .children(sheet)
            .children(copy_menu)
    }
}

/// `--session <id>`: an OS agent session to open at start (a valid id only).
fn start_session(mut args: impl Iterator<Item = String>) -> Option<(Harness, String)> {
    args.find(|a| a == "--session")?;
    args.next().filter(|id| valid_id(Harness::Os, id)).map(|id| (Harness::Os, id))
}

fn main() {
    // Started as a login command's BROWSER (signin.rs): hand the link back and exit, no window.
    if signin::browser_shim() {
        return;
    }
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("usage: os-agents [--session <OS agent session id>]\n  The agent app: accounts and usage, sessions and live agents of Claude Code, Codex, OpenCode and the OS agent.");
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // Panic messages can quote the data that caused them (file names, transcript text): log the place only.
    std::panic::set_hook(Box::new(|info| {
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        eprintln!("[panic] in thread {thread} at {at}");
    }));
    let (tx, rx) = async_channel::bounded(2);
    let ctl = Arc::new(worker::Ctl::default());
    ctl.active.store(true, Ordering::Relaxed);
    let wctl = ctl.clone();
    std::thread::Builder::new().name("os-agents-scan".into()).spawn(move || worker::run(tx, wctl)).expect("could not start the scanner");
    gpui_platform::application().run(move |cx: &mut App| {
        // A theme change in Settings redraws every window at once (look.rs).
        os_ui::look::watch(cx);
        os_ui::input::bind_keys(cx);
        composer::bind_keys(cx);
        sheet::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
        let app_id = std::env::var("OS_AGENTS_CLASS").ok().filter(|c| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.')).unwrap_or_else(|| "os-agents".into());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Agents".into()), ..Default::default() }),
            app_id: Some(app_id),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let mut rx = Some(rx);
        cx.open_window(options, move |window, cx| {
            let rx = rx.take().expect("one window");
            let view = cx.new(|cx| Hub::new(rx, ctl.clone(), window, cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            view.update(cx, |_, cx| {
                cx.observe_window_activation(window, |_, _, cx| cx.notify()).detach();
                cx.observe_window_visibility(window, |this, vis, _, cx| {
                    this.ctl.active.store(vis.is_visible(), Ordering::Relaxed);
                    if vis.is_visible() {
                        this.ctl.poke();
                    }
                    cx.notify();
                })
                .detach();
            });
            view
        })
        .expect("could not open the agents window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
