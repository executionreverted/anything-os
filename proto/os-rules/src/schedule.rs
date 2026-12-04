//! Time: wall-clock times ("09:00"), day sets (weekdays, weekends, "mon,wed"), cron-lite expressions
//! and the next instant each one names in a time zone. Every function takes the zone as a parameter
//! (chrono's `Local` in the shell, a fixed DST zone in the tests), so the math is testable offline.
//!
//! DST: a wall time that does not exist (the hour skipped in spring) runs at the first minute that
//! exists after it; a wall time that happens twice (the hour repeated in autumn) runs once, at the
//! first of the two.
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Timelike, Weekday};
use serde_json::{json, Value};

/// A wall-clock time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Clock {
    pub h: u8,
    pub m: u8,
}

impl Clock {
    /// "9:00", "09:00", "21:30" (24-hour).
    pub fn parse(s: &str) -> Result<Clock, String> {
        let bad = || format!("\"{s}\" is not a time (HH:MM, 24-hour)");
        let (h, m) = s.trim().split_once(':').ok_or_else(bad)?;
        if h.is_empty() || h.len() > 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let (h, m): (u8, u8) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
        if h > 23 || m > 59 {
            return Err(bad());
        }
        Ok(Clock { h, m })
    }

    pub fn minutes(self) -> u32 {
        self.h as u32 * 60 + self.m as u32
    }

    pub fn text(self) -> String {
        format!("{:02}:{:02}", self.h, self.m)
    }
}

pub const DAY_NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const DAY_FULL: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

/// A set of weekdays: bit 0 is Monday, bit 6 Sunday.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Days(pub u8);

impl Days {
    pub const ALL: Days = Days(0b111_1111);
    pub const WEEKDAYS: Days = Days(0b001_1111);
    pub const WEEKENDS: Days = Days(0b110_0000);

    /// Absent or null: every day. A string ("daily", "weekdays", "weekends", "mon", "mon,wed") or a list
    /// of day names.
    pub fn parse(v: &Value) -> Result<Days, String> {
        let one = |s: &str| -> Result<Days, String> {
            let s = s.trim().to_lowercase();
            match s.as_str() {
                "daily" | "every day" | "everyday" | "all" => Ok(Days::ALL),
                "weekdays" | "weekday" | "workdays" => Ok(Days::WEEKDAYS),
                "weekends" | "weekend" => Ok(Days::WEEKENDS),
                _ => DAY_NAMES
                    .iter()
                    .zip(DAY_FULL)
                    .position(|(short, full)| s == *short || s == full)
                    .map(|i| Days(1 << i))
                    .ok_or_else(|| format!("\"{s}\" is not a day (mon..sun, weekdays, weekends, daily)")),
            }
        };
        let days = match v {
            Value::Null => Days::ALL,
            Value::String(s) => s.split(',').filter(|p| !p.trim().is_empty()).try_fold(Days(0), |acc, p| one(p).map(|d| Days(acc.0 | d.0)))?,
            Value::Array(list) => list.iter().try_fold(Days(0), |acc, p| match p.as_str() {
                Some(s) => one(s).map(|d| Days(acc.0 | d.0)),
                None => Err("days: a list of day names".to_string()),
            })?,
            _ => return Err("days: \"weekdays\", \"weekends\", \"daily\" or a list of day names".into()),
        };
        if days.0 == 0 {
            return Err("days: no day given".into());
        }
        Ok(days)
    }

    pub fn has(self, d: Weekday) -> bool {
        self.0 & (1 << d.num_days_from_monday()) != 0
    }

    pub fn to_json(self) -> Value {
        match self {
            Days::ALL => json!("daily"),
            Days::WEEKDAYS => json!("weekdays"),
            Days::WEEKENDS => json!("weekends"),
            Days(bits) => json!((0..7).filter(|i| bits & (1 << i) != 0).map(|i| DAY_NAMES[i]).collect::<Vec<_>>()),
        }
    }

