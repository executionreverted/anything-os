//! Settings extensions: Settings sections that are not built in. An app installed later (or the agent,
//! after installing it) describes its settings in one TOML file per section:
//! `/etc/os/settings.d/<id>.toml` (system, root-owned, trusted) or `~/.config/os/settings.d/<id>.toml`
//! (the user's; the agent's are marked `by = "agent"`). Settings shows them under INSTALLED with the
//! same controls as its own sections.
//!
//! - lib.rs: the model, parsing and validation with errors that name their place (`rows[2].min: ...`);
//! - policy.rs: which files a row may bind to and which programs it may run (argv only, no shell);
//! - backend.rs: reading and writing a row's value (a key in a toml/json/ini file, a get/set command
//!   pair, a systemd --user unit, a gsettings or dconf key) and running status and action commands;
//! - store.rs: the two folders, TOML <-> JSON, the user's reviews (approvals), add and remove.
//!
//! A file in the user's folder does nothing until the user reviewed it once in Settings: the review
//! is the file's SHA-256 kept in ~/.config/os/settings.json (a file the agent may not write), so a
//! changed file needs a new review.
pub mod backend;
pub mod policy;
pub mod store;

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub use policy::Env;

/// Section ids Settings already uses (an extension may not take one).
pub const RESERVED: [&str; 25] = [
    "network", "bluetooth", "display", "sound", "uisounds", "appearance", "input", "shortcuts", "power", "notifications", "datetime", "calendar", "language", "apps", "workspaces",
    "agent", "memory", "automations", "collections", "permissions", "user", "data", "updates", "about", "installed",
];

/// Where a section sits on the INSTALLED page.
pub const GROUPS: [&str; 6] = ["apps", "media", "devices", "network", "system", "other"];

/// Control types.
pub const TYPES: [&str; 11] = ["toggle", "choice", "slider", "number", "text", "path", "color", "action", "info", "status", "secret"];

const MAX_ROWS: usize = 40;

/// A text in both UI languages (Turkish falls back to English).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub en: String,
    pub tr: String,
}

impl Text {
    pub fn get(&self, tr: bool) -> &str {
        if tr && !self.tr.is_empty() {
            &self.tr
        } else {
            &self.en
        }
    }

    /// Both languages (search matches either).
    pub fn both(&self) -> String {
        format!("{} {}", self.en, self.tr)
    }

