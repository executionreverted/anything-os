//! The clock's dropdown: the month as a grid of dot digits (today lit, weekends dim, a dot under days
//! that hold something) and the picked day's agenda below it: events from the user's calendars and the
//! notes the agent pinned to that day (os-mcp `day_note`). ASK ABOUT THIS DAY opens the composer with the
//! date.
//!
//! Sources, all optional, read off the UI thread only when the dropdown opens or turns to another
//! month (nothing polls, nothing draws at rest): every calendar os-calendar reads (the synced CalDAV
//! accounts and the read-only ones: `~/.local/share/os/calendar.ics`, khal's vdirs, calcurse, the .ics
//! URL), and the day notes, `~/.local/state/os/day-notes.json` (`{"2026-12-04": [{"text", "at"}]}`).
//! The .ics URL in settings.json (`"calendar_url"`, https, http or webcal) is fetched here, at most every
//! 15 minutes, into `~/.cache/os/calendar.ics`: the shell's only calendar network use, only when set.
//!
//! Writing: the plus key adds an event to the default synced calendar (Settings > Calendar picks it) on
//! the picked day from one line, "Dentist 14:30 1h" (a title, then a time and a length if it has them;
//! without a time it is all day). A synced event that does not repeat can be changed (the same line) or
//! deleted (pressed twice); read-only calendars stay read-only. Each write asks for a sync.
use super::panels::{nothing, Rows, HEAD, KEYS, LABEL_H, ROW, SEP};
use super::ui::{button_row, dim, glyph, icon_key_tip, key, label, line, rule, value, SPARKLE};
use super::Hub;
use crate::i18n::{lang, Lang};
use crate::style;
use crate::topbar::{short, Bar, Module};
use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, Utc, Weekday};
use gpui::{canvas, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Context, MouseButton};
use os_ui::icons::{icon, Icon};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const PANEL_W: f32 = 364.0;
const CELL_H: f32 = 34.0;
const WEEKDAYS_H: f32 = 20.0;
const WEEK_COL: f32 = 26.0;
/// Agenda rows shown at most (then "+N MORE").
const MAX_AGENDA: usize = 6;
/// The URL calendar is fetched again after this long.
const URL_FRESH: Duration = Duration::from_secs(15 * 60);
const URL_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// The length a timed event gets when the line names none.
const DEFAULT_MINUTES: i64 = 60;

fn s(key: &str) -> &'static str {
    let (en, tr) = match key {
        "ask" => ("Ask about this day", "Bu günü sor"),
        "today" => ("Today", "Bugün"),
        "empty" => ("Nothing on this day", "Bu gün boş"),
        "no_source" => ("Connect a calendar", "Takvim bağla"),
        "all_day" => ("All day", "Tüm gün"),
        "more" => ("+{} more", "+{} daha"),
        "week" => ("Wk", "Hf"),
        "add" => ("Add an event", "Etkinlik ekle"),
        "save" => ("Save", "Kaydet"),
        "cancel" => ("Cancel", "Vazgeç"),
        "edit" => ("Change", "Değiştir"),
        "delete" => ("Delete", "Sil"),
        "again" => ("Press again", "Tekrar bas"),
        "placeholder" => ("Dentist 14:30 1h", "Dişçi 14:30 1sa"),
        "goes_to" => ("Title, time, length · goes to {}", "Başlık, saat, süre · {} takvimine"),
        "changes_in" => ("Title, time, length · in {}", "Başlık, saat, süre · {} takviminde"),
        "added" => ("Added to {}", "{} takvimine eklendi"),
        "changed" => ("Changed in {}", "{} takviminde değişti"),
        "deleted" => ("Deleted from {}", "{} takviminden silindi"),
        "no_title" => ("Type a title", "Bir başlık yaz"),
        _ => ("?", "?"),
    };
    if lang() == Lang::Tr {
        tr
    } else {
        en
    }
}

/// The add field's example line.
pub(crate) fn placeholder() -> &'static str {
    s("placeholder")
}

pub(crate) fn month_name(m0: usize) -> &'static str {
    const EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    const TR: [&str; 12] = ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"];
    if lang() == Lang::Tr {
        TR[m0]
    } else {
        EN[m0]
    }
}

pub(crate) fn weekday_name(d: Weekday) -> &'static str {
    const EN: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
    const TR: [&str; 7] = ["Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi", "Pazar"];
    let i = d.num_days_from_monday() as usize;
    if lang() == Lang::Tr {
        TR[i]
    } else {
        EN[i]
    }
}

/// Turkish weeks start on Monday (with ISO week numbers), English ones on Sunday.
fn monday_first() -> bool {
    lang() == Lang::Tr
}

// ----- data ---------------------------------------------------------------------------------------

pub use os_calendar::Event;

/// What the dropdown shows for the days it asked for.
#[derive(Clone, Default)]
pub struct Agenda {
    /// The days read (first, last); None before the first read.
    pub range: Option<(NaiveDate, NaiveDate)>,
    /// Sorted by day and time.
    pub events: Arc<Vec<Event>>,
    pub notes: Arc<BTreeMap<NaiveDate, Vec<String>>>,
    /// Some calendar source exists (else an empty day says none is connected).
    pub connected: bool,
    /// The synced calendar new events go to (its name); None: nothing can be added.
    pub target: Option<String>,
    /// The synced calendars' names by id ("account/calendar").
    pub names: Arc<BTreeMap<String, String>>,
}

impl Agenda {
    fn events_on(&self, d: NaiveDate) -> &[Event] {
        let a = self.events.partition_point(|e| e.day < d);
        let b = self.events.partition_point(|e| e.day <= d);
        &self.events[a..b]
    }

