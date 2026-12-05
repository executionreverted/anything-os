//! iCalendar (RFC 5545) as far as a calendar view and simple edits need it.
//!
//! Reading: VEVENTs with DTSTART, DTEND or DURATION, SUMMARY, LOCATION, DESCRIPTION, STATUS and
//! recurrence: DAILY, WEEKLY (BYDAY), MONTHLY (BYDAY with an ordinal, "2TU", "-1FR"), YEARLY, with
//! INTERVAL, COUNT, UNTIL, EXDATE and moved instances (RECURRENCE-ID). Times with a TZID are read as
//! local wall time; UTC times are shown in local time.
//!
//! Writing: a new event is a whole VCALENDAR with one VEVENT (UID, DTSTAMP, DTSTART/DTEND as a date, UTC
//! or TZID wall time). An edit changes only the properties it is given in the event's master VEVENT and
//! keeps every other line as it was (RRULE, alarms, attendees, other programs' X- properties, moved
//! instances), bumping SEQUENCE and LAST-MODIFIED.
use chrono::{Datelike, Days, Duration, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc, Weekday};
use std::collections::HashSet;

/// Recurrence periods walked at most per event (a daily event 100 years long).
const MAX_PERIODS: u32 = 40_000;
/// Days an all-day event is drawn on at most.
const MAX_SPAN_DAYS: i64 = 62;

/// One occurrence of an event on a day.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub day: NaiveDate,
    /// None: all day.
    pub time: Option<NaiveTime>,
    /// When this occurrence ends (local), if the event says.
    pub end: Option<NaiveDateTime>,
    pub title: String,
    pub place: String,
    pub notes: String,
    /// Set for an event of a synced calendar (the only kind the OS may change).
    pub origin: Option<Origin>,
}

impl Event {
    /// The local moment it starts (midnight for an all-day event).
    pub fn start(&self) -> NaiveDateTime {
        self.day.and_time(self.time.unwrap_or(NaiveTime::MIN))
    }
}

/// Where a synced event lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    /// "account/calendar".
    pub calendar: String,
    pub uid: String,
    /// It repeats (an edit may not move it; deleting it deletes every occurrence).
    pub recurring: bool,
}

/// A DTSTART-like value: a day, and its time unless it is all day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct When {
    pub day: NaiveDate,
    pub time: Option<NaiveTime>,
}

impl When {
    fn at(&self) -> NaiveDateTime {
        self.day.and_time(self.time.unwrap_or(NaiveTime::MIN))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rule {
    pub freq: Freq,
    pub interval: u32,
    pub count: Option<u32>,
    pub until: Option<NaiveDate>,
    /// (ordinal, weekday); ordinal 0 = every such weekday (only MONTHLY reads ordinals).
    pub by_day: Vec<(i32, Weekday)>,
}

#[derive(Default)]
struct Raw {
    uid: String,
    start: Option<When>,
    end: Option<When>,
    duration: Option<Duration>,
    title: String,
    place: String,
    notes: String,
    rule: Option<Rule>,
    except: Vec<NaiveDate>,
    moved: Option<NaiveDate>,
    cancelled: bool,
}

/// Joins folded lines (a line starting with a space or tab continues the previous one).
pub(crate) fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        match (line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')), out.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => out.push(line.to_string()),
        }
    }
    out
}

/// A TEXT value as one line (an escaped line break reads as a space).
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
pub(crate) fn when(v: &str, params: &str) -> Option<When> {
    let v = v.trim();
    let upper = params.to_ascii_uppercase();
    let date_only = upper.contains("VALUE=DATE") && !upper.contains("VALUE=DATE-TIME");
    if date_only || v.len() == 8 {
        return NaiveDate::parse_from_str(v.get(..8)?, "%Y%m%d").ok().map(|day| When { day, time: None });
    }
    let naive = NaiveDateTime::parse_from_str(v.get(..15)?, "%Y%m%dT%H%M%S").ok()?;
    let local = if v.ends_with('Z') { Utc.from_utc_datetime(&naive).with_timezone(&Local).naive_local() } else { naive };
    Some(When { day: local.date(), time: Some(local.time()) })
}