    pub fn is_empty(&self) -> bool {
        self.en.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Opt {
    pub value: String,
    pub label: Text,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The values written for on and off (default true / false).
    Toggle { on: Value, off: Value },
    Choice(Vec<Opt>),
    /// slider and number: a range stepped by `step`; `suffix` follows the value ("%", "px").
    Number { min: f64, max: f64, step: f64, suffix: String, slider: bool },
    Text,
    Path,
    Color,
    /// A button that runs a command.
    Action { button: Text, run: Vec<String> },
    /// A fixed line of text.
    Info(Text),
    /// A read-only line: the first line a command prints, re-read at most every `every` seconds.
    Status { cmd: Vec<String>, every: u64 },
}

impl Kind {
    /// The control edits a value (and so needs a backend).
    pub fn has_value(&self) -> bool {
        !matches!(self, Kind::Action { .. } | Kind::Info(_) | Kind::Status { .. })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Format {
    Toml,
    Json,
    Ini,
}

/// Where a row's value lives.
#[derive(Clone, Debug, PartialEq)]
pub enum Bind {
    /// A key (`field`, dotted for nesting; ini: `section.key`) in a file the extension owns.
    File { path: PathBuf, shown: String, format: Format, field: String },
    /// `get` prints the value; `set` receives it as the `{value}` argument.
    Command { get: Vec<String>, set: Vec<String> },
    /// A systemd --user unit: on = enabled and started.
    Unit(String),
    Gsettings { schema: String, key: String },
    Dconf(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    pub label: Text,
    pub hint: Text,
    pub kind: Kind,
    pub bind: Option<Bind>,
    /// Shown when the backend has no value yet.
    pub default: Option<Value>,
    /// Not reversible: the control asks for a second press.
    pub confirm: bool,
    /// A token, key or password: never shown, typed masked.
    pub secret: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    System,
    User,
    Agent,
}

impl Origin {
    pub fn key(self) -> &'static str {
        match self {
            Origin::System => "system",
            Origin::User => "user",
            Origin::Agent => "agent",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ext {
    pub id: String,
    pub title: Text,
    /// A Lucide icon name of the os-ui set (unknown names show a package).
    pub icon: String,
    pub group: String,
    pub words: String,
    pub origin: Origin,
    pub rows: Vec<Row>,
}

impl Ext {
    pub fn row(&self, key: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.key == key)
    }
}

/// Collects errors with the place they belong to.
struct Errs(Vec<String>);

impl Errs {
    fn add(&mut self, at: &str, msg: impl AsRef<str>) {
        self.0.push(format!("{at}: {}", msg.as_ref()));
    }
}

fn id_ok(s: &str, max: usize, extra: &[char]) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || extra.contains(&c))
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
}

/// A valid section id: a-z, 0-9 and '-', 1-40 characters, starting with a letter or digit.
pub fn section_id_ok(s: &str) -> bool {
    id_ok(s, 40, &['-'])
}

fn line_ok(s: &str) -> bool {
    !s.chars().any(char::is_control)
}

/// A text: "plain" (both languages) or {en, tr?}.
fn text(v: &Value, at: &str, max: usize, required: bool, e: &mut Errs) -> Text {
    let t = match v {
        Value::Null => Text::default(),
        Value::String(s) => Text { en: s.trim().to_string(), tr: String::new() },
        Value::Object(m) => {
            for k in m.keys().filter(|k| *k != "en" && *k != "tr") {
                e.add(at, format!("unknown language \"{k}\" (en, tr)"));
            }
            let get = |k: &str| m.get(k).and_then(Value::as_str).map(|s| s.trim().to_string()).unwrap_or_default();
            if m.get("en").is_some_and(|v| !v.is_string()) || m.get("tr").is_some_and(|v| !v.is_string()) {
                e.add(at, "en and tr are strings");
            }
            Text { en: get("en"), tr: get("tr") }
        }
        _ => {
            e.add(at, "a string or {en, tr}");
            return Text::default();
        }
    };
    if required && t.en.is_empty() {
        e.add(at, "required (give at least en)");
    }
    for s in [&t.en, &t.tr] {
        if s.chars().count() > max {
            e.add(at, format!("at most {max} characters"));
        } else if !line_ok(s) {
            e.add(at, "one line, no control characters");
        }
    }
    t
}

fn string(m: &Map<String, Value>, k: &str, at: &str, e: &mut Errs) -> Option<String> {
    match m.get(k) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_string()),
        Some(_) => {
            e.add(&format!("{at}.{k}"), "must be a string");
            None
        }
    }
}

fn number(m: &Map<String, Value>, k: &str, at: &str, e: &mut Errs) -> Option<f64> {
    match m.get(k) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() => Some(n),
            _ => {
                e.add(&format!("{at}.{k}"), "must be a number");
                None
            }
        },
    }
}

fn boolean(m: &Map<String, Value>, k: &str, at: &str, e: &mut Errs) -> bool {
    match m.get(k) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            e.add(&format!("{at}.{k}"), "must be true or false");
            false
        }
    }
}

