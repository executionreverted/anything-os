//! Structural checks for generative-UI element trees against catalog.json (no GPUI linked).
//! Errors reject the call: wrong prop type, missing required prop, enum out of range, children on a leaf.
//! Lints are warnings returned to the agent as `LINT: CODE detail` lines (design spec §8.3).
use crate::lang;
use serde_json::{Map, Value};

/// The direct-action allowlist, shared with the renderer and the shell (one source of truth).
/// Only the checks are used here; how long a run may take is the shell's concern.
#[allow(dead_code)]
#[path = "../../os-genui/src/action.rs"]
pub mod action;
/// The tile-app expressions and operations (os-genui), checked here when a tile is rendered.
#[allow(dead_code)]
#[path = "../../os-genui/src/expr.rs"]
pub mod expr;
#[allow(dead_code)]
#[path = "../../os-genui/src/ops.rs"]
pub mod ops;
/// A tile's program (every, keys, logic), checked when the tile is rendered.
#[allow(dead_code)]
#[path = "../../os-genui/src/program.rs"]
pub mod program;
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// The component schema, shared with os-genui (see catalog.json "about").
pub fn catalog() -> &'static Value {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("../catalog.json")).expect("catalog.json is valid JSON"))
}

fn components() -> &'static Map<String, Value> {
    catalog()["components"].as_object().expect("catalog.json has components")
}

pub fn tones() -> Vec<&'static str> {
    catalog()["tones"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

fn is_red_tone(tone: &str) -> bool {
    catalog()["red_tones"].as_array().into_iter().flatten().any(|t| t.as_str() == Some(tone))
}

/// Binding filters the renderer knows; anything else passes the value through (and lints).
const FILTERS: &[&str] = &[
    "round", "upper", "time", "fixed", "pct", "take", "tail", "pluck", "last", "max", "min", "sum", "abs", "sign", "day", "date", "ago", "weather", "weather_icon",
];
const CONTAINERS_NO_INK: &[&str] = &["Stack", "Grid"];
/// Components that write the tile's state under their `key` (os-genui INTERACTIVE).
pub const INTERACTIVE: &[&str] = &["Checklist", "Toggle", "Slider", "Stepper", "Segmented", "Input"];
/// Tile-app components that keep something in the state under their `key` (Form: a draft, Records: a
/// list it shows, Timer: its start and elapsed time).
const KEYED: &[&str] = &["Form", "Records", "Timer"];
/// A Records of the tile's source: `items` and neither key nor collection (os-genui apps.rs).
fn data_rows(props: &serde_json::Map<String, Value>) -> bool {
    let set = |k: &str| props.get(k).is_some_and(|v| !v.is_null() && v != "");
    set("items") && !set("key") && !set("collection")
}

/// Keys a Keypad may have.
const KEYPAD_MAX: usize = 30;
/// Actions chips per row, agent items per menu and their label lengths; Checklist items that still read
/// as a list in a tile.
pub const ACTIONS_MAX: usize = 3;
pub const MENU_MAX: usize = 6;
const CHIP_LABEL_MAX: usize = 18;
const MENU_LABEL_MAX: usize = 28;
const CONFIRM_MAX: usize = 90;
const CHECKLIST_MAX: usize = 12;
const RING_SEGMENTS: usize = 4;
const HEATMAP_CELLS: usize = 400;
const LABEL_MAX: usize = 18;
const VALUE_MAX: usize = 10;
pub const WORDS_MAX: usize = 40;

/// The Lucide names of the OS icon set, read from os-ui's icon table (one source of truth).
pub fn icon_names() -> &'static [&'static str] {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let src = include_str!("../../os-ui/src/icons.rs");
        let table = src.split("icons! {").nth(1).and_then(|t| t.split("\n}").next()).unwrap_or("");
        table.lines().filter_map(|l| l.split_once("=> \"")).filter_map(|(_, r)| r.split('"').next()).collect()
    })
}

/// The catalog as text for tool descriptions: "- Name: desc. props: a*, b (x|y)". * = required.
pub fn catalog_text() -> String {
    let mut s = String::new();
    for (name, c) in components() {
        let props: Vec<String> = c["props"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, p)| {
                let req = if p["required"].as_bool() == Some(true) { "*" } else { "" };
                match p["enum"].as_array() {
                    Some(e) => format!("{k}{req} ({})", e.iter().map(plain).collect::<Vec<_>>().join("|")),
                    None => format!("{k}{req}"),
                }
            })
            .collect();
        let kids = if c["children"].as_bool() == Some(true) { " Has children." } else { "" };
        let props = if props.is_empty() { "none".to_string() } else { props.join(", ") };
        s.push_str(&format!("- {name}: {}.{kids} props: {props}\n", c["desc"].as_str().unwrap_or("")));
    }
    s
}

fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A Chart point: a number, a numeric string, or an object with a numeric `y` or `value` (as os-genui reads it).
fn series_value(v: &Value) -> Option<f64> {
    let num = |x: &Value| x.as_f64().or_else(|| x.as_str()?.trim().trim_end_matches('%').trim().parse().ok());
    match v {
        Value::Object(o) => o.get("y").or_else(|| o.get("value")).and_then(num),
        other => num(other),
    }
}

fn is_binding(v: &Value) -> bool {
    v.as_str().map_or(false, |s| s.contains("{{"))
}

fn type_ok(ty: &str, v: &Value) -> bool {
    if is_binding(v) {
        return true;
    }
    let each = |f: fn(&Value) -> bool| v.as_array().map_or(false, |a| a.iter().all(|x| f(x) || is_binding(x)));
    match ty {
        "string" => v.is_string(),
        "text" => v.is_string() || v.is_number(),
        "number" => v.is_number(),
        "integer" => v.as_f64().map_or(false, |n| n.fract() == 0.0),
        "boolean" => v.is_boolean(),
        "switch" => v.is_boolean() || v.is_number(),
        "strings" => each(|x| x.is_string() || x.is_number()),
        "numbers" => each(Value::is_number),
        "rows" => each(|x| x.is_string() || x.is_number() || x.get("text").map_or(false, |t| t.is_string() || t.is_number())),
        "series" => each(|x| series_value(x).is_some()),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "tone" => v.as_str().map_or(false, |t| tones().contains(&t)),
        "icon" => v.is_string(),
        "ops" => v.is_object() || v.is_array(),
        _ => true,
    }
}

/// An element that shows only while its source has failed (`when: "data.gh_error != null"`): not content.
pub fn failure_state(el: &Value) -> bool {
    el["props"]["when"].as_str().is_some_and(|w| w.starts_with("data.gh_error != null"))
}

/// An element that shows only while a list is empty (`when: "len(state.cards) == 0"`, a board's one
/// empty state in place of its columns): it stands in for the content, so it is not measured as more.
pub fn empty_state(el: &Value) -> bool {
    el["props"]["when"].as_str().is_some_and(|w| w.starts_with("len(") && w.ends_with(") == 0"))
}

/// A failure or an empty state: shown instead of the tile's content, never beside it.
pub fn stand_in(el: &Value) -> bool {
    failure_state(el) || empty_state(el)
}

/// What one walk over a tree learned. Errors reject; lints warn; the counts feed tile, slide and desktop lint.
#[derive(Default)]
pub struct Report {
    pub errors: Vec<String>,
    pub lints: Vec<String>,
    /// Red (R2) elements: red tones, a Gauge or Progress past warn, a Chart highlight, a Timeline now, an accent
    /// Shape item.
    pub accents: usize,
    /// Visual weight in "lines" (see `units`), compared with the density budget of the tile size.
    pub units: usize,
    pub words: usize,
    pub prose_chars: usize,
    pub types: BTreeSet<String>,
    /// Paths of Metric, Display, Gauge and Chart values that are literal numbers without est:true.
    pub unsourced: Vec<String>,
    /// A Metric, Display, Gauge or Chart is present.
    pub hero: bool,
    /// Headings and Card titles, to catch a repeated tile title.
    pub headings: Vec<String>,
    /// All visible text, for the language check.
    pub text: String,
    /// Headline strings made only of times, weekdays and dates: (path, text, what they name). See [`static_times`].
    pub stamps: Vec<(String, String, Stamp)>,
    pub root_type: String,
    /// Actions rows in the tree.
    pub actions: usize,
    /// `key`s of interactive elements, to catch two writing the same state entry.
    pub state_keys: Vec<String>,
    /// The Forms around the element being checked (their fields write into their drafts).
    forms: Vec<String>,
    /// State keys the tree's operations and Forms write, and the lists its Records show.
    written: Vec<String>,
    records: Vec<(String, String)>,
    /// Interactive elements, Forms, Timers, Keypads and keys that do something: the tile is a tool.
    pub tools: usize,
}

impl Report {
    pub fn check(el: &Value, path: &str) -> Report {
        let mut r = Report { root_type: el["type"].as_str().unwrap_or("").to_string(), ..Default::default() };
        r.walk(el, path);
        for (at, key) in std::mem::take(&mut r.records) {
            if !r.written.iter().any(|w| *w == key) {
                r.lints.push(format!("RECORDS {at}: nothing in the tile adds to \"{key}\" (a Form with to:\"{key}\", or an append)"));
            }
        }
        r
    }

