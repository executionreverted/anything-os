//! The user's real calendar (os-calendar): calendar_list reads every calendar the OS shows; calendar_add,
//! calendar_edit and calendar_delete change events of a synced account (Settings > Calendar connects
//! one) as .ics files in its local folder, and the sync helper takes them to the server
//! (os_calendar::sync::request). Read-only calendars (khal's own, calcurse, an .ics file or URL) are
//! listed but never changed. Like remind and day_note these need no extra permission: they change the
//! user's own calendar the way the user asked, and every change can be undone with another call.
use super::cmd::run;
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::spec;
use chrono::{Duration, Local, NaiveDate, NaiveDateTime, Utc};
use os_calendar::account::Config;
use os_calendar::ics::{Changes, NewEvent, Time};
use os_calendar::{vdir, Paths};
use serde_json::{json, Value};

/// Days calendar_list reads at most in one call.
const MAX_DAYS: i64 = 366;
/// Events calendar_list prints at most.
const MAX_ROWS: usize = 150;
const MAX_TITLE: usize = 200;
const MAX_TEXT: usize = 2000;

const WHEN_HELP: &str = "\"2026-12-24\", \"2026-12-24 10:00\", \"2026-12-24T10:00\", \"tomorrow 9:00\" or \"next friday\"";

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "calendar_list",
        describe: || {
            "Lists the user's calendar events in a range of days (default: today and the next 6), from every calendar \
             the OS shows, and the connected calendars (which one new events go to). Events of a synced calendar show \
             their uid and calendar id: those are the ones calendar_edit and calendar_delete can change; the others are \
             read-only. from/to: days like \"today\", \"2026-12-24\"; or days: how many days from `from`."
                .into()
        },
        schema: || object(json!({ "from": { "type": "string" }, "to": { "type": "string" }, "days": { "type": "integer" } }), &[]),
        run: list,
    },
    Tool {
        name: "calendar_add",
        describe: || {
            "Adds an event to the user's real calendar (a connected account; it syncs to their phone and other \
             devices). Use it when the user mentions a dated plan (\"dentist on Friday at 3\", \"trip 24 to 26 \
             December\"). title: short, in the user's language. start: a day (all day) or a day and time, e.g. \
             \"2026-12-24\", \"2026-12-24 10:00\", \"tomorrow 9:00\". end: optional (a timed event lasts an hour, an \
             all-day event its day; for all-day events end is the last day, inclusive). all_day: true for a day \
             without a time. calendar: optional name or id (default: the one chosen in Settings). location, notes: \
             optional. tz: optional zone name (\"Europe/London\") when the user gives the time in another zone. \
             Say where it went. With no calendar account connected it fails: then use remind (a timed reminder) \
             or day_note (a note on the day) instead."
                .into()
        },
        schema: || {
            object(
                json!({
                    "title": { "type": "string" }, "start": { "type": "string" }, "end": { "type": "string" },
                    "all_day": { "type": "boolean" }, "calendar": { "type": "string" },
                    "location": { "type": "string" }, "notes": { "type": "string" }, "tz": { "type": "string" }
                }),
                &["title", "start"],
            )
        },
        run: add,
    },
    Tool {
        name: "calendar_edit",
        describe: || {
            "Changes an event of a synced calendar by its uid (from calendar_list): only the fields given change \
             (title, start, end, all_day, location, notes; an empty location or notes removes it). A repeating event \
             keeps its time; its title, location and notes can change."
                .into()
        },
        schema: || {
            object(
                json!({
                    "uid": { "type": "string" }, "title": { "type": "string" }, "start": { "type": "string" }, "end": { "type": "string" },
                    "all_day": { "type": "boolean" }, "location": { "type": "string" }, "notes": { "type": "string" }, "tz": { "type": "string" }
                }),
                &["uid"],
            )
        },
        run: edit,
    },
    Tool {
        name: "calendar_delete",
        describe: || "Deletes an event of a synced calendar by its uid (from calendar_list); a repeating event goes with every occurrence. Say what was deleted.".into(),
        schema: || object(json!({ "uid": { "type": "string" } }), &["uid"]),
        run: delete,
    },
];