/// An argv array: 1-16 strings, the program first. `value_slot`: must hold "{value}" exactly once.
fn argv(v: &Value, at: &str, value_slot: bool, env: &Env, e: &mut Errs) -> Vec<String> {
    let Some(list) = v.as_array() else {
        e.add(at, "an argv array of strings, program first (no shell: [\"prog\", \"arg\"])");
        return Vec::new();
    };
    let out: Vec<String> = list.iter().filter_map(|a| a.as_str().map(str::to_string)).collect();
    if out.len() != list.len() || out.is_empty() || out.len() > 16 {
        e.add(at, "1-16 strings");
        return Vec::new();
    }
    if out.iter().any(|a| a.len() > 200 || a.contains('\0') || a.contains('\n')) {
        e.add(at, "each argument is one line of at most 200 characters");
    }
    if let Err(why) = policy::program(&out[0], env) {
        e.add(at, why);
    }
    let slots = out.iter().filter(|a| *a == "{value}").count();
    if value_slot && slots != 1 {
        e.add(at, "the set command takes the value as one whole argument \"{value}\", exactly once");
    } else if !value_slot && slots > 0 {
        e.add(at, "\"{value}\" belongs only in a set command");
    }
    if out.iter().any(|a| a != "{value}" && a.contains("{value}")) {
        e.add(at, "\"{value}\" must be a whole argument, not part of one");
    }
    out
}

pub(crate) const ROW_KEYS: [&str; 26] = [
    "key", "label", "hint", "type", "text", "options", "min", "max", "step", "suffix", "on", "off", "default", "confirm", "secret", "file", "format", "field", "command", "systemd_unit",
    "gsettings", "dconf", "run", "button", "status", "every",
];

/// Words in a row key or label that mark a secret (masked, never shown).
pub fn looks_secret(s: &str) -> bool {
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| matches!(w, "token" | "key" | "password" | "passwd" | "secret" | "apikey" | "pass" | "pin" | "credential" | "credentials"))
}

fn scalar(v: &Value) -> bool {
    matches!(v, Value::Bool(_) | Value::String(_) | Value::Number(_))
}

fn bind(m: &Map<String, Value>, at: &str, kind: &Kind, env: &Env, e: &mut Errs) -> Option<Bind> {
    let given: Vec<&str> = ["file", "command", "systemd_unit", "gsettings", "dconf"].into_iter().filter(|k| m.get(*k).is_some_and(|v| !v.is_null())).collect();
    if !kind.has_value() {
        if let Some(k) = given.first() {
            e.add(&format!("{at}.{k}"), "this type has no value to bind");
        }
        return None;
    }
    if given.len() != 1 {
        e.add(at, "give exactly one backend: file (+ field, format), command {get, set}, systemd_unit, gsettings {schema, key} or dconf");
        return None;
    }
    let k = given[0];
    let place = format!("{at}.{k}");
    let b = match k {
        "file" => {
            let shown = string(m, "file", at, e)?;
            let path = match policy::file(&shown, env) {
                Ok(p) => p,
                Err(why) => {
                    e.add(&place, why);
                    return None;
                }
            };
            let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            let format = match string(m, "format", at, e).as_deref().unwrap_or(ext.as_str()) {
                "toml" => Format::Toml,
                "json" => Format::Json,
                "ini" | "conf" | "cfg" => Format::Ini,
                other => {
                    e.add(&format!("{at}.format"), format!("\"{other}\" is not toml, json or ini"));
                    return None;
                }
            };
            let field = string(m, "field", at, e).unwrap_or_default();
            if field.is_empty() || field.len() > 120 || !line_ok(&field) || field.split('.').any(|s| s.trim().is_empty() || s.contains(['=', '[', ']'])) {
                e.add(&format!("{at}.field"), "the key in the file: dotted names for nesting (ini: section.key), no '=', '[' or ']'");
            }
            Bind::File { path, shown, format, field }
        }
        "command" => {
            let c = m.get("command").and_then(Value::as_object);
            let Some(c) = c.filter(|c| c.contains_key("get") && c.contains_key("set") && c.len() == 2) else {
                e.add(&place, "{get: [argv], set: [argv with \"{value}\"]}");
                return None;
            };
            Bind::Command { get: argv(&c["get"], &format!("{place}.get"), false, env, e), set: argv(&c["set"], &format!("{place}.set"), true, env, e) }
        }
        "systemd_unit" => {
            let u = string(m, "systemd_unit", at, e)?;
            if !policy::unit_ok(&u) {
                e.add(&place, "a unit name like name.service (.service, .timer, .socket or .path)");
            }
            if !matches!(kind, Kind::Toggle { .. }) {
                e.add(&place, "a unit binds only to a toggle (enabled and running, or not)");
            }
            if m.contains_key("on") || m.contains_key("off") {
                e.add(at, "a unit toggle has no on/off values");
            }
            Bind::Unit(u)
        }
        "gsettings" => {
            let g = m.get("gsettings").and_then(Value::as_object);
            let pick = |k: &str| g.and_then(|g| g.get(k)).and_then(Value::as_str).unwrap_or("").to_string();
            let (schema, key) = (pick("schema"), pick("key"));
            let schema_ok = !schema.is_empty() && schema.len() <= 120 && schema.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') && !schema.starts_with(['.', '-']);
            let key_ok = !key.is_empty() && key.len() <= 80 && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !key.starts_with('-');
            if g.is_none_or(|g| g.len() != 2) || !schema_ok || !key_ok {
                e.add(&place, "{schema: \"org.example.app\", key: \"some-key\"}");
            }
            Bind::Gsettings { schema, key }
        }
        _ => {
            let p = string(m, "dconf", at, e)?;
            if !policy::dconf_ok(&p) {
                e.add(&place, "a dconf key path like /org/example/app/key");
            }
            Bind::Dconf(p)
        }
    };
    Some(b)
}

