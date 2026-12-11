//! Workspace definitions (docs/workspaces.md section 4): parse, validate, merge defaults with user files,
//! split layout fields from sensitive fields, and apply hash-confirmation (section 2.4).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use toml::Table;

use crate::dsp::token_ok;
use crate::paths::Paths;
use crate::urlcheck;
use crate::util;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Floating,
    Tiled,
    Monocle,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Floating => "floating",
            Mode::Tiled => "tiled",
            Mode::Monocle => "monocle",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ttl {
    Never,
    Daily,
    Secs(i64),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Relaunch {
    Missing,
    OncePerDay,
    Never,
}

impl Relaunch {
    fn parse(s: &str) -> Option<Relaunch> {
        match s {
            "missing" => Some(Relaunch::Missing),
            "once_per_day" => Some(Relaunch::OncePerDay),
            "never" => Some(Relaunch::Never),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Policy {
    Agent,
    Fixed,
    None,
}

impl Policy {
    pub fn as_str(self) -> &'static str {
        match self {
            Policy::Agent => "agent",
            Policy::Fixed => "fixed",
            Policy::None => "none",
        }
    }
}

/// What a workspace is (the top-level `type` key): a tile board like Home, or an app workspace whose
/// [[apps]] open on entry over an empty desktop. The type decides behaviour; the other fields stay as
/// written, so switching back and forth loses nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WsType {
    /// The desktop is a tile board: the agent composes (when `tiles.policy` is agent), global tiles show
    /// when `tiles.show_global` says so, and no app is launched on entry.
    Tiles,
    /// The [[apps]] launch on entry and tile into the layout; the desktop is only the backdrop: no
    /// composing, no global tiles, the workspace's own tiles kept but hidden.
    Apps,
}

impl WsType {
    pub fn as_str(self) -> &'static str {
        match self {
            WsType::Tiles => "tiles",
            WsType::Apps => "apps",
        }
    }

    pub fn parse(s: &str) -> Option<WsType> {
        match s {
            "tiles" => Some(WsType::Tiles),
            "apps" => Some(WsType::Apps),
            _ => None,
        }
    }

    /// The type of a file without the key (back-compat): an agent that adds no tiles plus apps to open
    /// is an app workspace; anything else is a tile board.
    pub fn derive(policy: Policy, has_apps: bool) -> WsType {
        if policy == Policy::None && has_apps {
            WsType::Apps
        } else {
            WsType::Tiles
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub app: String,
    pub slot: String,
    pub relaunch: Relaunch,
}

/// Fields that start programs, open URLs or reach a prompt. Used only when confirmed.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Sensitive {
    pub brief: String,
    pub hints: Vec<String>,
    pub apps: Vec<String>,
    pub urls: Vec<String>,
    pub profile: String,
    pub web: bool,
    pub local: Vec<String>,
    pub fixed: Vec<Value>,
    /// What the OS agent is told while this workspace is on screen (the user's instructions for it).
    /// This field and the two below are left out of the hash when empty, so the definitions written
    /// before them keep their confirmation.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// A tile board that also opens its [[apps]] on entry.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub open_apps: bool,
    /// Catalog tiles placed once when the workspace is accepted: `{entry, id, params?, size?}`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub seed: Vec<Value>,
}

impl Sensitive {
    /// sha256 of the canonical JSON (serde_json maps are sorted by key).
    pub fn hash(&self) -> String {
        let v = serde_json::to_value(self).unwrap_or(Value::Null);
        util::sha256_hex(v.to_string().as_bytes())
    }
}

#[derive(Clone, Debug)]
pub struct Def {
    pub name: String,
    pub index: i64,
    pub label_en: String,
    pub label_tr: String,
    pub icon: String,
    /// Its plate hue (`HUES`), None: neutral.
    pub hue: Option<String>,
    /// Tiles or apps (`type`, derived from policy and apps when absent).
    pub kind: WsType,
    /// True when `type` was written in the file (false: derived).
    pub kind_set: bool,
    pub compose_manual: bool,
    pub ttl: Ttl,
    pub ttl_text: String,
    pub background_refresh: bool,
    pub mode: Mode,
    pub columns: Vec<(String, f64)>,
    pub default_slot: String,
    pub apps: Vec<AppEntry>,
    pub browser_slot: String,
    pub browser_relaunch: Relaunch,
    pub policy: Policy,
    /// How many tiles the composer makes by itself on entry (`tiles.compose_hint`; older files say
    /// `max`). Only a hint for the agent: the desktop has no tile limit and the user's adds are never
    /// refused.
    pub compose_hint: i64,
    pub show_global: bool,
    pub pinned: Vec<String>,
    #[allow(dead_code)] // phase 2 (habit memory)
    pub learn: bool,
    /// Sensitive fields as written in the file (validated).
    pub sens: Sensitive,
    /// Sensitive fields in effect (the file's if confirmed, else the last confirmed version).
    pub eff: Sensitive,
    pub confirmed: bool,
    pub from_user: bool,
    pub path: PathBuf,
    pub warnings: Vec<String>,
}

impl Def {
    pub fn label(&self, lang: &str) -> &str {
        if lang == "tr" && !self.label_tr.is_empty() {
            &self.label_tr
        } else {
            &self.label_en
        }
    }

    /// Effective app entries: confirmed ids, with slot/relaunch from the current file when present.
    pub fn eff_apps(&self) -> Vec<AppEntry> {
        self.eff
            .apps
            .iter()
            .map(|id| {
                self.apps.iter().find(|a| &a.app == id).cloned().unwrap_or(AppEntry {
                    app: id.clone(),
                    slot: self.default_slot.clone(),
                    relaunch: Relaunch::OncePerDay,
                })
            })
            .collect()
    }

    /// Hash of everything a compose depends on (confirmed content + tile layout).
    pub fn compose_hash(&self) -> String {
        let v = json!({
            "eff": serde_json::to_value(&self.eff).unwrap_or(Value::Null),
            "name": self.name, "label": [self.label_en, self.label_tr],
            // "max" kept as the key so hashes from before the rename stay equal (no forced recompose).
            "max": self.compose_hint, "policy": self.policy.as_str(),
        });
        util::sha256_hex(v.to_string().as_bytes())
    }

    pub fn has_column(&self, slot: &str) -> bool {
        self.columns.iter().any(|(s, _)| s == slot)
    }

    /// The agent composes this workspace's tiles: a tile board whose policy is agent.
    pub fn agent_composes(&self) -> bool {
        self.kind == WsType::Tiles && self.policy == Policy::Agent
    }

    /// Its [[apps]] are launched on entry: an app workspace, or a tile board whose confirmed
    /// `open_apps` says so (the flag starts programs, so only the confirmed value counts).
    pub fn launches_apps(&self) -> bool {
        self.kind == WsType::Apps || self.eff.open_apps
    }

    /// The tiles that belong to no workspace show here: a tile board that shows them.
    pub fn shows_global(&self) -> bool {
        self.kind == WsType::Tiles && self.show_global
    }
}

// ---------------------------------------------------------------------------------------------------
// App allowlist

#[derive(Clone, Debug)]
pub struct AppSpec {
    pub argv: Vec<String>,
    pub class: String,
}

#[derive(Clone, Debug, Default)]
pub struct Allowlist {
    pub apps: BTreeMap<String, AppSpec>,
    pub applications_dir: PathBuf,
    pub require_root_entries: bool,
}

impl Allowlist {
    pub fn load(paths: &Paths) -> Allowlist {
        let mut apps = BTreeMap::new();
        if let Ok(text) = util::read_limited(&paths.defaults.join("apps.toml"), 64 * 1024) {
            if let Ok(t) = text.parse::<Table>() {
                if let Some(toml::Value::Table(list)) = t.get("apps") {
                    for (id, v) in list {
                        let Some(tab) = v.as_table() else { continue };
                        let argv: Vec<String> = tab
                            .get("argv")
                            .and_then(|a| a.as_array())
                            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                            .unwrap_or_default();
                        let class = tab.get("class").and_then(|c| c.as_str()).unwrap_or(id).to_string();
                        if token_ok(id) && !argv.is_empty() && argv[0].starts_with('/') {
                            apps.insert(id.clone(), AppSpec { argv, class });
                        }
                    }
                }
            }
        }
        Allowlist {
            apps,
            applications_dir: paths.applications.clone(),
            require_root_entries: std::env::var_os("OS_WS_APPLICATIONS").is_none(),
        }
    }

    /// Allowlist entry first, then a system desktop entry `<applications>/<id>.desktop`.
    pub fn resolve(&self, id: &str) -> Option<AppSpec> {
        if !token_ok(id) {
            return None;
        }
        if let Some(s) = self.apps.get(id) {
            return Some(s.clone());
        }
        if id == "browser" {
            return None;
        }
        desktop_entry(&self.applications_dir.join(format!("{id}.desktop")), id, self.require_root_entries)
    }
}

fn desktop_entry(path: &Path, id: &str, require_root: bool) -> Option<AppSpec> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    if require_root && meta.uid() != 0 {
        return None;
    }
    let text = util::read_limited(path, 256 * 1024).ok()?;
    let mut in_main = false;
    let (mut exec, mut class) = (None, None);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        if let Some(v) = line.strip_prefix("Exec=") {
            exec = Some(v.to_string());
        } else if let Some(v) = line.strip_prefix("StartupWMClass=") {
            class = Some(v.to_string());
        }
    }
    let argv = split_exec(&exec?);
    if argv.is_empty() {
        return None;
    }
    Some(AppSpec { argv, class: class.unwrap_or_else(|| id.to_string()) })
}

