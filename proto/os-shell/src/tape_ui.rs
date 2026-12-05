//! The Tape: the day as a multitrack recorder in the Island (Super+H, `os-ctl timeline`; Super+Alt+`
//! steps it back through the desktop's snapshots, `os-ctl scrub back|forward|restore|cancel`). It is the
//! only UI of the timeline (os-timeline) and of the desktop's past (scrub.rs).
//!
//! A ruler (the work day, the whole day or the last seven days) over five tracks (tape.rs): APPS,
//! AGENT, INBOX, DESK and FOCUS. The orange playhead reads `11:40 · 2 h 52 m ago`; dragging it (or
//! Left/Right) shows the desktop as it was then (the snapshot of that moment, scrub.rs) and the desktop
//! wears a `REWIND 11:40` stamp. Shift-drag (or Shift+Left/Right) selects a range. Keys on the right:
//! restore that layout (Enter), reopen the windows and files of that moment (Ctrl+O), copy the moment as
//! a note (Ctrl+C), ask the agent what happened in the range (Ctrl+Enter; a digest of the journal goes
//! with it as fenced data). Up/Down zoom, PageUp/PageDown change the day. Typing searches the journal
//! (os_timeline::search): the playhead jumps to the best hit, Tab goes to the next, Enter reopens it.
//! Esc clears the query, then the range, then closes and puts the live desktop back.
//!
//! The tracks are bucketed when the span or the data changes, never per frame; nothing animates and
//! nothing runs while the Tape is closed.
use crate::fx::Fx;
use crate::i18n::Sentence;
use crate::island::Target;
use crate::tape::{self, Span, Tracks, Zoom, COLS};
use crate::{i18n, style, Shell};
use gpui::{canvas, div, prelude::*, px, relative, AnyElement, Context, MouseButton, MouseMoveEvent, MouseUpEvent};
use os_timeline::search::{search, Hit, Index, Query};
use os_timeline::{day_of, day_start, Entry, Kind};
use os_ui::icons::{icon, Icon};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

const MAX_W: f32 = 1760.0;
const PAD: f32 = 10.0;
const HEAD_H: f32 = 30.0;
const RULER_H: f32 = 22.0;
/// APPS, AGENT, INBOX, DESK, FOCUS.
const TRACK_H: [f32; 5] = [26.0, 20.0, 18.0, 34.0, 14.0];
const SEAM: f32 = 1.0;
const LABEL_W: f32 = 56.0;
const KEY: f32 = 42.0;
const KEYS_W: f32 = KEY * 2.0 + 6.0;
/// A DESK thumbnail.
const THUMB: (f32, f32) = (30.0, 22.0);
/// Hits a query keeps.
const HITS: usize = 12;
/// Windows and files the reopen key brings back at most.
const REOPEN_MAX: usize = 6;
/// A moment this close to now is now (the readout says NOW, no rewind stamp).
const NOW_SLACK: i64 = 60;

fn panel_h() -> f32 {
    PAD * 2.0 + HEAD_H + RULER_H + TRACK_H.iter().sum::<f32>() + SEAM * TRACK_H.len() as f32 + 18.0
}

pub(crate) struct Tape {
    pub open: bool,
    zoom: Zoom,
    /// The shown day's [start, end) (the Work and Day zooms).
    day: (i64, i64),
    head: i64,
    sel: Option<(i64, i64)>,
    /// Where a range selection started (shift-drag, Shift+Left/Right).
    anchor: Option<i64>,
    drag: bool,
    index: Index,
    /// The journal over the span, the tile history's agent events, the snapshots' moments.
    entries: Vec<Entry>,
    extra: Vec<(i64, String)>,
    snaps: Vec<i64>,
    span: Span,
    tracks: Tracks,
    /// DESK thumbnails by snapshot folder.
    thumbs: HashMap<String, Vec<(u32, u32, u32, u32)>>,
    query: os_ui::keyfield::KeyField,
    hits: Vec<Hit>,
    hit: usize,
    paused: bool,
    /// The tape area's left edge and width on screen, as last laid out.
    area: Rc<Cell<(f32, f32)>>,
}

impl Tape {
    pub fn new() -> Self {
        Self {
            open: false,
            zoom: Zoom::Work,
            day: (0, 0),
            head: 0,
            sel: None,
            anchor: None,
            drag: false,
            index: Index::new(os_timeline::dir()),
            entries: Vec::new(),
            extra: Vec::new(),
            snaps: Vec::new(),
            span: Span { from: 0, to: 1 },
            tracks: Tracks::default(),
            thumbs: HashMap::new(),
            query: os_ui::keyfield::KeyField::new(),
            hits: Vec::new(),
            hit: 0,
            paused: false,
            area: Rc::new(Cell::new((0.0, 0.0))),
        }
    }
}

