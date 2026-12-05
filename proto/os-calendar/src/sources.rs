//! Every calendar the OS shows, read for a range of days: the synced calendars ([`crate::vdir`], the
//! only ones the OS changes) and the read-only sources the clock's dropdown has always read:
//! - `~/.local/share/os/calendar.ics`;
//! - khal's calendars: the `path` entries of `~/.config/khal/config`, every `.ics` file in each vdir
//!   (folders inside the synced calendars are skipped: they are read once, as synced);
//! - calcurse's appointments (`~/.local/share/calcurse/apts` or `~/.calcurse/apts`);
//! - the .ics URL's cache (`~/.cache/os/calendar.ics`; the shell fetches `calendar_url` into it).
//!
//! calcurse's `{nD|nW|nM|nY -> until !except}` repeats are read too.
use crate::ics::{self, occurrences, Freq, Rule};
use crate::{Event, Paths};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 20_000;

/// The events of every source in `from..=to`, sorted by start; `connected` is true when any source
/// exists (an empty day then says nothing is on it, not that no calendar is connected).
pub struct Read {
    pub events: Vec<Event>,
    pub connected: bool,
}

/// Where the shell keeps the .ics URL calendar it fetched.
pub fn url_cache(home: &Path) -> PathBuf {
    home.join(".cache/os/calendar.ics")
}

pub fn read(home: &Path, from: NaiveDate, to: NaiveDate) -> Read {
    let p = Paths::new(home);
    let mut events = Vec::new();
    let mut connected = !crate::vdir::calendars(&p).is_empty();
    events.extend(crate::vdir::events(&p, from, to));
    let mut files: Vec<PathBuf> = vec![home.join(".local/share/os/calendar.ics"), url_cache(home)];
    files.extend(khal_dirs(home).iter().filter(|d| !crate::sync::is_synced_dir(&p, d)).flat_map(|d| ics_in(d)).take(MAX_FILES));
    for path in files {
        if let Ok(text) = std::fs::read_to_string(&path) {
            connected = true;
            ics::events(&text, from, to, None, &mut events);
        }
    }
    for path in [home.join(".local/share/calcurse/apts"), home.join(".calcurse/apts")] {
        if let Ok(text) = std::fs::read_to_string(&path) {
            connected = true;
            calcurse_events(&text, from, to, &mut events);
        }
    }
    sort_dedup(&mut events);
    Read { events, connected }
}

/// By day, time and title; the same event from two sources (khal pointed at a synced folder, an .ics
/// export of a synced calendar) once, the synced copy kept.
pub fn sort_dedup(events: &mut Vec<Event>) {
    events.sort_by(|a, b| (a.day, a.time, &a.title, a.origin.is_none()).cmp(&(b.day, b.time, &b.title, b.origin.is_none())));
    events.dedup_by(|b, a| a.day == b.day && a.time == b.time && a.title == b.title);
}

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

/// calcurse's `apts`: "12/24/2026 @ 10:00 -> 12/24/2026 @ 11:00 {1W -> 01/31/2027 !12/31/2026} |Text"
/// for appointments, "12/24/2026 [1] {1Y} |Text" for all-day events.
pub fn calcurse_events(text: &str, from: NaiveDate, to: NaiveDate, out: &mut Vec<Event>) {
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
            out.push(Event { day: d, time, end: None, title: title.clone(), place: String::new(), notes: String::new(), origin: None });
        }
    }
}