    /// A block shown only while a gh source has failed (the "install", "sign in" line) or a list is
    /// empty is checked like the rest but adds nothing to the tile's density, words, types or accents.
    fn walk(&mut self, el: &Value, path: &str) {
        if !stand_in(el) {
            return self.walk_inner(el, path);
        }
        let (units, words, prose, types, accents, hero) = (self.units, self.words, self.prose_chars, self.types.clone(), self.accents, self.hero);
        self.walk_inner(el, path);
        (self.units, self.words, self.prose_chars, self.types, self.accents, self.hero) = (units, words, prose, types, accents, hero);
    }

    fn walk_inner(&mut self, el: &Value, path: &str) {
        let Some(obj) = el.as_object() else {
            self.errors.push(format!("{path}: an element must be an object {{type, props, children}}"));
            return;
        };
        let ty = obj.get("type").and_then(Value::as_str).unwrap_or("");
        let Some(def) = components().get(ty) else {
            let names: Vec<&str> = components().keys().map(String::as_str).collect();
            self.errors.push(format!("{path}: unknown type \"{ty}\". Allowed: {}", names.join(", ")));
            return;
        };
        let empty = Map::new();
        let props = match obj.get("props") {
            None | Some(Value::Null) => &empty,
            Some(Value::Object(p)) => p,
            Some(_) => {
                self.errors.push(format!("{path}.props: must be an object"));
                &empty
            }
        };
        self.check_props(ty, def, props, path);
        self.measure(ty, props, path);
        let container = def["children"].as_bool() == Some(true);
        let form = (ty == "Form").then(|| props.get("key").and_then(Value::as_str).unwrap_or("").to_string());
        if let Some(f) = &form {
            self.forms.push(f.clone());
        }
        match obj.get("children") {
            None | Some(Value::Null) => {}
            Some(_) if !container => self.errors.push(format!("{path}: {ty} is a leaf and cannot have children")),
            Some(Value::Array(kids)) => {
                for (i, c) in kids.iter().enumerate() {
                    self.walk(c, &format!("{path}.children[{i}]"));
                }
            }
            Some(_) => self.errors.push(format!("{path}.children: must be an array")),
        }
        if form.is_some() {
            self.forms.pop();
        }
    }

    fn check_props(&mut self, ty: &str, def: &Value, props: &Map<String, Value>, path: &str) {
        let schema = def["props"].as_object();
        for (k, p) in schema.into_iter().flatten() {
            if p["required"].as_bool() == Some(true) && props.get(k).map_or(true, Value::is_null) {
                self.errors.push(format!("{path}: {ty} needs props.{k}"));
            }
        }
        for (k, v) in props {
            let p = schema.and_then(|s| s.get(k)).or_else(|| catalog()["common"].get(k));
            let at = format!("{path}.props.{k}");
            let Some(p) = p else {
                if ["color", "colour", "background", "bg", "fill"].contains(&k.as_str()) {
                    self.errors.push(format!("{at}: there are no colour props; use tone"));
                } else {
                    self.lints.push(format!("UNKNOWN PROP {at} (ignored by {ty})"));
                }
                continue;
            };
            if v.is_null() {
                continue;
            }
            let ty_name = p["type"].as_str().unwrap_or("");
            if !type_ok(ty_name, v) {
                let hint = if ty_name == "tone" { format!(" ({})", tones().join(", ")) } else { String::new() };
                self.errors.push(format!("{at}: expected {ty_name}{hint}, got {v}"));
                continue;
            }
            if is_binding(v) {
                continue;
            }
            if ty_name == "icon" {
                if let Some(name) = v.as_str().filter(|n| !icon_names().contains(n)) {
                    self.errors.push(format!("{at}: \"{name}\" is not an OS icon. Icons: {}", icon_names().join(", ")));
                }
            }
            if let Some(allowed) = p["enum"].as_array() {
                if !allowed.contains(v) {
                    let list: Vec<String> = allowed.iter().map(plain).collect();
                    self.errors.push(format!("{at}: {} is not one of {}", plain(v), list.join(", ")));
                }
            }
            if let Some(n) = v.as_f64() {
                let (lo, hi) = (p["min"].as_f64(), p["max"].as_f64());
                if lo.map_or(false, |lo| n < lo) || hi.map_or(false, |hi| n > hi) {
                    self.errors.push(format!("{at}: {n} is out of range ({}..{})", plain(&p["min"]), plain(&p["max"])));
                }
            }
            if let (Some(shape), Some(items)) = (p["items"].as_object(), v.as_array()) {
                for (i, it) in items.iter().enumerate() {
                    for (field, fty) in shape {
                        if !it.get(field).map_or(false, |f| type_ok(fty.as_str().unwrap_or(""), f)) && !is_binding(it) {
                            self.errors.push(format!("{at}[{i}]: needs {field} ({})", plain(fty)));
                        }
                    }
                }
            }
        }
        if let Some(m) = props.get("menu") {
            validate_items(m, &format!("{path}.props.menu"), Items::Menu, &mut self.errors);
        }
        for (k, v) in props.iter().filter(|(k, _)| schema.and_then(|s| s.get(*k)).is_some_and(|p| p["type"] == "ops")) {
            match ops::parse(v) {
                Ok(list) => {
                    self.written.extend(ops::written(&list));
                    self.tools += 1;
                }
                Err(why) => self.errors.push(format!("{path}.props.{k}: {why}")),
            }
        }
        if let Some(w) = props.get("when").and_then(Value::as_str) {
            let src = w.trim();
            let src = src.strip_prefix("{{").and_then(|x| x.strip_suffix("}}")).unwrap_or(src);
            if let Err(why) = expr::parse(src) {
                self.errors.push(format!("{path}.props.when: {why}"));
            }
        }
        match ty {
            "Button" => self.check_button(props, path),
            "Keypad" => self.check_keypad(props, path),
            // A picture that is a key: an allowed command (the Home starter's dot opens the guide).
            "Image" if props.get("run").is_some_and(|r| !r.is_null()) => {
                self.tools += 1;
                if let Err(why) = action::parse(&props["run"]) {
                    self.errors.push(format!("{path}.props.run: {why}"));
                }
            }
            "Form" => {
                if let Some(to) = props.get("to").and_then(Value::as_str) {
                    self.written.push(to.to_string());
                    // "@name" saves into a collection (checked against its schema in collections.rs).
                    let checked = match to.strip_prefix('@') {
                        Some(name) => ops::collection_name(name).map(|_| Vec::new()),
                        None => ops::key_path(to),
                    };
                    if let Err(why) = checked {
                        self.errors.push(format!("{path}.props.to: {why}"));
                    }
                }
            }
            "Records" if props.get("collection").is_some_and(|c| !c.is_null()) => {
                if props.get("key").is_some_and(|k| !k.is_null()) {
                    self.errors.push(format!("{path}: a Records has key (a state list) or collection, not both"));
                }
            }
            // The source's own rows (items, no key): nothing in the state to fill.
            "Records" if data_rows(props) => {}
            "Records" => {
                let key = props.get("key").and_then(Value::as_str).unwrap_or("");
                // A peek (`where` and `limit`: a strip's next open rows) shows a list the tile's larger
                // sizes fill; the rest must have something that adds to theirs.
                let peek = props.get("where").is_some_and(Value::is_object) && props.get("limit").is_some_and(Value::is_number);
                if !peek {
                    self.records.push((path.to_string(), key.to_string()));
                }
                if let Some(load) = props.get("load").and_then(Value::as_str) {
                    self.written.push(load.to_string());
                }
            }
            "Table" => self.check_table(props, path),
            "Glyph" => self.check_glyph(props, path),
            "Shape" => self.check_shape(props, path),
            "Actions" => self.check_actions(props, path),
            "Ring" => self.check_ring(props, path),
            "LinkCard" => self.check_link(props, path),
            "Checklist" => {
                let n = props.get("items").and_then(Value::as_array).map_or(0, Vec::len);
                if n > CHECKLIST_MAX {
                    self.lints.push(format!("CHECKLIST {path}: {n} items (max {CHECKLIST_MAX}; split it or put the rest in detail)"));
                }
            }
            "Heatmap" => {
                let n = props.get("data").and_then(Value::as_array).map_or(0, Vec::len);
                if n > HEATMAP_CELLS {
                    self.lints.push(format!("HEATMAP {path}: {n} cells (the last {HEATMAP_CELLS} are drawn)"));
                }
            }
            _ => {}
        }
        let collection_rows = ty == "Records" && (props.get("collection").is_some_and(|c| !c.is_null()) || data_rows(props));
        if (INTERACTIVE.contains(&ty) || KEYED.contains(&ty)) && !collection_rows {
            self.tools += usize::from(ty != "Records");
            match props.get("key").and_then(Value::as_str).filter(|k| !k.is_empty() && !k.contains("{{")) {
                None => self.errors.push(format!("{path}: {ty} needs props.key (the user's value is kept in the tile state under it)")),
                Some(k) if ops::key_path(k).is_err() => {
                    self.errors.push(format!("{path}.props.key: \"{k}\" is not a state key (letters, digits, _ and -; dots only to reach into a record)"))
                }
                // A Records list shows what something else writes: it shares its key.
                Some(_) if ty == "Records" => {}
                Some(k) => {
                    let full = match (self.forms.last(), ty) {
                        (Some(f), _) if INTERACTIVE.contains(&ty) => format!("{f}.{k}"),
                        _ => k.to_string(),
                    };
                    if self.state_keys.iter().any(|x| *x == full) {
                        self.errors.push(format!("{path}: key \"{k}\" is used by another interactive element; each needs its own"));
                    } else {
                        self.written.push(full.clone());
                        self.state_keys.push(full);
                    }
                }
            }
        }
        for v in props.values() {
            self.check_filters(v, path);
        }
    }

