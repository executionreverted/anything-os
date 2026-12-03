//! OpenCode sessions: one SQLite database (~/.local/share/opencode/opencode.db, WAL mode) with the tables
//! session, message and part (message/part rows carry a JSON `data` column). Opened strictly read-only
//! (mode=ro, never immutable so the WAL is seen). Never reads the account / credential tables or auth.json.
use crate::model::*;
use crate::usage::{self, Cost, Days, Tokens};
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

fn shell_state() -> PathBuf {
    home().join(".local/state/os-shell")
}

fn plausible_id(s: &str) -> bool {
    !s.is_empty() && s.len() < 200
}

/// The OS shell's own agent session id (~/.local/state/os-shell/session).
pub fn os_session_id() -> Option<String> {
    let s = std::fs::read_to_string(shell_state().join("session")).ok()?;
    let s = s.trim();
    plausible_id(s).then(|| s.to_string())
}

/// Every agent session the OS shell has opened (~/.local/state/os-shell/sessions, one id per line) and
/// its current one: all are listed as OS sessions.
pub fn os_session_ids() -> HashSet<String> {
    let listed = std::fs::read_to_string(shell_state().join("sessions")).unwrap_or_default();
    let mut ids: HashSet<String> = listed.lines().map(str::trim).filter(|s| plausible_id(s)).map(str::to_string).collect();
    ids.extend(os_session_id());
    ids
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

/// Top-level, non-archived sessions, newest first. The shell's own sessions are tagged as the OS harness.
pub fn sessions(path: &Path, os_ids: &HashSet<String>) -> rusqlite::Result<Vec<Session>> {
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
        let harness = if os_ids.contains(&id) { Harness::Os } else { Harness::OpenCode };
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

/// Title from the first real user prompt of a session. Only the text field is read, never file parts.
fn first_prompt(conn: &Connection, id: &str) -> Option<String> {
    let mut st = conn
        .prepare(
            "SELECT json_extract(p.data, '$.type'), json_extract(p.data, '$.synthetic'), substr(json_extract(p.data, '$.text'), 1, 2000)
             FROM part p WHERE p.session_id = ?1 AND p.message_id =
             (SELECT m.id FROM message m WHERE m.session_id = ?1 AND json_extract(m.data, '$.role') = 'user' ORDER BY m.time_created, m.id LIMIT 1)
             ORDER BY p.id",
        )
        .ok()?;
    let rows = st
        .query_map(params![id], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<String>>(2)?)))
        .ok()?;
    for (ty, synthetic, text) in rows.flatten() {
        if ty.as_deref() != Some("text") || synthetic == Some(1) {
            continue;
        }
        let text = text.unwrap_or_default();
        if !text.trim().is_empty() && !is_injected(&text) && os_injection(&text).is_none() {
            return Some(prompt_title(os_ui::turns::typed(&text)));
        }
    }
    None
}

/// Tokens and cost per day of the assistant messages created since `since_ms`: (OpenCode, OS agent),
/// split by whether the message's root session is one the OS shell opened.
pub fn usage_days(path: &Path, since_ms: i64, os_ids: &HashSet<String>) -> rusqlite::Result<(Days, Days)> {
    let conn = open(path)?;
    let mut st = conn.prepare(
        "SELECT coalesce(s.parent_id, m.session_id), coalesce(json_extract(m.data, '$.time.created'), m.time_created),
                coalesce(json_extract(m.data, '$.tokens.input'), 0),
                coalesce(json_extract(m.data, '$.tokens.output'), 0) + coalesce(json_extract(m.data, '$.tokens.reasoning'), 0),
                coalesce(json_extract(m.data, '$.tokens.cache.read'), 0), coalesce(json_extract(m.data, '$.tokens.cache.write'), 0),
                coalesce(json_extract(m.data, '$.cost'), 0)
         FROM message m LEFT JOIN session s ON s.id = m.session_id
         WHERE m.time_created >= ?1 AND json_extract(m.data, '$.role') = 'assistant'",
    )?;
    let rows = st.query_map(params![since_ms], |r| {
        let n = |i: usize| -> rusqlite::Result<u64> { Ok(r.get::<_, Option<f64>>(i)?.unwrap_or(0.0).max(0.0) as u64) };
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, Tokens { input: n(2)?, output: n(3)?, cache_read: n(4)?, cache_write: n(5)? }, r.get::<_, Option<f64>>(6)?.unwrap_or(0.0)))
    })?;
    let (mut oc, mut os) = (Days::new(), Days::new());
    for (root, at, tokens, usd) in rows.flatten() {
        let days = if os_ids.contains(&root) { &mut os } else { &mut oc };
        usage::add_day(days, at, &Cost { tokens, usd });
    }
    Ok((oc, os))
}

