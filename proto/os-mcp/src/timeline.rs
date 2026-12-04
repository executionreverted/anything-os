//! The user's timeline (os-timeline: ~/.local/share/os/timeline): which windows had the focus, files
//! opened and saved, what the agent changed and notifications, kept on this machine for the days set in
//! Settings > Data. `timeline_search` lets the agent answer "what was I doing when…".
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone};
use os_timeline::search::{line, search, Index, Query};
use os_timeline::{Kind, Prefs, KINDS};
use serde_json::{json, Value};

pub const TOOLS: &[Tool] = &[Tool {
    name: "timeline_search",
    describe: || {
        "Searches the user's timeline: a record kept only on this machine of which app and window had the focus \
         (class, title, workspace, minutes), files opened and saved, what you changed (your ledger) and \
         notifications (app and title only; no screenshots, no window contents). Use it for \"what was I doing \
         when…\", \"the PDF I had open Tuesday afternoon\", \"that repo with Ayşe's name\". query is plain words \
         and may name the time (\"tuesday afternoon\", \"yesterday 3pm\", \"last week\", \"dün akşam\"); from/to \
         (local \"YYYY-MM-DD\" or \"YYYY-MM-DD HH:MM\") override it; kind filters. With words: best matches first. \
         Without words: what took the most time in that range, in time order. Excluded apps, private browser \
         windows, hidden folders and paused time are never recorded; to reopen a file use open_any with its path."
            .into()
    },
    schema: || {
        object(
            json!({
                "query": { "type": "string", "description": "words, optionally with a time: \"pdf tuesday afternoon\"" },
                "from": { "type": "string", "description": "local YYYY-MM-DD or YYYY-MM-DD HH:MM" },
                "to": { "type": "string", "description": "local YYYY-MM-DD or YYYY-MM-DD HH:MM (a bare day means its end)" },
                "kind": { "type": "string", "enum": KINDS.iter().map(|k| k.name()).collect::<Vec<_>>() },
                "limit": { "type": "integer", "description": "default 20, at most 60" }
            }),
            &[],
        )
    },
    run,
}];

/// A local "YYYY-MM-DD" or "YYYY-MM-DD HH:MM" as unix seconds; `end`: a bare day means its last second.
fn moment(s: &str, end: bool) -> Option<i64> {
    let s = s.trim().replacen('T', " ", 1);
    let dt = NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M").ok().or_else(|| {
        let d = NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()?;
        if end { d.and_hms_opt(23, 59, 59) } else { d.and_hms_opt(0, 0, 0) }
    })?;
    Local.from_local_datetime(&dt).earliest().map(|t| t.timestamp())
}

fn run(args: &Value) -> Outcome {
    let prefs = Prefs::load(&os_timeline::prefs_path());
    let now = os_timeline::now();
    let mut q = Query::parse(arg(args, "query"), now, prefs.days);
    for (key, end) in [("from", false), ("to", true)] {
        let s = arg(args, key);
        if s.is_empty() {
            continue;
        }
        let t = moment(s, end).ok_or_else(|| format!("{key}: use local YYYY-MM-DD or YYYY-MM-DD HH:MM, not \"{s}\""))?;
        if end {
            q.to = t;
        } else {
            q.from = t;
        }
    }
    if let Some(k) = opt(args, "kind").and_then(Value::as_str) {
        q.kind = Some(Kind::parse(k).ok_or_else(|| format!("kind: one of {}", KINDS.map(|k| k.name()).join(", ")))?);
    }
    let limit = opt(args, "limit").and_then(Value::as_u64).unwrap_or(20).clamp(1, 60) as usize;
    let mut index = Index::new(os_timeline::dir());
    index.refresh();
    let hits = search(&index.between(q.from, q.to), &q, limit);
    ok(reply(&hits.iter().map(|h| line(h, now)).collect::<Vec<_>>(), &q, &prefs, now))
}

fn reply(lines: &[String], q: &Query, prefs: &Prefs, now: i64) -> String {
    let fmt = |t: i64| Local.timestamp_opt(t, 0).single().map(|d| d.format("%a %-d %b %H:%M").to_string()).unwrap_or_default();
    let mut out = format!("Timeline {} – {}", fmt(q.from), fmt(q.to.min(now)));
    if !q.terms.is_empty() {
        out.push_str(&format!(", words: {}", q.terms.join(" ")));
    }
    if let Some(k) = q.kind {
        out.push_str(&format!(", kind: {}", k.name()));
    }
    if prefs.paused {
        out.push_str(". Recording is paused in Settings > Data, so recent time may be missing");
    }
    if lines.is_empty() {
        out.push_str(&format!(". Nothing recorded matches (the timeline keeps {} days).", prefs.days));
        return out;
    }
    out.push_str(&format!(" ({}):\n", lines.len()));
    out.push_str(&lines.join("\n"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments() {
        let day = moment("2026-12-01", false).unwrap();
        assert_eq!(moment("2026-12-01", true).unwrap() - day, 86_399);
        assert_eq!(moment("2026-12-01 14:30", false).unwrap() - day, 14 * 3600 + 1800);
        assert_eq!(moment("2026-12-01T14:30", false), moment("2026-12-01 14:30", false));
        assert_eq!(moment("tuesday", false), None);
    }

    #[test]
    fn replies_name_the_range_and_empty_results() {
        let q = Query::parse("pdf", 1_000_000, 30);
        let prefs = Prefs { paused: true, ..Prefs::default() };
        let r = reply(&[], &q, &prefs, 1_000_000);
        assert!(r.contains("kind: file") && r.contains("paused") && r.contains("keeps 30 days"), "{r}");
        let r = reply(&["today 10:00 · agent: x".into()], &q, &Prefs::default(), 1_000_000);
        assert!(r.ends_with("(1):\ntoday 10:00 · agent: x"), "{r}");
    }
}
