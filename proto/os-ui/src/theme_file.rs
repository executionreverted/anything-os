//! Theme files: the colours of a theme come from a file, and a user may override them or make a theme
//! of their own.
//!
//! Where they live, one folder per theme:
//! - shipped: `/usr/share/os/themes/<name>/theme.toml` (paper, graphite, signal; env `OS_THEMES_DIR`
//!   points elsewhere for tests and previews);
//! - the user's: `~/.config/os/themes/<name>/theme.toml`.
//!
//! A user file with a shipped theme's name overrides only the keys it sets; a user file with a new name is
//! a new theme that inherits every key it leaves out from `extends` (paper when it names none). The
//! chain ends at one of the built-in themes, its *family*: the family decides the materials (Paper and
//! Signal print opaque surfaces, Graphite keeps the glass) and light or dark; the file decides the colours.
//!
//! The format is a small TOML subset: `key = value` lines (strings in double or single quotes, integers,
//! booleans), `[table]` headers and `#` comments. Keys:
//! - top level: `name` (shown in Settings), `extends`, `description`;
//! - `[colors]`: every `Tokens` field as `"#rrggbb"`;
//! - `[fonts]`: `sans`, `mono` (unset: the OS's own faces);
//! - `[backdrop]`: defaults for the desktop backdrop while settings.json has none: `mode`, `tone`,
//!   `inks`, `motion`, `photo`;
//! - `[apps]`: values handed to os-theme for everything outside the GPUI apps (`gtk_theme`, `ansi_0`
//!   .. `ansi_15`, or one of its palette keys to override what is derived from `[colors]`).
//!
//! Nothing here fails: a missing or broken file is skipped (with a warning) and the compiled tables below
//! stand in, so the UI is never blank. An unknown key or a bad colour is a warning, not an error.
//!
//! No GPUI here: os-backdrop includes this module (`#[path]`) too.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, Ordering};

/// The built-in themes, the roots every theme file inherits from: they decide the materials (style.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Theme {
    /// Paper Instrument: warm light paper, graphite ink, colour only as a role (the default).
    #[default]
    Paper,
    /// The dark variant of Paper: graphite, never black.
    Graphite,
    /// Graphite with acid poster blocks (lime action, cyan agent).
    Signal,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Paper, Theme::Graphite, Theme::Signal];

    pub fn parse(s: &str) -> Option<Theme> {
        match s.trim().to_ascii_lowercase().as_str() {
            "paper" => Some(Theme::Paper),
            "graphite" => Some(Theme::Graphite),
            "signal" => Some(Theme::Signal),
            _ => None,
        }
    }

    /// The settings.json value and the folder name.
    pub fn key(self) -> &'static str {
        match self {
            Theme::Paper => "paper",
            Theme::Graphite => "graphite",
            Theme::Signal => "signal",
        }
    }

    /// Light surfaces with dark ink.
    pub fn is_light(self) -> bool {
        self == Theme::Paper
    }

    /// The compiled table: the fallback under the shipped file.
    pub fn builtin(self) -> &'static Tokens {
        match self {
            Theme::Paper => &PAPER,
            Theme::Graphite => &GRAPHITE,
            Theme::Signal => &SIGNAL,
        }
    }
}

/// One theme's colours, as 0xRRGGBB. Every text pair used on these surfaces is checked against WCAG
/// in style.rs's tests: body ink ≥ 4.5:1, labels (`faint`) ≥ 3:1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tokens {
    /// L0: the desk (the field behind everything, sunken wells inside a window).
    pub desk: u32,
    /// L1: tiles and app window bodies.
    pub panel: u32,
    /// L2: raised surfaces (the Island, menus, dropdowns, cards inside a window).
    pub raised: u32,
    /// L3: keys and wells.
    pub well: u32,
    pub well_hover: u32,
    /// The 1 px seam between modules, and its hover / focus state.
    pub seam: u32,
    pub seam_lit: u32,
    /// Keycap outlines.
    pub cap: u32,
    /// Ink levels: body, secondary, labels.
    pub ink: u32,
    pub ink2: u32,
    pub ink3: u32,
    /// Unlit matrix dots on a tile.
    pub dot_off: u32,
    /// Action / active: a fill (with `action_ink` on it) and a text-safe tone of it.
    pub action: u32,
    pub action_ink: u32,
    pub action_text: u32,
    /// The agent: presence fills and marks, and a text-safe tone for what it wrote.
    pub agent: u32,
    pub agent_text: u32,
    /// NEEDS-YOU / destructive / the key datum (the red ledger).
    pub needs: u32,
    /// A healthy state (fills only, never text).
    pub ok: u32,
    /// The theme's opposite slab (the old ceramic): one important fact, opt-in by the agent.
    pub slab: u32,
    pub slab_ink: u32,
    /// The shadow tint (light themes cast a warm, soft shadow; dark ones a black one).
    pub shadow: u32,
}

/// Paper Instrument (TE-led, light). Values from the design research, §6.3 System A.
pub const PAPER: Tokens = Tokens {
    desk: 0xE3E1DB,
    panel: 0xECEAE4,
    raised: 0xF7F6F2,
    // Keys are white caps with a seam (TE), not grey wells: the recess is the desk itself (`bg`).
    well: 0xFBFAF7,
    well_hover: 0xEEECE6,
    seam: 0xCFCBC1,
    seam_lit: 0x8C8980,
    cap: 0xBDB9AF,
    ink: 0x151513,
    ink2: 0x57554F,
    ink3: 0x78756C,
    dot_off: 0xD3D0C8,
    action: 0xFF5F1F,
    action_ink: 0x151513,
    action_text: 0xB23E00,
    agent: 0x2F5BFF,
    agent_text: 0x2A4FE0,
    needs: 0xC21D15,
    ok: 0x1FA463,
    slab: 0x1F1F1D,
    slab_ink: 0xECEAE4,
    shadow: 0x3A332A,
};

/// Paper's dark variant: graphite, never black.
pub const GRAPHITE: Tokens = Tokens {
    desk: 0x191918,
    panel: 0x1F1F1D,
    raised: 0x2A2A27,
    well: 0x34332F,
    well_hover: 0x3D3C37,
    seam: 0x3A3935,
    seam_lit: 0x6B6963,
    cap: 0x45443F,
    ink: 0xECEAE4,
    ink2: 0xA3A099,
    ink3: 0x807D76,
    dot_off: 0x2C2B28,
    action: 0xFF6A2B,
    action_ink: 0x151513,
    action_text: 0xFF6A2B,
    agent: 0x5C83FF,
    agent_text: 0x6F92FF,
    needs: 0xFF5A4A,
    ok: 0x1FA463,
    slab: 0xECEAE4,
    slab_ink: 0x151513,
    shadow: 0x000000,
};

