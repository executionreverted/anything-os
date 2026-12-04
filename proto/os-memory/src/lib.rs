//! The OS agent's memory: what the user wants it to keep between sessions. One plain JSON lines file,
//! `~/.local/share/os/memory/memories.jsonl`, one memory per line:
//! `{id, kind, text, tags, created, updated, due?, source, pinned, origin?}` (times in unix seconds, `due` as
//! local "YYYY-MM-DD" or "YYYY-MM-DD HH:MM"). Only os-mcp's memory tools and the Settings app write it
//! (the agent's raw file edits are denied there); every write replaces the file atomically and keeps
//! lines that are not a memory as they are.
//!
//! Saving a text that is nearly the same as a memory of the same kind updates that memory. The store
//! keeps at most CAP memories: past it, the least recently updated unpinned one goes. Text that looks
//! like a secret is refused (secret.rs). Search and the per-turn [Memory] block score by word and tag
//! overlap plus recency; there are no embeddings. "Let the agent remember" is `agent_memory` in
//! ~/.config/os/settings.json (on unless false).
//!
//! `origin` marks a memory written during a turn that read outside content (a web page, a notification,
//! an automation's event): the agent may have been steered by that content, so the per-turn block and
//! Settings say where it came from. os-mcp sets it from the shell's turn record, never from the agent's
//! word; only an edit by the user (Settings) clears it.
mod secret;

pub use secret::secret_reason;

use chrono::{Duration, NaiveDate, NaiveDateTime};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Memories kept at most.
pub const CAP: usize = 500;
/// The [Memory] block's size limit in characters.
pub const CONTEXT_CAP: usize = 600;
/// One or two sentences.
pub const MAX_TEXT: usize = 300;
const MAX_TAGS: usize = 6;
const MAX_TAG_LEN: usize = 24;
/// Word-set overlap (Jaccard) from which a new text counts as the same memory.
const SAME: f32 = 0.8;
/// Overdue memories stay in the per-turn block this many days.
const OVERDUE_DAYS: i64 = 7;
/// Related memories the per-turn block lists at most.
const RELATED: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Fact,
    Preference,
    Plan,
    Reminder,
    Person,
    Project,
}

pub const KINDS: [Kind; 6] = [Kind::Fact, Kind::Preference, Kind::Plan, Kind::Reminder, Kind::Person, Kind::Project];

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Fact => "fact",
            Kind::Preference => "preference",
            Kind::Plan => "plan",
            Kind::Reminder => "reminder",
            Kind::Person => "person",
            Kind::Project => "project",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        KINDS.into_iter().find(|k| k.name() == s.trim())
    }
}

/// Where a memory came from: the user said it, the agent inferred it, or a tile recorded it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    User,
    Agent,
    Tile,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::User => "user",
            Source::Agent => "agent",
            Source::Tile => "tile",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Source::User, Source::Agent, Source::Tile].into_iter().find(|k| k.name() == s.trim())
    }
}

/// The outside content a memory's turn read, when it read any.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    /// A web page the agent fetched.
    Web,
    /// A notification or what happened while the user was away.
    Notification,
    /// An automation's event data (file names, window titles, messages).
    Event,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Origin::Web => "web",
            Origin::Notification => "notification",
            Origin::Event => "event",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Origin::Web, Origin::Notification, Origin::Event].into_iter().find(|o| o.name() == s.trim())
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Memory {
    pub id: String,
    pub kind: Kind,
    pub text: String,
    pub tags: Vec<String>,
    pub created: u64,
    pub updated: u64,
    pub due: Option<String>,
    pub source: Source,
    pub pinned: bool,
    /// Outside content its turn read (None: written from the user's own words or the OS).
    pub origin: Option<Origin>,
}

