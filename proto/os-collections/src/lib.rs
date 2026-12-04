//! Collections: named, typed record stores that tiles, the agent, Settings and rules share. A tile
//! app's private state lives in its state.json; data that outlives a tile or spans several (an
//! expense form, the list of expenses, this month's total) lives in a collection.
//!
//!   ~/.local/share/os/collections/<name>.schema.json   {name, fields: [{name, type, required?, default?}], created}
//!   ~/.local/share/os/collections/<name>.jsonl         one record per line: {id, created, updated, fields}
//!   ~/.local/share/os/collections/.journal.jsonl       the last changes: {seq, at, name, op, id, before}
//!
//! Writes replace the file atomically (a temp file, then a rename) under a short lock file, so the
//! shell, os-mcp and Settings can write the same collection. Lines that are not records are kept as
//! they are. A collection holds at most [`CAP`] records; a write past it is refused (user data is
//! never dropped to make room). The journal lets the activity ledger undo a write and tells rules
//! what changed ([`Journal`]); [`Watcher`] notices changes made by any process.
#[allow(dead_code)]
#[path = "../../os-genui/src/expr.rs"]
mod expr;
mod filelock;
pub mod query;
pub mod schema;
mod watch;

pub use filelock::FileLock;
pub use query::{Clock, Query};
pub use schema::{check_name, Field, Kind, Schema};
pub use watch::{Change, Journal, Op, Stamp, Watcher};

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Records a collection holds at most.
pub const CAP: usize = 5000;
/// Collections there may be at most.
pub const COLLECTIONS_MAX: usize = 100;

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// ~/.local/share/os/collections
pub fn dir() -> PathBuf {
    home_dir().join(".local/share/os/collections")
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub id: String,
    /// Unix seconds.
    pub created: u64,
    pub updated: u64,
    pub fields: Map<String, Value>,
}

impl Record {
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "created": self.created, "updated": self.updated, "fields": self.fields })
    }

    pub fn from_json(v: &Value) -> Option<Record> {
        let id = v["id"].as_str().filter(|id| schema::id_ok(id))?.to_string();
        Some(Record { id, created: v["created"].as_u64()?, updated: v["updated"].as_u64().unwrap_or(0), fields: v["fields"].as_object()?.clone() })
    }

    /// The record as tiles and filters read it: {id, created, updated, ts (= created), …fields}.
    pub fn flat(&self) -> Value {
        let mut m = self.fields.clone();
        m.insert("id".into(), json!(self.id));
        m.insert("created".into(), json!(self.created));
        m.insert("updated".into(), json!(self.updated));
        m.insert("ts".into(), json!(self.created));
        Value::Object(m)
    }
}

/// A collection at a glance (Settings, the agent's list).
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub schema: Schema,
    pub count: usize,
    pub bytes: u64,
}

/// What an upsert did.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub record: Record,
    /// The record before the change; None when it is new.
    pub before: Option<Record>,
}

/// What create did.
#[derive(Clone, Debug, PartialEq)]
pub struct Created {
    pub schema: Schema,
    pub new: bool,
    /// Fields added ("+note") or widened ("~kind").
    pub changed: Vec<String>,
}

pub struct Store {
    root: PathBuf,
}

/// The lines of a collection file: its records, and the lines that are not one (kept as they are).
struct Lines {
    records: Vec<Record>,
    other: Vec<String>,
}

/// A short exclusive lock on a collection, as a lock file (across processes).
pub(crate) struct Lock(PathBuf);

