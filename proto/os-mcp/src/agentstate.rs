//! `os-mcp agent-state <what>`: small read-only JSON facts about the agent for the catalog's agent
//! widgets (a `command` source runs it). It reads files the OS already keeps and prints numbers and
//! short lines, never a key, a token or a prompt:
//!   now       the live usage file the shell writes (context window, session cost, last turn) and the
//!             newest ledger line: {state: working|idle|none, doing, ago, used, size, pct, cost, turn}
//!   budget    today's agent runs from automations against their cap: {used, cap, left, pct, cost}
//!   jobs      the next scheduled automations: {count, next, items}
//!   memory    what the agent remembers: {on, count, pinned, due, items}
//!   ledger    what the agent did today: {count, undoable, items}
//!   sessions  Claude Code, Codex and OpenCode processes running: {claude, codex, opencode, total}
//!   models    the model each kind of turn uses: {rows: [{key, value}], first, chain: ["1  model", ...]}
//!   local     the local model engine (Ollama's /api/ps on the loopback address, and the last
//!             quick-chat speed os-models keeps): {on, count, model, size, vram, gpu, tps}
//! The words follow the UI language (OS_LANG, else Settings).
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};
use serde_json::{json, Value};
use std::path::Path;

pub const KINDS: &[&str] = &["now", "budget", "jobs", "memory", "ledger", "sessions", "models", "local"];

/// The usage file is this fresh while the agent works (it is rewritten as turns run).
const WORKING_SECS: u64 = 90;

pub fn run(kind: &str) -> Result<Value, String> {
    let home = crate::paths::home_dir();
    let tr = crate::paths::ui_lang() == "tr";
    let now = crate::paths::now_secs();
    let local = Local::now();
    Ok(match kind {
        "now" => now_state(&crate::paths::runtime_dir().join("agent-usage.json"), &activity_dir(), now, tr),
        "budget" => budget(&home, local.date_naive(), &crate::paths::runtime_dir().join("agent-usage.json")),
        "jobs" => jobs(&home, &local, tr),
        "memory" => memory(&os_memory::dir(), os_memory::enabled(), now),
        "ledger" => ledger(&activity_dir(), &local.format("%Y-%m-%d").to_string(), tr),
        "sessions" => sessions(&proc_names()),
        "models" => models(&home, tr),
        "local" => local_engine(ollama_ps().as_ref(), &read_json(&local_state_path(&home)), tr),
        _ => return Err(format!("agent-state: one of {}", KINDS.join(", "))),
    })
}

fn activity_dir() -> std::path::PathBuf {
    crate::paths::shell_state_dir().join("activity")
}

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// "999", "12.4K", "1.2M" (the bar's number format).
pub fn tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=9_999 => format!("{:.1}K", n as f64 / 1e3),
        10_000..=999_999 => format!("{}K", n / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

fn short(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}...", s.chars().take(n.saturating_sub(3)).collect::<String>())
    }
}

fn clock(at: u64) -> String {
    Local.timestamp_opt(at as i64, 0).single().map_or_else(String::new, |t| t.format("%H:%M").to_string())
}

// ---------------------------------------------------------------------------------------------
// Ledger
// ---------------------------------------------------------------------------------------------

/// What an entry did, in words: (act, English, Turkish).
const VERBS: &[(&str, &str, &str)] = &[
    ("tile_created", "Tile made", "Karo yapıldı"),
    ("tile_updated", "Tile changed", "Karo değişti"),
    ("tile_removed", "Tile removed", "Karo kalktı"),
    ("tiles", "Tiles", "Karolar"),
    ("attic", "To the attic", "Tavana"),
    ("restored", "Restored", "Geri geldi"),
    ("file_written", "File written", "Dosya yazıldı"),
    ("file_deleted", "File removed", "Dosya silindi"),
    ("command", "Command", "Komut"),
    ("opened", "Opened", "Açıldı"),
    ("setting", "Setting", "Ayar"),
    ("window", "Window", "Pencere"),
    ("reminder", "Reminder", "Hatırlatma"),
    ("workspace", "Workspace", "Alan"),
    ("clipboard", "Clipboard", "Pano"),
    ("prepared", "Prepared", "Hazırlandı"),
    ("remembered", "Remembered", "Hatırladı"),
    ("forgot", "Forgot", "Unuttu"),
    ("collection", "Collection", "Koleksiyon"),
    ("record_saved", "Record saved", "Kayıt eklendi"),
    ("record_deleted", "Record removed", "Kayıt silindi"),
    ("automation", "Automation", "Otomasyon"),
];

