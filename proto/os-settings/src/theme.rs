//! The OS look outside the GPUI apps, through `os-theme` (it validates, backs up to ~/attic, writes
//! ~/.config/os/theme.toml and reloads Hyprland, GTK, hypridle …). Colours are not offered one by one:
//! a colour theme is a theme file (os_ui::theme_file: shipped ones and the user's own), and os-theme reads
//! the theme named in settings.json through `os-settings theme-resolve --os-theme` (cli.rs), so the lock
//! screen, the launcher and GTK apps follow the GPUI apps. Picking a theme (`use_theme`) drops the
//! palette overrides an older pick wrote and applies. Sizes, shape and idle times are exposed.
use crate::sys::{run, run_for, CmdErr};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Theme {
    pub values: HashMap<String, String>,
    /// Integer bounds from `os-theme keys`.
    pub ranges: HashMap<String, (i64, i64)>,
}

impl Theme {
    pub fn int(&self, key: &str) -> Option<i64> {
        self.values.get(key).and_then(|v| v.parse().ok())
    }

    pub fn range(&self, key: &str) -> (i64, i64) {
        self.ranges.get(key).copied().unwrap_or((0, 100))
    }
}

pub fn load() -> Result<Theme, CmdErr> {
    Ok(Theme { values: parse_get(&run("os-theme", &["get"])?), ranges: parse_keys(&run("os-theme", &["keys"])?) })
}

/// `KEY=VALUE` lines.
pub fn parse_get(text: &str) -> HashMap<String, String> {
    text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

/// `KEY<TAB>int<TAB>MIN-MAX` lines (other types are skipped).
pub fn parse_keys(text: &str) -> HashMap<String, (i64, i64)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (key, kind, range) = (f.next()?, f.next()?, f.next()?);
            if kind != "int" {
                return None;
            }
            let (a, b) = range.split_once('-')?;
            Some((key.to_string(), (a.parse().ok()?, b.parse().ok()?)))
        })
        .collect()
}

/// Sets one key and applies it (the reload can take a few seconds).
pub fn set(key: &str, value: i64) -> Result<(), CmdErr> {
    run_for("os-theme", &["set", &format!("{key}={value}")], 30).map(|_| ())
}

/// Sets one non-numeric key (e.g. night_start = "sunset" or "21:00") and applies it.
pub fn set_value(key: &str, value: &str) -> Result<(), CmdErr> {
    run_for("os-theme", &["set", &format!("{key}={value}")], 30).map(|_| ())
}

/// One colour theme in the picker.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub name: String,
    pub display: String,
    pub description: Option<String>,
    /// The user's own theme (not shipped).
    pub custom: bool,
    pub family: os_ui::look::Theme,
    pub tokens: os_ui::style::Tokens,
}

/// Every theme with its resolved colours: the built-in ones first, the user's own last (a few small
/// files: cheap enough for the UI thread when the section loads).
pub fn cards() -> Vec<Card> {
    let dirs = os_ui::theme_file::Dirs::system();
    os_ui::theme_file::list(&dirs)
        .into_iter()
        .map(|e| {
            let r = os_ui::theme_file::resolve(&e.name, &dirs);
            Card { name: e.name, display: e.display, description: r.description, custom: e.custom, family: e.family, tokens: r.tokens }
        })
        .collect()
}

/// Makes `name` the colour theme: settings.json, then os-theme applies it to everything outside the GPUI
/// apps, without the palette overrides an older pick (or `os-theme set`) left in ~/.config/os/theme.toml.
pub fn use_theme(name: &str) -> Result<(), String> {
    let r = os_ui::theme_file::resolve(name, &os_ui::theme_file::Dirs::system());
    if r.name != name {
        return Err(format!("not a theme: {name}"));
    }
    crate::prefs::set("theme", serde_json::json!(r.name))?;
    os_ui::look::invalidate();
    let args: Vec<&str> = std::iter::once("unset").chain(os_ui::theme_file::APP_PALETTE_KEYS).collect();
    run_for("os-theme", &args, 30).map(|_| ()).map_err(|e| e.text())
}

/// Drops every user override (backed up first) and applies the shipped look.
pub fn reset() -> Result<(), CmdErr> {
    run_for("os-theme", &["reset"], 30).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_theme_gets_the_palette_the_old_picker_wrote() {
        // The values Settings once wrote with `os-theme set` for each theme: os-theme now resolves them
        // from the theme files (cli.rs `theme-resolve --os-theme`), and they must not move.
        let dirs = os_ui::theme_file::Dirs { shipped: std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../image/rootfs/usr/share/os/themes"), user: None };
        let of = |n: &str| os_ui::theme_file::os_theme_values(&os_ui::theme_file::resolve(n, &dirs));
        let paper = of("paper");
        assert!(paper.contains(&("bg".into(), "#e3e1db".into())));
        assert!(paper.contains(&("gtk_theme".into(), "adw-gtk3".into())));
        assert!(paper.contains(&("raised".into(), "#f7f6f2".into())));
        let graphite = of("graphite");
        assert!(graphite.contains(&("text".into(), "#eceae4".into())));
        assert!(graphite.contains(&("raised".into(), "#262624".into())));
        assert!(graphite.contains(&("key_hover".into(), "#3d3c37".into())));
        assert!(graphite.contains(&("gtk_theme".into(), "adw-gtk3-dark".into())));
        // (action and agent are the theme's own hues for os-theme's editor scheme: never overrides.)
        let keys: Vec<&str> = paper.iter().map(|(k, _)| k.as_str()).filter(|k| !matches!(*k, "action" | "agent")).collect();
        assert_eq!(keys, os_ui::theme_file::APP_PALETTE_KEYS, "a switch unsets exactly the keys a theme gives");
    }

    #[test]
    fn parses_get_and_keys() {
        let v = parse_get("font_size=10\nidle_lock=600\nbroken line\n");
        assert_eq!(v.get("font_size").map(String::as_str), Some("10"));
        assert_eq!(v.len(), 2);
        let r = parse_keys("bg\tcolor\t\nfont_size\tint\t6-24\nidle_lock\tint\t0-86400\n");
        assert_eq!(r.get("font_size"), Some(&(6, 24)));
        assert_eq!(r.get("idle_lock"), Some(&(0, 86400)));
        assert!(!r.contains_key("bg"));
    }
}
