//! Standing permissions the user gave the agent ("always allow"), in ~/.config/os/grants.json. The
//! shell answers ACP permission requests from this file (design §8.7); the agent cannot edit it
//! (opencode.json and os-mcp deny the path). Format:
//!   {"grants": [{"key": "grim", "title": "Take a screenshot", "since": 1764770000}, …]}
//! `key` is the shell's approval key (the command name, "sudo <cmd>", or the tool kind); `title` and
//! `since` (unix seconds) are optional. Revoking removes the entry and keeps everything else.
use crate::sys::{config_dir, read_json, write_atomic};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Grant {
    pub key: String,
    pub title: String,
    pub since: Option<u64>,
}

pub fn path() -> PathBuf {
    config_dir().join("grants.json")
}

pub fn load() -> Result<Vec<Grant>, String> {
    Ok(parse(&read_json(&path())?))
}

pub fn parse(v: &Value) -> Vec<Grant> {
    v["grants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| {
            Some(Grant { key: g["key"].as_str()?.to_string(), title: g["title"].as_str().unwrap_or("").to_string(), since: g["since"].as_u64() })
        })
        .collect()
}

/// The file's JSON without the grant `key`.
pub fn without(mut v: Value, key: &str) -> Value {
    if let Some(list) = v.get_mut("grants").and_then(Value::as_array_mut) {
        list.retain(|g| g["key"].as_str() != Some(key));
    }
    v
}

pub fn revoke(key: &str) -> Result<(), String> {
    let p = path();
    let v = read_json(&p)?;
    if !v.is_object() {
        return Err(format!("{} is not a JSON object", p.display()));
    }
    write_atomic(&p, &(serde_json::to_string_pretty(&without(v, key)).unwrap_or_default() + "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_and_revoke() {
        let v = json!({"grants": [{"key": "grim", "title": "Screenshot", "since": 5}, {"key": "sudo pacman"}, {"title": "no key"}], "other": 1});
        let g = parse(&v);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0], Grant { key: "grim".into(), title: "Screenshot".into(), since: Some(5) });
        let v2 = without(v, "grim");
        assert_eq!(parse(&v2).len(), 1);
        assert_eq!(v2["other"], 1);
        assert!(parse(&json!({})).is_empty());
    }
}