    fn notes_on(&self, d: NaiveDate) -> &[String] {
        self.notes.get(&d).map_or(&[], Vec::as_slice)
    }

    fn marked(&self, d: NaiveDate) -> bool {
        !self.events_on(d).is_empty() || !self.notes_on(d).is_empty()
    }

    /// Agenda rows `d` takes: its notes and events (at most MAX_AGENDA, the last one "+N MORE"), or the
    /// one "nothing on this day" row.
    fn rows_on(&self, d: NaiveDate) -> usize {
        (self.events_on(d).len() + self.notes_on(d).len()).clamp(1, MAX_AGENDA)
    }

    /// The most rows any of the `days` days from `start` takes: the agenda area is this tall for every
    /// picked day, so moving the pick never changes the panel's height.
    fn rows_reserved(&self, start: NaiveDate, days: u64) -> usize {
        (0..days).map(|i| self.rows_on(start + Days::new(i))).max().unwrap_or(1)
    }
}

/// The newest read; an older one that finishes late is dropped.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Reads every source for `from..=to` on its own thread and hands the result to the bar; then, when a
/// configured URL calendar is stale, fetches it and hands over a second read.
pub fn load(hub: &Hub, from: NaiveDate, to: NaiveDate) {
    let hub = hub.clone();
    let gen = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        let home = crate::home_dir();
        let publish = |hub: &Hub| {
            let agenda = read(&home, from, to);
            hub.update(|s| {
                if GENERATION.load(Ordering::SeqCst) != gen {
                    return false;
                }
                s.calendar = agenda;
                true
            });
        };
        publish(&hub);
        if let Some(url) = calendar_url() {
            if url_stale(&home, &url) && fetch_url(&home, &url).is_ok() {
                publish(&hub);
            }
        }
    });
}

/// Every source for `from..=to`, read now (off the UI thread: the bar's dropdown and the ambient face).
pub(crate) fn read(home: &Path, from: NaiveDate, to: NaiveDate) -> Agenda {
    let r = os_calendar::sources::read(home, from, to);
    let p = os_calendar::Paths::new(home);
    let target = os_calendar::vdir::default_calendar(&p).map(|c| c.name);
    let names = os_calendar::vdir::calendars(&p).into_iter().map(|c| (c.id, c.name)).collect();
    Agenda { range: Some((from, to)), events: Arc::new(r.events), notes: Arc::new(day_notes(home, from, to)), connected: r.connected, target, names: Arc::new(names) }
}

/// The day notes of `from..=to`.
fn day_notes(home: &Path, from: NaiveDate, to: NaiveDate) -> BTreeMap<NaiveDate, Vec<String>> {
    let path = home.join(".local/state/os/day-notes.json");
    let Some(Value::Object(map)) = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()) else { return BTreeMap::new() };
    map.iter()
        .filter_map(|(k, v)| {
            let d = NaiveDate::parse_from_str(k, "%Y-%m-%d").ok().filter(|d| (from..=to).contains(d))?;
            let texts: Vec<String> = v.as_array()?.iter().filter_map(|n| n["text"].as_str()).map(str::to_string).filter(|t| !t.is_empty()).collect();
            (!texts.is_empty()).then_some((d, texts))
        })
        .collect()
}

// ----- the URL calendar ---------------------------------------------------------------------------

fn calendar_url() -> Option<String> {
    let path = crate::home_dir().join(".config/os/settings.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    normalize_url(v["calendar_url"].as_str()?)
}

/// https and http as they are, webcal as https; anything else is not a calendar URL.
fn normalize_url(url: &str) -> Option<String> {
    let url = url.trim();
    if let Some(rest) = url.strip_prefix("webcal://") {
        return Some(format!("https://{rest}"));
    }
    (url.starts_with("https://") || url.starts_with("http://")).then(|| url.to_string())
}

fn url_cache(home: &Path) -> PathBuf {
    os_calendar::sources::url_cache(home)
}

/// The cache is missing, older than URL_FRESH, or from another URL (its sidecar names the URL).
fn url_stale(home: &Path, url: &str) -> bool {
    let cache = url_cache(home);
    let same = std::fs::read_to_string(cache.with_extension("url")).is_ok_and(|u| u == url);
    let age = std::fs::metadata(&cache).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    !same || age.map_or(true, |a| a > URL_FRESH)
}

fn fetch_url(home: &Path, url: &str) -> Result<(), String> {
    use std::io::Read;
    let resp = ureq::get(url).timeout(Duration::from_secs(15)).call().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    resp.into_reader().take(URL_MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > URL_MAX_BYTES || !String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).contains("BEGIN:VCALENDAR") {
        return Err("not a calendar".into());
    }
    let cache = url_cache(home);
    if let Some(dir) = cache.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Same bytes as the cache: only its time moves forward (that is its freshness), no data is written.
    if crate::statefile::write_if_changed(&cache, &bytes).map_err(|e| e.to_string())? {
        log::debug!("[calendar] cache updated");
    } else if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&cache) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    crate::statefile::write_if_changed(&cache.with_extension("url"), url.as_bytes()).map(|_| ()).map_err(|e| e.to_string())
}

// ----- writing ------------------------------------------------------------------------------------

/// What one line of the add field asks for: "Dentist 14:30 1h", "14:30 Dentist", "Trip" (all day).
#[derive(Debug, PartialEq)]
pub(crate) struct Quick {
    pub title: String,
    pub time: Option<NaiveTime>,
    pub minutes: Option<i64>,
}

