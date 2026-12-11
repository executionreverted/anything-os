//! Interface preferences in ~/.config/os/settings.json, the file the shell, os-ui and the sound engine
//! read: "theme" (a theme folder name: paper | graphite | signal or the user's own, os-ui's colours), "look" (auto | full | lean, os-ui's tier), "reduce_motion",
//! "transition_fx" (the shell's attention cues, os-shell cue.rs; on when absent),
//! "performance" (balanced | turbo, os-ui perf.rs; Hyprland reads it too), "ui_sounds" (quiet | full | off),
//! "ui_sound_level" (0.0..1.0), "key_clicks", "clipboard_history" (os-ctl clip store reads it) and the
//! desktop cleanup the shell runs (keep.rs): "desktop_cleanup" (off | daily | weekly | custom) with
//! "desktop_cleanup_days" for custom, and the dock's dictation (os-shell dictation.rs): "dictation"
//! (on | off; the older auto / local / cloud read as on), "dictation_language" (an os_stt::lang code or
//! "auto"; none = the UI language), "dictation_model" (an os_stt::catalog id, or "custom") and
//! "dictation_custom" (the custom model's path), and
//! the shell's focus sessions (focus.rs): "focus_minutes" (the default length) and "focus_workspace".
//! The dock's companion (os-ui mascot): "companion" (nib | oru | orb) and "companion_bubble" (replies in its
//! speech bubble).
//! The desktop backdrop (os-backdrop scene/): "backdrop_mode" (heartbeat | gradient | aquarium | jellyfish |
//! blob | logo | penguin | spin | stars | constellations | oscilloscope | life | topography | wave | clock |
//! agent), "backdrop_motion" (0..100), "backdrop_palette" (theme | ocean | rose |
//! sunset, the gradient's inks) and "backdrop_tone" (auto | light | dark: white or black ground; auto
//! follows the theme).
//! "panel_opacity" (0.5..1.0, how opaque the shell's panels are; os-ui look.rs reads it).
//! "dock_scale" (0.75..1.5 in steps of 0.05, the dock's size; os-ui look.rs reads it, the shell follows it live).
//! The top bar's optional modules (os-shell bar/more.rs): "bar_bluetooth", "bar_layout", "bar_privacy",
//! "bar_updates", "bar_meter", "bar_clipboard", "bar_capture" (os_ui::barmods).
//! Power: "battery_60hz" (the built-in panel at 60 Hz on battery, os-shell poweractions.rs; off when absent).
//! Writes merge one key and keep every other one.
use crate::sys::{merge_json, read_json, settings_path};
use serde_json::{Map, Value};

pub const LOOKS: [&str; 3] = ["auto", "full", "lean"];
pub const PERFORMANCES: [&str; 2] = ["balanced", "turbo"];
pub const UI_SOUNDS: [&str; 3] = ["quiet", "full", "off"];
pub const DEFAULT_SOUND_LEVEL: f64 = 0.6;
pub const CLEANUPS: [&str; 4] = ["off", "daily", "weekly", "custom"];
/// Custom cleanup: idle days, its bounds and the default.
pub const CLEANUP_DAYS: (u64, u64, u64) = (1, 90, 14);
/// Focus session lengths offered (minutes) and the default (os-shell focus.rs).
pub const FOCUS_LENGTHS: [&str; 3] = ["25", "50", "90"];
pub const FOCUS_DEFAULT: &str = "50";
pub const BACKDROP_MODES: [&str; 16] = [
    "heartbeat",
    "gradient",
    "aquarium",
    "jellyfish",
    "blob",
    "logo",
    "penguin",
    "spin",
    "stars",
    "constellations",
    "oscilloscope",
    "life",
    "topography",
    "wave",
    "clock",
    "agent",
];
pub const BACKDROP_PALETTES: [&str; 4] = ["theme", "ocean", "rose", "sunset"];
pub const BACKDROP_TONES: [&str; 3] = ["auto", "light", "dark"];
pub const BACKDROP_MOTION_DEFAULT: u64 = 50;
/// The shell's attention cues (os-shell cue.rs `KEY`).
pub const TRANSITION_FX: &str = "transition_fx";

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub theme: String,
    pub look: String,
    pub reduce_motion: bool,
    pub transition_fx: bool,
    pub performance: String,
    pub ui_sounds: String,
    pub ui_sound_level: f64,
    pub key_clicks: bool,
    pub clipboard_history: bool,
    pub desktop_cleanup: String,
    pub cleanup_days: u64,
    pub dictation: bool,
    pub dictation_model: String,
    /// "" = follow the UI language.
    pub dictation_language: String,
    /// The custom model file ("" = none).
    pub dictation_custom: String,
    pub focus_minutes: String,
    pub focus_workspace: bool,
    pub companion: String,
    pub companion_bubble: bool,
    pub backdrop_mode: String,
    pub backdrop_motion: u64,
    pub backdrop_palette: String,
    pub backdrop_tone: String,
    /// The shell's panel opacity in percent (settings.json holds it as a share).
    pub panel_opacity: u8,
    /// The dock's size in percent (settings.json holds it as a factor).
    pub dock_scale: u8,
    /// The top bar's optional modules.
    pub bar: os_ui::barmods::BarPrefs,
    pub battery_60hz: bool,
}