/// Splits an `Exec=` value per the desktop-entry spec and drops field codes.
pub fn split_exec(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut any = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_q = !in_q;
                any = true;
            }
            '\\' if in_q => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ' ' | '\t' if !in_q => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            _ => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out.into_iter()
        .filter(|a| !(a.len() == 2 && a.starts_with('%') && "fFuUdDnNickvm".contains(&a[1..])))
        .map(|a| a.replace("%%", "%"))
        .collect()
}

// ---------------------------------------------------------------------------------------------------
// Parsing

/// The plate ring (os_ui::style::Plate keys), in the order a new workspace takes them: the role colours
/// (orange = action, blue = agent) come last, red is never a plate.
pub const HUES: &[&str] = &crate::plates::PLATES;

/// The hue for a new workspace: the first of `HUES` no other workspace uses, else the least used one.
pub fn free_hue<'a>(used: impl IntoIterator<Item = &'a str>) -> &'static str {
    let used: Vec<&str> = used.into_iter().collect();
    HUES.iter().copied().min_by_key(|h| used.iter().filter(|u| *u == h).count()).unwrap_or(HUES[0])
}

/// The lowest workspace number 1-9 not in `taken`.
pub fn lowest_free(taken: &[i64]) -> Option<i64> {
    (1..=9).find(|i| !taken.contains(i))
}

/// The numbers a new workspace `name` may not take: the definitions in the bar, the saved ones on the
/// shelf, and the other pending proposals.
pub fn taken_indexes(paths: &Paths, name: &str) -> Vec<i64> {
    let loaded = load_all(paths);
    let mut taken: Vec<i64> = loaded.defs.iter().chain(&loaded.saved).filter(|d| d.name != name).map(|d| d.index).collect();
    if let Ok(dir) = std::fs::read_dir(paths.proposals_dir()) {
        for e in dir.flatten() {
            let p = e.path();
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if stem == name || p.extension().and_then(|x| x.to_str()) != Some("toml") {
                continue;
            }
            if let Some(i) = util::read_limited(&p, 64 * 1024).ok().and_then(|t| t.parse::<toml::Table>().ok()).and_then(|t| t.get("index").and_then(|v| v.as_integer())) {
                taken.push(i);
            }
        }
    }
    taken
}

pub fn name_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 24
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && s != "all"
}

pub fn slot_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 16
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub fn parse_ttl(s: &str) -> Option<Ttl> {
    match s {
        "never" => return Some(Ttl::Never),
        "daily" => return Some(Ttl::Daily),
        _ => {}
    }
    // The unit is the last character; split on a char boundary (values come from user/agent files).
    let unit_start = s.char_indices().last()?.0;
    let (num, unit) = s.split_at(unit_start);
    let n: i64 = num.parse().ok()?;
    let secs = match unit {
        "m" => n * 60,
        "h" => n * 3600,
        "d" => n * 86400,
        _ => return None,
    };
    if secs < 3600 {
        return None;
    }
    Some(Ttl::Secs(secs))
}

/// Tiles the composer makes by itself on entry when a definition does not say (`tiles.compose_hint`).
pub const COMPOSE_HINT: i64 = 4;
/// The largest hint taken: a larger one is read as this (a warning, never an error).
pub const COMPOSE_HINT_MAX: i64 = 24;

const TOP_KEYS: &[&str] = &[
    "name", "index", "label", "icon", "hue", "type", "enabled", "brief", "agent", "open_apps", "compose", "refresh_ttl",
    "background_refresh", "layout", "apps", "browser", "tiles", "habits",
];

/// The longest per-workspace agent instructions (`agent`).
pub const AGENT_MAX: usize = 800;
/// The most catalog tiles a definition seeds (`[[tiles.seed]]`).
pub const SEED_MAX: usize = 12;
/// The largest params table of a seeded tile, as JSON.
const SEED_PARAMS_MAX: usize = 1024;
/// Tile sizes a seeded tile may ask for (os-mcp tiles::SIZES).
const SEED_SIZES: &[&str] = &["1x1", "2x1", "3x1", "2x2", "1x2", "3x2", "4x2", "6x1", "2x3", "3x3", "4x3"];

/// A catalog entry or kit id: `^[a-z][a-z0-9-]{0,31}$`.
fn entry_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 32 && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

struct P<'a> {
    t: &'a Table,
    sec: &'a str,
    errs: &'a mut Vec<String>,
}