/// "PT1H30M", "P1D", "-PT15M", "P1W".
fn duration(v: &str) -> Option<Duration> {
    let v = v.trim();
    let (neg, v) = match v.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, v.strip_prefix('+').unwrap_or(v)),
    };
    let v = v.strip_prefix('P')?;
    let mut total = Duration::zero();
    let mut num = String::new();
    let mut in_time = false;
    for c in v.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' => num.push(c),
            unit => {
                let n: i64 = std::mem::take(&mut num).parse().ok()?;
                total += match (unit, in_time) {
                    ('W', false) => Duration::weeks(n),
                    ('D', false) => Duration::days(n),
                    ('H', true) => Duration::hours(n),
                    ('M', true) => Duration::minutes(n),
                    ('S', true) => Duration::seconds(n),
                    _ => return None,
                };
            }
        }
    }
    Some(if neg { -total } else { total })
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
pub(crate) fn rrule(v: &str) -> Option<Rule> {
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

/// A content line split into (NAME uppercased, params, value).
fn split_line(line: &str) -> Option<(String, &str, &str)> {
    let (head, val) = line.split_once(':')?;
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    Some((name.trim().to_ascii_uppercase(), params, val))
}

fn raws(text: &str) -> Vec<Raw> {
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
        let Some((name, params, val)) = split_line(&line) else { continue };
        match name.as_str() {
            "UID" => raw.uid = val.trim().to_string(),
            "DTSTART" => raw.start = when(val, params),
            "DTEND" => raw.end = when(val, params),
            "DURATION" => raw.duration = duration(val),
            "SUMMARY" => raw.title = unescape(val),
            "LOCATION" => raw.place = unescape(val),
            "DESCRIPTION" => raw.notes = unescape(val),
            "RRULE" => raw.rule = rrule(val),
            "EXDATE" => raw.except.extend(val.split(',').filter_map(|v| when(v, params)).map(|w| w.day)),
            "RECURRENCE-ID" => raw.moved = when(val, params).map(|w| w.day),
            "STATUS" => raw.cancelled = val.trim().eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    raws
}

/// The events of an .ics text that fall in `from..=to`. `calendar` names the synced calendar the text
/// is from ("account/calendar"); None for a read-only source.
pub fn events(text: &str, from: NaiveDate, to: NaiveDate, calendar: Option<&str>, out: &mut Vec<Event>) {
    let raws = raws(text);
    // A moved (or cancelled) instance replaces its series' occurrence on the original day.
    let moved: HashSet<(String, NaiveDate)> = raws.iter().filter_map(|r| Some((r.uid.clone(), r.moved?))).collect();
    let series: HashSet<String> = raws.iter().filter(|r| r.rule.is_some()).map(|r| r.uid.clone()).collect();
    for r in raws {
        let Some(start) = r.start else { continue };
        if r.cancelled {
            continue;
        }
        let mut except = r.except.clone();
        if r.moved.is_none() {
            except.extend(moved.iter().filter(|(uid, _)| *uid == r.uid).map(|(_, d)| *d));
        }
        // How long one occurrence lasts: DTEND minus DTSTART, or DURATION.
        let length = match (r.end, r.duration) {
            (Some(end), _) => Some(end.at() - start.at()),
            (None, Some(d)) => Some(d),
            _ => None,
        }
        .filter(|d| *d > Duration::zero());
        // An all-day event runs to its end day (exclusive); a timed one shows on its first day.
        let span = match (start.time, length) {
            (None, Some(len)) if len.num_days() > 1 => len.num_days().clamp(1, MAX_SPAN_DAYS) as u64,
            _ => 1,
        };
        let title = if r.title.is_empty() { "—".to_string() } else { r.title };
        let origin = calendar.filter(|_| !r.uid.is_empty()).map(|c| Origin { calendar: c.to_string(), uid: r.uid.clone(), recurring: series.contains(&r.uid) });
        let early = from.checked_sub_days(Days::new(span - 1)).unwrap_or(from);
        for day in occurrences(start.day, r.rule.as_ref(), &except, early, to) {
            let end = length.map(|len| day.and_time(start.time.unwrap_or(NaiveTime::MIN)) + len);
            for k in 0..span {
                let d = day + Days::new(k);
                if (from..=to).contains(&d) {
                    out.push(Event { day: d, time: start.time, end, title: title.clone(), place: r.place.clone(), notes: r.notes.clone(), origin: origin.clone() });
                }
            }
        }
    }
}

/// The days in `from..=to` a series starting on `start` falls on.
pub(crate) fn occurrences(start: NaiveDate, rule: Option<&Rule>, except: &[NaiveDate], from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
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

/// The UIDs of a text's events (a file holds one event and its moved instances).
pub fn uids(text: &str) -> Vec<String> {
    let mut out: Vec<String> = raws(text).into_iter().map(|r| r.uid).filter(|u| !u.is_empty()).collect();
    out.dedup();
    out
}

/// The master event's title, start and whether it repeats (for messages and checks).
pub fn summary(text: &str, uid: &str) -> Option<(String, When, bool)> {
    let raws = raws(text);
    let r = raws.iter().find(|r| r.uid == uid && r.moved.is_none())?;
    Some((r.title.clone(), r.start?, r.rule.is_some()))
}

// ----- writing ------------------------------------------------------------------------------------

/// A start or end as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Time {
    /// All day.
    Day(NaiveDate),
    /// A moment, written in UTC (`...Z`).
    Utc(NaiveDateTime),
    /// Wall time in a named zone (`;TZID=Europe/Istanbul:...`).
    Zoned(NaiveDateTime, String),
    /// Wall time wherever the reader is (no zone; kept when an event written so is edited).
    Floating(NaiveDateTime),
}

impl Time {
    /// A local wall-clock time, written as the UTC moment it is now (None in a DST gap).
    pub fn local(t: NaiveDateTime) -> Option<Time> {
        Local.from_local_datetime(&t).earliest().map(|l| Time::Utc(l.with_timezone(&Utc).naive_utc()))
    }

    fn is_day(&self) -> bool {
        matches!(self, Time::Day(_))
    }

    /// The local wall time it reads as (what the parser makes of it).
    fn wall(&self) -> NaiveDateTime {
        match self {
            Time::Day(d) => d.and_time(NaiveTime::MIN),
            Time::Utc(t) => Utc.from_utc_datetime(t).with_timezone(&Local).naive_local(),
            Time::Zoned(t, _) | Time::Floating(t) => *t,
        }
    }

    fn shifted(&self, by: Duration) -> Time {
        match self {
            Time::Day(d) => Time::Day((d.and_time(NaiveTime::MIN) + by).date()),
            Time::Utc(t) => Time::Utc(*t + by),
            Time::Zoned(t, z) => Time::Zoned(*t + by, z.clone()),
            Time::Floating(t) => Time::Floating(*t + by),
        }
    }

    /// The content line for `name` ("DTSTART", "DTEND").
    fn line(&self, name: &str) -> String {
        match self {
            Time::Day(d) => format!("{name};VALUE=DATE:{}", d.format("%Y%m%d")),
            Time::Utc(t) => format!("{name}:{}", t.format("%Y%m%dT%H%M%SZ")),
            Time::Zoned(t, z) => format!("{name};TZID={}:{}", param(z), t.format("%Y%m%dT%H%M%S")),
            Time::Floating(t) => format!("{name}:{}", t.format("%Y%m%dT%H%M%S")),
        }
    }
}

/// A parameter value: quoted when it holds a separator.
fn param(v: &str) -> String {
    let clean: String = v.chars().filter(|c| *c != '"' && !c.is_control()).collect();
    if clean.contains([';', ':', ',']) {
        format!("\"{clean}\"")
    } else {
        clean
    }
}

/// A TEXT value escaped (backslash, semicolon, comma, line breaks).
pub fn escape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Folds a content line at 75 octets (never inside a UTF-8 character), CRLF line ends.
fn fold(line: &str, out: &mut String) {
    let mut width = 0;
    for c in line.chars() {
        let n = c.len_utf8();
        if width + n > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += n;
    }
    out.push_str("\r\n");
}

fn stamp(now: NaiveDateTime) -> String {
    now.format("%Y%m%dT%H%M%SZ").to_string()
}

/// What a new event holds.
#[derive(Clone, Debug, PartialEq)]
pub struct NewEvent {
    pub title: String,
    pub start: Time,
    /// None: an hour for a timed event, the day for an all-day one.
    pub end: Option<Time>,
    pub place: String,
    pub notes: String,
}

/// A new UID: the time, the process and a counter, so two made in one second differ.
pub fn new_uid() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let n = N.fetch_add(1, Ordering::Relaxed);
    format!("{t:x}-{:x}-{n:x}@os", std::process::id())
}

/// The end an event gets when none is given: an hour later, or the next day.
fn default_end(start: &Time) -> Time {
    match start {
        Time::Day(d) => Time::Day(d.succ_opt().unwrap_or(*d)),
        t => t.shifted(Duration::hours(1)),
    }
}

/// Checks a start and end: the same kind, the end after the start.
fn check_span(start: &Time, end: &Time) -> Result<(), String> {
    if start.is_day() != end.is_day() {
        return Err("start and end must both be days (all day) or both be times".into());
    }
    if end.wall() <= start.wall() && !(start.is_day() && end.wall() == start.wall()) {
        return Err("the end must be after the start".into());
    }
    Ok(())
}

/// A whole .ics file for a new event (`now`, in UTC, stamps it).
pub fn write(uid: &str, ev: &NewEvent, now: NaiveDateTime) -> Result<String, String> {
    let title = ev.title.trim();
    if title.is_empty() {
        return Err("an event needs a title".into());
    }
    let mut end = ev.end.clone().unwrap_or_else(|| default_end(&ev.start));
    // An all-day event's end day is exclusive: "the 10th to the 10th" is the 10th.
    if let (Time::Day(s), Time::Day(e)) = (&ev.start, &end) {
        if e <= s {
            end = default_end(&ev.start);
        }
    }
    check_span(&ev.start, &end)?;
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".into(),
        "PRODID:-//os//calendar//EN".into(),
        "BEGIN:VEVENT".into(),
        format!("UID:{uid}"),
        format!("DTSTAMP:{}", stamp(now)),
        format!("CREATED:{}", stamp(now)),
        format!("LAST-MODIFIED:{}", stamp(now)),
        ev.start.line("DTSTART"),
        end.line("DTEND"),
        format!("SUMMARY:{}", escape(title)),
    ];
    if !ev.place.trim().is_empty() {
        lines.push(format!("LOCATION:{}", escape(ev.place.trim())));
    }
    if !ev.notes.trim().is_empty() {
        lines.push(format!("DESCRIPTION:{}", escape(ev.notes.trim())));
    }
    lines.extend(["END:VEVENT".to_string(), "END:VCALENDAR".into()]);
    let mut out = String::new();
    for l in &lines {
        fold(l, &mut out);
    }
    Ok(out)
}