/// Signal (Marathon-led): graphite with acid poster blocks.
pub const SIGNAL: Tokens = Tokens {
    desk: 0x17181B,
    panel: 0x202226,
    raised: 0x2A2D32,
    well: 0x33363C,
    well_hover: 0x3C4047,
    seam: 0x383B42,
    seam_lit: 0x6E727A,
    cap: 0x4A4E56,
    ink: 0xF1F1EC,
    ink2: 0x9EA1A8,
    ink3: 0x7E828A,
    dot_off: 0x2E3136,
    action: 0xC8FF2E,
    action_ink: 0x111111,
    action_text: 0xC8FF2E,
    agent: 0x2EE6FF,
    agent_text: 0x2EE6FF,
    needs: 0xFF5784,
    ok: 0x3DDC84,
    slab: 0xC8FF2E,
    slab_ink: 0x111111,
    shadow: 0x000000,
};

/// The `[colors]` keys in file order, each with the line that documents it.
pub const COLOR_KEYS: [(&str, &str); 22] = [
    ("desk", "L0: the field behind everything; sunken wells inside a window"),
    ("panel", "L1: tiles and app window bodies"),
    ("raised", "L2: raised surfaces (the Island, menus, dropdowns, cards inside a window)"),
    ("well", "L3: keys and wells"),
    ("well_hover", "a hovered key"),
    ("seam", "the 1 px seam between modules"),
    ("seam_lit", "a hovered or focused seam; a latched key's edge"),
    ("cap", "keycap outlines"),
    ("ink", "body text (4.5:1 or more on desk, panel, raised and well)"),
    ("ink2", "secondary text (4.5:1 or more)"),
    ("ink3", "labels and decoration (3:1 or more; never body text)"),
    ("dot_off", "unlit matrix dots on a tile"),
    ("action", "the action / the active thing, as a fill"),
    ("action_ink", "ink on an action fill"),
    ("action_text", "the action colour as text or a 1 px mark (text-safe)"),
    ("agent", "the agent's presence: fills, dots, marks"),
    ("agent_text", "text the agent wrote (text-safe)"),
    ("needs", "needs-you red: alarms, destructive keys, the key datum (text-safe)"),
    ("ok", "a healthy state (fills only, never text)"),
    ("slab", "the opposite slab for the one most important fact"),
    ("slab_ink", "ink on the slab"),
    ("shadow", "the shadow tint"),
];

/// `[fonts]` keys.
pub const FONT_KEYS: [(&str, &str); 2] = [("sans", "UI and reading text (an installed family; unset: Geist)"), ("mono", "labels, figures, the terminal (unset: Geist Mono)")];

/// `[backdrop]` keys and the settings.json key each stands in for.
pub const BACKDROP_KEYS: [(&str, &str, &str); 5] = [
    ("mode", "backdrop_mode", "heartbeat, gradient, aquarium, jellyfish, blob, logo, penguin, spin, stars, constellations, oscilloscope, life, topography, wave, clock, agent"),
    ("tone", "backdrop_tone", "auto, light or dark"),
    ("inks", "backdrop_palette", "theme, ocean, rose or sunset (the gradient's inks)"),
    ("motion", "backdrop_motion", "0 to 100"),
    ("photo", "backdrop_photo", "a picture printed in dots (a path; ~/ is the home folder)"),
];

/// Fills the backdrop settings of `o` (a settings.json object) that it does not set with the theme's
/// `[backdrop]` defaults: what os-backdrop draws and what Settings shows.
pub fn fill_backdrop_defaults(o: &mut serde_json::Map<String, serde_json::Value>, r: &Resolved) {
    for (key, setting, _) in BACKDROP_KEYS {
        let Some(value) = r.backdrop.get(key) else { continue };
        if o.contains_key(setting) {
            continue;
        }
        let value = match value.parse::<i64>() {
            Ok(n) if key == "motion" => serde_json::json!(n),
            _ => serde_json::json!(value),
        };
        o.insert(setting.into(), value);
    }
}

/// os-theme's palette keys (`[apps]` may set them; otherwise they are derived from `[colors]`).
pub const APP_PALETTE_KEYS: [&str; 12] = ["bg", "tile", "edge", "edge_lit", "key", "key_hover", "raised", "text", "muted", "faint", "accent", "gtk_theme"];
/// Other `[apps]` keys os-theme takes from a theme.
pub const APP_EXTRA_KEYS: [&str; 2] = ["icon_theme", "cursor_theme"];

/// The file in a theme's folder.
pub const FILE: &str = "theme.toml";
/// Where the shipped themes are.
pub const SHIPPED_DIR: &str = "/usr/share/os/themes";
/// The longest `extends` chain followed.
pub const MAX_DEPTH: usize = 8;

impl Tokens {
    /// The token named `key`.
    pub fn get(&self, key: &str) -> Option<u32> {
        let t = self;
        Some(match key {
            "desk" => t.desk,
            "panel" => t.panel,
            "raised" => t.raised,
            "well" => t.well,
            "well_hover" => t.well_hover,
            "seam" => t.seam,
            "seam_lit" => t.seam_lit,
            "cap" => t.cap,
            "ink" => t.ink,
            "ink2" => t.ink2,
            "ink3" => t.ink3,
            "dot_off" => t.dot_off,
            "action" => t.action,
            "action_ink" => t.action_ink,
            "action_text" => t.action_text,
            "agent" => t.agent,
            "agent_text" => t.agent_text,
            "needs" => t.needs,
            "ok" => t.ok,
            "slab" => t.slab,
            "slab_ink" => t.slab_ink,
            "shadow" => t.shadow,
            _ => return None,
        })
    }

    fn slot(&mut self, key: &str) -> Option<&mut u32> {
        let t = self;
        Some(match key {
            "desk" => &mut t.desk,
            "panel" => &mut t.panel,
            "raised" => &mut t.raised,
            "well" => &mut t.well,
            "well_hover" => &mut t.well_hover,
            "seam" => &mut t.seam,
            "seam_lit" => &mut t.seam_lit,
            "cap" => &mut t.cap,
            "ink" => &mut t.ink,
            "ink2" => &mut t.ink2,
            "ink3" => &mut t.ink3,
            "dot_off" => &mut t.dot_off,
            "action" => &mut t.action,
            "action_ink" => &mut t.action_ink,
            "action_text" => &mut t.action_text,
            "agent" => &mut t.agent,
            "agent_text" => &mut t.agent_text,
            "needs" => &mut t.needs,
            "ok" => &mut t.ok,
            "slab" => &mut t.slab,
            "slab_ink" => &mut t.slab_ink,
            "shadow" => &mut t.shadow,
            _ => return None,
        })
    }

