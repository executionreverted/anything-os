//! Tile operations: what a key does to its tile without the agent. A Button's or Actions chip's `do`,
//! a Keypad key, an Input's Enter, a Form's save and a Timer's controls are lists of operations on the
//! tile's state (state.json), applied in order; the shell saves the state once they all succeed (none
//! is kept when one fails) and the tile redraws from it.
//!
//! A value is JSON as written, or an expression when it is a string starting with `=` (expr.rs). Every
//! expression in one `set` reads the state as it was before that `set`. Keys are paths: `draft.title`,
//! `notes.0.done` (a number indexes a list).
//!
//!   {"set": {"expr": "=state.expr + '7'", "mode": "work"}}   {"toggle": "lights"}   {"clear": "expr"}
//!   {"append": "log", "value": "=now"}   {"remove": "log", "at": -1}
//!   {"submit": "entry", "to": "notes"}   a Form's draft becomes a record {…fields, ts} in the list (or
//!                                        replaces the record it was loaded from), and the draft clears
//!   {"load": "entry", "from": "notes", "at": 2}   fills the draft from a record, to edit it
//! Collections (os-collections, shared by tiles and the agent; the shell writes them before it saves the
//! state, and a refused write keeps the state as it was):
//!   {"submit": "entry", "to": "@expenses"}   the draft becomes a record of the collection (or changes
//!                                            the record it was loaded from, its `_id`), then clears
//!   {"insert": "expenses", "value": {"amount": "=state.n", "note": "tip"}}
//!   {"update": "expenses", "id": V, "value": {"paid": true}}   {"delete": "expenses", "id": V}
//! Bridges (to the OS and other apps; the shell carries them out after the state is saved):
//!   {"copy": V} the clipboard · {"paste": "key"} the clipboard into the state · {"notify": V, "body": V}
//!   {"open": "https://…"} · {"launch": "firefox"} an installed app by desktop id · {"focus": "class"}
//!   {"write": "~/notes/inbox.md", "line": V} appends a line (the user allows it once per tile and file;
//!   the activity ledger can undo it) · {"run": [argv]} an allowed command (action.rs) · {"ask": V} a
//!   prompt to the agent
//! Media and documents (the shell hands them to os-mcp, which checks them again):
//!   {"download": V, "kind": "audio"} downloads an http(s) link (or "clipboard": the link on the
//!   clipboard) with yt-dlp as a background job (kind audio or video, V or an expression) ·
//!   {"cancel_download": V} stops a job by its id · {"scroll": V} opens a document (os-docs id) the way
//!   the artifacts panel does
//! Notes: {"note": V} opens a note of the user's vault (V vault-relative, "Projects/Plan.md"; nothing
//! when V is empty) in the note view; the shell keeps the path inside the vault (os-notes)
//! Logic (a tile with `logic`, os-logic): {"key": "step"} hands a key to its `key(state, k)` after the
//! state is saved (an on-tile key that does what a keyboard key does; 1 to 16 of a-z and 0-9)
//!
//! This module has no GPUI dependency: os-mcp includes it (`#[path]`) to check a tile's operations
//! when the agent renders it.
use super::action::{self, Run};
use super::expr::{self, Env, Expr};
use serde_json::{Map, Value};

/// Operations in one list.
pub const MAX_OPS: usize = 12;
/// Items a state list keeps (the oldest go first).
pub const LIST_MAX: usize = 500;
/// The longest line `write` appends.
const LINE_MAX: usize = 1000;
const PATH_DEPTH: usize = 4;

/// A state path: keys, and indexes into lists.
pub type Path = Vec<String>;

/// A literal value or an expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Lit(Value),
    Expr(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Set(Vec<(Path, Arg)>),
    Toggle(Path),
    Append(Path, Arg),
    Remove(Path, Arg),
    Clear(Path),
    /// `defaults`: what the form's fields show before the user touches them (the renderer fills them in).
    Submit { form: Path, to: Path, defaults: Map<String, Value> },
    Load { form: Path, from: Path, at: Arg },
    /// A Form's draft saved into a collection (`to: "@name"`).
    Save { form: Path, collection: String, defaults: Map<String, Value> },
    Insert { collection: String, value: Vec<(String, Arg)> },
    Update { collection: String, id: Arg, value: Vec<(String, Arg)> },
    Delete { collection: String, id: Arg },
    Copy(Arg),
    Paste(Path),
    Notify(Arg, Option<Arg>),
    Launch(String),
    Write { file: String, line: Arg },
    /// An allowed command; `open` and `focus` become one.
    Run(Run),
    Ask(Arg),
    /// A key for the tile's logic (`key(state, k)`).
    Key(String),
    /// A link (or "clipboard") to download, audio or video.
    Download { url: Arg, kind: Arg },
    CancelDownload(Arg),
    Scroll(Arg),
    /// Open a vault note (its vault-relative path).
    Note(Arg),
}

/// What the host carries out after the state is saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Copy(String),
    /// Read the clipboard into this state path.
    Paste(Path),
    Launch(String),
    /// Append `line` to `file` (a checked ~/ path).
    Write { file: String, line: String },
    Run(Run),
    Ask(String),
    /// Hand this key to the tile's logic.
    Key(String),
    /// Download a checked http(s) link (None: the one on the clipboard), "audio" or "video".
    Download { url: Option<String>, kind: String },
    /// Stop the download job with this id.
    CancelDownload(String),
    /// Open the document (os-docs id) as a scroll.
    Scroll(String),
    /// Open this vault note (vault-relative) in the note view.
    Note(String),
    /// A collection write: a new record (`id` None), a change to one (only the given fields), or a
    /// delete (`fields` None).
    Collection { name: String, id: Option<String>, fields: Option<Map<String, Value>> },
}

