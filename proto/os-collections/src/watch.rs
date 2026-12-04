//! Noticing changes. Every write appends to the journal (`.journal.jsonl`, the last [`JOURNAL_KEEP`]
//! changes): the activity ledger finds a call's write there to undo it, and rules read what changed
//! since they last looked ([`Journal::since`]). [`Watcher`] compares each collection's file stamps
//! (modified time and length), so a tile bound to a collection redraws whichever process wrote it;
//! the shell polls it a few times a second, which costs a directory read and two stats per collection.
//!
//! For a rules engine:
//!   let journal = Store::open().journal();
//!   let mut seen = journal.last_seq();
//!   ... later: for c in journal.since(seen) { seen = c.seq; if c.name == "expenses" && c.op == Op::Insert { … } }
use crate::{now_secs, write_atomic, Record};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Changes the journal keeps.
pub const JOURNAL_KEEP: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Create,
    Drop,
    Insert,
    Update,
    Delete,
    /// An undo put a record back (or removed the one a write had made).
    Restore,
}

const OPS: [(Op, &str); 6] = [(Op::Create, "create"), (Op::Drop, "drop"), (Op::Insert, "insert"), (Op::Update, "update"), (Op::Delete, "delete"), (Op::Restore, "restore")];

impl Op {
    pub fn name(self) -> &'static str {
        OPS.iter().find(|(o, _)| *o == self).map_or("update", |(_, n)| n)
    }

    pub fn parse(s: &str) -> Option<Op> {
        OPS.iter().find(|(_, n)| *n == s).map(|(o, _)| *o)
    }
}

/// One change to a collection.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub seq: u64,
    pub at: u64,
    pub name: String,
    pub op: Op,
    pub id: Option<String>,
    /// The record before the change (update, delete, restore).
    pub before: Option<Record>,
}

impl Change {
    fn to_json(&self) -> Value {
        let mut v = json!({ "seq": self.seq, "at": self.at, "name": self.name, "op": self.op.name() });
        if let Some(id) = &self.id {
            v["id"] = json!(id);
        }
        if let Some(b) = &self.before {
            v["before"] = b.to_json();
        }
        v
    }

    fn from_json(v: &Value) -> Option<Change> {
        Some(Change {
            seq: v["seq"].as_u64()?,
            at: v["at"].as_u64().unwrap_or(0),
            name: v["name"].as_str()?.to_string(),
            op: Op::parse(v["op"].as_str()?)?,
            id: v["id"].as_str().map(str::to_string),
            before: v.get("before").and_then(Record::from_json),
        })
    }
}

pub struct Journal {
    file: PathBuf,
}

impl Journal {
    pub fn at(root: &Path) -> Journal {
        Journal { file: root.join(".journal.jsonl") }
    }

    fn read(&self) -> Vec<Change> {
        std::fs::read_to_string(&self.file).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).filter_map(|v: Value| Change::from_json(&v)).collect()
    }

    /// The newest change's number (0 before the first).
    pub fn last_seq(&self) -> u64 {
        self.read().last().map_or(0, |c| c.seq)
    }

    /// The changes after `seq`, oldest first.
    pub fn since(&self, seq: u64) -> Vec<Change> {
        self.read().into_iter().filter(|c| c.seq > seq).collect()
    }

    /// The newest change to a collection made at or after `at` (unix seconds), optionally of one
    /// record: what a tool call did, for its undo.
    pub fn latest(&self, name: &str, id: Option<&str>, at: u64) -> Option<Change> {
        self.read().into_iter().rev().find(|c| c.name == name && c.at >= at && id.is_none_or(|id| c.id.as_deref() == Some(id)))
    }

    /// Appends a change; the journal is cut back to its last JOURNAL_KEEP changes now and then.
    /// Called while the collection's lock is held.
    pub(crate) fn note(&self, name: &str, op: Op, id: Option<&str>, before: Option<&Record>) {
        // Two collections may be written at once: the journal has its own lock.
        let _lock = crate::Lock::take(self.file.with_extension("lock")).ok();
        let all = self.read();
        let seq = all.last().map_or(0, |c| c.seq) + 1;
        let c = Change { seq, at: now_secs(), name: name.to_string(), op, id: id.map(str::to_string), before: before.cloned() };
        let result = if all.len() >= JOURNAL_KEEP * 2 {
            let keep = &all[all.len() + 1 - JOURNAL_KEEP..];
            let text: String = keep.iter().chain(std::iter::once(&c)).map(|c| format!("{}\n", c.to_json())).collect();
            write_atomic(&self.file, &text)
        } else {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.file)
                .and_then(|mut f| f.write_all(format!("{}\n", c.to_json()).as_bytes()))
                .map_err(|e| e.to_string())
        };
        if let Err(e) = result {
            eprintln!("[collections] journal {}: {e}", self.file.display());
        }
    }
}