/// "14:30", "9:05", "14.30", "9am", "2pm" (a word that is only a time).
fn quick_time(w: &str) -> Option<NaiveTime> {
    let w = w.to_ascii_lowercase();
    if let Some((h, m)) = w.split_once([':', '.']) {
        if h.len() <= 2 && m.len() == 2 && h.chars().chain(m.chars()).all(|c| c.is_ascii_digit()) {
            return NaiveTime::from_hms_opt(h.parse().ok()?, m.parse().ok()?, 0);
        }
        return None;
    }
    let (n, pm) = match (w.strip_suffix("am"), w.strip_suffix("pm")) {
        (Some(n), _) => (n, false),
        (_, Some(n)) => (n, true),
        _ => return None,
    };
    let h: u32 = n.parse().ok().filter(|h| (1..=12).contains(h))?;
    NaiveTime::from_hms_opt(h % 12 + if pm { 12 } else { 0 }, 0, 0)
}

/// "45m", "90min", "1h", "2h30", "1h30m", "20dk", "1sa" (saat): a length in minutes.
fn quick_minutes(w: &str) -> Option<i64> {
    let w = w.to_lowercase();
    let num = |s: &str| -> Option<i64> { s.parse::<i64>().ok().filter(|n| *n > 0 && *n <= 24 * 60) };
    for unit in ["min", "dk", "m"] {
        if let Some(n) = w.strip_suffix(unit) {
            return num(n);
        }
    }
    for unit in ["sa", "h"] {
        if let Some(n) = w.strip_suffix(unit) {
            return num(n).map(|h| h * 60);
        }
    }
    let (h, m) = w.split_once('h')?;
    let m = m.strip_suffix('m').unwrap_or(m);
    Some(num(h)? * 60 + m.parse::<i64>().ok().filter(|m| *m < 60)?).filter(|t| *t <= 24 * 60)
}

/// Reads the add field: the first word that is a time and the first that is a length; the rest is the title.
pub(crate) fn parse_quick(text: &str) -> Result<Quick, &'static str> {
    let mut q = Quick { title: String::new(), time: None, minutes: None };
    let mut words = Vec::new();
    for w in text.split_whitespace() {
        if q.time.is_none() {
            if let Some(t) = quick_time(w) {
                q.time = Some(t);
                continue;
            }
        }
        if q.minutes.is_none() {
            if let Some(m) = quick_minutes(w) {
                q.minutes = Some(m);
                continue;
            }
        }
        words.push(w);
    }
    q.title = words.join(" ");
    if q.title.is_empty() {
        return Err(s("no_title"));
    }
    Ok(q)
}

/// The line that describes an event (the edit field's first text): "14:30 Dentist 1h".
pub(crate) fn quick_text(e: &Event) -> String {
    let Some(t) = e.time else { return e.title.clone() };
    let mins = e.end.map(|end| (end - e.start()).num_minutes()).filter(|m| *m > 0 && *m != DEFAULT_MINUTES);
    let len = match mins {
        Some(m) if m % 60 == 0 => format!(" {}h", m / 60),
        Some(m) if m > 60 => format!(" {}h{:02}", m / 60, m % 60),
        Some(m) => format!(" {m}m"),
        None => String::new(),
    };
    format!("{} {}{len}", t.format("%H:%M"), e.title)
}

/// Adds the event the line describes on `day` to the default synced calendar, or changes `editing` to it.
/// Returns what to say (the calendar's name in it).
pub(crate) fn save_quick(home: &Path, day: NaiveDate, text: &str, editing: Option<&Event>, now_utc: NaiveDateTime) -> Result<String, String> {
    use os_calendar::ics::{Changes, NewEvent, Time};
    let q = parse_quick(text)?;
    let p = os_calendar::Paths::new(home);
    let (start, end) = match q.time {
        Some(t) => {
            let at = day.and_time(t);
            let end = at + chrono::Duration::minutes(q.minutes.unwrap_or(DEFAULT_MINUTES));
            (Time::local(at).ok_or("that time does not exist on that day (a clock change)")?, Time::local(end))
        }
        None => (Time::Day(day), None),
    };
    match editing.and_then(|e| e.origin.as_ref()) {
        Some(o) => {
            let changes = Changes { title: Some(q.title), start: Some(start), end: Some(end.unwrap_or_else(|| Time::Day(day.succ_opt().unwrap_or(day)))), ..Default::default() };
            let (cal, _) = os_calendar::vdir::edit(&p, &o.uid, &changes, now_utc)?;
            Ok(s("changed").replacen("{}", &cal.name, 1))
        }
        None => {
            let ev = NewEvent { title: q.title, start, end, place: String::new(), notes: String::new() };
            let (cal, _) = os_calendar::vdir::add(&p, None, &ev, now_utc)?;
            Ok(s("added").replacen("{}", &cal.name, 1))
        }
    }
}

/// Deletes a synced event (a read-only one cannot be).
pub(crate) fn delete_event(home: &Path, e: &Event) -> Result<String, String> {
    let o = e.origin.as_ref().ok_or("this calendar is read-only")?;
    let (cal, _) = os_calendar::vdir::delete(&os_calendar::Paths::new(home), &o.uid)?;
    Ok(s("deleted").replacen("{}", &cal.name, 1))
}

/// A synced event the dropdown may change or delete: one that does not repeat (a series is changed in
/// a calendar app, or by the agent).
fn writable(e: &Event) -> bool {
    e.origin.as_ref().is_some_and(|o| !o.recurring)
}

