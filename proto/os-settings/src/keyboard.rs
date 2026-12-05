//! Keyboard and pointer: Hyprland's input options. Read live (`hyprctl -j getoption`, `devices`);
//! written to ~/.config/os/input.lua, which hyprland.lua loads at start, and applied at once with the
//! same `hl.config` call through `hyprctl eval`. Layouts come from xkb's base.lst.
use crate::sys::{config_dir, hypr_eval, run, write_atomic, CmdErr};
use serde_json::Value;

/// Layout switch keys (xkb `grp:` options). "" = none.
pub const SWITCHES: [&str; 5] = ["", "grp:alt_shift_toggle", "grp:win_space_toggle", "grp:ctrl_shift_toggle", "grp:caps_toggle"];

#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub layouts: Vec<String>,
    /// xkb options, comma separated (the switch key is one `grp:` entry).
    pub options: String,
    /// Keys per second.
    pub repeat_rate: i64,
    /// Milliseconds before repeating.
    pub repeat_delay: i64,
    /// Pointer speed, -1.0..1.0.
    pub sensitivity: f64,
    pub natural_scroll: bool,
    pub tp_natural_scroll: bool,
    pub tap_to_click: bool,
    pub dwt: bool,
    /// A touchpad is connected (the touchpad options only show then).
    pub touchpad: bool,
}

impl Input {
    pub fn switch(&self) -> &str {
        self.options.split(',').map(str::trim).find(|o| o.starts_with("grp:")).unwrap_or("")
    }

    /// Options with the switch key replaced (others kept).
    pub fn with_switch(&self, grp: &str) -> String {
        let mut out: Vec<&str> = self.options.split(',').map(str::trim).filter(|o| !o.is_empty() && !o.starts_with("grp:")).collect();
        if !grp.is_empty() {
            out.push(grp);
        }
        out.join(",")
    }

    /// The `hl.config` call for these options (input.lua and the live apply).
    pub fn lua(&self) -> String {
        format!(
            "hl.config({{ input = {{ kb_layout = {}, kb_options = {}, repeat_rate = {}, repeat_delay = {}, sensitivity = {:.2}, natural_scroll = {}, \
             touchpad = {{ natural_scroll = {}, tap_to_click = {}, disable_while_typing = {} }} }} }})",
            lua_str(&self.layouts.join(",")),
            lua_str(&self.options),
            self.repeat_rate,
            self.repeat_delay,
            self.sensitivity,
            self.natural_scroll,
            self.tp_natural_scroll,
            self.tap_to_click,
            self.dwt
        )
    }
}

/// A Lua string literal (layouts and options are plain ASCII words; quotes and backslashes are escaped anyway).
fn lua_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn option(name: &str) -> Result<Value, CmdErr> {
    let out = run("hyprctl", &["-j", "getoption", name])?;
    serde_json::from_str(&out).map_err(|e| CmdErr::Failed(format!("hyprctl getoption {name}: {e}")))
}

fn opt_str(v: &Value) -> String {
    v["str"].as_str().filter(|s| *s != "[[EMPTY]]").unwrap_or("").to_string()
}

fn opt_bool(v: &Value) -> bool {
    v["bool"].as_bool().or_else(|| v["int"].as_i64().map(|i| i != 0)).unwrap_or(false)
}

pub fn load() -> Result<Input, CmdErr> {
    let devices: Value = serde_json::from_str(&run("hyprctl", &["-j", "devices"])?).unwrap_or(Value::Null);
    let touchpad = devices["mice"].as_array().into_iter().flatten().any(|m| {
        let n = m["name"].as_str().unwrap_or("").to_lowercase();
        n.contains("touchpad") || n.contains("trackpad")
    });
    Ok(Input {
        layouts: opt_str(&option("input:kb_layout")?).split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect(),
        options: opt_str(&option("input:kb_options")?),
        repeat_rate: option("input:repeat_rate")?["int"].as_i64().unwrap_or(25),
        repeat_delay: option("input:repeat_delay")?["int"].as_i64().unwrap_or(600),
        sensitivity: option("input:sensitivity")?["float"].as_f64().unwrap_or(0.0),
        natural_scroll: opt_bool(&option("input:natural_scroll")?),
        tp_natural_scroll: opt_bool(&option("input:touchpad:natural_scroll")?),
        tap_to_click: opt_bool(&option("input:touchpad:tap-to-click")?),
        dwt: opt_bool(&option("input:touchpad:disable_while_typing")?),
        touchpad,
    })
}

/// Saves input.lua (and the layouts as settings.json "keyboard", which os-session hands the rest of the
/// session), then applies the same call live.
pub fn apply(i: &Input) -> Result<(), String> {
    let text = format!("-- Keyboard and pointer, written by Settings. hyprland.lua loads this file at start.\n{}\n", i.lua());
    write_atomic(&config_dir().join("input.lua"), &text)?;
    if !i.layouts.is_empty() {
        let mut m = serde_json::Map::new();
        m.insert("keyboard".into(), serde_json::json!(i.layouts.join(",")));
        crate::sys::merge_json(&crate::sys::settings_path(), m)?;
    }
    hypr_eval(&i.lua())
}

/// (code, name) of every xkb layout, in base.lst order.
pub fn layout_names() -> Vec<(String, String)> {
    std::fs::read_to_string("/usr/share/X11/xkb/rules/base.lst").map(|t| parse_layouts(&t)).unwrap_or_default()
}

pub fn parse_layouts(text: &str) -> Vec<(String, String)> {
    let mut on = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with('!') {
            on = line.trim() == "! layout";
            continue;
        }
        if !on {
            continue;
        }
        let l = line.trim();
        if let Some((code, name)) = l.split_once(char::is_whitespace) {
            out.push((code.to_string(), name.trim().to_string()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Input {
        Input {
            layouts: vec!["tr".into(), "us".into()],
            options: "caps:escape,grp:alt_shift_toggle".into(),
            repeat_rate: 25,
            repeat_delay: 600,
            sensitivity: -0.25,
            natural_scroll: false,
            tp_natural_scroll: true,
            tap_to_click: true,
            dwt: true,
            touchpad: false,
        }
    }

    #[test]
    fn switch_key_is_one_option() {
        let i = sample();
        assert_eq!(i.switch(), "grp:alt_shift_toggle");
        assert_eq!(i.with_switch("grp:caps_toggle"), "caps:escape,grp:caps_toggle");
        assert_eq!(i.with_switch(""), "caps:escape");
    }

    #[test]
    fn lua_call() {
        let l = sample().lua();
        assert!(l.starts_with("hl.config({ input = { kb_layout = \"tr,us\", kb_options = \"caps:escape,grp:alt_shift_toggle\""));
        assert!(l.contains("sensitivity = -0.25"));
        assert!(l.contains("touchpad = { natural_scroll = true, tap_to_click = true, disable_while_typing = true }"));
        assert_eq!(lua_str("a\"b"), "\"a\\\"b\"");
    }

    #[test]
    fn layouts_section_only() {
        let t = "! model\n  pc105  Generic\n\n! layout\n  us              English (US)\n  tr              Turkish\n\n! variant\n  intl  us: English (intl)\n";
        assert_eq!(parse_layouts(t), vec![("us".to_string(), "English (US)".to_string()), ("tr".to_string(), "Turkish".to_string())]);
    }
}