/// The tool a session is running right now, if any.
pub fn running_tool(path: &Path, id: &str) -> Option<String> {
    let conn = open(path).ok()?;
    conn.query_row(
        "SELECT json_extract(data, '$.tool') FROM part WHERE session_id = ?1 AND json_extract(data, '$.state.status') = 'running' ORDER BY id DESC LIMIT 1",
        params![id],
        |r| r.get::<_, Option<String>>(0),
    )
    .ok()
    .flatten()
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
    // An aborted run was the user's own doing, not something that needs them.
    let failed = v
        .get("error")
        .filter(|e| !e.is_null())
        .map_or(false, |e| error_key(e.get("name").and_then(|n| n.as_str()).unwrap_or("error")) != "aborted");
    Some((running && !failed, failed))
}

/// One part as the reader needs it. Only the rendered fields are selected (texts and tool output capped in
/// SQL), so file parts with data: URLs and huge tool outputs are never loaded.
struct Part {
    id: String,
    ty: String,
    synthetic: bool,
    text: String,
    tool: String,
    status: String,
    output: Option<String>,
    input: Value,
    ts: Option<i64>,
}

const PART_SQL: &str = "SELECT message_id, id,
    json_extract(data, '$.type'),
    coalesce(json_extract(data, '$.synthetic'), 0) OR coalesce(json_extract(data, '$.ignored'), 0),
    substr(json_extract(data, '$.text'), 1, 24000),
    json_extract(data, '$.tool'),
    json_extract(data, '$.state.status'),
    substr(coalesce(json_extract(data, '$.state.output'), json_extract(data, '$.state.error'), json_extract(data, '$.state.metadata.output')), 1, 4000),
    substr(json(json_extract(data, '$.state.input')), 1, 8000),
    coalesce(json_extract(data, '$.state.time.start'), json_extract(data, '$.time.start'))
    FROM part WHERE session_id = ?1 AND message_id >= ?2
      AND coalesce(json_extract(data, '$.type'), '') IN ('text', 'tool', 'file')
    ORDER BY message_id, id";