impl Lock {
    pub(crate) fn take(path: PathBuf) -> Result<Lock, String> {
        let start = Instant::now();
        loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Ok(Lock(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // A lock left by a process that died mid-write goes after a few seconds.
                    let stale = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(5));
                    if stale {
                        let _ = std::fs::remove_file(&path);
                    } else if start.elapsed() > Duration::from_secs(2) {
                        return Err("the collection is busy (another write is running); try again".into());
                    } else {
                        std::thread::sleep(Duration::from_millis(15));
                    }
                }
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Replaces a file: a temp file of this process, then a rename.
pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    (|| {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()
    })()
    .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// A new record id: the time in base 36 and a few varying characters ("mj3k2x9a4f").
fn new_id(taken: &[Record]) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut n = (nanos / 1_000_000) as u64;
    let mut salt = (nanos % 1_000_000) as u64 ^ u64::from(std::process::id()).wrapping_mul(2_654_435_761);
    loop {
        let id = format!("{}{}", base36(n), base36(salt % 1296).chars().rev().collect::<String>());
        if !taken.iter().any(|r| r.id == id) {
            return id;
        }
        salt = salt.wrapping_add(7);
        n += 1;
    }
}

fn base36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

impl Store {
    pub fn open() -> Store {
        Store::at(&dir())
    }

    pub fn at(root: &Path) -> Store {
        Store { root: root.to_path_buf() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn data_file(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}.jsonl"))
    }

    pub fn schema_file(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}.schema.json"))
    }

    fn lock(&self, name: &str) -> Result<Lock, String> {
        std::fs::create_dir_all(&self.root).map_err(|e| format!("{}: {e}", self.root.display()))?;
        Lock::take(self.root.join(format!("{name}.lock")))
    }

    pub fn journal(&self) -> Journal {
        Journal::at(&self.root)
    }

