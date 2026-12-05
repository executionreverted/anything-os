//! The OS's keyboard shortcuts as data, shared by Settings (the shortcuts editor), the agent's tools
//! (os-mcp) and the shell's shortcuts sheet (labels, keycaps).
//!
//! The system table is /etc/os/hypr/binds.lua: Hyprland's config runs it, and everything else reads it
//! here as data (one action per line: `id`, default `keys`, `each`, flags). The user's changes are
//! ~/.config/os/keybinds.json, applied on top by binds.lua:
//!
//! ```json
//! { "binds": { "apps.terminal": ["SUPER + T"], "window.close": "none", "workspace.go": ["SUPER + ALT"] },
//!   "custom": [ { "name": "Notes", "keys": "SUPER + N", "command": "mousepad" },
//!               { "name": "Clipboard", "keys": "SUPER + ALT + V", "osctl": "launcher clipboard" },
//!               { "name": "Summary", "keys": "SUPER + Y", "ask": "Summarize my day" } ] }
//! ```
//!
//! An entry in `binds` replaces that action's keys ("none" or [] unbinds it); for an action with `each`
//! (workspaces 1-9, arrows, a mouse button) the keys are modifiers only. Writing goes through
//! [`User::save`] and [`reload`] (`hyprctl reload` applies it live).
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The system table.
pub const SYSTEM_TABLE: &str = "/etc/os/hypr/binds.lua";

/// Groups in the order they are shown.
pub const GROUPS: [&str; 7] = ["apps", "window", "workspace", "media", "capture", "system", "custom"];

// ---------------------------------------------------------------------------------------------
// Combinations

pub const SHIFT: u8 = 1;
pub const CTRL: u8 = 4;
pub const ALT: u8 = 8;
pub const SUPER: u8 = 64;
/// Modifier names in the order they are pressed (Hyprland's modmask bits).
const MODS: [(u8, &str); 4] = [(SUPER, "SUPER"), (CTRL, "CTRL"), (ALT, "ALT"), (SHIFT, "SHIFT")];

/// Why a combination cannot be used.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    UnknownKey(String),
    TwoKeys,
    NoKey,
    /// Modifiers only were expected (an action over a set of keys) but a key was given.
    ModifiersOnly,
    /// A plain key (letters, digits, Enter...) without Super, Ctrl or Alt would break typing.
    NeedsModifier,
    UnknownAction(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::UnknownKey(k) => write!(f, "unknown key \"{k}\" (use xkb key names such as Q, Return, comma, F5, XF86AudioPlay)"),
            Problem::TwoKeys => f.write_str("a combination has one key and any number of modifiers"),
            Problem::NoKey => f.write_str("the combination has no key"),
            Problem::ModifiersOnly => f.write_str("this action takes modifiers only (e.g. \"SUPER + ALT\"); its keys are fixed"),
            Problem::NeedsModifier => f.write_str("add SUPER, CTRL or ALT: a plain key would stop working for typing"),
            Problem::UnknownAction(id) => write!(f, "no shortcut action \"{id}\""),
        }
    }
}

/// Modifiers and one key ("" for an entry that is modifiers only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combo {
    pub mods: u8,
    pub key: String,
}

fn mod_bit(word: &str) -> Option<u8> {
    Some(match word.to_ascii_uppercase().as_str() {
        "SUPER" | "MOD4" | "WIN" | "LOGO" => SUPER,
        "CTRL" | "CONTROL" => CTRL,
        "ALT" | "MOD1" => ALT,
        "SHIFT" => SHIFT,
        _ => return None,
    })
}

/// Named keys in their xkb spelling (matched case-insensitively).
const NAMED: &[&str] = &[
    "Return", "Space", "Tab", "Escape", "BackSpace", "Delete", "Insert", "Home", "End", "Prior", "Next", "Page_Up", "Page_Down", "left", "right", "up",
    "down", "Print", "Pause", "Scroll_Lock", "Menu", "comma", "period", "slash", "backslash", "minus", "equal", "plus", "asterisk", "semicolon",
    "apostrophe", "grave", "bracketleft", "bracketright", "less", "quotedbl", "ccedilla", "scedilla", "gbreve", "udiaeresis", "odiaeresis", "idotless",
];

/// The key in the spelling Hyprland and this table use.
pub fn canon_key(raw: &str) -> Result<String, Problem> {
    let k = raw.trim();
    let alnum = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(k.to_ascii_uppercase());
    }
    if let Some(n) = k.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=35).contains(n)) {
        return Ok(format!("F{n}"));
    }
    if k.len() > 4 && k[..4].eq_ignore_ascii_case("XF86") && alnum(&k[4..]) {
        return Ok(format!("XF86{}", &k[4..]));
    }
    for prefix in ["mouse:", "code:"] {
        if k.len() > prefix.len() && k[..prefix.len()].eq_ignore_ascii_case(prefix) && k[prefix.len()..].chars().all(|c| c.is_ascii_digit()) {
            return Ok(format!("{prefix}{}", &k[prefix.len()..]));
        }
    }
    let alias = match k.to_ascii_lowercase().as_str() {
        "enter" => Some("Return"),
        "esc" => Some("Escape"),
        "pageup" => Some("Prior"),
        "pagedown" => Some("Next"),
        _ => None,
    };
    alias.or_else(|| NAMED.iter().copied().find(|n| n.eq_ignore_ascii_case(k))).map(str::to_string).ok_or_else(|| Problem::UnknownKey(k.to_string()))
}

