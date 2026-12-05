//! The OS look outside the GPUI apps, through `os-theme` (it validates, backs up to ~/attic, writes
//! ~/.config/os/theme.toml and reloads Hyprland, GTK, hypridle …). Colours are not offered one by one:
//! picking a colour theme (Paper, Graphite, Signal) writes its whole palette (`set_palette`), so the
//! lock screen, the launcher and GTK apps follow the GPUI apps. Sizes, shape and idle times are exposed.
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

/// The os-theme palette keys for a colour theme: the os-ui tokens, so everything outside the GPUI
/// apps (lock screen, fuzzel, GTK) matches them. `accent` is the alarm red, as in the shipped file.
pub fn palette(theme: os_ui::look::Theme) -> Vec<(&'static str, String)> {
    let t = os_ui::style::tokens_of(theme);
    let hex = |c: u32| format!("#{c:06x}");
    vec![
        ("bg", hex(t.desk)),
        ("tile", hex(t.panel)),
        ("edge", hex(t.seam)),
        ("edge_lit", hex(t.seam_lit)),
        ("key", hex(t.well)),
        ("key_hover", hex(t.well_hover)),
        ("raised", hex(os_ui::kit::solid_card(theme))),
        ("text", hex(t.ink)),
        ("muted", hex(t.ink2)),
        ("faint", hex(t.ink3)),
        ("accent", hex(t.needs)),
        ("gtk_theme", if theme.is_light() { "adw-gtk3" } else { "adw-gtk3-dark" }.to_string()),
    ]
}

/// Writes a colour theme's palette and applies it (one os-theme run, one reload).
pub fn set_palette(theme: os_ui::look::Theme) -> Result<(), CmdErr> {
    let args: Vec<String> = std::iter::once("set".to_string()).chain(palette(theme).into_iter().map(|(k, v)| format!("{k}={v}"))).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run_for("os-theme", &args, 30).map(|_| ())
}

/// Drops every user override (backed up first) and applies the shipped look.
pub fn reset() -> Result<(), CmdErr> {
    run_for("os-theme", &["reset"], 30).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_follow_the_tokens() {
        let paper = palette(os_ui::look::Theme::Paper);
        assert!(paper.contains(&("bg", "#e3e1db".to_string())));
        assert!(paper.contains(&("gtk_theme", "adw-gtk3".to_string())));
        let graphite = palette(os_ui::look::Theme::Graphite);
        assert!(graphite.contains(&("text", "#eceae4".to_string())));
        // os-files' raised pane and hovered key, for GTK (the text editor's view and header keys).
        assert!(paper.contains(&("raised", "#f7f6f2".to_string())));
        assert!(graphite.contains(&("raised", "#262624".to_string())));
        assert!(graphite.contains(&("key_hover", "#3d3c37".to_string())));
        assert!(graphite.contains(&("gtk_theme", "adw-gtk3-dark".to_string())));
        assert!(paper.iter().all(|(k, v)| *k == "gtk_theme" || (v.len() == 7 && v.starts_with('#'))));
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
