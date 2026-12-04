//! The clock's dropdown: the month as a grid of dot digits (today lit, weekends dim, a dot under days
//! that hold something) and the picked day's agenda below it: events from the user's own calendars,
//! read-only, and the notes the agent pinned to that day (os-mcp `day_note`). ASK ABOUT THIS DAY opens
//! the composer with the date.
//!
//! Sources, all optional, read off the UI thread only when the dropdown opens or turns to another
//! month (nothing polls, nothing draws at rest):
//! - `~/.local/share/os/calendar.ics`;
//! - khal's calendars: the `path` entries of `~/.config/khal/config`, every `.ics` file in each vdir;
//! - calcurse's appointments (`~/.local/share/calcurse/apts` or `~/.calcurse/apts`);
//! - an .ics URL in settings.json (`"calendar_url"`, https, http or webcal), fetched at most every
//!   15 minutes into `~/.cache/os/calendar.ics`: the only network use, and only when configured;
//! - day notes, `~/.local/state/os/day-notes.json` (`{"2026-12-04": [{"text", "at"}]}`).
//!
//! Recurrence: DAILY, WEEKLY (BYDAY), MONTHLY (BYDAY with an ordinal, "2TU", "-1FR"), YEARLY, with
//! INTERVAL, COUNT, UNTIL, EXDATE and moved instances (RECURRENCE-ID); calcurse's `{nD|nW|nM|nY -> until
//! !except}`. Times with a TZID are read as local wall time.
use super::panels::{nothing, Rows, HEAD, LABEL_H, ROW, SEP};
use super::ui::{dim, glyph, key, label, line, rule, value, SPARKLE};
use super::Hub;
use crate::i18n::{lang, Lang};
use crate::style;
use crate::topbar::{short, Bar, Module};
use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc, Weekday};
use gpui::{canvas, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Context, MouseButton};
use os_ui::icons::{icon, Icon};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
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
/// Recurrence periods walked at most per event (a daily event 100 years long).
const MAX_PERIODS: u32 = 40_000;
const MAX_FILES: usize = 20_000;

fn s(key: &str) -> &'static str {
    let (en, tr) = match key {
        "ask" => ("ASK ABOUT THIS DAY", "BU GÜNÜ SOR"),
        "today" => ("TODAY", "BUGÜN"),
        "empty" => ("NOTHING ON THIS DAY", "BU GÜN BOŞ"),
        "no_source" => ("NO CALENDAR CONNECTED", "BAĞLI TAKVİM YOK"),
        "all_day" => ("ALL DAY", "TÜM GÜN"),
        "more" => ("+{} MORE", "+{} DAHA"),
        "week" => ("WK", "HF"),
        _ => ("?", "?"),
    };
    if lang() == Lang::Tr {
        tr
    } else {
        en
    }
}

pub(crate) fn month_name(m0: usize) -> &'static str {
    const EN: [&str; 12] = ["JANUARY", "FEBRUARY", "MARCH", "APRIL", "MAY", "JUNE", "JULY", "AUGUST", "SEPTEMBER", "OCTOBER", "NOVEMBER", "DECEMBER"];
    const TR: [&str; 12] = ["OCAK", "ŞUBAT", "MART", "NİSAN", "MAYIS", "HAZİRAN", "TEMMUZ", "AĞUSTOS", "EYLÜL", "EKİM", "KASIM", "ARALIK"];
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

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub day: NaiveDate,
    /// None: all day.
    pub time: Option<NaiveTime>,
    pub title: String,
    pub place: String,
}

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
    let mut events = Vec::new();
    let mut connected = false;
    let mut ics: Vec<PathBuf> = vec![home.join(".local/share/os/calendar.ics"), url_cache(home)];
    ics.extend(khal_dirs(home).iter().flat_map(|d| ics_in(d)).take(MAX_FILES));
    for path in ics {
        if let Ok(text) = std::fs::read_to_string(&path) {
            connected = true;
            ics_events(&text, from, to, &mut events);
        }
    }
    for path in [home.join(".local/share/calcurse/apts"), home.join(".calcurse/apts")] {
        if let Ok(text) = std::fs::read_to_string(&path) {
            connected = true;
            calcurse_events(&text, from, to, &mut events);
        }
    }
    events.sort_by(|a, b| (a.day, a.time, &a.title).cmp(&(b.day, b.time, &b.title)));
    events.dedup();
    Agenda { range: Some((from, to)), events: Arc::new(events), notes: Arc::new(day_notes(home, from, to)), connected }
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
    home.join(".cache/os/calendar.ics")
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

