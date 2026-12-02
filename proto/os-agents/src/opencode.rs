//! OpenCode sessions: one SQLite database (~/.local/share/opencode/opencode.db, WAL mode) with the tables
//! session, message and part (message/part rows carry a JSON `data` column). Opened strictly read-only
//! (mode=ro, never immutable so the WAL is seen). Never reads the account / credential tables or auth.json.
use crate::model::*;
use rusqlite::{params, Connection, OpenFlags};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_SESSIONS: usize = 500;
const MAX_MESSAGES: i64 = 400;

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".local/share")).join("opencode")
}

pub fn db_path() -> PathBuf {
    data_dir().join("opencode.db")
}

/// The OS shell's own agent session id (~/.local/state/os-shell/session).
pub fn os_session_id() -> Option<String> {
    let s = std::fs::read_to_string(home().join(".local/state/os-shell/session")).ok()?;
    let s = s.trim();
    (!s.is_empty() && s.len() < 200).then(|| s.to_string())
}

/// Change marker for the database: (db mtime, wal mtime, wal size).
pub fn stamp(path: &Path) -> (i64, i64, u64) {
    let m = |p: &Path| std::fs::metadata(p).ok();
    let db = m(path).map(|x| mtime_ms(&x)).unwrap_or(0);
    let wal = m(&PathBuf::from(format!("{}-wal", path.display())));
    (db, wal.as_ref().map(mtime_ms).unwrap_or(0), wal.map(|w| w.len()).unwrap_or(0))
}

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let p = path.to_string_lossy().replace('%', "%25").replace('?', "%3f").replace('#', "%23");
    let conn = Connection::open_with_flags(
        format!("file:{p}?mode=ro"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_millis(1500))?;
    Ok(conn)
}

fn columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Ok(mut st) = conn.prepare(&format!("PRAGMA table_info({table})")) {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(1)) {
            out.extend(rows.flatten());
        }
    }
    out
}

