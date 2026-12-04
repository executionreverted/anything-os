//! The timeline in the Island (Super+H, `os-ctl timeline`): a query line, a day strip and the things
//! found. Typing searches the timeline (os_timeline::search: "pdf tuesday afternoon", "dün akşam"); the
//! strip shows the day the query names (or the selected thing's day) as 24 hour columns of four dots,
//! lit by how much happened in that hour, and the selected thing's hour in the action colour. Clicking
//! a column lists that hour. Up/Down move, Enter reopens: a file opens with its app, an app's window is
//! raised (or the app starts again); Esc closes.
//!
//! The index is read when the segment opens (only changed day files are read again), after the
//! collector wrote what it held (timeline.rs `flush`). Nothing runs while it is closed.
use crate::fx::Fx;
use crate::i18n::Upper;
use crate::island::{slab_el, Slab, Target};
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_timeline::search::{density, hour_of, search, Hit, Index, Query};
use os_timeline::{day_of, day_start, Kind};
use os_ui::icons::{icon, Icon};

const ROWS: usize = 7;
const ROW_H: f32 = 40.0;
const HEAD_H: f32 = 44.0;
/// The day strip: four dots per hour, the hour labels under them.
const STRIP_H: f32 = 64.0;
const PAD: f32 = 6.0;
const MAX_W: f32 = 660.0;
/// Seconds of activity one lit dot stands for (four dots: a full hour).
const DOT_SECS: u32 = 900;

pub(crate) struct TimelineView {
    pub open: bool,
    query: String,
    sel: usize,
    /// An hour picked on the strip (the day's start, the hour): lists that hour.
    hour: Option<(i64, u32)>,
    index: Index,
    hits: Vec<Hit>,
    /// The day the strip shows, its start and its hours' activity.
    day: String,
    density: [u32; 24],
    paused: bool,
    pub(crate) slab: Slab,
}

impl TimelineView {
    pub fn new() -> Self {
        Self {
            open: false,
            query: String::new(),
            sel: 0,
            hour: None,
            index: Index::new(os_timeline::dir()),
            hits: Vec::new(),
            day: String::new(),
            density: [0; 24],
            paused: false,
            slab: Slab::new(),
        }
    }

    /// Searches again for the query (or the picked hour) and fills the strip.
    fn refilter(&mut self) {
        let now = os_timeline::now();
        let prefs = os_timeline::Prefs::load(&os_timeline::prefs_path());
        self.paused = prefs.paused;
        let mut q = Query::parse(&self.query, now, prefs.days);
        if let Some((start, h)) = self.hour.filter(|_| self.query.trim().is_empty()) {
            q.from = start + h as i64 * 3600;
            q.to = q.from + 3600;
            q.timed = true;
        }
        self.hits = search(&self.index.between(q.from, q.to), &q, ROWS);
        self.sel = self.sel.min(self.hits.len().saturating_sub(1));
        self.follow(&q, now);
    }

    /// The strip follows the query's day, else the selected thing's day, else today.
    fn follow(&mut self, q: &Query, now: i64) {
        let day = if q.timed {
            day_of(q.from)
        } else {
            self.hits.get(self.sel).map_or_else(|| day_of(now), |h| day_of(h.entry.t))
        };
        if day != self.day || self.density == [0; 24] {
            self.density = day_start(&day).map(|s| density(self.index.day(&day), s)).unwrap_or([0; 24]);
            self.day = day;
        }
    }

    fn select(&mut self, i: usize) {
        self.sel = i;
        if !self.query.trim().is_empty() || self.hour.is_none() {
            let q = Query::parse(&self.query, os_timeline::now(), 30);
            self.follow(&q, os_timeline::now());
        }
    }
}

impl Shell {
    /// `/timeline`: opens the timeline or closes it.
    pub(crate) fn toggle_timeline(&mut self) {
        if self.island.timeline.open {
            self.island.timeline.open = false;
        } else {
            self.open_timeline("");
        }
    }

    /// `/timeline <query>` (scripts, the agent): opens the timeline searching for `query`. The collector
    /// writes what it holds first.
    pub(crate) fn open_timeline(&mut self, query: &str) {
        crate::timeline::flush();
        self.close_launcher();
        self.close_input();
        self.settings_open = false;
        self.island.keysheet.open = false;
        self.island.sessions.close();
        self.desk.menu = None;
        let t = &mut self.island.timeline;
        t.open = true;
        t.query = query.chars().filter(|c| !c.is_control()).take(120).collect();
        t.hour = None;
        t.sel = 0;
        t.day.clear();
        t.index.refresh();
        t.refilter();
        self.desk.focus_input = Some(false);
        self.fx(Fx::DockOpen, None);
    }