impl Memory {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "id": self.id, "kind": self.kind.name(), "text": self.text, "tags": self.tags,
            "created": self.created, "updated": self.updated, "source": self.source.name(), "pinned": self.pinned
        });
        if let Some(d) = &self.due {
            v["due"] = json!(d);
        }
        if let Some(o) = self.origin {
            v["origin"] = json!(o.name());
        }
        v
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let created = v["created"].as_u64()?;
        Some(Memory {
            id: v["id"].as_str()?.to_string(),
            kind: Kind::parse(v["kind"].as_str()?)?,
            text: v["text"].as_str()?.to_string(),
            tags: v["tags"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            created,
            updated: v["updated"].as_u64().unwrap_or(created),
            due: v["due"].as_str().map(str::to_string),
            source: v["source"].as_str().and_then(Source::parse).unwrap_or(Source::User),
            pinned: v["pinned"].as_bool().unwrap_or(false),
            origin: v["origin"].as_str().and_then(Origin::parse),
        })
    }

    /// The local date it is due on.
    pub fn due_date(&self) -> Option<NaiveDate> {
        self.due.as_deref().and_then(parse_day)
    }

    /// "m12 plan, due 2026-12-05, from web: Dentist at 10." (one line for the agent).
    pub fn line(&self) -> String {
        let due = self.due.as_deref().map(|d| format!(", due {d}")).unwrap_or_default();
        let pin = if self.pinned { ", pinned" } else { "" };
        let origin = self.origin.map(|o| format!(", from {}", o.name())).unwrap_or_default();
        format!("{} {}{due}{pin}{origin}: {}", self.id, self.kind.name(), self.text)
    }
}

/// A memory to save.
#[derive(Clone, Debug)]
pub struct Draft {
    pub text: String,
    pub kind: Kind,
    pub tags: Vec<String>,
    pub due: Option<String>,
    pub source: Source,
    /// Outside content the saving turn read.
    pub origin: Option<Origin>,
}

/// Changes to a memory; None leaves a field as it is (`due: Some(None)` clears the date).
#[derive(Clone, Debug, Default)]
pub struct Patch {
    pub text: Option<String>,
    pub kind: Option<Kind>,
    pub tags: Option<Vec<String>>,
    pub due: Option<Option<String>>,
    pub pinned: Option<bool>,
    /// `Some(Some(o))` marks the memory as written from outside content; `Some(None)` clears the mark
    /// (the user's own edit in Settings).
    pub origin: Option<Option<Origin>>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Saved {
    New(String),
    /// A nearly identical memory was updated instead.
    Updated(String),
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// ~/.local/share/os/memory
pub fn dir() -> PathBuf {
    home_dir().join(".local/share/os/memory")
}

/// "Let the agent remember" (Settings > Memory): `agent_memory` in settings.json, on unless false.
pub fn enabled() -> bool {
    let path = home_dir().join(".config/os/settings.json");
    let v: Value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    v["agent_memory"].as_bool() != Some(false)
}

/// What a tool answers while memory is off.
pub const OFF: &str = "Memory is off: the user turned off \"Let the agent remember\" in Settings > Memory. Nothing was saved or read; do not keep it anywhere else either.";

/// Lowercase with Turkish letters and accents folded to ASCII.
pub(crate) fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            'ı' | 'î' | 'ï' | 'í' | 'ì' => Some('i'),
            'ş' => Some('s'),
            'ğ' => Some('g'),
            'ü' | 'û' | 'ú' | 'ù' => Some('u'),
            'ö' | 'ô' | 'ó' | 'ò' => Some('o'),
            'ç' => Some('c'),
            'â' | 'á' | 'à' | 'ä' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' => Some('e'),
            '\u{307}' => None,
            c => Some(c),
        })
        .collect()
}

/// Words that carry no meaning for matching (folded; English and the Turkish the user types).
const STOP: &[&str] = &[
    "the", "an", "and", "or", "of", "to", "in", "on", "at", "for", "with", "is", "are", "was", "be", "it", "this", "that", "my", "me", "you", "your", "we",
    "our", "they", "he", "she", "his", "her", "its", "from", "by", "as", "do", "does", "did", "not", "no", "will", "would", "can", "could", "should", "have",
    "has", "had", "about", "just", "so", "than", "then", "there", "here", "what", "when", "where", "which", "who", "how", "all", "any", "some", "please",
    "also", "very", "want", "like", "user", "ve", "veya", "bir", "bu", "su", "da", "de", "ile", "icin", "gibi", "cok", "daha", "en", "mi", "mu", "ben",
    "sen", "biz", "siz", "ama", "ki", "ne", "var", "yok",
];

/// The meaningful words of a text, folded.
pub fn words(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in fold(s).split(|c: char| !c.is_alphanumeric()) {
        if w.chars().count() >= 2 && !STOP.contains(&w) && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    }
    out
}

/// Two words match when equal, or when one starts the other and both have 4+ letters
/// ("meeting"/"meetings", "toplantı"/"toplantısı").
fn word_match(a: &str, b: &str) -> bool {
    a == b || (a.len() >= 4 && b.len() >= 4 && (a.starts_with(b) || b.starts_with(a)))
}