impl P<'_> {
    fn key(&self, k: &str) -> String {
        if self.sec.is_empty() {
            k.to_string()
        } else {
            format!("{}.{k}", self.sec)
        }
    }
    fn str(&mut self, k: &str) -> Option<String> {
        match self.t.get(k) {
            None => None,
            Some(toml::Value::String(s)) => Some(s.clone()),
            Some(_) => {
                self.errs.push(format!("{} must be a string", self.key(k)));
                None
            }
        }
    }
    fn bool(&mut self, k: &str, d: bool) -> bool {
        match self.t.get(k) {
            None => d,
            Some(toml::Value::Boolean(b)) => *b,
            Some(_) => {
                self.errs.push(format!("{} must be true or false", self.key(k)));
                d
            }
        }
    }
    fn int(&mut self, k: &str) -> Option<i64> {
        match self.t.get(k) {
            None => None,
            Some(toml::Value::Integer(i)) => Some(*i),
            Some(_) => {
                self.errs.push(format!("{} must be an integer", self.key(k)));
                None
            }
        }
    }
    fn strs(&mut self, k: &str) -> Vec<String> {
        match self.t.get(k) {
            None => Vec::new(),
            Some(toml::Value::Array(a)) => {
                let mut out = Vec::new();
                for v in a {
                    match v.as_str() {
                        Some(s) => out.push(s.to_string()),
                        None => {
                            self.errs.push(format!("{} must be a list of strings", self.key(k)));
                            return Vec::new();
                        }
                    }
                }
                out
            }
            Some(_) => {
                self.errs.push(format!("{} must be a list of strings", self.key(k)));
                Vec::new()
            }
        }
    }
    fn unknown(&self, known: &[&str], warns: &mut Vec<String>) {
        for k in self.t.keys() {
            if !known.contains(&k.as_str()) {
                warns.push(format!("unknown key {} ignored", self.key(k)));
            }
        }
    }
}

fn sub<'a>(t: &'a Table, k: &str, errs: &mut Vec<String>) -> Option<&'a Table> {
    match t.get(k) {
        None => None,
        Some(toml::Value::Table(x)) => Some(x),
        Some(_) => {
            errs.push(format!("{k} must be a table"));
            None
        }
    }
}

