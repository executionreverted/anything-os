//! os-agents: the agent hub of the LLM-first OS. Shows the coding agents running right now (Claude Code,
//! Codex, OpenCode and the OS's own agent) and their recent sessions; a session opens as a clean transcript
//! in a reader that grows out of its row; on the shell's current OS session the reader ends in a composer
//! that messages the OS agent through the shell's inbox. Otherwise local and read-only: nothing is sent
//! anywhere, session files are never written, and transcript content never reaches the log.
//! A background thread polls every 2 s; the UI redraws only when a new snapshot differs (or springs move).
mod actions;
mod claude;
mod codex;
mod composer;
mod i18n;
mod jsonl;
mod model;
mod opencode;
mod procs;
mod reader;
mod worker;

use gpui::{
    div, prelude::*, px, rgba, size, uniform_list, AnyElement, App, Bounds, Context, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    ScrollStrategy, SharedString, TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use i18n::t;
use model::*;
use os_ui::{chrome, dotmatrix, style};
use reader::Spring;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

pub const HEADER_H: f32 = 40.0;
pub const PAD: f32 = 14.0;
pub const GAP: f32 = 10.0;
pub const INNER: f32 = 8.0;
pub const ROW_H: f32 = 34.0;
/// Top bar of the sessions module (label, harness tabs, filter).
pub const BAR_H: f32 = 44.0;
pub const LIVE_LABEL_H: f32 = 30.0;
pub const CARD_W: f32 = 252.0;
pub const CARD_H: f32 = 118.0;
pub const LIVE_H: f32 = LIVE_LABEL_H + CARD_H + INNER + 2.0;
pub const LIVE_EMPTY_H: f32 = 64.0;
/// Left edge of a row's title inside the row: padding 10 + keycap column 70 + gap 12 + live dot 6 + gap 12.
pub const TITLE_X: f32 = 110.0;
/// Indent of a group member row.
pub const MEMBER_LEAD: f32 = 18.0;
/// Width of one character of the 10 px mono label font (JetBrains Mono advance is 0.6 em).
const LABEL_CH: f32 = 6.0;

/// Which optional columns a row of this width shows: (project, message count). The title keeps ≥ ~180 px.
pub fn row_cols(row_w: f32) -> (bool, bool) {
    (row_w >= 560.0, row_w >= 440.0)
}

/// Width taken by a row's right-hand columns (with their gaps).
pub fn row_cols_w(row_w: f32) -> f32 {
    let (p, m) = row_cols(row_w);
    56.0 + if p { 132.0 } else { 0.0 } + if m { 84.0 } else { 0.0 }
}

#[derive(Clone, Debug)]
pub enum Row {
    Day(String, usize),
    /// Index into snap.sessions; `member` rows belong to an open group, `fade` is their appear progress.
    Item { ix: usize, member: bool, fade: f32 },
    /// The newest of a run of look-alike sessions (same day, harness, title, project), hiding `more`.
    Group { ix: usize, more: usize, open: bool },
}

pub struct Status {
    text: String,
    bad: bool,
    until: Instant,
}

pub struct Hub {
    pub snap: Snapshot,
    pub loaded: bool,
    pub rows: Vec<Row>,
    pub filter: String,
    /// None = all harnesses.
    pub harness: Option<Harness>,
    /// Selected session (stable across refreshes).
    pub sel: Option<(Harness, String)>,
    pub scroll: UniformListScrollHandle,
    pub focus: FocusHandle,
    pub reader: reader::Reader,
    pub composer: composer::Composer,
    status: Option<Status>,
    rx: Receiver<Snapshot>,
    minute: i64,
    /// Width of a list row right now (narrows while the reader is open).
    row_w: f32,
    /// Open/close springs of session groups, keyed by the group's newest session.
    groups: HashMap<(Harness, String), Spring>,
    /// Group member -> its group's newest session.
    heads: HashMap<(Harness, String), (Harness, String)>,
    /// The sliding highlight of the active harness tab (x, width).
    tab_x: Spring,
    tab_w: Spring,
    /// Pressed FOCUS key feedback on a live card: (pid, i18n key, bad, token).
    card_flash: Option<(i32, &'static str, bool, u64)>,
    flash_tok: u64,
    anim_last: Option<Instant>,
}

/// A chunky module: tile background, 1px edge, 1px lit top bevel.
pub fn module() -> Div {
    div()
        .relative()
        .rounded(px(style::RADIUS))
        .bg(style::tile())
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

/// Day header text for a local day number.
fn day_label(ms: i64, today: i64) -> String {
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

/// Display title: the session's own, the OS agent's fixed name, or the id.
pub fn title_of(s: &Session) -> String {
    if !s.title.is_empty() {
        s.title.clone()
    } else if s.harness == Harness::Os {
        t("os_title").to_string()
    } else {
        s.id.clone()
    }
}

pub fn hhmm(ms: i64) -> String {
    let (_, _, _, h, m, _) = local(ms);
    format!("{h:02}:{m:02}")
}

fn row_ix(r: &Row) -> Option<usize> {
    match r {
        Row::Item { ix, .. } | Row::Group { ix, .. } => Some(*ix),
        Row::Day(..) => None,
    }
}

impl Hub {
    fn new(rx: Receiver<Snapshot>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Pull snapshots from the poller; redraw only when one arrives (or the minute changes for ages).
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            if this.update(cx, |v, cx| v.poll(cx)).is_err() {
                break;
            }
        })
        .detach();
        Self {
            snap: Snapshot::default(),
            loaded: false,
            rows: Vec::new(),
            filter: String::new(),
            harness: None,
            sel: None,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            reader: reader::Reader::new(),
            composer: composer::Composer::new(window, cx),
            status: None,
            rx,
            minute: now_ms() / 60_000,
            row_w: 1000.0,
            groups: HashMap::new(),
            heads: HashMap::new(),
            tab_x: Spring::new(0.0),
            tab_w: Spring::new(0.0),
            card_flash: None,
            flash_tok: 0,
            anim_last: None,
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let mut dirty = false;
        let mut latest = None;
        while let Ok(s) = self.rx.try_recv() {
            latest = Some(s);
        }
        if let Some(s) = latest {
            self.apply(s, cx);
            dirty = true;
        }
        let minute = now_ms() / 60_000;
        if minute != self.minute {
            self.minute = minute;
            dirty = true;
        }
        if self.status.as_ref().map_or(false, |s| Instant::now() >= s.until) {
            self.status = None;
            dirty = true;
        }
        if dirty {
            cx.notify();
        }
    }

    fn apply(&mut self, snap: Snapshot, cx: &mut Context<Self>) {
        let first = !self.loaded;
        self.snap = snap;
        self.loaded = true;
        self.rebuild_rows();
        if first {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.reader_sync(cx);
    }

    pub fn session(&self, key: &(Harness, String)) -> Option<&Session> {
        self.snap.sessions.iter().find(|s| s.harness == key.0 && s.id == key.1)
    }

    pub fn selected(&self) -> Option<&Session> {
        self.sel.as_ref().and_then(|k| self.session(k))
    }

    fn matches(&self, s: &Session, needle: &str) -> bool {
        if let Some(h) = self.harness {
            if s.harness != h {
                return false;
            }
        }
        needle.is_empty()
            || s.title.to_lowercase().contains(needle)
            || s.cwd.to_lowercase().contains(needle)
            || s.harness.slug().contains(needle)
            || s.id.to_lowercase().starts_with(needle)
            || s.model.as_deref().map_or(false, |m| m.to_lowercase().contains(needle))
    }

    fn filtered_count(&self) -> usize {
        let needle = self.filter.to_lowercase();
        self.snap.sessions.iter().filter(|s| self.matches(s, &needle)).count()
    }

    pub fn rebuild_rows(&mut self) {
        let needle = self.filter.to_lowercase();
        let today = local(now_ms()).5;
        // Sessions are newest first, so each day is one contiguous run.
        let mut days: Vec<(i64, Vec<usize>)> = Vec::new();
        for (i, s) in self.snap.sessions.iter().enumerate() {
            if !self.matches(s, &needle) {
                continue;
            }
            let day = local(s.updated_ms).5;
            if days.last().map(|d| d.0) != Some(day) {
                days.push((day, Vec::new()));
            }
            if let Some(d) = days.last_mut() {
                d.1.push(i);
            }
        }
        let mut rows = Vec::new();
        let mut heads = HashMap::new();
        for (_, ixs) in &days {
            let first = &self.snap.sessions[ixs[0]];
            rows.push(Row::Day(day_label(first.updated_ms, today), ixs.len()));
            // Look-alike sessions of the same day collapse into their newest.
            let mut order: Vec<Vec<usize>> = Vec::new();
            let mut at: HashMap<(Harness, String, String), usize> = HashMap::new();
            for &i in ixs {
                let s = &self.snap.sessions[i];
                let gk = (s.harness, title_of(s).to_lowercase(), s.cwd.clone());
                match at.get(&gk) {
                    Some(&g) => order[g].push(i),
                    None => {
                        at.insert(gk, order.len());
                        order.push(vec![i]);
                    }
                }
            }
            for g in order {
                if g.len() == 1 {
                    rows.push(Row::Item { ix: g[0], member: false, fade: 1.0 });
                    continue;
                }
                let head = self.snap.sessions[g[0]].key();
                for &m in &g[1..] {
                    heads.insert(self.snap.sessions[m].key(), head.clone());
                }
                let sp = self.groups.get(&head).copied();
                rows.push(Row::Group { ix: g[0], more: g.len() - 1, open: sp.map_or(false, |s| s.target > 0.5) });
                if let Some(sp) = sp {
                    let shown = (g.len() - 1) as f32 * sp.x.clamp(0.0, 1.0);
                    for (j, &m) in g[1..].iter().enumerate() {
                        if (j as f32) < shown {
                            rows.push(Row::Item { ix: m, member: true, fade: (shown - j as f32).clamp(0.0, 1.0) });
                        }
                    }
                }
            }
        }
        self.rows = rows;
        self.heads = heads;
        let keep = self.sel.clone().and_then(|k| if self.row_of(&k).is_some() { Some(k) } else { self.heads.get(&k).cloned() });
        self.sel = keep.filter(|k| self.row_of(k).is_some()).or_else(|| self.first_item());
    }

    fn first_item(&self) -> Option<(Harness, String)> {
        self.rows.iter().find_map(|r| row_ix(r).map(|i| self.snap.sessions[i].key()))
    }

    pub fn row_of(&self, key: &(Harness, String)) -> Option<usize> {
        self.rows.iter().position(|r| row_ix(r).map_or(false, |i| self.snap.sessions[i].harness == key.0 && self.snap.sessions[i].id == key.1))
    }

    /// Extra indent of the row holding `key` (group members are indented).
    pub fn row_lead(&self, key: &(Harness, String)) -> f32 {
        match self.row_of(key).and_then(|r| self.rows.get(r)) {
            Some(Row::Item { member: true, .. }) => MEMBER_LEAD,
            _ => 0.0,
        }
    }

    fn move_sel(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<usize> = self.rows.iter().enumerate().filter(|(_, r)| row_ix(r).is_some()).map(|(i, _)| i).collect();
        if items.is_empty() {
            return;
        }
        let cur = self.sel.as_ref().and_then(|k| self.row_of(k)).and_then(|r| items.iter().position(|&x| x == r));
        let next = match cur {
            None => 0,
            Some(c) => (c as isize + delta).clamp(0, items.len() as isize - 1) as usize,
        };
        let row = items[next];
        if let Some(i) = row_ix(&self.rows[row]) {
            self.sel = Some(self.snap.sessions[i].key());
        }
        // Keep the day header visible above the first item.
        self.scroll.scroll_to_item(if next == 0 { 0 } else { row }, ScrollStrategy::Nearest);
        if self.reader.open {
            self.show_reader(None, window, cx);
        }
    }

    /// Opens (or closes) the group whose newest session is `head`; its rows grow out of it on a spring.
    fn set_group(&mut self, head: (Harness, String), open: bool) {
        let s = self.groups.entry(head).or_insert_with(|| Spring::new(0.0));
        s.target = if open { 1.0 } else { 0.0 };
        self.anim_last = None;
    }

    fn group_key(&mut self, open: bool) {
        let Some(sel) = self.sel.clone() else { return };
        let Some(r) = self.row_of(&sel) else { return };
        match (&self.rows[r], open) {
            (Row::Group { .. }, _) => self.set_group(sel, open),
            (Row::Item { member: true, .. }, false) => {
                if let Some(head) = self.heads.get(&sel).cloned() {
                    self.sel = Some(head.clone());
                    self.set_group(head, false);
                }
            }
            _ => {}
        }
    }

    pub fn set_status(&mut self, text: impl Into<String>, bad: bool) {
        self.status = Some(Status { text: text.into(), bad, until: Instant::now() + Duration::from_millis(if bad { 4000 } else { 2200 }) });
    }

    fn set_harness(&mut self, h: Option<Harness>) {
        self.harness = h;
        self.rebuild_rows();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.anim_last = None;
    }

    fn cycle_harness(&mut self, back: bool) {
        let order = [None, Some(Harness::Claude), Some(Harness::Codex), Some(Harness::OpenCode), Some(Harness::Os)];
        let i = order.iter().position(|h| *h == self.harness).unwrap_or(0) as isize;
        let n = order.len() as isize;
        self.set_harness(order[((i + if back { -1 } else { 1 }) % n + n) as usize % order.len()]);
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

    fn card_flash(&mut self, pid: i32, text: &'static str, bad: bool, cx: &mut Context<Self>) {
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

    fn focus_agent(&mut self, live: &Live, cx: &mut Context<Self>) {
        let pid = live.pid;
        let Some(wpid) = live.window_pid else {
            self.card_flash(pid, "failed", true, cx);
            return;
        };
        self.bg(cx, move || procs::focus_window(wpid), move |this, ok, cx| {
            if ok {
                this.card_flash(pid, "focused_key", false, cx);
            } else {
                this.card_flash(pid, "failed", true, cx);
            }
        });
    }

    /// OPEN SESSION on a live card: select its session (clearing filters that hide it) and grow the reader from the card.
    fn open_live_session(&mut self, card: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.snap.live.get(card).and_then(|l| l.session.clone()) else { return };
        if self.session(&key).is_none() {
            return;
        }
        if self.row_of(&key).is_none() {
            self.filter.clear();
            self.harness = None;
            if let Some(head) = self.heads.get(&key).cloned() {
                self.groups.insert(head, Spring::new(1.0));
            }
            self.rebuild_rows();
        }
        self.sel = Some(key.clone());
        if let Some(r) = self.row_of(&key) {
            self.scroll.scroll_to_item(r, ScrollStrategy::Nearest);
        }
        let origin = self.card_origin(card);
        self.show_reader(Some(origin), window, cx);
    }

    // ---------- input ----------

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The composer gets every key first; whatever it leaves (Tab, Alt+digits, typed text on its way to
        // the input) must not drive the list or the reader.
        if self.composer_focused(window) {
            return;
        }
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        let typed = ks.key_char.clone().filter(|c| !m.control && !m.alt && !m.platform && !c.chars().any(char::is_control));
        if m.alt {
            if let Some(d) = key.parse::<usize>().ok().filter(|d| (1..=4).contains(d)) {
                self.reader_key(d - 1, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        match key {
            "tab" => self.cycle_harness(m.shift),
            "up" => self.move_sel(-1, window, cx),
            "down" => self.move_sel(1, window, cx),
            "pageup" => self.move_sel(-10, window, cx),
            "pagedown" => self.move_sel(10, window, cx),
            "home" if self.filter.is_empty() => self.move_sel(-100_000, window, cx),
            "end" if self.filter.is_empty() => self.move_sel(100_000, window, cx),
            "right" => self.group_key(true),
            "left" => self.group_key(false),
            "space" if self.filter.is_empty() => self.group_key(true),
            // Enter on the open OS session moves into its composer.
            "enter" if self.composer_on() && self.reader.key() == self.sel => self.focus_composer(window, cx),
            "enter" => self.show_reader(None, window, cx),
            "escape" => {
                if self.reader.open {
                    self.hide_reader(window, cx);
                } else if !self.filter.is_empty() {
                    self.filter.clear();
                    self.rebuild_rows();
                } else if self.harness.is_some() {
                    self.set_harness(None);
                }
            }
            "backspace" => {
                if m.control || m.alt {
                    self.filter.clear();
                } else {
                    self.filter.pop();
                }
                self.rebuild_rows();
                self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
            _ => {
                let Some(c) = typed else { return };
                if c == " " && self.filter.is_empty() {
                    self.group_key(true);
                } else {
                    self.filter.push_str(&c);
                    self.rebuild_rows();
                    self.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ---------- animation ----------

    /// Steps every spring of the view. Requests the next frame only while something moves.
    fn animate(&mut self, window: &mut Window) -> f32 {
        let now = Instant::now();
        let dt = self.anim_last.map(|l| (now - l).as_secs_f32().clamp(0.0, 0.05)).unwrap_or(1.0 / 60.0);
        let mut moving = self.reader_frame(dt);
        moving |= self.tab_x.step(dt);
        moving |= self.tab_w.step(dt);
        let mut groups_moved = false;
        for s in self.groups.values_mut() {
            groups_moved |= s.step(dt);
        }
        let before = self.groups.len();
        self.groups.retain(|_, s| s.target > 0.5 || s.x > 0.0005);
        if groups_moved || self.groups.len() != before {
            self.rebuild_rows();
        }
        moving |= groups_moved;
        if moving {
            self.anim_last = Some(now);
            window.request_animation_frame();
        } else {
            self.anim_last = None;
        }
        self.reader.progress()
    }

    // ---------- rendering ----------

    fn render_header(&self, focused: bool) -> impl IntoElement {
        let active = self.snap.live.len();
        let total = self.snap.sessions.len();
        let right = match &self.status {
            Some(s) => label(s.text.clone(), if s.bad { style::red() } else { style::text() }),
            None => label(if self.loaded { String::new() } else { t("scanning").to_string() }, style::faint()),
        };
        // The tabs carry the per-harness counts; the header only says how much a filter hides.
        let narrowed = !self.filter.is_empty() || self.harness.is_some();
        let count = if narrowed && self.loaded {
            format!("{active:02} {} · {} {} / {total}", t("active"), self.filtered_count(), t("shown"))
        } else {
            format!("{active:02} {}", t("active"))
        };
        div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(PAD + 2.0))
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
                    .child(div().flex_none().size(px(6.0)).rounded_full().bg(if focused { style::red() } else { style::faint() }))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(t("agents")))
                    .child(label(count, style::faint())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(right.mr(px(4.0)))
                    .child(chrome::window_controls()),
            )
    }

    fn activity_bar(history: &[u32], color: gpui::Rgba) -> AnyElement {
        div()
            .flex()
            .items_end()
            .gap(px(2.0))
            .children(history.iter().map(|&lv| {
                div().flex().flex_col().gap(px(2.0)).children((0..3u32).rev().map(move |row| {
                    let lit = lv > row || row == 0;
                    div().size(px(3.0)).rounded_full().bg(if lit && (lv > row) { color } else if lit { style::faint() } else { style::dot_off_tile() })
                }))
            }))
            .into_any_element()
    }

    fn render_live(&self, cx: &mut Context<Self>) -> Div {
        let head = div()
            .h(px(LIVE_LABEL_H))
            .flex_none()
            .px(px(INNER + 4.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(label(format!("01 {}", t("live")), style::faint()))
            .when(!self.snap.live.is_empty(), |d| d.child(div().size(px(4.0)).rounded_full().bg(style::text())));
        if self.snap.live.is_empty() {
            return module()
                .h(px(LIVE_EMPTY_H))
                .flex_none()
                .flex()
                .flex_col()
                .child(head)
                .child(
                    div()
                        .px(px(INNER + 4.0))
                        .flex()
                        .gap(px(12.0))
                        .child(label(if self.loaded { t("none_running") } else { t("scanning") }, style::muted()))
                        .child(label(t("none_running_sub"), style::faint())),
                );
        }
        let now = now_ms();
        let cards = self.snap.live.iter().enumerate().map(|(i, l)| {
            let title = l
                .session
                .as_ref()
                .and_then(|k| self.session(k))
                .map(title_of)
                .or_else(|| l.name.clone())
                .unwrap_or_else(|| format!("{} {}", t("pid"), l.pid));
            let up_min = ((now - l.started_ms).max(0) / 60_000).min(99 * 60 + 59);
            let up = format!("{:02}:{:02}", up_min / 60, up_min % 60);
            let (state, color) = match l.activity {
                Activity::Working => (t("working"), style::text()),
                Activity::Idle => (t("idle"), style::muted()),
                Activity::Attention => (t("attention"), style::red()),
            };
            let can_open = l.session.as_ref().map_or(false, |k| self.session(k).is_some());
            let small_key = |id: String, text: &'static str, enabled: bool, color: Option<gpui::Rgba>| {
                div()
                    .id(SharedString::from(id))
                    .h(px(22.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(style::edge())
                    .font_family(style::mono())
                    .text_size(px(9.5))
                    .text_color(color.unwrap_or(if enabled { style::text() } else { style::faint() }))
                    .when(enabled, |d| d.bg(style::key()).cursor_pointer().hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit())).active(|s| s.bg(style::faint())))
                    .child(text)
            };
            let live = l.clone();
            let flash = self.card_flash.filter(|f| f.0 == l.pid);
            let focus_key: AnyElement = if l.harness == Harness::Os {
                label(t("shell"), style::faint()).into_any_element()
            } else if l.in_mux {
                label(t("in_tmux"), style::faint()).into_any_element()
            } else if l.window_pid.is_none() {
                label(t("no_window"), style::faint()).into_any_element()
            } else {
                let (text, color) = match flash {
                    Some((_, k, bad, _)) => (t(k), Some(if bad { style::red() } else { style::text() })),
                    None => (t("focus"), None),
                };
                small_key(format!("focus-{i}"), text, true, color)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.focus_agent(&live, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element()
            };
            let open_key = small_key(format!("open-{i}"), t("open_session"), can_open, None).when(can_open, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, w, cx| {
                        this.open_live_session(i, w, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            });
            let selected = self.reader.open && l.session.is_some() && l.session == self.reader.key();
            div()
                .id(SharedString::from(format!("card-{i}")))
                .relative()
                .w(px(CARD_W))
                .h(px(CARD_H))
                .flex_none()
                .p(px(10.0))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .rounded(px(12.0))
                .bg(style::bg())
                .border_1()
                .border_color(if selected { style::edge_lit() } else { style::edge() })
                .child(
                    div()
                        .h(px(20.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(keycap(l.harness, l.activity != Activity::Idle))
                        .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(l.project()))
                        .child(label(t("up"), style::faint()).flex_none())
                        .child(dotmatrix::dot_text(&up, 1.6, style::muted(), style::dot_off_tile())),
                )
                .child(
                    div()
                        .h(px(18.0))
                        .flex_none()
                        .min_w_0()
                        .truncate()
                        .font_family(style::sans())
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(style::muted())
                        .child(title),
                )
                .child(
                    div()
                        .h(px(14.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(Self::activity_bar(&l.history, color))
                        .child(label(state, color)),
                )
                .child(div().flex_1())
                .child(div().h(px(22.0)).flex_none().flex().items_center().justify_between().child(focus_key).child(open_key))
        });
        module()
            .h(px(LIVE_H))
            .flex_none()
            .flex()
            .flex_col()
            .child(head)
            .child(div().id("live-cards").flex().gap(px(GAP)).px(px(INNER)).overflow_x_scroll().children(cards))
    }

    fn render_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let count = |h: Option<Harness>| self.snap.sessions.iter().filter(|s| h.map_or(true, |h| s.harness == h)).count();
        const TAB_GAP: f32 = 4.0;
        let order = [None, Some(Harness::Claude), Some(Harness::Codex), Some(Harness::OpenCode), Some(Harness::Os)];
        let mut x = 0.0;
        let mut active_at = (0.0, 0.0);
        let mut tabs = Vec::new();
        for h in order {
            let active = self.harness == h;
            let installed = h.map_or(true, |h| self.snap.installed.has(h));
            let name = h.map_or(t("all"), |h| h.cap());
            let n = if installed || !self.loaded { count(h).to_string() } else { "—".into() };
            // Fixed widths from the mono advance, so the highlight can slide to an exact box.
            let w = 18.0 + 2.0 + 6.0 + (name.chars().count() + n.chars().count()) as f32 * LABEL_CH + 2.0;
            if active {
                active_at = (x, w);
            }
            x += w + TAB_GAP;
            tabs.push(
                div()
                    .id(SharedString::from(format!("tab-{}", h.map_or("all", |h| h.slug()))))
                    .w(px(w))
                    .h(px(24.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    // The lit tab never darkens on hover; the others light up a step.
                    .when(!active, |d| d.hover(|s| s.bg(style::key())).active(|s| s.bg(style::faint())))
                    .child(label(name, if active { style::text() } else if installed { style::muted() } else { style::faint() }))
                    .child(label(n, style::faint()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.set_harness(h);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        for (sp, target) in [(&mut self.tab_x, active_at.0), (&mut self.tab_w, active_at.1)] {
            if sp.target == 0.0 && sp.x == 0.0 {
                sp.snap(target);
            } else if (sp.target - target).abs() > 0.1 {
                sp.target = target;
                window.request_animation_frame();
            }
        }
        let highlight = div()
            .absolute()
            .left(px(self.tab_x.x))
            .top_0()
            .w(px(self.tab_w.x))
            .h(px(24.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(style::edge_lit())
            .bg(style::key_hover());
        // While the reader narrows the list, the hint and the module label give way to the tabs.
        let narrow = self.row_w < 660.0;
        let right = if self.filter.is_empty() {
            if narrow {
                div().into_any_element()
            } else {
                label(t("hint"), style::faint()).into_any_element()
            }
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(8.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge_lit())
                .child(label(t("filter"), style::muted()))
                .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(self.filter.clone()))
                .child(div().w(px(6.0)).h(px(12.0)).bg(style::red()))
                .into_any_element()
        };
        div()
            .h(px(BAR_H))
            .flex_none()
            .px(px(INNER + 4.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .border_b_1()
            .border_color(style::edge())
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .min_w_0()
                    .when(!narrow, |d| d.child(label(format!("02 {}", t("sessions_h")), style::faint()).flex_none()))
                    .child(div().relative().flex_none().flex().gap(px(TAB_GAP)).child(highlight).children(tabs)),
            )
            .child(div().flex_none().child(right))
    }

    fn list_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let live_keys: Vec<(Harness, String)> = self.snap.live.iter().filter_map(|l| l.session.clone()).collect();
        let (show_project, show_msgs) = row_cols(self.row_w);
        range
            .filter_map(|ri| {
                let row = self.rows.get(ri)?.clone();
                Some(match row {
                    Row::Day(text, n) => div()
                        .h(px(ROW_H))
                        .px(px(10.0))
                        .flex()
                        .items_end()
                        .pb(px(6.0))
                        .gap(px(10.0))
                        .child(label(text, style::muted()))
                        .child(div().flex_1().h(px(1.0)).mb(px(4.0)).bg(style::edge()))
                        .child(label(format!("{n:02}"), style::faint()))
                        .into_any_element(),
                    Row::Item { ix, .. } | Row::Group { ix, .. } => {
                        let (member, fade, group) = match row {
                            Row::Item { member, fade, .. } => (member, fade, None),
                            Row::Group { more, open, .. } => (false, 1.0, Some((more, open))),
                            Row::Day(..) => unreachable!(),
                        };
                        let s = &self.snap.sessions[ix];
                        let key = s.key();
                        let selected = self.sel.as_ref() == Some(&key);
                        let is_live = live_keys.contains(&key);
                        let title = title_of(s);
                        let count = if s.approx { format!("~{}", s.messages) } else { s.messages.to_string() };
                        // Probe-sized sessions (a prompt and an answer at most) read quieter than real work.
                        let tiny = s.messages <= 2 && !is_live;
                        let title_color = if selected {
                            style::text()
                        } else if tiny {
                            style::muted()
                        } else {
                            rgba(0xd8d8d8ff)
                        };
                        let gkey = key.clone();
                        div()
                            .id(SharedString::from(format!("row-{ri}")))
                            .w_full()
                            .h(px(ROW_H))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(if selected { style::edge_lit() } else { transparent() })
                            .when(selected, |d| d.bg(style::key_hover()))
                            .when(!selected, |d| d.hover(|s| s.bg(style::key())))
                            .when(member, |d| d.pl(px(10.0 + MEMBER_LEAD)).opacity(fade).top(px(-(1.0 - fade) * ROW_H * 0.5)))
                            .cursor_pointer()
                            .child(div().w(px(70.0)).flex_none().flex().child(keycap(s.harness, selected)))
                            .child(div().w(px(6.0)).flex_none().when(is_live, |d| d.child(div().size(px(5.0)).rounded_full().bg(style::text()))))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(title_color).child(title))
                                    .when_some(group, |d, (more, open)| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!("grp-{ri}")))
                                                .flex_none()
                                                .h(px(18.0))
                                                .px(px(6.0))
                                                .flex()
                                                .items_center()
                                                .rounded(px(5.0))
                                                .border_1()
                                                .border_color(if open { style::edge_lit() } else { style::edge() })
                                                .cursor_pointer()
                                                .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
                                                .child(label(format!("×{}", more + 1), if open { style::muted() } else { style::faint() }))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _e, _w, cx| {
                                                        this.set_group(gkey.clone(), !open);
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    }),
                                                ),
                                        )
                                    }),
                            )
                            .when(show_project, |d| d.child(label(s.project().to_ascii_uppercase(), style::muted()).flex_none().w(px(120.0)).truncate()))
                            .when(show_msgs, |d| d.child(label(format!("{count} {}", t("msgs")), style::faint()).flex_none().w(px(72.0)).text_right()))
                            // The day header gives the date; the row gives the time of day.
                            .child(label(hhmm(s.updated_ms), style::muted()).flex_none().w(px(44.0)).text_right())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, w, cx| {
                                    // A click on the open row retracts the reader into it.
                                    if this.reader.open && this.reader.key() == Some(key.clone()) {
                                        this.hide_reader(w, cx);
                                    } else {
                                        this.sel = Some(key.clone());
                                        this.show_reader(None, w, cx);
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                    }
                })
            })
            .collect()
    }

    fn render_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let bar = self.render_bar(window, cx);
        let empty = |big: String, small: Option<&'static str>| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(label(big, style::muted()))
                .children(small.map(|s| label(s, style::faint())))
                .into_any_element()
        };
        let body: AnyElement = if !self.loaded {
            empty(t("scanning").into(), None)
        } else if self.rows.is_empty() {
            match self.harness {
                Some(h) if !self.snap.installed.has(h) => empty(
                    format!("{} {}", h.cap(), t("not_installed")),
                    Some(match h {
                        Harness::Claude => t("missing_claude"),
                        Harness::Codex => t("missing_codex"),
                        _ => t("missing_opencode"),
                    }),
                ),
                _ if !self.filter.is_empty() => empty(t("no_match").into(), None),
                Some(h) => empty(format!("{} · {}", h.cap(), t("no_sessions")), None),
                None => empty(t("no_sessions_any").into(), None),
            }
        } else {
            uniform_list("sessions", self.rows.len(), cx.processor(|this, range: Range<usize>, _w, cx| this.list_rows(range, cx)))
                .track_scroll(&self.scroll)
                .flex_1()
                .px(px(INNER))
                .pb(px(INNER))
                .into_any_element()
        };
        module().flex_1().min_h_0().flex().flex_col().child(bar).child(body)
    }
}

impl Render for Hub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let p = self.animate(window);
        let shift = p * (reader::reader_w(vw) + GAP);
        // The list column really narrows (it is positioned, not a 100% box with a margin).
        self.row_w = vw - PAD * 2.0 - shift - 2.0 - INNER * 2.0;
        let focused = self.focus.contains_focused(window, cx);
        let header = self.render_header(focused);
        let live = self.render_live(cx);
        let sessions = self.render_sessions(window, cx);
        let panel = self.render_reader(vw, vh - HEADER_H, window, cx);
        div()
            .id("os-agents")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(style::bg())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| this.on_key(ev, w, cx)))
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .absolute()
                            .top(px(PAD))
                            .left(px(PAD))
                            .bottom(px(PAD))
                            .right(px(PAD + shift))
                            .flex()
                            .flex_col()
                            .gap(px(GAP))
                            .child(live)
                            .child(sessions),
                    )
                    .children(panel),
            )
    }
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("usage: os-agents\n  Agent hub: live coding agents and their recent sessions (Claude Code, Codex, OpenCode, OS agent). Read-only.");
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // Panic messages can quote the data that caused them (file names, transcript text): log the place only.
    std::panic::set_hook(Box::new(|info| {
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        eprintln!("[panic] in thread {thread} at {at}");
    }));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("os-agents-scan".into()).spawn(move || worker::run(tx)).expect("could not start the scanner");
    gpui_platform::application().run(move |cx: &mut App| {
        os_ui::input::bind_keys(cx);
        composer::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1120.0), px(720.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Agents".into()), ..Default::default() }),
            app_id: Some("os-agents".into()),
            ..Default::default()
        };
        let mut rx = Some(rx);
        cx.open_window(options, move |window, cx| {
            let rx = rx.take().expect("one window");
            let view = cx.new(|cx| Hub::new(rx, window, cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            view.update(cx, |_, cx| {
                cx.observe_window_activation(window, |_, _, cx| cx.notify()).detach();
            });
            view
        })
        .expect("could not open the agents window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
