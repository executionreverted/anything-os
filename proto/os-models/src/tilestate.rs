//! The last quick-chat speed, kept for the catalog's local model tile (`os-mcp agent-state local`
//! reads it next to Ollama's /api/ps): ~/.local/state/os/models.json `{"model", "tps", "at"}`.
use serde_json::json;
use std::path::PathBuf;

pub fn path() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| {
        std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp")).join(".local/state")
    });
    state.join("os/models.json")
}

pub fn text(model: &str, tps: f64, at: u64) -> String {
    json!({ "model": model, "tps": (tps * 10.0).round() / 10.0, "at": at }).to_string()
}

pub fn save(model: &str, tps: f64) {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let p = path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, text(model, tps, at)).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_state_line() {
        let v: serde_json::Value = serde_json::from_str(&super::text("llama3.2:3b", 41.234, 7)).unwrap();
        assert_eq!(v, serde_json::json!({ "at": 7, "model": "llama3.2:3b", "tps": 41.2 }));
    }
}