/// The local day around `t`: [midnight, next midnight).
fn day_bounds(t: i64) -> (i64, i64) {
    let d = day_of(t);
    let start = day_start(&d).unwrap_or(t - t.rem_euclid(86_400));
    let next = chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok().and_then(|n| n.succ_opt()).map(|n| n.format("%Y-%m-%d").to_string());
    let end = next.and_then(|n| day_start(&n)).unwrap_or(start + 86_400);
    (start, end)
}

/// "2 h 52 m" / "2 sa 52 dk".
fn ago(secs: i64) -> String {
    let m = (secs.max(0) + 30) / 60;
    let (h, m) = (m / 60, m % 60);
    let (uh, um) = (i18n::t("tape_h"), i18n::t("tape_m"));
    let span = if h > 0 { format!("{h} {uh} {m} {um}") } else { format!("{m} {um}") };
    i18n::tf("tape_ago", span)
}

/// "11:40" today, "TUE 11:40" before.
fn stamp_label(t: i64, now: i64) -> String {
    use chrono::Datelike;
    let time = tape::hm(t);
    if day_of(t) == day_of(now) {
        return time;
    }
    let Some(d) = chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local)) else { return time };
    format!("{} {time}", i18n::weekdays_short()[d.weekday().num_days_from_monday() as usize])
}

/// "FRI 4 DEC" (TODAY / YESTERDAY for those).
fn day_label(t: i64, now: i64) -> String {
    use chrono::Datelike;
    let Some(d) = chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local)) else { return String::new() };
    let date = format!("{} {}", d.day(), i18n::months_short()[d.month0() as usize]);
    if day_of(t) == day_of(now) {
        format!("{} · {date}", i18n::t("tl_today"))
    } else if day_of(t) == day_of(now - 86_400) {
        format!("{} · {date}", i18n::t("tl_yesterday"))
    } else {
        format!("{} {date}", i18n::weekdays_short()[d.weekday().num_days_from_monday() as usize])
    }
}

/// An app's block shade: ink mixed into the panel, three steps, by the class.
fn app_shade(class: &str) -> gpui::Rgba {
    let h = class.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    style::blend(style::tile(), style::text(), [0.88, 0.7, 0.55][(h % 3) as usize])
}

#[derive(Clone, Copy)]
enum Act {
    Restore,
    Reopen,
    Note,
    Ask,
}

impl Shell {
    /// `/timeline`: opens the Tape or closes it.
    pub(crate) fn toggle_timeline(&mut self) {
        if self.island.tape.open {
            self.close_tape();
        } else {
            self.open_timeline("");
        }
    }

    /// `/timeline <query>` (scripts, the agent): opens the Tape searching for `query`. The collector
    /// writes what it holds first.
    pub(crate) fn open_timeline(&mut self, query: &str) {
        if !self.island.tape.open {
            self.open_tape();
        }
        self.island.tape.query.set_text(query.chars().filter(|c| !c.is_control()).take(120).collect::<String>());
        self.tape_search();
    }

    fn open_tape(&mut self) {
        crate::timeline::flush();
        self.close_launcher();
        self.close_input();
        self.settings_open = false;
        self.island.keysheet.open = false;
        self.island.sessions.close();
        self.desk.menu = None;
        self.scrub_begin();
        let now = os_timeline::now();
        let t = &mut self.island.tape;
        t.open = true;
        t.zoom = Zoom::Work;
        t.head = now;
        t.sel = None;
        t.anchor = None;
        t.drag = false;
        t.query.clear();
        t.hits.clear();
        t.thumbs.clear();
        t.paused = os_timeline::Prefs::load(&os_timeline::prefs_path()).paused;
        t.index.refresh();
        self.tape_rebuild(now);
        self.desk.focus_input = Some(false);
        self.fx(Fx::DockOpen, None);
    }

    /// Closes the Tape; the live desktop comes back.
    pub(crate) fn close_tape(&mut self) {
        let t = &mut self.island.tape;
        t.open = false;
        t.drag = false;
        self.scrub_end(false);
    }