/// Top-level, non-archived sessions, newest first. The shell's own session is tagged as the OS harness.
pub fn sessions(path: &Path, os_id: Option<&str>) -> rusqlite::Result<Vec<Session>> {
    let conn = open(path)?;
    let cols = columns(&conn, "session");
    if !cols.contains("id") {
        return Ok(Vec::new());
    }
    let pick = |c: &str, fallback: &str| if cols.contains(c) { format!("s.{c}") } else { fallback.to_string() };
    let mut filter = Vec::new();
    if cols.contains("parent_id") {
        filter.push("s.parent_id IS NULL");
    }
    if cols.contains("time_archived") {
        filter.push("s.time_archived IS NULL");
    }
    let sql = format!(
        "SELECT s.id, {}, {}, {}, {}, {}, (SELECT count(*) FROM message m WHERE m.session_id = s.id) FROM session s {} ORDER BY {} DESC LIMIT {MAX_SESSIONS}",
        pick("title", "''"),
        pick("directory", "''"),
        pick("time_created", "0"),
        pick("time_updated", "0"),
        pick("model", "NULL"),
        if filter.is_empty() { String::new() } else { format!("WHERE {}", filter.join(" AND ")) },
        pick("time_updated", "s.id"),
    );
    let mut st = conn.prepare(&sql)?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            r.get::<_, Option<i64>>(3)?.unwrap_or(0),
            r.get::<_, Option<i64>>(4)?.unwrap_or(0),
            r.get::<_, Option<String>>(5)?,
            r.get::<_, i64>(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for (id, title, dir, created, updated, model, count) in rows.flatten() {
        // Opened-and-abandoned sessions carry no conversation.
        if count == 0 {
            continue;
        }
        let model = model.and_then(|m| serde_json::from_str::<Value>(&m).ok()).and_then(|v| {
            v.get("id").or_else(|| v.get("modelID")).and_then(|x| x.as_str()).map(str::to_string)
        });
        let harness = if Some(id.as_str()) == os_id { Harness::Os } else { Harness::OpenCode };
        // OpenCode's placeholder titles ("New session - <time>") say nothing: use the first prompt instead.
        // The OS agent's prompts are OS events, so its row gets the UI's own name (empty title here).
        let title = if !is_default_title(&title) {
            title
        } else if harness == Harness::Os {
            String::new()
        } else {
            first_prompt(&conn, &id).unwrap_or_default()
        };
        out.push(Session {
            harness,
            title: one_line(&title, 140),
            cwd: dir,
            branch: None,
            model,
            messages: count.max(0) as usize,
            approx: false,
            created_ms: created,
            updated_ms: updated.max(created),
            source: path.to_path_buf(),
            id,
        });
    }
    Ok(out)
}

fn is_default_title(t: &str) -> bool {
    let t = t.trim();
    t.is_empty() || t.starts_with("New session - ") || t.starts_with("Child session - ")
}

/// Text of the first real user prompt of a session.
fn first_prompt(conn: &Connection, id: &str) -> Option<String> {
    let mut st = conn
        .prepare(
            "SELECT p.data FROM part p WHERE p.session_id = ?1 AND p.message_id =              (SELECT m.id FROM message m WHERE m.session_id = ?1 AND json_extract(m.data, '$.role') = 'user' ORDER BY m.time_created, m.id LIMIT 1)              ORDER BY p.id",
        )
        .ok()?;
    let rows = st.query_map(params![id], |r| r.get::<_, String>(0)).ok()?;
    for data in rows.flatten() {
        let Ok(v) = serde_json::from_str::<Value>(&data) else { continue };
        if v.get("type").and_then(|x| x.as_str()) != Some("text") || v.get("synthetic").and_then(|x| x.as_bool()) == Some(true) {
            continue;
        }
        let text = v.get("text").and_then(|x| x.as_str()).unwrap_or("");
        if !text.trim().is_empty() && !is_injected(text) {
            return Some(text.to_string());
        }
    }
    None
}

/// (still generating, last reply failed) for a session, from its newest message.
pub fn status(path: &Path, id: &str) -> Option<(bool, bool)> {
    let conn = open(path).ok()?;
    let data: String = conn
        .query_row("SELECT data FROM message WHERE session_id = ?1 ORDER BY time_created DESC, id DESC LIMIT 1", params![id], |r| r.get(0))
        .ok()?;
    let v: Value = serde_json::from_str(&data).ok()?;
    if v.get("role").and_then(|r| r.as_str()) != Some("assistant") {
        return Some((false, false));
    }
    let running = v.get("time").and_then(|t| t.get("completed")).map_or(true, |c| c.is_null());
    let failed = v.get("error").map_or(false, |e| !e.is_null());
    Some((running && !failed, failed))
}

fn part_ts(p: &Value) -> Option<i64> {
    p.get("time").and_then(|t| t.get("start")).and_then(|s| s.as_i64())
}

pub fn transcript(path: &Path, id: &str) -> Transcript {
    let mut t = Transcript::default();
    let Ok(conn) = open(path) else { return t };
    let cwd: String = conn.query_row("SELECT directory FROM session WHERE id = ?1", params![id], |r| r.get(0)).unwrap_or_default();
    let total: i64 = conn.query_row("SELECT count(*) FROM message WHERE session_id = ?1", params![id], |r| r.get(0)).unwrap_or(0);
    t.head_cut = total > MAX_MESSAGES;
    let mut messages: Vec<(String, i64, Value)> = Vec::new();
    if let Ok(mut st) = conn.prepare("SELECT id, time_created, data FROM message WHERE session_id = ?1 ORDER BY time_created DESC, id DESC LIMIT ?2") {
        if let Ok(rows) = st.query_map(params![id, MAX_MESSAGES], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))) {
            for (mid, ts, data) in rows.flatten() {
                messages.push((mid, ts, serde_json::from_str(&data).unwrap_or(Value::Null)));
            }
        }
    }
    messages.reverse();
    let Some(first) = messages.first().map(|m| m.0.clone()) else { return t };
    let mut parts: HashMap<String, Vec<Value>> = HashMap::new();
    if let Ok(mut st) = conn.prepare("SELECT message_id, data FROM part WHERE session_id = ?1 AND message_id >= ?2 ORDER BY message_id, id") {
        if let Ok(rows) = st.query_map(params![id, first], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
            for (mid, data) in rows.flatten() {
                if let Ok(v) = serde_json::from_str::<Value>(&data) {
                    parts.entry(mid).or_default().push(v);
                }
            }
        }
    }
    for (mid, ts, msg) in &messages {
        let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("");
        let list = parts.get(mid).map(Vec::as_slice).unwrap_or(&[]);
        let ts = msg.get("time").and_then(|t| t.get("created")).and_then(|c| c.as_i64()).or(Some(*ts));
        if role == "user" {
            let text: Vec<&str> = list
                .iter()
                .filter(|p| p.get("type").and_then(|x| x.as_str()) == Some("text"))
                .filter(|p| p.get("synthetic").and_then(|s| s.as_bool()) != Some(true) && p.get("ignored").and_then(|s| s.as_bool()) != Some(true))
                .filter_map(|p| p.get("text").and_then(|x| x.as_str()))
                .collect();
            let text = text.join("\n");
            if !text.trim().is_empty() && !is_injected(&text) {
                t.items.push(Item::User { text: clip(text.trim(), 6000, 200), ts });
            }
            continue;
        }
        if role != "assistant" {
            continue;
        }
        if let Some(m) = msg.get("modelID").and_then(|m| m.as_str()) {
            t.model = Some(m.to_string());
        }
        let mut last_text = false;
        for p in list {
            match p.get("type").and_then(|x| x.as_str()) {
                Some("text") => {
                    let text = p.get("text").and_then(|x| x.as_str()).unwrap_or("").trim();
                    if text.is_empty() {
                        continue;
                    }
                    match t.items.last_mut() {
                        Some(Item::Assistant { text: prev, .. }) if last_text => {
                            prev.push_str("\n\n");
                            prev.push_str(&clip(text, 6000, 200));
                        }
                        _ => t.items.push(Item::Assistant { text: clip(text, 6000, 200), ts: part_ts(p).or(ts) }),
                    }
                    last_text = true;
                }
                Some("tool") => {
                    last_text = false;
                    let name = p.get("tool").and_then(|x| x.as_str()).unwrap_or("tool").to_string();
                    let state = p.get("state").cloned().unwrap_or(Value::Null);
                    let input = state.get("input").cloned().unwrap_or(Value::Null);
                    let status = state.get("status").and_then(|s| s.as_str()).unwrap_or("");
                    let output = state
                        .get("output")
                        .and_then(|o| o.as_str())
                        .or_else(|| state.get("error").and_then(|e| e.as_str()))
                        .or_else(|| state.get("metadata").and_then(|m| m.get("output")).and_then(|o| o.as_str()));
                    let ts = state.get("time").and_then(|t| t.get("start")).and_then(|s| s.as_i64()).or(ts);
                    t.items.push(Item::Tool { arg: tool_arg(&name, &input, &cwd), detail: tool_detail(&input, output), name, error: status == "error", ts });
                }
                _ => {}
            }
        }
        if let Some(err) = msg.get("error").filter(|e| !e.is_null()) {
            let name = err.get("name").and_then(|n| n.as_str()).unwrap_or("error");
            t.items.push(Item::Note { text: one_line(name, 60), error: true });
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a database from tests/fixtures/opencode.sql (the 1.19 schema) in a temp folder, in WAL mode.
    fn fixture_db() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("os-agents-oc-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("opencode.db");
        let sql = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode.sql")).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.execute_batch(&sql).unwrap();
        // Keep the writer open while reading so the data stays in the WAL, as with a live opencode.
        std::mem::forget(conn);
        path
    }

    #[test]
    fn lists_sessions() {
        let db = fixture_db();
        let list = sessions(&db, Some("ses_shell000000000000000000001")).unwrap();
        let ids: Vec<&str> = list.iter().map(|s| s.id.as_str()).collect();
        // Child, archived and empty sessions are hidden.
        assert_eq!(ids, vec!["ses_shell000000000000000000001", "ses_proj0000000000000000000002", "ses_dflt0000000000000000000005"]);
        assert_eq!(list[0].harness, Harness::Os);
        assert_eq!(list[0].title, "");
        assert_eq!(list[2].title, "why is the build slow?");
        assert_eq!(list[1].harness, Harness::OpenCode);
        assert_eq!(list[1].title, "Refactor the parser");
        assert_eq!(list[1].cwd, "/home/cnr/proj");
        assert_eq!(list[1].model.as_deref(), Some("claude-sonnet-5"));
        assert_eq!(list[1].messages, 2);
        assert_eq!(list[0].messages, 2);
    }

    #[test]
    fn transcript_items() {
        let db = fixture_db();
        let t = transcript(&db, "ses_proj0000000000000000000002");
        assert_eq!(t.model.as_deref(), Some("claude-sonnet-5"));
        assert_eq!(t.items.len(), 4, "{:?}", t.items);
        assert!(matches!(&t.items[0], Item::User { text, .. } if text == "refactor the parser into modules"));
        assert!(matches!(&t.items[1], Item::Assistant { text, .. } if text.starts_with("Splitting")));
        assert!(matches!(&t.items[2], Item::Tool { name, arg, error: false, detail, .. } if name == "bash" && arg == "cargo check" && detail.contains("→ ok")));
        assert!(matches!(&t.items[3], Item::Tool { name, arg, error: true, .. } if name == "edit" && arg == "src/parser.rs"));
        // The shell session's last reply is still streaming (no time.completed).
        assert_eq!(status(&db, "ses_shell000000000000000000001"), Some((true, false)));
        assert_eq!(status(&db, "ses_proj0000000000000000000002"), Some((false, false)));
    }
}