/// Keys that may be shortcuts on their own (they type nothing).
pub fn standalone(key: &str) -> bool {
    key.starts_with("XF86")
        || ["Print", "Pause", "Scroll_Lock", "Menu"].contains(&key)
        || key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).is_some()
}

impl Combo {
    fn words(text: &str) -> Result<(u8, Option<String>), Problem> {
        let mut mods = 0;
        let mut key = None;
        for part in text.split('+').map(str::trim) {
            if part.is_empty() {
                continue;
            }
            match mod_bit(part) {
                Some(bit) => mods |= bit,
                None if key.is_some() => return Err(Problem::TwoKeys),
                None => key = Some(canon_key(part)?),
            }
        }
        Ok((mods, key))
    }

    /// "MODS + KEY" in any case and spacing.
    pub fn parse(text: &str) -> Result<Combo, Problem> {
        match Self::words(text)? {
            (mods, Some(key)) => Ok(Combo { mods, key }),
            _ => Err(Problem::NoKey),
        }
    }

    /// Modifiers only ("SUPER + SHIFT").
    pub fn parse_mods(text: &str) -> Result<Combo, Problem> {
        match Self::words(text)? {
            (mods, None) if mods != 0 => Ok(Combo { mods, key: String::new() }),
            (_, None) => Err(Problem::NeedsModifier),
            _ => Err(Problem::ModifiersOnly),
        }
    }

    pub fn with_key(&self, key: &str) -> Combo {
        Combo { mods: self.mods, key: key.to_string() }
    }

    /// The modifier names, in order.
    pub fn mod_names(&self) -> Vec<&'static str> {
        MODS.iter().filter(|(bit, _)| self.mods & bit != 0).map(|(_, n)| *n).collect()
    }

    /// Usable as a shortcut: plain typing keys need Super, Ctrl or Alt.
    pub fn check(&self) -> Result<(), Problem> {
        if self.key.starts_with("mouse:") || !standalone(&self.key) {
            if self.mods & !SHIFT == 0 {
                return Err(Problem::NeedsModifier);
            }
        }
        Ok(())
    }

    /// The same keys (key names compare case-insensitively).
    pub fn same(&self, other: &Combo) -> bool {
        self.mods == other.mods && self.key.eq_ignore_ascii_case(&other.key)
    }
}

impl fmt::Display for Combo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = self.mod_names();
        if !self.key.is_empty() {
            parts.push(&self.key);
        }
        f.write_str(&parts.join(" + "))
    }
}

/// A key as a keycap reads it.
pub fn cap(key: &str) -> String {
    let known = match key {
        "Return" => "ENTER",
        "space" | "Space" => "SPACE",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "minus" => "-",
        "equal" => "=",
        "plus" => "+",
        "asterisk" => "*",
        "semicolon" => ";",
        "apostrophe" => "'",
        "grave" => "`",
        "bracketleft" => "[",
        "bracketright" => "]",
        "less" => "<",
        "quotedbl" => "\"",
        "ccedilla" => "Ç",
        "scedilla" => "Ş",
        "gbreve" => "Ğ",
        "udiaeresis" => "Ü",
        "odiaeresis" => "Ö",
        "idotless" => "I",
        "Escape" => "ESC",
        "Tab" => "TAB",
        "BackSpace" => "⌫",
        "Prior" | "Page_Up" => "PG UP",
        "Next" | "Page_Down" => "PG DN",
        "left" | "Left" => "←",
        "right" | "Right" => "→",
        "up" | "Up" => "↑",
        "down" | "Down" => "↓",
        "Print" => "PRINT",
        // The two keys right of 0, bound by key code (Omarchy's resize keys); US legends.
        "code:20" => "-",
        "code:21" => "=",
        // The key left of 1 (` on US, " on Turkish Q), by key code like Omarchy's resize keys.
        "code:49" => "`",
        "mouse:272" => "LMB",
        "mouse:273" => "RMB",
        "mouse:274" => "MMB",
        "XF86AudioRaiseVolume" => "VOL+",
        "XF86AudioLowerVolume" => "VOL−",
        "XF86AudioMute" => "MUTE",
        "XF86AudioMicMute" => "MIC",
        "XF86MonBrightnessUp" => "BRIGHT+",
        "XF86MonBrightnessDown" => "BRIGHT−",
        "XF86AudioPlay" => "PLAY",
        "XF86AudioPause" => "PAUSE",
        "XF86AudioNext" => "NEXT",
        "XF86AudioPrev" => "PREV",
        other => return other.strip_prefix("XF86").unwrap_or(other).to_uppercase(),
    };
    known.to_string()
}

// ---------------------------------------------------------------------------------------------
// The system table

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    /// "group.name".
    pub id: String,
    /// Default entries: combinations, or modifiers only for an action with `each`.
    pub keys: Vec<String>,
    /// The key set an entry's modifiers are bound over: "digits", "arrows" or one key.
    pub each: Option<String>,
    /// The window switcher: each combination also binds itself with Shift (backwards).
    pub switch: bool,
    pub repeating: bool,
    pub locked: bool,
    pub mouse: bool,
}