    /// The days in order (0 = Monday).
    pub fn list(self) -> Vec<usize> {
        (0..7).filter(|i| self.0 & (1 << i) != 0).collect()
    }
}

/// A cron-lite expression: five fields (minute hour day-of-month month day-of-week) with `*`, `N`,
/// `a-b`, `*/n`, `a-b/n` and comma lists. Day of week is 0-7 (0 and 7 are Sunday) or mon..sun. As in
/// cron, when both day fields are restricted a day matches either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cron {
    pub src: String,
    minute: u64,
    hour: u32,
    dom: u32,
    month: u16,
    /// Bit 0 is Sunday.
    dow: u8,
    dom_any: bool,
    dow_any: bool,
}

fn field(s: &str, lo: u32, hi: u32, names: &[&str], what: &str) -> Result<(u64, bool), String> {
    let bad = |why: &str| format!("cron {what} \"{s}\": {why}");
    let num = |t: &str| -> Result<u32, String> {
        let t = t.to_lowercase();
        if let Some(i) = names.iter().position(|n| *n == t) {
            return Ok(i as u32);
        }
        let n: u32 = t.parse().map_err(|_| bad("not a number"))?;
        if n < lo || n > hi {
            return Err(bad(&format!("out of range {lo}-{hi}")));
        }
        Ok(n)
    };
    let mut bits = 0u64;
    let mut any = false;
    for part in s.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, st)) => (r, st.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| bad("bad step"))?),
            None => (part, 1),
        };
        let (a, b) = if range == "*" {
            any = step == 1;
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            let (a, b) = (num(a)?, num(b)?);
            if a > b {
                return Err(bad("range goes backwards"));
            }
            (a, b)
        } else {
            let a = num(range)?;
            (a, if part.contains('/') { hi } else { a })
        };
        let mut i = a;
        while i <= b {
            bits |= 1 << i;
            i += step;
        }
    }
    Ok((bits, any))
}

