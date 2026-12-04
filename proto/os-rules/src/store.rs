//! Where rules live. Definitions: ~/.config/os/rules/<id>.json, one rule per file, written atomically
//! (a temp file of its own + rename) by os-mcp, Settings and the shell (which turns a looping rule off).
//! Run state (last run, result, count, last look) and the per-rule history are the engine's:
//! ~/.local/state/os/rules/state.json and history/<id>.jsonl (the newest HISTORY_KEEP lines). Every
//! read-modify-write holds one lock (state dir/.lock, an advisory file lock the kernel drops with the
//! process), so os-mcp, Settings' workers and the engine never lose each other's changes. A deleted rule
//! goes to the attic (~/attic), like everything else the OS removes; its history goes with its state.
use crate::job::{Budget, DEFAULT_CAP, MAX_CAP};
use crate::model::{file_loop, id_ok, Rule};
use chrono::NaiveDate;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const HISTORY_KEEP: usize = 200;
/// Characters of a job's reply kept as its last result.
pub const RESULT_KEEP: usize = 600;
/// Rules kept at most.
pub const MAX_RULES: usize = 100;

pub fn rules_dir(home: &Path) -> PathBuf {
    home.join(".config/os/rules")
}

pub fn state_dir(home: &Path) -> PathBuf {
    home.join(".local/state/os/rules")
}

fn state_file(home: &Path) -> PathBuf {
    state_dir(home).join("state.json")
}

fn history_file(home: &Path, id: &str) -> PathBuf {
    state_dir(home).join("history").join(format!("{id}.jsonl"))
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Writes a file through a temp file and a rename, so readers never see half of it. The temp name is the
/// write's own (process, counter), so two threads never share one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().ok_or("no parent folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.tmp-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    (|| {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    })()
    .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// Runs `f` under the rules lock (blocking until other writers are done).
fn locked<T>(home: &Path, f: impl FnOnce() -> T) -> Result<T, String> {
    let path = state_dir(home).join(".lock");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.lock().map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(f())
}

/// The rules on disk, and the files that did not read as a rule (with why).
#[derive(Default, Debug)]
pub struct Loaded {
    pub rules: Vec<Rule>,
    pub broken: Vec<(String, String)>,
}

/// Every rule, sorted by name, with its run state.
pub fn load(home: &Path) -> Loaded {
    let mut out = Loaded::default();
    let Ok(rd) = std::fs::read_dir(rules_dir(home)) else { return out };
    let state = read_state(home);
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "json")).collect();
    files.sort();
    for path in files {
        let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if file.starts_with('.') {
            continue;
        }
        let stem = file.trim_end_matches(".json").to_string();
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
            .and_then(|mut v| {
                // The file name is the id (a file that is not an object is not a rule).
                let Some(m) = v.as_object_mut() else { return Err("not a JSON object".to_string()) };
                m.insert("id".into(), json!(stem));
                Rule::parse(&v, home).map_err(|e| e.join("; "))
            });
        match parsed {
            Ok(mut r) if id_ok(&r.id) => {
                if let Some(s) = state.get(&r.id) {
                    r.last_run = s.last_run;
                    r.last_result = s.last_result.clone();
                    r.run_count = s.run_count;
                    r.last_seen = s.last_seen;
                }
                out.rules.push(r);
            }
            Ok(_) => out.broken.push((file, "the file name is not a rule id".into())),
            Err(e) => out.broken.push((file, e)),
        }
    }
    out.rules.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
    out
}

pub fn get(home: &Path, id: &str) -> Option<Rule> {
    load(home).rules.into_iter().find(|r| r.id == id)
}

fn path_of(home: &Path, id: &str) -> PathBuf {
    rules_dir(home).join(format!("{id}.json"))
}

pub fn exists(home: &Path, id: &str) -> bool {
    path_of(home, id).exists()
}

/// Saves a rule's definition (replacing the file of its id).
pub fn save(home: &Path, rule: &Rule) -> Result<PathBuf, String> {
    if !id_ok(&rule.id) {
        return Err(format!("\"{}\" is not a rule id", rule.id));
    }
    let path = path_of(home, &rule.id);
    let text = serde_json::to_string_pretty(&rule.to_json()).map_err(|e| e.to_string())?;
    write_atomic(&path, format!("{text}\n").as_bytes())?;
    Ok(path)
}

