//! Region: the language, keyboard layout and time zone. First-run setup in the shell picks them and
//! applies them through `os-settings region ...` (cli.rs), so the system is changed by this app's code
//! the way its sections change it: systemd-localed (`localectl`) and systemd-timedated (`timedatectl`),
//! which polkit lets an administrator use without a prompt (/etc/polkit-1/rules.d/50-os-wheel.rules).
//! Every choice is also kept in ~/.config/os/settings.json ("keyboard", "timezone", "lang"), which the
//! session reads: hyprland.lua and os-session take the keyboard layout from there.
use crate::keyboard;
use crate::sys::{config_dir, hypr_eval, merge_json, run_for, settings_path};
use serde_json::{json, Map};
use std::time::Duration;

/// Where `detect` asks for the time zone of this network's address (plain text answers), in order. Only
/// when the user presses DETECT; the searchable list works without it.
pub const DETECT_URLS: [&str; 2] = ["https://ipapi.co/timezone", "https://ipinfo.io/timezone"];

/// An xkb layout list as Hyprland and localectl take it ("us", "tr,us"): lowercase words.
pub fn valid_layout(l: &str) -> bool {
    !l.is_empty() && l.len() <= 64 && l.split(',').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'))
}

/// A tz database name ("UTC", "Europe/Istanbul", "America/Argentina/Buenos_Aires").
pub fn valid_zone(z: &str) -> bool {
    !z.is_empty()
        && z.len() <= 64
        && z.split('/').all(|p| !p.is_empty() && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b)))
}

/// The system locale for a UI language: (code, LANG value).
pub fn locale_for(lang: &str) -> Option<&'static str> {
    match lang {
        "en" => Some("en_US.UTF-8"),
        "tr" => Some("tr_TR.UTF-8"),
        _ => None,
    }
}

fn save(key: &str, value: &str) -> Result<(), String> {
    let mut m = Map::new();
    m.insert(key.into(), json!(value));
    merge_json(&settings_path(), m)
}

/// The keyboard layout: settings.json, the running compositor (and Settings' input.lua when it exists,
/// since it loads after the default and would undo the choice at the next start), then the system's
/// X11 and console keymaps (localectl converts the layout to a console keymap when one matches).
/// The system step needs polkit; a refusal is reported but the session already has the layout.
pub fn set_keyboard(layout: &str) -> Result<(), String> {
    if !valid_layout(layout) {
        return Err(format!("not a keyboard layout: {layout}"));
    }
    save("keyboard", layout)?;
    let live = if config_dir().join("input.lua").exists() {
        keyboard::load().map_err(|e| e.text()).and_then(|mut i| {
            i.layouts = layout.split(',').map(str::to_string).collect();
            keyboard::apply(&i)
        })
    } else {
        hypr_eval(&format!("hl.config({{ input = {{ kb_layout = \"{layout}\" }} }})"))
    };
    if let Err(e) = live {
        log::warn!("[region] keyboard live: {e}");
    }
    run_for("localectl", &["set-x11-keymap", layout], 120).map(|_| ()).map_err(|e| e.text())
}

/// The time zone (the system clock's zone; settings.json keeps the choice).
pub fn set_zone(zone: &str) -> Result<(), String> {
    if !valid_zone(zone) {
        return Err(format!("not a time zone: {zone}"));
    }
    crate::timedate::set_zone(zone).map_err(|e| e.text())?;
    save("timezone", zone)
}

/// The UI language (settings.json "lang") and, when the image generated it, the system locale.
pub fn set_locale(lang: &str) -> Result<(), String> {
    let Some(locale) = locale_for(lang) else { return Err(format!("not a language: {lang}")) };
    crate::sys::save_lang(lang)?;
    let generated = run_for("localectl", &["list-locales"], 10).map_err(|e| e.text())?;
    if !generated.lines().any(|l| l.trim() == locale) {
        // Only the UI switches; the system keeps its locale (locale-gen has not built this one).
        return Ok(());
    }
    run_for("localectl", &["set-locale", &format!("LANG={locale}")], 120).map(|_| ()).map_err(|e| e.text())
}

/// The time zone of this network's address, checked against the tz database; Err when no service
/// answered with a known zone (the caller keeps the list).
pub fn detect() -> Result<String, String> {
    let zones = crate::timedate::zones();
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(5)).build();
    let mut last = String::from("no answer");
    for url in DETECT_URLS {
        match agent.get(url).call().map_err(|e| e.to_string()).and_then(|r| r.into_string().map_err(|e| e.to_string())) {
            Ok(text) => {
                let zone = text.trim().to_string();
                if valid_zone(&zone) && (zones.is_empty() || zones.contains(&zone)) {
                    return Ok(zone);
                }
                last = format!("{url}: unexpected answer");
            }
            Err(e) => last = format!("{url}: {e}"),
        }
    }
    Err(last)
}

/// Runs a `region` command (cli.rs): Ok(stdout line).
pub fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["keyboard", l] => set_keyboard(l).map(|_| l.to_string()),
        ["zone", z] => set_zone(z).map(|_| z.to_string()),
        ["locale", l] => set_locale(l).map(|_| l.to_string()),
        ["detect"] => detect(),
        _ => Err("usage: os-settings region keyboard <layout> | zone <Area/City> | locale <en|tr> | detect".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_and_zones_are_checked_before_anything_runs() {
        for ok in ["us", "tr,us", "de", "latam", "us_intl"] {
            assert!(valid_layout(ok), "{ok}");
        }
        for bad in ["", "US", "us;rm", "tr, us", "us,", "\"us\"", "us }) os.execute(\"x\") --"] {
            assert!(!valid_layout(bad), "{bad}");
        }
        for ok in ["UTC", "Europe/Istanbul", "America/Argentina/Buenos_Aires", "Etc/GMT+3"] {
            assert!(valid_zone(ok), "{ok}");
        }
        for bad in ["", "../etc/passwd", "Europe//Paris", "Europe/Paris\n", "Europe Paris", "/UTC"] {
            assert!(!valid_zone(bad), "{bad}");
        }
        assert_eq!(locale_for("tr"), Some("tr_TR.UTF-8"));
        assert_eq!(locale_for("xx"), None);
        assert!(run(&["nope"]).is_err());
        assert!(run(&["keyboard", "Bad Layout"]).is_err());
    }
}