fn row(v: &Value, at: &str, env: &Env, e: &mut Errs) -> Option<Row> {
    let Some(m) = v.as_object() else {
        e.add(at, "a row is an object");
        return None;
    };
    for k in m.keys().filter(|k| !ROW_KEYS.contains(&k.as_str())) {
        e.add(at, format!("unknown field \"{k}\""));
    }
    let key = string(m, "key", at, e).unwrap_or_default();
    if !id_ok(&key, 40, &['_', '-']) {
        e.add(&format!("{at}.key"), "required: a-z, 0-9, '_' or '-', at most 40 characters");
    }
    let ty = string(m, "type", at, e).unwrap_or_default();
    let label = text(m.get("label").unwrap_or(&Value::Null), &format!("{at}.label"), 60, !matches!(ty.as_str(), "info"), e);
    let hint = text(m.get("hint").unwrap_or(&Value::Null), &format!("{at}.hint"), 160, false, e);
    let tat = format!("{at}.type");
    let kind = match ty.as_str() {
        "toggle" => {
            let on = m.get("on").cloned().unwrap_or(Value::Bool(true));
            let off = m.get("off").cloned().unwrap_or(Value::Bool(false));
            if !scalar(&on) || !scalar(&off) || backend::text_of(&on) == backend::text_of(&off) {
                e.add(at, "on and off are two different strings, numbers or booleans");
            }
            Kind::Toggle { on, off }
        }
        "choice" => {
            let mut opts = Vec::new();
            match m.get("options").and_then(Value::as_array) {
                Some(list) if !list.is_empty() && list.len() <= 20 => {
                    for (i, o) in list.iter().enumerate() {
                        let oat = format!("{at}.options[{i}]");
                        let (value, label) = match o {
                            Value::String(s) => (s.clone(), Text { en: s.clone(), tr: String::new() }),
                            Value::Object(om) => (om.get("value").and_then(Value::as_str).unwrap_or("").to_string(), text(om.get("label").unwrap_or(&Value::Null), &format!("{oat}.label"), 40, true, e)),
                            _ => (String::new(), Text::default()),
                        };
                        if value.is_empty() || value.len() > 80 || !line_ok(&value) || value.starts_with('-') {
                            e.add(&oat, "a value (one line, at most 80 characters, not starting with '-') or {value, label}");
                        } else if opts.iter().any(|x: &Opt| x.value == value) {
                            e.add(&oat, format!("\"{value}\" twice"));
                        }
                        opts.push(Opt { value, label });
                    }
                }
                _ => e.add(&format!("{at}.options"), "1-20 options: [\"value\", ...] or [{value, label: {en, tr}}]"),
            }
            Kind::Choice(opts)
        }
        "slider" | "number" => {
            let (min, max) = (number(m, "min", at, e), number(m, "max", at, e));
            let step = number(m, "step", at, e).unwrap_or(1.0);
            let suffix = string(m, "suffix", at, e).unwrap_or_default();
            match (min, max) {
                (Some(a), Some(b)) if a < b => {
                    if step <= 0.0 || (b - a) / step > 10_000.0 {
                        e.add(&format!("{at}.step"), "above 0, at most 10000 steps between min and max");
                    }
                }
                _ => e.add(at, "min and max are numbers, min below max"),
            }
            if suffix.chars().count() > 8 || !line_ok(&suffix) {
                e.add(&format!("{at}.suffix"), "at most 8 characters");
            }
            Kind::Number { min: min.unwrap_or(0.0), max: max.unwrap_or(1.0), step, suffix, slider: ty == "slider" }
        }
        "text" | "secret" => Kind::Text,
        "path" => Kind::Path,
        "color" => Kind::Color,
        "action" => {
            let run = match m.get("run") {
                Some(v) => argv(v, &format!("{at}.run"), false, env, e),
                None => {
                    e.add(&format!("{at}.run"), "required: the argv the button runs");
                    Vec::new()
                }
            };
            Kind::Action { button: text(m.get("button").unwrap_or(&Value::Null), &format!("{at}.button"), 24, true, e), run }
        }
        "info" => Kind::Info(text(m.get("text").unwrap_or(&Value::Null), &format!("{at}.text"), 240, true, e)),
        "status" => {
            let cmd = match m.get("status") {
                Some(v) => argv(v, &format!("{at}.status"), false, env, e),
                None => {
                    e.add(&format!("{at}.status"), "required: the argv whose first output line is shown");
                    Vec::new()
                }
            };
            let every = m.get("every").map_or(Some(30), Value::as_u64);
            if every.is_none_or(|n| !(5..=3600).contains(&n)) {
                e.add(&format!("{at}.every"), "seconds between reads, 5-3600");
            }
            Kind::Status { cmd, every: every.unwrap_or(30).clamp(5, 3600) }
        }
        _ => {
            e.add(&tat, format!("one of {}", TYPES.join(", ")));
            return None;
        }
    };
    let allowed: &[&str] = match &kind {
        Kind::Toggle { .. } => &["on", "off"],
        Kind::Choice(_) => &["options"],
        Kind::Number { .. } => &["min", "max", "step", "suffix"],
        Kind::Action { .. } => &["run", "button"],
        Kind::Info(_) => &["text"],
        Kind::Status { .. } => &["status", "every"],
        _ => &[],
    };
    for k in ["on", "off", "options", "min", "max", "step", "suffix", "run", "button", "status", "every"] {
        if m.contains_key(k) && !allowed.contains(&k) && !(k == "text" && matches!(kind, Kind::Info(_))) {
            e.add(&format!("{at}.{k}"), format!("not a field of a {ty} row"));
        }
    }
    if m.contains_key("text") && !matches!(kind, Kind::Info(_)) {
        e.add(&format!("{at}.text"), format!("not a field of a {ty} row"));
    }
    let bind = bind(m, at, &kind, env, e);
    let secret = boolean(m, "secret", at, e) || ty == "secret" || (matches!(kind, Kind::Text | Kind::Status { .. }) && (looks_secret(&key) || looks_secret(&label.en)));
    let row = Row { key, label, hint, kind, bind, default: None, confirm: boolean(m, "confirm", at, e), secret };
    let default = match m.get("default") {
        None | Some(Value::Null) => None,
        Some(v) if !row.kind.has_value() => {
            e.add(&format!("{at}.default"), format!("{v}: this type has no value"));
            None
        }
        Some(v) => match backend::check(&row, &backend::Input::from_json(v)) {
            Ok(v) => Some(v),
            Err(why) => {
                e.add(&format!("{at}.default"), why);
                None
            }
        },
    };
    Some(Row { default, ..row })
}