/// Refuses a rule that would close a loop of file rules with the saved ones.
fn no_loop(home: &Path, rule: &Rule) -> Result<(), Vec<String>> {
    let mut all: Vec<Rule> = load(home).rules.into_iter().filter(|r| r.id != rule.id).collect();
    all.push(rule.clone());
    match file_loop(&all, home) {
        Some(names) if names.contains(&rule.name) => {
            Err(vec![format!("actions: the files would go round in a loop ({}); each move would set the next rule off", names.join(" -> "))])
        }
        _ => Ok(()),
    }
}

/// A new rule: an id the agent chose must be free; one made from the name gets a free suffix.
pub fn create(home: &Path, v: &Value) -> Result<Rule, Vec<String>> {
    create_with(home, v, |_| ())
}

/// `create`, with `gate` changing the parsed rule before it is saved (os-mcp keeps an agent's prompt
/// rule off until the user turns it on).
pub fn create_with(home: &Path, v: &Value, gate: impl FnOnce(&mut Rule)) -> Result<Rule, Vec<String>> {
    let mut rule = Rule::parse(v, home)?;
    gate(&mut rule);
    locked(home, || {
        let count = std::fs::read_dir(rules_dir(home)).map(|rd| rd.flatten().filter(|e| e.path().extension().map_or(false, |x| x == "json")).count()).unwrap_or(0);
        if count >= MAX_RULES {
            return Err(vec![format!("there are already {MAX_RULES} rules; delete some first")]);
        }
        let explicit = v.get("id").and_then(Value::as_str).is_some();
        if exists(home, &rule.id) {
            if explicit {
                return Err(vec![format!("id: a rule \"{}\" exists already (rule_update changes it)", rule.id)]);
            }
            let base = rule.id.clone();
            rule.id = (2..).map(|n| format!("{base}-{n}")).find(|id| !exists(home, id)).expect("a free id");
        }
        no_loop(home, &rule)?;
        save(home, &rule).map_err(|e| vec![e])?;
        Ok(rule)
    })
    .map_err(|e| vec![e])?
}

/// Changes a rule: `patch` holds the fields to replace (name, enabled, trigger, conditions, actions, job;
/// a null job makes it a plain rule again).
pub fn update(home: &Path, id: &str, patch: &Value) -> Result<Rule, Vec<String>> {
    update_with(home, id, patch, |_, _| ())
}

/// `update`, with `gate` seeing the rule before and changing it after, before it is saved.
pub fn update_with(home: &Path, id: &str, patch: &Value, gate: impl FnOnce(&Rule, &mut Rule)) -> Result<Rule, Vec<String>> {
    let Some(p) = patch.as_object() else { return Err(vec!["the change is an object of fields".into()]) };
    locked(home, || {
        let Some(old) = get(home, id) else { return Err(vec![format!("no rule \"{id}\" (rule_list shows them)")]) };
        let mut v = old.to_json();
        for (k, val) in p {
            match k.as_str() {
                "name" | "enabled" | "trigger" | "conditions" | "actions" | "job" => v[k] = val.clone(),
                "id" | "created_by" => {}
                other => return Err(vec![format!("\"{other}\" is not a field a rule has (name, enabled, trigger, conditions, actions, job)")]),
            }
        }
        let mut rule = Rule::parse(&v, home)?;
        rule.id = old.id.clone();
        gate(&old, &mut rule);
        no_loop(home, &rule)?;
        save(home, &rule).map_err(|e| vec![e])?;
        rule.last_run = old.last_run;
        rule.last_result = old.last_result;
        rule.run_count = old.run_count;
        rule.last_seen = old.last_seen;
        Ok(rule)
    })
    .map_err(|e| vec![e])?
}

/// Turns a rule on or off.
pub fn set_enabled(home: &Path, id: &str, on: bool) -> Result<Rule, String> {
    update(home, id, &json!({ "enabled": on })).map_err(|e| e.join("; "))
}

/// The engine turns a rule off and says why: the definition says off, the run state carries the reason
/// as its last result.
pub fn stop(home: &Path, id: &str, why: &str) -> Result<(), String> {
    set_enabled(home, id, false)?;
    locked(home, || {
        let mut st = read_state_value(home);
        st[id]["last_result"] = json!(why);
        write_atomic(&state_file(home), st.to_string().as_bytes())
    })?
}