pub fn transcript(path: &Path, id: &str) -> Transcript {
    let mut t = Transcript::default();
    let Ok(conn) = open(path) else { return t };
    let cwd: String = conn.query_row("SELECT directory FROM session WHERE id = ?1", params![id], |r| r.get(0)).unwrap_or_default();
    let total: i64 = conn.query_row("SELECT count(*) FROM message WHERE session_id = ?1", params![id], |r| r.get(0)).unwrap_or(0);
    t.head_cut = total > MAX_MESSAGES;
    // (id, created, role, modelID, error name, error message)
    type Msg = (String, i64, String, Option<String>, Option<String>, Option<String>);
    let mut messages: Vec<Msg> = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT id, coalesce(json_extract(data, '$.time.created'), time_created), coalesce(json_extract(data, '$.role'), ''),
                json_extract(data, '$.modelID'), json_extract(data, '$.error.name'),
                substr(coalesce(json_extract(data, '$.error.data.message'), json_extract(data, '$.error.message')), 1, 600)
         FROM message WHERE session_id = ?1 ORDER BY time_created DESC, id DESC LIMIT ?2",
    ) {
        if let Ok(rows) = st.query_map(params![id, MAX_MESSAGES], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        }) {
            messages.extend(rows.flatten());
        }
    }
    messages.reverse();
    let Some(first) = messages.first().map(|m| m.0.clone()) else { return t };
    let mut parts: HashMap<String, Vec<Part>> = HashMap::new();
    if let Ok(mut st) = conn.prepare(PART_SQL) {
        if let Ok(rows) = st.query_map(params![id, first], |r| {
            let input: Option<String> = r.get(8)?;
            Ok((
                r.get::<_, String>(0)?,
                Part {
                    id: r.get(1)?,
                    ty: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    synthetic: r.get::<_, Option<i64>>(3)?.unwrap_or(0) != 0,
                    text: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    tool: r.get::<_, Option<String>>(5)?.unwrap_or_else(|| "tool".into()),
                    status: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    output: r.get(7)?,
                    input: input.map(|s| serde_json::from_str(&s).unwrap_or(Value::String(s))).unwrap_or(Value::Null),
                    ts: r.get(9)?,
                },
            ))
        }) {
            for (mid, p) in rows.flatten() {
                parts.entry(mid).or_default().push(p);
            }
        }
    }
    for (mid, ts, role, model, err_name, err_msg) in &messages {
        let list = parts.get(mid).map(Vec::as_slice).unwrap_or(&[]);
        let ts = Some(*ts);
        if role == "user" {
            // The shell's [OS context] block after what the user typed is not shown.
            let mut text: Vec<&str> = list.iter().filter(|p| p.ty == "text" && !p.synthetic).map(|p| os_ui::turns::typed(&p.text)).collect();
            let files = list.iter().filter(|p| p.ty == "file" && !p.synthetic).count();
            let file_note = format!("[file ×{files}]");
            if files > 0 {
                text.push(&file_note);
            }
            let text = text.join("\n");
            if let Some((key, body)) = os_injection(&text) {
                t.items.push(Item::note(key, "", &clip(body, 3000, 60), false, ts));
            } else if !text.trim().is_empty() && !is_injected(&text) {
                t.items.push(Item::User { text: clip(text.trim(), 6000, 200), ts });
            }
            continue;
        }
        if role != "assistant" {
            continue;
        }
        if let Some(m) = model {
            t.model = Some(m.clone());
        }
        let mut last_text = false;
        for p in list {
            match p.ty.as_str() {
                "text" if !p.synthetic => {
                    let text = p.text.trim();
                    if text.is_empty() {
                        continue;
                    }
                    match t.items.last_mut() {
                        Some(Item::Assistant { text: prev, .. }) if last_text => {
                            prev.push_str("\n\n");
                            prev.push_str(&clip(text, 6000, 200));
                        }
                        _ => t.items.push(Item::Assistant { text: clip(text, 6000, 200), ts: p.ts.or(ts) }),
                    }
                    last_text = true;
                }
                "tool" => {
                    last_text = false;
                    t.items.push(Item::Tool {
                        id: p.id.clone(),
                        arg: tool_arg(&p.tool, &p.input, &cwd),
                        detail: tool_detail(&p.input, p.output.as_deref()),
                        name: p.tool.clone(),
                        error: p.status == "error",
                        ts: p.ts.or(ts),
                    });
                }
                _ => {}
            }
        }
        if err_name.is_some() || err_msg.is_some() {
            let name = err_name.as_deref().unwrap_or("error");
            let key = error_key(name);
            t.items.push(Item::note(key, "", &error_line(err_msg.as_deref().unwrap_or("")), key != "aborted", ts));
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
        let list = sessions(&db, &HashSet::from(["ses_shell000000000000000000001".to_string()])).unwrap();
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

    #[test]
    fn usage_split_by_os_sessions() {
        let db = fixture_db();
        let w = Connection::open(&db).unwrap();
        w.execute_batch(
            r#"
            INSERT INTO message VALUES ('msg_u0001', 'ses_proj0000000000000000000002', 1796300001000, 1796300001000, '{"role":"assistant","cost":0.5,"tokens":{"input":10,"output":2,"reasoning":3,"cache":{"read":100,"write":0}},"time":{"created":1796300001000}}');
            INSERT INTO message VALUES ('msg_u0002', 'ses_shell000000000000000000001', 1796300002000, 1796300002000, '{"role":"assistant","cost":0.25,"tokens":{"input":1,"output":1,"reasoning":0,"cache":{"read":0,"write":0}},"time":{"created":1796300002000}}');
            "#,
        )
        .unwrap();
        let os_ids = HashSet::from(["ses_shell000000000000000000001".to_string()]);
        let (oc, os) = usage_days(&db, 1796300000000, &os_ids).unwrap();
        let day = local(1796300001000).5;
        assert_eq!(oc[&day].tokens, Tokens { input: 10, output: 5, cache_read: 100, cache_write: 0 });
        assert_eq!(oc[&day].usd, 0.5);
        assert_eq!(os[&day].usd, 0.25);
    }

    #[test]
    fn os_events_errors_and_files() {
        let db = fixture_db();
        let w = Connection::open(&db).unwrap();
        w.execute_batch(
            r#"
            INSERT INTO session (id, project_id, parent_id, slug, directory, path, title, version, agent, model, time_created, time_updated)
            VALUES ('ses_ev0000000000000000000007', 'global', NULL, 'ev', '/home/cnr', '/home/cnr', 'Events', '1.19.6', 'build', NULL, 1796300000000, 1796300090000);
            INSERT INTO message VALUES ('msg_e0001', 'ses_ev0000000000000000000007', 1796300001000, 1796300001000, '{"role":"user","time":{"created":1796300001000}}');
            INSERT INTO part VALUES ('prt_e0001', 'msg_e0001', 'ses_ev0000000000000000000007', 1796300001000, 1796300001000, '{"type":"text","text":"[OS event] The system restarted. Greet the user."}');
            INSERT INTO message VALUES ('msg_e0002', 'ses_ev0000000000000000000007', 1796300002000, 1796300002000, '{"role":"assistant","modelID":"m","time":{"created":1796300002000,"completed":1796300003000},"error":{"name":"APIError","data":{"message":"Bad gateway\nstack"}}}');
            INSERT INTO message VALUES ('msg_e0003', 'ses_ev0000000000000000000007', 1796300004000, 1796300004000, '{"role":"user","time":{"created":1796300004000}}');
            INSERT INTO part VALUES ('prt_e0003', 'msg_e0003', 'ses_ev0000000000000000000007', 1796300004000, 1796300004000, '{"type":"text","text":"look at this\n\n[OS context] Local time Thu 3 Dec 2026 18:40. Desktop: no agent tiles."}');
            INSERT INTO part VALUES ('prt_e0004', 'msg_e0003', 'ses_ev0000000000000000000007', 1796300004000, 1796300004000, '{"type":"file","mime":"image/png","url":"data:image/png;base64,AAAA"}');
            INSERT INTO message VALUES ('msg_e0005', 'ses_ev0000000000000000000007', 1796300005000, 1796300005000, '{"role":"assistant","modelID":"m","time":{"created":1796300005000,"completed":1796300006000},"error":{"name":"MessageAbortedError","data":{"message":"Aborted"}}}');
            "#,
        )
        .unwrap();
        let t = transcript(&db, "ses_ev0000000000000000000007");
        assert!(matches!(&t.items[0], Item::Note { key, detail, error: false, .. } if key == "os_event" && detail.starts_with("The system restarted")));
        assert!(matches!(&t.items[1], Item::Note { key, detail, error: true, .. } if key == "api_error" && detail == "Bad gateway"));
        assert!(matches!(&t.items[2], Item::User { text, .. } if text == "look at this\n[file ×1]"));
        assert!(matches!(&t.items[3], Item::Note { key, error: false, .. } if key == "aborted"));
        // An aborted last reply is not shown as needing the user.
        assert_eq!(status(&db, "ses_ev0000000000000000000007"), Some((false, false)));
    }
}