    /// The collections there are, by name.
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".schema.json").map(str::to_string))
            .filter(|n| check_name(n).is_ok())
            .collect();
        out.sort();
        out
    }

    pub fn exists(&self, name: &str) -> bool {
        check_name(name).is_ok() && self.schema_file(name).is_file()
    }

    pub fn schema(&self, name: &str) -> Result<Schema, String> {
        check_name(name)?;
        let text = match std::fs::read_to_string(self.schema_file(name)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let names = self.names();
                let known = if names.is_empty() { "there are none yet".to_string() } else { format!("there are: {}", names.join(", ")) };
                return Err(format!("there is no collection \"{name}\" ({known}); make it with collection_create"));
            }
            Err(e) => return Err(format!("{name}: {e}")),
        };
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{name}.schema.json: {e}"))?;
        Schema::from_json(&v)
    }

    /// Every collection with its record count, by name.
    pub fn list(&self) -> Vec<Info> {
        self.names()
            .into_iter()
            .filter_map(|n| {
                let schema = self.schema(&n).ok()?;
                let count = self.records(&n).map_or(0, |r| r.len());
                let bytes = std::fs::metadata(self.data_file(&n)).map_or(0, |m| m.len());
                Some(Info { schema, count, bytes })
            })
            .collect()
    }

    /// Makes a collection, or adds fields to one (see [`Schema::merged`]).
    pub fn create(&self, name: &str, fields: &[Field]) -> Result<Created, String> {
        check_name(name)?;
        let _lock = self.lock(name)?;
        let c = self.plan(name, fields)?;
        if c.new || !c.changed.is_empty() {
            let text = serde_json::to_string_pretty(&c.schema.to_json()).unwrap_or_default();
            write_atomic(&self.schema_file(name), &format!("{text}\n"))?;
            self.journal().note(name, Op::Create, None, None);
        }
        Ok(c)
    }

    /// What `create` would make, without writing anything (a tile is checked against the collection its
    /// kit is about to make before either is written).
    pub fn plan(&self, name: &str, fields: &[Field]) -> Result<Created, String> {
        check_name(name)?;
        if fields.is_empty() {
            return Err("a collection needs at least one field".into());
        }
        for f in fields {
            if let Kind::Ref(c) = &f.kind {
                if c != name && !self.exists(c) {
                    return Err(format!("field \"{}\": ref({c}) names no collection; make \"{c}\" first", f.name));
                }
            }
        }
        if self.exists(name) {
            let (schema, changed) = self.schema(name)?.merged(fields)?;
            return Ok(Created { schema, new: false, changed });
        }
        if self.names().len() >= COLLECTIONS_MAX {
            return Err(format!("there are {COLLECTIONS_MAX} collections already; delete one first"));
        }
        let probe = Schema { name: name.to_string(), fields: Vec::new(), created: now_secs() };
        let (schema, _) = probe.merged(fields)?;
        Ok(Created { schema, new: true, changed: fields.iter().map(|f| format!("+{}", f.name)).collect() })
    }

    /// Removes a collection: its schema and records. Returns how many records it held.
    pub fn drop_collection(&self, name: &str) -> Result<usize, String> {
        self.schema(name)?;
        let _lock = self.lock(name)?;
        let n = self.records(name).map_or(0, |r| r.len());
        for f in [self.data_file(name), self.schema_file(name)] {
            match std::fs::remove_file(&f) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", f.display())),
            }
        }
        self.journal().note(name, Op::Drop, None, None);
        Ok(n)
    }

    /// A missing file is empty; one that cannot be read is an error, so no write replaces it.
    fn read(&self, name: &str) -> Result<Lines, String> {
        let bytes = match std::fs::read(self.data_file(name)) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Lines { records: Vec::new(), other: Vec::new() }),
            Err(e) => return Err(format!("{name}: {e}")),
        };
        let (mut records, mut other) = (Vec::new(), Vec::new());
        for line in String::from_utf8_lossy(&bytes).lines().filter(|l| !l.trim().is_empty()) {
            match serde_json::from_str::<Value>(line).ok().and_then(|v| Record::from_json(&v)) {
                Some(r) if !records.iter().any(|x: &Record| x.id == r.id) => records.push(r),
                _ => other.push(line.to_string()),
            }
        }
        Ok(Lines { records, other })
    }

    fn write(&self, name: &str, lines: &Lines) -> Result<(), String> {
        let mut text = String::new();
        for line in lines.records.iter().map(|r| r.to_json().to_string()).chain(lines.other.iter().cloned()) {
            text.push_str(&line);
            text.push('\n');
        }
        write_atomic(&self.data_file(name), &text)
    }

    /// The records in the order they were made (oldest first).
    pub fn records(&self, name: &str) -> Result<Vec<Record>, String> {
        check_name(name)?;
        Ok(self.read(name)?.records)
    }

    pub fn get(&self, name: &str, id: &str) -> Result<Record, String> {
        self.records(name)?.into_iter().find(|r| r.id == id).ok_or_else(|| format!("\"{name}\" has no record \"{id}\""))
    }

    /// Checks a write without making it: the fields a new record (`id` None) or the record `id` would
    /// have after it.
    pub fn check(&self, name: &str, id: Option<&str>, fields: &Map<String, Value>) -> Result<Map<String, Value>, String> {
        let schema = self.schema(name)?;
        let records = self.records(name)?;
        self.validated(&schema, &records, id, fields)
    }

    fn validated(&self, schema: &Schema, records: &[Record], id: Option<&str>, fields: &Map<String, Value>) -> Result<Map<String, Value>, String> {
        let existing = match id {
            Some(id) => Some(records.iter().find(|r| r.id == id).ok_or_else(|| format!("\"{}\" has no record \"{id}\"", schema.name))?),
            None => None,
        };
        if existing.is_none() && records.len() >= CAP {
            return Err(format!("\"{}\" is full ({CAP} records); delete some first", schema.name));
        }
        let out = schema.validate(fields, existing.map(|r| &r.fields), now_secs() as i64)?;
        // A ref names a record that exists (its own collection included).
        for f in &schema.fields {
            let (Kind::Ref(target), Some(Value::String(rid))) = (&f.kind, out.get(&f.name)) else { continue };
            if !fields.contains_key(&f.name) {
                continue;
            }
            let found = if *target == schema.name { records.iter().any(|r| r.id == *rid) } else { self.records(target).is_ok_and(|l| l.iter().any(|r| r.id == *rid)) };
            if !found {
                return Err(format!("{}: \"{target}\" has no record \"{rid}\"", f.name));
            }
        }
        Ok(out)
    }

    /// Adds a record (`id` None, or an id that is not taken yet) or changes one: only the given fields
    /// change, null clears one. Everything is checked against the schema first.
    pub fn upsert(&self, name: &str, id: Option<&str>, fields: &Map<String, Value>) -> Result<Saved, String> {
        let schema = self.schema(name)?;
        if let Some(id) = id.filter(|id| !schema::id_ok(id)) {
            return Err(format!("\"{id}\" is not a record id (letters, digits, _ and -)"));
        }
        let _lock = self.lock(name)?;
        let mut lines = self.read(name)?;
        let now = now_secs();
        let at = id.and_then(|id| lines.records.iter().position(|r| r.id == id));
        let saved = match at {
            Some(i) => {
                let next = self.validated(&schema, &lines.records, id, fields)?;
                let before = lines.records[i].clone();
                let rec = &mut lines.records[i];
                rec.fields = next;
                rec.updated = now;
                Saved { record: rec.clone(), before: Some(before) }
            }
            None => {
                let next = self.validated(&schema, &lines.records, None, fields)?;
                let id = id.map_or_else(|| new_id(&lines.records), str::to_string);
                let rec = Record { id, created: now, updated: now, fields: next };
                lines.records.push(rec.clone());
                Saved { record: rec, before: None }
            }
        };
        self.write(name, &lines)?;
        let op = if saved.before.is_some() { Op::Update } else { Op::Insert };
        self.journal().note(name, op, Some(&saved.record.id), saved.before.as_ref());
        Ok(saved)
    }

    /// Removes a record; returns it.
    pub fn delete(&self, name: &str, id: &str) -> Result<Record, String> {
        self.schema(name)?;
        let _lock = self.lock(name)?;
        let mut lines = self.read(name)?;
        let i = lines.records.iter().position(|r| r.id == id).ok_or_else(|| format!("\"{name}\" has no record \"{id}\""))?;
        let gone = lines.records.remove(i);
        self.write(name, &lines)?;
        self.journal().note(name, Op::Delete, Some(id), Some(&gone));
        Ok(gone)
    }

    /// Puts a record back as it was (`before` None: removes it): the ledger's undo. The record keeps
    /// its id and times; no schema check (it was valid when it was written).
    pub fn restore(&self, name: &str, id: &str, before: Option<&Record>) -> Result<(), String> {
        self.restore_since(name, id, before, None)
    }

    /// `restore`, only when the write being undone (journal change `seq`) is still the record's last
    /// change: someone else's later change is never reverted with it.
    pub fn restore_since(&self, name: &str, id: &str, before: Option<&Record>, seq: Option<u64>) -> Result<(), String> {
        self.schema(name)?;
        let _lock = self.lock(name)?;
        if let Some(seq) = seq {
            if self.journal().since(seq).iter().any(|c| c.name == name && c.id.as_deref() == Some(id)) {
                return Err(format!("record {id} of \"{name}\" changed again since; undoing would undo that change too"));
            }
        }
        let mut lines = self.read(name)?;
        let at = lines.records.iter().position(|r| r.id == id);
        let now = lines.records.get(at.unwrap_or(usize::MAX)).cloned();
        match (at, before) {
            (Some(i), Some(b)) => lines.records[i] = b.clone(),
            (Some(i), None) => {
                lines.records.remove(i);
            }
            (None, Some(b)) => {
                // Back in its place by creation time.
                let pos = lines.records.iter().position(|r| r.created > b.created).unwrap_or(lines.records.len());
                lines.records.insert(pos, b.clone());
            }
            (None, None) => return Ok(()),
        }
        self.write(name, &lines)?;
        self.journal().note(name, Op::Restore, Some(id), now.as_ref());
        Ok(())
    }

    /// Runs a query (see query.rs) on a collection.
    pub fn query(&self, name: &str, q: &Query, clock: Clock) -> Result<Value, String> {
        let schema = self.schema(name)?;
        let records = self.records(name)?;
        q.run(&schema, &records, clock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("os-collections-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Store::at(&dir)
    }

    fn fields(v: Value) -> Vec<Field> {
        schema::parse_fields(&v).unwrap()
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn an_undo_never_reverts_a_later_change() {
        let s = scratch("undo-later");
        s.create("notes", &fields(json!([{"name": "t", "type": "text"}]))).unwrap();
        let added = s.upsert("notes", None, &obj(json!({"t": "agent"}))).unwrap();
        let seq = s.journal().last_seq();
        let other = s.upsert("notes", None, &obj(json!({"t": "someone else"}))).unwrap();
        // Another record's change does not stand in the way.
        s.restore_since("notes", &added.record.id, None, Some(seq)).unwrap();
        assert!(s.get("notes", &added.record.id).is_err());
        let seq = s.journal().last_seq();
        s.restore_since("notes", &added.record.id, Some(&added.record), Some(seq)).unwrap();
        let undo_seq = s.journal().last_seq();
        s.upsert("notes", Some(&added.record.id), &obj(json!({"t": "edited later"}))).unwrap();
        let refused = s.restore_since("notes", &added.record.id, None, Some(undo_seq)).unwrap_err();
        assert!(refused.contains("changed again"), "{refused}");
        assert_eq!(s.get("notes", &added.record.id).unwrap().fields["t"], json!("edited later"));
        assert!(s.get("notes", &other.record.id).is_ok());
    }

    #[test]
    fn plan_writes_nothing() {
        let s = scratch("plan");
        let c = s.plan("books", &fields(json!([{"name": "title", "type": "text"}]))).unwrap();
        assert!(c.new && c.schema.field("title").is_some());
        assert!(!s.exists("books") && s.journal().since(0).is_empty());
        s.create("books", &fields(json!([{"name": "title", "type": "text"}]))).unwrap();
        let more = s.plan("books", &fields(json!([{"name": "done", "type": "bool"}]))).unwrap();
        assert_eq!((more.new, more.changed.clone()), (false, vec!["+done".to_string()]));
        assert!(s.schema("books").unwrap().field("done").is_none());
    }

    #[test]
    fn round_trip() {
        let s = scratch("round");
        let c = s.create("expenses", &fields(json!([{"name": "amount", "type": "number", "required": true}, {"name": "note", "type": "text"}]))).unwrap();
        assert!(c.new);
        let a = s.upsert("expenses", None, &obj(json!({"amount": "12.5", "note": "lunch"}))).unwrap();
        assert!(a.before.is_none());
        let b = s.upsert("expenses", Some("rent-dec"), &obj(json!({"amount": 900}))).unwrap();
        assert_eq!(b.record.id, "rent-dec");
        let changed = s.upsert("expenses", Some(&a.record.id), &obj(json!({"note": "team lunch"}))).unwrap();
        assert_eq!(changed.before.as_ref().unwrap().fields["note"], json!("lunch"));
        assert_eq!(Value::Object(changed.record.fields.clone()), json!({"amount": 12.5, "note": "team lunch"}));
        let list = s.records("expenses").unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, a.record.id, "file order is the order records were made");
        // The schema and the records read back from disk as they were written.
        assert_eq!(s.schema("expenses").unwrap(), c.schema);
        assert_eq!(s.get("expenses", "rent-dec").unwrap(), b.record);
        let gone = s.delete("expenses", "rent-dec").unwrap();
        assert_eq!(s.records("expenses").unwrap().len(), 1);
        s.restore("expenses", "rent-dec", Some(&gone)).unwrap();
        assert_eq!(s.records("expenses").unwrap().len(), 2, "undo puts a deleted record back");
        s.restore("expenses", &a.record.id, changed.before.as_ref()).unwrap();
        assert_eq!(s.get("expenses", &a.record.id).unwrap().fields["note"], json!("lunch"), "undo puts the old fields back");
        let info = s.list();
        assert_eq!((info.len(), info[0].count), (1, 2));
        assert_eq!(s.drop_collection("expenses").unwrap(), 2);
        assert!(s.names().is_empty() && !s.data_file("expenses").exists());
        let ops: Vec<Op> = s.journal().since(0).into_iter().map(|c| c.op).collect();
        assert_eq!(ops, [Op::Create, Op::Insert, Op::Insert, Op::Update, Op::Delete, Op::Restore, Op::Restore, Op::Drop]);
    }

    #[test]
    fn writes_are_checked() {
        let s = scratch("checked");
        s.create("people", &fields(json!([{"name": "name", "type": "text", "required": true}]))).unwrap();
        s.upsert("people", Some("ada"), &obj(json!({"name": "Ada"}))).unwrap();
        s.create("loans", &fields(json!([{"name": "who", "type": "ref(people)"}, {"name": "back", "type": "bool"}]))).unwrap();
        assert!(s.upsert("loans", None, &obj(json!({"who": "ada"}))).is_ok());
        assert!(s.upsert("loans", None, &obj(json!({"who": "bob"}))).unwrap_err().contains("\"people\" has no record \"bob\""));
        assert!(s.upsert("loans", None, &obj(json!({"back": "maybe"}))).unwrap_err().contains("true or false"));
        assert!(s.upsert("nothing", None, &obj(json!({}))).unwrap_err().contains("collection_create"));
        assert!(s.create("bad", &fields(json!([{"name": "x", "type": "ref(ghosts)"}]))).unwrap_err().contains("make \"ghosts\" first"));
        assert!(s.upsert("loans", Some("../x"), &obj(json!({}))).is_err());
        assert!(s.create("Loans", &fields(json!([{"name": "x"}]))).is_err());
        let grown = s.create("loans", &fields(json!([{"name": "note", "type": "text"}]))).unwrap();
        assert_eq!((grown.new, grown.changed.clone()), (false, vec!["+note".to_string()]));
        assert_eq!(s.schema("loans").unwrap().names(), ["who", "back", "note"]);
    }

    #[test]
    fn cap_refuses_new_records() {
        let s = scratch("cap");
        s.create("log", &fields(json!([{"name": "n", "type": "number"}]))).unwrap();
        let lines: String = (0..CAP).map(|i| format!("{}\n", json!({"id": format!("r{i}"), "created": i, "updated": i, "fields": {"n": i}}))).collect();
        std::fs::write(s.data_file("log"), lines).unwrap();
        assert!(s.upsert("log", None, &obj(json!({"n": 1}))).unwrap_err().contains("full (5000 records)"));
        assert!(s.upsert("log", Some("r7"), &obj(json!({"n": 70}))).is_ok(), "a change to a record still works");
        s.delete("log", "r0").unwrap();
        assert!(s.upsert("log", None, &obj(json!({"n": 1}))).is_ok());
    }

    #[test]
    fn foreign_lines_are_kept() {
        let s = scratch("tolerant");
        s.create("notes", &fields(json!([{"name": "text", "type": "text"}]))).unwrap();
        let text = "{\"id\":\"a\",\"created\":1,\"updated\":1,\"fields\":{\"text\":\"hi\"}}\nnot json at all\n{\"id\":\"a\",\"created\":2,\"updated\":2,\"fields\":{}}\n{\"something\":\"else\"}\n";
        std::fs::write(s.data_file("notes"), text).unwrap();
        assert_eq!(s.records("notes").unwrap().len(), 1, "a repeated id and other lines are not records");
        s.upsert("notes", None, &obj(json!({"text": "new"}))).unwrap();
        let after = std::fs::read_to_string(s.data_file("notes")).unwrap();
        assert!(after.contains("not json at all") && after.contains("{\"something\":\"else\"}") && after.contains("\"created\":2"), "{after}");
        assert_eq!(s.records("notes").unwrap().len(), 2);
    }

    #[test]
    fn ids_are_unique() {
        let taken: Vec<Record> = Vec::new();
        let a = new_id(&taken);
        let rec = Record { id: a.clone(), created: 0, updated: 0, fields: Map::new() };
        let b = new_id(&[rec]);
        assert_ne!(a, b);
        assert!(schema::id_ok(&a) && a.len() <= 12, "{a}");
    }
}