fn similarity(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let shared = a.iter().filter(|w| b.iter().any(|x| word_match(w, x))).count();
    shared as f32 / (a.len() + b.len() - shared) as f32
}

/// One line, trimmed, spaces collapsed.
pub fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text as it is stored, or why it cannot be.
pub fn check_text(text: &str) -> Result<String, String> {
    let text = clean(text);
    let n = text.chars().count();
    if n < 3 || n > MAX_TEXT {
        return Err(format!("text is one or two sentences, 3-{MAX_TEXT} characters (this one has {n})"));
    }
    if let Some(why) = secret_reason(&text) {
        return Err(format!("Refused: this looks like {why}. Memories never hold passwords, keys, tokens or card numbers."));
    }
    Ok(text)
}

/// Tags lowercased, deduplicated, at most MAX_TAGS of MAX_TAG_LEN characters.
pub fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t: String = clean(&t.to_lowercase()).chars().take(MAX_TAG_LEN).collect();
        if !t.is_empty() && !out.contains(&t) && out.len() < MAX_TAGS {
            out.push(t);
        }
    }
    out
}

/// A due time as stored ("YYYY-MM-DD" or "YYYY-MM-DD HH:MM"); "" is no date.
pub fn parse_due(s: &str) -> Result<Option<String>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(Some(d.format("%Y-%m-%d").to_string()));
    }
    for f in ["%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(s, f) {
            return Ok(Some(t.format("%Y-%m-%d %H:%M").to_string()));
        }
    }
    Err(format!("due \"{s}\" is not a date: use YYYY-MM-DD or YYYY-MM-DD HH:MM (local time)"))
}

/// The date a "YYYY-MM-DD..." string starts with.
pub fn parse_day(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim().get(..10)?, "%Y-%m-%d").ok()
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

/// The memories file in a folder (the real one is `dir()`; tests use their own).
pub struct Store {
    file: PathBuf,
}

impl Store {
    pub fn open() -> Self {
        Self::at(&dir())
    }

    pub fn at(dir: &Path) -> Self {
        Store { file: dir.join("memories.jsonl") }
    }

    /// Every memory in file order (oldest first); none when the file cannot be read.
    pub fn load(&self) -> Vec<Memory> {
        self.read().map(|(list, _)| list).unwrap_or_default()
    }