/// A collection's files as last seen: (modified, length) of its records and its schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    data: Option<(SystemTime, u64)>,
    schema: Option<(SystemTime, u64)>,
}

fn file_stamp(p: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Tells which collections changed since it last looked (any process's writes, a deleted collection).
pub struct Watcher {
    root: PathBuf,
    seen: HashMap<String, Stamp>,
}

impl Watcher {
    /// Starts from the collections as they are now.
    pub fn new(root: &Path) -> Watcher {
        let mut w = Watcher { root: root.to_path_buf(), seen: HashMap::new() };
        w.seen = w.stamps();
        w
    }

    pub fn stamp(&self, name: &str) -> Stamp {
        Stamp { data: file_stamp(&self.root.join(format!("{name}.jsonl"))), schema: file_stamp(&self.root.join(format!("{name}.schema.json"))) }
    }

    fn stamps(&self) -> HashMap<String, Stamp> {
        crate::Store::at(&self.root).names().into_iter().map(|n| (n.clone(), self.stamp(&n))).collect()
    }

    /// The collections made, changed or removed since the last call, by name.
    pub fn changed(&mut self) -> Vec<String> {
        let now = self.stamps();
        let mut out: Vec<String> = now.iter().filter(|(n, s)| self.seen.get(*n) != Some(s)).map(|(n, _)| n.clone()).collect();
        out.extend(self.seen.keys().filter(|n| !now.contains_key(*n)).cloned());
        out.sort();
        self.seen = now;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{schema::parse_fields, Store};
    use serde_json::Map;

    #[test]
    fn watcher_sees_writes_from_anyone() {
        let dir = std::env::temp_dir().join(format!("os-collections-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Store::at(&dir);
        let mut w = Watcher::new(&dir);
        assert!(w.changed().is_empty());
        s.create("todo", &parse_fields(&json!([{"name": "t", "type": "text"}])).unwrap()).unwrap();
        assert_eq!(w.changed(), ["todo"]);
        assert!(w.changed().is_empty(), "nothing new since");
        let mut f = Map::new();
        f.insert("t".into(), json!("milk"));
        let saved = s.upsert("todo", None, &f).unwrap();
        assert_eq!(w.changed(), ["todo"]);
        let j = s.journal();
        let seen = j.last_seq();
        s.delete("todo", &saved.record.id).unwrap();
        assert_eq!(w.changed(), ["todo"]);
        let news = j.since(seen);
        assert_eq!((news.len(), news[0].op, news[0].before.as_ref().map(|b| b.id.clone())), (1, Op::Delete, Some(saved.record.id.clone())));
        assert_eq!(j.latest("todo", Some(&saved.record.id), 0).map(|c| c.op), Some(Op::Delete));
        s.drop_collection("todo").unwrap();
        assert_eq!(w.changed(), ["todo"], "a removed collection counts as changed");
    }

    #[test]
    fn journal_stays_short() {
        let dir = std::env::temp_dir().join(format!("os-collections-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let j = Journal::at(&dir);
        for _ in 0..JOURNAL_KEEP * 2 + 3 {
            j.note("x", Op::Insert, Some("a"), None);
        }
        let all = j.read();
        assert!(all.len() <= JOURNAL_KEEP + 3, "{}", all.len());
        assert_eq!(j.last_seq(), (JOURNAL_KEEP * 2 + 3) as u64);
    }
}