/// What the Today and Calendar tiles list: the events of the next `days` days that have not ended, and
/// the pending reminders (`~/.local/state/os-shell/reminders.json`), by time:
/// `{"items": [{"at": unix s, "end": unix s, "text", "all_day": bool, "kind": "event"|"reminder"}]}`.
pub fn upcoming(home: &Path, now: NaiveDateTime, days: u64, max: usize) -> Value {
    let to = now.date() + chrono::Days::new(days.saturating_sub(1));
    let unix = |t: NaiveDateTime| chrono::TimeZone::from_local_datetime(&chrono::Local, &t).earliest().map(|l| l.timestamp());
    let mut items: Vec<(i64, Value)> = Vec::new();
    for e in read(home, now.date(), to).events {
        // Without an end: a timed event counts as an hour, an all-day one as its day.
        let ends = e.end.unwrap_or_else(|| if e.time.is_some() { e.start() + chrono::Duration::hours(1) } else { e.day.and_time(NaiveTime::MIN) + chrono::Duration::days(1) });
        if ends <= now {
            continue;
        }
        let Some(at) = unix(e.start()) else { continue };
        let mut item = json!({ "at": at, "text": e.title, "all_day": e.time.is_none(), "kind": "event" });
        if let Some(end) = e.end.and_then(unix) {
            item["end"] = json!(end);
        }
        items.push((at, item));
    }
    let now_s = unix(now).unwrap_or(0);
    let reminders: Value = std::fs::read_to_string(home.join(".local/state/os-shell/reminders.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    for r in reminders.as_array().into_iter().flatten() {
        let (Some(at), Some(text)) = (r["at"].as_i64(), r["text"].as_str()) else { continue };
        if at > now_s {
            items.push((at, json!({ "at": at, "text": text, "all_day": false, "kind": "reminder" })));
        }
    }
    items.sort_by_key(|(at, _)| *at);
    let list: Vec<Value> = items.into_iter().take(max).map(|(_, v)| v).collect();
    json!({ "items": list })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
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
    fn every_source_and_the_tile_list() {
        let (home, p) = crate::vdir::tests::home("sources");
        std::fs::create_dir_all(home.join(".local/share/os")).unwrap();
        std::fs::write(home.join(".local/share/os/calendar.ics"), "BEGIN:VEVENT\nDTSTART;VALUE=DATE:20261204\nSUMMARY:Holiday\nEND:VEVENT\n").unwrap();
        // khal pointed at the synced folders too: read once.
        std::fs::create_dir_all(home.join(".config/khal")).unwrap();
        std::fs::write(home.join(".config/khal/config"), format!("[calendars]\n[[a]]\npath = {}/*\ntype = discover\n", p.account_dir("acct").display())).unwrap();
        std::fs::write(p.account_dir("acct").join("work/x.ics"), "BEGIN:VEVENT\nUID:x\nDTSTART:20261204T100000\nDTEND:20261204T110000\nSUMMARY:Synced\nEND:VEVENT\n").unwrap();
        let r = read(&home, d(2026, 12, 1), d(2026, 12, 31));
        assert!(r.connected);
        let got: Vec<(&str, bool)> = r.events.iter().map(|e| (e.title.as_str(), e.origin.is_some())).collect();
        assert_eq!(got, vec![("Holiday", false), ("Synced", true)]);

        std::fs::create_dir_all(home.join(".local/state/os-shell")).unwrap();
        let now = d(2026, 12, 4).and_hms_opt(9, 0, 0).unwrap();
        let at = |t: NaiveDateTime| chrono::TimeZone::from_local_datetime(&chrono::Local, &t).unwrap().timestamp();
        let soon = at(now) + 3600 * 5;
        std::fs::write(home.join(".local/state/os-shell/reminders.json"), format!(r#"[{{"id":"r","at":{soon},"text":"Call"}},{{"id":"old","at":1,"text":"Gone"}}]"#)).unwrap();
        let v = upcoming(&home, now, 14, 10);
        let texts: Vec<&str> = v["items"].as_array().unwrap().iter().map(|i| i["text"].as_str().unwrap()).collect();
        assert_eq!(texts, vec!["Holiday", "Synced", "Call"]);
        assert_eq!(v["items"][0]["all_day"], json!(true));
        assert_eq!(v["items"][1]["end"], json!(at(d(2026, 12, 4).and_hms_opt(11, 0, 0).unwrap())));
        assert_eq!(v["items"][2]["kind"], json!("reminder"));
        // Later the same day: the ended event is gone, the all-day one stays until midnight.
        let late = upcoming(&home, d(2026, 12, 4).and_hms_opt(12, 0, 0).unwrap(), 14, 10);
        let texts: Vec<&str> = late["items"].as_array().unwrap().iter().map(|i| i["text"].as_str().unwrap()).collect();
        assert_eq!(texts, vec!["Holiday", "Call"]);
        std::fs::remove_dir_all(&home).unwrap();
    }
}
