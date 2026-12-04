//! Where rules live. Definitions: ~/.config/os/rules/<id>.json, one rule per file, written atomically
//! (temp file + rename) by os-mcp and Settings; the shell's engine only reads them. Run state (last
//! run, result, count) and the per-rule history are the engine's: ~/.local/state/os/rules/state.json and
//! history/<id>.jsonl (the newest HISTORY_KEEP lines). A deleted rule goes to the attic (~/attic), like
//! everything else the OS removes.
use crate::model::{id_ok, Rule};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const HISTORY_KEEP: usize = 200;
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

/// Writes a file through a temp file and a rename, so readers never see half of it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("no parent folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".{}.tmp-{}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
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
                // The file name is the id.
                v["id"] = json!(stem);
                Rule::parse(&v, home).map_err(|e| e.join("; "))
            });
        match parsed {
            Ok(mut r) if id_ok(&r.id) => {
                if let Some(s) = state.get(&r.id) {
                    r.last_run = s.last_run;
                    r.last_result = s.last_result.clone();
                    r.run_count = s.run_count;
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

/// A new rule: an id the agent chose must be free; one made from the name gets a free suffix.
pub fn create(home: &Path, v: &Value) -> Result<Rule, Vec<String>> {
    let mut rule = Rule::parse(v, home)?;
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
    save(home, &rule).map_err(|e| vec![e])?;
    Ok(rule)
}

/// Changes a rule: `patch` holds the fields to replace (name, enabled, trigger, conditions, actions).
pub fn update(home: &Path, id: &str, patch: &Value) -> Result<Rule, Vec<String>> {
    let Some(old) = get(home, id) else { return Err(vec![format!("no rule \"{id}\" (rule_list shows them)")]) };
    let mut v = old.to_json();
    let Some(p) = patch.as_object() else { return Err(vec!["the change is an object of fields".into()]) };
    for (k, val) in p {
        match k.as_str() {
            "name" | "enabled" | "trigger" | "conditions" | "actions" => v[k] = val.clone(),
            "id" | "created_by" => {}
            other => return Err(vec![format!("\"{other}\" is not a field a rule has (name, enabled, trigger, conditions, actions)")]),
        }
    }
    let mut rule = Rule::parse(&v, home)?;
    rule.id = old.id;
    save(home, &rule).map_err(|e| vec![e])?;
    rule.last_run = old.last_run;
    rule.last_result = old.last_result;
    rule.run_count = old.run_count;
    Ok(rule)
}

/// Turns a rule on or off.
pub fn set_enabled(home: &Path, id: &str, on: bool) -> Result<Rule, String> {
    update(home, id, &json!({ "enabled": on })).map_err(|e| e.join("; "))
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

/// Deletes a rule: its file goes to the attic, its run state is dropped.
pub fn delete(home: &Path, id: &str) -> Result<(), String> {
    if !id_ok(id) || !exists(home, id) {
        return Err(format!("no rule \"{id}\""));
    }
    to_attic(home, &path_of(home, id), "rule deleted")?;
    let mut st = read_state_value(home);
    if let Some(m) = st.as_object_mut() {
        m.remove(id);
        let _ = write_atomic(&state_file(home), st.to_string().as_bytes());
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunState {
    pub last_run: Option<u64>,
    pub last_result: Option<String>,
    pub run_count: u64,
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
                    (id.clone(), RunState { last_run: s["last_run"].as_u64(), last_result: s["last_result"].as_str().map(str::to_string), run_count: s["run_count"].as_u64().unwrap_or(0) })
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

/// Records a run: the history line always; the run state only when the actions ran.
pub fn record(home: &Path, id: &str, e: &Entry) {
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
    if !e.ran {
        return;
    }
    let mut st = read_state_value(home);
    let count = st[id]["run_count"].as_u64().unwrap_or(0) + 1;
    st[id] = json!({ "last_run": e.at, "last_result": e.result, "run_count": count });
    let _ = write_atomic(&state_file(home), st.to_string().as_bytes());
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
}
