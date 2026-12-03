//! Sound settings: `~/.config/os/settings.json` → `"sound": {"mode", "level", "keys"}`.
//! Missing or malformed fields fall back to the defaults: quiet, level 0.7, key clicks off.
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Only the cues that carry meaning on their own (design §7.3, the quiet column).
    Quiet,
    /// Every cue in the palette.
    Full,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub mode: Mode,
    /// Output gain, 0..1.
    pub level: f32,
    /// Key clicks while typing.
    pub keys: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { mode: Mode::Quiet, level: 0.7, keys: false }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/root".into());
        home.join(".config/os/settings.json")
    }

    /// Reads the settings file; any problem gives the defaults.
    pub fn load() -> Settings {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(|v| Self::from_json(&v))
            .unwrap_or_default()
    }

    /// Reads the `"sound"` object of a parsed settings file.
    pub fn from_json(root: &Value) -> Settings {
        let d = Settings::default();
        let s = &root["sound"];
        Settings {
            mode: match s["mode"].as_str() {
                Some("full") => Mode::Full,
                Some("off") => Mode::Off,
                Some("quiet") => Mode::Quiet,
                _ => d.mode,
            },
            level: s["level"].as_f64().map_or(d.level, |l| (l as f32).clamp(0.0, 1.0)),
            keys: s["keys"].as_bool().unwrap_or(d.keys),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_quiet_without_key_clicks() {
        assert_eq!(Settings::from_json(&Value::Null), Settings::default());
        assert_eq!(Settings::default().mode, Mode::Quiet);
        assert!(!Settings::default().keys);
    }

    #[test]
    fn reads_the_sound_object() {
        let v = serde_json::json!({"lang": "tr", "sound": {"mode": "full", "level": 1.4, "keys": true}});
        assert_eq!(Settings::from_json(&v), Settings { mode: Mode::Full, level: 1.0, keys: true });
    }
}