const VERBS: [&str; 24] = [
    "set", "toggle", "append", "remove", "clear", "submit", "load", "copy", "paste", "notify", "open", "launch", "focus", "write", "run", "ask", "insert",
    "update", "delete", "key", "download", "cancel_download", "scroll", "note",
];

/// The verbs a row of a source's data may carry (Records rows of `items`): bridges to the OS that
/// never write a file, run a program or reach the agent, since the data may come from anywhere.
pub const ROW_VERBS: [&str; 3] = ["copy", "cancel_download", "scroll"];

/// The longest link a download takes.
pub const URL_MAX: usize = 2048;

/// A link yt-dlp may fetch: http or https, at most [`URL_MAX`] characters, a host, no spaces or
/// control characters. Returns it trimmed.
pub fn media_url(u: &str) -> Result<String, String> {
    let u = u.trim();
    let lower = u.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"));
    let host = rest.map(|r| r.split(['/', '?', '#']).next().unwrap_or(""));
    if u.chars().count() > URL_MAX {
        return Err(format!("download: a link of at most {URL_MAX} characters"));
    }
    if host.is_none_or(|h| h.is_empty() || h.starts_with('@')) || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("download: an http:// or https:// link".into());
    }
    Ok(u.to_string())
}

/// A download job's id: 1 to 32 of a-z and 0-9.
pub fn job_id_ok(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// A document's id (os-docs' rule): 1 to 64 of a-z, 0-9 and -, not starting with -.
pub fn doc_id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len()) && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A row's own operations (a source's data): only [`ROW_VERBS`].
pub fn parse_row(v: &Value) -> Result<Vec<Op>, String> {
    let items: Vec<&Value> = match v {
        Value::Array(a) => a.iter().collect(),
        other => vec![other],
    };
    if let Some(bad) = items.iter().filter_map(|op| op.as_object()).flat_map(|m| m.keys()).find(|k| VERBS.contains(&k.as_str()) && !ROW_VERBS.contains(&k.as_str())) {
        return Err(format!("a row of data may only {}, not {bad}", ROW_VERBS.join(", ")));
    }
    parse(v)
}

/// Reads a `do`: one operation or a list of them.
pub fn parse(v: &Value) -> Result<Vec<Op>, String> {
    let items: Vec<&Value> = match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(_) => vec![v],
        _ => return Err("do: an operation {\"set\": {...}} or a list of them".into()),
    };
    if items.is_empty() || items.len() > MAX_OPS {
        return Err(format!("do: 1 to {MAX_OPS} operations"));
    }
    items.iter().enumerate().map(|(i, op)| parse_op(op).map_err(|e| format!("do[{i}]: {e}"))).collect()
}

fn parse_op(v: &Value) -> Result<Op, String> {
    let Some(m) = v.as_object() else { return Err("an operation is an object, e.g. {\"set\": {\"n\": 1}}".into()) };
    let verbs: Vec<&str> = VERBS.iter().copied().filter(|k| m.contains_key(*k)).collect();
    let [verb] = verbs.as_slice() else {
        return Err(format!("needs exactly one of {}", VERBS.join(", ")));
    };
    let allowed: &[&str] = match *verb {
        "append" => &["value"],
        "remove" => &["at"],
        "submit" => &["to"],
        "load" => &["from", "at"],
        "notify" => &["body"],
        "write" => &["line"],
        "insert" => &["value"],
        "update" => &["id", "value"],
        "delete" => &["id"],
        "download" => &["kind"],
        _ => &[],
    };
    if let Some(extra) = m.keys().find(|k| k.as_str() != *verb && !allowed.contains(&k.as_str())) {
        return Err(format!("{verb} does not take \"{extra}\""));
    }
    let main = &m[*verb];
    let need = |k: &str| m.get(k).filter(|v| !v.is_null()).ok_or_else(|| format!("{verb} needs \"{k}\""));
    let path_of = |v: &Value| v.as_str().ok_or_else(|| format!("{verb}: a state key (text)")).and_then(key_path);
    Ok(match *verb {
        "set" => {
            let Some(pairs) = main.as_object().filter(|p| !p.is_empty()) else { return Err("set: {\"key\": value, ...}".into()) };
            Op::Set(pairs.iter().map(|(k, v)| Ok((key_path(k)?, arg(v)?))).collect::<Result<_, String>>()?)
        }
        "toggle" => Op::Toggle(path_of(main)?),
        "append" => Op::Append(path_of(main)?, arg(need("value")?)?),
        "remove" => Op::Remove(path_of(main)?, arg(need("at")?)?),
        "clear" => Op::Clear(path_of(main)?),
        "submit" => match need("to")?.as_str().and_then(|t| t.strip_prefix('@')) {
            Some(name) => Op::Save { form: path_of(main)?, collection: collection_name(name)?, defaults: Map::new() },
            None => Op::Submit { form: path_of(main)?, to: path_of(need("to")?)?, defaults: Map::new() },
        },
        "insert" => Op::Insert { collection: collection_name(main.as_str().unwrap_or(""))?, value: field_args(need("value")?)? },
        "update" => Op::Update { collection: collection_name(main.as_str().unwrap_or(""))?, id: arg(need("id")?)?, value: field_args(need("value")?)? },
        "delete" => Op::Delete { collection: collection_name(main.as_str().unwrap_or(""))?, id: arg(need("id")?)? },
        "load" => Op::Load { form: path_of(main)?, from: path_of(need("from")?)?, at: arg(need("at")?)? },
        "copy" => Op::Copy(arg(main)?),
        "paste" => Op::Paste(path_of(main)?),
        "notify" => Op::Notify(arg(main)?, m.get("body").map(arg).transpose()?),
        "open" => match main.as_str() {
            Some(url) => Op::Run(action::check(&["xdg-open".to_string(), url.to_string()])?),
            None => return Err("open: an https:// address".into()),
        },
        "launch" => match main.as_str() {
            Some(id) if desktop_id_ok(id) => Op::Launch(id.trim_end_matches(".desktop").to_string()),
            _ => return Err("launch: an installed app's desktop id, e.g. \"firefox\" or \"org.gnome.Calculator\"".into()),
        },
        "focus" => match main.as_str() {
            Some(class) => {
                let argv = ["hyprctl".to_string(), "dispatch".to_string(), format!("hl.dsp.focus({{ window = \"class:{class}\" }})")];
                Op::Run(action::check(&argv).map_err(|_| "focus: a window class (letters, digits, . _ -)".to_string())?)
            }
            None => return Err("focus: a window class".into()),
        },
        "write" => {
            let file = main.as_str().ok_or("write: a file under ~ (\"~/notes/inbox.md\")")?;
            writable_file(file)?;
            Op::Write { file: file.to_string(), line: arg(need("line")?)? }
        }
        "run" => Op::Run(action::parse(main)?),
        "ask" => Op::Ask(arg(main)?),
        "download" => {
            // A literal link is checked now; an expression when it runs.
            if let Some(u) = main.as_str().filter(|u| !u.trim_start().starts_with('=') && *u != "clipboard") {
                media_url(u)?;
            }
            let kind = m.get("kind").cloned().unwrap_or(Value::from("audio"));
            if let Some(k) = kind.as_str().filter(|k| !k.trim_start().starts_with('=')) {
                media_kind(k)?;
            }
            Op::Download { url: arg(main)?, kind: arg(&kind)? }
        }
        "cancel_download" => Op::CancelDownload(arg(main)?),
        "scroll" => Op::Scroll(arg(main)?),
        "key" => match main.as_str() {
            Some(k) if logic_key_ok(k) => Op::Key(k.to_string()),
            _ => return Err("key: a key for the tile's logic, 1 to 16 of a-z and 0-9 (\"step\", \"space\")".into()),
        },
        "note" => match arg(main)? {
            Arg::Lit(Value::String(p)) if !note_path_ok(&p) => return Err("note: a note's path inside the vault (\"Projects/Plan.md\")".into()),
            Arg::Lit(v) if !v.is_string() => return Err("note: a note's path (text, or an =expression)".into()),
            a => Op::Note(a),
        },
        _ => unreachable!("VERBS covers every verb"),
    })
}