impl Action {
    pub fn group(&self) -> &str {
        self.id.split_once('.').map_or("", |(g, _)| g)
    }

    /// Entries are modifiers only (the keys are fixed).
    pub fn modifiers_only(&self) -> bool {
        self.each.is_some()
    }

    /// The fixed keys of an action with `each`.
    pub fn each_keys(&self) -> Vec<String> {
        match self.each.as_deref() {
            Some("digits") => (1..=9).map(|i| i.to_string()).collect(),
            Some("arrows") => ["left", "right", "up", "down"].map(String::from).to_vec(),
            Some(k) => vec![k.to_string()],
            None => Vec::new(),
        }
    }

    /// The fixed keys as one keycap ("1–9", "← → ↑ ↓", "LMB").
    pub fn each_cap(&self) -> String {
        match self.each.as_deref() {
            Some("digits") => "1–9".into(),
            Some("arrows") => "← → ↑ ↓".into(),
            Some(k) => cap(k),
            None => String::new(),
        }
    }

    /// An entry for this action in canonical form, checked.
    pub fn entry(&self, text: &str) -> Result<String, Problem> {
        if self.modifiers_only() {
            let c = Combo::parse_mods(text)?;
            c.with_key(&self.each_keys().first().cloned().unwrap_or_default()).check()?;
            Ok(c.to_string())
        } else {
            let c = Combo::parse(text)?;
            c.check()?;
            if self.switch && c.mods & !SHIFT == 0 {
                return Err(Problem::NeedsModifier);
            }
            Ok(c.to_string())
        }
    }

    /// The combinations one entry really binds.
    pub fn expand(&self, entry: &str) -> Vec<Combo> {
        if self.modifiers_only() {
            let Ok(m) = Combo::parse_mods(entry) else { return Vec::new() };
            return self.each_keys().iter().map(|k| m.with_key(k)).collect();
        }
        let Ok(c) = Combo::parse(entry) else { return Vec::new() };
        let mut out = vec![c.clone()];
        if self.switch && c.mods & SHIFT == 0 {
            out.push(Combo { mods: c.mods | SHIFT, key: c.key });
        }
        out
    }
}

fn str_field(line: &str, name: &str) -> Option<String> {
    let start = line.find(&format!(" {name} = \""))? + name.len() + 5;
    let len = line[start..].find('"')?;
    Some(line[start..start + len].to_string())
}

fn list_field(line: &str, name: &str) -> Vec<String> {
    let Some(start) = line.find(&format!(" {name} = {{")) else { return Vec::new() };
    let rest = &line[start + name.len() + 5..];
    let body = &rest[..rest.find('}').unwrap_or(rest.len())];
    body.split('"').skip(1).step_by(2).map(str::to_string).collect()
}

fn flag(line: &str, name: &str) -> bool {
    line.contains(&format!(" {name} = true"))
}

/// The actions of the system table (binds.lua), in order.
pub fn parse_table(text: &str) -> Vec<Action> {
    text.lines()
        .map(str::trim)
        .filter(|l| l.starts_with("{ id = \""))
        .filter_map(|l| {
            let id = str_field(l, "id")?;
            let each = str_field(l, "each");
            let keys = list_field(l, "keys")
                .into_iter()
                .map(|k| {
                    let c = if each.is_some() { Combo::parse_mods(&k) } else { Combo::parse(&k) };
                    c.map(|c| c.to_string()).unwrap_or(k)
                })
                .collect();
            Some(Action { id, keys, each, switch: flag(l, "switch"), repeating: flag(l, "repeating"), locked: flag(l, "locked"), mouse: flag(l, "mouse") })
        })
        .collect()
}

pub fn load_table() -> Result<Vec<Action>, String> {
    let text = std::fs::read_to_string(SYSTEM_TABLE).map_err(|e| format!("{SYSTEM_TABLE}: {e}"))?;
    let actions = parse_table(&text);
    if actions.is_empty() {
        return Err(format!("{SYSTEM_TABLE}: no shortcuts in it"));
    }
    Ok(actions)
}

// ---------------------------------------------------------------------------------------------
// The user's file

/// What a custom shortcut does.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    /// A shell command.
    Command(String),
    /// An os-ctl verb with its arguments ("launcher clipboard").
    OsCtl(String),
    /// A prompt for the OS agent.
    Ask(String),
}