    /// A Button has exactly one of `prompt` (asks the agent), `run` (an allowed argv, see action.rs) or
    /// `do` (operations on the tile state, checked with the other ops props).
    fn check_button(&mut self, props: &Map<String, Value>, path: &str) {
        let given: Vec<&str> = ["prompt", "run", "do", "edit"].into_iter().filter(|k| props.get(*k).is_some_and(|v| !v.is_null())).collect();
        match given.as_slice() {
            // Opens the tile's own edit sheet (the user picks what the tile shows).
            ["edit"] => {}
            ["run"] => {
                self.tools += 1;
                if let Err(why) = action::parse(&props["run"]) {
                    self.errors.push(format!("{path}.props.run: {why}"));
                }
            }
            ["prompt"] => self.tools += 1,
            ["do"] => {}
            [] => self.errors.push(format!("{path}: a Button needs prompt (asks you), run (an allowed command) or do (operations on the tile state)")),
            _ => self.errors.push(format!("{path}: a Button has one of prompt, run, do or edit, not {}", given.join(" and "))),
        }
    }

    /// Keypad keys: a short label and exactly one of do, run, prompt, url or copy.
    fn check_keypad(&mut self, props: &Map<String, Value>, path: &str) {
        let keys = props.get("keys").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        if keys.is_empty() || keys.len() > KEYPAD_MAX {
            self.errors.push(format!("{path}.props.keys: 1 to {KEYPAD_MAX} keys"));
        }
        for (i, k) in keys.iter().enumerate() {
            let at = format!("{path}.props.keys[{i}]");
            let label = k.get("label").map(plain).unwrap_or_default();
            // A key with an icon shows the icon alone; its label is the tooltip, so it may be longer.
            let icon = k.get("icon").and_then(Value::as_str).filter(|i| !i.is_empty());
            let max = if icon.is_some() { 24 } else { 8 };
            if label.trim().is_empty() || label.chars().count() > max {
                self.errors.push(format!("{at}.label: 1 to {max} characters (a key, not a sentence)"));
            }
            // A bound icon (a play key that turns into pause) is checked when it is drawn, as a chip's is.
            if let Some(i) = icon.filter(|i| !i.contains("{{") && !icon_names().contains(i)) {
                self.errors.push(format!("{at}.icon: \"{i}\" is not an OS icon"));
            }
            let given: Vec<&str> = ["do", "run", "prompt", "url", "file", "copy"].into_iter().filter(|x| k.get(*x).is_some_and(|v| !v.is_null())).collect();
            match given.as_slice() {
                ["do"] => match ops::parse(&k["do"]) {
                    Ok(list) => self.written.extend(ops::written(&list)),
                    Err(why) => self.errors.push(format!("{at}.do: {why}")),
                },
                ["run"] => {
                    if let Err(why) = action::parse(&k["run"]) {
                        self.errors.push(format!("{at}.run: {why}"));
                    }
                }
                ["url"] if !k["url"].as_str().is_some_and(|u| u.starts_with("https://") || u.starts_with("http://")) => {
                    self.errors.push(format!("{at}.url: an http(s) address"))
                }
                // A file or folder (absolute, ~/, or bound to the source's path) opened with its app.
                ["file"] if !k["file"].as_str().is_some_and(|f| f.starts_with('/') || f.starts_with("~/") || f.starts_with("{{")) => {
                    self.errors.push(format!("{at}.file: a path (/... or ~/...)"))
                }
                ["prompt" | "url" | "file" | "copy"] => {}
                _ => self.errors.push(format!("{at}: exactly one of do, run, prompt, url, file or copy")),
            }
            if let Some(span) = k.get("span").filter(|s| !s.as_u64().is_some_and(|n| (1..=6).contains(&n))) {
                self.errors.push(format!("{at}.span: 1 to 6 columns, got {span}"));
            }
        }
        self.tools += 1;
    }

    /// Chips: see [`validate_items`].
    fn check_actions(&mut self, props: &Map<String, Value>, path: &str) {
        self.actions += 1;
        if let Some(items) = props.get("items") {
            validate_items(items, &format!("{path}.props.items"), Items::Chips, &mut self.errors);
        }
    }

    fn check_ring(&mut self, props: &Map<String, Value>, path: &str) {
        let has = |k: &str| props.get(k).is_some_and(|v| !v.is_null());
        if has("value") == has("segments") {
            self.errors.push(format!("{path}: a Ring has exactly one of value or segments"));
        }
        let n = props.get("segments").and_then(Value::as_array).map_or(0, Vec::len);
        if n > RING_SEGMENTS {
            self.lints.push(format!("RING {path}: {n} segments (the first {RING_SEGMENTS} are drawn)"));
        }
    }

    fn check_link(&mut self, props: &Map<String, Value>, path: &str) {
        let Some(url) = props.get("url").and_then(Value::as_str).filter(|u| !u.contains("{{")) else { return };
        if url.starts_with("http://") {
            self.lints.push(format!("HTTP LINK {path}: use https"));
        } else if !url.starts_with("https://") {
            self.errors.push(format!("{path}.props.url: a web link (https://...)"));
        }
    }

    fn check_table(&mut self, props: &Map<String, Value>, path: &str) {
        for (i, row) in props.get("rows").and_then(Value::as_array).into_iter().flatten().enumerate() {
            if !row.is_array() && !is_binding(row) {
                self.errors.push(format!("{path}.props.rows[{i}]: a row is an array of cells"));
            }
        }
    }

    fn check_glyph(&mut self, props: &Map<String, Value>, path: &str) {
        let Some(rows) = props.get("bitmap").and_then(Value::as_array) else {
            if props.get("weather").is_none_or(Value::is_null) {
                self.errors.push(format!("{path}.props: a Glyph needs a bitmap or a weather code"));
            }
            return;
        };
        let rows: Vec<&str> = rows.iter().filter_map(Value::as_str).collect();
        let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
        if rows.len() > 16 || width > 16 {
            self.errors.push(format!("{path}.props.bitmap: {width}x{} is larger than 16x16", rows.len()));
        }
        if rows.iter().any(|r| r.chars().any(|c| c != '0' && c != '1')) {
            self.errors.push(format!("{path}.props.bitmap: rows are strings of 0 and 1"));
        }
        let lit = rows.iter().map(|r| r.chars().filter(|c| *c == '1').count()).sum::<usize>();
        if lit < 8 {
            self.lints.push(format!("GLYPH {path} has {lit} lit cells (min 8)"));
        }
    }

    /// Shape items as os-genui draws them: one of line [x1,y1,x2,y2], rect [x,y,w,h], ring [cx,cy,r] or
    /// arc [cx,cy,r,from,to], optional weight 1|2 and accent: true.
    fn check_shape(&mut self, props: &Map<String, Value>, path: &str) {
        let Some(items) = props.get("items").and_then(Value::as_array) else { return };
        for (i, it) in items.iter().enumerate() {
            let at = format!("{path}.props.items[{i}]");
            let geom = [("line", 4), ("rect", 4), ("ring", 3), ("arc", 5)];
            let given: Vec<(&str, usize)> = geom.into_iter().filter(|(k, _)| it.get(*k).is_some()).collect();
            match given.as_slice() {
                [(kind, n)] => {
                    let coords = it[*kind].as_array().filter(|a| a.len() == *n && a.iter().all(Value::is_number));
                    if coords.is_none() {
                        self.errors.push(format!("{at}.{kind}: an array of {n} numbers"));
                    }
                }
                _ => self.errors.push(format!("{at}: exactly one of line, rect, ring or arc")),
            }
            match it.get("weight") {
                None | Some(Value::Null) => {}
                Some(w) if matches!(w.as_f64(), Some(n) if n == 1.0 || n == 2.0) => {}
                Some(w) => self.errors.push(format!("{at}.weight: the number 1 or 2, got {w}")),
            }
            if it.get("accent").map_or(false, |a| !a.is_boolean()) {
                self.errors.push(format!("{at}: accent is true or false"));
            }
        }
    }