/// A vault-relative note path as a tile may name it: no absolute path, no `..`, no hidden part (the
/// shell confines it again, symlinks included).
pub fn note_path_ok(p: &str) -> bool {
    let p = p.trim();
    !p.starts_with(['/', '~', '\\']) && p.len() <= 400 && !p.chars().any(char::is_control) && p.split('/').all(|c| c != ".." && !c.starts_with('.'))
}

/// A name `{"key": k}` may hand to logic: 1 to 16 of a-z and 0-9.
pub fn logic_key_ok(k: &str) -> bool {
    (1..=16).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// A value: an expression when it is text starting with `=`.
fn arg(v: &Value) -> Result<Arg, String> {
    match v.as_str().map(str::trim_start) {
        Some(s) if s.starts_with('=') => Ok(Arg::Expr(expr::parse(s)?)),
        _ => Ok(Arg::Lit(v.clone())),
    }
}

/// A collection's name (os-collections' rule: 1 to 40 of a-z, 0-9, _ and -).
pub fn collection_name(s: &str) -> Result<String, String> {
    let ok = !s.is_empty()
        && s.len() <= 40
        && s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if ok {
        Ok(s.to_string())
    } else {
        Err(format!("\"{s}\" is not a collection name (a-z, 0-9, _ and -, e.g. \"expenses\")"))
    }
}

/// A record's fields: {"field": value or "=expression", ...}.
fn field_args(v: &Value) -> Result<Vec<(String, Arg)>, String> {
    let Some(m) = v.as_object().filter(|m| !m.is_empty()) else { return Err("value: the record's fields, {\"amount\": \"=state.n\"}".into()) };
    m.iter().map(|(k, v)| Ok((k.clone(), arg(v)?))).collect()
}

/// "draft.title" or "notes.0.done": keys of letters, digits, _ and -, and list indexes.
pub fn key_path(s: &str) -> Result<Path, String> {
    let parts: Vec<String> = s.split('.').map(str::to_string).collect();
    let ok = |p: &String| !p.is_empty() && p.len() <= 40 && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if parts.is_empty() || parts.len() > PATH_DEPTH || !parts.iter().all(ok) || parts[0].chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("\"{s}\" is not a state key (letters, digits, _ and -, joined by dots, at most {PATH_DEPTH} deep)"));
    }
    Ok(parts)
}

fn desktop_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.starts_with(['.', '-']) && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// A file under the home folder: `~/` and a relative path without `..`, empty or hidden parts (only
/// `~/.config/os/` may be hidden). Returns the path relative to the home folder.
pub fn home_file(p: &str) -> Result<String, String> {
    let rest = p.strip_prefix("~/").ok_or_else(|| format!("\"{p}\": a path under the home folder, starting with ~/"))?;
    let parts: Vec<&str> = rest.split('/').collect();
    let under_os = rest.starts_with(".config/os/");
    let bad = parts.iter().enumerate().any(|(i, part)| {
        part.is_empty() || *part == "." || *part == ".." || part.chars().any(|c| c.is_control() || c == '\\') || (part.starts_with('.') && !(under_os && i < 2))
    });
    if bad || rest.chars().count() > 200 {
        return Err(format!("\"{p}\": no hidden folders (but ~/.config/os/), no .. or empty parts"));
    }
    Ok(rest.to_string())
}

/// A text file a tile may append to: a home file (see [`home_file`]) ending in .md, .txt, .csv,
/// .log or .jsonl.
pub fn writable_file(p: &str) -> Result<String, String> {
    let rest = home_file(p)?;
    let ext = rest.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if !["md", "txt", "csv", "log", "jsonl"].contains(&ext.as_str()) {
        return Err(format!("write: \"{p}\" must be a .md, .txt, .csv, .log or .jsonl file"));
    }
    Ok(rest)
}