/// Parses and validates one definition file. `stem` is the file stem (the name).
pub fn parse_def(stem: &str, text: &str, allow: &Allowlist) -> Result<Def, Vec<String>> {
    let mut errs: Vec<String> = Vec::new();
    let mut warns: Vec<String> = Vec::new();
    if !name_ok(stem) {
        return Err(vec!["file name must match ^[a-z][a-z0-9-]{0,23}$ and not be \"all\"".into()]);
    }
    let t: Table = match text.parse() {
        Ok(t) => t,
        Err(e) => return Err(vec![format!("not valid TOML: {}", e.message())]),
    };
    if t.contains_key("exec") {
        errs.push("exec is not allowed; use [[apps]] with an id from the app allowlist".into());
    }
    let empty = Table::new();
    let layout_t = sub(&t, "layout", &mut errs).unwrap_or(&empty);
    let browser_t = sub(&t, "browser", &mut errs).unwrap_or(&empty);
    let tiles_t = sub(&t, "tiles", &mut errs).unwrap_or(&empty);
    let habits_t = sub(&t, "habits", &mut errs).unwrap_or(&empty);

    let mut p = P { t: &t, sec: "", errs: &mut errs };
    p.unknown(TOP_KEYS, &mut warns);
    if let Some(n) = p.str("name") {
        if n != stem {
            p.errs.push("name must equal the file name".into());
        }
    }
    let index = match p.int("index") {
        Some(i) if (1..=9).contains(&i) => i,
        Some(_) => {
            p.errs.push("index must be 1-9".into());
            0
        }
        None => {
            p.errs.push("index is required (1-9)".into());
            0
        }
    };
    let (mut label_en, mut label_tr) = (stem.to_string(), String::new());
    match t.get("label") {
        None => {}
        Some(toml::Value::String(s)) => label_en = s.clone(),
        Some(toml::Value::Table(l)) => {
            let mut lp = P { t: l, sec: "label", errs: p.errs };
            if let Some(s) = lp.str("en") {
                label_en = s;
            }
            if let Some(s) = lp.str("tr") {
                label_tr = s;
            }
            lp.unknown(&["en", "tr"], &mut warns);
            p = P { t: &t, sec: "", errs: lp.errs };
        }
        Some(_) => p.errs.push("label must be a string or { en, tr }".into()),
    }
    for l in [&label_en, &label_tr] {
        if l.chars().count() > 32 || l.chars().any(|c| c.is_control()) {
            p.errs.push("labels are at most 32 characters without control characters".into());
            break;
        }
    }
    let icon = p.str("icon").unwrap_or_default();
    // A Lucide name ("gamepad-2"), "dot" or "custom" (the workspace's own SVG, os-wsfiles logo.rs).
    if !icon.is_empty() && !(icon.len() <= 24 && icon.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')) {
        p.errs.push("icon must be a short lowercase word".into());
    }
    let hue = p.str("hue");
    if hue.as_deref().is_some_and(|h| !HUES.contains(&h)) {
        p.errs.push(format!("hue must be one of {}", HUES.join(", ")));
    }
    let kind_raw = match p.str("type") {
        None => None,
        Some(k) => match WsType::parse(&k) {
            Some(k) => Some(k),
            None => {
                p.errs.push("type must be tiles or apps".into());
                None
            }
        },
    };
    let enabled = p.bool("enabled", true);
    let brief = p.str("brief").unwrap_or_default();
    if brief.chars().count() > 600 {
        p.errs.push("brief is longer than 600 characters".into());
    }
    let agent = p.str("agent").unwrap_or_default();
    if agent.chars().count() > AGENT_MAX || agent.chars().any(|c| c.is_control() && c != '\n') {
        p.errs.push(format!("agent is at most {AGENT_MAX} characters without control characters"));
    }
    let open_apps = p.bool("open_apps", false);
    let compose_manual = match p.str("compose").as_deref() {
        None | Some("on_entry") => false,
        Some("manual") => true,
        Some(_) => {
            p.errs.push("compose must be on_entry or manual".into());
            false
        }
    };
    let ttl_text = p.str("refresh_ttl").unwrap_or_else(|| "daily".into());
    let ttl = parse_ttl(&ttl_text).unwrap_or_else(|| {
        p.errs.push("refresh_ttl must be never, daily or a duration like 4h / 2d (min 1h)".into());
        Ttl::Daily
    });
    let background_refresh = p.bool("background_refresh", false);
    let errs = p.errs;

    // [layout]
    let mut lp = P { t: layout_t, sec: "layout", errs };
    lp.unknown(&["mode", "columns", "default_slot"], &mut warns);
    let mode = match lp.str("mode").as_deref() {
        None | Some("floating") => Mode::Floating,
        Some("tiled") => Mode::Tiled,
        Some("monocle") => Mode::Monocle,
        Some(_) => {
            lp.errs.push("layout.mode must be floating, tiled or monocle".into());
            Mode::Floating
        }
    };
    let col_strs = lp.strs("columns");
    let mut columns = Vec::new();
    if col_strs.is_empty() {
        columns.push(("main".to_string(), 1.0));
    } else {
        let mut sum = 0.0;
        for c in &col_strs {
            match c.split_once(':') {
                Some((slot, f)) if slot_ok(slot) => match f.parse::<f64>() {
                    Ok(x) if (0.1..=1.0).contains(&x) && !columns.iter().any(|(s, _): &(String, f64)| s == slot) => {
                        sum += x;
                        columns.push((slot.to_string(), x));
                    }
                    _ => lp.errs.push("layout.columns: each fraction must be 0.1-1 and slots unique".into()),
                },
                _ => lp.errs.push("layout.columns entries look like \"main:0.5\" (slot ^[a-z][a-z0-9-]{0,15}$)".into()),
            }
        }
        if columns.len() > 4 {
            lp.errs.push("layout.columns: at most 4 columns".into());
        }
        if !columns.is_empty() && (sum - 1.0).abs() > 0.01 {
            lp.errs.push("layout.columns: fractions must add up to 1".into());
        }
        // Files from before the tiles became a layer under the windows may keep a "tiles" column: it is
        // dropped and the window columns share its width.
        if let Some(i) = columns.iter().position(|(s, _)| s == "tiles") {
            warns.push("layout.columns: the tiles column is no longer used (tiles sit under the windows); ignored".into());
            columns.remove(i);
            let rest: f64 = columns.iter().map(|(_, f)| f).sum();
            if columns.is_empty() {
                columns.push(("main".to_string(), 1.0));
            } else {
                columns.iter_mut().for_each(|(_, f)| *f /= rest);
            }
        }
    }
    let default_slot = match lp.str("default_slot") {
        Some(s) if columns.iter().any(|(c, _)| *c == s) => s,
        Some(_) => {
            lp.errs.push("layout.default_slot must name a column".into());
            String::new()
        }
        None => columns.first().map(|(s, _)| s.clone()).unwrap_or_default(),
    };
    let mut errs = lp.errs;

    // [[apps]]
    let mut apps = Vec::new();
    match t.get("apps") {
        None => {}
        Some(toml::Value::Array(list)) => {
            for item in list {
                let Some(at) = item.as_table() else {
                    errs.push("apps must be [[apps]] tables".into());
                    continue;
                };
                let mut ap = P { t: at, sec: "apps", errs };
                ap.unknown(&["app", "slot", "relaunch"], &mut warns);
                if at.contains_key("exec") || at.contains_key("argv") || at.contains_key("command") {
                    ap.errs.push("apps: exec/argv/command are not allowed; use an app id from the allowlist".into());
                }
                let app = ap.str("app").unwrap_or_default();
                let slot = ap.str("slot").unwrap_or_else(|| default_slot.clone());
                let relaunch = match ap.str("relaunch") {
                    None => Relaunch::OncePerDay,
                    Some(r) => Relaunch::parse(&r).unwrap_or_else(|| {
                        ap.errs.push("apps.relaunch must be missing, once_per_day or never".into());
                        Relaunch::OncePerDay
                    }),
                };
                errs = ap.errs;
                if app == "browser" || allow.resolve(&app).is_none() {
                    errs.push("apps.app: unknown app id (not in /etc/os/workspaces/apps.toml or a system desktop entry)".into());
                    continue;
                }
                if !columns.iter().any(|(c, _)| *c == slot) {
                    errs.push("apps.slot must name a column".into());
                    continue;
                }
                if apps.iter().any(|a: &AppEntry| a.app == app) {
                    warns.push("apps: duplicate app id ignored".into());
                    continue;
                }
                apps.push(AppEntry { app, slot, relaunch });
            }
        }
        Some(_) => errs.push("apps must be [[apps]] tables".into()),
    }
    if apps.len() > 6 {
        errs.push("at most 6 apps".into());
    }

    // [browser]
    let mut bp = P { t: browser_t, sec: "browser", errs };
    bp.unknown(&["urls", "slot", "relaunch", "profile"], &mut warns);
    let raw_urls = bp.strs("urls");
    let browser_slot = bp.str("slot").unwrap_or_else(|| default_slot.clone());
    if !columns.iter().any(|(c, _)| *c == browser_slot) {
        bp.errs.push("browser.slot must name a column".into());
    }
    let browser_relaunch = match bp.str("relaunch").as_deref() {
        None | Some("once_per_day") => Relaunch::OncePerDay,
        Some("never") => Relaunch::Never,
        Some(_) => {
            bp.errs.push("browser.relaunch must be once_per_day or never".into());
            Relaunch::OncePerDay
        }
    };
    let profile = bp.str("profile").unwrap_or_else(|| "default".into());
    if profile != "default" && profile != "agent" {
        bp.errs.push("browser.profile must be default or agent".into());
    }
    let errs = bp.errs;
    if raw_urls.len() > 8 {
        errs.push("browser.urls: at most 8 URLs".into());
    }
    let mut urls = Vec::new();
    for u in raw_urls.iter().take(8) {
        match urlcheck::validate(u) {
            Ok(u) => urls.push(u),
            Err(why) => warns.push(format!("browser.urls: rejected URL #{} ({why})", urls.len() + 1)),
        }
    }

    // [tiles]
    let mut tp = P { t: tiles_t, sec: "tiles", errs };
    // `region` (the tiles column) is gone: older files that still set it load with an unknown-key warning.
    // `max` is the older name of `compose_hint` (it was a cap; now it is a hint and nothing is refused).
    tp.unknown(&["policy", "compose_hint", "max", "show_global", "pinned", "hints", "web", "local", "fixed", "seed"], &mut warns);
    let policy = match tp.str("policy").as_deref() {
        None | Some("agent") => Policy::Agent,
        Some("fixed") => Policy::Fixed,
        Some("none") => Policy::None,
        Some(_) => {
            tp.errs.push("tiles.policy must be agent, fixed or none".into());
            Policy::Agent
        }
    };
    // A hint never stops a definition from loading: a bad value is a warning and the default applies.
    let hint_raw = tp.t.get("compose_hint").or_else(|| tp.t.get("max"));
    let compose_hint = match hint_raw.map(|v| v.as_integer().ok_or(v)) {
        None => COMPOSE_HINT,
        Some(Err(v)) => {
            warns.push(format!("tiles.compose_hint must be a number, not {v}; using {COMPOSE_HINT}"));
            COMPOSE_HINT
        }
        Some(Ok(n)) if (0..=COMPOSE_HINT_MAX).contains(&n) => n,
        Some(Ok(n)) => {
            warns.push(format!("tiles.compose_hint {n} is outside 0-{COMPOSE_HINT_MAX}; using {}", n.clamp(0, COMPOSE_HINT_MAX)));
            n.clamp(0, COMPOSE_HINT_MAX)
        }
    };
    let show_global = tp.bool("show_global", true);
    let pinned = tp.strs("pinned");
    if pinned.len() > 8 || !pinned.iter().all(|p| token_ok(p)) {
        tp.errs.push("tiles.pinned: at most 8 tile ids".into());
    }
    let hints = tp.strs("hints");
    if hints.len() > 6 || hints.iter().any(|h| h.chars().count() > 80) {
        tp.errs.push("tiles.hints: at most 6 hints of 80 characters".into());
    }
    let web = tp.bool("web", false);
    let local = tp.strs("local");
    if !local.iter().all(|l| l == "todo" || l == "projects") {
        tp.errs.push("tiles.local: allowed sources are todo and projects".into());
    }
    if web && !local.is_empty() {
        tp.errs.push("tiles.local and tiles.web = true cannot be combined".into());
    }
    let errs = tp.errs;
    let mut fixed = Vec::new();
    match tiles_t.get("fixed") {
        None => {}
        Some(toml::Value::Array(list)) => {
            for item in list {
                let Some(ft) = item.as_table() else {
                    errs.push("tiles.fixed must be [[tiles.fixed]] tables".into());
                    continue;
                };
                let id = ft.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let kind = ft.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                let path = ft.get("path").and_then(|v| v.as_str()).unwrap_or("");
                let size = ft.get("size").and_then(|v| v.as_str()).unwrap_or("2x1");
                let prefix = format!("ws-{stem}-");
                if !id.starts_with(&prefix) || !token_ok(id) || id.contains(':') || id.contains('.') {
                    errs.push(format!("tiles.fixed.id must start with {prefix}"));
                    continue;
                }
                if kind != "file" {
                    errs.push("tiles.fixed.kind must be file".into());
                    continue;
                }
                if !path.starts_with("~/") || path.contains("..") || path.len() > 128 {
                    errs.push("tiles.fixed.path must be a file under ~".into());
                    continue;
                }
                if !["1x1", "2x1", "1x2", "2x2", "3x1", "3x2", "4x1", "4x2"].contains(&size) {
                    errs.push("tiles.fixed.size is not a known tile size".into());
                    continue;
                }
                fixed.push(json!({ "id": id, "kind": kind, "path": path, "size": size }));
            }
        }
        Some(_) => errs.push("tiles.fixed must be [[tiles.fixed]] tables".into()),
    }
    let seed = parse_seed(stem, tiles_t.get("seed"), errs);

    let mut hp = P { t: habits_t, sec: "habits", errs };
    hp.unknown(&["learn"], &mut warns);
    let learn = hp.bool("learn", true);
    let errs = hp.errs;

    if !errs.is_empty() {
        return Err(std::mem::take(errs));
    }
    let sens = Sensitive {
        brief,
        hints,
        apps: apps.iter().map(|a| a.app.clone()).collect(),
        urls,
        profile,
        web,
        local,
        fixed,
        agent,
        open_apps,
        seed,
    };
    let kind = kind_raw.unwrap_or_else(|| WsType::derive(policy, !apps.is_empty()));
    Ok(Def {
        name: stem.to_string(),
        index,
        label_en,
        label_tr,
        icon,
        hue,
        kind,
        kind_set: kind_raw.is_some(),
        compose_manual,
        ttl,
        ttl_text,
        background_refresh,
        mode,
        columns,
        default_slot,
        apps,
        browser_slot,
        browser_relaunch,
        policy,
        compose_hint,
        show_global,
        pinned,
        learn,
        eff: sens.clone(),
        sens,
        confirmed: true,
        from_user: false,
        path: PathBuf::new(),
        warnings: {
            if !enabled {
                warns.push("disabled".into());
            }
            warns
        },
    })
    .map(|mut d| {
        if !enabled {
            d.index = -d.index; // marks "disabled" for the loader
        }
        d
    })
}