const TOP_KEYS: [&str; 7] = ["id", "title", "icon", "group", "words", "by", "rows"];

/// Validates a section (the JSON form of the TOML file). `source` is where it was found (System for
/// /etc/os/settings.d; otherwise `by` decides between User and Agent). Every problem is listed.
pub fn parse(v: &Value, system: bool, env: &Env) -> Result<Ext, Vec<String>> {
    let mut e = Errs(Vec::new());
    let Some(m) = v.as_object() else {
        return Err(vec!["section: an object (TOML table) with id, title and rows".into()]);
    };
    for k in m.keys().filter(|k| !TOP_KEYS.contains(&k.as_str())) {
        e.add("section", format!("unknown field \"{k}\" ({})", TOP_KEYS.join(", ")));
    }
    let id = string(m, "id", "section", &mut e).unwrap_or_default();
    if !section_id_ok(&id) {
        e.add("id", "required: a-z, 0-9 and '-', at most 40 characters");
    } else if RESERVED.contains(&id.as_str()) {
        e.add("id", format!("\"{id}\" is a built-in Settings section"));
    }
    let title = text(m.get("title").unwrap_or(&Value::Null), "title", 40, true, &mut e);
    let icon = string(m, "icon", "section", &mut e).unwrap_or_else(|| "package".into());
    if !id_ok(&icon, 40, &['-']) {
        e.add("icon", "a Lucide icon name such as package, film, globe, terminal");
    }
    let group = string(m, "group", "section", &mut e).unwrap_or_else(|| "apps".into());
    if !GROUPS.contains(&group.as_str()) {
        e.add("group", format!("one of {}", GROUPS.join(", ")));
    }
    let words = string(m, "words", "section", &mut e).unwrap_or_default();
    if words.len() > 300 || !line_ok(&words) {
        e.add("words", "search words: one line, at most 300 characters");
    }
    let origin = match (system, string(m, "by", "section", &mut e).as_deref()) {
        (true, _) => Origin::System,
        (false, Some("agent")) => Origin::Agent,
        (false, None | Some("user")) => Origin::User,
        (false, Some(other)) => {
            e.add("by", format!("\"{other}\": agent or user"));
            Origin::User
        }
    };
    let mut rows = Vec::new();
    match m.get("rows").and_then(Value::as_array) {
        Some(list) if !list.is_empty() && list.len() <= MAX_ROWS => {
            for (i, r) in list.iter().enumerate() {
                if let Some(r) = row(r, &format!("rows[{i}]"), env, &mut e) {
                    if rows.iter().any(|x: &Row| x.key == r.key) {
                        e.add(&format!("rows[{i}].key"), format!("\"{}\" twice", r.key));
                    }
                    rows.push(r);
                }
            }
        }
        _ => e.add("rows", format!("1-{MAX_ROWS} rows")),
    }
    if e.0.is_empty() {
        Ok(Ext { id, title, icon, group, words, origin, rows })
    } else {
        Err(e.0)
    }
}