impl Cron {
    pub fn parse(expr: &str) -> Result<Cron, String> {
        let parts: Vec<&str> = expr.split_whitespace().collect();
        if parts.len() != 5 {
            return Err(format!("cron \"{expr}\": five fields (minute hour day month weekday)"));
        }
        let (minute, _) = field(parts[0], 0, 59, &[], "minute")?;
        let (hour, _) = field(parts[1], 0, 23, &[], "hour")?;
        let (dom, dom_any) = field(parts[2], 1, 31, &[], "day")?;
        let months = ["", "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
        let (month, _) = field(parts[3], 1, 12, &months, "month")?;
        let (dow, dow_any) = field(parts[4], 0, 7, &["sun", "mon", "tue", "wed", "thu", "fri", "sat"], "weekday")?;
        // 7 is Sunday too.
        let dow = ((dow & 0x7f) | ((dow >> 7) & 1)) as u8;
        Ok(Cron { src: parts.join(" "), minute, hour: hour as u32, dom: dom as u32, month: month as u16, dow, dom_any, dow_any })
    }

    /// The shortest gap in minutes between two instants of a day it names, across midnight too (an agent
    /// prompt may run at most every 30 minutes, so "0,1 * * * *" is refused like "*/5 * * * *").
    pub fn min_gap_minutes(&self) -> u32 {
        let times: Vec<u32> = (0..24).filter(|h| self.hour & (1 << h) != 0).flat_map(|h| (0..60).filter(|m| self.minute & (1u64 << m) != 0).map(move |m| h * 60 + m)).collect();
        let wrap = times.first().map(|f| f + 1440);
        times.windows(2).map(|w| w[1] - w[0]).chain(times.last().zip(wrap).map(|(l, f)| f - l)).min().unwrap_or(1440)
    }

    fn day_matches(&self, d: NaiveDate) -> bool {
        if self.month & (1 << d.month()) == 0 {
            return false;
        }
        let dom = self.dom & (1 << d.day()) != 0;
        let dow = self.dow & (1 << d.weekday().num_days_from_sunday()) != 0;
        match (self.dom_any, self.dow_any) {
            (true, true) => true,
            (true, false) => dow,
            (false, true) => dom,
            (false, false) => dom || dow,
        }
    }

    pub fn matches(&self, t: NaiveDateTime) -> bool {
        self.day_matches(t.date()) && self.hour & (1 << t.hour()) != 0 && self.minute & (1 << t.minute()) != 0
    }
}

/// The instant a local wall time names: a time skipped by DST moves to the first minute that exists after
/// it; a repeated one is its first occurrence.
pub fn resolve<Tz: TimeZone>(tz: &Tz, local: NaiveDateTime) -> Option<DateTime<Tz>> {
    let mut t = local;
    // DST gaps are at most a few hours.
    for _ in 0..=240 {
        match tz.from_local_datetime(&t) {
            chrono::LocalResult::Single(x) => return Some(x),
            chrono::LocalResult::Ambiguous(a, b) => return Some(if a <= b { a } else { b }),
            chrono::LocalResult::None => t += Duration::minutes(1),
        }
    }
    None
}

/// The first instant after `now` at `at` on one of `days`.
pub fn next_at<Tz: TimeZone>(now: &DateTime<Tz>, at: Clock, days: Days) -> Option<DateTime<Tz>> {
    let tz = now.timezone();
    let today = now.naive_local().date();
    (0..=8).find_map(|d| {
        let date = today + Duration::days(d);
        if !days.has(date.weekday()) {
            return None;
        }
        resolve(&tz, date.and_hms_opt(at.h as u32, at.m as u32, 0)?).filter(|t| t > now)
    })
}

/// The first instant after `now` the cron expression names (searched four years ahead: Feb 29 needs it).
pub fn next_cron<Tz: TimeZone>(now: &DateTime<Tz>, cron: &Cron) -> Option<DateTime<Tz>> {
    let tz = now.timezone();
    let start = now.naive_local();
    for d in 0..=1462 {
        let date = start.date() + Duration::days(d);
        if !cron.day_matches(date) {
            continue;
        }
        for h in 0..24u32 {
            if cron.hour & (1 << h) == 0 {
                continue;
            }
            for m in 0..60u32 {
                if cron.minute & (1 << m) == 0 {
                    continue;
                }
                let Some(local) = date.and_hms_opt(h, m, 0) else { continue };
                if let Some(t) = resolve(&tz, local).filter(|t| t > now) {
                    return Some(t);
                }
            }
        }
    }
    None
}

/// Minutes since local midnight and the weekday of an instant.
pub fn wall<Tz: TimeZone>(t: &DateTime<Tz>) -> (u32, Weekday) {
    let l = t.naive_local();
    (l.hour() * 60 + l.minute(), l.weekday())
}

/// A zone with European DST rules (UTC+1, UTC+2 from the last Sunday of March 01:00 UTC to the last
/// Sunday of October 01:00 UTC) for tests in this crate and its users.
#[doc(hidden)]
pub mod testzone {
    use chrono::{Datelike, Duration, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Weekday};

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Cet;

    fn last_sunday(year: i32, month: u32) -> NaiveDate {
        let mut d = NaiveDate::from_ymd_opt(year, month + 1, 1).expect("date") - Duration::days(1);
        while d.weekday() != Weekday::Sun {
            d -= Duration::days(1);
        }
        d
    }

    fn offset_at(utc: &NaiveDateTime) -> FixedOffset {
        let y = utc.date().year();
        let start = last_sunday(y, 3).and_hms_opt(1, 0, 0).expect("time");
        let end = last_sunday(y, 10).and_hms_opt(1, 0, 0).expect("time");
        let hours = if *utc >= start && *utc < end { 2 } else { 1 };
        FixedOffset::east_opt(hours * 3600).expect("offset")
    }

    impl TimeZone for Cet {
        type Offset = FixedOffset;