    /// Sets the token named `key`; false for a key that is not one.
    pub fn set(&mut self, key: &str, value: u32) -> bool {
        self.slot(key).map(|s| *s = value & 0xFFFFFF).is_some()
    }
}

// ------------------------------------------------------------------------------------------ parsing

/// A value of the TOML subset.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Str(String),
    Int(i64),
    Bool(bool),
}

impl Value {
    fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// A string, or an integer written out (`motion = 40`).
    fn text(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            Value::Int(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
        }
    }
}

/// One parsed theme file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeDef {
    /// The name shown in Settings.
    pub name: Option<String>,
    pub extends: Option<String>,
    pub description: Option<String>,
    pub colors: BTreeMap<String, u32>,
    pub fonts: BTreeMap<String, String>,
    pub backdrop: BTreeMap<String, String>,
    pub apps: BTreeMap<String, String>,
}

/// `#rrggbb` (or `rrggbb`) as 0xRRGGBB.
pub fn parse_hex(s: &str) -> Option<u32> {
    let h = s.trim();
    let h = h.strip_prefix('#').unwrap_or(h);
    (h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(h, 16).ok()).flatten()
}

/// 0xRRGGBB as `#rrggbb`.
pub fn hex(c: u32) -> String {
    format!("#{:06x}", c & 0xFFFFFF)
}

/// A theme name (a folder name): lowercase letters, digits, `-` and `_`, 1 to 40 of them, starting with a
/// letter or a digit.
pub fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty() && b.len() <= 40 && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

/// The name as a folder name: trimmed and lowercase; None when it is not a valid one.
pub fn normalize_name(name: &str) -> Option<String> {
    let n = name.trim().to_ascii_lowercase();
    valid_name(&n).then_some(n)
}

/// A basic string's body after its opening `"`: the text and what follows the closing quote.
fn basic_string(s: &str) -> Result<(String, &str), String> {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, &s[i + 1..])),
            '\\' => match chars.next().map(|(_, c)| c) {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => return Err(format!("unknown escape \\{other}")),
                None => return Err("unterminated string".into()),
            },
            c => out.push(c),
        }
    }
    Err("unterminated string".into())
}

/// The value at the start of `s` (after `=`); anything after it must be a comment.
fn value(s: &str) -> Result<Value, String> {
    let s = s.trim_start();
    let (v, rest) = if let Some(body) = s.strip_prefix('"') {
        let (text, rest) = basic_string(body)?;
        (Value::Str(text), rest)
    } else if let Some(body) = s.strip_prefix('\'') {
        let end = body.find('\'').ok_or("unterminated string")?;
        (Value::Str(body[..end].to_string()), &body[end + 1..])
    } else {
        let token = s.split('#').next().unwrap_or("").trim();
        let v = match token {
            "" => return Err("a key without a value".into()),
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            t => Value::Int(t.replace('_', "").parse().map_err(|_| format!("not a value: {t} (strings need quotes)"))?),
        };
        return Ok(v);
    };
    let rest = rest.trim();
    if !rest.is_empty() && !rest.starts_with('#') {
        return Err(format!("unexpected text after the value: {rest}"));
    }
    Ok(v)
}

/// Parses a theme file: Err for a syntax error (the file is then skipped as a whole), else the theme and
/// warnings (unknown keys and tables, bad colours: each is skipped alone).
pub fn parse(text: &str) -> Result<(ThemeDef, Vec<String>), String> {
    let mut def = ThemeDef::default();
    let mut warn = Vec::new();
    let mut table = String::new();
    for (n, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = raw.trim();
        let at = |m: &str| format!("line {}: {m}", n + 1);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(head) = line.strip_prefix('[') {
            let (name, rest) = head.split_once(']').ok_or_else(|| at("a table header without ]"))?;
            let rest = rest.trim();
            if !rest.is_empty() && !rest.starts_with('#') {
                return Err(at(&format!("unexpected text after [{name}]")));
            }
            table = name.trim().to_string();
            if !matches!(table.as_str(), "colors" | "fonts" | "backdrop" | "apps") {
                warn.push(at(&format!("unknown table [{table}] (its keys are ignored)")));
            }
            continue;
        }
        let (key, rest) = line.split_once('=').ok_or_else(|| at("expected key = value"))?;
        let key = key.trim();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            return Err(at(&format!("not a key: {key}")));
        }
        let v = value(rest).map_err(|e| at(&e))?;
        let full = if table.is_empty() { key.to_string() } else { format!("{table}.{key}") };
        let string = |warn: &mut Vec<String>| match v.as_str() {
            Some(s) => Some(s.to_string()),
            None => {
                warn.push(at(&format!("{full}: expected a string in quotes")));
                None
            }
        };
        match table.as_str() {
            "" => match key {
                "name" => def.name = string(&mut warn).filter(|s| !s.trim().is_empty()),
                "extends" => def.extends = string(&mut warn),
                "description" => def.description = string(&mut warn),
                _ => warn.push(at(&format!("unknown key {key}"))),
            },
            "colors" => {
                if PAPER.get(key).is_none() {
                    warn.push(at(&format!("unknown colour {key}")));
                } else {
                    match v.as_str().and_then(parse_hex) {
                        Some(c) => {
                            def.colors.insert(key.to_string(), c);
                        }
                        None => warn.push(at(&format!("{full}: expected \"#rrggbb\""))),
                    }
                }
            }
            "fonts" => {
                if !FONT_KEYS.iter().any(|(k, _)| *k == key) {
                    warn.push(at(&format!("unknown font key {key} (sans, mono)")));
                } else if let Some(s) = string(&mut warn) {
                    let ok = !s.trim().is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c));
                    if ok {
                        def.fonts.insert(key.to_string(), s.trim().to_string());
                    } else {
                        warn.push(at(&format!("{full}: not a font family name")));
                    }
                }
            }
            "backdrop" => {
                if BACKDROP_KEYS.iter().any(|(k, _, _)| *k == key) {
                    def.backdrop.insert(key.to_string(), v.text());
                } else {
                    warn.push(at(&format!("unknown backdrop key {key}")));
                }
            }
            "apps" => {
                let ansi = key.strip_prefix("ansi_").and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| n <= 15);
                let palette = APP_PALETTE_KEYS.contains(&key) && key != "gtk_theme";
                let named = matches!(key, "gtk_theme" | "icon_theme" | "cursor_theme");
                if ansi || palette {
                    match v.as_str().and_then(parse_hex) {
                        Some(c) => {
                            def.apps.insert(key.to_string(), hex(c));
                        }
                        None => warn.push(at(&format!("{full}: expected \"#rrggbb\""))),
                    }
                } else if named {
                    match string(&mut warn) {
                        Some(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) => {
                            def.apps.insert(key.to_string(), s);
                        }
                        Some(_) => warn.push(at(&format!("{full}: not a theme name"))),
                        None => {}
                    }
                } else {
                    warn.push(at(&format!("unknown apps key {key}")));
                }
            }
            _ => {}
        }
    }
    Ok((def, warn))
}