    /// The memories, and the lines that are not one (kept as they are, so a hand edit gone wrong loses
    /// nothing). A missing file is empty; one that cannot be read is an error, so no write replaces it.
    fn read(&self) -> Result<(Vec<Memory>, Vec<String>), String> {
        let bytes = match std::fs::read(&self.file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), Vec::new())),
            Err(e) => return Err(format!("{}: {e}", self.file.display())),
        };
        let (mut list, mut other) = (Vec::new(), Vec::new());
        for line in String::from_utf8_lossy(&bytes).lines().filter(|l| !l.trim().is_empty()) {
            match serde_json::from_str::<Value>(line).ok().and_then(|v| Memory::from_json(&v)) {
                Some(m) => list.push(m),
                None => other.push(line.to_string()),
            }
        }
        Ok((list, other))
    }

    /// Replaces the file: a temp file of this process, then a rename.
    fn write(&self, list: &[Memory], other: &[String]) -> Result<(), String> {
        if let Some(parent) = self.file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut text = String::new();
        for line in list.iter().map(|m| m.to_json().to_string()).chain(other.iter().cloned()) {
            text.push_str(&line);
            text.push('\n');
        }
        let tmp = self.file.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &self.file).map_err(|e| format!("{}: {e}", self.file.display()))
    }

    /// Saves a memory, or updates the nearly identical one of the same kind.
    pub fn save(&self, d: Draft, now: u64) -> Result<Saved, String> {
        let text = check_text(&d.text)?;
        let tags = clean_tags(&d.tags);
        let (mut list, other) = self.read()?;
        let new_words = words(&text);
        let same = list.iter().position(|m| clean(&m.text).to_lowercase() == text.to_lowercase() || (m.kind == d.kind && similarity(&words(&m.text), &new_words) >= SAME));
        if let Some(i) = same {
            let m = &mut list[i];
            m.text = text;
            let merged: Vec<String> = tags.iter().chain(m.tags.iter()).cloned().collect();
            m.tags = clean_tags(&merged);
            if d.due.is_some() {
                m.due = d.due;
            }
            m.kind = d.kind;
            m.source = d.source;
            // Outside content that rewrote a memory taints it; a clean turn does not clear the mark.
            m.origin = d.origin.or(m.origin);
            m.updated = now;
            let id = m.id.clone();
            self.write(&list, &other)?;
            return Ok(Saved::Updated(id));
        }
        if list.len() >= CAP {
            let oldest = list.iter().enumerate().filter(|(_, m)| !m.pinned).min_by_key(|(_, m)| m.updated).map(|(i, _)| i);
            match oldest {
                Some(i) => {
                    list.remove(i);
                }
                None => return Err(format!("memory is full ({CAP} pinned memories); forget or unpin some first")),
            }
        }
        let next = list.iter().filter_map(|m| m.id.strip_prefix('m')?.parse::<u64>().ok()).max().unwrap_or(0) + 1;
        let id = format!("m{next}");
        list.push(Memory { id: id.clone(), kind: d.kind, text, tags, created: now, updated: now, due: d.due, source: d.source, pinned: false, origin: d.origin });
        self.write(&list, &other)?;
        Ok(Saved::New(id))
    }

    pub fn update(&self, id: &str, p: Patch, now: u64) -> Result<Memory, String> {
        let (mut list, other) = self.read()?;
        let m = list.iter_mut().find(|m| m.id == id).ok_or_else(|| format!("there is no memory \"{id}\""))?;
        if let Some(t) = p.text {
            m.text = check_text(&t)?;
        }
        if let Some(k) = p.kind {
            m.kind = k;
        }
        if let Some(t) = p.tags {
            m.tags = clean_tags(&t);
        }
        if let Some(d) = p.due {
            m.due = d;
        }
        if let Some(pin) = p.pinned {
            m.pinned = pin;
        }
        if let Some(o) = p.origin {
            m.origin = o;
        }
        m.updated = now;
        let out = m.clone();
        self.write(&list, &other)?;
        Ok(out)
    }

    pub fn forget(&self, id: &str) -> Result<Memory, String> {
        let (mut list, other) = self.read()?;
        let i = list.iter().position(|m| m.id == id).ok_or_else(|| format!("there is no memory \"{id}\""))?;
        let gone = list.remove(i);
        self.write(&list, &other)?;
        Ok(gone)
    }

    /// Forgets everything; returns how many memories there were.
    pub fn forget_all(&self) -> Result<usize, String> {
        let n = self.read()?.0.len();
        self.write(&[], &[])?;
        Ok(n)
    }

    /// The memory a save created at or after `since` with this text (None when the save updated an
    /// older one): the activity ledger's undo forgets it.
    pub fn created_since(&self, text: &str, since: u64) -> Option<String> {
        let text = clean(text);
        self.load().into_iter().find(|m| m.created >= since && m.text == text).map(|m| m.id)
    }
}

/// How well a memory matches the query words: tag hits weigh 3, text hits 2, plus recency (up to 1)
/// and 0.5 when pinned. 0 when no word matches.
fn score(m: &Memory, query: &[String], now: u64) -> f32 {
    let text = words(&m.text);
    let tags: Vec<String> = m.tags.iter().flat_map(|t| words(t)).collect();
    let mut hits = 0.0;
    for q in query {
        if tags.iter().any(|t| word_match(t, q)) {
            hits += 3.0;
        } else if text.iter().any(|t| word_match(t, q)) {
            hits += 2.0;
        }
    }
    if hits == 0.0 {
        return 0.0;
    }
    let age_days = now.saturating_sub(m.updated) as f32 / 86_400.0;
    hits + 1.0 / (1.0 + age_days / 30.0) + if m.pinned { 0.5 } else { 0.0 }
}