fn paths() -> Paths {
    Paths::new(&crate::paths::home_dir())
}

/// Asks for a sync after a change (not from tests: nothing to sync there).
fn sync_soon(p: &Paths) {
    if !cfg!(test) {
        os_calendar::sync::request(p);
    }
}

/// The moment the change is stamped with (UTC).
fn now_utc() -> NaiveDateTime {
    Utc::now().naive_utc()
}

/// "iCloud · Home": the account's service and the calendar's name.
fn place_of(p: &Paths, cal: &vdir::Calendar) -> String {
    match Config::load(p).account(&cal.account) {
        Some(a) => format!("{} · {}", a.provider.name(), cal.name),
        None => cal.name.clone(),
    }
}

/// A day or a moment the user said. Some(time) when a time was given.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Said {
    Day(NaiveDate),
    At(NaiveDateTime),
}

/// The words a time is given with ("10:00", "9am", "3 pm").
fn has_clock(s: &str) -> bool {
    let l = s.to_lowercase();
    if l.contains(':') {
        return true;
    }
    let b = l.as_bytes();
    (0..b.len()).any(|i| b[i].is_ascii_digit() && (l[i + 1..].trim_start().starts_with("am") || l[i + 1..].trim_start().starts_with("pm")))
}

/// Reads a day or a day and time: ISO forms first, then anything `date -d` understands.
fn parse_when(s: &str) -> Result<Said, String> {
    let t = s.trim();
    if t.is_empty() || t.starts_with('-') {
        return Err(format!("give the time as {WHEN_HELP}"));
    }
    if let Ok(d) = NaiveDate::parse_from_str(t, "%Y-%m-%d") {
        return Ok(Said::Day(d));
    }
    for f in ["%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(at) = NaiveDateTime::parse_from_str(t, f) {
            return Ok(Said::At(at));
        }
    }
    let lower = t.to_lowercase();
    let words = match lower.as_str() {
        "bugün" => "today".to_string(),
        "yarın" => "tomorrow".to_string(),
        other => other.replace("yarın", "tomorrow").replace("bugün", "today"),
    };
    let fail = || format!("could not read \"{s}\"; give it as {WHEN_HELP}");
    if has_clock(&words) {
        let out = run("date", &["-d", &words, "+%Y-%m-%d %H:%M"]).map_err(|_| fail())?;
        NaiveDateTime::parse_from_str(&out, "%Y-%m-%d %H:%M").map(Said::At).map_err(|_| fail())
    } else {
        let out = run("date", &["-d", &words, "+%F"]).map_err(|_| fail())?;
        NaiveDate::parse_from_str(&out, "%Y-%m-%d").map(Said::Day).map_err(|_| fail())
    }
}

/// A zone name as given ("Europe/London", "UTC"): letters, digits and `/_+-`.
fn zone(args: &Value) -> Result<Option<String>, String> {
    match arg(args, "tz") {
        "" => Ok(None),
        z if z.len() <= 64 && z.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c)) => Ok(Some(z.to_string())),
        z => Err(format!("tz \"{z}\" is not a zone name like \"Europe/London\"")),
    }
}

/// A said start as written: a day, local wall time (as UTC) or wall time in the given zone.
fn to_time(said: Said, all_day: bool, tz: &Option<String>) -> Result<Time, String> {
    match (said, all_day) {
        (Said::Day(d), _) => Ok(Time::Day(d)),
        (Said::At(at), true) => Ok(Time::Day(at.date())),
        (Said::At(at), false) => match tz {
            Some(z) => Ok(Time::Zoned(at, z.clone())),
            None => Time::local(at).ok_or_else(|| format!("{} does not exist here (the clocks change then)", at.format("%Y-%m-%d %H:%M"))),
        },
    }
}

