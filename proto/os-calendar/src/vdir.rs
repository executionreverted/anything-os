//! The synced calendars on disk: `~/.local/share/os/calendars/<account>/<calendar>/`, one `.ics` file per
//! event (vdirsyncer's `filesystem` storage, the vdir layout khal reads). vdirsyncer's metasync leaves
//! the calendar's `displayname` and `color` as files in its folder.
//!
//! Writes are local: a new or changed file is written whole through a temporary name, and the next sync
//! takes it to the server ([`crate::sync::request`]). Deleting a calendar's last event leaves a
//! `.os-deleted` mark in its folder: vdirsyncer refuses to sync a calendar emptied on one side unless told
//! that it was meant, and the mark is how the sync helper knows.
use crate::account::{valid_id, Config};
use crate::ics::{self, Changes, NewEvent};
use crate::{write_atomic, Event, Paths};
use chrono::{NaiveDate, NaiveDateTime};
use std::path::{Path, PathBuf};

/// Event files read at most per calendar.
const MAX_FILES: usize = 20_000;
/// An event file larger than this is not read.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// The mark a deletion leaves (see the module comment).
pub const DELETED_MARK: &str = ".os-deleted";

/// One synced calendar.
#[derive(Clone, Debug, PartialEq)]
pub struct Calendar {
    /// "account/calendar".
    pub id: String,
    pub account: String,
    pub dir: PathBuf,
    /// Its display name (the server's), else the folder's name.
    pub name: String,
    /// "#rrggbb" when the server gives one.
    pub color: Option<String>,
}

/// A calendar folder name as vdirsyncer makes them: no path parts, nothing hidden.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\0']) && name != ".."
}

/// Every synced calendar of the configured accounts, by account then name.
pub fn calendars(p: &Paths) -> Vec<Calendar> {
    let cfg = Config::load(p);
    let mut out = Vec::new();
    for a in &cfg.accounts {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(p.account_dir(&a.id)).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            let coll = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !valid_name(&coll) {
                continue;
            }
            let meta = |f: &str| std::fs::read_to_string(dir.join(f)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let color = meta("color").filter(|c| c.starts_with('#') && c.len() >= 7).map(|c| c[..7].to_string());
            out.push(Calendar { id: format!("{}/{coll}", a.id), account: a.id.clone(), name: meta("displayname").unwrap_or_else(|| coll.clone()), color, dir });
        }
    }
    out
}

/// The calendar new events go to: the chosen default if it still exists, else the first one.
pub fn default_calendar(p: &Paths) -> Option<Calendar> {
    let cfg = Config::load(p);
    let all = calendars(p);
    cfg.default.as_ref().and_then(|d| all.iter().find(|c| &c.id == d).cloned()).or_else(|| all.into_iter().find(|c| !cfg.hidden.contains(&c.id)))
}

/// A calendar by id ("account/calendar"), or by its display name (any case).
pub fn find_calendar(p: &Paths, key: &str) -> Result<Calendar, String> {
    let all = calendars(p);
    let key = key.trim();
    all.iter()
        .find(|c| c.id == key)
        .or_else(|| all.iter().find(|c| c.name.eq_ignore_ascii_case(key)))
        .cloned()
        .ok_or_else(|| {
            let names: Vec<String> = all.iter().map(|c| format!("{} ({})", c.name, c.id)).collect();
            if names.is_empty() {
                "no calendar account is connected (Settings > Calendar)".to_string()
            } else {
                format!("there is no calendar \"{key}\"; the calendars are: {}", names.join(", "))
            }
        })
}

fn ics_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ics")))
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES))
        .take(MAX_FILES)
        .collect()
}

/// The events of the shown synced calendars in `from..=to`.
pub fn events(p: &Paths, from: NaiveDate, to: NaiveDate) -> Vec<Event> {
    let hidden = Config::load(p).hidden;
    let mut out = Vec::new();
    for cal in calendars(p).into_iter().filter(|c| !hidden.contains(&c.id)) {
        for f in ics_files(&cal.dir) {
            if let Ok(text) = std::fs::read_to_string(&f) {
                ics::events(&text, from, to, Some(&cal.id), &mut out);
            }
        }
    }
    out
}

