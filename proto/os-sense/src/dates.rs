//! Dates, times, relative days (English + Turkish).

use crate::{fold, next_char, Entity, Kind, Value};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Weekday};
use regex::Captures;

const TIME_CORE: &str = r"(?:(?P<h12>1[0-2]|0?[1-9])(?::(?P<m12>[0-5]\d))?[ \t]*(?P<ap>[ap])\.?m\b|(?P<h24>[01]?\d|2[0-3]):(?P<m24>[0-5]\d)(?::[0-5]\d)?\b)";
const WEEKDAYS: &str = r"monday|tuesday|wednesday|thursday|friday|saturday|sunday|pazartesi|sal[ıiI]|[çc]ar[şs]amba|per[şs]embe|cumartesi|cuma|pazar";

fn time_from(c: &Captures) -> Option<NaiveTime> {
    let num = |n: &str| c.name(n).and_then(|m| m.as_str().parse::<u32>().ok());
    if c.name("h12").is_some() {
        let pm = c.name("ap")?.as_str().eq_ignore_ascii_case("p");
        NaiveTime::from_hms_opt(num("h12")? % 12 + if pm { 12 } else { 0 }, num("m12").unwrap_or(0), 0)
    } else if c.name("h24").is_some() {
        NaiveTime::from_hms_opt(num("h24")?, num("m24")?, 0)
    } else {
        NaiveTime::from_hms_opt(num("hs")?, 0, 0)
    }
}

fn month_of(word: &str) -> Option<u32> {
    Some(match fold(word).as_str() {
        "ocak" | "january" | "jan" => 1,
        "subat" | "february" | "feb" => 2,
        "mart" | "march" | "mar" => 3,
        "nisan" | "april" | "apr" => 4,
        "mayis" | "may" => 5,
        "haziran" | "june" | "jun" => 6,
        "temmuz" | "july" | "jul" => 7,
        "agustos" | "august" | "aug" => 8,
        "eylul" | "september" | "sept" | "sep" => 9,
        "ekim" | "october" | "oct" => 10,
        "kasim" | "november" | "nov" => 11,
        "aralik" | "december" | "dec" => 12,
        _ => return None,
    })
}

fn weekday_of(word: &str) -> Option<Weekday> {
    Some(match fold(word).as_str() {
        "monday" | "pazartesi" => Weekday::Mon,
        "tuesday" | "sali" => Weekday::Tue,
        "wednesday" | "carsamba" => Weekday::Wed,
        "thursday" | "persembe" => Weekday::Thu,
        "friday" | "cuma" => Weekday::Fri,
        "saturday" | "cumartesi" => Weekday::Sat,
        "sunday" | "pazar" => Weekday::Sun,
        _ => return None,
    })
}

fn resolve_year(today: NaiveDate, year: Option<i32>, m: u32, d: u32) -> Option<NaiveDate> {
    match year {
        Some(y) => NaiveDate::from_ymd_opt(y, m, d),
        None => {
            let c = NaiveDate::from_ymd_opt(today.year(), m, d)?;
            if c < today {
                NaiveDate::from_ymd_opt(today.year() + 1, m, d)
            } else {
                Some(c)
            }
        }
    }
}

/// Emit a date entity; a time right after it upgrades it to a datetime.
fn push(text: &str, start: usize, end: usize, date: NaiveDate, relative: bool, out: &mut Vec<Entity>) {
    let suffix = re!(format!(r"(?i)^[ \t]*(?:(?:,|@|at|saat|t)[ \t]*)?(?:{TIME_CORE}|saat[ \t]+(?P<hs>\d{{1,2}})\b)"));
    if let Some(c) = suffix.captures(&text[end..]) {
        if let Some(t) = time_from(&c) {
            let e2 = end + c.get(0).unwrap().end();
            let v = date.and_time(t).format("%Y-%m-%dT%H:%M").to_string();
            out.push(Entity::new(Kind::DateTime, text, start, e2, Value::Text(v)));
            return;
        }
    }
    let kind = if relative { Kind::RelativeDay } else { Kind::Date };
    out.push(Entity::new(kind, text, start, end, Value::Text(date.format("%Y-%m-%d").to_string())));
}

fn weekday_date(today: NaiveDate, wd: Weekday, strict: bool) -> NaiveDate {
    let mut diff = (wd.num_days_from_monday() as i64 - today.weekday().num_days_from_monday() as i64 + 7) % 7;
    if strict && diff == 0 {
        diff = 7;
    }
    today + Duration::days(diff)
}

