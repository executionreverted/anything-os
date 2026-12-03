//! Interface preferences in ~/.config/os/settings.json, the file the shell, os-ui and the sound engine
//! read: "look" (auto | full | lean, os-ui's tier), "reduce_motion", "ui_sounds" (quiet | full | off),
//! "ui_sound_level" (0.0..1.0) and "key_clicks". Writes merge one key and keep every other one.
use crate::sys::{merge_json, read_json, settings_path};
use serde_json::{Map, Value};

pub const LOOKS: [&str; 3] = ["auto", "full", "lean"];
pub const UI_SOUNDS: [&str; 3] = ["quiet", "full", "off"];
pub const DEFAULT_SOUND_LEVEL: f64 = 0.6;

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub look: String,
    pub reduce_motion: bool,
    pub ui_sounds: String,
    pub ui_sound_level: f64,
    pub key_clicks: bool,
}

pub fn load() -> Prefs {
    from_value(&read_json(&settings_path()).unwrap_or(Value::Null))
}

pub fn from_value(v: &Value) -> Prefs {
    let pick = |key: &str, allowed: &[&str], default: &str| v[key].as_str().filter(|s| allowed.contains(s)).unwrap_or(default).to_string();
    Prefs {
        look: pick("look", &LOOKS, "auto"),
        reduce_motion: v["reduce_motion"].as_bool().unwrap_or(false),
        ui_sounds: pick("ui_sounds", &UI_SOUNDS, "quiet"),
        ui_sound_level: v["ui_sound_level"].as_f64().unwrap_or(DEFAULT_SOUND_LEVEL).clamp(0.0, 1.0),
        key_clicks: v["key_clicks"].as_bool().unwrap_or(false),
    }
}

pub fn set(key: &str, value: Value) -> Result<(), String> {
    let mut m = Map::new();
    m.insert(key.into(), value);
    merge_json(&settings_path(), m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_and_bounds() {
        let p = from_value(&json!({}));
        assert_eq!((p.look.as_str(), p.ui_sounds.as_str(), p.ui_sound_level, p.key_clicks, p.reduce_motion), ("auto", "quiet", 0.6, false, false));
        let p = from_value(&json!({"look": "lean", "ui_sounds": "loud", "ui_sound_level": 3.0, "key_clicks": true}));
        assert_eq!((p.look.as_str(), p.ui_sounds.as_str(), p.ui_sound_level, p.key_clicks), ("lean", "quiet", 1.0, true));
    }
}