/// The file of event `uid` and its calendar: `<uid>.ics` when it is named so, else the file whose text
/// holds the UID.
pub fn locate(p: &Paths, uid: &str) -> Result<(Calendar, PathBuf, String), String> {
    let uid = uid.trim();
    if uid.is_empty() {
        return Err("uid is missing".into());
    }
    let cals = calendars(p);
    let named = format!("{}.ics", file_stem(uid));
    for cal in &cals {
        let f = cal.dir.join(&named);
        if let Ok(text) = std::fs::read_to_string(&f) {
            if ics::uids(&text).iter().any(|u| u == uid) {
                return Ok((cal.clone(), f, text));
            }
        }
    }
    for cal in &cals {
        for f in ics_files(&cal.dir) {
            let Ok(text) = std::fs::read_to_string(&f) else { continue };
            if text.contains(uid) && ics::uids(&text).iter().any(|u| u == uid) {
                return Ok((cal.clone(), f, text));
            }
        }
    }
    Err(format!("there is no event {uid} in the synced calendars (read-only calendars cannot be changed)"))
}

/// A file name for a UID: what is safe in it, the rest as `_`.
fn file_stem(uid: &str) -> String {
    let s: String = uid.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.@".contains(c) { c } else { '_' }).collect();
    s.trim_start_matches('.').chars().take(120).collect()
}

/// Adds an event to `calendar` (an id or a name; None: the default calendar). Returns the calendar and
/// the new event's UID.
pub fn add(p: &Paths, calendar: Option<&str>, ev: &NewEvent, now_utc: NaiveDateTime) -> Result<(Calendar, String), String> {
    let cal = match calendar.map(str::trim).filter(|c| !c.is_empty()) {
        Some(key) => find_calendar(p, key)?,
        None => default_calendar(p).ok_or("no calendar account is connected (Settings > Calendar)")?,
    };
    let uid = ics::new_uid();
    let text = ics::write(&uid, ev, now_utc)?;
    write_atomic(&cal.dir.join(format!("{}.ics", file_stem(&uid))), text.as_bytes())?;
    Ok((cal, uid))
}

/// Changes event `uid`; returns its calendar and its title after the change.
pub fn edit(p: &Paths, uid: &str, changes: &Changes, now_utc: NaiveDateTime) -> Result<(Calendar, String), String> {
    let (cal, file, text) = locate(p, uid)?;
    let new = ics::edit(&text, uid.trim(), changes, now_utc)?;
    write_atomic(&file, new.as_bytes())?;
    let title = ics::summary(&new, uid.trim()).map(|s| s.0).unwrap_or_default();
    Ok((cal, title))
}

/// Deletes event `uid` (every occurrence of a repeating one); returns its calendar and title.
pub fn delete(p: &Paths, uid: &str) -> Result<(Calendar, String), String> {
    let (cal, file, text) = locate(p, uid)?;
    let title = ics::summary(&text, uid.trim()).map(|s| s.0).unwrap_or_default();
    std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    if ics_files(&cal.dir).is_empty() {
        write_atomic(&cal.dir.join(DELETED_MARK), b"")?;
    }
    Ok((cal, title))
}