/// An end as written: all-day ends are inclusive for the user and exclusive in the file.
fn to_end(said: Said, start: &Time, tz: &Option<String>) -> Result<Time, String> {
    match (start, said) {
        (Time::Day(_), Said::Day(d)) => Ok(Time::Day(d.succ_opt().unwrap_or(d))),
        (Time::Day(_), Said::At(at)) => Ok(Time::Day(at.date().succ_opt().unwrap_or(at.date()))),
        (_, Said::Day(d)) => Err(format!("end {d} is a day but the start has a time; give the end as a time too")),
        (_, Said::At(at)) => to_time(Said::At(at), false, tz),
    }
}

fn d_of(said: Said) -> NaiveDate {
    match said {
        Said::Day(d) => d,
        Said::At(at) => at.date(),
    }
}

/// A text argument without emoji, at most `max` characters.
fn text_arg(args: &Value, key: &str, max: usize) -> Result<Option<String>, String> {
    let Some(v) = opt(args, key) else { return Ok(None) };
    let mut v = json!(v.as_str().unwrap_or("").trim());
    spec::strip_emoji(&mut v);
    let s = v.as_str().unwrap_or("").to_string();
    if s.chars().count() > max {
        return Err(format!("{key} is at most {max} characters"));
    }
    Ok(Some(s))
}

/// "Thu 24 Dec 10:00" / "Thu 24 Dec, all day".
fn shown(t: &Time) -> String {
    match t {
        Time::Day(d) => format!("{}, all day", d.format("%a %d %b %Y")),
        Time::Utc(u) => chrono::TimeZone::from_utc_datetime(&Utc, u).with_timezone(&Local).format("%a %d %b %Y %H:%M").to_string(),
        Time::Zoned(at, z) => format!("{} ({z})", at.format("%a %d %b %Y %H:%M")),
        Time::Floating(at) => at.format("%a %d %b %Y %H:%M").to_string(),
    }
}

fn list(args: &Value) -> Outcome {
    list_in(&paths(), args, Local::now().date_naive())
}

fn list_in(p: &Paths, args: &Value, today: NaiveDate) -> Outcome {
    let day = |key: &str| -> Result<Option<NaiveDate>, String> {
        match arg(args, key) {
            "" => Ok(None),
            s => parse_when(s).map(|w| Some(d_of(w))),
        }
    };
    let from = day("from")?.unwrap_or(today);
    let days = opt(args, "days").and_then(Value::as_i64).unwrap_or(7).clamp(1, MAX_DAYS);
    let to = day("to")?.unwrap_or(from + Duration::days(days - 1));
    if to < from {
        return Err("to is before from".into());
    }
    if (to - from).num_days() >= MAX_DAYS {
        return Err(format!("ask for at most {MAX_DAYS} days at a time"));
    }
    let read = os_calendar::sources::read(&p.home, from, to);
    let cfg = Config::load(p);
    let cals = vdir::calendars(p);
    let default = vdir::default_calendar(p).map(|c| c.id);
    let mut out = Vec::new();
    if cals.is_empty() {
        out.push("No calendar account is connected (Settings > Calendar): events can only be read; for plans use remind or day_note.".to_string());
    } else {
        let names: Vec<String> = cals
            .iter()
            .map(|c| {
                let mut s = format!("{} ({})", place_of(p, c), c.id);
                if default.as_deref() == Some(c.id.as_str()) {
                    s.push_str(", default");
                }
                if cfg.hidden.contains(&c.id) {
                    s.push_str(", hidden");
                }
                s
            })
            .collect();
        out.push(format!("Calendars: {}", names.join("; ")));
    }
    out.push(format!("Events {} to {}:", from.format("%a %d %b %Y"), to.format("%a %d %b %Y")));
    if read.events.is_empty() {
        out.push("- nothing".into());
    }
    for e in read.events.iter().take(MAX_ROWS) {
        let time = match (e.time, e.end) {
            (None, _) => "all day".to_string(),
            (Some(t), Some(end)) if end.date() == e.day => format!("{}-{}", t.format("%H:%M"), end.format("%H:%M")),
            (Some(t), _) => t.format("%H:%M").to_string(),
        };
        let mut line = format!("- {} {} {}", e.day.format("%a %Y-%m-%d"), time, e.title);
        if !e.place.is_empty() {
            line.push_str(&format!(" @ {}", e.place));
        }
        match &e.origin {
            Some(o) => line.push_str(&format!(" [uid: {}, calendar: {}{}]", o.uid, o.calendar, if o.recurring { ", repeats" } else { "" })),
            None => line.push_str(" [read-only]"),
        }
        out.push(line);
    }
    if read.events.len() > MAX_ROWS {
        out.push(format!("… and {} more; ask for fewer days", read.events.len() - MAX_ROWS));
    }
    ok(out.join("\n"))
}