    fn check_filters(&mut self, v: &Value, path: &str) {
        match v {
            Value::String(s) => {
                for binding in s.split("{{").skip(1).filter_map(|b| b.split("}}").next()) {
                    if let Some(src) = binding.trim_start().strip_prefix('=') {
                        if let Err(why) = expr::parse(src) {
                            self.errors.push(format!("{path}: {{{{={src}}}}}: {why}"));
                        }
                        continue;
                    }
                    for f in binding.split('|').skip(1) {
                        let name = f.split(':').next().unwrap_or("").trim();
                        if !FILTERS.contains(&name) {
                            self.lints.push(format!("FILTER {path}: unknown filter \"{name}\" (passed through)"));
                        }
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| self.check_filters(x, path)),
            Value::Object(o) => o.values().for_each(|x| self.check_filters(x, path)),
            _ => {}
        }
    }

    /// Counts accents, density, words and heroes, and the per-element lints.
    fn measure(&mut self, ty: &str, props: &Map<String, Value>, path: &str) {
        if !CONTAINERS_NO_INK.contains(&ty) {
            self.types.insert(ty.to_string());
        }
        let p = |k: &str| props.get(k).unwrap_or(&Value::Null);
        // Bound rows count as three, or as many as a `|take:n` filter lets through.
        let taken = |v: &Value| v.as_str().and_then(|s| s.split("|take:").nth(1)).and_then(|n| n.split(|c: char| !c.is_ascii_digit()).next()?.parse::<usize>().ok());
        let count = |k: &str| p(k).as_array().map_or_else(|| taken(p(k)).map_or(3, |n| n.min(3)), Vec::len);
        // Red (R2) sources.
        if p("tone").as_str().map_or(false, is_red_tone) {
            self.accents += 1;
        }
        match ty {
            "Gauge" | "Progress" => {
                if let (Some(v), Some(w)) = (p("value").as_f64(), p("warn").as_f64()) {
                    self.accents += usize::from(v >= w);
                }
            }
            "Chart" | "Heatmap" if !p("highlight").is_null() => self.accents += 1,
            "Ring" if p("segments").is_null() => {
                if let (Some(v), Some(w)) = (p("value").as_f64(), p("warn").as_f64()) {
                    self.accents += usize::from(v >= w);
                }
            }
            "Timeline" if !p("now").is_null() => self.accents += 1,
            "Shape" => {
                self.accents += p("items").as_array().into_iter().flatten().filter(|i| i["accent"].as_bool() == Some(true)).count();
            }
            // A grid layer in the action tone (a game's food) is its one red.
            "Cells" if p("toss").is_null() && p("layers").as_array().into_iter().flatten().any(|l| matches!(l["tone"].as_str(), Some("action" | "accent"))) => self.accents += 1,
            _ => {}
        }
        // Density, in lines.
        self.units += match ty {
            "Stack" | "Grid" | "Card" | "Divider" | "Skeleton" => 0,
            // A weather glyph is the sky's mark beside its temperature, an icon's weight.
            "Glyph" if !p("weather").is_null() => 1,
            "List" | "KeyValue" | "Steps" | "Timeline" | "Agenda" | "Checklist" => count("items"),
            "Table" => count("rows") + 1,
            "Form" => 1,
            // A Records of one or two rows (its limit) is that many lines.
            "Records" => p("limit").as_u64().map_or(3, |n| n.clamp(1, 3) as usize),
            "Chart" | "Calendar" | "Image" | "Pattern" | "Glyph" | "Shape" | "Heatmap" | "NowPlaying" | "Keypad" => 3,
            "Display" | "Gauge" | "Ring" | "LinkCard" | "Timer" => 2,
            _ => 1,
        };
        // Heroes and numbers that need a source.
        if matches!(ty, "Metric" | "Display" | "Gauge" | "Chart" | "Delta" | "Ring" | "Sparkline" | "Heatmap" | "Countdown" | "Timer") {
            self.hero = true;
        }
        if matches!(ty, "Metric" | "Display" | "Gauge" | "Chart" | "Delta" | "Ring" | "Sparkline" | "Heatmap") {
            let value = match ty {
                "Chart" | "Sparkline" | "Heatmap" => p("data"),
                "Ring" if !p("segments").is_null() => p("segments"),
                _ => p("value"),
            };
            let literal_number = match value {
                Value::Number(_) => true,
                Value::String(s) => !s.contains("{{") && s.chars().any(|c| c.is_ascii_digit()),
                Value::Array(a) => a.iter().any(|x| !is_binding(x) && (series_value(x).is_some() || x.get("value").is_some_and(|v| v.is_number()))),
                _ => false,
            };
            if literal_number && p("est").as_bool() != Some(true) {
                self.unsourced.push(path.to_string());
            }
        }
        if matches!(ty, "Metric" | "Display" | "Delta") {
            if let Some(v) = p("value").as_str().filter(|v| !v.contains("{{")) {
                if v.chars().count() > VALUE_MAX {
                    self.lints.push(format!("VALUE LONG {path}: \"{v}\" ({} chars, max {VALUE_MAX})", v.chars().count()));
                }
            }
        }
        if ty == "Chart" {
            if let Some(n) = p("data").as_array().map(Vec::len).filter(|n| !(3..=200).contains(n)) {
                self.lints.push(format!("CHART POINTS {path}: {n} (3-200)"));
            }
        }
        if ty == "Image" && p("src").as_str().map_or(false, |s| s.starts_with("http://")) {
            self.lints.push(format!("HTTP IMAGE {path}: use https"));
        }
        // Labels.
        let label_keys: &[&str] = match ty {
            "Badge" => &["text"],
            "Button" | "Metric" | "Display" | "Gauge" | "Progress" | "Chart" | "Delta" | "Countdown" | "Ring" | "Sparkline" | "Heatmap"
            | "Rating" | "Toggle" | "Slider" | "Stepper" | "Segmented" | "Input" | "Calendar" | "Icon" | "Timer" => &["label"],
            "Card" | "Callout" => &["title"],
            _ => &[],
        };
        for k in label_keys {
            if let Some(l) = p(k).as_str().filter(|l| !l.contains("{{") && l.chars().count() > LABEL_MAX) {
                self.lints.push(format!("LABEL LONG {path}: \"{l}\" ({} chars, max {LABEL_MAX})", l.chars().count()));
            }
        }
        if matches!(ty, "Heading") || (ty == "Card" && p("title").is_string()) {
            let k = if ty == "Heading" { "text" } else { "title" };
            self.headings.push(plain(p(k)).to_lowercase());
        }
        // Headline strings that are nothing but a time or date (lists, tables and timelines are schedules: not checked).
        for k in ["text", "label", "title", "value", "caption", "delta"] {
            if let Some(s) = p(k).as_str().filter(|s| !s.contains("{{")) {
                if let Some(st) = Stamp::parse(s) {
                    self.stamps.push((format!("{path}.props.{k}"), s.to_string(), st));
                }
            }
        }
        // Words and prose.
        for k in ["text", "label", "title", "value", "items", "by", "caption", "delta", "name", "sub", "artist", "done"] {
            self.add_text(p(k), matches!(ty, "Text" | "Markdown" | "Quote" | "Callout") && k == "text");
        }
    }

    fn add_text(&mut self, v: &Value, prose: bool) {
        match v {
            Value::String(s) => {
                let s = strip_bindings(s);
                self.words += s.split_whitespace().count();
                if prose {
                    self.prose_chars += s.chars().count();
                }
                self.text.push(' ');
                self.text.push_str(&s);
            }
            Value::Array(a) => a.iter().for_each(|x| self.add_text(x, false)),
            Value::Object(o) => ["key", "value", "label", "text"].iter().filter_map(|k| o.get(*k)).for_each(|x| self.add_text(x, false)),
            _ => {}
        }
    }
}

fn strip_bindings(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        rest = rest[start..].find("}}").map_or("", |end| &rest[start + end + 2..]);
    }
    out.push_str(rest);
    out
}

/// The local wall clock, for [`static_times`].
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub minute: u32,
    /// 0 = Monday.
    pub weekday: u32,
    pub day: u32,
    pub month: u32,
}

impl Clock {
    /// Now, from `date` (local time, as the OS tools read it).
    pub fn now() -> Option<Clock> {
        let out = crate::ostools::cmd::run("date", &["+%H %M %u %d %m"]).ok()?;
        let n: Vec<u32> = out.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        let [h, m, u, day, month] = n[..] else { return None };
        Some(Clock { minute: h * 60 + m, weekday: u.checked_sub(1)?, day, month })
    }
}

/// What a text made only of time and date words names: "14:32", "THURSDAY", "Thu, 3 Dec", "Perşembe 3 Aralık".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stamp {
    /// Times of day, in minutes after midnight.
    times: Vec<u32>,
    weekdays: Vec<u32>,
    months: Vec<u32>,
    numbers: Vec<u32>,
}

/// Weekday names (Monday first) and month names (January first), English and Turkish, folded to ASCII.
const WEEKDAYS: [&[&str]; 7] = [
    &["monday", "mon", "pazartesi", "pzt"],
    &["tuesday", "tue", "tues", "sali", "sal"],
    &["wednesday", "wed", "carsamba", "car", "crs"],
    &["thursday", "thu", "thur", "thurs", "persembe", "per", "prs"],
    &["friday", "fri", "cuma", "cum"],
    &["saturday", "sat", "cumartesi", "cmt", "cts"],
    &["sunday", "sun", "pazar", "paz"],
];
const MONTHS: [&[&str]; 12] = [
    &["january", "jan", "ocak", "oca"],
    &["february", "feb", "subat", "sub"],
    &["march", "mar", "mart"],
    &["april", "apr", "nisan", "nis"],
    &["may", "mayis"],
    &["june", "jun", "haziran", "haz"],
    &["july", "jul", "temmuz", "tem"],
    &["august", "aug", "agustos", "agu"],
    &["september", "sep", "sept", "eylul", "eyl"],
    &["october", "oct", "ekim", "eki"],
    &["november", "nov", "kasim", "kas"],
    &["december", "dec", "aralik", "ara"],
];
/// Words that may stand next to a time or date without making it something else.
const FILLER: &[&str] = &["am", "pm", "today", "bugun", "now", "simdi", "st", "nd", "rd", "th"];