/// Today's ledger file: newest first as "HH:MM  verb target", with how many can still be undone.
pub fn ledger(dir: &Path, day: &str, tr: bool) -> Value {
    let text = std::fs::read_to_string(dir.join(format!("{day}.jsonl"))).unwrap_or_default();
    // (call, at, act, target, has undo, undone)
    let mut rows: Vec<(String, u64, String, String, bool, bool)> = Vec::new();
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        if let Some(call) = v["undone"].as_str() {
            rows.iter_mut().filter(|r| r.0 == call).for_each(|r| r.5 = true);
        } else if let (Some(call), Some(at), Some(act)) = (v["call"].as_str(), v["at"].as_u64(), v["act"].as_str()) {
            rows.push((call.into(), at, act.into(), v["target"].as_str().unwrap_or("").into(), !v["undo"].is_null(), false));
        }
    }
    let undoable = rows.iter().filter(|r| r.4 && !r.5).count();
    let undone = rows.iter().filter(|r| r.5).count();
    let items: Vec<String> = rows
        .iter()
        .rev()
        .take(8)
        .map(|r| {
            let verb = VERBS.iter().find(|v| v.0 == r.2).map_or(r.2.as_str(), |v| if tr { v.2 } else { v.1 });
            let target = short(&r.3, 26);
            let mark = if r.5 { if tr { " (geri alındı)" } else { " (undone)" } } else { "" };
            format!("{}  {verb} {target}{mark}", clock(r.1))
        })
        .collect();
    json!({ "count": rows.len(), "undoable": undoable, "undone": undone, "items": items })
}

// ---------------------------------------------------------------------------------------------
// Now, budget
// ---------------------------------------------------------------------------------------------

/// The agent's state: working (the usage file moved within [`WORKING_SECS`]), idle, or none (no file).
pub fn now_state(usage: &Path, activity: &Path, now: u64, tr: bool) -> Value {
    let v = read_json(usage);
    let modified = std::fs::metadata(usage).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    let state = match modified {
        None => "none",
        Some(t) if now.saturating_sub(t) <= WORKING_SECS => "working",
        Some(_) => "idle",
    };
    let (used, size) = (v["used"].as_u64().unwrap_or(0), v["size"].as_u64().unwrap_or(0));
    let day = Local.timestamp_opt(now as i64, 0).single().map_or_else(String::new, |t| t.format("%Y-%m-%d").to_string());
    let last = ledger(activity, &day, tr)["items"][0].as_str().unwrap_or("").to_string();
    let turn = match (v["turn_in"].as_u64(), v["turn_out"].as_u64()) {
        (Some(i), Some(o)) => format!("{} / {}", tokens(i), tokens(o)),
        _ => String::new(),
    };
    json!({
        "state": state,
        "doing": last,
        "used": tokens(used),
        "size": tokens(size),
        "pct": if size > 0 { (used * 100 / size).min(100) } else { 0 },
        "has_context": size > 0,
        "cost": v["cost"].as_f64().map(|c| format!("{c:.2}")).unwrap_or_default(),
        "currency": v["currency"].as_str().unwrap_or("USD"),
        "turn": turn,
    })
}

/// Today's agent runs from automations against their daily cap (os-rules budget), and the live
/// session's cost when the shell reports one.
pub fn budget(home: &Path, today: NaiveDate, usage: &Path) -> Value {
    let b = os_rules::store::read_budget(home);
    let used = b.used_on(today);
    let v = read_json(usage);
    json!({
        "used": used,
        "cap": b.cap,
        "left": b.cap.saturating_sub(used),
        "pct": if b.cap > 0 { (used * 100 / b.cap).min(100) } else { 0 },
        "cost": v["cost"].as_f64().map(|c| format!("{c:.2}")).unwrap_or_default(),
        "currency": v["currency"].as_str().unwrap_or("USD"),
    })
}

// ---------------------------------------------------------------------------------------------
// Jobs, memory, sessions, models
// ---------------------------------------------------------------------------------------------