    /// Keys while the timeline is open (it takes every key).
    pub(crate) fn timeline_key(&mut self, key: &str, typed: Option<&str>) {
        let t = &mut self.island.timeline;
        let rows = t.hits.len().max(1);
        let sel = t.sel.min(rows - 1);
        match key {
            "escape" => t.open = false,
            "enter" => self.reopen(sel),
            "up" => t.select((sel + rows - 1) % rows),
            "down" | "tab" => t.select((sel + 1) % rows),
            "backspace" => {
                if t.query.pop().is_some() {
                    t.sel = 0;
                    t.refilter();
                }
            }
            _ => {
                if let Some(ch) = typed {
                    t.query.push_str(ch);
                    t.hour = None;
                    t.sel = 0;
                    t.refilter();
                    self.fx(if ch == " " { Fx::KeySpace } else { Fx::Key }, None);
                }
            }
        }
    }

    /// Hit `i` again: a file opens, an app's window comes up (or the app starts).
    fn reopen(&mut self, i: usize) {
        let Some(h) = self.island.timeline.hits.get(i).cloned() else { return };
        let e = &h.entry;
        match e.kind {
            Kind::File if std::path::Path::new(&e.path).exists() => {
                crate::apps::spawn(&format!("xdg-open {}", crate::launcher::quote(&e.path)));
            }
            Kind::File => {
                self.show_caption(i18n::t("tl_gone"), &e.path, false, 3.0);
                return;
            }
            Kind::App => {
                let windows = self.running.windows_of(&e.app);
                match windows.iter().find(|w| w.title == e.title).or(windows.first()) {
                    Some(w) => w.raise(),
                    None => match self.island.launcher.app_for_class(&e.app) {
                        Some(app) => crate::apps::spawn(&app.exec),
                        None => {
                            self.show_caption(i18n::t("tl_no_app"), &e.app, false, 3.0);
                            return;
                        }
                    },
                }
            }
            Kind::Agent | Kind::Notice => return,
        }
        self.island.timeline.open = false;
        self.fx(Fx::MenuSelect, None);
    }

    fn pick_hour(&mut self, h: u32) {
        let t = &mut self.island.timeline;
        let Some(start) = day_start(&t.day) else { return };
        t.query.clear();
        t.hour = if t.hour == Some((start, h)) { None } else { Some((start, h)) };
        t.sel = 0;
        t.refilter();
    }

    pub(crate) fn timeline_target(&self, vw: f32) -> Option<Target> {
        let t = &self.island.timeline;
        t.open.then(|| Target::new((vw - 120.0).min(MAX_W), PAD * 2.0 + HEAD_H + STRIP_H + t.hits.len().max(1) as f32 * ROW_H, style::RADIUS_PANEL))
    }