/// What an edit changes; None leaves a property as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    pub title: Option<String>,
    pub start: Option<Time>,
    pub end: Option<Time>,
    /// Some(""): remove it.
    pub place: Option<String>,
    pub notes: Option<String>,
}

/// The event `uid` of `text` with `changes` applied to its master VEVENT; every other line stays.
/// A repeating event keeps its time (moving a series is refused, not guessed). A new start given in
/// UTC is written in the zone the event was written in (read as local wall time, like the reader does).
pub fn edit(text: &str, uid: &str, changes: &Changes, now: NaiveDateTime) -> Result<String, String> {
    let lines = unfold(text);
    // The master VEVENT: the block with this UID and no RECURRENCE-ID.
    let mut blocks: Vec<(usize, usize)> = Vec::new();
    let mut open = None;
    for (i, l) in lines.iter().enumerate() {
        match l.trim().to_ascii_uppercase().as_str() {
            "BEGIN:VEVENT" => open = Some(i),
            "END:VEVENT" => blocks.extend(open.take().map(|s| (s, i))),
            _ => {}
        }
    }
    let props = |(s, e): (usize, usize)| -> Vec<(usize, String, String, String)> {
        let mut nested = 0usize;
        let mut out = Vec::new();
        for i in s + 1..e {
            let up = lines[i].trim().to_ascii_uppercase();
            if up.starts_with("BEGIN:") {
                nested += 1;
            } else if up.starts_with("END:") {
                nested = nested.saturating_sub(1);
            } else if nested == 0 {
                if let Some((n, p, v)) = split_line(&lines[i]) {
                    out.push((i, n, p.to_string(), v.to_string()));
                }
            }
        }
        out
    };
    let master = blocks
        .iter()
        .copied()
        .find(|b| {
            let p = props(*b);
            p.iter().any(|(_, n, _, v)| n == "UID" && v.trim() == uid) && !p.iter().any(|(_, n, _, _)| n == "RECURRENCE-ID")
        })
        .ok_or_else(|| format!("there is no event {uid} in this file"))?;
    let found = props(master);
    let get = |name: &str| found.iter().find(|(_, n, _, _)| n == name);
    let recurring = get("RRULE").is_some() || get("RDATE").is_some();
    if recurring && (changes.start.is_some() || changes.end.is_some()) {
        return Err("this event repeats; its time cannot be changed here (title, place and notes can)".into());
    }
    let mut set: Vec<(&str, Option<String>)> = Vec::new();
    if let Some(t) = &changes.title {
        let t = t.trim();
        if t.is_empty() {
            return Err("an event needs a title".into());
        }
        set.push(("SUMMARY", Some(format!("SUMMARY:{}", escape(t)))));
    }
    for (name, v) in [("LOCATION", &changes.place), ("DESCRIPTION", &changes.notes)] {
        if let Some(v) = v {
            set.push((name, (!v.trim().is_empty()).then(|| format!("{name}:{}", escape(v.trim())))));
        }
    }
    if changes.start.is_some() || changes.end.is_some() {
        let old_start = get("DTSTART").and_then(|(_, _, p, v)| Some((when(v, p)?, read_time(p, v)?)));
        let old_end = get("DTEND").and_then(|(_, _, p, v)| read_time(p, v));
        let old_len = match (&old_start, &old_end, get("DURATION")) {
            (Some((_, s)), Some(e), _) if s.is_day() == e.is_day() => Some(e.wall() - s.wall()),
            (_, _, Some((_, _, _, v))) => duration(v),
            _ => None,
        };
        // A new start in the zone the event was written in keeps its TZID.
        let start = match (&changes.start, &old_start) {
            (Some(Time::Utc(t)), Some((_, Time::Zoned(_, zone)))) => Time::Zoned(Utc.from_utc_datetime(t).with_timezone(&Local).naive_local(), zone.clone()),
            (Some(Time::Utc(t)), Some((_, Time::Floating(_)))) => Time::Floating(Utc.from_utc_datetime(t).with_timezone(&Local).naive_local()),
            (Some(t), _) => t.clone(),
            (None, Some((_, t))) => t.clone(),
            (None, None) => return Err("the event has no start to keep".into()),
        };
        let same_kind = old_start.as_ref().is_some_and(|(_, s)| s.is_day() == start.is_day());
        let end = match &changes.end {
            Some(e) => e.clone(),
            // Moved: it keeps its length (when it is still the same kind of event).
            None => match old_len.filter(|_| same_kind).filter(|l| *l > Duration::zero()) {
                Some(len) => start.shifted(len),
                None => default_end(&start),
            },
        };
        check_span(&start, &end)?;
        set.push(("DTSTART", Some(start.line("DTSTART"))));
        set.push(("DTEND", Some(end.line("DTEND"))));
        set.push(("DURATION", None));
    }
    if set.is_empty() {
        return Err("nothing to change".into());
    }
    let seq = get("SEQUENCE").and_then(|(_, _, _, v)| v.trim().parse::<u32>().ok()).unwrap_or(0) + 1;
    set.push(("SEQUENCE", Some(format!("SEQUENCE:{seq}"))));
    set.push(("DTSTAMP", Some(format!("DTSTAMP:{}", stamp(now)))));
    set.push(("LAST-MODIFIED", Some(format!("LAST-MODIFIED:{}", stamp(now)))));

    let replaced: HashSet<usize> = found.iter().filter(|(_, n, _, _)| set.iter().any(|(s, _)| s == n)).map(|(i, _, _, _)| *i).collect();
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        if replaced.contains(&i) {
            continue;
        }
        if i == master.1 {
            // The new values go last in the block, before END:VEVENT.
            for (_, line) in &set {
                if let Some(line) = line {
                    fold(line, &mut out);
                }
            }
        }
        fold(l, &mut out);
    }
    Ok(out)
}