// ----- the dropdown -------------------------------------------------------------------------------

/// What the dropdown shows: the month and the picked day. Reset each time it opens.
#[derive(Default)]
pub(crate) struct Cal {
    /// (year, month 1–12); None: the current month.
    month: Option<(i32, u32)>,
    /// None: today.
    day: Option<NaiveDate>,
    /// The days last asked for (read once per opening and month).
    asked: Option<(NaiveDate, NaiveDate)>,
    /// The add field is open, for a new event (None) or to change this one.
    pub(crate) form: Option<Option<Event>>,
    /// The synced event whose keys show (its uid), and whether its delete key was pressed once.
    selected: Option<String>,
    armed: bool,
    /// What the last write said.
    msg: Option<Result<String, String>>,
    /// The add field takes the keyboard at the next frame.
    pub(crate) focus_input: bool,
}

/// 3×5 digits, bit 2 is the left column.
const MICRO: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b011, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];
const DOT: f32 = 2.0;
const STEP: f32 = 3.0;

/// Columns of the micro digits of `n` (a blank column between digits): 3 or 7.
fn micro_cols(n: u32) -> Vec<[bool; 5]> {
    let mut cols = Vec::new();
    for (i, ch) in n.to_string().chars().enumerate() {
        if i > 0 {
            cols.push([false; 5]);
        }
        let g = MICRO[ch.to_digit(10).unwrap_or(0) as usize];
        for c in 0..3 {
            cols.push(std::array::from_fn(|r| g[r] & (1 << (2 - c)) != 0));
        }
    }
    cols
}

/// A day number in micro dot digits, in one canvas.
fn micro(n: u32, ink: gpui::Rgba) -> impl IntoElement {
    let cols = micro_cols(n);
    let w = DOT + (cols.len() as f32 - 1.0) * STEP;
    canvas(
        |_, _, _| {},
        move |b: Bounds<gpui::Pixels>, _, window, _| {
            let s = window.scale_factor();
            let snap = |v: gpui::Pixels| px((f32::from(v) * s).round() / s);
            let (x0, y0) = (snap(b.origin.x), snap(b.origin.y));
            for (c, col) in cols.iter().enumerate() {
                for (r, lit) in col.iter().enumerate() {
                    if *lit {
                        let o = point(x0 + px(c as f32 * STEP), y0 + px(r as f32 * STEP));
                        window.paint_quad(fill(Bounds::new(o, size(px(DOT), px(DOT))), ink).corner_radii(px(DOT / 2.0)));
                    }
                }
            }
        },
    )
    .flex_none()
    .w(px(w))
    .h(px(DOT + 4.0 * STEP))
}

/// "[Friday 2026-12-04] ": the composer's prefill for a day.
fn ask_prefill(d: NaiveDate) -> String {
    format!("[{} {}] ", weekday_name(d.weekday()), d.format("%Y-%m-%d"))
}

/// The first day of the 6-week grid that shows the month of `first`.
fn grid_start(first: NaiveDate, monday: bool) -> NaiveDate {
    let lead = if monday { first.weekday().num_days_from_monday() } else { first.weekday().num_days_from_sunday() };
    first - Days::new(lead as u64)
}

impl Bar {
    /// The clock and the date in the strip: the calendar's module.
    pub(crate) fn calendar_key(&self, clock: String, date: String, cx: &mut Context<Self>) -> AnyElement {
        let time = div().font_family(style::mono()).text_size(px(15.0)).text_color(style::text()).child(clock).into_any_element();
        // The module's padding sits left of the strip's edge, so the clock keeps its place.
        div().ml(px(-9.0)).child(self.module(Module::Calendar, time, Some((date, style::muted())), cx)).into_any_element()
    }

    /// The dropdown was opened: back to this month and today, read again.
    pub(crate) fn calendar_opened(&mut self) {
        self.cal = Cal::default();
    }

    /// Opens the composer with the day and closes the dropdown.
    fn ask_about(&mut self, d: NaiveDate, cx: &mut Context<Self>) {
        let prefill = ask_prefill(d);
        self.shell.update(cx, |shell, cx| {
            shell.open_input();
            shell.with_input(cx, move |input, window, cx| input.set_text(prefill, window, cx));
            cx.notify();
        });
        self.close(cx);
    }

    /// The open dropdown's keys: arrows move the picked day, Page Up/Down the month, Home goes to
    /// today, Enter asks about the day. False for any other key.
    pub(crate) fn calendar_key_down(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        // The add field has the keyboard: its keys are its own.
        if self.cal.form.is_some() {
            return false;
        }
        let today = Local::now().date_naive();
        let picked = self.cal.day.unwrap_or(today);
        let day = match key {
            "left" => picked.pred_opt(),
            "right" => picked.succ_opt(),
            "up" => picked.checked_sub_days(Days::new(7)),
            "down" => picked.checked_add_days(Days::new(7)),
            "pageup" => picked.checked_sub_months(Months::new(1)),
            "pagedown" => picked.checked_add_months(Months::new(1)),
            "home" => Some(today),
            "enter" => {
                self.ask_about(picked, cx);
                return true;
            }
            _ => return false,
        };
        if let Some(d) = day {
            self.cal.day = Some(d);
            self.cal.month = Some((d.year(), d.month()));
            cx.notify();
        }
        true
    }

    /// Opens the add field: empty for a new event, or with the line of the event to change.
    fn cal_open_form(&mut self, editing: Option<Event>, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let text = editing.as_ref().map(quick_text).unwrap_or_default();
        self.cal_input.update(cx, |i, cx| i.set_text(text, window, cx));
        self.cal.form = Some(editing);
        self.cal.armed = false;
        self.cal.msg = None;
        self.cal.focus_input = true;
        cx.notify();
    }