fn add(args: &Value) -> Outcome {
    let p = paths();
    let out = add_in(&p, args, now_utc())?;
    sync_soon(&p);
    Ok(out)
}

fn add_in(p: &Paths, args: &Value, now: NaiveDateTime) -> Outcome {
    if vdir::calendars(p).is_empty() {
        return Err("No calendar account is connected (Settings > Calendar connects one). Use remind for a timed reminder or day_note for a note on the day instead, and say so.".into());
    }
    let title = text_arg(args, "title", MAX_TITLE)?.unwrap_or_default();
    if title.is_empty() {
        return Err("title is missing".into());
    }
    let tz = zone(args)?;
    let all_day = opt(args, "all_day").and_then(Value::as_bool).unwrap_or(false);
    let start = to_time(parse_when(arg(args, "start"))?, all_day, &tz)?;
    let end = match arg(args, "end") {
        "" => None,
        s => Some(to_end(parse_when(s)?, &start, &tz)?),
    };
    let ev = NewEvent {
        title: title.clone(),
        start: start.clone(),
        end,
        place: text_arg(args, "location", MAX_TITLE)?.unwrap_or_default(),
        notes: text_arg(args, "notes", MAX_TEXT)?.unwrap_or_default(),
    };
    let calendar = arg(args, "calendar");
    let (cal, uid) = vdir::add(p, (!calendar.is_empty()).then_some(calendar), &ev, now)?;
    ok(format!("Added \"{title}\" to {} on {} (uid: {uid}). It syncs to the account in a moment.", place_of(p, &cal), shown(&start)))
}

fn edit(args: &Value) -> Outcome {
    let p = paths();
    let out = edit_in(&p, args, now_utc())?;
    sync_soon(&p);
    Ok(out)
}

fn edit_in(p: &Paths, args: &Value, now: NaiveDateTime) -> Outcome {
    let uid = arg(args, "uid");
    let tz = zone(args)?;
    let all_day = opt(args, "all_day").and_then(Value::as_bool);
    let start = match arg(args, "start") {
        "" => None,
        s => Some(to_time(parse_when(s)?, all_day.unwrap_or(false), &tz)?),
    };
    let end = match (arg(args, "end"), &start) {
        ("", _) => None,
        (s, Some(st)) => Some(to_end(parse_when(s)?, st, &tz)?),
        (s, None) => {
            // The end alone: the event keeps its kind (a day stays a day).
            let said = parse_when(s)?;
            let kind = if all_day == Some(true) || matches!(said, Said::Day(_)) { Time::Day(d_of(said)) } else { to_time(said, false, &tz)? };
            Some(to_end(said, &kind, &tz)?)
        }
    };
    let title = text_arg(args, "title", MAX_TITLE)?.filter(|t| !t.is_empty());
    let changes = Changes { title, start, end, place: text_arg(args, "location", MAX_TITLE)?, notes: text_arg(args, "notes", MAX_TEXT)? };
    let (cal, title) = vdir::edit(p, uid, &changes, now)?;
    ok(format!("Changed \"{title}\" in {}.", place_of(p, &cal)))
}

fn delete(args: &Value) -> Outcome {
    let p = paths();
    let out = delete_in(&p, args)?;
    sync_soon(&p);
    Ok(out)
}