impl Stamp {
    /// Some when every word is a time (HH:MM), a weekday, a month, a day or year number, or filler,
    /// and at least one is a time, weekday or month. Anything else (a score "3:1", "STANDUP 09:30",
    /// prose) is None.
    pub fn parse(s: &str) -> Option<Stamp> {
        let folded = fold(s);
        let mut st = Stamp::default();
        let mut pm = false;
        for w in folded.split(|c: char| !(c.is_ascii_alphanumeric() || c == ':')).filter(|w| !w.is_empty()) {
            if let Some((h, rest)) = w.split_once(':') {
                let m = rest.split(':').next().unwrap_or("");
                let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
                if h > 23 || m > 59 || rest.len() < 2 || !rest.chars().all(|c| c.is_ascii_digit() || c == ':') {
                    return None;
                }
                st.times.push(h * 60 + m);
            } else if let Some(d) = WEEKDAYS.iter().position(|names| names.contains(&w)) {
                st.weekdays.push(d as u32);
            } else if let Some(m) = MONTHS.iter().position(|names| names.contains(&w)) {
                st.months.push(m as u32 + 1);
            } else if FILLER.contains(&w) {
                pm |= w == "pm";
            } else {
                let digits = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                let suffix = &w[digits.len()..];
                let n = digits.parse::<u32>().ok()?;
                let ordinal = suffix.is_empty() || ["st", "nd", "rd", "th"].contains(&suffix);
                if !ordinal || !((1..=31).contains(&n) || (1900..=2200).contains(&n)) {
                    return None;
                }
                st.numbers.push(n);
            }
        }
        if pm {
            st.times.iter_mut().filter(|t| **t < 12 * 60).for_each(|t| *t += 12 * 60);
        }
        (!st.times.is_empty() || !st.weekdays.is_empty() || !st.months.is_empty()).then_some(st)
    }

    /// Names the present moment: a time within half an hour of now, today's weekday, or today's date.
    pub fn is_now(&self, now: Clock) -> bool {
        let near = |t: &u32| {
            let d = t.abs_diff(now.minute);
            d.min(24 * 60 - d) <= 30
        };
        self.times.iter().any(near)
            || self.weekdays.contains(&now.weekday)
            || (self.months.contains(&now.month) && self.numbers.contains(&now.day))
    }
}

/// Lowercase ASCII fold for matching English and Turkish names (İ/ı -> i, ş -> s, ğ -> g, ...).
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            '\u{307}' => None,
            'ı' => Some('i'),
            'ç' => Some('c'),
            'ş' => Some('s'),
            'ğ' => Some('g'),
            'ö' => Some('o'),
            'ü' => Some('u'),
            c => Some(c),
        })
        .collect()
}

/// Errors for headline text that writes the current time, weekday or date as fixed text: it would be
/// wrong a minute or a day later. Text that says what the time is for ("STANDUP 09:30"), schedules
/// (List, Table, Timeline items) and other days stay allowed.
pub fn static_times(r: &Report, now: Clock) -> Vec<String> {
    r.stamps
        .iter()
        .filter(|(_, _, st)| st.is_now(now))
        .map(|(path, s, _)| {
            format!(
                "{path}: \"{s}\" is the current time or date as fixed text, so it goes stale. Use a live binding: \
                 {{{{clock|time}}}} (14:32), {{{{clock|day}}}} (THU), {{{{clock|date}}}} (3 DEC), or {{{{ts|ago}}}} (5 MIN AGO) \
                 for a timestamp in your source; they work in any tile, with or without a source. If it is an event's \
                 own time, say what it is (\"STANDUP 09:30\")."
            )
        })
        .collect()
}

/// Density budget in lines for a tile size (§8.4 rule 7).
pub fn density_budget(size: &str) -> usize {
    match size {
        "1x1" => 2,
        "2x1" | "1x2" => 4,
        "3x1" => 7,
        "2x2" => 8,
        "6x1" => 10,
        "3x2" => 12,
        _ => 14,
    }
}

/// What a tile-level lint needs to know besides the tree.
pub struct TileContext<'a> {
    pub title: &'a str,
    pub size: &'a str,
    pub material: Option<&'a str>,
    /// Seconds between source refreshes, when the tile has a live source.
    pub source_every: Option<u64>,
    /// The numbers come from a file the user named.
    pub data_file: bool,
}

/// Tile lints (§8.3) on top of the per-element ones.
pub fn lint_tile(r: &Report, cx: &TileContext) -> Vec<String> {
    let mut lints = r.lints.clone();
    if r.accents > 1 {
        lints.push(format!("ACCENTS {} (max 1)", r.accents));
    }
    let budget = density_budget(cx.size);
    if r.units > budget {
        lints.push(format!("DENSITY {} lines (max {budget} for {})", r.units, cx.size));
    }
    if r.words > WORDS_MAX {
        lints.push(format!("WORDS {} (max {WORDS_MAX})", r.words));
    }
    if cx.size == "2x1" && r.types.len() > 4 {
        lints.push(format!("TYPES {} in a 2x1 (max 4)", r.types.len()));
    }
    if r.actions > 1 {
        lints.push(format!("ACTIONS {} rows (max 1 per tile: one set of next steps, at the bottom)", r.actions));
    }
    if r.root_type == "Card" {
        lints.push("CARD ROOT: the OS draws the tile frame; put the content at the root".into());
    }
    let title = cx.title.trim().to_lowercase();
    if !title.is_empty() && r.headings.iter().any(|h| h.trim() == title) {
        lints.push("TITLE REPEATED: the tile title is already in the header".into());
    }
    let cols = cx.size.split('x').next().and_then(|c| c.parse::<usize>().ok()).unwrap_or(2);
    let prose_lines = r.prose_chars.div_ceil(28 * cols);
    if cx.material == Some("glass") && prose_lines > 4 {
        lints.push(format!("PROSE {prose_lines} lines on glass (max 4; prose reads better on solid)"));
    }
    if cx.material == Some("ceramic") && cx.source_every.map_or(false, |s| s < 300) {
        lints.push("CERAMIC FAST SOURCE: ceramic is for today's most important fact, not a fast feed".into());
    }
    if cx.source_every.is_none() && !cx.data_file {
        for p in &r.unsourced {
            lints.push(format!("UNSOURCED NUMBER {p}: add a source, name the user's file in data_file, or set est:true"));
        }
    }
    if let Some(l) = lang::lint(&r.text) {
        lints.push(l);
    }
    lints
}

/// What the interactive elements show before the user touches them, as tile state: a Toggle's,
/// Slider's or Segmented's `value`, a Checklist's `done` per item id. So `{{state.<key>}}` binds from
/// the first frame.
pub fn state_defaults(el: &Value, out: &mut Map<String, Value>) {
    let ty = el["type"].as_str().unwrap_or("");
    let p = &el["props"];
    if let Some(key) = p["key"].as_str().filter(|k| INTERACTIVE.contains(&ty) && !k.is_empty()) {
        let value = match ty {
            "Checklist" => {
                let done: Map<String, Value> = p["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|it| match it {
                        Value::Object(o) => {
                            let text = o.get("text").map(plain)?;
                            let id = o.get("id").map(plain).filter(|s| !s.is_empty()).unwrap_or(text);
                            Some((id, Value::Bool(o.get("done").and_then(Value::as_bool).unwrap_or(false))))
                        }
                        Value::String(t) if !t.contains("{{") => Some((t.clone(), Value::Bool(false))),
                        Value::Number(n) => Some((n.to_string(), Value::Bool(false))),
                        _ => None,
                    })
                    .collect();
                Some(Value::Object(done))
            }
            "Toggle" => Some(Value::Bool(p["value"].as_bool().unwrap_or(false))),
            "Slider" | "Stepper" | "Segmented" => Some(p["value"].clone()).filter(|v| !v.is_null() && !is_binding(v)),
            _ => None,
        };
        if let Some(v) = value {
            out.insert(key.to_string(), v);
        }
    }
    // A Form's fields start in its draft; the form fills their defaults in when it saves.
    if ty == "Form" {
        return;
    }
    for c in el["children"].as_array().into_iter().flatten() {
        state_defaults(c, out);
    }
}

/// Where agent-defined items go: the tile's Actions row (chips) or its right-click menu.
#[derive(Clone, Copy, PartialEq)]
pub enum Items {
    Chips,
    Menu,
}

/// Verbs that make an item destructive: it needs danger:true and a confirm question. English words
/// match with their -s/-d/-ed/-ing forms, Turkish stems with any suffix.
const DESTRUCTIVE_EN: &[&str] = &["delete", "remove", "discard", "erase", "wipe", "clear", "uninstall", "reset", "kill", "drop", "cancel", "unsubscribe"];
const DESTRUCTIVE_TR: &[&str] = &["sil", "kaldır", "temizle", "boşalt", "iptal", "sıfırla"];

fn destructive(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.split(|c: char| !c.is_alphanumeric()).any(|w| {
        DESTRUCTIVE_TR.iter().any(|d| w.starts_with(d))
            || DESTRUCTIVE_EN.iter().any(|d| w.strip_prefix(d).is_some_and(|rest| ["", "s", "d", "ed", "ing", "ped", "ping"].contains(&rest)))
    })
}