/// `[[tiles.seed]]`: catalog tiles (os-mcp `tile_catalog` ids) placed once when the definition is
/// accepted; os-mcp checks the entry and its params when it places them. Each becomes
/// `{entry, id, params?, size?, cell?, fresh?}`, the id `ws-<name>-<entry>` unless one with that prefix is given.
/// `fresh = true`: the tile is part of a fresh install's desktop (Home's starter): os-mcp places it once
/// setup is done, in the language setup chose, and never on a desktop that was in use before.
fn parse_seed(stem: &str, item: Option<&toml::Value>, errs: &mut Vec<String>) -> Vec<Value> {
    let list = match item {
        None => return Vec::new(),
        Some(toml::Value::Array(list)) => list,
        Some(_) => {
            errs.push("tiles.seed must be [[tiles.seed]] tables".into());
            return Vec::new();
        }
    };
    if list.len() > SEED_MAX {
        errs.push(format!("tiles.seed: at most {SEED_MAX} tiles"));
        return Vec::new();
    }
    let prefix = format!("ws-{stem}-");
    let mut out: Vec<Value> = Vec::new();
    for item in list {
        let Some(t) = item.as_table() else {
            errs.push("tiles.seed must be [[tiles.seed]] tables".into());
            continue;
        };
        if let Some(k) = t.keys().find(|k| !["entry", "params", "size", "id", "fresh", "cell"].contains(&k.as_str())) {
            errs.push(format!("tiles.seed: unknown key {k}"));
            continue;
        }
        let entry = t.get("entry").and_then(|v| v.as_str()).unwrap_or("");
        if !entry_ok(entry) {
            errs.push("tiles.seed.entry must be a catalog id (^[a-z][a-z0-9-]{0,31}$)".into());
            continue;
        }
        let id = match t.get("id").and_then(|v| v.as_str()) {
            Some(id) if id.starts_with(&prefix) && id.len() > prefix.len() && id.len() <= 48 && token_ok(id) && !id.contains(['.', ':']) => id.to_string(),
            Some(_) => {
                errs.push(format!("tiles.seed.id must start with {prefix}"));
                continue;
            }
            None => format!("{prefix}{entry}"),
        };
        if out.iter().any(|s| s["id"] == id.as_str()) {
            errs.push(format!("tiles.seed: two tiles with the id {id} (give one its own id)"));
            continue;
        }
        let mut v = json!({ "entry": entry, "id": id });
        match t.get("size").map(|s| s.as_str()) {
            None => {}
            Some(Some(s)) if SEED_SIZES.contains(&s) => v["size"] = json!(s),
            Some(_) => {
                errs.push("tiles.seed.size is not a known tile size".into());
                continue;
            }
        }
        match t.get("params") {
            None => {}
            Some(toml::Value::Table(p)) => {
                let pj = serde_json::to_value(p).unwrap_or(Value::Null);
                if pj.to_string().len() > SEED_PARAMS_MAX {
                    errs.push(format!("tiles.seed.params: at most {SEED_PARAMS_MAX} bytes"));
                    continue;
                }
                v["params"] = pj;
            }
            Some(_) => {
                errs.push("tiles.seed.params must be a table".into());
                continue;
            }
        }
        // `cell = [col, row]`: where it goes on the workspace's grid (6 columns) when nothing is there yet.
        match t.get("cell").map(|c| c.as_array().map(|a| a.iter().map(toml::Value::as_integer).collect::<Vec<_>>())) {
            None => {}
            Some(Some(a)) if matches!(a.as_slice(), [Some(c), Some(r)] if (0..6).contains(c) && (0..100).contains(r)) => {
                v["cell"] = json!([a[0], a[1]]);
            }
            Some(_) => {
                errs.push("tiles.seed.cell is [col, row]: col 0-5, row 0-99".into());
                continue;
            }
        }
        match t.get("fresh") {
            None | Some(toml::Value::Boolean(false)) => {}
            Some(toml::Value::Boolean(true)) => v["fresh"] = json!(true),
            Some(_) => {
                errs.push("tiles.seed.fresh must be true or false".into());
                continue;
            }
        }
        out.push(v);
    }
    out
}

// ---------------------------------------------------------------------------------------------------
// Loading and merging

pub struct Loaded {
    pub defs: Vec<Def>,
    /// "<name>: <message>" lines (never include file contents).
    pub errors: Vec<String>,
    pub hidden: Vec<String>,
    /// The disabled definitions (`enabled = false`), with their own index: the cartridges on the shelf.
    pub saved: Vec<Def>,
    pub allow: Allowlist,
}