fn delete_in(p: &Paths, args: &Value) -> Outcome {
    let (cal, title) = vdir::delete(p, arg(args, "uid"))?;
    ok(format!("Deleted \"{title}\" from {}.", place_of(p, &cal)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, NaiveTime};
    use os_calendar::account::{Account, Provider, SecretStore};

    fn home(name: &str) -> (std::path::PathBuf, Paths) {
        let home = std::env::temp_dir().join(format!("os-mcp-calendar-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let p = Paths::new(&home);
        let cfg = Config {
            accounts: vec![Account { id: "icloud".into(), provider: Provider::ICloud, url: "https://caldav.icloud.com/".into(), username: "me@icloud.com".into(), secret: SecretStore::File }],
            default: Some("icloud/home".into()),
            hidden: vec![],
        };
        cfg.save(&p).unwrap();
        for c in ["home", "work"] {
            std::fs::create_dir_all(p.account_dir("icloud").join(c)).unwrap();
        }
        std::fs::write(p.account_dir("icloud").join("home/displayname"), "Home").unwrap();
        std::fs::write(p.account_dir("icloud").join("work/displayname"), "Work").unwrap();
        (home, p)
    }

    /// The error of an outcome that must fail.
    fn err(o: Outcome) -> String {
        match o {
            Ok(r) => panic!("expected an error, got: {}", r.text),
            Err(e) => e,
        }
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn now() -> NaiveDateTime {
        d(2026, 12, 6).and_hms_opt(12, 0, 0).unwrap()
    }

    fn files(p: &Paths, cal: &str) -> Vec<String> {
        let dir = p.account_dir("icloud").join(cal);
        std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "ics")).map(|f| std::fs::read_to_string(f.path()).unwrap()).collect()
    }

    #[test]
    fn add_list_edit_delete_in_a_temp_vdir() {
        let (home, p) = home("crud");
        let r = add_in(&p, &json!({ "title": "Dentist", "start": "2026-12-10 15:00", "location": "Kadıköy" }), now()).unwrap();
        assert!(r.text.starts_with("Added \"Dentist\" to iCloud · Home on Thu 10 Dec 2026 15:00"), "{}", r.text);
        let uid = r.text.split("uid: ").nth(1).unwrap().split(')').next().unwrap().to_string();
        let text = &files(&p, "home")[0];
        assert!(text.contains("SUMMARY:Dentist") && text.contains("LOCATION:Kadıköy") && text.contains(&format!("UID:{uid}")));
        assert!(text.lines().any(|l| l.starts_with("DTSTART:") && l.trim_end().ends_with('Z')), "local time written as UTC: {text}");

        // An all-day trip to another calendar, end inclusive; a time in a named zone.
        let r = add_in(&p, &json!({ "title": "Trip", "start": "2026-12-24", "end": "2026-12-26", "calendar": "work" }), now()).unwrap();
        assert!(r.text.contains("iCloud · Work") && r.text.contains("all day"), "{}", r.text);
        assert!(files(&p, "work")[0].contains("DTEND;VALUE=DATE:20261227"));
        add_in(&p, &json!({ "title": "Call", "start": "2026-12-11T09:30", "tz": "Europe/London" }), now()).unwrap();
        assert!(files(&p, "home").iter().any(|t| t.contains("DTSTART;TZID=Europe/London:20261211T093000")));

        let listed = list_in(&p, &json!({ "from": "2026-12-01", "to": "2026-12-31" }), d(2026, 12, 6)).unwrap().text;
        assert!(listed.contains("Calendars: iCloud · Home (icloud/home), default; iCloud · Work (icloud/work)"), "{listed}");
        assert!(listed.contains(&format!("Thu 2026-12-10 15:00-16:00 Dentist @ Kadıköy [uid: {uid}, calendar: icloud/home]")), "{listed}");
        assert_eq!(listed.matches("Trip").count(), 3, "three days: {listed}");

        let r = edit_in(&p, &json!({ "uid": uid, "title": "Dentist (moved)", "start": "2026-12-12 10:00" }), now()).unwrap();
        assert_eq!(r.text, "Changed \"Dentist (moved)\" in iCloud · Home.");
        let listed = list_in(&p, &json!({ "from": "2026-12-12", "days": 1 }), d(2026, 12, 6)).unwrap().text;
        assert!(listed.contains("10:00-11:00 Dentist (moved) @ Kadıköy"), "keeps its length and place: {listed}");

        let r = delete_in(&p, &json!({ "uid": uid })).unwrap();
        assert_eq!(r.text, "Deleted \"Dentist (moved)\" from iCloud · Home.");
        assert!(err(delete_in(&p, &json!({ "uid": uid }))).contains("no event"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn refusals() {
        let (home, p) = home("refuse");
        assert!(add_in(&p, &json!({ "title": " ", "start": "2026-12-10" }), now()).is_err());
        assert!(err(add_in(&p, &json!({ "title": "x", "start": "2026-12-10 10:00", "end": "2026-12-11" }), now())).contains("give the end as a time"));
        assert!(err(add_in(&p, &json!({ "title": "x", "start": "2026-12-10 10:00", "end": "2026-12-10 09:00" }), now())).contains("after the start"));
        assert!(add_in(&p, &json!({ "title": "x", "start": "2026-12-10", "tz": "a b" }), now()).is_err());
        assert!(err(add_in(&p, &json!({ "title": "x", "start": "2026-12-10", "calendar": "nope" }), now())).contains("there is no calendar"));
        assert!(add_in(&p, &json!({ "title": "x", "start": "-rf" }), now()).is_err());
        assert!(list_in(&p, &json!({ "from": "2026-12-10", "to": "2026-12-01" }), d(2026, 12, 6)).is_err());
        // Read-only events are listed as such and cannot be changed.
        std::fs::create_dir_all(home.join(".local/share/os")).unwrap();
        std::fs::write(home.join(".local/share/os/calendar.ics"), "BEGIN:VEVENT\nUID:ro\nDTSTART;VALUE=DATE:20261208\nSUMMARY:Holiday\nEND:VEVENT\n").unwrap();
        let listed = list_in(&p, &json!({}), d(2026, 12, 6)).unwrap().text;
        assert!(listed.contains("Tue 2026-12-08 all day Holiday [read-only]"), "{listed}");
        assert!(edit_in(&p, &json!({ "uid": "ro", "title": "x" }), now()).is_err());
        std::fs::remove_dir_all(&home).unwrap();
        // No account: the agent is told to use remind or day_note.
        let empty = std::env::temp_dir().join(format!("os-mcp-calendar-none-{}", std::process::id()));
        let err = err(add_in(&Paths::new(&empty), &json!({ "title": "x", "start": "2026-12-10" }), now()));
        assert!(err.contains("remind") && err.contains("day_note"), "{err}");
        assert!(list_in(&Paths::new(&empty), &json!({}), d(2026, 12, 6)).unwrap().text.contains("No calendar account is connected"));
    }

    #[test]
    fn times_in_words() {
        assert_eq!(parse_when("2026-12-24").unwrap(), Said::Day(d(2026, 12, 24)));
        assert_eq!(parse_when("2026-12-24T10:05").unwrap(), Said::At(d(2026, 12, 24).and_hms_opt(10, 5, 0).unwrap()));
        assert!(has_clock("tomorrow 9am") && has_clock("3 pm") && !has_clock("next friday") && has_clock("9:00"));
        if run("date", &["+%F"]).is_err() {
            return;
        }
        let today = Local::now().date_naive();
        assert_eq!(parse_when("yarın").unwrap(), Said::Day(today.succ_opt().unwrap()));
        assert_eq!(parse_when("tomorrow 9:00").unwrap(), Said::At(today.succ_opt().unwrap().and_time(NaiveTime::from_hms_opt(9, 0, 0).unwrap())));
        let Said::Day(fri) = parse_when("next friday").unwrap() else { panic!() };
        assert_eq!(fri.weekday(), chrono::Weekday::Fri);
        assert!(parse_when("not a day at all").is_err());
    }
}