/// Moves `path` into the attic (~/attic/<secs>-<name>/ with an .attic.json manifest, as the shell does).
pub fn to_attic(home: &Path, path: &Path, reason: &str) -> Result<PathBuf, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("no file name")?;
    let attic = home.join("attic");
    let secs = now_secs();
    let mut entry = attic.join(format!("{secs}-{name}"));
    let mut n = 2;
    while entry.exists() {
        entry = attic.join(format!("{secs}-{name}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&entry).map_err(|e| format!("{}: {e}", entry.display()))?;
    if let Err(e) = std::fs::rename(path, entry.join(&name)) {
        let _ = std::fs::remove_dir(&entry);
        return Err(format!("{}: {e}", path.display()));
    }
    let manifest = json!({ "original": path.to_string_lossy(), "reason": reason, "discarded_at": secs });
    std::fs::write(entry.join(".attic.json"), manifest.to_string()).map_err(|e| e.to_string())?;
    Ok(entry)
}

/// Deletes a rule: its file goes to the attic, its run state and history are dropped (a new rule with
/// the same id starts clean).
pub fn delete(home: &Path, id: &str) -> Result<(), String> {
    if !id_ok(id) {
        return Err(format!("no rule \"{id}\""));
    }
    locked(home, || {
        if !exists(home, id) {
            return Err(format!("no rule \"{id}\""));
        }
        to_attic(home, &path_of(home, id), "rule deleted")?;
        let mut st = read_state_value(home);
        if let Some(m) = st.as_object_mut() {
            m.remove(id);
            let _ = write_atomic(&state_file(home), st.to_string().as_bytes());
        }
        let _ = std::fs::remove_file(history_file(home, id));
        Ok(())
    })?
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunState {
    pub last_run: Option<u64>,
    pub last_result: Option<String>,
    pub run_count: u64,
    pub last_seen: Option<u64>,
}

fn read_state_value(home: &Path) -> Value {
    std::fs::read_to_string(state_file(home)).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}))
}