impl Run {
    /// The key in keybinds.json: "command", "osctl" or "ask".
    pub fn kind(&self) -> &'static str {
        match self {
            Run::Command(_) => "command",
            Run::OsCtl(_) => "osctl",
            Run::Ask(_) => "ask",
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Run::Command(s) | Run::OsCtl(s) | Run::Ask(s) => s,
        }
    }

    pub fn from_kind(kind: &str, text: String) -> Option<Run> {
        Some(match kind {
            "command" => Run::Command(text),
            "osctl" => Run::OsCtl(text),
            "ask" => Run::Ask(text),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Custom {
    pub name: String,
    /// One combination ("" = not bound).
    pub keys: String,
    pub run: Run,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct User {
    /// Action id -> its entries (empty = unbound).
    pub binds: BTreeMap<String, Vec<String>>,
    pub custom: Vec<Custom>,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn user_path() -> PathBuf {
    home().join(".config/os/keybinds.json")
}

impl User {
    pub fn from_json(v: &Value) -> User {
        let binds = v["binds"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, keys)| {
                let keys = match keys {
                    Value::String(s) if s == "none" => Vec::new(),
                    Value::String(s) => vec![s.clone()],
                    Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                    _ => return None,
                };
                Some((id.clone(), keys))
            })
            .collect();
        let custom = v["custom"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                let run = ["command", "osctl", "ask"].iter().find_map(|k| c[*k].as_str().and_then(|t| Run::from_kind(k, t.to_string())))?;
                Some(Custom { name: c["name"].as_str().unwrap_or("").to_string(), keys: c["keys"].as_str().unwrap_or("").to_string(), run })
            })
            .collect();
        User { binds, custom }
    }

    pub fn to_json(&self) -> Value {
        let binds: Map<String, Value> = self.binds.iter().map(|(id, keys)| (id.clone(), if keys.is_empty() { json!("none") } else { json!(keys) })).collect();
        let custom: Vec<Value> = self
            .custom
            .iter()
            .map(|c| {
                let mut m = Map::new();
                m.insert("name".into(), json!(c.name));
                m.insert("keys".into(), json!(c.keys));
                m.insert(c.run.kind().into(), json!(c.run.text()));
                Value::Object(m)
            })
            .collect();
        json!({ "binds": binds, "custom": custom })
    }

    /// The user's file (missing or unreadable: no changes).
    pub fn load() -> User {
        std::fs::read_to_string(user_path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|v| User::from_json(&v)).unwrap_or_default()
    }

    /// Writes the file atomically (removes it when there are no changes).
    pub fn save(&self) -> Result<(), String> {
        let path = user_path();
        if self.binds.is_empty() && self.custom.is_empty() {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", path.display())),
                _ => Ok(()),
            };
        }
        let dir = path.parent().ok_or("no config folder")?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = dir.join(".keybinds.json.tmp");
        let text = serde_json::to_string_pretty(&self.to_json()).map_err(|e| e.to_string())? + "\n";
        std::fs::File::create(&tmp).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

// ---------------------------------------------------------------------------------------------
// The table with the user's changes

/// Something that has keys: a system action (by id) or a custom shortcut (by index).
#[derive(Clone, Debug, PartialEq)]
pub enum Owner {
    Action(String),
    Custom(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shortcuts {
    pub actions: Vec<Action>,
    pub user: User,
}

impl Shortcuts {
    pub fn load() -> Result<Shortcuts, String> {
        Ok(Shortcuts { actions: load_table()?, user: User::load() })
    }

    pub fn action(&self, id: &str) -> Option<&Action> {
        self.actions.iter().find(|a| a.id == id)
    }

    /// The entries an action binds now (the user's, else the defaults).
    pub fn keys(&self, id: &str) -> Vec<String> {
        match self.user.binds.get(id) {
            Some(k) => k.clone(),
            None => self.action(id).map(|a| a.keys.clone()).unwrap_or_default(),
        }
    }

    /// The user changed this action's keys.
    pub fn changed(&self, id: &str) -> bool {
        self.user.binds.contains_key(id)
    }

    /// Sets an action's entries (checked; [] unbinds). Back to the defaults drops the user's entry.
    pub fn set(&mut self, id: &str, entries: &[String]) -> Result<(), Problem> {
        let a = self.action(id).ok_or_else(|| Problem::UnknownAction(id.to_string()))?;
        let mut keys: Vec<String> = Vec::new();
        for e in entries {
            let e = a.entry(e)?;
            if !keys.contains(&e) {
                keys.push(e);
            }
        }
        if keys == a.keys {
            self.user.binds.remove(id);
        } else {
            self.user.binds.insert(id.to_string(), keys);
        }
        Ok(())
    }

    pub fn reset(&mut self, id: &str) {
        self.user.binds.remove(id);
    }

    /// Every system action back to its defaults (custom shortcuts stay).
    pub fn reset_all(&mut self) {
        self.user.binds.clear();
    }

    /// Everything that has keys, system actions first.
    pub fn owners(&self) -> Vec<Owner> {
        self.actions.iter().map(|a| Owner::Action(a.id.clone())).chain((0..self.user.custom.len()).map(Owner::Custom)).collect()
    }

    /// An owner's entries.
    pub fn entries(&self, owner: &Owner) -> Vec<String> {
        match owner {
            Owner::Action(id) => self.keys(id),
            Owner::Custom(i) => self.user.custom.get(*i).map(|c| c.keys.clone()).filter(|k| !k.is_empty()).into_iter().collect(),
        }
    }

    /// The combinations one entry of `owner` binds.
    pub fn expand(&self, owner: &Owner, entry: &str) -> Vec<Combo> {
        match owner {
            Owner::Action(id) => self.action(id).map(|a| a.expand(entry)).unwrap_or_default(),
            Owner::Custom(_) => Combo::parse(entry).into_iter().collect(),
        }
    }

    /// Who else already binds one of the combinations `entry` would bind for `target`: each owner
    /// with its colliding entry.
    pub fn conflicts(&self, target: &Owner, entry: &str) -> Vec<(Owner, String)> {
        let mine = self.expand(target, entry);
        let mut out = Vec::new();
        for o in self.owners().into_iter().filter(|o| o != target) {
            for theirs in self.entries(&o) {
                if self.expand(&o, &theirs).iter().any(|c| mine.iter().any(|m| m.same(c))) {
                    out.push((o.clone(), theirs));
                }
            }
        }
        out
    }

    /// Replaces (`to` = Some) or removes one entry of an owner.
    pub fn replace(&mut self, owner: &Owner, entry: &str, to: Option<&str>) -> Result<(), Problem> {
        match owner {
            Owner::Action(id) => {
                let mut keys = self.keys(id);
                match (keys.iter().position(|k| k == entry), to) {
                    (Some(i), Some(t)) => keys[i] = t.to_string(),
                    (Some(i), None) => {
                        keys.remove(i);
                    }
                    (None, Some(t)) => keys.push(t.to_string()),
                    (None, None) => {}
                }
                self.set(id, &keys)
            }
            Owner::Custom(i) => {
                let keys = match to {
                    Some(t) => {
                        let c = Combo::parse(t)?;
                        c.check()?;
                        c.to_string()
                    }
                    None => String::new(),
                };
                if let Some(c) = self.user.custom.get_mut(*i) {
                    c.keys = keys;
                }
                Ok(())
            }
        }
    }

    /// Two owners can trade entries when both take the same kind (modifiers only or whole combinations).
    pub fn can_swap(&self, a: &Owner, b: &Owner) -> bool {
        let mods_only = |o: &Owner| matches!(o, Owner::Action(id) if self.action(id).is_some_and(Action::modifiers_only));
        mods_only(a) == mods_only(b)
    }

    /// An owner's label in the UI language.
    pub fn label(&self, owner: &Owner, tr: bool) -> String {
        match owner {
            Owner::Action(id) => label(id, tr),
            Owner::Custom(i) => self.user.custom.get(*i).map(|c| c.name.clone()).unwrap_or_default(),
        }
    }

    /// A custom shortcut, checked.
    pub fn add_custom(&mut self, name: &str, keys: &str, run: Run) -> Result<(), Problem> {
        let keys = if keys.trim().is_empty() {
            String::new()
        } else {
            let c = Combo::parse(keys)?;
            c.check()?;
            c.to_string()
        };
        self.user.custom.push(Custom { name: name.trim().to_string(), keys, run });
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Applying

fn hyprctl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("hyprctl").args(args).stdin(Stdio::null()).output().map_err(|e| format!("hyprctl: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(text)
    } else {
        Err(if text.is_empty() { String::from_utf8_lossy(&out.stderr).trim().to_string() } else { text })
    }
}

/// Reloads Hyprland's config so the shortcuts apply now. A bind Hyprland refused comes back as the error.
pub fn reload() -> Result<(), String> {
    hyprctl(&["reload"])?;
    let errors = hyprctl(&["configerrors"]).unwrap_or_default();
    match errors.lines().find(|l| l.contains("bind")) {
        Some(l) => Err(l.trim().to_string()),
        None => Ok(()),
    }
}

/// Settings records a combination: while on, Hyprland is in the os-record submap (binds.lua), so the
/// keys reach Settings instead of running the actions that have them.
pub fn recording(on: bool) {
    let submap = if on { "os-record" } else { "reset" };
    let _ = hyprctl(&["dispatch", &format!("hl.dsp.submap(\"{submap}\")")]);
}

// ---------------------------------------------------------------------------------------------
// Labels (en, tr)

fn pair(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "apps.terminal" => ("Terminal", "Terminal"),
        "apps.browser" => ("Browser", "Tarayıcı"),
        "apps.files" => ("Files", "Dosyalar"),
        "apps.launcher" => ("App launcher", "Uygulama başlatıcı"),
        "apps.settings" => ("Shell settings", "Kabuk ayarları"),
        "apps.keys" => ("Keyboard shortcuts", "Klavye kısayolları"),
        "apps.tiles" => ("Add a tile from the catalog", "Katalogdan karo ekle"),
        "apps.conversations" => ("Recent conversations with the agent", "Ajanla son konuşmalar"),
        "capture.ask" => ("Ask about the selection or a region", "Seçimi ya da bir alanı sor"),
        "capture.shot_region" => ("Screenshot of a region", "Bir alanın ekran görüntüsü"),
        "capture.shot_full" => ("Screenshot of the screen", "Ekranın görüntüsü"),
        "capture.shot_window" => ("Screenshot of the active window", "Etkin pencerenin görüntüsü"),
        "capture.record" => ("Start or stop recording the screen", "Ekran kaydını başlat ya da durdur"),
        "capture.clipboard" => ("Clipboard history", "Pano geçmişi"),
        "capture.emoji" => ("Emoji and symbols", "Emoji ve semboller"),
        "window.close" => ("Close window", "Pencereyi kapat"),
        "window.fullscreen" => ("Fullscreen", "Tam ekran"),
        "window.maximize" => ("Maximize", "Ekranı kapla"),
        "window.float" => ("Float or tile", "Yüzdür ya da döşe"),
        "window.split" => ("Turn the split", "Bölmeyi döndür"),
        "window.pseudo" => ("Keep the window's own size in its tile", "Pencere döşemede kendi boyunda kalsın"),
        "window.focus" => ("Move focus", "Odağı taşı"),
        "window.move" => ("Move or swap window", "Pencereyi taşı ya da yer değiştir"),
        "window.resize" => ("Resize window", "Pencereyi boyutlandır"),
        "window.narrower" => ("Narrower", "Daralt"),
        "window.wider" => ("Wider", "Genişlet"),
        "window.shorter" => ("Shorter", "Kısalt"),
        "window.taller" => ("Taller", "Uzat"),
        "window.minimize" => ("Minimize to the shelf", "Rafa küçült"),
        "window.pin" => ("Pin to all workspaces", "Tüm çalışma alanlarına sabitle"),
        "window.to_scratchpad" => ("Move window to the scratchpad", "Pencereyi karalama alanına taşı"),
        "apps.scratchpad" => ("Drop-down terminal (scratchpad)", "Açılır terminal (karalama alanı)"),
        "workspace.overview" => ("Overview of workspaces", "Çalışma alanlarına genel bakış"),
        "workspace.list" => ("Workspace list: a digit switches", "Çalışma alanı listesi: rakam geçer"),
        "workspace.scrub_back" => ("Tape: rewind the desktop a change at a time (hold)", "Kayıt: masaüstünü değişiklik değişiklik geri sar (basılı tut)"),
        "workspace.scrub_forward" => ("Tape: wind the desktop forward (hold)", "Kayıt: masaüstünü ileri sar (basılı tut)"),
        "apps.timeline" => ("Tape: your day as tracks, searchable, rewinds the desktop", "Kayıt: gününüz izler hâlinde, aranabilir, masaüstünü geri sarar"),
        "workspace.gravity" => ("Gravity: tiles beside the focused window", "Yerçekimi: odaktaki pencerenin yanında kutucuklar"),
        "window.switch" => ("Switch windows", "Pencereler arasında geç"),
        "window.drag" => ("Drag window", "Pencereyi sürükle"),
        "window.drag_resize" => ("Resize with the mouse", "Fareyle boyutlandır"),
        "workspace.go" => ("Go to workspace", "Çalışma alanına git"),
        "workspace.send" => ("Send window to workspace", "Pencereyi çalışma alanına gönder"),
        "workspace.send_silent" => ("Send window to workspace, stay here", "Pencereyi çalışma alanına gönder, burada kal"),
        "workspace.next" => ("Next workspace", "Sonraki çalışma alanı"),
        "workspace.prev" => ("Previous workspace", "Önceki çalışma alanı"),
        "workspace.last" => ("Last used workspace", "Son kullanılan çalışma alanı"),
        "media.volume_up" => ("Volume up", "Sesi aç"),
        "media.volume_down" => ("Volume down", "Sesi kıs"),
        "media.mute" => ("Mute", "Sessize al"),
        "media.mic" => ("Microphone on or off", "Mikrofonu aç ya da kapat"),
        "media.brightness_up" => ("Brighter", "Parlaklığı artır"),
        "media.brightness_down" => ("Dimmer", "Parlaklığı azalt"),
        "media.play" => ("Play or pause", "Oynat ya da duraklat"),
        "media.next" => ("Next track", "Sonraki parça"),
        "media.prev" => ("Previous track", "Önceki parça"),
        "system.lock" => ("Lock screen", "Ekranı kilitle"),
        "system.power" => ("Power menu", "Güç menüsü"),
        _ => return None,
    })
}

/// The label of a bind description "group.id": a custom shortcut's own name, a known action's label,
/// else the id as words.
pub fn label(desc: &str, tr: bool) -> String {
    if let Some(name) = desc.strip_prefix("custom.") {
        return name.to_string();
    }
    if let Some((en, tr_)) = pair(desc) {
        return if tr { tr_ } else { en }.to_string();
    }
    let id = desc.split_once('.').map_or(desc, |(_, id)| id);
    let words = id.replace(['_', '-'], " ");
    let mut chars = words.chars();
    chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

/// Both labels of a known action (search matches either language).
pub fn labels(id: &str) -> Option<(&'static str, &'static str)> {
    pair(id)
}

/// A group's title (sentence case in both languages).
pub fn group_title(group: &str, tr: bool) -> &'static str {
    let (en, tr_) = match group {
        "apps" => ("Apps", "Uygulamalar"),
        "window" => ("Windows", "Pencereler"),
        "workspace" => ("Workspaces", "Çalışma alanları"),
        "media" => ("Media and hardware", "Medya ve donanım"),
        "capture" => ("Capture", "Yakalama"),
        "system" => ("System", "Sistem"),
        "custom" => ("Your shortcuts", "Sizin kısayollarınız"),
        _ => ("Other", "Diğer"),
    };
    if tr {
        tr_
    } else {
        en
    }
}

// ---------------------------------------------------------------------------------------------
// os-ctl verbs a custom shortcut can run

/// (verb with arguments, en, tr).
pub const VERBS: &[(&str, &str, &str)] = &[
    ("prompt", "Open the agent's input", "Ajanın girişini aç"),
    ("launcher", "App launcher", "Uygulama başlatıcı"),
    ("launcher clipboard", "Clipboard history", "Pano geçmişi"),
    ("launcher emoji", "Emoji and symbols", "Emoji ve semboller"),
    ("ask", "Ask about the selection or a region", "Seçimi ya da bir alanı sor"),
    ("keys", "Keyboard shortcuts sheet", "Klavye kısayolları sayfası"),
    ("tiles", "Tile catalog", "Karo kataloğu"),
    ("sessions", "Recent conversations with the agent", "Ajanla son konuşmalar"),
    ("overview", "Overview of workspaces", "Çalışma alanlarına genel bakış"),
    ("timeline", "The Tape: your day", "Kayıt: gününüz"),
    ("gravity", "Gravity rail on or off", "Yerçekimi rayını aç ya da kapat"),
    ("scrub back", "Desktop a step back in time", "Masaüstü zamanda bir adım geri"),
    ("settings", "Shell settings", "Kabuk ayarları"),
    ("heartbeat", "Run the agent's heartbeat now", "Ajanın nabzını şimdi çalıştır"),
    ("minimize", "Minimize the active window", "Etkin pencereyi küçült"),
    ("shot region", "Screenshot of a region", "Bir alanın ekran görüntüsü"),
    ("shot full", "Screenshot of the screen", "Ekranın görüntüsü"),
    ("shot window", "Screenshot of the active window", "Etkin pencerenin görüntüsü"),
    ("rec", "Start or stop recording the screen", "Ekran kaydını başlat ya da durdur"),
    ("media play", "Play or pause", "Oynat ya da duraklat"),
    ("media next", "Next track", "Sonraki parça"),
    ("volume mute", "Mute", "Sessize al"),
    ("mic mute", "Microphone on or off", "Mikrofonu aç ya da kapat"),
    ("power", "Power menu", "Güç menüsü"),
    ("power lock", "Lock screen", "Ekranı kilitle"),
    ("power suspend", "Sleep", "Uyku"),
];

pub fn verb_label(verb: &str, tr: bool) -> String {
    VERBS.iter().find(|(v, _, _)| *v == verb).map(|(_, en, t)| if tr { *t } else { *en }).unwrap_or(verb).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = include_str!("../../../image/rootfs/etc/os/hypr/binds.lua");

    fn shortcuts() -> Shortcuts {
        Shortcuts { actions: parse_table(TABLE), user: User::default() }
    }

    #[test]
    fn the_system_table_reads_as_data() {
        let actions = parse_table(TABLE);
        assert!(actions.len() >= 30, "{}", actions.len());
        let mut ids: Vec<&str> = actions.iter().map(|a| a.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), actions.len(), "duplicate action id");
        for a in &actions {
            assert!(GROUPS.contains(&a.group()), "{} group", a.id);
            assert!(labels(&a.id).is_some(), "{} has no label", a.id);
            assert!(!a.keys.is_empty(), "{} has no default keys", a.id);
            for k in &a.keys {
                assert_eq!(a.entry(k).as_ref(), Ok(k), "{} default {k}", a.id);
            }
        }
        let go = actions.iter().find(|a| a.id == "workspace.go").expect("workspace.go");
        assert_eq!((go.keys.clone(), go.each.as_deref()), (vec!["SUPER".to_string()], Some("digits")));
        let vol = actions.iter().find(|a| a.id == "media.volume_up").expect("volume");
        assert!(vol.locked && vol.repeating && !vol.mouse);
        assert!(actions.iter().find(|a| a.id == "window.switch").is_some_and(|a| a.switch));
        assert!(actions.iter().find(|a| a.id == "window.drag").is_some_and(|a| a.mouse && a.each.as_deref() == Some("mouse:272")));
    }

    #[test]
    fn no_default_conflicts() {
        let s = shortcuts();
        for o in s.owners() {
            for e in s.entries(&o) {
                assert!(s.conflicts(&o, &e).is_empty(), "{o:?} {e}: {:?}", s.conflicts(&o, &e));
            }
        }
    }

    #[test]
    fn combinations_are_canonical() {
        assert_eq!(Combo::parse("shift+super + q").map(|c| c.to_string()), Ok("SUPER + SHIFT + Q".into()));
        assert_eq!(Combo::parse("CONTROL + alt + return").map(|c| c.to_string()), Ok("CTRL + ALT + Return".into()));
        assert_eq!(Combo::parse("xf86audioplay").map(|c| c.to_string()), Ok("XF86audioplay".into()));
        assert_eq!(Combo::parse("SUPER + f5").map(|c| c.to_string()), Ok("SUPER + F5".into()));
        assert_eq!(Combo::parse("SUPER + Q + W"), Err(Problem::TwoKeys));
        assert_eq!(Combo::parse("SUPER"), Err(Problem::NoKey));
        assert!(matches!(Combo::parse("SUPER + nope"), Err(Problem::UnknownKey(_))));
        assert_eq!(Combo::parse("SHIFT + Q").and_then(|c| c.check()), Err(Problem::NeedsModifier));
        assert_eq!(Combo::parse("Print").and_then(|c| c.check()), Ok(()));
        assert_eq!(Combo::parse("F12").and_then(|c| c.check()), Ok(()));
        assert_eq!(Combo::parse_mods("super + alt").map(|c| c.to_string()), Ok("SUPER + ALT".into()));
        assert_eq!(Combo::parse_mods("SUPER + 1"), Err(Problem::ModifiersOnly));
        assert!(Combo::parse("super + q").unwrap().same(&Combo::parse("SUPER + q").unwrap()));
    }

    #[test]
    fn user_file_round_trips() {
        let v = json!({
            "binds": { "apps.terminal": ["SUPER + T"], "window.close": "none", "media.mute": "SUPER + M" },
            "custom": [
                { "name": "Notes", "keys": "SUPER + N", "command": "mousepad" },
                { "name": "Day", "keys": "SUPER + Y", "ask": "Summarize my day" },
                { "name": "Broken" }
            ]
        });
        let u = User::from_json(&v);
        assert_eq!(u.binds["window.close"], Vec::<String>::new());
        assert_eq!(u.binds["media.mute"], vec!["SUPER + M"]);
        assert_eq!(u.custom.len(), 2);
        assert_eq!(u.custom[1].run, Run::Ask("Summarize my day".into()));
        let back = User::from_json(&u.to_json());
        assert_eq!(back, u);
        assert_eq!(u.to_json()["binds"]["window.close"], json!("none"));
    }

    #[test]
    fn set_reset_and_conflicts() {
        let mut s = shortcuts();
        s.set("apps.terminal", &["super + t".into()]).unwrap();
        assert_eq!(s.keys("apps.terminal"), vec!["SUPER + T"]);
        assert!(s.changed("apps.terminal"));
        // Back to the defaults: no entry left.
        s.set("apps.terminal", &["SUPER + Return".into()]).unwrap();
        assert!(!s.changed("apps.terminal"));
        assert_eq!(s.set("workspace.go", &["SUPER + 1".into()]), Err(Problem::ModifiersOnly));
        assert_eq!(s.set("apps.terminal", &["T".into()]), Err(Problem::NeedsModifier));
        assert_eq!(s.set("nope.nope", &[]), Err(Problem::UnknownAction("nope.nope".into())));

        // SUPER + Q belongs to window.close.
        let me = Owner::Action("apps.terminal".into());
        assert_eq!(s.conflicts(&me, "SUPER + Q"), vec![(Owner::Action("window.close".into()), "SUPER + Q".to_string())]);
        // SUPER + 3 is one of workspace.go's; SUPER + SHIFT + Tab goes to the previous workspace.
        assert_eq!(s.conflicts(&me, "SUPER + 3"), vec![(Owner::Action("workspace.go".into()), "SUPER".to_string())]);
        assert_eq!(s.conflicts(&me, "SUPER + SHIFT + Tab").len(), 1);
        // Modifiers for workspaces that would take SUPER + ALT + 1..9: free.
        assert!(s.conflicts(&Owner::Action("workspace.go".into()), "SUPER + ALT").is_empty());

        // ALT + SHIFT + Tab is the switcher's way back.
        assert_eq!(s.conflicts(&me, "ALT + SHIFT + Tab"), vec![(Owner::Action("window.switch".into()), "ALT + Tab".to_string())]);

        // Replace: window.close loses SUPER + Q (keeps SUPER + W), the terminal takes it.
        s.replace(&Owner::Action("window.close".into()), "SUPER + Q", None).unwrap();
        s.replace(&me, "SUPER + Return", Some("SUPER + Q")).unwrap();
        assert_eq!(s.keys("window.close"), vec!["SUPER + W"]);
        assert_eq!(s.keys("apps.terminal"), vec!["SUPER + Q"]);
        assert!(s.can_swap(&me, &Owner::Action("window.close".into())));
        assert!(!s.can_swap(&me, &Owner::Action("workspace.go".into())));

        // Custom shortcuts take part in conflicts.
        s.add_custom("Notes", "super + n", Run::Command("mousepad".into())).unwrap();
        assert_eq!(s.user.custom[0].keys, "SUPER + N");
        assert_eq!(s.conflicts(&me, "SUPER + N"), vec![(Owner::Custom(0), "SUPER + N".to_string())]);
        assert_eq!(s.label(&Owner::Custom(0), false), "Notes");

        s.reset_all();
        assert_eq!(s.keys("window.close"), vec!["SUPER + W", "SUPER + Q"]);
        assert_eq!(s.user.custom.len(), 1);
    }

    #[test]
    fn labels_and_caps() {
        assert_eq!(label("window.close", true), "Pencereyi kapat");
        assert_eq!(label("custom.My notes", false), "My notes");
        assert_eq!(label("capture.screen_region", false), "Screen region");
        assert_eq!(cap("comma"), ",");
        assert_eq!(cap("code:20"), "-");
        assert_eq!(cap("code:49"), "`");
        assert_eq!(cap("XF86Calculator"), "CALCULATOR");
        assert_eq!(group_title("custom", false), "Your shortcuts");
        assert_eq!(verb_label("launcher clipboard", true), "Pano geçmişi");
    }
}