/// The largest file a `file` source reads.
pub const FILE_MAX: u64 = 256 * 1024;
/// Lines a `file` source's `lines` and `tail` hold.
const FILE_LINES: usize = 40;

/// What a `file` source yields for a file's text: a .json file's JSON, else {text, lines (the first
/// 40 non-empty lines), tail (the last 40, newest last), count}.
pub fn file_data(rel: &str, text: &str) -> Value {
    if rel.to_ascii_lowercase().ends_with(".json") {
        if let Ok(v) = serde_json::from_str(text) {
            return v;
        }
    }
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let tail = &lines[lines.len().saturating_sub(FILE_LINES)..];
    serde_json::json!({ "text": text.trim(), "lines": &lines[..lines.len().min(FILE_LINES)], "tail": tail, "count": lines.len() })
}

/// Entries a folder `watch` lists at most.
const DIR_ENTRIES: usize = 100;

/// One entry of a watched folder: name, is it a folder, size in bytes, modified (unix seconds).
pub type DirEntry = (String, bool, u64, u64);

/// What a folder `watch` yields: {entries: [{name, dir, size, modified}] newest first (no hidden
/// ones, at most 100), count (all visible entries), files, folders}.
pub fn dir_data(mut entries: Vec<DirEntry>) -> Value {
    entries.retain(|e| !e.0.starts_with('.'));
    entries.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
    let folders = entries.iter().filter(|e| e.1).count();
    let count = entries.len();
    let list: Vec<Value> = entries
        .into_iter()
        .take(DIR_ENTRIES)
        .map(|(name, dir, size, modified)| serde_json::json!({ "name": name, "dir": dir, "size": size, "modified": modified }))
        .collect();
    serde_json::json!({ "entries": list, "count": count, "files": count - folders, "folders": folders })
}

/// The value at a path.
pub fn get<'a>(v: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(v, |cur, k| match cur {
        Value::Object(m) => m.get(k),
        Value::Array(a) => a.get(k.parse::<usize>().ok()?),
        _ => None,
    })
}

/// Puts a value at a path, making the objects on the way. An index must name an existing item.
pub fn put(v: &mut Value, path: &[String], x: Value) -> Result<(), String> {
    let Some((last, parents)) = path.split_last() else { return Err("empty key".into()) };
    let mut cur = v;
    for k in parents {
        if cur.is_null() {
            *cur = Value::Object(Map::new());
        }
        cur = match cur {
            Value::Object(m) => m.entry(k.clone()).or_insert(Value::Null),
            Value::Array(a) => k.parse::<usize>().ok().and_then(|i| a.get_mut(i)).ok_or_else(|| format!("no item {k}"))?,
            _ => return Err(format!("{} is not an object", path.join("."))),
        };
    }
    if cur.is_null() {
        *cur = Value::Object(Map::new());
    }
    match cur {
        Value::Object(m) => {
            m.insert(last.clone(), x);
        }
        Value::Array(a) => *a.get_mut(last.parse::<usize>().map_err(|_| format!("{last} is not an index"))?).ok_or_else(|| format!("no item {last}"))? = x,
        _ => return Err(format!("{} is not an object", path.join("."))),
    }
    Ok(())
}

/// Removes the value at a path (nothing happens when it is not there).
fn take(v: &mut Value, path: &[String]) {
    let Some((last, parents)) = path.split_last() else { return };
    let mut cur = v;
    for k in parents {
        cur = match cur {
            Value::Object(m) => match m.get_mut(k) {
                Some(x) => x,
                None => return,
            },
            Value::Array(a) => match k.parse::<usize>().ok().and_then(|i| a.get_mut(i)) {
                Some(x) => x,
                None => return,
            },
            _ => return,
        };
    }
    match cur {
        Value::Object(m) => {
            m.remove(last);
        }
        Value::Array(a) => {
            if let Some(i) = last.parse::<usize>().ok().filter(|i| *i < a.len()) {
                a.remove(i);
            }
        }
        _ => {}
    }
}

/// The clock an apply reads: unix seconds now, and when the local day began.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub now: f64,
    pub today: f64,
}