        fn from_offset(_: &FixedOffset) -> Self {
            Cet
        }

        fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<FixedOffset> {
            self.offset_from_local_datetime(&local.and_hms_opt(12, 0, 0).expect("noon"))
        }

        fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<FixedOffset> {
            // Summer time first: for a repeated wall time it is the earlier instant.
            let fits: Vec<FixedOffset> = [2, 1]
                .iter()
                .map(|h| FixedOffset::east_opt(h * 3600).expect("offset"))
                .filter(|off| offset_at(&(*local - Duration::seconds(off.local_minus_utc() as i64))) == *off)
                .collect();
            match fits.as_slice() {
                [] => LocalResult::None,
                [one] => LocalResult::Single(*one),
                [a, b, ..] => LocalResult::Ambiguous(*a, *b),
            }
        }

        fn offset_from_utc_date(&self, utc: &NaiveDate) -> FixedOffset {
            offset_at(&utc.and_hms_opt(12, 0, 0).expect("noon"))
        }

        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
            offset_at(utc)
        }
    }

    /// A local wall time in the zone (its first occurrence).
    pub fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> chrono::DateTime<Cet> {
        super::resolve(&Cet, NaiveDate::from_ymd_opt(y, mo, d).expect("date").and_hms_opt(h, mi, 0).expect("time")).expect("instant")
    }
}

#[cfg(test)]
mod tests {
    use super::testzone::{at, Cet};
    use super::*;

    fn local(t: &DateTime<Cet>) -> String {
        t.naive_local().format("%a %Y-%m-%d %H:%M").to_string()
    }

