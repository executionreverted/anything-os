//! The OS agent and the local models: everything goes through Settings' provider list
//! (~/.config/os/providers.json, the same file and shape Settings > Agent writes; the image's
//! /etc/os/providers.json is the start when the user has none). The shell reads it when the agent
//! starts and declares every local model that is on to OpenCode as the `ollama` provider
//! (OPENCODE_CONFIG_CONTENT, os-shell fallback.rs), so no OpenCode config file is ever written here:
//! the user's own ~/.config/opencode stays theirs.
//!
//! - "Local fallback": the model becomes the list's Local entry (on, free). The Local entry keeps its
//!   place; without one it goes last, as the fallback when the cloud providers refuse.
//! - "The agent's model": the Local entry as above, and the user's conversation (`tasks.chat`) runs
//!   on it. Clearing it puts the conversation back on the provider list.
//!
//! The shell declares models only when the agent starts, so after a change the agent is asked to
//! reconnect through the shell's inbox (Settings' "Restart the agent" does the same).
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The provider id the shell and Settings know the local endpoint by.
pub const PROVIDER: &str = "ollama";
#[cfg_attr(not(test), allow(dead_code))]
pub const V1_URL: &str = "http://127.0.0.1:11434/v1";

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn providers_path() -> PathBuf {
    home().join(".config/os/providers.json")
}

fn inbox_path() -> PathBuf {
    home().join(".local/state/os-shell/inbox")
}