/// Applies `ops` to `state` (an object; null becomes one) with the tile's source `data`. All or
/// nothing: on an error the state is as it was. Returns what the host should carry out.
pub fn apply(state: &mut Value, ops: &[Op], data: &Value, clock: Clock) -> Result<Vec<Effect>, String> {
    let mut next = if state.is_object() { state.clone() } else { Value::Object(Map::new()) };
    let mut effects = Vec::new();
    for op in ops {
        let before = next.clone();
        let env = Env::new(&before, data, clock.now, clock.today);
        let value = |a: &Arg| match a {
            Arg::Lit(v) => Ok(v.clone()),
            Arg::Expr(e) => expr::eval(e, &env),
        };
        let words = |a: &Arg| value(a).map(|v| expr::text(&v));
        match op {
            Op::Set(pairs) => {
                for (path, a) in pairs {
                    let v = value(a)?;
                    if v.is_null() {
                        take(&mut next, path);
                    } else {
                        put(&mut next, path, v)?;
                    }
                }
            }
            Op::Toggle(path) => {
                let on = get(&next, path).is_some_and(expr::truthy);
                put(&mut next, path, Value::Bool(!on))?;
            }
            Op::Append(path, a) => {
                let v = value(a)?;
                push(&mut next, path, v)?;
            }
            Op::Remove(path, at) => {
                let i = value(at)?;
                let list = list_mut(&mut next, path)?;
                let i = item_index(&i, list.len())?;
                list.remove(i);
            }
            Op::Clear(path) => take(&mut next, path),
            Op::Submit { form, to, defaults } => {
                let draft = get(&next, form).and_then(Value::as_object).cloned().unwrap_or_default();
                let mut record = defaults.clone();
                record.extend(draft.into_iter().filter(|(k, _)| k != "_i"));
                if !record.values().any(expr::truthy) {
                    return Err("the form is empty".into());
                }
                let editing = get(&next, form).and_then(|d| d.get("_i")).and_then(Value::as_u64).map(|i| i as usize);
                let list = list_mut(&mut next, to)?;
                match editing.filter(|i| *i < list.len()) {
                    Some(i) => {
                        let ts = list[i].get("ts").cloned().unwrap_or_else(|| Value::from(clock.now as i64));
                        record.insert("ts".into(), ts);
                        list[i] = Value::Object(record);
                    }
                    None => {
                        record.insert("ts".into(), Value::from(clock.now as i64));
                        push(&mut next, to, Value::Object(record))?;
                    }
                }
                take(&mut next, form);
            }
            Op::Load { form, from, at } => {
                let i = value(at)?;
                let list = get(&next, from).and_then(Value::as_array).cloned().unwrap_or_default();
                let i = item_index(&i, list.len())?;
                let mut draft = list[i].as_object().cloned().ok_or("that item is not a record")?;
                draft.remove("ts");
                draft.insert("_i".into(), Value::from(i));
                put(&mut next, form, Value::Object(draft))?;
            }
            Op::Save { form, collection, defaults } => {
                let draft = get(&next, form).and_then(Value::as_object).cloned().unwrap_or_default();
                let id = draft.get("_id").and_then(Value::as_str).map(str::to_string);
                let mut fields = if id.is_some() { Map::new() } else { defaults.clone() };
                fields.extend(draft.into_iter().filter(|(k, _)| k != "_i" && k != "_id"));
                if !fields.values().any(expr::truthy) {
                    return Err("the form is empty".into());
                }
                effects.push(Effect::Collection { name: collection.clone(), id, fields: Some(fields) });
                take(&mut next, form);
            }
            Op::Insert { collection, value: pairs } | Op::Update { collection, value: pairs, .. } => {
                let fields = pairs.iter().map(|(k, a)| Ok((k.clone(), value(a)?))).collect::<Result<Map<_, _>, String>>()?;
                let id = match op {
                    Op::Update { id, .. } => Some(record_id(&value(id)?)?),
                    _ => None,
                };
                effects.push(Effect::Collection { name: collection.clone(), id, fields: Some(fields) });
            }
            Op::Delete { collection, id } => effects.push(Effect::Collection { name: collection.clone(), id: Some(record_id(&value(id)?)?), fields: None }),
            Op::Copy(a) => effects.push(Effect::Copy(words(a)?)),
            Op::Paste(path) => effects.push(Effect::Paste(path.clone())),
            Op::Notify(title, body) => {
                let mut argv = vec!["notify-send".to_string(), "-a".to_string(), "OS".to_string(), plain(&words(title)?)];
                if let Some(b) = body {
                    argv.push(plain(&words(b)?));
                }
                effects.push(Effect::Run(action::check(&argv)?));
            }
            Op::Launch(id) => effects.push(Effect::Launch(id.clone())),
            Op::Write { file, line } => {
                let line = words(line)?.replace(['\n', '\r'], " ").trim().to_string();
                if line.is_empty() {
                    return Err("nothing to write".into());
                }
                effects.push(Effect::Write { file: file.clone(), line: line.chars().take(LINE_MAX).collect() });
            }
            Op::Run(run) => effects.push(Effect::Run(run.clone())),
            Op::Ask(a) => effects.push(Effect::Ask(words(a)?)),
            Op::Key(k) => effects.push(Effect::Key(k.clone())),
            Op::Download { url, kind } => {
                let url = words(url)?;
                let url = if url.trim() == "clipboard" { None } else { Some(media_url(&url)?) };
                effects.push(Effect::Download { url, kind: media_kind(&words(kind)?)? });
            }
            Op::CancelDownload(id) => {
                let id = words(id)?;
                if !job_id_ok(&id) {
                    return Err(format!("cancel_download: \"{id}\" is not a download's id"));
                }
                effects.push(Effect::CancelDownload(id));
            }
            Op::Scroll(id) => {
                let id = words(id)?;
                if !doc_id_ok(&id) {
                    return Err(format!("scroll: \"{id}\" is not a document's id"));
                }
                effects.push(Effect::Scroll(id));
            }
            Op::Note(a) => {
                let path = words(a)?.trim().to_string();
                if !path.is_empty() {
                    if !note_path_ok(&path) {
                        return Err(format!("note: \"{path}\" is not a note in the vault"));
                    }
                    effects.push(Effect::Note(path));
                }
            }
        }
    }
    *state = next;
    Ok(effects)
}

/// "audio" or "video".
fn media_kind(k: &str) -> Result<String, String> {
    match k.trim() {
        k @ ("audio" | "video") => Ok(k.to_string()),
        other => Err(format!("download: kind is audio or video, got \"{other}\"")),
    }
}

/// A record id from a value (text, or a number written as text).
fn record_id(v: &Value) -> Result<String, String> {
    let id = expr::text(v);
    if id.is_empty() || id.len() > 40 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err(format!("id: {v} is not a record id"));
    }
    Ok(id)
}

/// Notification text: one line, short, never read as an option.
fn plain(s: &str) -> String {
    let one: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect();
    one.trim().trim_start_matches('-').trim().to_string()
}

fn list_mut<'a>(state: &'a mut Value, path: &[String]) -> Result<&'a mut Vec<Value>, String> {
    if get(state, path).is_none_or(Value::is_null) {
        put(state, path, Value::Array(Vec::new()))?;
    }
    let mut cur = state;
    for k in path {
        cur = match cur {
            Value::Object(m) => m.get_mut(k).ok_or("missing")?,
            Value::Array(a) => k.parse::<usize>().ok().and_then(|i| a.get_mut(i)).ok_or("missing")?,
            _ => return Err(format!("{} is not a list", path.join("."))),
        };
    }
    cur.as_array_mut().ok_or_else(|| format!("{} is not a list", path.join(".")))
}