    /// Esc in the dropdown: closes the add field first. False when it was not open.
    pub(crate) fn calendar_escape(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> bool {
        if self.cal.form.take().is_none() {
            return false;
        }
        self.cal_input.update(cx, |i, cx| i.clear(window, cx));
        cx.notify();
        true
    }

    /// The add field's line was entered: the event is added (or changed), the month read again and a
    /// sync asked for.
    pub(crate) fn calendar_submit(&mut self, text: &str, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(editing) = self.cal.form.clone() else { return };
        let day = editing.as_ref().map_or_else(|| self.cal.day.unwrap_or_else(|| Local::now().date_naive()), |e| e.day);
        let home = crate::home_dir();
        let result = save_quick(&home, day, text, editing.as_ref(), Utc::now().naive_utc());
        if result.is_ok() {
            self.cal.form = None;
            self.cal.selected = None;
            self.cal_input.update(cx, |i, cx| i.clear(window, cx));
            self.calendar_written(&home);
        }
        self.cal.msg = Some(result);
        cx.notify();
    }

    /// The delete key of the selected event: the first press arms it, the second deletes.
    fn calendar_delete(&mut self, e: &Event, cx: &mut Context<Self>) {
        if !self.cal.armed {
            self.cal.armed = true;
            cx.notify();
            return;
        }
        let home = crate::home_dir();
        let result = delete_event(&home, e);
        if result.is_ok() {
            self.cal.selected = None;
            self.calendar_written(&home);
        }
        self.cal.armed = false;
        self.cal.msg = Some(result);
        cx.notify();
    }

    /// After a write: the month is read again now, and the change goes to the server at the next sync,
    /// asked for now.
    fn calendar_written(&mut self, home: &Path) {
        if let Some((from, to)) = self.cal.asked {
            load(&self.hub, from, to);
        }
        os_calendar::sync::request(&os_calendar::Paths::new(home));
    }

    fn cal_show(&mut self, month: (i32, u32), cx: &mut Context<Self>) {
        let today = Local::now().date_naive();
        self.cal.month = Some(month);
        self.cal.day = Some(if (today.year(), today.month()) == month { today } else { NaiveDate::from_ymd_opt(month.0, month.1, 1).unwrap_or(today) });
        cx.notify();
    }

    pub(super) fn calendar_panel(&mut self, a: &Agenda, cx: &mut Context<Self>) -> Rows {
        let today = Local::now().date_naive();
        let (y, m) = self.cal.month.unwrap_or((today.year(), today.month()));
        let first = NaiveDate::from_ymd_opt(y, m, 1).unwrap_or(today);
        let monday = monday_first();
        let start = grid_start(first, monday);
        let range = (start, start + Days::new(41));
        if self.cal.asked != Some(range) {
            self.cal.asked = Some(range);
            load(&self.hub, range.0, range.1);
        }
        let picked = self.cal.day.unwrap_or(today);
        let prev = first.checked_sub_months(Months::new(1)).unwrap_or(first);
        let next = first.checked_add_months(Months::new(1)).unwrap_or(first);
        let mut r = Rows::new();

        let nav = |id: &'static str, glyph: Icon, to: NaiveDate| {
            div()
                .id(id)
                .size(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(style::RADIUS_KEY_SMALL + 3.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .child(icon(glyph, 12.0, style::text()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.cal_show((to.year(), to.month()), cx);
                }))
        };
        let this_month = (y, m) == (today.year(), today.month());
        let keys = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .when(!this_month, |d| {
                d.child(key("cal-today", s("today"), false).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |bar, _, _, cx| {
                        cx.stop_propagation();
                        bar.cal_show((today.year(), today.month()), cx);
                    }),
                ))
            })
            .child(nav("cal-prev", Icon::ChevronLeft, prev))
            .child(nav("cal-next", Icon::ChevronRight, next));
        r.add(HEAD, line(label(format!("{} {y}", month_name(m as usize - 1)), style::text()), keys));

        // The weekday initials, in the week's order.
        let names = crate::i18n::weekdays_short();
        let order: Vec<usize> = if monday { (0..7).collect() } else { std::iter::once(6).chain(0..6).collect() };
        let heads = order.iter().map(|&i| div().flex_1().flex().justify_center().child(label(names[i], if i >= 5 { style::faint() } else { style::muted() })));
        r.add(
            WEEKDAYS_H,
            div().size_full().px(px(10.0)).flex().items_center().when(monday, |d| d.child(div().w(px(WEEK_COL)).child(label(s("week"), style::faint())))).children(heads),
        );

        for w in 0..6u64 {
            let week_first = start + Days::new(7 * w);
            let cells = (0..7u64).map(|i| self.day_cell(week_first + Days::new(i), m, today, picked, a, cx));
            let row = div()
                .size_full()
                .px(px(10.0))
                .py(px(2.0))
                .flex()
                .gap(px(2.0))
                .when(monday, |d| {
                    let week = week_first.iso_week().week();
                    d.child(div().w(px(WEEK_COL)).h_full().flex().items_center().child(micro(week, style::segment_future())))
                })
                .children(cells);
            r.add(CELL_H, row);
        }