pub fn load() -> Prefs {
    let raw = read_json(&settings_path()).unwrap_or(Value::Null);
    let mut p = from_value(&raw);
    theme_backdrop(&mut p, &raw, &os_ui::theme_file::Dirs::system());
    p
}

/// The backdrop rows as drawn: a key settings.json does not set shows the colour theme's `[backdrop]`
/// default (what os-backdrop draws), then the built-in default. Re-run when the theme changes.
pub fn theme_backdrop(p: &mut Prefs, raw: &Value, dirs: &os_ui::theme_file::Dirs) {
    let mut v = raw.clone();
    if let Some(o) = v.as_object_mut() {
        os_ui::theme_file::fill_backdrop_defaults(o, &os_ui::theme_file::resolve(&p.theme, dirs));
    }
    let eff = from_value(&v);
    (p.backdrop_mode, p.backdrop_motion, p.backdrop_palette, p.backdrop_tone) = (eff.backdrop_mode, eff.backdrop_motion, eff.backdrop_palette, eff.backdrop_tone);
}

pub fn from_value(v: &Value) -> Prefs {
    let pick = |key: &str, allowed: &[&str], default: &str| v[key].as_str().filter(|s| allowed.contains(s)).unwrap_or(default).to_string();
    Prefs {
        // Any theme folder's name (the user's own too); Appearance checks it against the list.
        theme: v["theme"].as_str().and_then(os_ui::theme_file::normalize_name).unwrap_or_else(|| "paper".into()),
        look: pick("look", &LOOKS, "auto"),
        reduce_motion: v["reduce_motion"].as_bool().unwrap_or(false),
        transition_fx: v[TRANSITION_FX].as_bool().unwrap_or(true),
        performance: pick("performance", &PERFORMANCES, "balanced"),
        ui_sounds: pick("ui_sounds", &UI_SOUNDS, "quiet"),
        ui_sound_level: v["ui_sound_level"].as_f64().unwrap_or(DEFAULT_SOUND_LEVEL).clamp(0.0, 1.0),
        key_clicks: v["key_clicks"].as_bool().unwrap_or(false),
        clipboard_history: v["clipboard_history"].as_bool().unwrap_or(true),
        desktop_cleanup: pick("desktop_cleanup", &CLEANUPS, "weekly"),
        cleanup_days: v["desktop_cleanup_days"].as_u64().unwrap_or(CLEANUP_DAYS.2).clamp(CLEANUP_DAYS.0, CLEANUP_DAYS.1),
        dictation: v["dictation"].as_str() != Some("off"),
        dictation_model: match v["dictation_model"].as_str() {
            Some("custom") => "custom".to_string(),
            m => os_stt::catalog::chosen(m).id.to_string(),
        },
        dictation_language: v["dictation_language"].as_str().filter(|l| os_stt::lang::is_valid(l)).unwrap_or("").to_string(),
        dictation_custom: v["dictation_custom"].as_str().unwrap_or("").to_string(),
        focus_minutes: v["focus_minutes"]
            .as_u64()
            .map(|m| m.to_string())
            .filter(|m| FOCUS_LENGTHS.contains(&m.as_str()))
            .unwrap_or_else(|| FOCUS_DEFAULT.to_string()),
        focus_workspace: v["focus_workspace"].as_bool().unwrap_or(false),
        companion: os_ui::mascot::Prefs::from_value(v).companion.key().to_string(),
        companion_bubble: os_ui::mascot::Prefs::from_value(v).bubble,
        backdrop_mode: pick("backdrop_mode", &BACKDROP_MODES, "heartbeat"),
        backdrop_motion: v["backdrop_motion"].as_f64().map_or(BACKDROP_MOTION_DEFAULT, |m| m.round().clamp(0.0, 100.0) as u64),
        backdrop_palette: pick("backdrop_palette", &BACKDROP_PALETTES, "theme"),
        backdrop_tone: pick("backdrop_tone", &BACKDROP_TONES, "auto"),
        panel_opacity: os_ui::look::panel_opacity_of(&v[os_ui::look::PANEL_OPACITY_KEY]).unwrap_or(os_ui::look::PANEL_OPACITY_DEFAULT),
        dock_scale: os_ui::look::dock_scale_of(&v[os_ui::look::DOCK_SCALE_KEY]).unwrap_or(os_ui::look::DOCK_SCALE_DEFAULT),
        bar: os_ui::barmods::BarPrefs::from_value(v),
        battery_60hz: v["battery_60hz"].as_bool().unwrap_or(false),
    }
}