// ------------------------------------------------------------------------------------- resolving

/// The two places theme folders are looked up.
#[derive(Clone, Debug, PartialEq)]
pub struct Dirs {
    pub shipped: PathBuf,
    pub user: Option<PathBuf>,
}

impl Dirs {
    /// `OS_THEMES_DIR` (else /usr/share/os/themes) and ~/.config/os/themes.
    pub fn system() -> Self {
        let shipped = std::env::var_os("OS_THEMES_DIR").filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from(SHIPPED_DIR), PathBuf::from);
        Dirs { shipped, user: user_dir() }
    }

    pub fn shipped_file(&self, name: &str) -> PathBuf {
        self.shipped.join(name).join(FILE)
    }

    pub fn user_file(&self, name: &str) -> Option<PathBuf> {
        self.user.as_ref().map(|u| u.join(name).join(FILE))
    }
}

/// The user's theme folder: ~/.config/os/themes.
pub fn user_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".config/os/themes"))
}

/// A theme with every file of its chain applied.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    /// The folder name (the settings.json value).
    pub name: String,
    /// The name shown in Settings.
    pub display: String,
    pub description: Option<String>,
    /// The built-in theme the chain ends at.
    pub family: Theme,
    /// A theme of the user's own (no shipped theme has its name).
    pub custom: bool,
    pub tokens: Tokens,
    pub sans: Option<String>,
    pub mono: Option<String>,
    pub backdrop: BTreeMap<String, String>,
    pub apps: BTreeMap<String, String>,
    /// The chain, this theme first, its family last.
    pub chain: Vec<String>,
    /// Every file that went into it or would if it existed (shipped, then the user's, per chain link):
    /// what to watch.
    pub sources: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

/// The name as shown when a file gives none: "my-theme" → "My theme".
pub fn display_name(name: &str) -> String {
    let words = name.replace(['-', '_'], " ");
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Reads and parses a file: None when it is not there; a broken one is skipped with a warning.
fn read(path: &Path, warn: &mut Vec<String>) -> Option<ThemeDef> {
    let text = std::fs::read_to_string(path).ok()?;
    match parse(&text) {
        Ok((def, w)) => {
            warn.extend(w.into_iter().map(|w| format!("{}: {w}", path.display())));
            Some(def)
        }
        Err(e) => {
            warn.push(format!("{}: {e} (the file is skipped)", path.display()));
            None
        }
    }
}

/// One link of a chain: a name's shipped and user files.
struct Link {
    name: String,
    shipped: Option<ThemeDef>,
    user: Option<ThemeDef>,
}

impl Link {
    fn load(name: &str, dirs: &Dirs, sources: &mut Vec<PathBuf>, warn: &mut Vec<String>) -> Link {
        let shipped_path = dirs.shipped_file(name);
        let shipped = read(&shipped_path, warn);
        sources.push(shipped_path);
        let user = dirs.user_file(name).and_then(|p| {
            let def = read(&p, warn);
            sources.push(p);
            def
        });
        Link { name: name.to_string(), shipped, user }
    }

    fn exists(&self) -> bool {
        self.shipped.is_some() || self.user.is_some()
    }

    /// The parent: the user's `extends`, else the shipped file's, else paper (none for a built-in).
    fn parent(&self, warn: &mut Vec<String>) -> Option<String> {
        let named = self.user.as_ref().and_then(|d| d.extends.clone()).or_else(|| self.shipped.as_ref().and_then(|d| d.extends.clone()));
        if Theme::parse(&self.name).is_some() {
            if named.is_some() {
                warn.push(format!("{}: a built-in theme extends nothing (extends is ignored)", self.name));
            }
            return None;
        }
        match named {
            Some(n) => match normalize_name(&n) {
                Some(n) => Some(n),
                None => {
                    warn.push(format!("{}: extends \"{n}\" is not a theme name (paper is used)", self.name));
                    Some("paper".into())
                }
            },
            None => Some("paper".into()),
        }
    }

    /// The layers over the parent: shipped, then the user's.
    fn layers(&self) -> impl Iterator<Item = &ThemeDef> {
        self.shipped.iter().chain(self.user.iter())
    }
}

/// Resolves a theme by name. Never fails: an unknown name, a missing or broken file, a cycle or a chain
/// that is too long fall back (with warnings) to what is there, down to the compiled tables.
pub fn resolve(name: &str, dirs: &Dirs) -> Resolved {
    let mut warn = Vec::new();
    let mut sources = Vec::new();
    let mut name = match normalize_name(name) {
        Some(n) => n,
        None => {
            warn.push(format!("\"{name}\" is not a theme name: paper is used"));
            "paper".into()
        }
    };
    let mut first = Link::load(&name, dirs, &mut sources, &mut warn);
    if !first.exists() && Theme::parse(&name).is_none() {
        warn.push(format!("no theme named {name}: paper is used"));
        name = "paper".into();
        sources.clear();
        first = Link::load(&name, dirs, &mut sources, &mut warn);
    }
    // Walk up to a built-in theme.
    let mut links = vec![first];
    loop {
        let last = links.last().expect("one link");
        let Some(parent) = last.parent(&mut warn) else { break };
        let looped = links.iter().any(|l| l.name == parent);
        if looped || links.len() > MAX_DEPTH {
            let why = if looped { "a cycle" } else { "too long a chain" };
            warn.push(format!("{}: {why} at extends = \"{parent}\" (paper is used)", last.name));
            if links.iter().any(|l| l.name == "paper") {
                break;
            }
            links.push(Link::load("paper", dirs, &mut sources, &mut warn));
            continue;
        }
        let link = Link::load(&parent, dirs, &mut sources, &mut warn);
        if !link.exists() && Theme::parse(&parent).is_none() {
            warn.push(format!("{}: extends \"{parent}\", which does not exist (paper is used)", last.name));
            if links.iter().any(|l| l.name == "paper") {
                break;
            }
            links.push(Link::load("paper", dirs, &mut sources, &mut warn));
            continue;
        }
        links.push(link);
    }
    let family = links.last().and_then(|l| Theme::parse(&l.name)).unwrap_or_default();
    let mut tokens = *family.builtin();
    let (mut sans, mut mono) = (None, None);
    let (mut backdrop, mut apps) = (BTreeMap::new(), BTreeMap::new());
    // From the family up to the theme itself, each name's shipped file under the user's.
    for link in links.iter().rev() {
        for def in link.layers() {
            for (k, v) in &def.colors {
                tokens.set(k, *v);
            }
            sans = def.fonts.get("sans").cloned().or(sans);
            mono = def.fonts.get("mono").cloned().or(mono);
            backdrop.extend(def.backdrop.clone());
            apps.extend(def.apps.clone());
        }
    }
    let own = &links[0];
    let pick = |f: fn(&ThemeDef) -> Option<String>| own.user.as_ref().and_then(f).or_else(|| own.shipped.as_ref().and_then(f));
    let display = pick(|d| d.name.clone()).unwrap_or_else(|| display_name(&name));
    let description = pick(|d| d.description.clone());
    let custom = own.shipped.is_none() && Theme::parse(&name).is_none();
    Resolved {
        chain: links.iter().map(|l| l.name.clone()).collect(),
        name,
        display,
        description,
        family,
        custom,
        tokens,
        sans,
        mono,
        backdrop,
        apps,
        sources,
        warnings: warn,
    }
}

/// A theme in the picker.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub display: String,
    /// The user's own theme (not shipped).
    pub custom: bool,
    /// A shipped theme with the user's overrides over it.
    pub overridden: bool,
    pub family: Theme,
}