    /// The span, the journal over it and the tracks, for the day of `t` (Work, Day) or the week.
    fn tape_rebuild(&mut self, t: i64) {
        let now = os_timeline::now();
        let today_end = day_bounds(now).1;
        self.island.tape.day = day_bounds(t);
        let snaps: Vec<i64> = self.island.scrub.snaps().iter().map(|s| s.at).collect();
        let ws = self.ws_key();
        let tp = &mut self.island.tape;
        let (from, to) = if tp.zoom == Zoom::Week { (today_end - 7 * 86_400, today_end) } else { tp.day };
        tp.entries = tp.index.between(from, to);
        tp.span = tape::span_for(tp.zoom, tp.day, today_end, &tp.entries);
        // Today's work day reaches now, early or late.
        if tp.zoom == Zoom::Work && tp.day.0 <= now && now < tp.day.1 {
            tp.span.from = tp.span.from.min(tp.day.0 + (now - tp.day.0) / 3600 * 3600);
            tp.span.to = tp.span.to.max((tp.day.0 + ((now - tp.day.0) / 3600 + 1) * 3600).min(tp.day.1));
        }
        tp.extra = tape::hist_agent(&crate::onboard::state_dir().join("tile-history"), tp.span.from, tp.span.to);
        tp.tracks = tape::bucket(&tp.span, &tp.entries, &tp.extra, &snaps);
        tp.snaps = snaps;
        // Thumbnails on the day zooms only (the week draws a tick per change).
        if tp.zoom != Zoom::Week {
            let list = self.island.scrub.snaps();
            for m in &tp.tracks.desk {
                if let Some(s) = m.title.parse::<usize>().ok().and_then(|i| list.get(i)) {
                    if !tp.thumbs.contains_key(&s.name) {
                        tp.thumbs.insert(s.name.clone(), crate::scrub::snap_cells(&s.name, &ws));
                    }
                }
            }
        }
    }

    /// Moves the playhead (clamped to the last seven days and now); the desktop follows.
    fn tape_head(&mut self, t: i64) {
        let now = os_timeline::now();
        let t = t.clamp(day_bounds(now).1 - 7 * 86_400, now);
        let tp = &self.island.tape;
        let out = match tp.zoom {
            Zoom::Week => false,
            _ => t < tp.day.0 || t >= tp.day.1,
        };
        if out {
            self.tape_rebuild(t);
        }
        let tp = &mut self.island.tape;
        let t = if tp.zoom == Zoom::Work {
            let hi = tp.span.to.min(now);
            t.clamp(tp.span.from.min(hi), hi)
        } else {
            t
        };
        tp.head = t;
        if let Some(a) = tp.anchor {
            tp.sel = Some((a.min(t), a.max(t)));
        }
        let idx = tape::snap_at(&tp.snaps, t);
        self.scrub_show(idx);
    }

    fn tape_zoom(&mut self, z: Zoom) {
        if self.island.tape.zoom == z {
            return;
        }
        self.island.tape.zoom = z;
        let head = self.island.tape.head;
        self.tape_rebuild(head);
        self.tape_head(head);
        self.fx(Fx::Key, None);
    }

    /// Searches the journal for the query; the playhead goes to the best hit.
    fn tape_search(&mut self) {
        let now = os_timeline::now();
        let tp = &mut self.island.tape;
        tp.hit = 0;
        if tp.query.text().trim().is_empty() {
            tp.hits.clear();
            return;
        }
        let q = Query::parse(tp.query.text(), now, os_timeline::Prefs::load(&os_timeline::prefs_path()).days);
        tp.hits = search(&tp.index.between(q.from, q.to), &q, HITS);
        if let Some(t) = tp.hits.first().map(|h| h.entry.t) {
            self.tape_head(t);
        }
    }

    fn tape_next_hit(&mut self, back: bool) {
        let tp = &mut self.island.tape;
        let n = tp.hits.len();
        if n == 0 {
            return;
        }
        tp.hit = if back { (tp.hit + n - 1) % n } else { (tp.hit + 1) % n };
        let t = tp.hits[tp.hit].entry.t;
        self.tape_head(t);
    }

    /// `/scrub back|forward|restore|cancel`: the held key steps the playhead through the snapshots.
    pub(crate) fn scrub_command(&mut self, arg: &str) {
        if self.island.scrub.restoring() {
            return;
        }
        match arg {
            "back" | "forward" => {
                if !self.island.tape.open {
                    self.open_tape();
                }
                let tp = &self.island.tape;
                let (head, now) = (tp.head, os_timeline::now());
                let to = if arg == "back" {
                    tp.snaps.iter().rev().find(|s| **s < head).copied()
                } else {
                    tp.snaps.iter().find(|s| **s > head).copied().or(Some(now))
                };
                if let Some(t) = to {
                    self.tape_head(t);
                }
            }
            "cancel" => self.close_tape(),
            "restore" => self.tape_act(Act::Restore),
            _ => log::warn!("[tape] unknown scrub: {arg}"),
        }
    }