/// Removes an account's local copies (its calendars' folders) after Settings removed the account.
pub fn remove_account(p: &Paths, account: &str) -> Result<(), String> {
    if !valid_id(account) {
        return Err("not an account id".into());
    }
    for dir in [p.account_dir(account), p.conflicts().join(account)] {
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    }
    // vdirsyncer's status for the pair: `<account>/` and `<account>.collections` style entries.
    for e in std::fs::read_dir(p.vdirsyncer_status()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == account || name.starts_with(&format!("{account}.")) || name.starts_with(&format!("{account}/")) {
            let path = e.path();
            let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        }
    }
    let _ = std::fs::remove_file(p.state().join(format!("{account}.manifest.json")));
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::account::{Account, Provider, SecretStore};
    use crate::ics::Time;
    use chrono::NaiveTime;

    pub(crate) fn home(name: &str) -> (PathBuf, Paths) {
        let home = std::env::temp_dir().join(format!("os-calendar-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let p = Paths::new(&home);
        let cfg = Config {
            accounts: vec![Account { id: "acct".into(), provider: Provider::CalDav, url: "https://x".into(), username: "u".into(), secret: SecretStore::File }],
            default: Some("acct/work".into()),
            hidden: vec![],
        };
        cfg.save(&p).unwrap();
        for c in ["home", "work"] {
            std::fs::create_dir_all(p.account_dir("acct").join(c)).unwrap();
        }
        std::fs::write(p.account_dir("acct").join("home/displayname"), "Home\n").unwrap();
        std::fs::write(p.account_dir("acct").join("home/color"), "#3366ccff").unwrap();
        (home, p)
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn calendars_names_and_defaults() {
        let (home, p) = home("cals");
        let cals = calendars(&p);
        assert_eq!(cals.iter().map(|c| (c.id.as_str(), c.name.as_str())).collect::<Vec<_>>(), vec![("acct/home", "Home"), ("acct/work", "work")]);
        assert_eq!(cals[0].color.as_deref(), Some("#3366cc"));
        assert_eq!(default_calendar(&p).unwrap().id, "acct/work");
        assert_eq!(find_calendar(&p, "home").unwrap().id, "acct/home", "by name, any case");
        assert!(find_calendar(&p, "nope").unwrap_err().contains("Home (acct/home)"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn add_edit_delete_in_a_vdir() {
        let (home, p) = home("crud");
        let now = d(2026, 12, 6).and_hms_opt(12, 0, 0).unwrap();
        let ev = NewEvent { title: "Dentist".into(), start: Time::local(d(2026, 12, 10).and_hms_opt(15, 0, 0).unwrap()).unwrap(), end: None, place: String::new(), notes: String::new() };
        let (cal, uid) = add(&p, None, &ev, now).unwrap();
        assert_eq!(cal.id, "acct/work");
        let file = cal.dir.join(format!("{}.ics", file_stem(&uid)));
        assert!(file.exists());
        let got = events(&p, d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].time, got[0].origin.as_ref().unwrap().uid.as_str()), (NaiveTime::from_hms_opt(15, 0, 0), uid.as_str()));

        let (_, title) = edit(&p, &uid, &Changes { title: Some("Dentist (moved)".into()), start: Time::local(d(2026, 12, 11).and_hms_opt(9, 0, 0).unwrap()), ..Default::default() }, now).unwrap();
        assert_eq!(title, "Dentist (moved)");
        let got = events(&p, d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!((got.len(), got[0].day, got[0].title.as_str()), (1, d(2026, 12, 11), "Dentist (moved)"));

        // An event another program wrote under another file name is found by its UID.
        std::fs::write(cal.dir.join("other-name.ics"), "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:foreign/1\nDTSTART;VALUE=DATE:20261220\nSUMMARY:Party\nEND:VEVENT\nEND:VCALENDAR\n").unwrap();
        assert_eq!(delete(&p, "foreign/1").unwrap().1, "Party");
        assert!(!cal.dir.join("other-name.ics").exists());
        assert!(!cal.dir.join(DELETED_MARK).exists(), "the calendar still has an event");
        delete(&p, &uid).unwrap();
        assert!(cal.dir.join(DELETED_MARK).exists(), "the last one leaves the mark");
        assert!(delete(&p, &uid).unwrap_err().contains("no event"));

        // Hidden calendars are not read; a named calendar takes the event.
        let (c2, _) = add(&p, Some("Home"), &NewEvent { title: "x".into(), start: Time::Day(d(2026, 12, 2)), end: None, place: String::new(), notes: String::new() }, now).unwrap();
        assert_eq!(c2.id, "acct/home");
        let mut cfg = Config::load(&p);
        cfg.hidden = vec!["acct/home".into()];
        cfg.save(&p).unwrap();
        assert!(events(&p, d(2026, 12, 1), d(2026, 12, 31)).is_empty());

        remove_account(&p, "acct").unwrap();
        assert!(!p.account_dir("acct").exists());
        assert!(remove_account(&p, "../..").is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn uid_file_names_are_safe() {
        assert_eq!(file_stem("a/b\\c..d@x"), "a_b_c..d@x");
        assert_eq!(file_stem("..hidden"), "hidden");
    }
}