        r.add(SEP, rule());
        let day_label = match lang() {
            Lang::Tr => format!("{} {} {}", picked.day(), month_name(picked.month0() as usize), crate::i18n::Sentence::sentence(weekday_name(picked.weekday()))),
            Lang::En => format!("{} {} {}", weekday_name(picked.weekday()), picked.day(), month_name(picked.month0() as usize)),
        };
        let ask = key("cal-ask", s("ask"), false).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |bar, _, _, cx| {
                cx.stop_propagation();
                bar.ask_about(picked, cx);
            }),
        );
        // Plus: a new event on this day, in the default synced calendar (none connected: no key).
        let add = a.target.is_some().then(|| {
            icon_key_tip("cal-add", Icon::Plus, s("add"), true).on_mouse_down(
                MouseButton::Left,
                cx.listener(|bar, _, window, cx| {
                    cx.stop_propagation();
                    bar.cal_open_form(None, window, cx);
                }),
            )
        });
        r.add(LABEL_H + 8.0, line(label(day_label, style::muted()), div().flex().items_center().gap(px(6.0)).children(add).child(ask)));
        if let Some(editing) = &self.cal.form {
            r.add(KEYS, self.cal_form_row(cx));
            let target = match editing.as_ref().and_then(|e| e.origin.as_ref()) {
                Some(o) => a.names.get(&o.calendar).cloned().unwrap_or_else(|| o.calendar.clone()),
                None => a.target.clone().unwrap_or_default(),
            };
            let hint = if editing.is_some() { s("changes_in") } else { s("goes_to") }.replacen("{}", &target, 1);
            let (text, ink) = match &self.cal.msg {
                Some(Err(e)) => (e.clone(), style::red()),
                _ => (hint, style::faint()),
            };
            r.add(ROW, line(value(short(&text, 56), ink), nothing()));
        } else if let Some(msg) = &self.cal.msg {
            let (text, ink) = match msg {
                Ok(m) => (m.clone(), style::muted()),
                Err(e) => (e.clone(), style::red()),
            };
            r.add(ROW, line(value(short(&text, 56), ink), nothing()));
        }

        let events = a.events_on(picked);
        let notes = a.notes_on(picked);
        let reserved = a.rows_reserved(start, 42);
        let total = events.len() + notes.len();
        if total == 0 {
            if a.connected || a.range.is_none() {
                r.add(ROW, line(value(s("empty"), style::faint()), nothing()));
            } else {
                // No calendar at all: the row is the way to connect one (Settings > Calendar).
                let connect = div().flex().items_center().gap(px(6.0)).child(value(s("no_source"), style::muted())).child(os_ui::icons::icon(os_ui::icons::Icon::ChevronRight, 11.0, style::muted()));
                r.add(
                    ROW,
                    button_row("cal-connect").child(line(value(s("empty"), style::faint()), connect)).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|bar, _e, _w, cx| {
                            crate::apps::spawn("os-settings calendar");
                            bar.close(cx);
                            cx.stop_propagation();
                        }),
                    ),
                );
            }
        }
        let shown = if total > MAX_AGENDA { MAX_AGENDA - 1 } else { total };
        for n in notes.iter().take(shown) {
            let text = div().flex().items_center().gap(px(10.0)).child(glyph(SPARKLE, SPARKLE, style::text(), dim())).child(sans(short(n, 52), style::text()));
            r.add(ROW, line(text, nothing()));
        }
        for (i, e) in events.iter().take(shown.saturating_sub(notes.len())).enumerate() {
            let time = e.time.map_or_else(|| s("all_day").to_string(), |t| t.format("%H:%M").to_string());
            let text = div().flex().items_center().gap(px(10.0)).child(div().flex_none().w(px(52.0)).child(value(time, style::muted()))).child(sans(short(&e.title, 40), style::text()));
            if !writable(e) {
                r.add(ROW, line(text, value(short(&e.place, 16), style::faint())));
                continue;
            }
            // A synced event: a click shows its keys (change, delete) in place of the place.
            let uid = e.origin.as_ref().map(|o| o.uid.clone()).unwrap_or_default();
            let selected = self.cal.selected.as_deref() == Some(uid.as_str());
            let right = if selected { self.cal_event_keys(e, cx) } else { value(short(&e.place, 16), style::faint()).into_any_element() };
            let row = button_row(format!("cal-ev-{i}")).when(selected, |d| d.bg(style::key())).child(line(text, right)).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.cal.selected = if bar.cal.selected.as_deref() == Some(uid.as_str()) { None } else { Some(uid.clone()) };
                    bar.cal.armed = false;
                    cx.notify();
                }),
            );
            r.add(ROW, row);
        }
        if total > shown {
            r.add(ROW, line(value(s("more").replacen("{}", &(total - shown).to_string(), 1), style::faint()), nothing()));
        }
        // Room for the busiest day of the grid, so the dropdown keeps its height as the pick moves.
        if let Some(spare) = reserved.checked_sub(a.rows_on(picked)).filter(|n| *n > 0) {
            r.add(ROW * spare as f32, nothing());
        }
        r
    }

    /// The add field and its keys (save, cancel), drawn like the Wi-Fi password row.
    fn cal_form_row(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .bg(style::keycap().fill)
                    .border_1()
                    .border_color(style::edge_lit())
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(self.cal_input.clone()),
            )
            .child(icon_key_tip("cal-save", Icon::Check, s("save"), true).on_mouse_down(
                MouseButton::Left,
                cx.listener(|bar, _, window, cx| {
                    cx.stop_propagation();
                    let text = bar.cal_input.read(cx).text().to_string();
                    bar.calendar_submit(&text, window, cx);
                }),
            ))
            .child(icon_key_tip("cal-cancel", Icon::Close, s("cancel"), true).on_mouse_down(
                MouseButton::Left,
                cx.listener(|bar, _, window, cx| {
                    cx.stop_propagation();
                    bar.calendar_escape(window, cx);
                }),
            ))
            .into_any_element()
    }

    /// The selected synced event's keys: change it (the add field with its line), delete it (twice).
    fn cal_event_keys(&self, e: &Event, cx: &mut Context<Self>) -> AnyElement {
        let edit = e.clone();
        let del = e.clone();
        let delete = if self.cal.armed {
            key("cal-del", s("again"), true).into_any_element()
        } else {
            icon_key_tip("cal-del", Icon::Trash, s("delete"), true).into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(icon_key_tip("cal-edit", Icon::Rename, s("edit"), true).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, window, cx| {
                    cx.stop_propagation();
                    bar.cal_open_form(Some(edit.clone()), window, cx);
                }),
            ))
            .child(div().id("cal-del-hit").child(delete).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.calendar_delete(&del, cx);
                }),
            ))
            .into_any_element()
    }

    /// One day: today filled with ink, the picked day outlined, weekends dim, other months faint, a
    /// dot under a day that holds something. A click picks it (and turns to its month).
    fn day_cell(&self, d: NaiveDate, month: u32, today: NaiveDate, picked: NaiveDate, a: &Agenda, cx: &mut Context<Self>) -> impl IntoElement {
        let is_today = d == today;
        let inside = d.month() == month;
        let weekend = matches!(d.weekday(), Weekday::Sat | Weekday::Sun);
        let ink = if is_today {
            style::bg()
        } else if !inside {
            style::segment_future()
        } else if weekend {
            style::faint()
        } else {
            style::text()
        };
        let mark = a.marked(d);
        div()
            .id(("cal-day", d.num_days_from_ce() as usize))
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .rounded(px(8.0))
            .cursor_pointer()
            // Every cell has the border (clear unless picked), so picking one never moves its content.
            .border_1()
            .border_color(gpui::transparent_black())
            .when(is_today, |c| c.bg(style::text()))
            .when(!is_today && d == picked, |c| c.bg(style::key()).border_color(style::edge_lit()))
            .when(!is_today, |c| c.hover(|s| s.bg(style::key_hover())))
            .child(micro(d.day(), ink))
            .child(div().size(px(3.0)).rounded_full().when(mark, |c| c.bg(if is_today { style::bg() } else { style::muted() })))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    if !inside {
                        bar.cal.month = Some((d.year(), d.month()));
                    }
                    bar.cal.day = Some(d);
                    cx.notify();
                }),
            )
    }
}