fn day_name(d: chrono::Weekday, tr: bool) -> &'static str {
    const EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const TR: [&str; 7] = ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"];
    (if tr { TR } else { EN })[d.num_days_from_monday() as usize]
}

/// The enabled timed rules in the order they run next: "Mon 07:30  Name".
pub fn jobs(home: &Path, now: &DateTime<Local>, tr: bool) -> Value {
    let loaded = os_rules::store::load(home);
    let mut due: Vec<(DateTime<Local>, String, bool)> = loaded
        .rules
        .iter()
        .filter_map(|r| os_rules::engine::next_run(r, now).map(|t| (t, short(&r.name, 30), r.job.is_some())))
        .collect();
    due.sort_by_key(|d| d.0);
    let when = |t: &DateTime<Local>| {
        if t.date_naive() == now.date_naive() {
            t.format("%H:%M").to_string()
        } else {
            format!("{} {}", day_name(t.weekday(), tr), t.format("%H:%M"))
        }
    };
    let items: Vec<String> = due.iter().take(6).map(|(t, n, _)| format!("{}  {n}", when(t))).collect();
    json!({
        "count": due.len(),
        "agent": due.iter().filter(|d| d.2).count(),
        "next": due.first().map(|d| when(&d.0)).unwrap_or_default(),
        "name": due.first().map(|d| d.1.clone()).unwrap_or_default(),
        "items": items,
    })
}

/// What the agent remembers: how many, how many pinned or due within a week, the newest.
pub fn memory(dir: &Path, on: bool, now: u64) -> Value {
    if !on {
        return json!({ "on": false, "count": 0, "pinned": 0, "due": 0, "items": [] });
    }
    let mut list = os_memory::Store::at(dir).load();
    let today = Local.timestamp_opt(now as i64, 0).single().map_or_else(|| Local::now().date_naive(), |t| t.date_naive());
    let due = list.iter().filter(|m| m.due_date().is_some_and(|d| d >= today && (d - today).num_days() <= 7)).count();
    let pinned = list.iter().filter(|m| m.pinned).count();
    list.sort_by_key(|m| std::cmp::Reverse(m.updated));
    let items: Vec<String> = list.iter().take(6).map(|m| short(&m.text, 44)).collect();
    json!({ "on": true, "count": list.len(), "pinned": pinned, "due": due, "items": items })
}

/// How many processes of each harness run, from their command names.
pub fn sessions(comms: &[String]) -> Value {
    let n = |name: &str| comms.iter().filter(|c| c.as_str() == name).count();
    let (claude, codex, opencode) = (n("claude"), n("codex"), n("opencode"));
    json!({ "claude": claude, "codex": codex, "opencode": opencode, "total": claude + codex + opencode })
}

/// The command name of every process (Linux /proc; nothing elsewhere).
fn proc_names() -> Vec<String> {
    let Ok(rd) = std::fs::read_dir("/proc") else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
        .map(|c| c.trim().to_string())
        .collect()
}

/// The model each kind of turn uses (providers.json: the task's own model, else the first provider
/// on in the fallback list).
pub fn models(home: &Path, tr: bool) -> Value {
    let user = home.join(".config/os/providers.json");
    let v = read_json(if user.exists() { &user } else { Path::new("/etc/os/providers.json") });
    let name = |m: &str| short(m.rsplit('/').next().unwrap_or(m), 24);
    let first = v["chain"].as_array().into_iter().flatten().find(|e| e["on"].as_bool() != Some(false)).and_then(|e| e["model"].as_str()).map(name);
    let tasks = [("chat", "Chat", "Sohbet"), ("background", "Background", "Arka plan"), ("automation", "Automation", "Otomasyon")];
    let rows: Vec<Value> = tasks
        .iter()
        .map(|(id, en, trk)| {
            let own = v["tasks"][id]["model"].as_str().filter(|m| !m.is_empty()).map(name);
            let value = own.or_else(|| first.clone()).unwrap_or_else(|| (if tr { "ayarlanmadı" } else { "not set" }).into());
            json!({ "key": if tr { trk } else { en }, "value": value })
        })
        .collect();
    let chain: Vec<String> = v["chain"].as_array().into_iter().flatten().filter(|e| e["on"].as_bool() != Some(false)).filter_map(|e| e["model"].as_str()).take(4).enumerate().map(|(i, m)| format!("{}  {}", i + 1, name(m))).collect();
    json!({ "rows": rows, "first": first.unwrap_or_default(), "chain": chain })
}