/// What a row touches, in words, for the review card and for settings_section_list.
pub fn describe(row: &Row) -> String {
    let argv = |a: &[String]| a.iter().map(|s| if s.contains(' ') { format!("\"{s}\"") } else { s.clone() }).collect::<Vec<_>>().join(" ");
    let mut parts = Vec::new();
    match &row.bind {
        Some(Bind::File { shown, field, .. }) => parts.push(format!("writes {field} in {shown}")),
        Some(Bind::Command { get, set }) => parts.push(format!("reads: {} | writes: {}", argv(get), argv(set))),
        Some(Bind::Unit(u)) => parts.push(format!("enables/disables the user service {u}")),
        Some(Bind::Gsettings { schema, key }) => parts.push(format!("gsettings {schema} {key}")),
        Some(Bind::Dconf(p)) => parts.push(format!("dconf {p}")),
        None => {}
    }
    match &row.kind {
        Kind::Action { run, .. } => parts.push(format!("runs: {}", argv(run))),
        Kind::Status { cmd, every } => parts.push(format!("reads: {} (every {every} s)", argv(cmd))),
        _ => {}
    }
    if row.confirm {
        parts.push("asks twice".into());
    }
    parts.join("; ")
}

/// The path shown for a file in the home folder ("~/.config/x").
pub fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn env(home: &Path) -> Env {
        Env { home: home.to_path_buf(), path: vec![PathBuf::from("/usr/bin"), PathBuf::from("/bin")] }
    }

    fn sample() -> Value {
        json!({
            "id": "mpv", "title": {"en": "Video player", "tr": "Video oynatıcı"}, "icon": "film", "group": "media",
            "rows": [
                {"key": "hwdec", "label": "Hardware decoding", "type": "toggle", "on": "auto-safe", "off": "no", "file": "~/.config/mpv/mpv.conf", "field": "hwdec"},
                {"key": "volume", "label": "Start volume", "type": "slider", "min": 0, "max": 130, "step": 5, "suffix": "%", "file": "~/.config/mpv/mpv.conf", "field": "volume", "default": 100},
                {"key": "keep", "label": "At the end", "type": "choice", "options": ["no", "yes", {"value": "always", "label": {"en": "Always", "tr": "Her zaman"}}], "file": "~/.config/mpv/mpv.conf", "field": "keep-open"},
                {"key": "version", "label": "Version", "type": "status", "status": ["echo", "mpv 0.39"], "every": 60},
                {"key": "api_token", "label": "Token", "type": "text", "file": "~/.config/x/conf.json", "field": "auth.token"},
                {"key": "note", "type": "info", "text": "Plain text."},
                {"key": "reset", "label": "Reset", "type": "action", "button": "Reset", "run": ["echo", "reset"], "confirm": true},
                {"key": "svc", "label": "Service", "type": "toggle", "systemd_unit": "mpris-proxy.service"},
                {"key": "scheme", "label": "Scheme", "type": "choice", "options": ["default", "prefer-dark"], "gsettings": {"schema": "org.gnome.desktop.interface", "key": "color-scheme"}},
                {"key": "cmd", "label": "Level", "type": "number", "min": 1, "max": 9, "command": {"get": ["echo", "3"], "set": ["echo", "{value}"]}}
            ]
        })
    }

    #[test]
    fn a_full_section_parses() {
        let home = Path::new("/home/u");
        let x = parse(&sample(), false, &env(home)).unwrap();
        assert_eq!((x.id.as_str(), x.origin, x.rows.len()), ("mpv", Origin::User, 10));
        assert_eq!(x.title.get(true), "Video oynatıcı");
        let tok = x.row("api_token").unwrap();
        assert!(tok.secret);
        assert!(matches!(&tok.bind, Some(Bind::File { format: Format::Json, path, .. }) if path == Path::new("/home/u/.config/x/conf.json")));
        assert!(matches!(&x.row("hwdec").unwrap().bind, Some(Bind::File { format: Format::Ini, .. })));
        assert_eq!(x.row("volume").unwrap().default, Some(json!(100)));
        assert!(!x.row("hwdec").unwrap().secret);
        assert!(describe(x.row("cmd").unwrap()).contains("echo {value}"));
        let mut agent = sample();
        agent["by"] = json!("agent");
        assert_eq!(parse(&agent, false, &env(home)).unwrap().origin, Origin::Agent);
        assert_eq!(parse(&agent, true, &env(home)).unwrap().origin, Origin::System);
    }

    fn errs(v: Value) -> Vec<String> {
        parse(&v, false, &env(Path::new("/home/u"))).unwrap_err()
    }

    fn with_row(r: Value) -> Value {
        json!({"id": "t", "title": "T", "rows": [r]})
    }

    #[test]
    fn errors_name_their_place() {
        let e = errs(json!({"id": "Sound!", "title": "", "rows": [], "colour": 1}));
        assert!(e.iter().any(|m| m.starts_with("id:")), "{e:?}");
        assert!(e.iter().any(|m| m.starts_with("title:")), "{e:?}");
        assert!(e.iter().any(|m| m.starts_with("rows:")), "{e:?}");
        assert!(e.iter().any(|m| m.contains("unknown field \"colour\"")), "{e:?}");
        assert!(errs(json!({"id": "sound", "title": "x", "rows": [{"key": "a", "type": "info", "text": "x"}]}))[0].contains("built-in"));
        let e = errs(with_row(json!({"key": "a", "label": "A", "type": "slider", "min": 5, "max": 1, "file": "~/.config/a.toml", "field": "x"})));
        assert_eq!(e, vec!["rows[0]: min and max are numbers, min below max"]);
        let e = errs(with_row(json!({"key": "a", "label": "A", "type": "toggle"})));
        assert!(e[0].starts_with("rows[0]: give exactly one backend"), "{e:?}");
        let e = errs(with_row(json!({"key": "a", "label": "A", "type": "wheel"})));
        assert!(e[0].starts_with("rows[0].type: one of"), "{e:?}");
        let e = errs(with_row(json!({"key": "a", "label": "A", "type": "choice", "options": ["x", "x"], "dconf": "/a/b"})));
        assert!(e[0].starts_with("rows[0].options[1]"), "{e:?}");
        let e = errs(with_row(json!({"key": "a", "label": "A", "type": "text", "systemd_unit": "a.service"})));
        assert!(e.iter().any(|m| m.contains("only to a toggle")), "{e:?}");
        let e = errs(with_row(json!({"key": "a", "label": "A", "type": "number", "min": 0, "max": 9, "default": 12, "dconf": "/a/b"})));
        assert!(e[0].starts_with("rows[0].default"), "{e:?}");
        let e = errs(with_row(json!({"key": "a", "label": "A", "type": "info", "text": "x", "file": "~/.config/a.toml"})));
        assert!(e[0].starts_with("rows[0].file: this type has no value"), "{e:?}");
    }

    #[test]
    fn commands_are_argv_with_one_value_slot() {
        let set = |s: Value| errs(with_row(json!({"key": "a", "label": "A", "type": "text", "command": {"get": ["echo", "x"], "set": s}})));
        assert!(set(json!("echo {value}"))[0].contains("argv array"));
        assert!(set(json!(["echo", "x"]))[0].contains("exactly once"));
        assert!(set(json!(["echo", "--name={value}"])).iter().any(|m| m.contains("whole argument")));
        assert!(set(json!(["bash", "-c", "{value}"]))[0].contains("bash"));
        assert!(set(json!(["no-such-program-xyz", "{value}"]))[0].contains("not installed"));
        let e = errs(with_row(json!({"key": "a", "label": "A", "type": "action", "button": "Go", "run": ["sudo", "reboot"]})));
        assert!(e[0].starts_with("rows[0].run"), "{e:?}");
    }

    #[test]
    fn files_stay_in_their_place() {
        let file = |f: &str| errs(with_row(json!({"key": "a", "label": "A", "type": "text", "file": f, "field": "x"})));
        for f in ["/etc/passwd", "~/.bashrc", "~/.ssh/config", "~/.config/os/settings.json", "~/.config/hypr/hyprland.conf", "~/.config/systemd/user/x.service", "~/.config/../.profile", "~/.local/bin/x.toml"] {
            assert!(file(f)[0].starts_with("rows[0].file"), "{f}");
        }
        assert!(file("~/.config/a/b.yaml")[0].starts_with("rows[0].format"));
    }
}