fn sans(text: String, color: gpui::Rgba) -> impl IntoElement {
    div().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(color).child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn agenda_height_is_the_busiest_day_of_the_grid() {
        let note = |n: usize| (0..n).map(|i| format!("n{i}")).collect::<Vec<_>>();
        let notes = BTreeMap::from([(d(2026, 12, 2), note(3)), (d(2026, 12, 9), note(9))]);
        let ev = |day| Event { day, time: None, end: None, title: "e".into(), place: String::new(), notes: String::new(), origin: None };
        let a = Agenda { events: Arc::new(vec![ev(d(2026, 12, 2)), ev(d(2026, 12, 3))]), notes: Arc::new(notes), connected: true, ..Default::default() };
        assert_eq!(a.rows_on(d(2026, 12, 1)), 1, "an empty day shows one row");
        assert_eq!(a.rows_on(d(2026, 12, 3)), 1);
        assert_eq!(a.rows_on(d(2026, 12, 2)), 4);
        assert_eq!(a.rows_on(d(2026, 12, 9)), MAX_AGENDA, "capped: five rows and '+N MORE'");
        assert_eq!(a.rows_reserved(d(2026, 11, 29), 42), MAX_AGENDA);
        assert_eq!(a.rows_reserved(d(2026, 11, 29), 7), 4, "only the days asked for count");
        assert_eq!(Agenda::default().rows_reserved(d(2026, 11, 29), 42), 1);
    }

    #[test]
    fn grid_and_digits() {
        // December 2026 starts on a Tuesday.
        assert_eq!(grid_start(d(2026, 12, 1), true), d(2026, 11, 30));
        assert_eq!(grid_start(d(2026, 12, 1), false), d(2026, 11, 29));
        assert_eq!(micro_cols(4).len(), 3);
        assert_eq!(micro_cols(31).len(), 7);
        assert_eq!(micro_cols(1)[1], [true; 5], "the 1's stem is the middle column");
        assert_eq!(normalize_url("webcal://example.org/a.ics").as_deref(), Some("https://example.org/a.ics"));
        assert_eq!(normalize_url("file:///etc/passwd"), None);
    }

    #[test]
    fn notes_and_sources_from_a_home() {
        let home = std::env::temp_dir().join(format!("os-cal-test-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".local/state/os")).unwrap();
        std::fs::create_dir_all(home.join(".local/share/os")).unwrap();
        std::fs::write(home.join(".local/state/os/day-notes.json"), r#"{"2026-12-04": [{"text": "Ship the bar", "at": 1}], "bad": [], "2030-01-01": [{"text": "far"}]}"#).unwrap();
        std::fs::write(home.join(".local/share/os/calendar.ics"), "BEGIN:VEVENT\nDTSTART;VALUE=DATE:20261204\nSUMMARY:Holiday\nEND:VEVENT\n").unwrap();
        let a = read(&home, d(2026, 11, 30), d(2027, 1, 10));
        assert!(a.connected);
        assert_eq!(a.notes_on(d(2026, 12, 4)), ["Ship the bar".to_string()]);
        assert_eq!(a.events_on(d(2026, 12, 4)).len(), 1);
        assert!(a.marked(d(2026, 12, 4)) && !a.marked(d(2026, 12, 5)));
        assert!(a.notes.get(&d(2030, 1, 1)).is_none(), "notes outside the range are not read");
        assert_eq!(a.target, None, "no synced calendar: nothing can be added");
        if home.starts_with(std::env::temp_dir()) && home.to_string_lossy().contains("os-cal-test-") {
            std::fs::remove_dir_all(&home).unwrap();
        }
    }

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn the_add_line() {
        let q = |text: &str| parse_quick(text).unwrap();
        assert_eq!(q("Dentist 14:30 1h"), Quick { title: "Dentist".into(), time: Some(t(14, 30)), minutes: Some(60) });
        assert_eq!(q("9:05 Standup 15m"), Quick { title: "Standup".into(), time: Some(t(9, 5)), minutes: Some(15) });
        assert_eq!(q("Lunch with Ayşe 2pm 1h30"), Quick { title: "Lunch with Ayşe".into(), time: Some(t(14, 0)), minutes: Some(90) });
        assert_eq!(q("Dişçi 14.30 1sa"), Quick { title: "Dişçi".into(), time: Some(t(14, 30)), minutes: Some(60) });
        assert_eq!(q("Trip to Izmir"), Quick { title: "Trip to Izmir".into(), time: None, minutes: None });
        assert_eq!(q("Call 10:00 at 11:00"), Quick { title: "Call at 11:00".into(), time: Some(t(10, 0)), minutes: None }, "one time is read");
        assert_eq!(q("Review 25:00"), Quick { title: "Review 25:00".into(), time: None, minutes: None }, "not a time");
        assert!(parse_quick("14:30 1h").is_err(), "a title is needed");
        assert!(parse_quick("  ").is_err());

        let ev = |time: Option<NaiveTime>, mins: Option<i64>| Event {
            day: d(2026, 12, 10),
            time,
            end: time.and_then(|tm| mins.map(|m| d(2026, 12, 10).and_time(tm) + chrono::Duration::minutes(m))),
            title: "Dentist".into(),
            place: String::new(),
            notes: String::new(),
            origin: None,
        };
        assert_eq!(quick_text(&ev(Some(t(14, 30)), Some(60))), "14:30 Dentist");
        assert_eq!(quick_text(&ev(Some(t(14, 30)), Some(90))), "14:30 Dentist 1h30");
        assert_eq!(quick_text(&ev(Some(t(9, 0)), Some(45))), "09:00 Dentist 45m");
        assert_eq!(quick_text(&ev(Some(t(9, 0)), Some(120))), "09:00 Dentist 2h");
        assert_eq!(quick_text(&ev(None, None)), "Dentist");
        for text in ["14:30 Dentist 1h30", "09:00 Dentist 45m"] {
            let back = parse_quick(text).unwrap();
            assert_eq!(back.title, "Dentist", "the line it writes reads back");
        }
    }

    #[test]
    fn add_change_and_delete_from_the_dropdown() {
        let home = std::env::temp_dir().join(format!("os-cal-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let p = os_calendar::Paths::new(&home);
        let cfg = os_calendar::account::Config {
            accounts: vec![os_calendar::account::Account {
                id: "acct".into(),
                provider: os_calendar::account::Provider::CalDav,
                url: "https://dav.example.org/".into(),
                username: "u".into(),
                secret: os_calendar::account::SecretStore::File,
            }],
            ..Default::default()
        };
        cfg.save(&p).unwrap();
        std::fs::create_dir_all(p.account_dir("acct").join("home")).unwrap();
        std::fs::write(p.account_dir("acct").join("home/displayname"), "Home").unwrap();
        let now = d(2026, 12, 6).and_hms_opt(12, 0, 0).unwrap();
        let day = d(2026, 12, 10);

        assert_eq!(save_quick(&home, day, "Dentist 14:30 45m", None, now).unwrap(), "Added to Home");
        let a = read(&home, d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!(a.target.as_deref(), Some("Home"));
        assert_eq!(a.names.get("acct/home").map(String::as_str), Some("Home"));
        let e = a.events_on(day)[0].clone();
        assert_eq!((e.time, e.title.as_str(), writable(&e)), (Some(t(14, 30)), "Dentist", true));
        assert_eq!(e.end, Some(day.and_time(t(15, 15))));

        assert_eq!(save_quick(&home, day, "Dentist moved 16:00", Some(&e), now).unwrap(), "Changed in Home");
        let a = read(&home, d(2026, 12, 1), d(2026, 12, 31));
        let moved = a.events_on(day)[0].clone();
        assert_eq!((moved.time, moved.title.as_str(), moved.end), (Some(t(16, 0)), "Dentist moved", Some(day.and_time(t(17, 0)))));

        // All day: no time on the line.
        save_quick(&home, d(2026, 12, 12), "Trip", None, now).unwrap();
        assert_eq!(read(&home, d(2026, 12, 12), d(2026, 12, 12)).events[0].time, None);

        assert_eq!(delete_event(&home, &moved).unwrap(), "Deleted from Home");
        assert!(read(&home, day, day).events.is_empty());
        // A read-only event cannot be deleted; a bad line changes nothing.
        let ro = Event { origin: None, ..moved.clone() };
        assert!(delete_event(&home, &ro).is_err() && !writable(&ro));
        assert!(save_quick(&home, day, "15:00", None, now).is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