/// Memories matching a query (best first), of a kind, due on or before a date. Without a query:
/// pinned first, then by due date, then the most recently updated.
pub fn search<'a>(list: &'a [Memory], query: &str, kind: Option<Kind>, due_before: Option<NaiveDate>, now: u64) -> Vec<&'a Memory> {
    let q = words(query);
    let mut hits: Vec<(f32, &Memory)> = list
        .iter()
        .filter(|m| kind.map_or(true, |k| m.kind == k))
        .filter(|m| due_before.map_or(true, |d| m.due_date().is_some_and(|x| x <= d)))
        .map(|m| (if q.is_empty() { 1.0 } else { score(m, &q, now) }, m))
        .filter(|(s, _)| *s > 0.0)
        .collect();
    if q.is_empty() {
        hits.sort_by(|(_, a), (_, b)| {
            b.pinned.cmp(&a.pinned).then_with(|| match (&a.due, &b.due) {
                (Some(x), Some(y)) => x.cmp(y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => b.updated.cmp(&a.updated),
            })
        });
    } else {
        hits.sort_by(|(a, x), (b, y)| b.total_cmp(a).then(y.updated.cmp(&x.updated)));
    }
    hits.into_iter().map(|(_, m)| m).collect()
}

/// Memories due today or earlier (oldest due first), with no lower bound.
pub fn due_by(list: &[Memory], day: NaiveDate) -> Vec<&Memory> {
    let mut out: Vec<&Memory> = list.iter().filter(|m| m.due_date().is_some_and(|d| d <= day)).collect();
    out.sort_by(|a, b| a.due.cmp(&b.due));
    out
}

/// The lines of a turn's memory block: memories due today or overdue (up to a week), the pinned ones,
/// then up to RELATED that share words with the user's message; each line at most 160 characters, all
/// together at most CONTEXT_CAP. Empty when nothing qualifies. The shell fences them as data (a memory
/// may hold words the agent read on a web page), see os-shell memory.rs.
pub fn context_lines(list: &[Memory], message: Option<&str>, today: NaiveDate, now: u64) -> Vec<String> {
    let mut picked: Vec<&Memory> = Vec::new();
    let oldest = today - Duration::days(OVERDUE_DAYS);
    picked.extend(due_by(list, today).into_iter().filter(|m| m.due_date().is_some_and(|d| d >= oldest)));
    for m in list.iter().filter(|m| m.pinned) {
        if !picked.iter().any(|p| p.id == m.id) {
            picked.push(m);
        }
    }
    if let Some(msg) = message.filter(|m| !m.trim().is_empty()) {
        let related: Vec<&Memory> = search(list, msg, None, None, now).into_iter().filter(|m| !picked.iter().any(|p| p.id == m.id)).take(RELATED).collect();
        picked.extend(related);
    }
    let mut out = Vec::new();
    let mut used = 0;
    for m in picked {
        let line = short(&m.line(), 160);
        used += line.chars().count() + 3;
        if used > CONTEXT_CAP {
            break;
        }
        out.push(line);
    }
    out
}