    fn tape_act(&mut self, act: Act) {
        let now = os_timeline::now();
        let head = self.island.tape.head;
        match act {
            Act::Restore => {
                if self.scrub_end(true) {
                    self.island.tape.open = false;
                } else {
                    self.show_caption(i18n::t("tape_title"), i18n::t("tape_live_already"), false, 2.5);
                }
            }
            Act::Reopen => {
                let tp = &self.island.tape;
                let near = tp.index.between(head - tape::AROUND, head + tape::AROUND);
                let (apps, files) = tape::reopen_set(&near, head, REOPEN_MAX);
                let mut n = 0;
                for (class, _) in &apps {
                    if !self.running.windows_of(class).is_empty() {
                        continue;
                    }
                    if let Some(app) = self.island.launcher.app_for_class(class) {
                        crate::apps::spawn(&app.exec);
                        n += 1;
                    }
                }
                for p in files.iter().filter(|p| std::path::Path::new(p).exists()) {
                    crate::apps::spawn(&format!("xdg-open {}", crate::launcher::quote(p)));
                    n += 1;
                }
                let text = if n == 0 { i18n::t("tape_reopen_none").to_string() } else { i18n::tf("tape_reopened", n) };
                self.show_caption(i18n::t("tape_title"), &text, false, 3.0);
                if n > 0 {
                    self.close_tape();
                }
            }
            Act::Note => {
                let tp = &self.island.tape;
                let near = tp.index.between(head - tape::AROUND, head + tape::AROUND);
                let when = format!("{} {}", day_label(head, now), tape::hm(head));
                let words = [i18n::t("tape_w_focus"), i18n::t("tape_w_ws"), i18n::t("tape_w_agent"), i18n::t("tape_w_notice"), i18n::t("tape_w_file")];
                let note = tape::moment_note(&near, &tp.extra, head, &when, words);
                crate::tileapps::copy(&note);
                self.show_caption(i18n::t("tape_title"), i18n::t("tape_copied"), false, 2.5);
            }
            Act::Ask => {
                let tp = &self.island.tape;
                let (a, b) = tp.sel.unwrap_or((head - 3600, head));
                let entries = tp.index.between(a, b);
                let extra = tape::hist_agent(&crate::onboard::state_dir().join("tile-history"), a, b);
                let lines = tape::digest(&entries, &extra, a, b);
                let day = chrono::DateTime::from_timestamp(a, 0).map(|d| d.with_timezone(&chrono::Local).format("%a %-d %b").to_string()).unwrap_or_default();
                let prompt = format!(
                    "What happened between {} and {} ({day})? Answer from the timeline digest below in a few sentences: what I worked on, what you changed, what came in.\n\n[Timeline digest]\n{}",
                    tape::hm(a),
                    tape::hm(b),
                    crate::fence::block("timeline-digest", &lines)
                );
                self.close_tape();
                self.user_prompt(prompt);
            }
        }
        self.fx(Fx::MenuSelect, None);
    }

    /// A hit of the query again: a file opens, an app's window comes up (or the app starts).
    fn tape_reopen_hit(&mut self) {
        let tp = &self.island.tape;
        let Some(e) = tp.hits.get(tp.hit).map(|h| h.entry.clone()) else { return };
        match e.kind {
            Kind::File if std::path::Path::new(&e.path).exists() => crate::apps::spawn(&format!("xdg-open {}", crate::launcher::quote(&e.path))),
            Kind::File => return self.show_caption(i18n::t("tl_gone"), &e.path, false, 3.0),
            Kind::App => {
                let windows = self.running.windows_of(&e.app);
                match windows.iter().find(|w| w.title == e.title).or(windows.first()) {
                    Some(w) => w.raise(),
                    None => match self.island.launcher.app_for_class(&e.app) {
                        Some(app) => crate::apps::spawn(&app.exec),
                        None => return self.show_caption(i18n::t("tl_no_app"), &e.app, false, 3.0),
                    },
                }
            }
            Kind::Agent | Kind::Notice => return,
        }
        self.close_tape();
        self.fx(Fx::MenuSelect, None);
    }

