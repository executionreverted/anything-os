//! "Use with the OS agent": a local model joins the agent's providers.
//!
//! 1. The user's OpenCode config (~/.config/opencode/opencode.json, never /etc/os/opencode.json) gets
//!    an `ollama` provider: OpenCode's OpenAI-compatible SDK pointed at Ollama's `/v1`, with the model
//!    listed. The merge only adds: every other key of the file stays, a provider the user set up by
//!    hand keeps its own name, SDK and URL, and a second run changes nothing. A file that is not a
//!    JSON object (a typo, JSONC comments) is never rewritten.
//! 2. Settings' provider list (~/.config/os/providers.json, the same file and shape Settings > Agent
//!    writes) gets the model as its Local entry, so the shell declares it to the agent and the model is
//!    in Settings' pickers. The Local entry keeps its place; without one it goes last, as a fallback.
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The provider id the shell and Settings know the local endpoint by.
pub const PROVIDER: &str = "ollama";
pub const V1_URL: &str = "http://127.0.0.1:11434/v1";

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(".config"))
}

pub fn opencode_path() -> PathBuf {
    config_home().join("opencode/opencode.json")
}

pub fn providers_path() -> PathBuf {
    home().join(".config/os/providers.json")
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

/// The OpenCode config with `model` added to the `ollama` provider. Returns whether anything changed.
pub fn merge_opencode(cfg: &mut Map<String, Value>, model: &str, url: &str) -> Result<bool, String> {
    let before = Value::Object(cfg.clone());
    let providers = cfg.entry("provider").or_insert_with(|| json!({}));
    let Value::Object(providers) = providers else { return Err("\"provider\" is not an object".into()) };
    let p = providers.entry(PROVIDER).or_insert_with(|| json!({}));
    let Value::Object(p) = p else { return Err("\"provider.ollama\" is not an object".into()) };
    p.entry("npm").or_insert_with(|| json!("@ai-sdk/openai-compatible"));
    p.entry("name").or_insert_with(|| json!("Ollama (local)"));
    let opts = p.entry("options").or_insert_with(|| json!({}));
    let Value::Object(opts) = opts else { return Err("\"provider.ollama.options\" is not an object".into()) };
    opts.entry("baseURL").or_insert_with(|| json!(url));
    let models = p.entry("models").or_insert_with(|| json!({}));
    let Value::Object(models) = models else { return Err("\"provider.ollama.models\" is not an object".into()) };
    models.entry(model).or_insert_with(|| json!({ "name": model, "tool_call": true }));
    Ok(Value::Object(cfg.clone()) != before)
}

/// providers.json with `ollama/<model>` as the Local entry (on). Returns whether anything changed.
pub fn merge_providers(v: &mut Map<String, Value>, model: &str) -> Result<bool, String> {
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
    v.entry("local_url").or_insert_with(|| json!(V1_URL));
    Ok(Value::Object(v.clone()) != before)
}

/// Both files. Returns whether either changed.
pub fn use_with_agent(model: &str) -> Result<bool, String> {
    if !crate::names::model_ok(model) {
        return Err(format!("not a model name: {model}"));
    }
    let oc_path = opencode_path();
    // A .jsonc next to it is the one OpenCode reads first; comments can't be kept by a rewrite.
    if oc_path.with_extension("jsonc").exists() {
        return Err(format!("{} has comments; add the ollama provider there by hand", oc_path.with_extension("jsonc").display()));
    }
    let mut oc = read_object(&oc_path)?;
    let mut pv = match read_object(&providers_path()) {
        Ok(m) if !m.is_empty() => m,
        // No list of the user's own yet: start from the image's default, as Settings does.
        Ok(_) => read_object(Path::new("/etc/os/providers.json")).unwrap_or_default(),
        Err(e) => return Err(e),
    };
    let a = merge_opencode(&mut oc, model, V1_URL)?;
    let b = merge_providers(&mut pv, model)?;
    if a {
        oc.entry("$schema").or_insert_with(|| json!("https://opencode.ai/config.json"));
        write_atomic(&oc_path, &(serde_json::to_string_pretty(&Value::Object(oc)).unwrap_or_default() + "\n"))?;
    }
    if b {
        write_atomic(&providers_path(), &(serde_json::to_string_pretty(&Value::Object(pv)).unwrap_or_default() + "\n"))?;
    }
    Ok(a || b)
}

/// Whether the model is already the agent's Local entry.
pub fn in_use(model: &str) -> bool {
    read_object(&providers_path()).ok().is_some_and(|m| {
        m.get("chain").and_then(Value::as_array).is_some_and(|c| c.iter().any(|e| e["model"].as_str() == Some(&format!("{PROVIDER}/{model}"))))
    })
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
    fn opencode_merge_adds_and_keeps() {
        let mut cfg = obj(json!({
            "$schema": "https://opencode.ai/config.json",
            "theme": "system",
            "model": "anthropic/claude-sonnet",
            "provider": { "openrouter": { "options": { "apiKey": "{env:OPENROUTER_API_KEY}" } } },
            "mcp": { "x": { "type": "local" } }
        }));
        assert!(merge_opencode(&mut cfg, "llama3.2:3b", V1_URL).unwrap());
        assert_eq!(cfg["theme"], "system");
        assert_eq!(cfg["model"], "anthropic/claude-sonnet");
        assert_eq!(cfg["mcp"]["x"]["type"], "local");
        assert_eq!(cfg["provider"]["openrouter"]["options"]["apiKey"], "{env:OPENROUTER_API_KEY}");
        let p = &cfg["provider"]["ollama"];
        assert_eq!(p["npm"], "@ai-sdk/openai-compatible");
        assert_eq!(p["options"]["baseURL"], V1_URL);
        assert_eq!(p["models"]["llama3.2:3b"], json!({ "name": "llama3.2:3b", "tool_call": true }));
        // Idempotent.
        let once = cfg.clone();
        assert!(!merge_opencode(&mut cfg, "llama3.2:3b", V1_URL).unwrap());
        assert_eq!(cfg, once);
        // A second model joins the first.
        assert!(merge_opencode(&mut cfg, "qwen3:8b", V1_URL).unwrap());
        assert_eq!(cfg["provider"]["ollama"]["models"].as_object().unwrap().len(), 2);
    }

    #[test]
    fn a_hand_made_provider_keeps_its_settings() {
        let mut cfg = obj(json!({ "provider": { "ollama": { "name": "My box", "options": { "baseURL": "http://127.0.0.1:9999/v1" }, "models": { "mine": { "name": "Mine" } } } } }));
        assert!(merge_opencode(&mut cfg, "llama3.2:3b", V1_URL).unwrap());
        let p = &cfg["provider"]["ollama"];
        assert_eq!(p["name"], "My box");
        assert_eq!(p["options"]["baseURL"], "http://127.0.0.1:9999/v1");
        assert_eq!(p["models"]["mine"]["name"], "Mine");
        assert!(p["models"]["llama3.2:3b"].is_object());
    }

    #[test]
    fn odd_shapes_are_refused_not_overwritten() {
        let mut cfg = obj(json!({ "provider": "oops" }));
        assert!(merge_opencode(&mut cfg, "x", V1_URL).is_err());
        assert_eq!(cfg["provider"], "oops");
        let mut cfg = obj(json!({ "provider": { "ollama": { "models": [] } } }));
        assert!(merge_opencode(&mut cfg, "x", V1_URL).is_err());
    }

    #[test]
    fn providers_list_gets_the_local_entry() {
        let mut v = obj(json!({ "chain": [{ "model": "opencode/a-free", "on": true, "free": true }], "tasks": { "chat": { "model": null, "free_only": false } } }));
        assert!(merge_providers(&mut v, "llama3.2:3b").unwrap());
        assert_eq!(v["chain"][1], json!({ "model": "ollama/llama3.2:3b", "on": true, "free": true }));
        assert_eq!(v["chain"][0]["model"], "opencode/a-free");
        assert_eq!(v["local_url"], V1_URL);
        assert!(v["tasks"]["chat"].is_object());
        assert!(!merge_providers(&mut v, "llama3.2:3b").unwrap());
        // Another model takes over the Local entry in its place.
        let mut v = obj(json!({ "chain": [{ "model": "ollama/old", "on": false }, { "model": "opencode/a", "on": true }], "local_url": "http://localhost:8080/v1" }));
        assert!(merge_providers(&mut v, "qwen3:8b").unwrap());
        assert_eq!(v["chain"][0], json!({ "model": "ollama/qwen3:8b", "on": true, "free": true }));
        assert_eq!(v["chain"].as_array().unwrap().len(), 2);
        assert_eq!(v["local_url"], "http://localhost:8080/v1");
    }

    #[test]
    fn files_round_trip() {
        let d = std::env::temp_dir().join(format!("os-models-agentcfg-{}", std::process::id()));
        let p = d.join("opencode/opencode.json");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "{\"theme\": \"x\"}").unwrap();
        let mut m = read_object(&p).unwrap();
        merge_opencode(&mut m, "llama3.2:3b", V1_URL).unwrap();
        write_atomic(&p, &serde_json::to_string_pretty(&Value::Object(m)).unwrap()).unwrap();
        let back = read_object(&p).unwrap();
        assert_eq!(back["theme"], "x");
        assert!(back["provider"]["ollama"]["models"]["llama3.2:3b"].is_object());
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