/// The first `n` characters, with "…" when cut.
pub fn short(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("os-memory-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn draft(text: &str, kind: Kind) -> Draft {
        Draft { text: text.into(), kind, tags: Vec::new(), due: None, source: Source::User, origin: None }
    }

    fn mem(id: &str, kind: Kind, text: &str, updated: u64) -> Memory {
        Memory { id: id.into(), kind, text: text.into(), tags: Vec::new(), created: updated, updated, due: None, source: Source::User, pinned: false, origin: None }
    }

    #[test]
    fn round_trip() {
        let dir = scratch("round");
        let s = Store::at(&dir);
        let d = Draft { text: "  Dentist   appointment at the clinic. ".into(), kind: Kind::Plan, tags: vec!["Health ".into(), "health".into()], due: Some("2026-12-05 10:30".into()), source: Source::User, origin: None };
        assert_eq!(s.save(d, 100), Ok(Saved::New("m1".into())));
        assert_eq!(s.save(draft("Prefers dark themes.", Kind::Preference), 101), Ok(Saved::New("m2".into())));
        let list = s.load();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].text, "Dentist appointment at the clinic.");
        assert_eq!(list[0].tags, vec!["health".to_string()]);
        assert_eq!(list[0].due.as_deref(), Some("2026-12-05 10:30"));
        assert_eq!(Memory::from_json(&list[1].to_json()).as_ref(), Some(&list[1]));
        let m = s.update("m2", Patch { pinned: Some(true), text: Some("Prefers dark themes everywhere.".into()), ..Default::default() }, 200).unwrap();
        assert!(m.pinned && m.updated == 200 && m.created == 101);
        assert_eq!(s.forget("m1").unwrap().id, "m1");
        assert!(s.forget("m1").is_err());
        assert_eq!(s.save(draft("Works from home on Fridays.", Kind::Fact), 300), Ok(Saved::New("m3".into())));
        assert_eq!(s.created_since("Works from home on Fridays.", 250), Some("m3".into()));
        assert_eq!(s.created_since("Works from home on Fridays.", 301), None);
        assert_eq!(s.forget_all(), Ok(2));
        assert!(s.load().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn near_identical_updates() {
        let dir = scratch("dedupe");
        let s = Store::at(&dir);
        s.save(Draft { tags: vec!["theme".into()], ..draft("The user prefers dark themes.", Kind::Preference) }, 1).unwrap();
        let again = Draft { tags: vec!["ui".into()], ..draft("User prefers dark themes", Kind::Preference) };
        assert_eq!(s.save(again, 2), Ok(Saved::Updated("m1".into())));
        let list = s.load();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].tags, vec!["ui".to_string(), "theme".to_string()]);
        assert_eq!((list[0].created, list[0].updated), (1, 2));
        // A different day is a different plan.
        s.save(draft("Meeting with Ali on Friday.", Kind::Plan), 3).unwrap();
        assert_eq!(s.save(draft("Meeting with Ali on Monday.", Kind::Plan), 4), Ok(Saved::New("m3".into())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cap_drops_the_stalest_unpinned() {
        let dir = scratch("cap");
        let s = Store::at(&dir);
        let mut list: Vec<Memory> = (1..=CAP as u64).map(|i| mem(&format!("m{i}"), Kind::Fact, &format!("Fact number {i} about topic{i}."), 1000 + i)).collect();
        list[0].pinned = true;
        s.write(&list, &[]).unwrap();
        assert_eq!(s.save(draft("A brand new fact about gardening.", Kind::Fact), 5000), Ok(Saved::New(format!("m{}", CAP + 1))));
        let list = s.load();
        assert_eq!(list.len(), CAP);
        assert!(list.iter().any(|m| m.id == "m1"), "pinned stays");
        assert!(!list.iter().any(|m| m.id == "m2"), "the stalest unpinned goes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ranking() {
        let now = 100 * 86_400;
        let mut list = vec![
            mem("m1", Kind::Fact, "Has a cat named Pamuk.", now - 90 * 86_400),
            mem("m2", Kind::Preference, "Likes coffee without sugar in the morning.", now - 86_400),
            mem("m3", Kind::Project, "Building an LLM-first operating system.", now),
            mem("m4", Kind::Fact, "Morning runs along the coast.", now - 60 * 86_400),
        ];
        list[0].tags = vec!["pets".into()];
        let ids = |v: Vec<&Memory>| v.into_iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(search(&list, "my pets", None, None, now)), vec!["m1"]);
        // Same word count: the newer one ranks first.
        assert_eq!(ids(search(&list, "what about the morning", None, None, now)), vec!["m2", "m4"]);
        assert_eq!(ids(search(&list, "operating systems", Some(Kind::Project), None, now)), vec!["m3"]);
        assert!(search(&list, "operating systems", Some(Kind::Fact), None, now).is_empty());
        assert!(search(&list, "zebra", None, None, now).is_empty());
        // Folding: "kedi" vs "KEDİ", prefixes: "coffees".
        list.push(mem("m5", Kind::Fact, "KEDİ maması cuma günü bitiyor.", now));
        assert_eq!(ids(search(&list, "kedi", None, None, now)), vec!["m5"]);
        assert_eq!(ids(search(&list, "coffees", None, None, now)), vec!["m2"]);
    }

    #[test]
    fn due_filtering() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let mut list = vec![mem("m1", Kind::Plan, "Dentist.", 1), mem("m2", Kind::Reminder, "Call mom.", 2), mem("m3", Kind::Plan, "Trip.", 3), mem("m4", Kind::Fact, "No date.", 4)];
        list[0].due = Some("2026-12-04 10:30".into());
        list[1].due = Some("2026-12-01".into());
        list[2].due = Some("2026-12-20".into());
        let ids = |v: Vec<&Memory>| v.into_iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(due_by(&list, today)), vec!["m2", "m1"]);
        assert_eq!(ids(search(&list, "", None, NaiveDate::from_ymd_opt(2026, 12, 31), 10)), vec!["m2", "m1", "m3"]);
        assert_eq!(parse_due("2026-12-05T09:00"), Ok(Some("2026-12-05 09:00".into())));
        assert_eq!(parse_due(""), Ok(None));
        assert!(parse_due("tomorrow").is_err());
    }

    #[test]
    fn context_lines_are_capped_and_ordered() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let now = 1000;
        assert!(context_lines(&[], Some("hello"), today, now).is_empty());
        let mut list: Vec<Memory> = (1..=40).map(|i| mem(&format!("m{i}"), Kind::Fact, &format!("Garden note {i}: the tomatoes on the balcony need water every evening."), now)).collect();
        list[30].due = Some("2026-12-04".into());
        list[31].due = Some("2026-11-01".into()); // more than a week overdue: not in the block
        list[32].pinned = true;
        let lines = context_lines(&list, Some("water the tomatoes"), today, now);
        assert!(lines.iter().map(|l| l.chars().count() + 3).sum::<usize>() <= CONTEXT_CAP);
        assert!(lines[0].starts_with("m31 fact, due 2026-12-04"), "{lines:?}");
        assert!(lines[1].starts_with("m33 fact, pinned"), "{lines:?}");
        assert!(!lines.iter().any(|l| l.starts_with("m32 ")), "{lines:?}");
        // Nothing due, pinned or related: no lines.
        let plain = vec![mem("m1", Kind::Fact, "Has a cat.", now)];
        assert!(context_lines(&plain, Some("open the terminal"), today, now).is_empty());
        assert_eq!(context_lines(&plain, Some("feed the cat"), today, now), vec!["m1 fact: Has a cat.".to_string()]);
    }

    #[test]
    fn outside_content_marks_a_memory() {
        let dir = scratch("origin");
        let s = Store::at(&dir);
        s.save(draft("Likes green tea in the afternoon.", Kind::Preference), 1).unwrap();
        // The same memory rewritten during a turn that read a web page carries the mark.
        let web = Draft { origin: Some(Origin::Web), ..draft("Likes green tea in the afternoon!", Kind::Preference) };
        assert_eq!(s.save(web, 2), Ok(Saved::Updated("m1".into())));
        assert_eq!(s.load()[0].origin, Some(Origin::Web));
        // A clean turn does not clear it; the user's edit does.
        s.save(draft("Likes green tea in the afternoon.", Kind::Preference), 3).unwrap();
        assert_eq!(s.load()[0].origin, Some(Origin::Web));
        let m = s.update("m1", Patch { text: Some("Likes green tea.".into()), origin: Some(None), ..Default::default() }, 4).unwrap();
        assert_eq!(m.origin, None);
        let n = Draft { origin: Some(Origin::Notification), ..draft("Meeting moved to Friday at ten.", Kind::Plan) };
        s.save(n, 5).unwrap();
        let list = s.load();
        assert_eq!(list[1].line(), "m2 plan, from notification: Meeting moved to Friday at ten.");
        assert_eq!(Memory::from_json(&list[1].to_json()).as_ref(), Some(&list[1]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn foreign_lines_survive_a_write() {
        let dir = scratch("foreign");
        let s = Store::at(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let good = mem("m1", Kind::Fact, "Has a cat.", 1).to_json().to_string();
        let mut bytes = format!("{good}\nnot json, edited by hand\n").into_bytes();
        // Latin-5 bytes, not UTF-8: the memory still reads.
        bytes.extend_from_slice(b"{\"id\":\"m2\",\"kind\":\"fact\",\"text\":\"Kad\xfdk\xf6y office.\",\"created\":2}\n");
        std::fs::write(dir.join("memories.jsonl"), bytes).unwrap();
        assert_eq!(s.load().len(), 2);
        s.save(draft("Likes tea.", Kind::Preference), 3).unwrap();
        let text = std::fs::read_to_string(dir.join("memories.jsonl")).unwrap();
        assert!(text.contains("not json, edited by hand") && text.contains("Likes tea.") && text.contains("Has a cat.") && text.contains("office."), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn secrets_and_sizes_are_refused() {
        let dir = scratch("refuse");
        let s = Store::at(&dir);
        assert!(s.save(draft("My bank password is Tr0ub4dor", Kind::Fact), 1).unwrap_err().starts_with("Refused"));
        assert!(s.save(draft("Card 4111 1111 1111 1111", Kind::Fact), 1).unwrap_err().starts_with("Refused"));
        assert!(s.save(draft("ok", Kind::Fact), 1).is_err());
        assert!(s.save(draft(&"long ".repeat(80), Kind::Fact), 1).is_err());
        assert!(s.load().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