/// A DTSTART/DTEND value as a [`Time`] (its TZID kept).
fn read_time(params: &str, v: &str) -> Option<Time> {
    let v = v.trim();
    let upper = params.to_ascii_uppercase();
    if (upper.contains("VALUE=DATE") && !upper.contains("VALUE=DATE-TIME")) || v.len() == 8 {
        return NaiveDate::parse_from_str(v.get(..8)?, "%Y%m%d").ok().map(Time::Day);
    }
    let naive = NaiveDateTime::parse_from_str(v.get(..15)?, "%Y%m%dT%H%M%S").ok()?;
    if v.ends_with('Z') {
        return Some(Time::Utc(naive));
    }
    let tzid = params.split(';').find_map(|p| {
        let (k, val) = p.split_once('=')?;
        k.trim().eq_ignore_ascii_case("TZID").then(|| val.trim().trim_matches('"').to_string())
    });
    Some(match tzid {
        Some(z) => Time::Zoned(naive, z),
        // Floating time: wall time wherever the reader is; kept as wall time.
        None => Time::Floating(naive),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }
    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }
    fn now() -> NaiveDateTime {
        d(2026, 12, 6).and_time(t(12, 0))
    }
    fn read(text: &str, from: NaiveDate, to: NaiveDate) -> Vec<Event> {
        let mut out = Vec::new();
        events(text, from, to, Some("acct/work"), &mut out);
        out.sort_by_key(|e| e.start());
        out
    }

    #[test]
    fn single_all_day_and_folded() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261204T150000\r\nSUMMARY:Dentist\\, Dr. A\r\n  (bring card)\r\nLOCATION:Kadıköy\r\nBEGIN:VALARM\r\nDTSTART:20200101T000000\r\nEND:VALARM\r\nEND:VEVENT\r\n\
                   BEGIN:VEVENT\r\nUID:b\r\nDTSTART;VALUE=DATE:20261230\r\nDTEND;VALUE=DATE:20270102\r\nSUMMARY:Trip\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let mut out = Vec::new();
        events(ics, d(2026, 11, 30), d(2027, 1, 10), None, &mut out);
        out.sort_by_key(|e| e.day);
        assert_eq!((out[0].day, out[0].time, out[0].title.as_str(), out[0].place.as_str()), (d(2026, 12, 4), Some(t(15, 0)), "Dentist, Dr. A (bring card)", "Kadıköy"));
        assert_eq!(out[0].origin, None, "a read-only source has no origin");
        let trip: Vec<NaiveDate> = out.iter().filter(|e| e.title == "Trip").map(|e| e.day).collect();
        assert_eq!(trip, vec![d(2026, 12, 30), d(2026, 12, 31), d(2027, 1, 1)], "DTEND of an all-day event is exclusive");
    }

    #[test]
    fn recurrence_with_exceptions_and_moved_instances() {
        let ics = "BEGIN:VEVENT\nUID:s\nDTSTART:20261102T093000\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;UNTIL=20261231T000000Z\nEXDATE:20261209T093000\nSUMMARY:Standup\nEND:VEVENT\n\
                   BEGIN:VEVENT\nUID:s\nRECURRENCE-ID:20261207T093000\nDTSTART:20261208T100000\nSUMMARY:Standup (moved)\nEND:VEVENT\n";
        let out = read(ics, d(2026, 12, 1), d(2026, 12, 13));
        let days: Vec<(NaiveDate, &str)> = out.iter().map(|e| (e.day, e.title.as_str())).collect();
        assert_eq!(days, vec![(d(2026, 12, 2), "Standup"), (d(2026, 12, 8), "Standup (moved)")]);
        assert!(out.iter().all(|e| e.origin.as_ref().is_some_and(|o| o.recurring && o.uid == "s")));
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
    fn durations_and_ends() {
        assert_eq!(duration("PT1H30M"), Some(Duration::minutes(90)));
        assert_eq!(duration("P1W"), Some(Duration::days(7)));
        assert_eq!(duration("-PT15M"), Some(Duration::minutes(-15)));
        assert_eq!(duration("1H"), None);
        let ics = "BEGIN:VEVENT\nUID:x\nDTSTART:20261210T090000\nDURATION:PT45M\nSUMMARY:Call\nEND:VEVENT\n";
        let out = read(ics, d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!(out[0].end, Some(d(2026, 12, 10).and_time(t(9, 45))));
    }

    #[test]
    fn written_all_day_round_trips() {
        let ev = NewEvent { title: "Holiday".into(), start: Time::Day(d(2026, 12, 24)), end: Some(Time::Day(d(2026, 12, 26))), place: String::new(), notes: String::new() };
        let text = write("u1@os", &ev, now()).unwrap();
        assert!(text.contains("DTSTART;VALUE=DATE:20261224\r\n") && text.contains("DTEND;VALUE=DATE:20261226\r\n"), "{text}");
        assert!(text.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n") && text.contains("DTSTAMP:20261206T120000Z"));
        let out = read(&text, d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!(out.iter().map(|e| e.day).collect::<Vec<_>>(), vec![d(2026, 12, 24), d(2026, 12, 25)]);
        assert!(out.iter().all(|e| e.time.is_none() && e.title == "Holiday"));
        assert_eq!(out[0].origin, Some(Origin { calendar: "acct/work".into(), uid: "u1@os".into(), recurring: false }));
        // The same day as start and end means that one day.
        let one = NewEvent { end: Some(Time::Day(d(2026, 12, 24))), ..ev };
        assert_eq!(read(&write("u2", &one, now()).unwrap(), d(2026, 12, 1), d(2026, 12, 31)).len(), 1);
    }

    #[test]
    fn written_timed_round_trips_in_utc_and_with_a_tzid() {
        let at = d(2026, 12, 10).and_time(t(9, 30));
        let ev = NewEvent { title: "Review, part 2; notes\\here".into(), start: Time::local(at).unwrap(), end: None, place: "Room 4".into(), notes: "line one\nline two".into() };
        let text = write("u3@os", &ev, now()).unwrap();
        assert!(text.contains("SUMMARY:Review\\, part 2\\; notes\\\\here\r\n"), "{text}");
        assert!(text.contains("DESCRIPTION:line one\\nline two\r\n"));
        assert!(text.lines().any(|l| l.starts_with("DTSTART:") && l.ends_with('Z')));
        let out = read(&text, d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].day, out[0].time), (d(2026, 12, 10), Some(t(9, 30))), "UTC reads back as the local time it was");
        assert_eq!(out[0].end, Some(at + Duration::hours(1)), "an hour when no end is given");
        assert_eq!(out[0].title, "Review, part 2; notes\\here");
        assert_eq!(out[0].place, "Room 4");

        let zoned = NewEvent { title: "Call".into(), start: Time::Zoned(at, "Europe/Istanbul".into()), end: Some(Time::Zoned(at + Duration::minutes(30), "Europe/Istanbul".into())), place: String::new(), notes: String::new() };
        let text = write("u4", &zoned, now()).unwrap();
        assert!(text.contains("DTSTART;TZID=Europe/Istanbul:20261210T093000\r\n"), "{text}");
        let out = read(&text, d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!((out[0].day, out[0].time, out[0].end), (d(2026, 12, 10), Some(t(9, 30)), Some(at + Duration::minutes(30))));
    }

    #[test]
    fn writing_refuses_what_is_not_an_event() {
        let at = d(2026, 12, 10).and_time(t(9, 30));
        let base = NewEvent { title: "x".into(), start: Time::Utc(at), end: None, place: String::new(), notes: String::new() };
        assert!(write("u", &NewEvent { title: "  ".into(), ..base.clone() }, now()).is_err());
        assert!(write("u", &NewEvent { end: Some(Time::Utc(at - Duration::hours(1))), ..base.clone() }, now()).is_err());
        assert!(write("u", &NewEvent { end: Some(Time::Day(d(2026, 12, 11))), ..base }, now()).is_err(), "mixed kinds");
    }

    #[test]
    fn long_lines_fold_at_75_octets_without_splitting_characters() {
        let title = "ğ".repeat(100);
        let ev = NewEvent { title: title.clone(), start: Time::Day(d(2026, 12, 1)), end: None, place: String::new(), notes: String::new() };
        let text = write("u", &ev, now()).unwrap();
        assert!(text.split("\r\n").all(|l| l.len() <= 75));
        assert_eq!(read(&text, d(2026, 12, 1), d(2026, 12, 1))[0].title, title);
    }

    #[test]
    fn an_edit_changes_only_what_it_is_given() {
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Other//EN\r\nBEGIN:VTIMEZONE\r\nTZID:Europe/Istanbul\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTAMP:20261101T000000Z\r\nSEQUENCE:2\r\n\
                   DTSTART;TZID=Europe/Istanbul:20261210T090000\r\nDTEND;TZID=Europe/Istanbul:20261210T100000\r\nSUMMARY:Old\r\nLOCATION:Office\r\nX-OTHER-APP:keep me\r\nATTENDEE;CN=Ayşe:mailto:a@example.org\r\n\
                   BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nDESCRIPTION:alarm text\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let changed = edit(ics, "e1", &Changes { title: Some("New".into()), place: Some(String::new()), ..Default::default() }, now()).unwrap();
        for keep in ["X-OTHER-APP:keep me", "ATTENDEE;CN=Ayşe:mailto:a@example.org", "TRIGGER:-PT15M", "DESCRIPTION:alarm text", "PRODID:-//Other//EN", "DTSTART;TZID=Europe/Istanbul:20261210T090000"] {
            assert!(changed.contains(keep), "{keep} kept: {changed}");
        }
        assert!(changed.contains("SUMMARY:New") && !changed.contains("SUMMARY:Old") && !changed.contains("LOCATION"));
        assert!(changed.contains("SEQUENCE:3") && changed.contains("LAST-MODIFIED:20261206T120000Z") && !changed.contains("DTSTAMP:20261101"));
        // Moved: the zone is kept and the hour-long length too.
        let at = d(2026, 12, 11).and_time(t(14, 0));
        let moved = edit(&changed, "e1", &Changes { start: Time::local(at), ..Default::default() }, now()).unwrap();
        assert!(moved.contains("DTSTART;TZID=Europe/Istanbul:20261211T140000") && moved.contains("DTEND;TZID=Europe/Istanbul:20261211T150000"), "{moved}");
        let out = read(&moved, d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!((out.len(), out[0].day, out[0].time, out[0].title.as_str()), (1, d(2026, 12, 11), Some(t(14, 0)), "New"));
        // To an all-day event: a day long.
        let day = edit(&moved, "e1", &Changes { start: Some(Time::Day(d(2026, 12, 12))), ..Default::default() }, now()).unwrap();
        assert!(day.contains("DTSTART;VALUE=DATE:20261212") && day.contains("DTEND;VALUE=DATE:20261213"), "{day}");
        assert!(edit(ics, "nope", &Changes { title: Some("x".into()), ..Default::default() }, now()).is_err());
        assert!(edit(ics, "e1", &Changes::default(), now()).is_err());
    }

    #[test]
    fn an_edit_of_a_series_keeps_its_rule_and_instances_and_refuses_moving_it() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:s\nDTSTART:20261102T093000\nRRULE:FREQ=WEEKLY;BYDAY=MO\nSUMMARY:Standup\nEND:VEVENT\n\
                   BEGIN:VEVENT\nUID:s\nRECURRENCE-ID:20261207T093000\nDTSTART:20261208T100000\nSUMMARY:Standup (moved)\nEND:VEVENT\nEND:VCALENDAR\n";
        let changed = edit(ics, "s", &Changes { title: Some("Daily sync".into()), ..Default::default() }, now()).unwrap();
        assert!(changed.contains("RRULE:FREQ=WEEKLY;BYDAY=MO") && changed.contains("SUMMARY:Standup (moved)") && changed.contains("RECURRENCE-ID:20261207T093000"));
        let out = read(&changed, d(2026, 12, 1), d(2026, 12, 20));
        let got: Vec<(NaiveDate, &str)> = out.iter().map(|e| (e.day, e.title.as_str())).collect();
        assert_eq!(got, vec![(d(2026, 12, 8), "Standup (moved)"), (d(2026, 12, 14), "Daily sync")]);
        let err = edit(ics, "s", &Changes { start: Some(Time::Day(d(2026, 12, 1))), ..Default::default() }, now()).unwrap_err();
        assert!(err.contains("repeats"), "{err}");
    }

    #[test]
    fn uids_and_summary() {
        let ics = "BEGIN:VEVENT\nUID:s\nDTSTART:20261102T093000\nRRULE:FREQ=DAILY\nSUMMARY:A\nEND:VEVENT\nBEGIN:VEVENT\nUID:s\nRECURRENCE-ID:20261103T093000\nDTSTART:20261103T100000\nSUMMARY:B\nEND:VEVENT\n";
        assert_eq!(uids(ics), vec!["s".to_string()]);
        let (title, start, rec) = summary(ics, "s").unwrap();
        assert_eq!((title.as_str(), start.day, rec), ("A", d(2026, 11, 2), true));
    }
}