fn folders(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| valid_name(n) && dir.join(n).join(FILE).is_file())
        .collect();
    names.sort();
    names
}

/// What a theme list depends on, for a watcher (fswatch.rs): any entry of each theme folder (a theme made,
/// removed or renamed) and the file of every theme either folder holds or a built-in one could be overridden
/// by (its name, description and colours).
pub fn list_watch_files(dirs: &Dirs) -> Vec<PathBuf> {
    let mut names: Vec<String> = Theme::ALL.iter().map(|t| t.key().to_string()).collect();
    let roots: Vec<&PathBuf> = std::iter::once(&dirs.shipped).chain(dirs.user.iter()).collect();
    for root in &roots {
        // Every folder with a valid name, file or not: a theme file written into a new folder is seen.
        let subdirs = std::fs::read_dir(root).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().to_str().map(str::to_string));
        for n in subdirs.filter(|n| valid_name(n)) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    let mut files = Vec::new();
    for root in roots {
        files.push(root.join("*"));
        files.extend(names.iter().map(|n| root.join(n).join(FILE)));
    }
    files
}

/// Every theme: the built-in ones first (in `Theme::ALL` order), the other shipped ones, then the user's
/// own (custom), each group by name.
pub fn list(dirs: &Dirs) -> Vec<Entry> {
    let mut names: Vec<String> = Theme::ALL.iter().map(|t| t.key().to_string()).collect();
    for n in folders(&dirs.shipped) {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    let shipped_count = names.len();
    if let Some(user) = &dirs.user {
        for n in folders(user) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    names
        .into_iter()
        .enumerate()
        .map(|(i, n)| {
            let r = resolve(&n, dirs);
            let overridden = i < shipped_count && dirs.user_file(&n).is_some_and(|p| p.is_file());
            Entry { name: n, display: r.display, custom: r.custom, overridden, family: r.family }
        })
        .collect()
}

// --------------------------------------------------------------------------------------- writing

/// A full theme file for `r`: a header documenting every key, then every value it resolved to, so the
/// copy is a working theme on its own. `name` is the new folder name, `extends` its parent: with None it
/// is `r` itself as resolved (`os-settings theme-resolve`), with no `extends` line.
pub fn to_toml(r: &Resolved, name: &str, extends: Option<&str>) -> String {
    let mut s = String::new();
    match extends {
        Some(_) => s.push_str(&format!(
            "# {display}: a theme of your own, made from \"{from}\".\n\
             # Folder: ~/.config/os/themes/{name}/theme.toml. Pick it in Settings > Appearance; edits show at once\n\
             # in the shell and the apps (run `os-theme apply` for GTK, Hyprland, the terminal tools and Firefox).\n",
            display = display_name(name),
            from = r.name,
        )),
        None => s.push_str(&format!("# {}: the theme \"{name}\" with every file of its chain applied ({}).\n", r.display, r.chain.join(" < "))),
    }
    s.push_str(
        "#\n\
         # Every key is optional: what is left out comes from `extends` (paper when unset). The family at the\n\
         # end of the chain sets the materials: paper prints opaque light surfaces, graphite keeps the glass,\n\
         # signal prints opaque dark ones. Colours are \"#rrggbb\". Keep body ink at 4.5:1 or more on desk,\n\
         # panel, raised and well, and labels (ink3) at 3:1 or more.\n\
         #\n\
         # name         the name shown in Settings\n\
         # extends      the theme this one starts from\n\
         # description  one line shown under the name\n\
         #\n\
         # [colors]\n",
    );
    for (k, doc) in COLOR_KEYS {
        s.push_str(&format!("#   {k:<12} {doc}\n"));
    }
    s.push_str("# [fonts]\n");
    for (k, doc) in FONT_KEYS {
        s.push_str(&format!("#   {k:<12} {doc}\n"));
    }
    s.push_str("# [backdrop]   used while Settings > Appearance > Backdrop has not been changed\n");
    for (k, _, doc) in BACKDROP_KEYS {
        s.push_str(&format!("#   {k:<12} {doc}\n"));
    }
    s.push_str(
        "# [apps]       for os-theme (GTK, Hyprland, lock screen, btop, Firefox, nvim, starship, bat, lazygit ...):\n\
         #   gtk_theme    adw-gtk3 (light) or adw-gtk3-dark (dark); icon_theme, cursor_theme: installed themes\n\
         #   ansi_0 .. ansi_15  the 16-colour terminal palette (1 and 9: the alarm red)\n\
         #   bg tile edge edge_lit key key_hover raised text muted faint accent: os-theme's palette, derived\n\
         #   from [colors] (desk panel seam seam_lit well well_hover raised ink ink2 ink3 needs); set one\n\
         #   here only to make the outside differ from the GPUI apps\n\n",
    );
    match extends {
        Some(parent) => s.push_str(&format!("name = \"{}\"\nextends = \"{parent}\"\n", display_name(name))),
        None => s.push_str(&format!("name = \"{}\"\n", quote(&r.display))),
    }
    s.push_str("\n[colors]\n");
    for (k, _) in COLOR_KEYS {
        s.push_str(&format!("{k} = \"{}\"\n", hex(r.tokens.get(k).unwrap_or(0))));
    }
    if r.sans.is_some() || r.mono.is_some() {
        s.push_str("\n[fonts]\n");
        for (k, v) in [("sans", &r.sans), ("mono", &r.mono)] {
            if let Some(v) = v {
                s.push_str(&format!("{k} = \"{v}\"\n"));
            }
        }
    }
    if !r.backdrop.is_empty() {
        s.push_str("\n[backdrop]\n");
        for (k, v) in &r.backdrop {
            if k == "motion" && v.parse::<i64>().is_ok() {
                s.push_str(&format!("{k} = {v}\n"));
            } else {
                s.push_str(&format!("{k} = \"{}\"\n", quote(v)));
            }
        }
    }
    if !r.apps.is_empty() {
        s.push_str("\n[apps]\n");
        for (k, v) in &r.apps {
            s.push_str(&format!("{k} = \"{v}\"\n"));
        }
    }
    s
}

/// A basic string's body: backslashes and quotes escaped, newlines as \n.
fn quote(v: &str) -> String {
    v.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t")
}

/// A free folder name for a copy of `base` in the user's folder: base-custom, base-custom-2 ...
pub fn free_name(base: &str, dirs: &Dirs) -> String {
    let taken = |n: &str| dirs.shipped.join(n).exists() || Theme::parse(n).is_some() || dirs.user.as_ref().is_some_and(|u| u.join(n).exists());
    let stem: String = format!("{base}-custom").chars().take(32).collect();
    if !taken(&stem) {
        return stem;
    }
    (2..1000).map(|i| format!("{stem}-{i}")).find(|n| !taken(n)).unwrap_or_else(|| format!("{stem}-x"))
}

/// Writes a copy of the theme `from` (resolved) into the user's folder as a new theme that extends it, and
/// returns its name and file. Never overwrites a file.
pub fn create_from(from: &str, dirs: &Dirs) -> Result<(String, PathBuf), String> {
    let r = resolve(from, dirs);
    let user = dirs.user.clone().ok_or("no home folder")?;
    let name = free_name(&r.name, dirs);
    let dir = user.join(&name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(FILE);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    std::io::Write::write_all(&mut f, to_toml(&r, &name, Some(&r.name)).as_bytes()).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok((name, file))
}

// ------------------------------------------------------------------------------------- os-theme

/// One theme's raised pane as an opaque colour over the window body (`style::card`): paper's `raised`,
/// the dark families' panel lifted by 8/255 of white. What GTK gets as os-theme's `raised`.
pub fn solid_card(family: Theme, t: &Tokens) -> u32 {
    if family == Theme::Paper {
        return t.raised;
    }
    let a = 8.0 / 255.0;
    let ch = |shift: u32| {
        let v = ((t.panel >> shift) & 0xff) as f32;
        ((v + (255.0 - v) * a).round() as u32) << shift
    };
    ch(16) | ch(8) | ch(0)
}

/// The values os-theme takes from the theme (KEY, VALUE): its palette derived from the tokens, the fonts
/// when the theme names them, then `[apps]` over all of it.
pub fn os_theme_values(r: &Resolved) -> Vec<(String, String)> {
    let t = &r.tokens;
    let mut out: Vec<(String, String)> = [
        ("bg", t.desk),
        ("tile", t.panel),
        ("edge", t.seam),
        ("edge_lit", t.seam_lit),
        ("key", t.well),
        ("key_hover", t.well_hover),
        ("raised", solid_card(r.family, t)),
        ("text", t.ink),
        ("muted", t.ink2),
        ("faint", t.ink3),
        ("accent", t.needs),
        // The theme's own functional hues (os-theme's editor scheme uses them for action and agent).
        ("action", t.action),
        ("agent", t.agent),
    ]
    .into_iter()
    .map(|(k, c)| (k.to_string(), hex(c)))
    .collect();
    out.push(("gtk_theme".into(), if r.family.is_light() { "adw-gtk3" } else { "adw-gtk3-dark" }.into()));
    for (k, v) in [("font_sans", &r.sans), ("font_mono", &r.mono)] {
        if let Some(v) = v {
            out.push((k.into(), v.clone()));
        }
    }
    for (k, v) in &r.apps {
        match out.iter_mut().find(|(o, _)| o == k) {
            Some(slot) => slot.1 = v.clone(),
            None => out.push((k.clone(), v.clone())),
        }
    }
    out
}

// ------------------------------------------------------------------------------------ the live one

/// The theme in use, for the hot path: one atomic load. Each install leaks the previous one on purpose
/// (references to it may still be alive; a theme is a few hundred bytes and changes only on an edit).
static CURRENT: AtomicPtr<Resolved> = AtomicPtr::new(std::ptr::null_mut());

/// The theme installed last (None before the first).
pub fn current() -> Option<&'static Resolved> {
    let p = CURRENT.load(Ordering::Acquire);
    // SAFETY: only `install` stores here, a leaked Box that is never freed.
    (!p.is_null()).then(|| unsafe { &*p })
}

/// Makes `r` the theme in use; nothing is swapped (or leaked) when it equals the current one.
pub fn install(r: Resolved) -> &'static Resolved {
    if let Some(c) = current() {
        if *c == r {
            return c;
        }
    }
    let p = Box::into_raw(Box::new(r));
    CURRENT.store(p, Ordering::Release);
    // SAFETY: just leaked above.
    unsafe { &*p }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-ui-theme-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn dirs(root: &Path) -> Dirs {
        Dirs { shipped: root.join("shipped"), user: Some(root.join("user")) }
    }

    fn put(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// The repository's shipped theme folder.
    fn shipped() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../image/rootfs/usr/share/os/themes")
    }

    #[test]
    fn parses_the_subset() {
        let text = "\u{feff}# a theme\nname = \"Mid night\" # shown\nextends = 'graphite'\n\n[colors]\ndesk = \"#0A0B0C\"\nink = \"f0f0f0\"\n\
                    [fonts]\nsans = \"Inter\"\n[backdrop]\nmotion = 40\nmode = \"stars\"\n[apps]\nansi_1 = \"#FF0000\"\ngtk_theme = \"adw-gtk3-dark\"\n";
        let (d, warn) = parse(text).unwrap();
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(d.name.as_deref(), Some("Mid night"));
        assert_eq!(d.extends.as_deref(), Some("graphite"));
        assert_eq!(d.colors.get("desk"), Some(&0x0A0B0C));
        assert_eq!(d.colors.get("ink"), Some(&0xF0F0F0));
        assert_eq!(d.fonts.get("sans").map(String::as_str), Some("Inter"));
        assert_eq!(d.backdrop.get("motion").map(String::as_str), Some("40"));
        assert_eq!(d.apps.get("ansi_1").map(String::as_str), Some("#ff0000"));
        assert_eq!(d.apps.get("gtk_theme").map(String::as_str), Some("adw-gtk3-dark"));
    }

    #[test]
    fn unknown_keys_and_bad_colours_warn_and_syntax_errors_fail() {
        let (d, warn) = parse("flavour = \"x\"\n[colors]\nink = \"#12345\"\nglow = \"#ffffff\"\npanel = 3\nseam = \"#cfcbc1\"\n[extras]\na = 1\n[apps]\nbogus = \"#000000\"\n").unwrap();
        assert_eq!(d.colors.len(), 1, "only the good colour is kept");
        assert_eq!(warn.len(), 6, "{warn:?}");
        assert!(warn.iter().any(|w| w.contains("glow")) && warn.iter().any(|w| w.contains("[extras]")));
        for bad in ["name = \"open", "[colors\nink = \"#000000\"", "just words", "ink = #000000", "name = \"a\" trailing", "= 3"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn names_are_folder_names() {
        for ok in ["paper", "my-theme", "a_1", "9lives"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", "My", "../x", "a/b", "-x", ".hidden", &"x".repeat(41)] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert_eq!(normalize_name(" Midnight "), Some("midnight".into()));
        assert_eq!(display_name("deep-sea_blue"), "Deep sea blue");
    }

    /// The golden test: the shipped files reproduce the compiled tables exactly, so moving the colours
    /// into files changes nothing on screen.
    #[test]
    fn shipped_files_reproduce_the_compiled_tables() {
        let d = Dirs { shipped: shipped(), user: None };
        for t in Theme::ALL {
            let path = d.shipped_file(t.key());
            let (def, warn) = parse(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap();
            assert!(warn.is_empty(), "{warn:?}");
            assert_eq!(def.colors.len(), COLOR_KEYS.len(), "{}: every token is in the file", t.key());
            assert!(def.extends.is_none() && def.apps.is_empty() && def.fonts.is_empty() && def.backdrop.is_empty());
            let r = resolve(t.key(), &d);
            assert!(r.warnings.is_empty(), "{:?}", r.warnings);
            assert_eq!(r.tokens, *t.builtin(), "{}", t.key());
            assert_eq!((r.family, r.custom, r.chain.clone()), (t, false, vec![t.key().to_string()]));
        }
        // Paper's os-theme palette is the shipped /etc/os/theme/theme.toml palette.
        let defaults = std::fs::read_to_string(shipped().join("../../../../etc/os/theme/theme.toml")).unwrap();
        let values = os_theme_values(&resolve("paper", &d));
        for hue in ["action", "agent"] {
            assert!(values.iter().any(|(k, _)| k == hue), "{hue} is printed for os-theme");
        }
        // The defaults file holds the palette keys; the hues are the theme's own and not in it.
        for (k, v) in values.into_iter().filter(|(k, _)| !["action", "agent"].contains(&k.as_str())) {
            let line = format!("{k} = \"{v}\"");
            assert!(defaults.lines().any(|l| l.trim() == line), "{line} is the shipped default");
        }
    }

    #[test]
    fn a_missing_shipped_folder_falls_back_to_the_compiled_tables() {
        let root = scratch("missing");
        let r = resolve("graphite", &dirs(&root));
        assert_eq!((r.tokens, r.family), (GRAPHITE, Theme::Graphite));
        let r = resolve("nothing-here", &dirs(&root));
        assert_eq!((r.name.as_str(), r.tokens, r.family), ("paper", PAPER, Theme::Paper));
        assert!(r.warnings.iter().any(|w| w.contains("no theme named nothing-here")));
        let r = resolve("../etc", &dirs(&root));
        assert_eq!(r.name, "paper");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn user_files_override_and_inherit_in_order() {
        let root = scratch("merge");
        let d = dirs(&root);
        put(d.shipped_file("graphite"), "[colors]\ndesk = \"#101010\"\nink = \"#eeeeee\"\n");
        // (b) an override of a shipped theme: only the keys it sets.
        put(d.user_file("graphite").unwrap(), "[colors]\nink = \"#dddddd\"\n");
        let g = resolve("graphite", &d);
        assert_eq!((g.tokens.desk, g.tokens.ink, g.tokens.panel), (0x101010, 0xdddddd, GRAPHITE.panel));
        assert!(!g.custom);
        // (a) a new theme over it: its own keys, then graphite's (overridden), then the compiled table.
        put(d.user_file("midnight").unwrap(), "name = \"Midnight\"\nextends = \"graphite\"\n[colors]\naction = \"#ff00aa\"\n[apps]\nansi_1 = \"#ff00aa\"\n");
        let m = resolve("midnight", &d);
        assert_eq!((m.display.as_str(), m.family, m.custom), ("Midnight", Theme::Graphite, true));
        assert_eq!((m.tokens.action, m.tokens.ink, m.tokens.desk, m.tokens.agent), (0xff00aa, 0xdddddd, 0x101010, GRAPHITE.agent));
        assert_eq!(m.chain, vec!["midnight".to_string(), "graphite".to_string()]);
        // Every file of the chain is watched, the absent ones too.
        assert!(m.sources.contains(&d.shipped_file("midnight")) && m.sources.contains(&d.user_file("graphite").unwrap()));
        // A theme of three links; the closest link wins.
        put(d.user_file("dusk").unwrap(), "extends = \"midnight\"\n[colors]\naction = \"#00ff00\"\n");
        let k = resolve("dusk", &d);
        assert_eq!((k.tokens.action, k.tokens.ink, k.family, k.display.as_str()), (0x00ff00, 0xdddddd, Theme::Graphite, "Dusk"));
        // No extends: paper underneath.
        put(d.user_file("plain").unwrap(), "[colors]\naction = \"#123456\"\n");
        let p = resolve("plain", &d);
        assert_eq!((p.family, p.tokens.desk, p.tokens.action), (Theme::Paper, PAPER.desk, 0x123456));
        // os-theme gets the palette from the tokens and [apps] over it.
        let v = os_theme_values(&m);
        let get = |k: &str| v.iter().find(|(o, _)| o == k).map(|(_, v)| v.clone());
        assert_eq!((get("bg"), get("text"), get("gtk_theme"), get("ansi_1")), (Some("#101010".into()), Some("#dddddd".into()), Some("adw-gtk3-dark".into()), Some("#ff00aa".into())));
        // The picker lists built-ins first, then the user's own as custom.
        let names: Vec<(String, bool, bool)> = list(&d).into_iter().map(|e| (e.name, e.custom, e.overridden)).collect();
        assert_eq!(
            names,
            [("paper", false, false), ("graphite", false, true), ("signal", false, false), ("dusk", true, false), ("midnight", true, false), ("plain", true, false)]
                .map(|(n, c, o)| (n.to_string(), c, o))
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cycles_and_dangling_parents_end_at_paper() {
        let root = scratch("cycle");
        let d = dirs(&root);
        put(d.user_file("a").unwrap(), "extends = \"b\"\n[colors]\naction = \"#000001\"\n");
        put(d.user_file("b").unwrap(), "extends = \"a\"\n[colors]\naction = \"#000002\"\nagent = \"#000003\"\n");
        let r = resolve("a", &d);
        assert_eq!((r.family, r.tokens.action, r.tokens.agent, r.tokens.desk), (Theme::Paper, 0x000001, 0x000003, PAPER.desk));
        assert!(r.warnings.iter().any(|w| w.contains("cycle")), "{:?}", r.warnings);
        put(d.user_file("self").unwrap(), "extends = \"self\"\n");
        assert_eq!(resolve("self", &d).family, Theme::Paper);
        put(d.user_file("orphan").unwrap(), "extends = \"gone\"\n[colors]\nok = \"#00ff00\"\n");
        let r = resolve("orphan", &d);
        assert_eq!((r.family, r.tokens.ok), (Theme::Paper, 0x00ff00));
        assert!(r.warnings.iter().any(|w| w.contains("does not exist")));
        // A chain longer than MAX_DEPTH stops and still resolves.
        for i in 0..20 {
            put(d.user_file(&format!("l{i}")).unwrap(), &format!("extends = \"l{}\"\n", i + 1));
        }
        let r = resolve("l0", &d);
        assert_eq!(r.family, Theme::Paper);
        assert!(r.chain.len() <= MAX_DEPTH + 2);
        assert!(r.warnings.iter().any(|w| w.contains("too long")));
        // A built-in never extends anything.
        put(d.user_file("signal").unwrap(), "extends = \"paper\"\n");
        assert_eq!(resolve("signal", &d).family, Theme::Signal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_broken_file_is_skipped() {
        let root = scratch("broken");
        let d = dirs(&root);
        put(d.user_file("paper").unwrap(), "[colors]\nink = \"#00000\n");
        let r = resolve("paper", &d);
        assert_eq!(r.tokens, PAPER);
        assert!(r.warnings.iter().any(|w| w.contains("skipped")));
        // A broken theme of the user's own still resolves to its parent's colours.
        put(d.user_file("half").unwrap(), "extends = graphite\n");
        let r = resolve("half", &d);
        assert_eq!((r.name.as_str(), r.tokens), ("paper", PAPER), "nothing usable: paper");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_theme_from_the_current_one_round_trips() {
        let root = scratch("create");
        let d = Dirs { shipped: shipped(), user: Some(root.join("user")) };
        put(d.user_file("signal").unwrap(), "[colors]\naction = \"#abcdef\"\n[backdrop]\nmotion = 30\nphoto = \"~/a \\\"b\\\".png\"\n");
        let (name, file) = create_from("signal", &d).unwrap();
        assert_eq!(name, "signal-custom");
        let text = std::fs::read_to_string(&file).unwrap();
        for (k, _) in COLOR_KEYS {
            assert!(text.contains(&format!("#   {k} ")), "{k} is documented");
        }
        let (def, warn) = parse(&text).unwrap();
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(def.extends.as_deref(), Some("signal"));
        let r = resolve(&name, &d);
        assert_eq!((r.tokens, r.family, r.custom), (resolve("signal", &d).tokens, Theme::Signal, true));
        assert_eq!(r.tokens.action, 0xabcdef);
        assert_eq!(r.backdrop.get("photo").map(String::as_str), Some("~/a \"b\".png"));
        // A second copy takes the next free name; nothing is overwritten.
        assert_eq!(create_from("signal", &d).unwrap().0, "signal-custom-2");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Live reload: the files a theme lists in `sources` are what the look watches (look.rs); an edit of
    /// any of them, an override that did not exist yet included, wakes the watcher, and resolving again
    /// gives the new colours.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_edited_theme_file_wakes_the_watcher_and_resolves_anew() {
        use std::sync::mpsc::channel;
        use std::time::Duration;
        let root = scratch("live");
        let d = dirs(&root);
        put(d.user_file("live").unwrap(), "extends = \"graphite\"\n[colors]\naction = \"#000001\"\n");
        let (tx, rx) = channel();
        // Armed when spawn returns (fswatch.rs): no sleep needed before the first edit.
        crate::fswatch::spawn(resolve("live", &d).sources, move || {
            let _ = tx.send(());
        })
        .unwrap();
        let settle = |rx: &std::sync::mpsc::Receiver<()>| {
            std::thread::sleep(Duration::from_millis(100));
            while rx.try_recv().is_ok() {}
        };
        // A new override of the parent, in a folder that did not exist.
        put(d.user_file("graphite").unwrap(), "[colors]\nink = \"#abcabc\"\n");
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "the parent's new override wakes");
        // The folder's creation may wake it before the file is written: let the write land.
        settle(&rx);
        assert_eq!(resolve("live", &d).tokens.ink, 0xabcabc);
        // The theme's own file rewritten through a rename, as editors save.
        let own = d.user_file("live").unwrap();
        std::fs::write(own.with_extension("tmp"), "extends = \"graphite\"\n[colors]\naction = \"#000002\"\n").unwrap();
        std::fs::rename(own.with_extension("tmp"), &own).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "the rename wakes");
        assert_eq!(resolve("live", &d).tokens.action, 0x000002);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_solid_card_sits_between_the_window_and_the_keys() {
        assert_eq!(solid_card(Theme::Paper, &PAPER), PAPER.raised);
        let g = solid_card(Theme::Graphite, &GRAPHITE);
        assert_eq!(g, 0x262624);
        assert!(g > GRAPHITE.panel && g < GRAPHITE.well);
    }
}