impl Loaded {
    pub fn by_name(&self, name: &str) -> Option<&Def> {
        self.defs.iter().find(|d| d.name == name)
    }
    pub fn by_index(&self, index: i64) -> Option<&Def> {
        self.defs.iter().find(|d| d.index == index)
    }
}

/// Confirmed hashes written by os-shell: `{ "confirmed": { "<name>": ["sha256:..."] } }`.
pub fn confirmed_hashes(paths: &Paths) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    let Ok(text) = util::read_limited(&paths.confirmed_hashes, 256 * 1024) else { return out };
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return out };
    if let Some(m) = v.get("confirmed").and_then(|m| m.as_object()) {
        for (k, list) in m {
            let hs = list.as_array().map(|a| a.iter().filter_map(|h| h.as_str().map(String::from)).collect()).unwrap_or_default();
            out.insert(k.clone(), hs);
        }
    }
    out
}

fn stems(dir: &Path, skip: &[&str]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("toml") {
                continue;
            }
            if let Some(s) = p.file_stem().and_then(|s| s.to_str()) {
                if !skip.contains(&s) {
                    out.insert(s.to_string());
                }
            }
        }
    }
    out
}

pub fn load_all(paths: &Paths) -> Loaded {
    let allow = Allowlist::load(paths);
    let hashes = confirmed_hashes(paths);
    let mut defs: Vec<Def> = Vec::new();
    let mut errors = Vec::new();
    let mut hidden = Vec::new();
    let mut saved = Vec::new();
    let mut all = stems(&paths.defaults, &["settings", "apps"]);
    all.extend(stems(&paths.config, &["settings"]));
    for stem in all {
        let user_path = paths.config.join(format!("{stem}.toml"));
        let def_path = paths.defaults.join(format!("{stem}.toml"));
        let from_user = user_path.is_file();
        let path = if from_user { user_path } else { def_path.clone() };
        let text = match util::read_limited(&path, 64 * 1024) {
            Ok(t) => t,
            Err(_) => {
                errors.push(format!("{stem}: cannot read the file (or it is larger than 64 KB)"));
                continue;
            }
        };
        // A user file overrides the default key by key: what it leaves out (a hue, a field added in a
        // later release) still comes from the default.
        let text = match (from_user, util::read_limited(&def_path, 64 * 1024)) {
            (true, Ok(default)) => with_defaults(&text, &default),
            _ => text,
        };
        match parse_def(&stem, &text, &allow) {
            Ok(mut d) => {
                if d.index < 0 {
                    hidden.push(stem);
                    d.index = -d.index;
                    d.from_user = from_user;
                    d.path = path;
                    saved.push(d);
                    continue;
                }
                d.from_user = from_user;
                d.path = path;
                let h = d.sens.hash();
                d.confirmed = !from_user || hashes.get(&stem).map(|l| l.contains(&h)).unwrap_or(false);
                if !d.confirmed {
                    // A user file whose sensitive fields are the ones last confirmed (or the root
                    // default's) changed only plain settings (`os-ws set`: label, hue, layout, tile
                    // policy): nothing to review.
                    let last = last_confirmed(paths, &stem, &def_path, &allow);
                    if last == d.sens {
                        d.confirmed = true;
                    } else {
                        d.eff = last;
                    }
                }
                defs.push(d);
            }
            Err(es) => {
                for e in es {
                    errors.push(format!("{stem}: {e}"));
                }
            }
        }
    }
    // Unique index among enabled definitions: the later file (alphabetical) is disabled.
    let mut seen: BTreeMap<i64, String> = BTreeMap::new();
    let mut keep = Vec::new();
    for d in defs {
        if let Some(other) = seen.get(&d.index) {
            errors.push(format!("{}: index {} is already used by {}; this definition is disabled", d.name, d.index, other));
            continue;
        }
        seen.insert(d.index, d.name.clone());
        keep.push(d);
    }
    saved.sort_by_key(|d: &Def| d.index);
    Loaded { defs: keep, errors, hidden, saved, allow }
}

/// `user` with every key it lacks taken from `default` (tables merge, any other value: the user's).
/// Text that doesn't parse is returned as it is, so its errors are reported as before.
pub fn with_defaults(user: &str, default: &str) -> String {
    fn fill(into: &mut Table, from: &Table) {
        for (k, v) in from {
            match (into.get_mut(k), v) {
                (Some(toml::Value::Table(a)), toml::Value::Table(b)) => fill(a, b),
                (Some(_), _) => {}
                (None, _) => {
                    into.insert(k.clone(), v.clone());
                }
            }
        }
    }
    let (Ok(mut u), Ok(d)) = (user.parse::<Table>(), default.parse::<Table>()) else { return user.to_string() };
    fill(&mut u, &d);
    toml::to_string(&u).unwrap_or_else(|_| user.to_string())
}