fn push(state: &mut Value, path: &[String], v: Value) -> Result<(), String> {
    let list = list_mut(state, path)?;
    list.push(v);
    if list.len() > LIST_MAX {
        let extra = list.len() - LIST_MAX;
        list.drain(..extra);
    }
    Ok(())
}

/// An index into a list of `len` (negative counts from the end).
fn item_index(v: &Value, len: usize) -> Result<usize, String> {
    let i = v.as_f64().filter(|x| x.fract() == 0.0).ok_or_else(|| format!("at: {v} is not an index"))?;
    let i = if i < 0.0 { len as f64 + i } else { i };
    if i >= 0.0 && (i as usize) < len {
        Ok(i as usize)
    } else {
        Err(format!("at: no item {v} in a list of {len}"))
    }
}

/// The key paths a list of operations writes (for the lint: a Records list nobody fills).
pub fn written(ops: &[Op]) -> Vec<String> {
    let mut out = Vec::new();
    for op in ops {
        match op {
            Op::Set(pairs) => out.extend(pairs.iter().map(|(p, _)| p.join("."))),
            Op::Toggle(p) | Op::Append(p, _) | Op::Remove(p, _) | Op::Clear(p) | Op::Paste(p) => out.push(p.join(".")),
            Op::Submit { form, to, .. } => out.extend([form.join("."), to.join(".")]),
            Op::Load { form, .. } | Op::Save { form, .. } => out.push(form.join(".")),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CLOCK: Clock = Clock { now: 1000.0, today: 0.0 };

    fn run(state: Value, ops: Value) -> Result<(Value, Vec<Effect>), String> {
        let mut s = state;
        let ops = parse(&ops)?;
        let fx = apply(&mut s, &ops, &json!({ "temp": 7 }), CLOCK)?;
        Ok((s, fx))
    }

    #[test]
    fn a_calculator_types_and_evaluates() {
        let digit = |d: &str| json!({ "set": { "expr": format!("=state.expr + '{d}'") } });
        let mut st = json!(null);
        for k in ["1", "2", "×", "3", "+", "4"] {
            st = run(st, digit(k)).unwrap().0;
        }
        assert_eq!(st["expr"], "12×3+4");
        let equals = json!({ "set": { "res": "=eval(state.expr)", "last": "=state.expr", "expr": null } });
        let (st, _) = run(st, equals.clone()).unwrap();
        assert_eq!(st, json!({ "res": 40, "last": "12×3+4" }), "every value reads the state before the set");
        let back = json!({ "set": { "expr": "=slice(state.last, 0, -1)" } });
        assert_eq!(run(st.clone(), back).unwrap().0["expr"], "12×3+");
        // A broken expression changes nothing.
        let bad = run(json!({ "expr": "7×" }), equals).unwrap_err();
        assert!(bad.contains("incomplete"), "{bad}");
        assert_eq!(run(st, json!([{ "clear": "res" }, { "clear": "last" }])).unwrap().0, json!({}));
    }

    #[test]
    fn set_toggle_append_remove_clear() {
        let (st, _) = run(json!({}), json!([
            { "set": { "n": 2, "draft.title": "=data.temp + 1" } },
            { "toggle": "on" },
            { "append": "log", "value": "=state.n * 10" },
            { "append": "log", "value": 30 },
            { "append": "log", "value": "=now" },
            { "remove": "log", "at": 0 },
            { "set": { "n": "=state.n + len(state.log)" } }
        ])).unwrap();
        assert_eq!(st, json!({ "n": 4, "draft": { "title": 8 }, "on": true, "log": [30, 1000] }));
        let (st, _) = run(st, json!([{ "toggle": "on" }, { "remove": "log", "at": -1 }, { "clear": "draft" }])).unwrap();
        assert_eq!(st, json!({ "n": 4, "on": false, "log": [30] }));
        assert!(run(json!({ "log": [] }), json!({ "remove": "log", "at": 0 })).unwrap_err().contains("no item"));
        assert!(run(json!({ "n": 1 }), json!({ "append": "n", "value": 1 })).unwrap_err().contains("not a list"));
    }

    #[test]
    fn forms_submit_load_and_edit_records() {
        let submit = json!({ "submit": "entry", "to": "notes" });
        let mut ops = parse(&submit).unwrap();
        if let Op::Submit { defaults, .. } = &mut ops[0] {
            defaults.insert("habit".into(), json!("Run"));
        }
        let mut st = json!({ "entry": { "note": "5 km" } });
        apply(&mut st, &ops, &Value::Null, CLOCK).unwrap();
        assert_eq!(st, json!({ "notes": [{ "habit": "Run", "note": "5 km", "ts": 1000 }] }), "the draft clears");
        // Load the record, change it, save it in place (its time stays).
        let (mut st, _) = run(st, json!({ "load": "entry", "from": "notes", "at": 0 })).unwrap();
        assert_eq!(st["entry"], json!({ "habit": "Run", "note": "5 km", "_i": 0 }));
        st["entry"]["note"] = json!("10 km");
        apply(&mut st, &ops, &Value::Null, Clock { now: 2000.0, today: 0.0 }).unwrap();
        assert_eq!(st, json!({ "notes": [{ "habit": "Run", "note": "10 km", "ts": 1000 }] }));
        // An untouched form with no defaults saves nothing.
        assert_eq!(run(json!({}), submit).unwrap_err(), "the form is empty");
        // Records' ticks are paths into the list.
        let (st, _) = run(st, json!({ "toggle": "notes.0.done" })).unwrap();
        assert_eq!(st["notes"][0]["done"], true);
    }

    #[test]
    fn lists_keep_their_newest_items() {
        let mut st = json!({ "log": (0..LIST_MAX).collect::<Vec<_>>() });
        apply(&mut st, &parse(&json!({ "append": "log", "value": "x" })).unwrap(), &Value::Null, CLOCK).unwrap();
        let log = st["log"].as_array().unwrap();
        assert_eq!((log.len(), log[0].clone(), log[LIST_MAX - 1].clone()), (LIST_MAX, json!(1), json!("x")));
    }

    #[test]
    fn bridges_become_effects() {
        let (_, fx) = run(json!({ "res": 42, "line": "milk" }), json!([
            { "copy": "=state.res" },
            { "paste": "clip" },
            { "notify": "Done", "body": "=str(state.res) + ' saved'" },
            { "open": "https://example.org" },
            { "launch": "firefox.desktop" },
            { "focus": "firefox" },
            { "write": "~/notes/inbox.md", "line": "=state.line" },
            { "run": ["playerctl", "next"] },
            { "ask": "=  'Summarize ' + state.line" }
        ])).unwrap();
        assert_eq!(fx[0], Effect::Copy("42".into()));
        assert_eq!(fx[1], Effect::Paste(vec!["clip".into()]));
        assert!(matches!(&fx[2], Effect::Run(r) if r.argv == ["notify-send", "-a", "OS", "Done", "42 saved"]));
        assert!(matches!(&fx[3], Effect::Run(r) if r.argv == ["xdg-open", "https://example.org"] && r.detach));
        assert_eq!(fx[4], Effect::Launch("firefox".into()));
        assert!(matches!(&fx[5], Effect::Run(r) if r.argv[2] == "hl.dsp.focus({ window = \"class:firefox\" })"));
        assert_eq!(fx[6], Effect::Write { file: "~/notes/inbox.md".into(), line: "milk".into() });
        assert_eq!(fx[8], Effect::Ask("Summarize milk".into()));
        let (_, fx) = run(json!({ "pick": 1, "at": { "3,4": "Projects/Os.md" } }), json!([
            { "note": "Daily/2026-12-05.md" },
            { "note": "=state.at['3,4']" },
            { "note": "=state.at['0,0']" }
        ])).unwrap();
        assert_eq!(fx, vec![Effect::Note("Daily/2026-12-05.md".into()), Effect::Note("Projects/Os.md".into())], "an empty path opens nothing");
        for bad in [json!({ "note": "../x.md" }), json!({ "note": "/etc/passwd" }), json!({ "note": ".obsidian/x.md" }), json!({ "note": 3 })] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
        assert!(run(json!({ "p": "a/../../x.md" }), json!({ "note": "=state.p" })).is_err());
        // Notifications never turn into options.
        let (_, fx) = run(json!({}), json!({ "notify": "--icon=x\nhi" })).unwrap();
        assert!(matches!(&fx[0], Effect::Run(r) if r.argv[3] == "icon=x hi"));
    }

    #[test]
    fn unsafe_or_malformed_operations_are_refused() {
        for (bad, why) in [
            (json!({ "write": "/etc/passwd", "line": "x" }), "under the home folder"),
            (json!({ "write": "~/.ssh/authorized_keys", "line": "x" }), "hidden"),
            (json!({ "write": "~/../etc/x.md", "line": "x" }), ".."),
            (json!({ "write": "~/bin/run.sh", "line": "x" }), ".md"),
            (json!({ "open": "file:///etc/passwd" }), "https"),
            (json!({ "launch": "../../bin/sh" }), "desktop id"),
            (json!({ "focus": "a\" }) hl.exec(\"x" }), "window class"),
            (json!({ "run": ["sh", "-c", "x"] }), "not an allowed program"),
            (json!({ "set": { "a b": 1 } }), "not a state key"),
            (json!({ "set": { "0": 1 } }), "not a state key"),
            (json!({ "set": { "n": "=foo()" } }), "unknown name"),
            (json!({ "set": {}, "toggle": "x" }), "exactly one"),
            (json!({ "toggle": "x", "value": 1 }), "does not take"),
            (json!({ "append": "x" }), "needs \"value\""),
            (json!("set n"), "an operation"),
        ] {
            let e = parse(&bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
        assert!(parse(&json!((0..13).map(|_| json!({ "clear": "x" })).collect::<Vec<_>>())).is_err());
        assert!(writable_file("~/.config/os/notes.md").is_ok());
        assert!(home_file("~/.config/other/x.json").is_err());
        assert!(home_file("~/Documents/plan.json").is_ok());
    }

    #[test]
    fn downloads_and_documents_are_checked_bridges() {
        let (st, fx) = run(json!({ "url": " https://youtu.be/abc?t=3 ", "kind": "video" }), json!([
            { "download": "=state.url", "kind": "=state.kind" },
            { "download": "clipboard" },
            { "cancel_download": "m18c2a0f3" },
            { "scroll": "trip-plan" },
            { "clear": "url" }
        ]))
        .unwrap();
        assert_eq!(fx[0], Effect::Download { url: Some("https://youtu.be/abc?t=3".into()), kind: "video".into() });
        assert_eq!(fx[1], Effect::Download { url: None, kind: "audio".into() }, "audio by default, the link from the clipboard");
        assert_eq!(fx[2], Effect::CancelDownload("m18c2a0f3".into()));
        assert_eq!(fx[3], Effect::Scroll("trip-plan".into()));
        assert!(st.get("url").is_none());
        // What the user typed is checked when it runs: nothing happens and the state stays.
        for (state, why) in [
            (json!({ "url": "file:///etc/passwd" }), "http"),
            (json!({ "url": "--exec=rm -rf ~" }), "http"),
            (json!({ "url": "https://x.org/a b" }), "http"),
            (json!({ "url": "https:///nohost" }), "http"),
            (json!({ "url": "" }), "http"),
            (json!({ "url": format!("https://x.org/{}", "a".repeat(URL_MAX)) }), "at most"),
        ] {
            let e = run(state.clone(), json!({ "download": "=state.url" })).unwrap_err();
            assert!(e.contains(why), "{state}: {e}");
        }
        assert!(run(json!({}), json!({ "download": "https://x.org", "kind": "=state.k" })).unwrap_err().contains("audio or video"));
        assert!(run(json!({}), json!({ "cancel_download": "../x" })).unwrap_err().contains("id"));
        assert!(run(json!({}), json!({ "scroll": "a/../../b" })).unwrap_err().contains("id"));
        // A literal is checked when the tile is made.
        assert!(parse(&json!({ "download": "ftp://x.org/a" })).is_err());
        assert!(parse(&json!({ "download": "https://x.org", "kind": "music" })).is_err());
        assert!(parse(&json!({ "download": "https://x.org", "to": "x" })).is_err());
    }

    #[test]
    fn a_row_of_data_carries_only_harmless_bridges() {
        assert!(parse_row(&json!({ "scroll": "trip" })).is_ok());
        assert!(parse_row(&json!([{ "cancel_download": "m1" }, { "copy": "x" }])).is_ok());
        for bad in [json!({ "ask": "do it" }), json!({ "run": ["playerctl", "next"] }), json!({ "write": "~/a.md", "line": "x" }), json!({ "download": "https://x.org" }), json!([{ "copy": "x" }, { "set": { "a": 1 } }])] {
            assert!(parse_row(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn writes_are_one_clean_line() {
        let (_, fx) = run(json!({ "t": "a\nb" }), json!({ "write": "~/n.txt", "line": "=state.t" })).unwrap();
        assert_eq!(fx[0], Effect::Write { file: "~/n.txt".into(), line: "a b".into() });
        assert!(run(json!({}), json!({ "write": "~/n.txt", "line": "=state.t" })).unwrap_err().contains("nothing"));
    }

    #[test]
    fn file_sources_read_text_and_json() {
        let d = file_data("notes/inbox.md", "a

 b 
c
");
        assert_eq!(d, json!({ "text": "a

 b 
c", "lines": ["a", "b", "c"], "tail": ["a", "b", "c"], "count": 3 }));
        let many: String = (0..50).map(|i| format!("{i}
")).collect();
        let d = file_data("log.txt", &many);
        assert_eq!((d["lines"][0].clone(), d["tail"][0].clone(), d["tail"][39].clone()), (json!("0"), json!("10"), json!("49")));
        assert_eq!(file_data("plan.json", "{\"a\": 1}"), json!({ "a": 1 }));
        assert_eq!(file_data("bad.json", "{")["text"], "{");
    }

    #[test]
    fn folders_list_newest_first_without_hidden_entries() {
        let d = dir_data(vec![("a.txt".into(), false, 3, 10), (".git".into(), true, 0, 99), ("b".into(), true, 0, 20), ("c.md".into(), false, 7, 10)]);
        assert_eq!(d["count"], 3);
        assert_eq!((d["files"].clone(), d["folders"].clone()), (json!(2), json!(1)));
        let names: Vec<&str> = d["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["b", "a.txt", "c.md"]);
        let many = dir_data((0..150).map(|i| (format!("f{i}"), false, 1, i)).collect());
        assert_eq!((many["count"].clone(), many["entries"].as_array().unwrap().len()), (json!(150), 100));
    }

    #[test]
    fn collection_writes_are_effects() {
        let save = json!({ "submit": "entry", "to": "@expenses" });
        let (st, fx) = run(json!({ "entry": { "amount": "12", "note": "lunch" }, "keep": 1 }), save.clone()).unwrap();
        assert_eq!(st, json!({ "keep": 1 }), "the draft clears");
        assert_eq!(fx, [Effect::Collection { name: "expenses".into(), id: None, fields: Some(json!({ "amount": "12", "note": "lunch" }).as_object().cloned().unwrap()) }]);
        let (_, fx) = run(json!({ "entry": { "note": "dinner", "_id": "k3x", "_i": 2 } }), save.clone()).unwrap();
        assert_eq!(fx, [Effect::Collection { name: "expenses".into(), id: Some("k3x".into()), fields: Some(json!({ "note": "dinner" }).as_object().cloned().unwrap()) }], "a loaded record is changed");
        assert!(run(json!({}), save).unwrap_err().contains("empty"));
        let (_, fx) = run(json!({ "n": 4 }), json!({ "insert": "log", "value": { "n": "=state.n * 2", "what": "tip" } })).unwrap();
        assert_eq!(fx, [Effect::Collection { name: "log".into(), id: None, fields: Some(json!({ "n": 8, "what": "tip" }).as_object().cloned().unwrap()) }]);
        let (_, fx) = run(json!({ "sel": "abc" }), json!([{ "update": "log", "id": "=state.sel", "value": { "paid": true } }, { "delete": "log", "id": "zz9" }])).unwrap();
        assert_eq!(fx[0], Effect::Collection { name: "log".into(), id: Some("abc".into()), fields: Some(json!({ "paid": true }).as_object().cloned().unwrap()) });
        assert_eq!(fx[1], Effect::Collection { name: "log".into(), id: Some("zz9".into()), fields: None });
        assert!(parse(&json!({ "insert": "Bad Name", "value": { "a": 1 } })).unwrap_err().contains("not a collection name"));
        assert!(parse(&json!({ "submit": "e", "to": "@" })).is_err());
        assert!(parse(&json!({ "delete": "log" })).unwrap_err().contains("needs \"id\""));
        assert!(run(json!({}), json!({ "delete": "log", "id": "=state.none" })).unwrap_err().contains("not a record id"));
    }

    #[test]
    fn written_keys() {
        let ops = parse(&json!([{ "set": { "a.b": 1 } }, { "submit": "f", "to": "list" }, { "copy": "x" }])).unwrap();
        assert_eq!(written(&ops), ["a.b", "f", "list"]);
    }
}