/// Reads a JSON object file: missing or empty is `{}`; anything else that is not an object is an error.
fn read_object(path: &Path) -> Result<Map<String, Value>, String> {
    match std::fs::read_to_string(path) {
        Ok(t) if t.trim().is_empty() => Ok(Map::new()),
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => Ok(m),
            Ok(_) => Err(format!("{} is not a JSON object; left as it is", path.display())),
            Err(e) => Err(format!("{} could not be read ({e}); left as it is", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Writes through a temporary file and a rename.
fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let dir = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{}.os-models.tmp", path.file_name().and_then(|n| n.to_str()).unwrap_or("x")));
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// providers.json with `ollama/<model>` as the Local entry (on). Returns whether anything changed.
pub fn merge_providers(v: &mut Map<String, Value>, model: &str, url: &str) -> Result<bool, String> {
    let before = Value::Object(v.clone());
    let want = format!("{PROVIDER}/{model}");
    let chain = v.entry("chain").or_insert_with(|| json!([]));
    let Value::Array(chain) = chain else { return Err("\"chain\" is not a list".into()) };
    let local = chain.iter_mut().find(|e| e["model"].as_str().is_some_and(|m| m.starts_with(&format!("{PROVIDER}/"))));
    match local {
        Some(Value::Object(e)) => {
            e.insert("model".into(), json!(want));
            e.insert("on".into(), json!(true));
            e.insert("free".into(), json!(true));
        }
        _ => chain.push(json!({ "model": want, "on": true, "free": true })),
    }
    v.entry("local_url").or_insert_with(|| json!(url));
    Ok(Value::Object(v.clone()) != before)
}

/// providers.json with the user's conversation on `model` (`Some`) or back on the list (`None`).
/// The rule's "free only" stays as the user set it (off when there was no rule).
pub fn set_chat_model(v: &mut Map<String, Value>, model: Option<&str>) -> Result<bool, String> {
    let before = Value::Object(v.clone());
    let tasks = v.entry("tasks").or_insert_with(|| json!({}));
    let Value::Object(tasks) = tasks else { return Err("\"tasks\" is not an object".into()) };
    let rule = tasks.entry("chat").or_insert_with(|| json!({ "model": null, "free_only": false }));
    let Value::Object(rule) = rule else { return Err("\"tasks.chat\" is not an object".into()) };
    rule.insert("model".into(), model.map_or(Value::Null, |m| json!(format!("{PROVIDER}/{m}"))));
    rule.entry("free_only").or_insert(json!(false));
    Ok(Value::Object(v.clone()) != before)
}

/// What the agent does with the local models now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentUse {
    /// The Local entry of the provider list, when it is on.
    pub fallback: Option<String>,
    /// The local model the user's conversation runs on.
    pub main: Option<String>,
}

pub fn parse_use(v: &Map<String, Value>) -> AgentUse {
    let local = |m: &str| m.strip_prefix(&format!("{PROVIDER}/")).map(str::to_string);
    let fallback = v.get("chain").and_then(Value::as_array).into_iter().flatten().filter(|e| e["on"].as_bool().unwrap_or(true)).find_map(|e| e["model"].as_str().and_then(local));
    let main = v.get("tasks").and_then(|t| t["chat"]["model"].as_str()).and_then(local);
    AgentUse { fallback, main }
}

/// The user's list, else the image's default (as Settings starts from it).
fn load() -> Result<Map<String, Value>, String> {
    match read_object(&providers_path()) {
        Ok(m) if !m.is_empty() => Ok(m),
        Ok(_) => Ok(read_object(Path::new("/etc/os/providers.json")).unwrap_or_default()),
        Err(e) => Err(e),
    }
}

pub fn agent_use() -> AgentUse {
    load().map(|m| parse_use(&m)).unwrap_or_default()
}

/// The model joins the agent: as its local fallback, or (`main`) as the model of the conversation.
/// `url`: the OpenAI-compatible endpoint (`…/v1`). Returns whether the list changed.
pub fn use_with_agent(model: &str, main: bool, url: &str) -> Result<bool, String> {
    if !crate::names::model_ok(model) {
        return Err(format!("not a model name: {model}"));
    }
    let mut pv = load()?;
    let mut changed = merge_providers(&mut pv, model, url)?;
    if main {
        changed |= set_chat_model(&mut pv, Some(model))?;
    }
    if changed {
        write_atomic(&providers_path(), &(serde_json::to_string_pretty(&Value::Object(pv)).unwrap_or_default() + "\n"))?;
    }
    Ok(changed)
}

/// The conversation goes back to the provider list.
pub fn clear_main() -> Result<bool, String> {
    let mut pv = load()?;
    let changed = set_chat_model(&mut pv, None)?;
    if changed {
        write_atomic(&providers_path(), &(serde_json::to_string_pretty(&Value::Object(pv)).unwrap_or_default() + "\n"))?;
    }
    Ok(changed)
}

/// Asks the running shell to reconnect its agent, so it declares the new list. False when the shell
/// is not running (the next start reads the list anyway).
pub fn reconnect() -> bool {
    use std::io::Write;
    let running = std::process::Command::new("pgrep").args(["-x", "os-shell"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    if !running {
        return false;
    }
    let path = inbox_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Under the inbox lock: the shell reads and empties the file under it too.
    std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| f.lock().and_then(|_| f.write_all(b"/connect\n"))).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => panic!(),
        }
    }

    #[test]
    fn providers_list_gets_the_local_entry() {
        let mut v = obj(json!({ "chain": [{ "model": "opencode/a-free", "on": true, "free": true }], "tasks": { "chat": { "model": null, "free_only": false } } }));
        assert!(merge_providers(&mut v, "llama3.2:3b", V1_URL).unwrap());
        assert_eq!(v["chain"][1], json!({ "model": "ollama/llama3.2:3b", "on": true, "free": true }));
        assert_eq!(v["chain"][0]["model"], "opencode/a-free");
        assert_eq!(v["local_url"], V1_URL);
        assert!(v["tasks"]["chat"].is_object());
        assert!(!merge_providers(&mut v, "llama3.2:3b", V1_URL).unwrap());
        // Another model takes over the Local entry in its place.
        let mut v = obj(json!({ "chain": [{ "model": "ollama/old", "on": false }, { "model": "opencode/a", "on": true }], "local_url": "http://localhost:8080/v1" }));
        assert!(merge_providers(&mut v, "qwen3:8b", V1_URL).unwrap());
        assert_eq!(v["chain"][0], json!({ "model": "ollama/qwen3:8b", "on": true, "free": true }));
        assert_eq!(v["chain"].as_array().unwrap().len(), 2);
        assert_eq!(v["local_url"], "http://localhost:8080/v1");
    }

    #[test]
    fn the_conversation_model() {
        let mut v = obj(json!({ "chain": [], "tasks": { "chat": { "model": null, "free_only": true }, "system": { "model": "opencode/x", "free_only": true } } }));
        assert!(set_chat_model(&mut v, Some("qwen3:8b")).unwrap());
        assert_eq!(v["tasks"]["chat"], json!({ "model": "ollama/qwen3:8b", "free_only": true }));
        assert_eq!(v["tasks"]["system"]["model"], "opencode/x");
        assert!(!set_chat_model(&mut v, Some("qwen3:8b")).unwrap());
        assert!(set_chat_model(&mut v, None).unwrap());
        assert_eq!(v["tasks"]["chat"]["model"], Value::Null);
        // Without a rule: one with free_only off (the conversation's default).
        let mut v = obj(json!({}));
        set_chat_model(&mut v, Some("m")).unwrap();
        assert_eq!(v["tasks"]["chat"], json!({ "model": "ollama/m", "free_only": false }));
        // Odd shapes are refused, not overwritten.
        let mut v = obj(json!({ "tasks": [] }));
        assert!(set_chat_model(&mut v, Some("m")).is_err());
        assert_eq!(v["tasks"], json!([]));
    }

    #[test]
    fn reading_what_the_agent_uses() {
        let v = obj(json!({ "chain": [{ "model": "opencode/a" }, { "model": "ollama/llama3.2:3b", "on": true }], "tasks": { "chat": { "model": "ollama/qwen3:8b" } } }));
        assert_eq!(parse_use(&v), AgentUse { fallback: Some("llama3.2:3b".into()), main: Some("qwen3:8b".into()) });
        let v = obj(json!({ "chain": [{ "model": "ollama/x", "on": false }], "tasks": { "chat": { "model": "anthropic/y" } } }));
        assert_eq!(parse_use(&v), AgentUse::default());
    }

    #[test]
    fn files_round_trip() {
        let d = std::env::temp_dir().join(format!("os-models-agentcfg-{}", std::process::id()));
        let p = d.join("os/providers.json");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "{\"chain\": [], \"keep\": 1}").unwrap();
        let mut m = read_object(&p).unwrap();
        merge_providers(&mut m, "llama3.2:3b", V1_URL).unwrap();
        write_atomic(&p, &serde_json::to_string_pretty(&Value::Object(m)).unwrap()).unwrap();
        let back = read_object(&p).unwrap();
        assert_eq!(back["keep"], 1);
        assert_eq!(back["chain"][0]["model"], "ollama/llama3.2:3b");
        std::fs::write(&p, "// comment\n{}").unwrap();
        assert!(read_object(&p).is_err());
        std::fs::write(&p, "[1]").unwrap();
        assert!(read_object(&p).is_err());
        assert!(read_object(&d.join("missing.json")).unwrap().is_empty());
        std::fs::remove_file(&p).unwrap();
        std::fs::remove_dir(p.parent().unwrap()).unwrap();
        std::fs::remove_dir(&d).unwrap();
    }
}