    /// Keys while the Tape is open (it takes every key).
    pub(crate) fn tape_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut gpui::App) {
        let (shift, ctrl) = (m.shift, m.control);
        let tp = &self.island.tape;
        let (head, step) = (tp.head, tp.span.step());
        let has_query = !tp.query.is_empty();
        match key {
            "escape" if has_query => {
                self.island.tape.query.clear();
                self.island.tape.hits.clear();
            }
            "escape" if self.island.tape.sel.is_some() => {
                self.island.tape.sel = None;
                self.island.tape.anchor = None;
            }
            "escape" => self.close_tape(),
            "enter" if ctrl => self.tape_act(Act::Ask),
            "enter" if has_query => self.tape_reopen_hit(),
            "enter" => self.tape_act(Act::Restore),
            "o" if ctrl => self.tape_act(Act::Reopen),
            "c" if ctrl => self.tape_act(Act::Note),
            // Ctrl+Left / Ctrl+Right move the search's caret by words.
            "left" | "right" if !ctrl => {
                let tp = &mut self.island.tape;
                if shift {
                    tp.anchor.get_or_insert(head);
                } else {
                    tp.anchor = None;
                    tp.sel = None;
                }
                self.tape_head(head + if key == "left" { -step } else { step });
            }
            "pageup" => self.tape_head(head - 86_400),
            "pagedown" => self.tape_head(head + 86_400),
            "home" => {
                let from = self.island.tape.span.from;
                self.tape_head(from);
            }
            "end" => self.tape_head(os_timeline::now()),
            "up" => self.tape_zoom(self.island.tape.zoom.zoom_in()),
            "down" => self.tape_zoom(self.island.tape.zoom.zoom_out()),
            "tab" => self.tape_next_hit(shift),
            _ => {
                if crate::field::key(&mut self.island.tape.query, key, typed, m, cx) == os_ui::keyfield::Keyed::Changed {
                    self.tape_search();
                    self.fx(crate::launcher::key_fx(key), None);
                }
            }
        }
    }

    /// A press, a move or a release on the tape: the playhead (or, with Shift, a range) follows.
    fn tape_pointer(&mut self, x: f32, shift: Option<bool>) {
        let (left, w) = self.island.tape.area.get();
        if w <= 0.0 {
            return;
        }
        let tp = &mut self.island.tape;
        let t = tp.span.t_of((x - left) / w);
        if let Some(shift) = shift {
            tp.drag = true;
            tp.anchor = shift.then_some(t);
            if !shift {
                tp.sel = None;
            }
        }
        self.tape_head(t);
    }

    pub(crate) fn tape_target(&self, vw: f32) -> Option<Target> {
        (self.island.tape.open || self.island.scrub.restoring()).then(|| Target::new((vw - 120.0).min(MAX_W), panel_h(), style::RADIUS_PANEL))
    }

    /// The desktop's `REWIND 11:40` stamp at the top centre while the playhead is in the past.
    pub(crate) fn render_tape_stamp(&self, vw: f32) -> Option<AnyElement> {
        let tp = &self.island.tape;
        let now = os_timeline::now();
        if !tp.open || now - tp.head < NOW_SLACK {
            return None;
        }
        let text = format!("{} {}", i18n::t("tape_rewind"), stamp_label(tp.head, now)).sentence();
        Some(
            div()
                .absolute()
                .top(px(54.0))
                .left_0()
                .w(px(vw))
                .flex()
                .justify_center()
                .child(
                    div()
                        .h(px(26.0))
                        .px(px(12.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(style::RADIUS_KEY))
                        .bg(style::accent())
                        .child(div().size(px(7.0)).bg(style::accent_ink()))
                        .child(div().font_family(style::mono()).text_size(px(12.0)).text_color(style::accent_ink()).child(text)),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn render_tape(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = os_timeline::now();
        let snap_label = self.island.scrub.shown().map(|s| crate::scrub::label_of(&s.label)).filter(|l| !l.is_empty());
        let tp = &self.island.tape;
        let span = tp.span;
        let area_w = tp.area.get().1;
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);

        // Head: the readout, the day or the query, the range, the zoom keys.
        let live = now - tp.head < NOW_SLACK;
        let readout = if live { format!("{} · {}", tape::hm(tp.head), i18n::t("tape_now")) } else { format!("{} · {}", tape::hm(tp.head), ago(now - tp.head)) };
        let mid = if tp.query.is_empty() {
            div().flex_1().min_w_0().flex().items_center().gap(px(14.0)).child(mono(11.0, style::muted(), day_label(tp.head, now).sentence())).when_some(tp.sel, |d, (a, b)| {
                d.child(mono(11.0, style::text(), format!("{} {}–{}", i18n::t("tape_range"), tape::hm(a), tape::hm(b)).sentence()))
            })
            .when_some(snap_label, |d, l| d.child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::faint()).child(l)))
        } else {
            let found = if tp.hits.is_empty() { i18n::t("launcher_no_match").sentence() } else { format!("{}/{}", tp.hit + 1, tp.hits.len()) };
            let what = tp.hits.get(tp.hit).map(|h| h.entry.title.clone()).unwrap_or_default();
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(icon(Icon::Search, 12.0, style::faint()))
                .child(div().flex_none().child(crate::field::view(&tp.query, style::sans(), 14.0, style::text(), Some(div().flex_none().w(px(2.0)).h(px(15.0)).bg(style::text()).into_any_element()))))
                .child(mono(10.0, style::faint(), found))
                .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::muted()).child(what))
        };
        let mut zooms = div().flex_none().flex().gap(px(2.0));
        for (i, z) in Zoom::ALL.into_iter().enumerate() {
            let on = tp.zoom == z;
            let label = match z {
                Zoom::Work => "tape_zoom_work",
                Zoom::Day => "tape_zoom_day",
                Zoom::Week => "tape_zoom_week",
            };
            zooms = zooms.child(
                div()
                    .id(("tape-zoom", i))
                    .h(px(20.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(style::RADIUS_KEY_SMALL))
                    .cursor_pointer()
                    .when(on, |d| d.bg(style::text()))
                    .when(!on, |d| d.bg(style::key()).hover(|h| h.bg(style::key_hover())))
                    .child(mono(9.0, if on { style::tile() } else { style::muted() }, i18n::t(label).to_string()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.tape_zoom(z);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        let head = div()
            .h(px(HEAD_H))
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(div().w(px(LABEL_W - 14.0)).flex().items_center().child(icon(Icon::Clock, 13.0, style::faint())))
            .child(div().flex_none().size(px(8.0)).bg(style::accent()))
            .child(mono(14.0, style::text(), readout.sentence()))
            .child(mid)
            .when(tp.paused, |d| d.child(mono(10.0, style::faint(), i18n::t("tl_paused").to_string())))
            .child(mono(9.0, style::faint(), i18n::t("tape_keys").to_string()))
            .child(zooms);

        // The ruler: ticks, hour or day labels, now.
        let mut ruler = div().relative().h(px(RULER_H)).w_full();
        let ticks = span.ticks();
        for tk in &ticks {
            let h = if tk.major { 8.0 } else { 4.0 };
            ruler = ruler.child(div().absolute().bottom_0().left(relative(tk.x)).w(px(1.0)).h(px(h)).bg(if tk.major { style::muted() } else { style::faint() }));
            if tk.major && tk.x < 0.985 {
                let text = if tk.day {
                    use chrono::Datelike;
                    chrono::DateTime::from_timestamp(tk.t, 0)
                        .map(|d| d.with_timezone(&chrono::Local))
                        .map(|d| format!("{} {}", i18n::weekdays_short()[d.weekday().num_days_from_monday() as usize], d.day()))
                        .unwrap_or_default()
                } else {
                    format!("{:02}:00", tk.hour)
                };
                ruler = ruler.child(div().absolute().top(px(2.0)).left(relative(tk.x)).ml(px(3.0)).child(mono(9.0, style::faint(), text)));
            }
        }
        if span.contains(now) {
            ruler = ruler.child(div().absolute().top(px(2.0)).bottom_0().left(relative(span.x_of(now))).w(px(1.0)).bg(style::text()));
        }
        for (i, h) in tp.hits.iter().enumerate().filter(|(_, h)| span.contains(h.entry.t)) {
            let on = i == tp.hit;
            ruler = ruler.child(div().absolute().bottom(px(9.0)).left(relative(span.x_of(h.entry.t))).ml(px(-2.0)).size(px(5.0)).rounded_full().bg(if on { style::text() } else { style::faint() }));
        }

        let col_x = |c: usize| c as f32 / COLS as f32;
        let px_of = |cols: usize| cols as f32 / COLS as f32 * area_w;
        let track = |h: f32| div().relative().w_full().h(px(h)).flex_none();
        // APPS: solid blocks, named where they have room.
        let mut apps = track(TRACK_H[0]);
        for r in &tp.tracks.apps {
            let w = px_of(r.b - r.a);
            let name = tape::app_name(&r.key);
            apps = apps.child(
                div()
                    .absolute()
                    .top(px(4.0))
                    .bottom(px(4.0))
                    .left(relative(col_x(r.a)))
                    .w(relative(col_x(r.b - r.a)))
                    .bg(app_shade(&r.key))
                    .overflow_hidden()
                    .when(w > 44.0, |d| d.pl(px(4.0)).flex().items_center().child(mono(9.0, style::bg(), name.sentence()))),
            );
        }
        // AGENT: blue diamonds, a count when there are several.
        let mut agent = track(TRACK_H[1]);
        for m in &tp.tracks.agent {
            agent = agent.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(col_x(m.col)))
                    .ml(px(-5.0))
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::agent()).child("◆"))
                    .when(m.n > 1, |d| d.child(mono(8.0, style::agent(), m.n.to_string()))),
            );
        }
        // INBOX: grey dots, red for what arrived while no window had the focus.
        let mut inbox = track(TRACK_H[2]);
        for m in &tp.tracks.inbox {
            let d = if m.n > 1 { 7.0 } else { 5.0 };
            inbox = inbox.child(div().absolute().top(px((TRACK_H[2] - d) / 2.0)).left(relative(col_x(m.col))).ml(px(-d / 2.0)).size(px(d)).rounded_full().bg(if m.alert { style::red() } else { style::faint() }));
        }
        // DESK: a layout thumbnail per change where there is room, a tick where there is not.
        let mut desk = track(TRACK_H[3]);
        let mut last_px = f32::MIN;
        let list = self.island.scrub.snaps();
        let shown = self.island.scrub.shown().map(|s| s.name.clone());
        for m in &tp.tracks.desk {
            let snap = m.title.parse::<usize>().ok().and_then(|i| list.get(i));
            let x = col_x(m.col);
            let at_px = x * area_w;
            let cells = snap.and_then(|s| tp.thumbs.get(&s.name));
            let on = snap.is_some_and(|s| Some(&s.name) == shown.as_ref());
            match cells {
                Some(cells) if at_px - last_px >= THUMB.0 + 4.0 && tp.zoom != Zoom::Week => {
                    last_px = at_px;
                    let rows = cells.iter().map(|c| c.1 + c.3).max().unwrap_or(1).max(3) as f32;
                    let (cw, rh) = ((THUMB.0 - 4.0) / os_bento::COLS as f32, (THUMB.1 - 4.0) / rows);
                    let mut thumb = div()
                        .absolute()
                        .top(px((TRACK_H[3] - THUMB.1) / 2.0))
                        .left(relative(x))
                        .w(px(THUMB.0))
                        .h(px(THUMB.1))
                        .rounded(px(2.0))
                        .border_1()
                        .border_color(if on { style::accent() } else { style::edge() })
                        .bg(style::key());
                    for &(c, r, w, h) in cells {
                        thumb = thumb.child(
                            div()
                                .absolute()
                                .left(px(1.0 + c as f32 * cw))
                                .top(px(1.0 + r as f32 * rh))
                                .w(px((w as f32 * cw - 1.0).max(1.0)))
                                .h(px((h as f32 * rh - 1.0).max(1.0)))
                                .bg(if on { style::text() } else { style::faint() }),
                        );
                    }
                    desk = desk.child(thumb);
                }
                _ => {
                    desk = desk.child(div().absolute().top(px(10.0)).bottom(px(10.0)).left(relative(x)).w(px(2.0)).bg(if on { style::accent() } else { style::faint() }));
                }
            }
        }
        // FOCUS: the workspace's hue.
        let mut focus = track(TRACK_H[4]);
        for r in &tp.tracks.focus {
            let fill = self.ws.hue_of(Some(r.key)).map(|p| p.fill()).unwrap_or_else(|| style::blend(style::tile(), style::text(), 0.25));
            focus = focus.child(div().absolute().top(px(3.0)).bottom(px(3.0)).left(relative(col_x(r.a))).w(relative(col_x(r.b - r.a))).bg(fill));
        }

        let seam = || div().h(px(SEAM)).w_full().bg(style::edge());
        let empty = tp.tracks.is_empty();
        let mut lanes = div().relative().flex_1().min_w_0().flex().flex_col().child(ruler);
        for t in [apps, agent, inbox, desk, focus] {
            lanes = lanes.child(seam()).child(t);
        }
        // The range and the playhead over every track.
        let h_all = RULER_H + TRACK_H.iter().sum::<f32>() + SEAM * TRACK_H.len() as f32;
        if let Some((a, b)) = tp.sel {
            let (xa, xb) = (span.x_of(a), span.x_of(b));
            lanes = lanes.child(
                div().absolute().top(px(RULER_H)).h(px(h_all - RULER_H)).left(relative(xa)).w(relative((xb - xa).max(0.0))).bg(style::ink_alpha(0.07)).border_l_1().border_r_1().border_color(style::muted()),
            );
        }
        if empty {
            lanes = lanes.child(
                div().absolute().top(px(RULER_H)).left_0().right_0().h(px(h_all - RULER_H)).flex().items_center().justify_center().child(mono(10.0, style::faint(), i18n::t("tape_empty").sentence())),
            );
        }
        if span.contains(tp.head) || tp.head == span.to {
            let x = span.x_of(tp.head);
            lanes = lanes
                .child(div().absolute().top_0().h(px(h_all)).left(relative(x)).ml(px(-1.0)).w(px(2.0)).bg(style::accent()))
                .child(div().absolute().top_0().left(relative(x)).ml(px(-4.0)).w(px(9.0)).h(px(7.0)).bg(style::accent()));
        }
        let measured = tp.area.clone();
        let lanes = lanes
            .child(canvas(move |b, _, _| measured.set((f32::from(b.origin.x), f32::from(b.size.width))), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .id("tape-lanes")
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _w, cx| {
                    this.tape_pointer(f32::from(e.position.x), Some(e.modifiers.shift));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                if !this.island.tape.drag {
                    return;
                }
                if e.pressed_button == Some(MouseButton::Left) {
                    this.tape_pointer(f32::from(e.position.x), None);
                    cx.notify();
                } else {
                    this.island.tape.drag = false;
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseUpEvent, _w, cx| {
                    let tp = &mut this.island.tape;
                    tp.drag = false;
                    tp.anchor = None;
                    if tp.sel.is_some_and(|(a, b)| b - a < 60) {
                        tp.sel = None;
                    }
                    cx.notify();
                }),
            );

        // Track names.
        let mut labels = div().w(px(LABEL_W)).flex_none().flex().flex_col().child(div().h(px(RULER_H)));
        for (i, key) in ["tape_apps", "tape_agent", "tape_inbox", "tape_desk", "tape_focus"].into_iter().enumerate() {
            let ink = if i == 1 { style::agent() } else { style::faint() };
            labels = labels.child(div().h(px(SEAM))).child(div().h(px(TRACK_H[i])).flex().items_center().child(mono(9.0, ink, i18n::t(key).to_string())));
        }

        // Icon keys: restore, reopen, note, ask.
        let restorable = self.island.scrub.shown().is_some();
        let busy = self.island.scrub.restoring();
        let has_sel = tp.sel.is_some();
        let mut keys = div().w(px(KEYS_W)).flex_none().flex().flex_wrap().gap(px(6.0)).pt(px(RULER_H + 2.0)).content_start();
        for (i, (act, glyph, tip, on)) in [
            (Act::Restore, Icon::Undo, "tape_restore", restorable && !busy),
            (Act::Reopen, Icon::AppWindow, "tape_reopen", true),
            (Act::Note, Icon::Copy, "tape_note", true),
            (Act::Ask, Icon::Sparkles, "tape_ask", true),
        ]
        .into_iter()
        .enumerate()
        {
            let lit = matches!(act, Act::Restore) && on;
            let agent_lit = matches!(act, Act::Ask) && has_sel;
            let ink = if !on {
                style::dot_off()
            } else if lit {
                style::accent_ink()
            } else if agent_lit {
                style::bg()
            } else {
                style::text()
            };
            keys = keys.child(
                div()
                    .id(("tape-key", i))
                    .size(px(KEY))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .rounded(px(style::RADIUS_KEY))
                    .border_1()
                    .when(lit, |d| d.bg(style::accent()).border_color(style::accent()))
                    .when(agent_lit, |d| d.bg(style::agent()).border_color(style::agent()))
                    .when(!lit && !agent_lit, |d| d.bg(style::key()).border_color(style::edge()))
                    .when(on, |d| d.cursor_pointer().hover(|h| h.border_color(style::edge_lit())))
                    .child(icon(glyph, 14.0, ink))
                    .child(mono(7.5, ink, i18n::t(tip).to_string()))
                    .when(on, |d| {
                        d.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.tape_act(act);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                    }),
            );
        }
        if busy {
            keys = keys.child(mono(8.0, style::muted(), i18n::t("scrub_restoring").to_string()));
        }

        let body = div().flex().gap(px(12.0)).child(labels).child(lanes).child(keys);
        div().size_full().p(px(PAD)).flex().flex_col().gap(px(4.0)).child(head).child(body).into_any_element()
    }
}