pub fn detect(text: &str, now: NaiveDateTime, out: &mut Vec<Entity>) {
    let today = now.date();
    let cap = |c: &Captures, i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());

    // ISO 2026-12-24 (optionally followed by T15:00 / 15:00).
    for c in re!(r"\b(\d{4})-(\d{2})-(\d{2})").captures_iter(text) {
        let m = c.get(0).unwrap();
        if matches!(next_char(text, m.end()), Some(ch) if ch.is_alphanumeric() && ch != 'T' && ch != 't') {
            continue;
        }
        if let Some(d) = NaiveDate::from_ymd_opt(cap(&c, 1).unwrap() as i32, cap(&c, 2).unwrap(), cap(&c, 3).unwrap()) {
            push(text, m.start(), m.end(), d, false, out);
        }
    }

    // 12.12.2026, 12/12/2026, 12-12-2026 (day first; month first only as fallback for '/').
    for c in re!(r"\b(\d{1,2})([./-])(\d{1,2})[./-]((?:19|20)\d{2})\b").captures_iter(text) {
        let m = c.get(0).unwrap();
        let (a, b, y) = (cap(&c, 1).unwrap(), cap(&c, 3).unwrap(), cap(&c, 4).unwrap() as i32);
        let d = NaiveDate::from_ymd_opt(y, b, a)
            .or_else(|| if &c[2] == "/" { NaiveDate::from_ymd_opt(y, a, b) } else { None });
        if let Some(d) = d {
            push(text, m.start(), m.end(), d, false, out);
        }
    }

    // 5 Aralık [2026], 5th of December, 5. Dec 2026.
    for c in re!(r"(?i)\b(\d{1,2})(?:st|nd|rd|th|\.)?[ \t]+(?:of[ \t]+)?(\p{L}{3,9})\b(?:,?[ \t]+((?:19|20)\d{2})\b)?").captures_iter(text) {
        let m = c.get(0).unwrap();
        let Some(mo) = month_of(&c[2]) else { continue };
        let y = cap(&c, 3).map(|y| y as i32);
        if let Some(d) = resolve_year(today, y, mo, cap(&c, 1).unwrap()) {
            push(text, m.start(), m.end(), d, false, out);
        }
    }

    // December 5, 2026 / Dec 5th / Aralık 5.
    for c in re!(r"(?i)\b(\p{L}{3,9})\b\.?[ \t]+(\d{1,2})(?:st|nd|rd|th)?\b(?:,?[ \t]+((?:19|20)\d{2})\b)?").captures_iter(text) {
        let m = c.get(0).unwrap();
        let Some(mo) = month_of(&c[1]) else { continue };
        if next_char(text, m.end()) == Some(':') || text[..m.start()].trim_end().ends_with(|ch: char| ch.is_ascii_digit()) {
            continue;
        }
        let y = cap(&c, 3).map(|y| y as i32);
        if let Some(d) = resolve_year(today, y, mo, cap(&c, 2).unwrap()) {
            push(text, m.start(), m.end(), d, false, out);
        }
    }

    // today / tomorrow / yesterday / bugün / yarın / dün / öbür gün.
    for c in re!(r"(?i)\b(day after tomorrow|tomorrow|yesterday|today|tonight|[öo]b[üu]r g[üu]n|bug[üu]n|yar[ıi]n|d[üu]n)\b").captures_iter(text) {
        let m = c.get(0).unwrap();
        let off = match fold(&c[1]).as_str() {
            "yesterday" | "dun" => -1,
            "tomorrow" | "yarin" => 1,
            "day after tomorrow" | "obur gun" => 2,
            _ => 0,
        };
        push(text, m.start(), m.end(), today + Duration::days(off), true, out);
    }

    // [next|this|gelecek|bu] weekday. A bare weekday name ("Agenda for Friday") is a title word more
    // often than a date: it counts only with a modifier, a time, a preposition before it (on, by,
    // until...) or a Turkish "günü"/"saat" after it.
    for c in re!(format!(r"(?i)\b(?:(next|this|coming|gelecek|haftaya|[öo]n[üu]m[üu]zdeki|bu)[ \t]+)?({WEEKDAYS})\b")).captures_iter(text) {
        let m = c.get(0).unwrap();
        let Some(wd) = weekday_of(&c[2]) else { continue };
        let strict = c.get(1).is_some_and(|p| matches!(fold(p.as_str()).as_str(), "next" | "coming" | "gelecek" | "haftaya" | "onumuzdeki"));
        let before = out.len();
        push(text, m.start(), m.end(), weekday_date(today, wd, strict), true, out);
        let qualified = c.get(1).is_some()
            || out.last().is_some_and(|e| e.kind == Kind::DateTime)
            || re!(r"(?i)\b(?:on|by|until|till|before|after|from|at)[ \t]+$").is_match(&text[..m.start()])
            || re!(r"(?i)^[ \t]+(?:g[üu]n[üu]|g[üu]n|ak[şs]am[ıi]|sabah[ıi]|saat)\b").is_match(&text[m.end()..]);
        if !qualified {
            out.truncate(before);
        }
    }

    // in 3 days / 2 weeks, 3 gün sonra / 2 hafta sonra.
    for c in re!(r"(?i)\bin[ \t]+(\d{1,3})[ \t]+(day|days|week|weeks)\b").captures_iter(text) {
        let m = c.get(0).unwrap();
        let n = cap(&c, 1).unwrap() as i64 * if c[2].to_ascii_lowercase().starts_with('w') { 7 } else { 1 };
        push(text, m.start(), m.end(), today + Duration::days(n), true, out);
    }
    for c in re!(r"(?i)\b(\d{1,3})[ \t]+(g[üu]n|hafta)[ \t]+sonra\b").captures_iter(text) {
        let m = c.get(0).unwrap();
        let n = cap(&c, 1).unwrap() as i64 * if fold(&c[2]) == "hafta" { 7 } else { 1 };
        push(text, m.start(), m.end(), today + Duration::days(n), true, out);
    }

    // Standalone times: 3pm, 3:30 pm, 15:00, saat 15.
    for c in re!(format!(r"(?i)\b(?:(?:saat[ \t]+)?{TIME_CORE}|saat[ \t]+(?P<hs>\d{{1,2}})\b)")).captures_iter(text) {
        let m = c.get(0).unwrap();
        if let Some(t) = time_from(&c) {
            out.push(Entity::new(Kind::Time, text, m.start(), m.end(), Value::Text(t.format("%H:%M").to_string())));
        }
    }
}