/// The last confirmed sensitive fields: `confirmed/<name>.json`, else the root default, else empty.
fn last_confirmed(paths: &Paths, stem: &str, def_path: &Path, allow: &Allowlist) -> Sensitive {
    if let Ok(text) = util::read_limited(&paths.confirmed_dir().join(format!("{stem}.json")), 256 * 1024) {
        if let Ok(s) = serde_json::from_str::<Sensitive>(&text) {
            return s;
        }
    }
    if let Ok(text) = util::read_limited(def_path, 64 * 1024) {
        if let Ok(d) = parse_def(stem, &text, allow) {
            return d.sens;
        }
    }
    Sensitive::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_file_keeps_the_defaults_it_leaves_out() {
        let default = "name = \"focus\"
index = 2
hue = \"mint\"
[layout]
mode = \"tiled\"
columns = 2
";
        let user = "name = \"focus\"
index = 2
[layout]
mode = \"monocle\"
";
        let t: Table = with_defaults(user, default).parse().unwrap();
        assert_eq!(t["hue"].as_str(), Some("mint"));
        assert_eq!(t["layout"]["mode"].as_str(), Some("monocle"), "the user's value wins");
        assert_eq!(t["layout"]["columns"].as_integer(), Some(2));
        assert_eq!(with_defaults("not = = toml", default), "not = = toml");
    }

    fn allow() -> Allowlist {
        let mut a = Allowlist::default();
        a.apps.insert("os-term".into(), AppSpec { argv: vec!["/usr/bin/os-term".into()], class: "os-terminal".into() });
        a.apps.insert("browser".into(), AppSpec { argv: vec!["/usr/bin/firefox".into()], class: "firefox".into() });
        a.applications_dir = PathBuf::from("/nonexistent");
        a
    }

    const WORK: &str = r#"
name = "work"
index = 1
label = { en = "Work", tr = "İş" }
brief = "Deep work"
[layout]
mode = "tiled"
columns = ["main:0.6", "side:0.4"]
default_slot = "main"
[[apps]]
app = "os-term"
slot = "side"
[browser]
urls = ["https://example.com/"]
[tiles]
local = ["todo"]
[[tiles.fixed]]
id = "ws-work-todo"
kind = "file"
path = "~/todo.md"
size = "2x2"
"#;

    #[test]
    fn parses_work() {
        let d = parse_def("work", WORK, &allow()).unwrap();
        assert_eq!(d.index, 1);
        assert_eq!(d.mode, Mode::Tiled);
        assert_eq!(d.columns, vec![("main".to_string(), 0.6), ("side".to_string(), 0.4)]);
        assert_eq!(d.apps[0].slot, "side");
        assert_eq!(d.sens.urls.len(), 1);
        assert_eq!(d.label("tr"), "İş");
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    }

    #[test]
    fn older_files_with_a_tiles_column_still_load() {
        let old = WORK.replace(r#"["main:0.6", "side:0.4"]"#, r#"["tiles:0.3", "main:0.42", "side:0.28"]"#).replace("[tiles]\n", "[tiles]\nregion = \"tiles\"\n");
        assert!(old.contains("region = \"tiles\"") && old.contains("tiles:0.3"));
        let d = parse_def("work", &old, &allow()).unwrap();
        // The tiles column is dropped and the window columns share its width.
        assert_eq!(d.columns.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(), vec!["main", "side"]);
        assert!((d.columns[0].1 - 0.6).abs() < 1e-9 && (d.columns[1].1 - 0.4).abs() < 1e-9, "{:?}", d.columns);
        assert_eq!(d.default_slot, "main");
        assert_eq!(d.warnings.len(), 2, "{:?}", d.warnings);
        // A file whose only column was the tiles column falls back to one main column.
        let only = parse_def("x", "index = 2\n[layout]\nmode = \"tiled\"\ncolumns = [\"tiles:1\"]\n", &allow()).unwrap();
        assert_eq!(only.columns, vec![("main".to_string(), 1.0)]);
        assert_eq!(only.default_slot, "main");
    }

    #[test]
    fn older_files_with_max_load_and_it_is_only_a_hint() {
        // An old `max` (it was a cap of 0-8) is read as the composer's hint, never an error.
        let old = WORK.replace("[tiles]
", "[tiles]
max = 4
");
        let d = parse_def("work", &old, &allow()).unwrap();
        assert_eq!(d.compose_hint, 4);
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
        assert_eq!(parse_def("work", &WORK.replace("[tiles]
", "[tiles]
max = 0
"), &allow()).unwrap().compose_hint, 0);
        // The new name wins over the old one.
        let both = WORK.replace("[tiles]
", "[tiles]
max = 2
compose_hint = 9
");
        assert_eq!(parse_def("work", &both, &allow()).unwrap().compose_hint, 9);
        // Out of range or not a number: a warning and a usable value, the definition still loads.
        let big = parse_def("work", &WORK.replace("[tiles]
", "[tiles]
max = 50
"), &allow()).unwrap();
        assert_eq!(big.compose_hint, COMPOSE_HINT_MAX);
        assert_eq!(big.warnings.len(), 1, "{:?}", big.warnings);
        let text = parse_def("work", &WORK.replace("[tiles]
", "[tiles]
max = \"lots\"
"), &allow()).unwrap();
        assert_eq!(text.compose_hint, COMPOSE_HINT);
        assert_eq!(parse_def("work", WORK, &allow()).unwrap().compose_hint, COMPOSE_HINT, "no key: the default hint");
    }

    #[test]
    fn rejects_injection_and_exec() {
        let evil = "index = 1\nbrief = \"\\\")..hl.exec_cmd(\\\"touch /tmp/pwn\\\")--\"\nexec = \"touch /tmp/pwn\"\n";
        assert!(parse_def("evil", evil, &allow()).is_err());
        assert!(parse_def("a\")..x", "index = 1", &allow()).is_err());
        let bad_app = "index = 1\n[[apps]]\napp = \"a\\\"..x\"\n";
        assert!(parse_def("x", bad_app, &allow()).is_err());
        let not_allowed = "index = 1\n[[apps]]\napp = \"htop\"\n";
        assert!(parse_def("x", not_allowed, &allow()).is_err());
        let both = "index = 1\n[tiles]\nweb = true\nlocal = [\"todo\"]\n";
        assert!(parse_def("x", both, &allow()).is_err());
        let cols = "index = 1\n[layout]\nmode = \"tiled\"\ncolumns = [\"a:2\"]\n";
        assert!(parse_def("x", cols, &allow()).is_err());
    }

    #[test]
    fn hash_is_stable_and_sensitive() {
        let a = parse_def("work", WORK, &allow()).unwrap();
        let b = parse_def("work", &WORK.replace("Deep work", "Deep work!"), &allow()).unwrap();
        let c = parse_def("work", &WORK.replace("tiled", "monocle"), &allow()).unwrap();
        assert_ne!(a.sens.hash(), b.sens.hash());
        assert_eq!(a.sens.hash(), c.sens.hash());
    }

    #[test]
    fn the_type_is_read_or_derived() {
        // WORK has apps and the default policy (agent): a tile board.
        let d = parse_def("work", WORK, &allow()).unwrap();
        assert_eq!((d.kind, d.kind_set), (WsType::Tiles, false));
        assert!(d.agent_composes() && !d.launches_apps() && d.shows_global());
        // Policy none plus apps: an app workspace (Focus before the key).
        let focus = WORK.replace("[tiles]
", "[tiles]
policy = \"none\"
");
        let f = parse_def("work", &focus, &allow()).unwrap();
        assert_eq!((f.kind, f.kind_set), (WsType::Apps, false));
        assert!(!f.agent_composes() && f.launches_apps() && !f.shows_global());
        // Policy none without apps: still tiles (an empty board the user fills).
        let bare = parse_def("x", "index = 2
[tiles]
policy = \"none\"
", &allow()).unwrap();
        assert_eq!(bare.kind, WsType::Tiles);
        // The key wins over the derivation, both ways, and the other fields stay as written.
        let t = parse_def("work", &format!("type = \"tiles\"
{focus}"), &allow()).unwrap();
        assert_eq!((t.kind, t.kind_set, t.policy), (WsType::Tiles, true, Policy::None));
        assert!(!t.agent_composes() && !t.launches_apps());
        let a = parse_def("work", &format!("type = \"apps\"
{WORK}"), &allow()).unwrap();
        assert_eq!((a.kind, a.policy, a.show_global), (WsType::Apps, Policy::Agent, true));
        assert!(!a.agent_composes() && a.launches_apps() && !a.shows_global(), "apps: no composing, no globals");
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
        assert!(parse_def("work", &format!("type = \"board\"
{WORK}"), &allow()).is_err());
    }

    #[test]
    fn exec_split() {
        assert_eq!(split_exec("gnome-calculator %U"), vec!["gnome-calculator"]);
        assert_eq!(split_exec("\"/opt/my app/bin\" --x \"a\\\"b\" %f"), vec!["/opt/my app/bin", "--x", "a\"b"]);
    }

    #[test]
    fn ttl() {
        assert_eq!(parse_ttl("4h"), Some(Ttl::Secs(14400)));
        assert_eq!(parse_ttl("30m"), None);
        assert_eq!(parse_ttl("daily"), Some(Ttl::Daily));
        // A multibyte last character must not panic (values come from user/agent files).
        assert_eq!(parse_ttl("2\u{e9}"), None);
        assert_eq!(parse_ttl("\u{130}"), None);
        assert_eq!(parse_ttl(""), None);
    }

    #[test]
    fn hues() {
        let d = parse_def("work", &format!("hue = \"sky\"
{WORK}"), &allow()).unwrap();
        assert_eq!(d.hue.as_deref(), Some("sky"));
        assert_eq!(parse_def("work", WORK, &allow()).unwrap().hue, None, "no hue: neutral");
        assert!(parse_def("work", &format!("hue = \"red\"
{WORK}"), &allow()).is_err(), "red is the alarm, never a plate");
        assert_eq!(free_hue([]), "yellow");
        assert_eq!(free_hue(["yellow", "mint"]), "sky");
        let all: Vec<&str> = HUES.iter().copied().chain(["yellow"]).collect();
        assert_eq!(free_hue(all), "sky", "every hue used: the least used one");
        // The ring is os-ui's plate ring.
        let style = include_str!("../../os-ui/src/style.rs");
        for h in HUES {
            assert!(style.contains(&format!("=> \"{h}\",")), "{h} is not an os_ui Plate");
        }
    }

    const DEV: &str = r#"
name = "dev"
index = 4
type = "tiles"
brief = "Rust work on the os repo"
agent = "Be terse. Run the tests before saying a change works."
open_apps = true
[layout]
mode = "tiled"
columns = ["main:0.6", "side:0.4"]
[[apps]]
app = "os-term"
slot = "side"
[tiles]
policy = "fixed"
[[tiles.seed]]
entry = "gh-repo"
params = { repo = "rust-lang/rust" }
size = "2x2"
[[tiles.seed]]
entry = "coding-agents"
[[tiles.seed]]
entry = "gh-ci"
id = "ws-dev-ci"
params = { repo = "rust-lang/rust" }
"#;

    #[test]
    fn a_complete_workspace_has_agent_instructions_apps_and_seeded_tiles() {
        let d = parse_def("dev", DEV, &allow()).unwrap();
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
        assert_eq!(d.sens.agent, "Be terse. Run the tests before saying a change works.");
        assert!(d.sens.open_apps && d.kind == WsType::Tiles);
        // A tile board that opens its apps too; the policy is fixed, so the seeded tiles stay as they are.
        assert!(d.launches_apps() && !d.agent_composes() && d.shows_global());
        assert_eq!(d.sens.seed.len(), 3);
        assert_eq!(d.sens.seed[0], json!({ "entry": "gh-repo", "id": "ws-dev-gh-repo", "params": { "repo": "rust-lang/rust" }, "size": "2x2" }));
        assert_eq!(d.sens.seed[1], json!({ "entry": "coding-agents", "id": "ws-dev-coding-agents" }));
        assert_eq!(d.sens.seed[2]["id"], "ws-dev-ci");
        // Every one of them is in the hash: the user confirms what starts programs and reaches a prompt.
        let h = d.sens.hash();
        for changed in [DEV.replace("Be terse.", "Be chatty."), DEV.replace("open_apps = true", "open_apps = false"), DEV.replace("rust-lang/rust\" }\nsize", "x/y\" }\nsize")] {
            assert_ne!(parse_def("dev", &changed, &allow()).unwrap().sens.hash(), h);
        }
        // Without them a definition hashes as before (no new keys in its JSON).
        let w = serde_json::to_value(&parse_def("work", WORK, &allow()).unwrap().sens).unwrap();
        assert!(w.get("agent").is_none() && w.get("open_apps").is_none() && w.get("seed").is_none(), "{w}");
        // Only the confirmed flag opens apps.
        let mut unconfirmed = parse_def("dev", DEV, &allow()).unwrap();
        unconfirmed.eff = Sensitive::default();
        assert!(!unconfirmed.launches_apps());
    }

    #[test]
    fn seeded_tiles_and_agent_instructions_are_checked() {
        let bad = |from: &str, to: &str| parse_def("dev", &DEV.replacen(from, to, 1), &allow()).is_err();
        assert!(bad("entry = \"gh-repo\"", "entry = \"Gh Repo\""), "an entry is a catalog id");
        assert!(bad("id = \"ws-dev-ci\"", "id = \"ws-work-ci\""), "ids stay in their workspace");
        assert!(bad("id = \"ws-dev-ci\"", "id = \"ws-dev-coding-agents\""), "two tiles, one id");
        assert!(bad("size = \"2x2\"", "size = \"9x9\""));
        assert!(bad("params = { repo = \"rust-lang/rust\" }\nsize", "params = \"rust\"\nsize"));
        assert!(bad("size = \"2x2\"", "size = \"2x2\"\ncommand = \"rm -rf ~\""), "no other keys");
        assert!(bad("Be terse.", &"x".repeat(AGENT_MAX + 1)));
        assert!(bad("Be terse.", "Be terse.\u{7}"));
        let many: String = (0..=SEED_MAX).map(|i| format!("[[tiles.seed]]\nentry = \"clock\"\nid = \"ws-dev-c{i}\"\n")).collect();
        assert!(parse_def("dev", &format!("index = 4\n{many}"), &allow()).is_err(), "at most {SEED_MAX}");
        let long = format!("[[tiles.seed]]\nentry = \"notepad\"\nparams = {{ note = \"{}\" }}\n", "x".repeat(SEED_PARAMS_MAX));
        assert!(parse_def("dev", &format!("index = 4\n{long}"), &allow()).is_err(), "params are small");
        assert!(bad("entry = \"coding-agents\"", "entry = \"coding-agents\"\nfresh = \"yes\""), "fresh is a flag");
        assert!(bad("entry = \"coding-agents\"", "entry = \"coding-agents\"\ncell = [6, 0]"), "six columns");
        assert!(bad("entry = \"coding-agents\"", "entry = \"coding-agents\"\ncell = [1]"), "a column and a row");
    }

    #[test]
    fn a_fresh_seed_carries_its_flag() {
        let toml = "index = 4\n[[tiles.seed]]\nentry = \"clock\"\nfresh = true\ncell = [2, 0]\n[[tiles.seed]]\nentry = \"cpu\"\nfresh = false\n";
        let d = parse_def("dev", toml, &allow()).unwrap();
        assert_eq!(d.sens.seed[0], json!({ "entry": "clock", "id": "ws-dev-clock", "cell": [2, 0], "fresh": true }));
        assert_eq!(d.sens.seed[1], json!({ "entry": "cpu", "id": "ws-dev-cpu" }), "false is the default and left out");
    }

    /// The image's Home: a fixed starter (clock, CPU, the welcome note, the guide) placed on a fresh
    /// install only, no todo tile, nothing composed by the agent.
    #[test]
    fn the_shipped_home_starts_with_its_fixed_starter() {
        let root = include_str!("../../../image/rootfs/etc/os/workspaces/work.toml");
        let d = parse_def("work", root, &allow()).unwrap();
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
        assert_eq!(d.policy, Policy::Fixed, "the agent does not compose Home");
        assert!(d.sens.fixed.is_empty() && !d.sens.local.iter().any(|l| l == "todo"), "no todo tile");
        let ids: Vec<&str> = d.sens.seed.iter().filter_map(|s| s["id"].as_str()).collect();
        assert_eq!(ids, ["ws-work-clock", "ws-work-cpu", "ws-work-welcome", "ws-work-guide"]);
        assert!(d.sens.seed.iter().all(|s| s["fresh"] == true), "only a fresh install gets them");
        let cells: Vec<&Value> = d.sens.seed.iter().map(|s| &s["cell"]).collect();
        assert_eq!(cells, [&json!([0, 0]), &json!([2, 0]), &json!([0, 1]), &json!([0, 3])], "clock and CPU, the note under them, the dot under it");
    }
}
