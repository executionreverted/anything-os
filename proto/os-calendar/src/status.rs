//! The last sync's outcome, `~/.local/state/os/calendar-sync.json`, written by the sync helper and read
//! by Settings (each account's last sync and error) and the shell:
//! ```json
//! {"running": false, "at": 1765000000,
//!  "accounts": {"icloud": {"last_try": 1765000000, "last_ok": 1765000000, "error": null}},
//!  "conflicts": [{"account": "icloud", "calendar": "icloud/home", "uid": "…", "title": "Dentist",
//!                 "kept": "/home/u/.local/share/os/calendar/conflicts/icloud/…ics", "at": 1765000000}]}
//! ```
//! A conflict is a local change the server's version replaced; the local version is kept as a file.
use crate::Paths;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// Conflicts remembered at most (the newest).
const MAX_CONFLICTS: usize = 50;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccountStatus {
    pub last_try: Option<u64>,
    pub last_ok: Option<u64>,
    /// What went wrong at the last try, in words for the user.
    pub error: Option<String>,
    /// When collections were last discovered.
    pub discovered: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub account: String,
    pub calendar: String,
    pub uid: String,
    pub title: String,
    /// The local version, kept.
    pub kept: String,
    pub at: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub running: bool,
    pub at: Option<u64>,
    pub accounts: BTreeMap<String, AccountStatus>,
    /// Newest last.
    pub conflicts: Vec<Conflict>,
}

impl Status {
    /// The status as written; a missing or damaged file is an empty status.
    pub fn load(p: &Paths) -> Status {
        std::fs::read_to_string(p.status()).ok().map(|t| Status::parse(&t)).unwrap_or_default()
    }

    pub fn parse(text: &str) -> Status {
        let Ok(v) = serde_json::from_str::<Value>(text) else { return Status::default() };
        let accounts = v["accounts"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(id, a)| {
                (
                    id.clone(),
                    AccountStatus {
                        last_try: a["last_try"].as_u64(),
                        last_ok: a["last_ok"].as_u64(),
                        error: a["error"].as_str().map(str::to_string).filter(|e| !e.is_empty()),
                        discovered: a["discovered"].as_u64(),
                    },
                )
            })
            .collect();
        let conflicts = v["conflicts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                let s = |k: &str| c[k].as_str().map(str::to_string);
                Some(Conflict { account: s("account")?, calendar: s("calendar").unwrap_or_default(), uid: s("uid").unwrap_or_default(), title: s("title").unwrap_or_default(), kept: s("kept")?, at: c["at"].as_u64().unwrap_or(0) })
            })
            .collect();
        Status { running: v["running"].as_bool().unwrap_or(false), at: v["at"].as_u64(), accounts, conflicts }
    }

    pub fn to_json(&self) -> Value {
        let accounts: Map<String, Value> = self
            .accounts
            .iter()
            .map(|(id, a)| (id.clone(), json!({ "last_try": a.last_try, "last_ok": a.last_ok, "error": a.error, "discovered": a.discovered })))
            .collect();
        let conflicts: Vec<Value> = self
            .conflicts
            .iter()
            .map(|c| json!({ "account": c.account, "calendar": c.calendar, "uid": c.uid, "title": c.title, "kept": c.kept, "at": c.at }))
            .collect();
        json!({ "running": self.running, "at": self.at, "accounts": accounts, "conflicts": conflicts })
    }

    pub fn save(&self, p: &Paths) -> Result<(), String> {
        let mut s = self.clone();
        let extra = s.conflicts.len().saturating_sub(MAX_CONFLICTS);
        s.conflicts.drain(..extra);
        let text = serde_json::to_string_pretty(&s.to_json()).map_err(|e| e.to_string())?;
        crate::write_atomic(&p.status(), text.as_bytes())
    }

    /// The conflicts of one account.
    pub fn conflicts_of<'a>(&'a self, account: &'a str) -> impl Iterator<Item = &'a Conflict> + 'a {
        self.conflicts.iter().filter(move |c| c.account == account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_what_it_writes_and_survives_damage() {
        let mut s = Status { running: true, at: Some(10), ..Default::default() };
        s.accounts.insert("icloud".into(), AccountStatus { last_try: Some(10), last_ok: Some(5), error: Some("The server refused the password".into()), discovered: Some(1) });
        s.conflicts.push(Conflict { account: "icloud".into(), calendar: "icloud/home".into(), uid: "u".into(), title: "Dentist".into(), kept: "/k/u.ics".into(), at: 9 });
        let back = Status::parse(&s.to_json().to_string());
        assert_eq!(back, s);
        assert_eq!(back.conflicts_of("icloud").count(), 1);
        assert_eq!(Status::parse("{not json"), Status::default());
        assert_eq!(Status::parse(r#"{"accounts": {"a": {"error": ""}}, "conflicts": [{"title": "no kept"}]}"#).accounts["a"].error, None);
        assert!(Status::parse(r#"{"conflicts": [{"account": "a"}]}"#).conflicts.is_empty(), "a conflict without its kept file is dropped");
    }

    #[test]
    fn keeps_the_newest_conflicts() {
        let home = std::env::temp_dir().join(format!("os-calendar-status-{}", std::process::id()));
        let p = Paths::new(&home);
        let mut s = Status::default();
        for i in 0..60 {
            s.conflicts.push(Conflict { account: "a".into(), calendar: String::new(), uid: format!("{i}"), title: String::new(), kept: "k".into(), at: i });
        }
        s.save(&p).unwrap();
        let back = Status::load(&p);
        assert_eq!(back.conflicts.len(), MAX_CONFLICTS);
        assert_eq!(back.conflicts[0].uid, "10");
        std::fs::remove_dir_all(&home).unwrap();
    }
}