    pub(crate) fn render_timeline(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = &mut self.island.timeline;
        let has_rows = !t.hits.is_empty();
        if t.slab.to(has_rows.then_some(t.sel), PAD + HEAD_H + STRIP_H + t.sel as f32 * ROW_H) {
            self.island.wake();
        }
        let t = &self.island.timeline;
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let caret = || div().flex_none().w(px(2.0)).h(px(16.0)).bg(style::text());
        let head = div()
            .h(px(HEAD_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(icon(Icon::Clock, 13.0, style::faint()))
            .child(if t.query.is_empty() {
                div().flex_1().flex().items_center().gap(px(6.0)).child(caret()).child(mono(11.0, style::muted(), i18n::t("tl_find").to_string()))
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .child(div().truncate().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(t.query.clone()))
                    .child(caret())
            })
            .when(t.paused, |d| d.child(mono(10.0, style::faint(), i18n::t("tl_paused").to_string())))
            .child(mono(10.0, style::faint(), i18n::t("esc_close").to_string()));

        let lit_hour = t.hour.map(|(_, h)| h).or_else(|| t.hits.get(t.sel).filter(|h| day_of(h.entry.t) == t.day).map(|h| hour_of(h.entry.t)));
        let mut cols = div().flex_1().h(px(40.0)).flex().items_end();
        for h in 0..24u32 {
            let lit = t.density[h as usize].div_ceil(DOT_SECS).min(4);
            let on = lit_hour == Some(h);
            let ink = if on { style::accent() } else { style::text() };
            let mut col = div()
                .id(("tl-hour", h as usize))
                .flex_1()
                .h_full()
                .flex()
                .flex_col_reverse()
                .items_center()
                .gap(px(3.0))
                .pt(px(4.0))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.pick_hour(h);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            for k in 0..4 {
                col = col.child(div().size(px(5.0)).rounded_full().bg(if k < lit { ink } else if on { style::edge_lit() } else { style::dot_off() }));
            }
            cols = cols.child(col);
        }
        let mut labels = div().flex_1().flex();
        for h in 0..24u32 {
            labels = labels.child(div().flex_1().flex().justify_center().child(mono(8.0, if lit_hour == Some(h) { style::text() } else { style::faint() }, if h % 6 == 0 { format!("{h:02}") } else { String::new() })));
        }
        let day_label = day_start(&t.day).map(day_name).unwrap_or_default();
        let strip = div()
            .h(px(STRIP_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(div().w(px(64.0)).flex().flex_col().gap(px(2.0)).child(mono(10.0, style::text(), day_label.0)).child(mono(9.0, style::faint(), day_label.1)))
            .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(cols).child(labels));

        let mut list = div().relative().flex().flex_col();
        if t.hits.is_empty() {
            let why = if t.query.trim().is_empty() && t.hour.is_none() { "tl_empty" } else { "launcher_no_match" };
            list = list.child(div().h(px(ROW_H)).px(px(12.0)).flex().items_center().font_family(style::sans()).text_size(px(13.0)).text_color(style::muted()).child(i18n::t(why)));
        }
        let now = os_timeline::now();
        for (i, h) in t.hits.iter().enumerate() {
            let e = &h.entry;
            let (glyph, ink) = match e.kind {
                Kind::App => (Icon::AppWindow, style::faint()),
                Kind::File => (Icon::FileText, style::faint()),
                Kind::Agent => (Icon::Sparkles, style::agent()),
                Kind::Notice => (Icon::Bell, style::faint()),
            };
            let sub = match e.kind {
                Kind::File => crate::mention::display_path(std::path::Path::new(&e.path).parent().unwrap_or(std::path::Path::new("/")), &crate::home_dir()),
                Kind::Agent => String::new(),
                _ => e.app.clone(),
            };
            let mut when = when_label(e.t, now);
            if h.total >= 60 {
                when.push_str(&format!(" · {}{}", h.total / 60, i18n::t("tl_min")));
            }
            list = list.child(
                div()
                    .id(("tl-row", i))
                    .h(px(ROW_H))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        if *hovered && this.island.timeline.sel != i {
                            this.island.timeline.select(i);
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.reopen(i);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(div().flex_none().size(px(22.0)).flex().items_center().justify_center().child(icon(glyph, 14.0, ink)))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(e.title.clone()))
                    .when(!sub.is_empty(), |d| d.child(div().flex_none().max_w(px(150.0)).truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::faint()).child(sub)))
                    .child(mono(10.0, style::faint(), when.upper())),
            );
        }
        div()
            .size_full()
            .relative()
            .p(px(PAD))
            .when(has_rows, |d| d.child(slab_el(PAD, PAD, t.slab.y(), ROW_H, false)))
            .child(head)
            .child(strip)
            .child(list)
            .into_any_element()
    }
}

/// "TUE" / "1 DEC" (or TODAY / YESTERDAY) for a day's start.
fn day_name(start: i64) -> (String, String) {
    let now = os_timeline::now();
    let d = chrono::DateTime::from_timestamp(start, 0).map(|d| d.with_timezone(&chrono::Local));
    let Some(d) = d else { return Default::default() };
    use chrono::Datelike;
    let wd = i18n::weekdays_short()[d.weekday().num_days_from_monday() as usize].to_string();
    let top = if day_of(start) == day_of(now) {
        i18n::t("tl_today").to_string()
    } else if day_of(start) == day_of(now - 86_400) {
        i18n::t("tl_yesterday").to_string()
    } else {
        wd
    };
    (top, format!("{} {}", d.day(), i18n::months_short()[d.month0() as usize]))
}

/// "14:05" today, "TUE 14:05" this week, "1 DEC 14:05" before.
fn when_label(t: i64, now: i64) -> String {
    use chrono::Datelike;
    let Some(d) = chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local)) else { return String::new() };
    let time = d.format("%H:%M").to_string();
    if day_of(t) == day_of(now) {
        time
    } else if now - t < 6 * 86_400 {
        format!("{} {time}", i18n::weekdays_short()[d.weekday().num_days_from_monday() as usize])
    } else {
        format!("{} {} {time}", d.day(), i18n::months_short()[d.month0() as usize])
    }
}