/// os-models' state file: the last quick-chat speed.
fn local_state_path(home: &Path) -> std::path::PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(std::path::PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local/state")).join("os/models.json")
}

/// Ollama's /api/ps on 127.0.0.1:11434 (plain HTTP/1.0, a short timeout); None when it is not running.
fn ollama_ps() -> Option<Value> {
    use std::io::{Read, Write};
    use std::time::Duration;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 11434));
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    s.write_all(b"GET /api/ps HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").ok()?;
    let mut buf = Vec::new();
    s.take(1 << 20).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text.split_once("\r\n\r\n")?;
    head.starts_with("HTTP/1.").then_some(())?;
    serde_json::from_str(body).ok()
}

/// "4.9 GB" (decimal, as Ollama prints sizes).
fn gb(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.1} GB", b as f64 / 1e9)
    } else {
        format!("{} MB", b / 1_000_000)
    }
}

/// The local engine: what is loaded (the first model, all of them in memory and in VRAM, the GPU's
/// share) and the last tokens per second os-models measured.
pub fn local_engine(ps: Option<&Value>, state: &Value, tr: bool) -> Value {
    let models: Vec<&Value> = ps.and_then(|v| v["models"].as_array()).into_iter().flatten().collect();
    let size: u64 = models.iter().filter_map(|m| m["size"].as_u64()).sum();
    let vram: u64 = models.iter().filter_map(|m| m["size_vram"].as_u64()).sum();
    let first = models.first().and_then(|m| m["name"].as_str().or(m["model"].as_str())).map(|n| short(n, 22));
    let none = if ps.is_none() { if tr { "Motor kapalı" } else { "Engine off" } } else if tr { "Boşta" } else { "Idle" };
    let tps = state["tps"].as_f64().filter(|t| *t > 0.0).map(|t| format!("{t:.1}"));
    json!({
        "on": ps.is_some(),
        "count": models.len(),
        "model": first.unwrap_or_else(|| none.to_string()),
        "size": if models.is_empty() { "-".to_string() } else { gb(size) },
        "vram": if models.is_empty() { "-".to_string() } else { gb(vram) },
        "gpu": if size == 0 { 0 } else { (vram * 100 / size) as u32 },
        "tps": tps.unwrap_or_else(|| "-".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_local_engine_reads_ps_and_the_last_speed() {
        let ps = json!({ "models": [
            { "name": "llama3.2:3b", "size": 3_528_068_096u64, "size_vram": 3_528_068_096u64 },
            { "name": "qwen2.5-coder:14b", "size": 11_200_000_000u64, "size_vram": 5_600_000_000u64 }
        ] });
        let v = local_engine(Some(&ps), &json!({ "model": "llama3.2:3b", "tps": 84.62, "at": 1 }), false);
        assert_eq!(v, json!({ "on": true, "count": 2, "model": "llama3.2:3b", "size": "14.7 GB", "vram": "9.1 GB", "gpu": 61, "tps": "84.6" }));
        let idle = local_engine(Some(&json!({ "models": [] })), &Value::Null, false);
        assert_eq!((idle["model"].as_str(), idle["vram"].as_str(), idle["tps"].as_str()), (Some("Idle"), Some("-"), Some("-")));
        assert_eq!(local_engine(None, &Value::Null, true)["model"], "Motor kapalı");
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("os-agentstate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn token_counts_read_like_the_bar() {
        assert_eq!((tokens(999), tokens(12_400), tokens(1_200_000)), ("999".into(), "12K".into(), "1.2M".into()));
        assert_eq!(tokens(1_500), "1.5K");
    }

    #[test]
    fn the_ledger_lists_newest_first_and_counts_undos() {
        let d = scratch("ledger");
        let lines = [
            json!({ "call": "a", "at": 1_000, "act": "tile_created", "target": "Clock", "undo": { "retire": "clock" } }),
            json!({ "call": "b", "at": 2_000, "act": "setting", "target": "theme", "undo": "ask" }),
            json!({ "call": "c", "at": 3_000, "act": "command", "target": "ls", "undo": null }),
            json!({ "undone": "a", "at": 4_000 }),
        ];
        std::fs::write(d.join("2026-12-04.jsonl"), lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let v = ledger(&d, "2026-12-04", false);
        assert_eq!((v["count"].as_u64(), v["undoable"].as_u64(), v["undone"].as_u64()), (Some(3), Some(1), Some(1)));
        let items = v["items"].as_array().unwrap();
        assert!(items[0].as_str().unwrap().contains("Command ls"), "{items:?}");
        assert!(items[2].as_str().unwrap().contains("Tile made Clock (undone)"), "{items:?}");
        assert!(ledger(&d, "2026-12-04", true)["items"][2].as_str().unwrap().contains("Karo yapıldı Clock (geri alındı)"));
        assert_eq!(ledger(&d, "2000-01-01", false)["count"], 0);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_agent_is_working_idle_or_absent() {
        let d = scratch("now");
        let usage = d.join("agent-usage.json");
        assert_eq!(now_state(&usage, &d, 0, false)["state"], "none");
        std::fs::write(&usage, json!({ "session": "s", "used": 42_000, "size": 200_000, "cost": 0.4321, "turn_in": 1200, "turn_out": 340 }).to_string()).unwrap();
        let t = std::fs::metadata(&usage).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let v = now_state(&usage, &d, t + 10, false);
        assert_eq!((v["state"].as_str(), v["pct"].as_u64(), v["cost"].as_str(), v["turn"].as_str()), (Some("working"), Some(21), Some("0.43"), Some("1.2K / 340")));
        assert_eq!(now_state(&usage, &d, t + 3600, false)["state"], "idle");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn sessions_count_the_three_harnesses() {
        let names: Vec<String> = ["claude", "claude", "codex", "bash", "opencode"].iter().map(|s| s.to_string()).collect();
        assert_eq!(sessions(&names), json!({ "claude": 2, "codex": 1, "opencode": 1, "total": 4 }));
    }

    #[test]
    fn models_fall_back_to_the_first_provider_on() {
        let d = scratch("models");
        std::fs::create_dir_all(d.join(".config/os")).unwrap();
        let cfg = json!({ "chain": [{ "model": "x/off-model", "on": false }, { "model": "anthropic/claude-sonnet", "on": true }], "tasks": { "chat": { "model": "openai/gpt-x", "free_only": false }, "background": { "model": "" } } });
        std::fs::write(d.join(".config/os/providers.json"), cfg.to_string()).unwrap();
        let v = models(&d, false);
        assert_eq!(v["rows"][0], json!({ "key": "Chat", "value": "gpt-x" }));
        assert_eq!(v["rows"][1]["value"], "claude-sonnet");
        assert_eq!(v["first"], "claude-sonnet");
        assert_eq!(v["chain"], json!(["1  claude-sonnet"]));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn memory_counts_and_respects_the_switch() {
        let d = scratch("memory");
        assert_eq!(memory(&d, false, 0)["on"], false);
        let store = os_memory::Store::at(&d);
        let draft = |t: &str| os_memory::Draft { text: t.into(), kind: os_memory::Kind::Fact, tags: vec![], due: None, source: os_memory::Source::User, origin: None };
        store.save(draft("Prefers dark graphite"), 1_000).unwrap();
        store.save(draft("Works from Istanbul"), 2_000).unwrap();
        let v = memory(&d, true, 3_000);
        assert_eq!((v["count"].as_u64(), v["on"].as_bool()), (Some(2), Some(true)));
        assert_eq!(v["items"][0], "Works from Istanbul");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_budget_counts_today_only() {
        let d = scratch("budget");
        let day = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        os_rules::store::write_budget(&d, &os_rules::job::Budget { cap: 12, day: Some(day), used: 5 }).unwrap();
        let v = budget(&d, day, &d.join("none.json"));
        assert_eq!((v["used"].as_u64(), v["left"].as_u64(), v["pct"].as_u64()), (Some(5), Some(7), Some(41)));
        assert_eq!(budget(&d, day.succ_opt().unwrap(), &d.join("none.json"))["used"], 0);
        let _ = std::fs::remove_dir_all(d);
    }
}