// ----- khal ---------------------------------------------------------------------------------------

/// The vdirs khal reads: each `path = ...` of its config (`~` expanded, a trailing `*` lists folders).
fn khal_dirs(home: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(home.join(".config/khal/config")) else { return Vec::new() };
    let mut dirs = Vec::new();
    for line in text.lines() {
        let Some(v) = line.trim().strip_prefix("path").map(str::trim_start).and_then(|v| v.strip_prefix('=')) else { continue };
        let v = v.trim();
        let p = match v.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(v),
        };
        match p.to_string_lossy().strip_suffix("/*").map(PathBuf::from) {
            Some(parent) => dirs.extend(std::fs::read_dir(parent).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir())),
            None => dirs.push(p),
        }
    }
    dirs
}

fn ics_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ics")))
        .collect()
}

// ----- iCalendar ----------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug, PartialEq)]
struct Rule {
    freq: Freq,
    interval: u32,
    count: Option<u32>,
    until: Option<NaiveDate>,
    /// (ordinal, weekday); ordinal 0 = every such weekday (only MONTHLY reads ordinals).
    by_day: Vec<(i32, Weekday)>,
}

/// A DTSTART-like value: a day, and its time unless it is all day.
#[derive(Clone, Copy, Debug, PartialEq)]
struct When {
    day: NaiveDate,
    time: Option<NaiveTime>,
}

#[derive(Default)]
struct Raw {
    uid: String,
    start: Option<When>,
    end: Option<When>,
    title: String,
    place: String,
    rule: Option<Rule>,
    except: Vec<NaiveDate>,
    moved: Option<NaiveDate>,
    cancelled: bool,
}

/// Joins folded lines (a line starting with a space or tab continues the previous one).
fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        match (line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')), out.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => out.push(line.to_string()),
        }
    }
    out
}

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('n') | Some('N') => out.push(' '),
                Some(n) => out.push(n),
                None => {}
            },
            (c, false) => out.push(c),
        }
    }
    out.trim().to_string()
}

/// "20261204", "20261204T153000", "20261204T123000Z" (UTC, shown in local time).
fn when(v: &str, params: &str) -> Option<When> {
    let v = v.trim();
    let date_only = params.to_ascii_uppercase().contains("VALUE=DATE") && !params.to_ascii_uppercase().contains("VALUE=DATE-TIME");
    if date_only || v.len() == 8 {
        return NaiveDate::parse_from_str(v.get(..8)?, "%Y%m%d").ok().map(|day| When { day, time: None });
    }
    let naive = NaiveDateTime::parse_from_str(v.get(..15)?, "%Y%m%dT%H%M%S").ok()?;
    let local = if v.ends_with('Z') { Utc.from_utc_datetime(&naive).with_timezone(&Local).naive_local() } else { naive };
    Some(When { day: local.date(), time: Some(local.time()) })
}

fn weekday(code: &str) -> Option<Weekday> {
    Some(match code {
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        "SU" => Weekday::Sun,
        _ => return None,
    })
}