    #[test]
    fn clocks() {
        assert_eq!(Clock::parse("9:05"), Ok(Clock { h: 9, m: 5 }));
        assert_eq!(Clock::parse("23:59").map(Clock::text), Ok("23:59".into()));
        for bad in ["24:00", "9", "9:5", "12:60", "ab:cd", "", "-1:00", "123:00"] {
            assert!(Clock::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn day_sets() {
        assert_eq!(Days::parse(&Value::Null), Ok(Days::ALL));
        assert_eq!(Days::parse(&json!("weekdays")), Ok(Days::WEEKDAYS));
        assert_eq!(Days::parse(&json!("Mon, wed")), Ok(Days(0b101)));
        assert_eq!(Days::parse(&json!(["saturday", "sun"])), Ok(Days::WEEKENDS));
        assert!(Days::parse(&json!("someday")).is_err());
        assert!(Days::parse(&json!([])).is_err());
        assert!(Days::parse(&json!(3)).is_err());
        assert_eq!(Days(0b101).to_json(), json!(["mon", "wed"]));
        assert_eq!(Days::WEEKENDS.to_json(), json!("weekends"));
        assert!(Days::WEEKDAYS.has(Weekday::Fri) && !Days::WEEKDAYS.has(Weekday::Sat));
    }

    #[test]
    fn next_time_on_weekdays() {
        let nine = Clock { h: 9, m: 0 };
        // Friday 2026-12-04 08:00: today at nine.
        assert_eq!(local(&next_at(&at(2026, 12, 4, 8, 0), nine, Days::WEEKDAYS).unwrap()), "Fri 2026-12-04 09:00");
        // Friday 09:00 exactly: already now, so Monday.
        assert_eq!(local(&next_at(&at(2026, 12, 4, 9, 0), nine, Days::WEEKDAYS).unwrap()), "Mon 2026-12-07 09:00");
        // Saturday: Monday.
        assert_eq!(local(&next_at(&at(2026, 12, 5, 7, 0), nine, Days::WEEKDAYS).unwrap()), "Mon 2026-12-07 09:00");
        // Weekends from Monday: Saturday.
        assert_eq!(local(&next_at(&at(2026, 12, 7, 10, 0), nine, Days::WEEKENDS).unwrap()), "Sat 2026-12-12 09:00");
        // One day a week, just past it: a week later.
        let wed = Days::parse(&json!("wed")).unwrap();
        assert_eq!(local(&next_at(&at(2026, 12, 9, 9, 1), nine, wed).unwrap()), "Wed 2026-12-16 09:00");
    }

    #[test]
    fn dst_spring_gap_and_autumn_repeat() {
        // 2026-03-29: 02:00 local jumps to 03:00. A rule at 02:30 runs at 03:00 that day.
        let t = next_at(&at(2026, 3, 29, 0, 0), Clock { h: 2, m: 30 }, Days::ALL).unwrap();
        assert_eq!(local(&t), "Sun 2026-03-29 03:00");
        // 09:00 on the DST day is still 09:00 local, 23 hours after the previous 09:00.
        let before = at(2026, 3, 28, 9, 0);
        let next = next_at(&before, Clock { h: 9, m: 0 }, Days::ALL).unwrap();
        assert_eq!(local(&next), "Sun 2026-03-29 09:00");
        assert_eq!((next.clone() - before).num_hours(), 23);
        // 2026-10-25: 03:00 local goes back to 02:00, so 02:30 happens twice; the rule runs once.
        let first = next_at(&at(2026, 10, 25, 0, 0), Clock { h: 2, m: 30 }, Days::ALL).unwrap();
        assert_eq!(first.offset().local_minus_utc(), 7200, "the first 02:30 (summer time)");
        let again = next_at(&first, Clock { h: 2, m: 30 }, Days::ALL).unwrap();
        assert_eq!(local(&again), "Mon 2026-10-26 02:30", "not the second 02:30 of the same night");
        // A day of 25 hours.
        let nine = at(2026, 10, 24, 9, 0);
        assert_eq!((next_at(&nine, Clock { h: 9, m: 0 }, Days::ALL).unwrap() - nine).num_hours(), 25);
    }

    #[test]
    fn cron_lite() {
        let c = Cron::parse("0 9 * * 1-5").unwrap();
        assert_eq!(local(&next_cron(&at(2026, 12, 4, 9, 30), &c).unwrap()), "Mon 2026-12-07 09:00");
        let c = Cron::parse("*/15 * * * *").unwrap();
        assert_eq!(local(&next_cron(&at(2026, 12, 4, 9, 31), &c).unwrap()), "Fri 2026-12-04 09:45");
        let c = Cron::parse("30 22 * * sun,7").unwrap();
        assert_eq!(local(&next_cron(&at(2026, 12, 4, 0, 0), &c).unwrap()), "Sun 2026-12-06 22:30");
        // Both day fields restricted: either matches (the 1st, or any Monday).
        let c = Cron::parse("0 8 1 * mon").unwrap();
        assert_eq!(local(&next_cron(&at(2026, 12, 4, 0, 0), &c).unwrap()), "Mon 2026-12-07 08:00");
        assert_eq!(local(&next_cron(&at(2026, 12, 28, 9, 0), &c).unwrap()), "Fri 2027-01-01 08:00");
        let c = Cron::parse("0 12 29 feb *").unwrap();
        assert_eq!(local(&next_cron(&at(2026, 12, 4, 0, 0), &c).unwrap()), "Tue 2028-02-29 12:00");
        // In the spring gap: runs at 03:00.
        let c = Cron::parse("30 2 * * *").unwrap();
        assert_eq!(local(&next_cron(&at(2026, 3, 29, 1, 0), &c).unwrap()), "Sun 2026-03-29 03:00");
        for bad in ["* * * *", "60 * * * *", "* 24 * * *", "5-1 * * * *", "*/0 * * * *", "x * * * *", "* * 0 * *", "* * * 13 *", "* * * * 8"] {
            assert!(Cron::parse(bad).is_err(), "{bad}");
        }
        assert!(Cron::parse("0 9 * * 1-5").unwrap().matches(at(2026, 12, 4, 9, 0).naive_local()));
    }
}