/// Next-step items: the tile's `actions` and Actions chips (1 to 3 short verbs) or its `menu` (at most
/// MENU_MAX). Each has a label, an OS icon if any, and exactly one of: prompt (runs through you with the
/// tile referenced), url (http/https), file (an absolute or ~/ path), copy (text), refresh (true: the
/// tile's source, else asks you), run (chips only: an allowed argv) or ask (menu only: prefills the
/// input). A destructive item says so with danger:true and a confirm question the user answers first.
pub fn validate_items(items: &Value, path: &str, kind: Items, errors: &mut Vec<String>) {
    let Some(arr) = items.as_array() else {
        errors.push(format!("{path}: an array of items"));
        return;
    };
    let (max, label_max) = match kind {
        Items::Chips => (ACTIONS_MAX, CHIP_LABEL_MAX),
        Items::Menu => (MENU_MAX, MENU_LABEL_MAX),
    };
    if arr.is_empty() || arr.len() > max {
        errors.push(format!("{path}: 1 to {max} items (the obvious next steps, not everything)"));
    }
    for (i, it) in arr.iter().enumerate() {
        let at = format!("{path}[{i}]");
        let label = it.get("label").and_then(Value::as_str).unwrap_or("").trim();
        if label.is_empty() {
            errors.push(format!("{at}: needs a label (a short verb)"));
        } else if label.chars().count() > label_max {
            errors.push(format!("{at}.label: \"{label}\" is {} characters (max {label_max}; a verb like Reply)", label.chars().count()));
        }
        let mut keys = vec!["prompt", "url", "file", "copy", "refresh"];
        keys.extend(if kind == Items::Chips { &["run", "do"][..] } else { &["ask"][..] });
        let given: Vec<&str> =
            ["prompt", "url", "file", "copy", "refresh", "run", "do", "ask"].into_iter().filter(|k| it.get(*k).is_some_and(|v| !v.is_null())).collect();
        if given.len() != 1 || !keys.contains(&given[0]) {
            errors.push(format!("{at}: needs exactly one of {}", keys.join(", ")));
            continue;
        }
        let value = &it[given[0]];
        let text_ok = value.as_str().is_some_and(|s| !s.trim().is_empty());
        match given[0] {
            "run" => {
                if let Err(why) = action::parse(value) {
                    errors.push(format!("{at}.run: {why}"));
                }
            }
            "do" => {
                if let Err(why) = ops::parse(value) {
                    errors.push(format!("{at}.do: {why}"));
                }
            }
            "refresh" if value.as_bool() != Some(true) => errors.push(format!("{at}.refresh: true")),
            "url" if !value.as_str().is_some_and(|u| u.starts_with("https://") || u.starts_with("http://")) => {
                errors.push(format!("{at}.url: an http(s) address"))
            }
            "file" if !value.as_str().is_some_and(|f| f.starts_with('/') || f.starts_with("~/")) => errors.push(format!("{at}.file: an absolute or ~/ path")),
            "prompt" | "copy" | "ask" if !text_ok => errors.push(format!("{at}.{}: text", given[0])),
            _ => {}
        }
        // A bound icon (a play key that turns into pause) is checked when it is drawn, like an element's.
        if let Some(name) = it.get("icon").and_then(Value::as_str).filter(|n| !n.contains("{{") && !icon_names().contains(n)) {
            errors.push(format!("{at}.icon: \"{name}\" is not an OS icon. Icons: {}", icon_names().join(", ")));
        }
        let danger = it.get("danger").and_then(Value::as_bool) == Some(true);
        let confirm = it.get("confirm").and_then(Value::as_str).map(str::trim).filter(|c| !c.is_empty());
        let words = format!("{label} {}", it.get("prompt").and_then(Value::as_str).unwrap_or(""));
        // Operations only touch the tile's own state (and ask before writing a file): not a destructive step.
        if given[0] != "do" && (danger || destructive(&words)) && (given[0] != "prompt" || !danger || confirm.is_none()) {
            errors.push(format!(
                "{at}: a destructive step runs through you only: prompt, danger:true and confirm (the question the user answers first, e.g. \"Delete the draft?\")"
            ));
        } else if confirm.is_some_and(|c| c.chars().count() > CONFIRM_MAX) {
            errors.push(format!("{at}.confirm: at most {CONFIRM_MAX} characters"));
        }
    }
}

/// Removes emoji from every string in place; returns how many characters went.
pub fn strip_emoji(v: &mut Value) -> usize {
    match v {
        Value::String(s) => {
            let before = s.chars().count();
            let kept: String = s.chars().filter(|c| !is_emoji(*c)).collect();
            let removed = before - kept.chars().count();
            if removed > 0 {
                *s = kept.split_whitespace().collect::<Vec<_>>().join(" ");
            }
            removed
        }
        Value::Array(a) => a.iter_mut().map(strip_emoji).sum(),
        Value::Object(o) => o.values_mut().map(strip_emoji).sum(),
        _ => 0,
    }
}

fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0xFE0F | 0x200D | 0x20E3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_has_51_components() {
        assert_eq!(components().len(), 51);
    }

    #[test]
    fn icon_names_come_from_os_ui() {
        let names = icon_names();
        assert!(names.contains(&"calendar") && names.contains(&"sparkles") && names.len() > 40, "{names:?}");
        assert!(Report::check(&json!({"type": "Icon", "props": {"name": "calendar"}}), "spec").errors.is_empty());
        let bad = Report::check(&json!({"type": "Badge", "props": {"text": "x", "icon": "rocket"}}), "spec").errors;
        assert!(bad.iter().any(|e| e.contains("not an OS icon")), "{bad:?}");
    }

    /// A strip's peek at the next open rows (`where` and `limit`) shows a list the larger sizes fill;
    /// a full list with nothing that adds to it is still flagged.
    #[test]
    fn a_peek_at_a_list_needs_no_writer_of_its_own() {
        let lints = |spec: Value| Report::check(&spec, "spec").lints;
        let peek = json!({"type": "Records", "props": {"key": "tasks", "check": "done", "where": {"done": false}, "limit": 2}});
        assert!(!lints(peek).iter().any(|l| l.starts_with("RECORDS")));
        let full = json!({"type": "Records", "props": {"key": "tasks", "check": "done", "where": {"done": false}}});
        assert!(lints(full).iter().any(|l| l.starts_with("RECORDS")));
    }

    #[test]
    fn interactive_elements_need_their_own_key() {
        let errs = |spec: Value| Report::check(&spec, "spec").errors;
        assert!(errs(json!({"type": "Toggle", "props": {"label": "Lights"}})).iter().any(|e| e.contains("needs props.key")));
        assert!(errs(json!({"type": "Toggle", "props": {"label": "Lights", "key": "l"}})).is_empty());
        let twice = json!({"type": "Stack", "children": [
            {"type": "Slider", "props": {"key": "v"}}, {"type": "Input", "props": {"key": "v"}}]});
        assert!(errs(twice).iter().any(|e| e.contains("used by another")));
        let bad_mode = errs(json!({"type": "Input", "props": {"key": "q", "on_change": "shell"}}));
        assert!(bad_mode.iter().any(|e| e.contains("not one of")), "{bad_mode:?}");
    }

    #[test]
    fn actions_are_few_and_checked() {
        let chip = |i: usize| json!({"label": format!("Step {i}"), "prompt": "x"});
        let four = json!({"type": "Actions", "props": {"items": (0..4).map(chip).collect::<Vec<_>>()}});
        assert!(Report::check(&four, "spec").errors.iter().any(|e| e.contains("1 to 3 items")));
        let bad = json!({"type": "Actions", "props": {"items": [{"label": "x", "run": ["sh", "-c", "y"]}, {"label": "y"}, {"label": "z", "prompt": "p", "icon": "nope"}]}});
        assert_eq!(Report::check(&bad, "spec").errors.len(), 3);
        let two_rows = json!({"type": "Stack", "children": [
            {"type": "Actions", "props": {"items": [chip(1)]}}, {"type": "Actions", "props": {"items": [chip(2)]}}]});
        let r = Report::check(&two_rows, "spec");
        let cx = TileContext { title: "Mail", size: "2x1", material: None, source_every: None, data_file: false };
        assert!(lint_tile(&r, &cx).iter().any(|l| l.starts_with("ACTIONS 2")));
        let ok = json!({"type": "Actions", "props": {"items": [{"label": "Summarize", "icon": "sparkles", "prompt": "Summarize"}, {"label": "Next", "run": ["playerctl", "next"]}]}});
        assert!(Report::check(&ok, "spec").errors.is_empty());
    }

    #[test]
    fn items_are_short_safe_and_have_one_action() {
        let errs = |items: Value, kind: Items| {
            let mut e = Vec::new();
            validate_items(&items, "actions", kind, &mut e);
            e
        };
        let local = json!([{"label": "Open", "url": "https://example.org"}, {"label": "Notes", "file": "~/notes.md"}, {"label": "Refresh", "refresh": true}]);
        assert!(errs(local, Items::Chips).is_empty());
        assert!(errs(json!([{"label": "Reply to everyone in the thread", "prompt": "x"}]), Items::Chips).iter().any(|e| e.contains("characters")));
        assert!(errs(json!([{"label": "Go", "url": "file:///etc/passwd"}]), Items::Chips).iter().any(|e| e.contains("http(s)")));
        assert!(errs(json!([{"label": "Go", "file": "notes.md"}]), Items::Menu).iter().any(|e| e.contains("absolute")));
        assert!(errs(json!([{"label": "Ask", "ask": "x"}]), Items::Chips).iter().any(|e| e.contains("exactly one of")));
        assert!(errs(json!([{"label": "Next", "run": ["playerctl", "next"]}]), Items::Menu).iter().any(|e| e.contains("exactly one of")));
        // Destructive: only a prompt, marked danger, with the question asked first.
        assert!(errs(json!([{"label": "Delete draft", "prompt": "Delete the draft"}]), Items::Menu).iter().any(|e| e.contains("destructive")));
        assert!(errs(json!([{"label": "Sil", "prompt": "Taslağı sil", "danger": true}]), Items::Menu).iter().any(|e| e.contains("destructive")));
        assert!(errs(json!([{"label": "Delete draft", "prompt": "Delete the draft", "danger": true, "confirm": "Delete the draft?"}]), Items::Menu).is_empty());
        assert!(errs(json!([{"label": "Wipe", "copy": "x", "danger": true, "confirm": "Sure?"}]), Items::Menu).iter().any(|e| e.contains("destructive")));
        assert!(errs(json!([{"label": "Reply", "prompt": "Draft a reply, clearly"}]), Items::Chips).is_empty());
        assert!(errs(json!([]), Items::Menu).iter().any(|e| e.contains("1 to 6")));
    }

    #[test]
    fn new_components_validate_and_count() {
        let ring = |p: Value| Report::check(&json!({"type": "Ring", "props": p}), "spec");
        assert!(ring(json!({})).errors.iter().any(|e| e.contains("exactly one of value or segments")));
        assert_eq!(ring(json!({"value": 95, "warn": 90})).accents, 1);
        assert_eq!(ring(json!({"segments": [{"value": 3, "label": "a"}]})).accents, 0);
        let link = |u: &str| Report::check(&json!({"type": "LinkCard", "props": {"url": u}}), "spec");
        assert!(link("https://example.com").errors.is_empty());
        assert!(!link("file:///etc/passwd").errors.is_empty());
        assert!(link("http://example.com").lints.iter().any(|l| l.starts_with("HTTP LINK")));
        let delta = Report::check(&json!({"type": "Delta", "props": {"value": 1250, "previous": 1200}}), "spec");
        assert!(delta.errors.is_empty() && delta.unsourced.len() == 1);
        let heat = Report::check(&json!({"type": "Heatmap", "props": {"data": "{{days|pluck:n}}", "highlight": 3}}), "spec");
        assert!(heat.errors.is_empty() && heat.unsourced.is_empty() && heat.accents == 1);
        let agenda = Report::check(&json!({"type": "Agenda", "props": {"items": [{"at": "09:30", "text": "Standup"}, "Lunch"]}}), "spec");
        assert!(agenda.errors.is_empty() && agenda.units == 2, "{:?}", agenda.errors);
        let next = |items: &str| Report::check(&json!({"type": "Agenda", "props": {"items": items}}), "spec").units;
        assert_eq!((next("{{items|take:2}}"), next("{{items|take:9}}"), next("{{items}}")), (2, 3, 3), "bound rows: the take, at most three");
        let long: Vec<String> = (0..14).map(|i| format!("t{i}")).collect();
        let list = Report::check(&json!({"type": "Checklist", "props": {"key": "k", "items": long}}), "spec");
        assert!(list.lints.iter().any(|l| l.starts_with("CHECKLIST")));
        let count = Report::check(&json!({"type": "Countdown", "props": {"to": "{{next.start}}", "label": "standup"}}), "spec");
        assert!(count.errors.is_empty() && count.hero && count.unsourced.is_empty());
    }

    #[test]
    fn tile_apps_validate() {
        let errs = |spec: Value| Report::check(&spec, "spec").errors;
        let form = json!({"type": "Stack", "children": [
            {"type": "Form", "props": {"key": "entry", "to": "log"}, "children": [
                {"type": "Input", "props": {"key": "note"}}, {"type": "Segmented", "props": {"key": "habit", "options": ["Run", "Read"]}}]},
            {"type": "Input", "props": {"key": "note"}},
            {"type": "Records", "props": {"key": "log", "fields": ["habit", "ts"], "load": "entry", "delete": true}},
            {"type": "Text", "props": {"text": "{{= len(state.log)}} entries", "when": "len(state.log) > 0"}}]});
        let r = Report::check(&form, "spec");
        assert!(r.errors.is_empty() && r.lints.is_empty(), "a form field's key lives in the draft: {:?} {:?}", r.errors, r.lints);
        assert!(r.tools >= 3);
        let orphan = Report::check(&json!({"type": "Records", "props": {"key": "log"}}), "spec");
        assert!(orphan.lints.iter().any(|l| l.starts_with("RECORDS")), "{:?}", orphan.lints);
        assert!(errs(json!({"type": "Text", "props": {"text": "{{= state.n +}}"}})).iter().any(|e| e.contains("ends too early")));
        assert!(errs(json!({"type": "Text", "props": {"text": "x", "when": "rm -rf"}})).iter().any(|e| e.contains("props.when")));
        assert!(errs(json!({"type": "Timer", "props": {"key": "a b"}})).iter().any(|e| e.contains("not a state key")));
        let pad = |keys: Value| errs(json!({"type": "Keypad", "props": {"keys": keys}}));
        assert!(pad(json!([{"label": "7", "do": {"set": {"e": "=state.e + '7'"}}}, {"label": "Go", "url": "https://example.org"}])).is_empty());
        assert!(pad(json!([{"label": "7"}])).iter().any(|e| e.contains("exactly one of")));
        assert!(pad(json!([{"label": "Calculate everything", "prompt": "x"}])).iter().any(|e| e.contains("1 to 8")));
        assert!(pad(json!([])).iter().any(|e| e.contains("1 to 30")));
        let chips = |items: Value| {
            let mut e = Vec::new();
            validate_items(&items, "actions", Items::Chips, &mut e);
            e
        };
        assert!(chips(json!([{"label": "Clear", "do": {"clear": "log"}}])).is_empty(), "state operations are not destructive steps");
        assert!(chips(json!([{"label": "Copy", "do": {"copy": "=state.res"}}])).is_empty());
    }

    #[test]
    fn interactive_defaults_seed_the_state() {
        let spec = json!({"type": "Stack", "children": [
            {"type": "Toggle", "props": {"key": "lights", "label": "Lights", "value": true}},
            {"type": "Slider", "props": {"key": "vol", "value": 40}},
            {"type": "Segmented", "props": {"key": "u", "options": ["C", "F"]}},
            {"type": "Checklist", "props": {"key": "todo", "items": ["Milk", {"id": "b", "text": "Bread", "done": true}]}},
            {"type": "Input", "props": {"key": "q"}},
            {"type": "Form", "props": {"key": "f", "to": "l"}, "children": [{"type": "Toggle", "props": {"key": "t", "label": "T", "value": true}}]}]});
        let mut out = Map::new();
        state_defaults(&spec, &mut out);
        assert_eq!(Value::Object(out), json!({"lights": true, "vol": 40, "todo": {"Milk": false, "b": true}}));
    }

    #[test]
    fn type_errors_reject() {
        let r = Report::check(&json!({"type": "Progress", "props": {"value": "half"}}), "spec");
        assert!(r.errors.iter().any(|e| e.contains("expected number")), "{:?}", r.errors);
        let r = Report::check(&json!({"type": "Text", "props": {"text": "a"}, "children": []}), "spec");
        assert!(r.errors.iter().any(|e| e.contains("leaf")));
        let r = Report::check(&json!({"type": "Heading", "props": {"level": 4, "text": "x"}}), "spec");
        assert!(r.errors.iter().any(|e| e.contains("not one of")));
        let r = Report::check(&json!({"type": "Metric", "props": {"label": "x"}}), "spec");
        assert!(r.errors.iter().any(|e| e.contains("needs props.value")));
    }

    #[test]
    fn bindings_pass_type_checks() {
        let r = Report::check(&json!({"type": "List", "props": {"items": "{{feed.items|take:5}}"}}), "spec");
        assert!(r.errors.is_empty(), "{:?}", r.errors);
    }

    #[test]
    fn two_accents_lint() {
        let spec = json!({"type": "Stack", "children": [
            {"type": "Metric", "props": {"label": "CPU", "value": "{{cpu}}", "tone": "warn"}},
            {"type": "Metric", "props": {"label": "Disk", "value": "{{disk}}", "tone": "bad"}}]});
        let r = Report::check(&spec, "spec");
        let cx = TileContext { title: "System", size: "2x1", material: None, source_every: Some(60), data_file: false };
        assert!(lint_tile(&r, &cx).contains(&"ACCENTS 2 (max 1)".to_string()));
    }

    #[test]
    fn unsourced_number_fires() {
        let spec = json!({"type": "Metric", "props": {"label": "Revenue", "value": "4.2M"}});
        let r = Report::check(&spec, "spec");
        let cx = TileContext { title: "Q4", size: "1x1", material: None, source_every: None, data_file: false };
        assert!(lint_tile(&r, &cx).iter().any(|l| l.starts_with("UNSOURCED NUMBER spec")));
        let est = json!({"type": "Metric", "props": {"label": "Revenue", "value": "4.2M", "est": true}});
        assert!(Report::check(&est, "spec").unsourced.is_empty());
    }

    /// The schema names exactly the components os-genui renders.
    #[test]
    fn catalog_matches_the_renderer() {
        let lib = include_str!("../../os-genui/src/lib.rs");
        let list = lib.split("pub const COMPONENTS").nth(1).and_then(|s| s.split_once('=')?.1.split("];").next()).expect("os-genui COMPONENTS");
        let rendered: BTreeSet<&str> = list.split('"').skip(1).step_by(2).collect();
        let ours: BTreeSet<&str> = components().keys().map(String::as_str).collect();
        assert_eq!(ours, rendered);
    }

    #[test]
    fn renderer_shapes_validate() {
        let shape = json!({"type": "Shape", "props": {"rows": 6, "items": [
            {"line": [0, 6, 12, 0], "weight": 2}, {"ring": [6, 3, 2]}, {"arc": [6, 3, 3, 180, 360]}, {"rect": [1, 1, 4, 2], "accent": true}]}});
        let r = Report::check(&shape, "spec");
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.accents, 1);
        let bad = json!({"type": "Shape", "props": {"items": [{"line": [0, 1]}, {"blob": [1, 2]}, {"ring": [1, 1, 1], "weight": 3}]}});
        assert_eq!(Report::check(&bad, "spec").errors.len(), 3);
        for weight in [json!("heavy"), json!(2.5), json!(-1), json!(0), json!(true)] {
            let shape = json!({"type": "Shape", "props": {"items": [{"line": [0, 0, 1, 1], "weight": weight}]}});
            let errors = Report::check(&shape, "spec").errors;
            assert!(errors.iter().any(|e| e.contains(".weight: the number 1 or 2")), "{weight}: {errors:?}");
        }
        let fine = json!({"type": "Shape", "props": {"items": [{"line": [0, 0, 1, 1], "weight": 1}, {"ring": [2, 2, 1], "weight": 2.0}]}});
        assert!(Report::check(&fine, "spec").errors.is_empty());

        let timeline = json!({"type": "Timeline", "props": {"items": ["Kickoff", {"at": "09:00", "text": "Review"}], "now": 1}});
        assert!(Report::check(&timeline, "spec").errors.is_empty());
        let chart = json!({"type": "Chart", "props": {"data": [1, "2", {"y": 3}, {"value": 4}], "highlight": 2}});
        let r = Report::check(&chart, "spec");
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.unsourced.len(), 1);
        assert!(!Report::check(&json!({"type": "Chart", "props": {"data": [{"x": 1}]}}), "spec").errors.is_empty());

        let progress = json!({"type": "Progress", "props": {"value": 92, "warn": 85, "style": "segments"}});
        assert_eq!(Report::check(&progress, "spec").accents, 1);
        let image = json!({"type": "Image", "props": {"src": "~/Pictures/a.jpg", "caption": "Harbour", "height": 320}});
        assert!(Report::check(&image, "spec").lints.is_empty());
    }

    /// `span` is the common Grid prop on every component; Pattern's own reach has its own name.
    #[test]
    fn pattern_spans_grid_columns_and_has_a_reach() {
        let grid = json!({"type": "Grid", "props": {"columns": 12}, "children": [
            {"type": "Pattern", "props": {"kind": "rings", "span": 8, "reach": 0.6}},
            {"type": "Metric", "props": {"value": "{{v}}", "span": 4}}]});
        let r = Report::check(&grid, "spec");
        assert!(r.errors.is_empty() && r.lints.is_empty(), "{:?} {:?}", r.errors, r.lints);
        let far = Report::check(&json!({"type": "Pattern", "props": {"kind": "halftone", "reach": 3}}), "spec");
        assert!(far.errors.iter().any(|e| e.contains("props.reach: 3 is out of range")), "{:?}", far.errors);
        let half = Report::check(&json!({"type": "Pattern", "props": {"kind": "hatch", "span": 1.5}}), "spec");
        assert!(half.errors.iter().any(|e| e.contains("props.span: expected integer")), "{:?}", half.errors);
    }

    #[test]
    fn buttons_prompt_or_run() {
        let ok = |spec: Value| Report::check(&spec, "spec").errors;
        assert!(ok(json!({"type": "Button", "props": {"label": "Next", "run": ["playerctl", "-p", "spotify", "next"]}})).is_empty());
        assert!(ok(json!({"type": "Button", "props": {"label": "Ask", "prompt": "Explain"}})).is_empty());
        let both = ok(json!({"type": "Button", "props": {"label": "x", "prompt": "y", "run": ["playerctl", "next"]}}));
        assert!(both.iter().any(|e| e.contains("not prompt and run")), "{both:?}");
        assert!(ok(json!({"type": "Button", "props": {"label": "x"}})).iter().any(|e| e.contains("needs prompt")));
        assert!(ok(json!({"type": "Button", "props": {"label": "+1", "do": {"set": {"n": "=state.n + 1"}}}})).is_empty());
        let bad_do = ok(json!({"type": "Button", "props": {"label": "x", "do": {"write": "~/.bashrc", "line": "x"}}}));
        assert!(bad_do.iter().any(|e| e.contains("props.do") && e.contains("hidden")), "{bad_do:?}");
        let shell = ok(json!({"type": "Button", "props": {"label": "x", "run": "playerctl next"}}));
        assert!(shell.iter().any(|e| e.contains("expected array") || e.contains("argv")), "{shell:?}");
        let evil = ok(json!({"type": "Button", "props": {"label": "x", "run": ["sh", "-c", "rm -rf ~"]}}));
        assert!(evil.iter().any(|e| e.contains("not an allowed program")), "{evil:?}");
        let bound = ok(json!({"type": "Button", "props": {"label": "x", "run": ["playerctl", "-p", "{{player}}", "next"]}}));
        assert!(bound.iter().any(|e| e.contains("bindings")), "{bound:?}");
        // A picture that is a key: the guide opens, anything else is refused like a Button's run.
        assert_eq!(action::GUIDE, crate::kits::gallery::GUIDE_URL, "the guide tile opens the one page xdg-open allows");
        let guide = json!(["xdg-open", action::GUIDE]);
        assert!(ok(json!({"type": "Image", "props": {"src": "/usr/share/os/images/dot.png", "run": guide}})).is_empty());
        let file = ok(json!({"type": "Image", "props": {"src": "/usr/share/os/images/dot.png", "run": ["xdg-open", "file:///etc/passwd"]}}));
        assert!(file.iter().any(|e| e.contains("props.run")), "{file:?}");
    }

    #[test]
    fn image_tone_and_bound_src() {
        let ok = |spec: Value| Report::check(&spec, "spec").errors;
        assert!(ok(json!({"type": "Image", "props": {"src": "{{art}}", "tone": "color"}})).is_empty());
        assert!(!ok(json!({"type": "Image", "props": {"src": "x.png", "tone": "sepia"}})).is_empty());
    }

    /// Thursday 3 December, 14:35.
    const NOW: Clock = Clock { minute: 14 * 60 + 35, weekday: 3, day: 3, month: 12 };

    fn stale(spec: Value) -> Vec<String> {
        static_times(&Report::check(&spec, "spec"), NOW)
    }

    fn text(t: &str) -> Value {
        json!({"type": "Text", "props": {"text": t}})
    }

    #[test]
    fn static_current_times_and_dates_reject() {
        let display = json!({"type": "Display", "props": {"value": "14:32", "label": "Thu 3 Dec"}});
        let errors = stale(display);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors.iter().any(|e| e.starts_with("spec.props.value: \"14:32\"") && e.contains("{{clock|time}}")), "{errors:?}");
        for t in ["THURSDAY", "Perşembe, 3 Aralık", "PERŞEMBE", "3 ARA", "December 3rd", "2:20 PM", "Today · 14:50", "14:35:10"] {
            assert_eq!(stale(text(t)).len(), 1, "{t}");
        }
        let heading = json!({"type": "Stack", "children": [{"type": "Heading", "props": {"text": "Bugün 3 Aralık 2026"}}]});
        assert!(stale(heading)[0].starts_with("spec.children[0].props.text"));
        // Midnight wraps.
        let late = Clock { minute: 10, ..NOW };
        assert_eq!(static_times(&Report::check(&text("23:50"), "spec"), late).len(), 1);
    }

    #[test]
    fn other_times_dates_and_bindings_pass() {
        for t in [
            "3:1",
            "15:30",
            "Monday",
            "12 DEC",
            "December",
            "Standup 14:30",
            "Moved to Thursday",
            "{{clock|time}}",
            "{{clock|day}} {{clock|date}}",
            "14:32:7x",
            "25:00",
        ] {
            assert!(stale(text(t)).is_empty(), "{t}");
        }
        // Schedules are data, not the clock.
        let timeline = json!({"type": "Timeline", "props": {"items": [{"at": "14:30", "text": "Review"}]}});
        let list = json!({"type": "List", "props": {"items": ["14:30", "Thursday"]}});
        assert!(stale(timeline).is_empty() && stale(list).is_empty());
    }

    #[test]
    fn clock_filters_are_known() {
        let r = Report::check(&text("{{clock|time}} · {{t|ago}}"), "spec");
        assert!(r.lints.is_empty(), "{:?}", r.lints);
    }

    #[test]
    fn emoji_is_stripped() {
        let mut v = json!({"text": "Done ✅ today 🚀"});
        assert_eq!(strip_emoji(&mut v), 2);
        assert_eq!(v["text"], "Done today");
    }
}