pub fn read_state(home: &Path) -> HashMap<String, RunState> {
    let v = read_state_value(home);
    v.as_object()
        .map(|m| {
            m.iter()
                .map(|(id, s)| {
                    (
                        id.clone(),
                        RunState {
                            last_run: s["last_run"].as_u64(),
                            last_result: s["last_result"].as_str().map(str::to_string),
                            run_count: s["run_count"].as_u64().unwrap_or(0),
                            last_seen: s["last_seen"].as_u64(),
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One line of a rule's history.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub at: u64,
    pub cause: String,
    pub result: String,
    /// Ran (every action done), or false: failed, held or guarded.
    pub ok: bool,
    /// The actions ran (false when held by a condition, guarded or missed).
    pub ran: bool,
}

/// Records a run: the history line and the last look always; the rest of the run state only when the
/// actions ran. A rule deleted meanwhile gets neither back.
pub fn record(home: &Path, id: &str, e: &Entry) {
    let _ = locked(home, || {
        if exists(home, id) {
            record_locked(home, id, e);
        }
    });
}

fn record_locked(home: &Path, id: &str, e: &Entry) {
    let path = history_file(home, id);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let line = json!({ "at": e.at, "cause": e.cause, "result": e.result, "ok": e.ok, "ran": e.ran });
    let appended = std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| writeln!(f, "{line}"));
    if appended.is_ok() {
        // Trim now and then: at twice the size, keep the newest HISTORY_KEEP.
        if let Ok(text) = std::fs::read_to_string(&path) {
            let lines: Vec<&str> = text.lines().collect();
            if lines.len() > HISTORY_KEEP * 2 {
                let keep = lines[lines.len() - HISTORY_KEEP..].join("\n");
                let _ = write_atomic(&path, format!("{keep}\n").as_bytes());
            }
        }
    }
    let mut st = read_state_value(home);
    if !st[id].is_object() {
        st[id] = json!({});
    }
    st[id]["last_seen"] = json!(e.at);
    if e.ran {
        let count = st[id]["run_count"].as_u64().unwrap_or(0) + 1;
        st[id]["last_run"] = json!(e.at);
        st[id]["last_result"] = json!(e.result);
        st[id]["run_count"] = json!(count);
    }
    let _ = write_atomic(&state_file(home), st.to_string().as_bytes());
}

/// A job's turn ended: its reply becomes the rule's last result (Settings shows it), at most
/// RESULT_KEEP characters.
pub fn set_result(home: &Path, id: &str, text: &str) {
    let text: String = text.trim().chars().take(RESULT_KEEP).collect();
    let _ = locked(home, || {
        if !exists(home, id) || text.is_empty() {
            return;
        }
        let mut st = read_state_value(home);
        if !st[id].is_object() {
            st[id] = json!({});
        }
        st[id]["last_result"] = json!(text);
        let _ = write_atomic(&state_file(home), st.to_string().as_bytes());
    });
}

/// The user's settings for automations: ~/.config/os/automations.json (`{"daily_agent_runs": 12}`).
fn config_file(home: &Path) -> PathBuf {
    home.join(".config/os/automations.json")
}

/// The daily cap of agent runs from rules.
pub fn read_cap(home: &Path) -> u32 {
    std::fs::read_to_string(config_file(home))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["daily_agent_runs"].as_u64())
        .map_or(DEFAULT_CAP, |n| (n as u32).min(MAX_CAP))
}

pub fn write_cap(home: &Path, cap: u32) -> Result<(), String> {
    let path = config_file(home);
    let mut v = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    v["daily_agent_runs"] = json!(cap.min(MAX_CAP));
    write_atomic(&path, format!("{}
", serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?).as_bytes())
}

fn budget_file(home: &Path) -> PathBuf {
    state_dir(home).join("budget.json")
}

/// Today's agent runs as the engine saved them, with the cap.
pub fn read_budget(home: &Path) -> Budget {
    let v = std::fs::read_to_string(budget_file(home)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
    Budget {
        cap: read_cap(home),
        day: v["day"].as_str().and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
        used: v["used"].as_u64().unwrap_or(0) as u32,
    }
}

/// The engine saves its count after each agent run.
pub fn write_budget(home: &Path, b: &Budget) -> Result<(), String> {
    let day = b.day.map(|d| d.format("%Y-%m-%d").to_string());
    write_atomic(&budget_file(home), json!({ "day": day, "used": b.used }).to_string().as_bytes())
}

/// The newest `n` history lines of a rule, newest first.
pub fn history(home: &Path, id: &str, n: usize) -> Vec<Entry> {
    let text = std::fs::read_to_string(history_file(home, id)).unwrap_or_default();
    text.lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| {
            Some(Entry {
                at: v["at"].as_u64()?,
                cause: v["cause"].as_str().unwrap_or("").to_string(),
                result: v["result"].as_str().unwrap_or("").to_string(),
                ok: v["ok"].as_bool().unwrap_or(false),
                ran: v["ran"].as_bool().unwrap_or(true),
            })
        })
        .take(n)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fileop::tests::fake_home;

    #[test]
    fn create_update_delete_and_state() {
        let home = fake_home("store");
        let v = json!({ "name": "Evening summary", "trigger": { "type": "time", "at": "22:00" }, "actions": [ { "type": "agent", "prompt": "Summarise my day" } ] });
        let a = create(&home, &v).expect("create");
        assert_eq!(a.id, "evening-summary");
        let b = create(&home, &v).expect("second");
        assert_eq!(b.id, "evening-summary-2", "a name-made id gets a suffix");
        let mut with_id = v.clone();
        with_id["id"] = json!("evening-summary");
        assert!(create(&home, &with_id).unwrap_err()[0].contains("exists already"));
        // No temp files left behind; the file is pretty JSON without run state.
        let names: Vec<String> = std::fs::read_dir(rules_dir(&home)).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        let text = std::fs::read_to_string(rules_dir(&home).join("evening-summary.json")).unwrap();
        assert!(text.contains("\"name\": \"Evening summary\"") && !text.contains("run_count"));
        // Update.
        let u = update(&home, "evening-summary", &json!({ "trigger": { "type": "time", "at": "21:30" } })).expect("update");
        assert_eq!(crate::model::trigger_json(&u.trigger)["at"], "21:30");
        assert!(update(&home, "evening-summary", &json!({ "trigger": { "type": "time", "at": "xx" } })).is_err());
        assert!(update(&home, "evening-summary", &json!({ "shell": "x" })).is_err());
        assert!(update(&home, "none", &json!({ "enabled": false })).is_err());
        assert!(!set_enabled(&home, "evening-summary", false).unwrap().enabled);
        // A broken file is reported, not fatal.
        std::fs::write(rules_dir(&home).join("broken.json"), "{ nope").unwrap();
        let l = load(&home);
        assert_eq!(l.rules.len(), 2);
        assert_eq!(l.broken.len(), 1);
        // State and history.
        record(&home, "evening-summary", &Entry { at: 100, cause: "22:00".into(), result: "done".into(), ok: true, ran: true });
        record(&home, "evening-summary", &Entry { at: 200, cause: "22:00".into(), result: "held: battery".into(), ok: false, ran: false });
        let r = get(&home, "evening-summary").unwrap();
        assert_eq!((r.last_run, r.last_result.as_deref(), r.run_count), (Some(100), Some("done"), 1));
        let h = history(&home, "evening-summary", 10);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].at, 200, "newest first");
        for i in 0..(HISTORY_KEEP * 2 + 5) {
            record(&home, "evening-summary-2", &Entry { at: i as u64, cause: "x".into(), result: "y".into(), ok: true, ran: true });
        }
        assert!(history(&home, "evening-summary-2", 10_000).len() <= HISTORY_KEEP * 2);
        // Delete: to the attic.
        delete(&home, "evening-summary").expect("delete");
        assert!(get(&home, "evening-summary").is_none());
        assert!(!read_state(&home).contains_key("evening-summary"));
        let attic: Vec<_> = std::fs::read_dir(home.join("attic")).unwrap().flatten().collect();
        assert_eq!(attic.len(), 1);
        assert!(attic[0].path().join("evening-summary.json").exists());
        assert!(delete(&home, "evening-summary").is_err());
        assert!(delete(&home, "../x").is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn files_that_are_not_rule_objects_are_reported_never_fatal() {
        let home = fake_home("fuzz");
        std::fs::create_dir_all(rules_dir(&home)).unwrap();
        let shapes = [
            "[]", "[1,2]", "\"x\"", "42", "null", "true", "{}", "{\"id\":[]}", "{\"name\":{}}", "{\"name\":\"x\",\"trigger\":[],\"actions\":{}}",
            "{\"name\":\"x\",\"trigger\":{\"type\":\"time\"},\"actions\":[null,1,\"a\",[]]}", "{\"name\":\"x\",\"trigger\":{\"type\":\"every\",\"minutes\":-1},\"actions\":[{\"type\":\"notify\",\"text\":7}]}",
            "", "{", "\u{0}", "{\"name\":\"x\",\"conditions\":\"no\",\"trigger\":{\"type\":\"login\"},\"actions\":[{\"type\":\"notify\",\"text\":\"x\"}]}",
        ];
        for (i, t) in shapes.iter().enumerate() {
            std::fs::write(rules_dir(&home).join(format!("r{i}.json")), t).unwrap();
        }
        // Pseudo-random bytes too.
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        for i in 0..40 {
            let bytes: Vec<u8> = (0..(i * 7 % 61))
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    b"{}[]\":,0a \\nulltrue"[(x % 19) as usize]
                })
                .collect();
            std::fs::write(rules_dir(&home).join(format!("z{i}.json")), bytes).unwrap();
        }
        let l = load(&home);
        assert!(l.rules.is_empty());
        assert_eq!(l.broken.len(), shapes.len() + 40);
        assert!(l.broken.iter().any(|(f, e)| f == "r0.json" && e.contains("not a JSON object")), "{:?}", l.broken);
        assert!(get(&home, "r0").is_none());
        assert!(update(&home, "r0", &json!({ "enabled": false })).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn concurrent_writers_lose_nothing() {
        let home = fake_home("race");
        create(&home, &json!({ "name": "Hello", "trigger": { "type": "login" }, "actions": [ { "type": "notify", "text": "hi" } ] })).unwrap();
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let home = home.clone();
                std::thread::spawn(move || {
                    for i in 0..10 {
                        record(&home, "hello", &Entry { at: t * 100 + i, cause: "login".into(), result: "ok".into(), ok: true, ran: true });
                        create(&home, &json!({ "name": format!("R {t} {i}"), "trigger": { "type": "login" }, "actions": [ { "type": "notify", "text": "x" } ] })).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let l = load(&home);
        assert_eq!(l.rules.len(), 81, "{:?}", l.broken);
        assert_eq!(l.rules.iter().find(|r| r.id == "hello").unwrap().run_count, 80, "every run counted");
        assert!(std::fs::read_dir(rules_dir(&home)).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains(".tmp-")), "no temp files left");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn delete_drops_state_and_history_for_good() {
        let home = fake_home("delete");
        let v = json!({ "name": "Tick", "trigger": { "type": "login" }, "actions": [ { "type": "notify", "text": "x" } ] });
        create(&home, &v).unwrap();
        record(&home, "tick", &Entry { at: 5, cause: "login".into(), result: "done".into(), ok: true, ran: true });
        delete(&home, "tick").unwrap();
        // A late record from the engine does not bring the state back.
        record(&home, "tick", &Entry { at: 6, cause: "login".into(), result: "done".into(), ok: true, ran: true });
        assert!(!read_state(&home).contains_key("tick"));
        let again = create(&home, &v).unwrap();
        assert_eq!((again.id.as_str(), again.run_count, again.last_run), ("tick", 0, None));
        assert!(history(&home, "tick", 10).is_empty(), "a new rule with the same id starts clean");
        // Held runs are seen (a restart picks up after them) but are not runs.
        record(&home, "tick", &Entry { at: 9, cause: "login".into(), result: "held".into(), ok: false, ran: false });
        let r = get(&home, "tick").unwrap();
        assert_eq!((r.last_seen, r.last_run, r.run_count), (Some(9), None, 0));
        // The engine turns a looping rule off with its reason.
        stop(&home, "tick", "stopped: a loop").unwrap();
        let r = get(&home, "tick").unwrap();
        assert!(!r.enabled);
        assert_eq!(r.last_result.as_deref(), Some("stopped: a loop"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn job_results_caps_and_budget() {
        let home = fake_home("jobs");
        let v = json!({ "name": "Brief", "created_by": "user", "trigger": { "type": "time", "at": "08:30", "days": "weekdays" },
                        "actions": [ { "type": "agent", "prompt": "Brief me" } ], "job": { "deliver": "notify" } });
        let r = create(&home, &v).unwrap();
        record(&home, &r.id, &Entry { at: 5, cause: "08:30".into(), result: "asked the agent".into(), ok: true, ran: true });
        set_result(&home, &r.id, &format!("  Two meetings today. {}", "x".repeat(2000)));
        let got = get(&home, &r.id).unwrap();
        assert!(got.last_result.as_deref().unwrap().starts_with("Two meetings today.") && got.last_result.unwrap().chars().count() == RESULT_KEEP);
        assert_eq!(got.run_count, 1);
        set_result(&home, "gone", "x");
        assert!(!read_state(&home).contains_key("gone"), "no state for a rule that does not exist");
        // A job's settings change through update, and a null job makes it a plain rule.
        let u = update(&home, &r.id, &json!({ "job": { "deliver": "tile", "task": "background" } })).unwrap();
        assert_eq!(u.job.as_ref().map(|j| j.task.as_str()), Some("background"));
        assert!(update(&home, &r.id, &json!({ "job": null })).unwrap().job.is_none());
        // The cap: default, written, bounded; the budget round-trips.
        assert_eq!(read_cap(&home), DEFAULT_CAP);
        write_cap(&home, 5).unwrap();
        assert_eq!(read_cap(&home), 5);
        write_cap(&home, 5000).unwrap();
        assert_eq!(read_cap(&home), MAX_CAP);
        let day = NaiveDate::from_ymd_opt(2026, 12, 4);
        write_budget(&home, &Budget { cap: 3, day, used: 2 }).unwrap();
        assert_eq!(read_budget(&home), Budget { cap: MAX_CAP, day, used: 2 });
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn file_rules_that_feed_each_other_are_refused() {
        let home = fake_home("loops");
        let mv = |name: &str, dir: &str, to: &str| json!({ "name": name, "trigger": { "type": "file_created", "dir": dir }, "actions": [ { "type": "move_file", "to": to } ] });
        create(&home, &mv("A to B", "~/A", "~/B")).unwrap();
        create(&home, &mv("B to C", "~/B", "~/C")).unwrap();
        let e = create(&home, &mv("C to A", "~/C", "~/A/")).unwrap_err().join("\n");
        assert!(e.contains("loop") && e.contains("A to B") && e.contains("C to A"), "{e}");
        // Off, it closes no loop; turning it on through an update is refused.
        let mut off = mv("C to A", "~/C", "~/A");
        off["enabled"] = json!(false);
        create(&home, &off).unwrap();
        assert!(set_enabled(&home, "c-to-a", true).unwrap_err().contains("loop"));
        // A single rule into its own folder is refused when parsed.
        let e = create(&home, &mv("Self", "~/Inbox", "~/Inbox")).unwrap_err().join("\n");
        assert!(e.contains("watches that folder"), "{e}");
        let _ = std::fs::remove_dir_all(&home);
    }
}