/// An RRULE; None for what is not drawn (HOURLY and finer).
fn rrule(v: &str) -> Option<Rule> {
    let mut rule = Rule { freq: Freq::Daily, interval: 1, count: None, until: None, by_day: Vec::new() };
    let mut freq = None;
    for part in v.split(';') {
        let Some((k, val)) = part.split_once('=') else { continue };
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = Some(match val.trim().to_ascii_uppercase().as_str() {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return None,
                })
            }
            "INTERVAL" => rule.interval = val.trim().parse::<u32>().ok()?.max(1),
            "COUNT" => rule.count = val.trim().parse().ok(),
            "UNTIL" => rule.until = when(val, "").map(|w| w.day),
            "BYDAY" => {
                rule.by_day = val
                    .split(',')
                    .filter_map(|d| {
                        let d = d.trim().to_ascii_uppercase();
                        let split = d.len().checked_sub(2)?;
                        let n = if split == 0 { 0 } else { d[..split].trim_start_matches('+').parse().ok()? };
                        Some((n, weekday(&d[split..])?))
                    })
                    .collect()
            }
            _ => {}
        }
    }
    rule.freq = freq?;
    Some(rule)
}

/// The events of an .ics text that fall in `from..=to`.
fn ics_events(text: &str, from: NaiveDate, to: NaiveDate, out: &mut Vec<Event>) {
    let mut raws: Vec<Raw> = Vec::new();
    let mut cur: Option<Raw> = None;
    // Inside a VALARM (or another block nested in the event): its fields are not the event's.
    let mut nested = 0usize;
    for line in unfold(text) {
        let upper = line.trim().to_ascii_uppercase();
        if upper == "BEGIN:VEVENT" {
            cur = Some(Raw::default());
            nested = 0;
            continue;
        }
        let Some(raw) = cur.as_mut() else { continue };
        if upper == "END:VEVENT" {
            raws.extend(cur.take());
            continue;
        }
        if upper.starts_with("BEGIN:") {
            nested += 1;
        } else if upper.starts_with("END:") {
            nested = nested.saturating_sub(1);
        }
        if nested > 0 {
            continue;
        }
        let Some((head, val)) = line.split_once(':') else { continue };
        let (name, params) = head.split_once(';').unwrap_or((head, ""));
        match name.trim().to_ascii_uppercase().as_str() {
            "UID" => raw.uid = val.trim().to_string(),
            "DTSTART" => raw.start = when(val, params),
            "DTEND" => raw.end = when(val, params),
            "SUMMARY" => raw.title = unescape(val),
            "LOCATION" => raw.place = unescape(val),
            "RRULE" => raw.rule = rrule(val),
            "EXDATE" => raw.except.extend(val.split(',').filter_map(|v| when(v, params)).map(|w| w.day)),
            "RECURRENCE-ID" => raw.moved = when(val, params).map(|w| w.day),
            "STATUS" => raw.cancelled = val.trim().eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    // A moved (or cancelled) instance replaces its series' occurrence on the original day.
    let moved: HashSet<(String, NaiveDate)> = raws.iter().filter_map(|r| Some((r.uid.clone(), r.moved?))).collect();
    for r in raws {
        let Some(start) = r.start else { continue };
        if r.cancelled {
            continue;
        }
        let mut except = r.except.clone();
        if r.moved.is_none() {
            except.extend(moved.iter().filter(|(uid, _)| *uid == r.uid).map(|(_, d)| *d));
        }
        // An all-day event runs to its end day (exclusive); a timed one shows on its first day.
        let span = match (start.time, r.end) {
            (None, Some(end)) if end.day > start.day => (end.day - start.day).num_days().clamp(1, 62) as u64,
            _ => 1,
        };
        let title = if r.title.is_empty() { "—".to_string() } else { r.title };
        let early = from.checked_sub_days(Days::new(span - 1)).unwrap_or(from);
        for day in occurrences(start.day, r.rule.as_ref(), &except, early, to) {
            for k in 0..span {
                let d = day + Days::new(k);
                if (from..=to).contains(&d) {
                    out.push(Event { day: d, time: start.time, title: title.clone(), place: r.place.clone() });
                }
            }
        }
    }
}

/// The days in `from..=to` a series starting on `start` falls on.
fn occurrences(start: NaiveDate, rule: Option<&Rule>, except: &[NaiveDate], from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let Some(r) = rule else {
        if (from..=to).contains(&start) && !except.contains(&start) {
            out.push(start);
        }
        return out;
    };
    let mut seen = 0u32;
    let week0 = start - Days::new(start.weekday().num_days_from_monday() as u64);
    for k in 0..MAX_PERIODS {
        let step = k * r.interval;
        // The period's first day, and the days of it the rule picks.
        let (begin, mut days): (NaiveDate, Vec<NaiveDate>) = match r.freq {
            Freq::Daily => {
                let d = start + Days::new(step as u64);
                (d, vec![d])
            }
            Freq::Weekly => {
                let monday = week0 + Days::new(7 * step as u64);
                let picks: Vec<Weekday> = if r.by_day.is_empty() { vec![start.weekday()] } else { r.by_day.iter().map(|(_, w)| *w).collect() };
                (monday, picks.into_iter().map(|w| monday + Days::new(w.num_days_from_monday() as u64)).collect())
            }
            Freq::Monthly => {
                let Some(first) = start.with_day(1).and_then(|f| f.checked_add_months(Months::new(step))) else { break };
                let days = if r.by_day.is_empty() { first.with_day(start.day()).into_iter().collect() } else { month_days(first, &r.by_day) };
                (first, days)
            }
            Freq::Yearly => {
                let Some(first) = NaiveDate::from_ymd_opt(start.year() + step as i32, 1, 1) else { break };
                (first, NaiveDate::from_ymd_opt(first.year(), start.month(), start.day()).into_iter().collect())
            }
        };
        if begin > to || r.until.is_some_and(|u| begin > u) {
            break;
        }
        days.sort();
        days.dedup();
        for d in days.into_iter().filter(|d| *d >= start) {
            if d > to || r.until.is_some_and(|u| d > u) {
                return out;
            }
            seen += 1;
            if r.count.is_some_and(|c| seen > c) {
                return out;
            }
            if d >= from && !except.contains(&d) {
                out.push(d);
            }
        }
    }
    out
}

/// The days of the month starting at `first` that BYDAY picks ("2TU": the second Tuesday, "-1FR":
/// the last Friday, "MO": every Monday).
fn month_days(first: NaiveDate, by_day: &[(i32, Weekday)]) -> Vec<NaiveDate> {
    let all: Vec<NaiveDate> = first.iter_days().take_while(|d| d.month() == first.month()).collect();
    let mut out = Vec::new();
    for (n, w) in by_day {
        let hits: Vec<NaiveDate> = all.iter().copied().filter(|d| d.weekday() == *w).collect();
        match *n {
            0 => out.extend(hits),
            n if n > 0 => out.extend(hits.get(n as usize - 1)),
            n => out.extend(hits.len().checked_sub(n.unsigned_abs() as usize).and_then(|i| hits.get(i))),
        }
    }
    out
}

// ----- calcurse -----------------------------------------------------------------------------------

/// calcurse's `apts`: "12/24/2026 @ 10:00 -> 12/24/2026 @ 11:00 {1W -> 01/31/2027 !12/31/2026} |Text"
/// for appointments, "12/24/2026 [1] {1Y} |Text" for all-day events.
fn calcurse_events(text: &str, from: NaiveDate, to: NaiveDate, out: &mut Vec<Event>) {
    let date = |s: &str| NaiveDate::parse_from_str(s.trim(), "%m/%d/%Y").ok();
    for line in text.lines() {
        let Some((spec, desc)) = line.split_once('|') else { continue };
        let Some(day) = spec.get(..10).and_then(date) else { continue };
        let time = spec.split_once(" @ ").and_then(|(_, r)| NaiveTime::parse_from_str(r.get(..5)?, "%H:%M").ok());
        let mut except = Vec::new();
        let rule = spec.split_once('{').and_then(|(_, r)| r.split_once('}')).and_then(|(r, _)| {
            let mut words = r.split_whitespace();
            let first = words.next()?;
            let (n, unit) = first.split_at(first.len().checked_sub(1)?);
            let freq = match unit {
                "D" => Freq::Daily,
                "W" => Freq::Weekly,
                "M" => Freq::Monthly,
                "Y" => Freq::Yearly,
                _ => return None,
            };
            let mut until = None;
            while let Some(w) = words.next() {
                if w == "->" {
                    until = words.next().and_then(date);
                } else if let Some(x) = w.strip_prefix('!') {
                    except.extend(date(x));
                }
            }
            Some(Rule { freq, interval: n.parse::<u32>().ok()?.max(1), count: None, until, by_day: Vec::new() })
        });
        let title = desc.trim().to_string();
        for d in occurrences(day, rule.as_ref(), &except, from, to) {
            out.push(Event { day: d, time, title: title.clone(), place: String::new() });
        }
    }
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
            Lang::Tr => format!("{} {} {}", picked.day(), month_name(picked.month0() as usize), crate::i18n::Upper::upper(weekday_name(picked.weekday()))),
            Lang::En => format!("{} {} {}", weekday_name(picked.weekday()).to_uppercase(), picked.day(), month_name(picked.month0() as usize)),
        };
        let ask = key("cal-ask", s("ask"), false).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |bar, _, _, cx| {
                cx.stop_propagation();
                bar.ask_about(picked, cx);
            }),
        );
        r.add(LABEL_H + 8.0, line(label(day_label, style::muted()), ask));

        let events = a.events_on(picked);
        let notes = a.notes_on(picked);
        let reserved = a.rows_reserved(start, 42);
        let total = events.len() + notes.len();
        if total == 0 {
            let hint = if a.connected || a.range.is_none() { nothing() } else { value(s("no_source"), style::faint()).into_any_element() };
            r.add(ROW, line(value(s("empty"), style::faint()), hint));
        }
        let shown = if total > MAX_AGENDA { MAX_AGENDA - 1 } else { total };
        for n in notes.iter().take(shown) {
            let text = div().flex().items_center().gap(px(10.0)).child(glyph(SPARKLE, SPARKLE, style::text(), dim())).child(sans(short(n, 52), style::text()));
            r.add(ROW, line(text, nothing()));
        }
        for e in events.iter().take(shown.saturating_sub(notes.len())) {
            let time = e.time.map_or_else(|| s("all_day").to_string(), |t| t.format("%H:%M").to_string());
            let text = div().flex().items_center().gap(px(10.0)).child(div().flex_none().w(px(52.0)).child(value(time, style::muted()))).child(sans(short(&e.title, 40), style::text()));
            r.add(ROW, line(text, value(short(&e.place, 16), style::faint())));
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
    fn ics_single_all_day_and_folded() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261204T150000\r\nSUMMARY:Dentist\\, Dr. A\r\n  (bring card)\r\nLOCATION:Kadıköy\r\nBEGIN:VALARM\r\nDTSTART:20200101T000000\r\nEND:VALARM\r\nEND:VEVENT\r\n\
                   BEGIN:VEVENT\r\nUID:b\r\nDTSTART;VALUE=DATE:20261230\r\nDTEND;VALUE=DATE:20270102\r\nSUMMARY:Trip\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let mut out = Vec::new();
        ics_events(ics, d(2026, 11, 30), d(2027, 1, 10), &mut out);
        out.sort_by_key(|e| e.day);
        assert_eq!(out[0], Event { day: d(2026, 12, 4), time: NaiveTime::from_hms_opt(15, 0, 0), title: "Dentist, Dr. A (bring card)".into(), place: "Kadıköy".into() });
        let trip: Vec<NaiveDate> = out.iter().filter(|e| e.title == "Trip").map(|e| e.day).collect();
        assert_eq!(trip, vec![d(2026, 12, 30), d(2026, 12, 31), d(2027, 1, 1)], "DTEND of an all-day event is exclusive");
    }

    #[test]
    fn ics_recurrence_with_exceptions_and_moved_instances() {
        let ics = "BEGIN:VEVENT\nUID:s\nDTSTART:20261102T093000\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;UNTIL=20261231T000000Z\nEXDATE:20261209T093000\nSUMMARY:Standup\nEND:VEVENT\n\
                   BEGIN:VEVENT\nUID:s\nRECURRENCE-ID:20261207T093000\nDTSTART:20261208T100000\nSUMMARY:Standup (moved)\nEND:VEVENT\n";
        let mut out = Vec::new();
        ics_events(ics, d(2026, 12, 1), d(2026, 12, 13), &mut out);
        out.sort_by_key(|e| e.day);
        let days: Vec<(NaiveDate, &str)> = out.iter().map(|e| (e.day, e.title.as_str())).collect();
        assert_eq!(days, vec![(d(2026, 12, 2), "Standup"), (d(2026, 12, 8), "Standup (moved)")]);
    }

    #[test]
    fn rules_count_monthly_byday_and_yearly() {
        let r = rrule("FREQ=MONTHLY;BYDAY=-1FR;COUNT=3").unwrap();
        assert_eq!(occurrences(d(2026, 10, 30), Some(&r), &[], d(2026, 1, 1), d(2027, 12, 31)), vec![d(2026, 10, 30), d(2026, 11, 27), d(2026, 12, 25)]);
        let r = rrule("FREQ=YEARLY").unwrap();
        assert_eq!(occurrences(d(2000, 2, 29), Some(&r), &[], d(2026, 1, 1), d(2028, 12, 31)), vec![d(2028, 2, 29)], "no Feb 29 is invented");
        let r = rrule("FREQ=DAILY;INTERVAL=3").unwrap();
        assert_eq!(occurrences(d(2026, 12, 1), Some(&r), &[d(2026, 12, 4)], d(2026, 12, 1), d(2026, 12, 8)), vec![d(2026, 12, 1), d(2026, 12, 7)]);
        assert!(rrule("FREQ=HOURLY").is_none());
    }

    #[test]
    fn calcurse_lines() {
        let apts = "12/04/2026 @ 10:00 -> 12/04/2026 @ 11:00 |Review\n12/25/2025 [1] {1Y} |Christmas\n11/30/2026 @ 08:00 -> 11/30/2026 @ 08:15 {1W -> 12/14/2026 !12/07/2026} |Gym\nbroken line\n";
        let mut out = Vec::new();
        calcurse_events(apts, d(2026, 12, 1), d(2026, 12, 31), &mut out);
        out.sort_by_key(|e| e.day);
        let got: Vec<(NaiveDate, Option<NaiveTime>, &str)> = out.iter().map(|e| (e.day, e.time, e.title.as_str())).collect();
        assert_eq!(
            got,
            vec![
                (d(2026, 12, 4), NaiveTime::from_hms_opt(10, 0, 0), "Review"),
                (d(2026, 12, 14), NaiveTime::from_hms_opt(8, 0, 0), "Gym"),
                (d(2026, 12, 25), None, "Christmas"),
            ]
        );
    }

    #[test]
    fn agenda_height_is_the_busiest_day_of_the_grid() {
        let note = |n: usize| (0..n).map(|i| format!("n{i}")).collect::<Vec<_>>();
        let notes = BTreeMap::from([(d(2026, 12, 2), note(3)), (d(2026, 12, 9), note(9))]);
        let ev = |day| Event { day, time: None, title: "e".into(), place: String::new() };
        let a = Agenda { range: None, events: Arc::new(vec![ev(d(2026, 12, 2)), ev(d(2026, 12, 3))]), notes: Arc::new(notes), connected: true };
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
        if home.starts_with(std::env::temp_dir()) && home.to_string_lossy().contains("os-cal-test-") {
            std::fs::remove_dir_all(&home).unwrap();
        }
    }
}