/// The settings.json value of a panel opacity in percent: a share, 0.5 to 1.0.
pub fn panel_share(pct: u8) -> f64 {
    f64::from(pct.clamp(os_ui::look::PANEL_OPACITY.0, os_ui::look::PANEL_OPACITY.1)) / 100.0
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

    /// What Settings writes is what the shell reads back (os-ui mascot `Prefs`).
    #[test]
    fn companion_round_trip() {
        let p = from_value(&json!({}));
        assert_eq!((p.companion.as_str(), p.companion_bubble), ("nib", true));
        for c in os_ui::mascot::Companion::ALL {
            for bubble in [true, false] {
                let mut v = Map::new();
                v.insert(os_ui::mascot::KEY.into(), json!(c.key()));
                v.insert(os_ui::mascot::BUBBLE_KEY.into(), json!(bubble));
                let v = Value::Object(v);
                let p = from_value(&v);
                assert_eq!((p.companion.as_str(), p.companion_bubble), (c.key(), bubble));
                assert_eq!(os_ui::mascot::Prefs::from_value(&v), os_ui::mascot::Prefs { companion: c, bubble });
            }
        }
        assert_eq!(from_value(&json!({"companion": "dragon"})).companion, "nib");
    }

    /// The backdrop's keys round-trip, and odd values fall back the way os-backdrop scene/ reads them.
    #[test]
    fn backdrop_rows_show_the_themes_defaults_until_settings_sets_them() {
        let root = std::env::temp_dir().join(format!("os-settings-bd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("user/dusk")).unwrap();
        std::fs::write(root.join("user/dusk/theme.toml"), "extends = \"graphite\"\n[backdrop]\nmode = \"stars\"\nmotion = 20\ntone = \"dark\"\n").unwrap();
        let dirs = os_ui::theme_file::Dirs { shipped: root.join("none"), user: Some(root.join("user")) };
        let raw = json!({"theme": "dusk", "backdrop_motion": 70});
        let mut p = from_value(&raw);
        theme_backdrop(&mut p, &raw, &dirs);
        assert_eq!((p.backdrop_mode.as_str(), p.backdrop_motion, p.backdrop_tone.as_str(), p.backdrop_palette.as_str()), ("stars", 70, "dark", "theme"));
        let raw = json!({"theme": "paper"});
        let mut p = from_value(&raw);
        theme_backdrop(&mut p, &raw, &dirs);
        assert_eq!((p.backdrop_mode.as_str(), p.backdrop_motion), ("heartbeat", 50), "a theme without defaults changes nothing");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn backdrop_round_trip() {
        let p = from_value(&json!({}));
        assert_eq!((p.backdrop_mode.as_str(), p.backdrop_motion, p.backdrop_palette.as_str()), ("heartbeat", 50, "theme"));
        for m in BACKDROP_MODES {
            for (motion, palette) in [(0, "ocean"), (35, "theme"), (100, "sunset")] {
                let p = from_value(&json!({"backdrop_mode": m, "backdrop_motion": motion, "backdrop_palette": palette}));
                assert_eq!((p.backdrop_mode.as_str(), p.backdrop_motion, p.backdrop_palette.as_str()), (m, motion, palette));
            }
        }
        let odd = from_value(&json!({"backdrop_mode": "lava", "backdrop_motion": 400, "backdrop_palette": "neon", "backdrop_tone": "grey"}));
        assert_eq!((odd.backdrop_mode.as_str(), odd.backdrop_motion, odd.backdrop_palette.as_str()), ("heartbeat", 100, "theme"));
        assert_eq!(odd.backdrop_tone, "auto");
        assert_eq!(p.backdrop_tone, "auto", "the tone follows the theme by default");
        for tone in BACKDROP_TONES {
            assert_eq!(from_value(&json!({"backdrop_tone": tone})).backdrop_tone, tone);
        }
    }

    /// The panel opacity Settings writes (a share) is the one os-ui reads back, held in its bounds.
    #[test]
    fn dock_scale_round_trip() {
        use os_ui::look::{dock_scale_factor, DOCK_SCALE, DOCK_SCALE_KEY, DOCK_SCALE_STEP};
        assert_eq!(from_value(&json!({})).dock_scale, 100, "the default size");
        for pct in (DOCK_SCALE.0..=DOCK_SCALE.1).step_by(DOCK_SCALE_STEP as usize) {
            assert_eq!(from_value(&json!({ DOCK_SCALE_KEY: dock_scale_factor(pct) })).dock_scale, pct);
        }
        assert_eq!(from_value(&json!({ DOCK_SCALE_KEY: 3 })).dock_scale, 150);
        assert_eq!(from_value(&json!({ DOCK_SCALE_KEY: "huge" })).dock_scale, 100);
    }

    #[test]
    fn panel_opacity_round_trip() {
        use os_ui::look::{panel_opacity_of, PANEL_OPACITY, PANEL_OPACITY_KEY};
        assert_eq!(from_value(&json!({})).panel_opacity, 100, "opaque by default");
        for pct in (PANEL_OPACITY.0..=PANEL_OPACITY.1).step_by(5) {
            let written = panel_share(pct);
            let v = json!({ PANEL_OPACITY_KEY: written });
            assert_eq!(from_value(&v).panel_opacity, pct);
            assert_eq!(panel_opacity_of(&v[PANEL_OPACITY_KEY]), Some(pct));
            assert!((0.5..=1.0).contains(&written));
        }
        assert_eq!(from_value(&json!({ PANEL_OPACITY_KEY: 0.2 })).panel_opacity, 50);
        assert_eq!(from_value(&json!({ PANEL_OPACITY_KEY: 7 })).panel_opacity, 100);
        assert_eq!(from_value(&json!({ PANEL_OPACITY_KEY: "glass" })).panel_opacity, 100);
        assert_eq!(panel_share(20), 0.5, "the slider cannot write past the range");
    }

    #[test]
    fn defaults_and_bounds() {
        let p = from_value(&json!({}));
        assert_eq!((p.look.as_str(), p.ui_sounds.as_str(), p.ui_sound_level, p.key_clicks, p.reduce_motion), ("auto", "quiet", 0.6, false, false));
        assert_eq!(p.performance, "balanced");
        assert!(p.transition_fx, "transition effects are on by default");
        assert!(!p.battery_60hz, "60 Hz on battery is opt-in");
        assert!(from_value(&json!({"battery_60hz": true})).battery_60hz);
        assert!(!from_value(&json!({TRANSITION_FX: false})).transition_fx);
        assert_eq!(from_value(&json!({"performance": "turbo"})).performance, "turbo");
        assert_eq!(from_value(&json!({"performance": "warp"})).performance, "balanced");
        for k in PERFORMANCES {
            assert!(os_ui::perf::Performance::parse(k).is_some(), "{k} is a mode os-ui knows");
        }
        assert!(p.clipboard_history);
        assert!(!from_value(&json!({"clipboard_history": false})).clipboard_history);
        assert_eq!((p.desktop_cleanup.as_str(), p.cleanup_days), ("weekly", 14));
        let p = from_value(&json!({"desktop_cleanup": "custom", "desktop_cleanup_days": 500}));
        assert_eq!((p.desktop_cleanup.as_str(), p.cleanup_days), ("custom", 90));
        assert_eq!(from_value(&json!({"desktop_cleanup": "hourly"})).desktop_cleanup, "weekly");
        assert!(p.dictation);
        assert_eq!((p.focus_minutes.as_str(), p.focus_workspace), ("50", false));
        let f = from_value(&json!({"focus_minutes": 25, "focus_workspace": true}));
        assert_eq!((f.focus_minutes.as_str(), f.focus_workspace), ("25", true));
        assert_eq!(from_value(&json!({"focus_minutes": 33})).focus_minutes, "50");
        assert_eq!(p.dictation_model, "small-q5_1");
        assert!(!from_value(&json!({"dictation": "off"})).dictation);
        for legacy in ["auto", "local", "cloud", "on"] {
            assert!(from_value(&json!({ "dictation": legacy })).dictation, "{legacy}");
        }
        assert_eq!(from_value(&json!({"dictation_model": "large-v3-turbo-q5_0"})).dictation_model, "large-v3-turbo-q5_0");
        // The old setting held a path; anything not in the catalog is the default.
        assert_eq!(from_value(&json!({"dictation_model": "~/.local/share/whisper/ggml-base.bin"})).dictation_model, "small-q5_1");
    }

    /// What Settings reads for dictation is what os-stt reads back (os_stt::settings has no JSON
    /// library and scans the file itself).
    #[test]
    fn dictation_round_trip() {
        let p = from_value(&json!({}));
        assert_eq!((p.dictation_language.as_str(), p.dictation_custom.as_str()), ("", ""));
        assert_eq!(from_value(&json!({"dictation_model": "custom"})).dictation_model, "custom");
        assert_eq!(from_value(&json!({"dictation_language": "klingon"})).dictation_language, "");
        for code in os_stt::lang::codes() {
            let doc = json!({"theme": "dark", "dictation_language": code, "dictation_model": "custom", "dictation_custom": "/mnt/usb/My \"x\" é.bin", "nested": {"dictation_language": "de"}});
            let p = from_value(&doc);
            assert_eq!((p.dictation_language.as_str(), p.dictation_model.as_str()), (code, "custom"));
            let read = os_stt::settings::parse(&serde_json::to_string_pretty(&doc).unwrap());
            assert_eq!(read.language.as_deref(), Some(code));
            assert_eq!(read.language("tr"), code);
            assert!(read.is_custom());
            assert_eq!(read.custom.as_deref().and_then(|c| c.to_str()), Some(p.dictation_custom.as_str()));
        }
    }

    /// What Settings › Appearance › Top bar writes is what the shell's bar reads back.
    #[test]
    fn bar_modules_round_trip() {
        use os_ui::barmods::{BarModule, BarPrefs};
        assert_eq!(from_value(&json!({})).bar, BarPrefs::default());
        for m in BarModule::ALL {
            let mut v = Map::new();
            v.insert(m.key().into(), json!(!m.default_on()));
            let v = Value::Object(v);
            let p = from_value(&v);
            assert_eq!(p.bar.on(m), !m.default_on(), "{m:?}");
            assert_eq!(p.bar, BarPrefs::from_value(&v));
            assert!(crate::catalog::item(m.key()).is_some(), "{m:?} has a row");
        }
    }

    #[test]
    fn look_and_sound_overrides() {
        let p = from_value(&json!({"look": "lean", "ui_sounds": "loud", "ui_sound_level": 3.0, "key_clicks": true}));
        assert_eq!((p.look.as_str(), p.ui_sounds.as_str(), p.ui_sound_level, p.key_clicks), ("lean", "quiet", 1.0, true));
    }
}
