//! Workspace files that the OS's own UI (os-shell, os-settings) writes after a real user action
//! (docs/workspaces.md 2.4, 4.4, 18.6): `consent.json`, `ws-confirmed.json` and user definitions with
//! their confirmation hash. The hash always comes from `os-ws --json show` (`sensitive_hash`), so the
//! UI never computes it itself. Every file is written atomically with mode 0600.
//!
//! A definition is confirmed before it is moved into place (the hash is taken from a private copy in a
//! scratch config dir), so the daemon never sees an unconfirmed file written by the UI. The last text the
//! user confirmed is kept in `~/.local/state/os-shell/ws-confirmed/<name>.toml`; "Undo" of a change made
//! outside Settings restores it.
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use toml_edit::{value, Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table};

/// The plate ring (os-ui keeps the one list; this crate does not link gpui).
#[path = "../../os-ui/src/plates.rs"]
mod plates;

/// Workspace logos: the curated icon names and the custom SVG sanitiser.
pub mod logo;

#[path = "../../prefix.rs"]
mod prefix;

/// Installed path of the workspace CLI (`OS_WS_BIN` overrides it for tests).
pub fn os_ws() -> PathBuf {
    PathBuf::from(prefix::bin("os-ws"))
}

pub fn os_ws_bin() -> PathBuf {
    env_path("OS_WS_BIN").unwrap_or_else(os_ws)
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home() -> PathBuf {
    env_path("HOME").unwrap_or_else(|| PathBuf::from("."))
}

pub fn shell_state_dir() -> PathBuf {
    home().join(".local/state/os-shell")
}

pub fn consent_path() -> PathBuf {
    env_path("OS_WS_CONSENT").unwrap_or_else(|| shell_state_dir().join("consent.json"))
}

pub fn confirmed_path() -> PathBuf {
    env_path("OS_WS_CONFIRMED").unwrap_or_else(|| shell_state_dir().join("ws-confirmed.json"))
}

/// User definitions (`~/.config/os/workspaces`).
pub fn config_dir() -> PathBuf {
    env_path("OS_WS_CONFIG_DIR").unwrap_or_else(|| home().join(".config/os/workspaces"))
}

/// os-ws state (`defs.json`, proposals).
pub fn state_dir() -> PathBuf {
    env_path("OS_WS_STATE_DIR").unwrap_or_else(|| home().join(".local/state/os/workspaces"))
}

pub fn defaults_dir() -> PathBuf {
    env_path("OS_WS_DEFAULTS_DIR").unwrap_or_else(|| PathBuf::from("/etc/os/workspaces"))
}

pub fn defs_json_path() -> PathBuf {
    state_dir().join("defs.json")
}

pub fn proposal_path(name: &str) -> PathBuf {
    state_dir().join("proposals").join(format!("{name}.toml"))
}

fn copy_path(name: &str) -> PathBuf {
    shell_state_dir().join("ws-confirmed").join(format!("{name}.toml"))
}

/// Same rule as os-ws: `^[a-z][a-z0-9-]{0,23}$`, not `all`.
pub fn name_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 24
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && s != "all"
}

fn create_dir_private(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Writes `data` to a `.tmp` sibling (0600), fsyncs it and renames it over `path`.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        create_dir_private(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn now_rfc3339() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

// ---------------------------------------------------------------------------------------------------
// Consent (section 4.4). Only the UI raises a key; `consent_lower` from os-ws can only lower one.

/// Consent keys and their values, lowest first.
pub const CONSENT_KEYS: &[(&str, &[&str])] = &[
    ("enabled", &["off", "on"]),
    ("background", &["off", "on"]),
    ("browser", &["off", "tabs", "agent"]),
    ("learning", &["off", "paused", "on"]),
];

/// Values used until the user (or onboarding) chooses: the feature on, nothing unattended.
const CONSENT_DEFAULTS: &[(&str, &str)] = &[("enabled", "on"), ("background", "off"), ("browser", "tabs"), ("learning", "off")];

pub type Consent = BTreeMap<String, String>;

pub fn rank(key: &str, val: &str) -> Option<usize> {
    CONSENT_KEYS.iter().find(|(k, _)| *k == key)?.1.iter().position(|v| *v == val)
}

/// Consent as written in `consent.json`; missing or invalid keys take the defaults.
pub fn load_consent() -> Consent {
    let file = read_small(&consent_path()).and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
    CONSENT_DEFAULTS
        .iter()
        .map(|(k, d)| {
            let v = file.get(*k).and_then(Value::as_str).filter(|v| rank(k, v).is_some()).unwrap_or(d);
            (k.to_string(), v.to_string())
        })
        .collect()
}

/// The four keys as a JSON object (the `hello` reply carries this).
pub fn consent_json(c: &Consent) -> Value {
    let m: Map<String, Value> = c.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    Value::Object(m)
}

/// Writes `consent.json` (the shell does, after a user action or a `consent_lower`).
pub fn save_consent(c: &Consent) -> Result<(), String> {
    let mut v = consent_json(c);
    v["set_at"] = json!(now_rfc3339());
    write_atomic(&consent_path(), v.to_string().as_bytes()).map_err(|e| e.to_string())
}

/// `consent_lower`: sets `key` to `val` only when that is lower than its current value.
/// Returns true when it changed.
pub fn lower(c: &mut Consent, key: &str, val: &str) -> Result<bool, String> {
    let new = rank(key, val).ok_or_else(|| format!("invalid consent {key}={val}"))?;
    let cur = c.get(key).and_then(|v| rank(key, v)).unwrap_or(0);
    if new >= cur {
        return Ok(false);
    }
    c.insert(key.to_string(), val.to_string());
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------
// Confirmation hashes (`{"confirmed":{"<name>":["sha256:..."]}}`).

/// Hashes kept per workspace (older ones drop out).
const HASHES_KEPT: usize = 8;

fn hash_ok(h: &str) -> bool {
    h.len() == 71 && h.starts_with("sha256:") && h[7..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn add_confirmed(name: &str, hash: &str) -> Result<(), String> {
    if !name_ok(name) || !hash_ok(hash) {
        return Err("invalid confirmation".into());
    }
    let path = confirmed_path();
    let mut v = read_small(&path).and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or_else(|| json!({}));
    if !v["confirmed"].is_object() {
        v["confirmed"] = json!({});
    }
    let mut list: Vec<String> =
        v["confirmed"][name].as_array().map(|a| a.iter().filter_map(|h| h.as_str().map(String::from)).collect()).unwrap_or_default();
    list.retain(|h| h != hash);
    list.push(hash.to_string());
    let n = list.len();
    list.drain(..n.saturating_sub(HASHES_KEPT));
    v["confirmed"][name] = json!(list);
    write_atomic(&path, v.to_string().as_bytes()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------------
// Definitions.

/// `os-ws --json show NAME`, optionally against another config dir. Errors carry os-ws's own text.
pub fn show(name: &str, config_dir: Option<&Path>) -> Result<Value, String> {
    if !name_ok(name) {
        return Err("invalid workspace name".into());
    }
    let mut cmd = Command::new(os_ws_bin());
    cmd.args(["--json", "show", name]).stdin(Stdio::null());
    if let Some(dir) = config_dir {
        cmd.env("OS_WS_CONFIG_DIR", dir);
    }
    let out = cmd.output().map_err(|e| format!("os-ws: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("os-ws show {name} failed") } else { err });
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "os-ws: invalid output".into())
}

pub fn user_text(name: &str) -> Option<String> {
    read_small(&config_dir().join(format!("{name}.toml")))
}

pub fn default_text(name: &str) -> Option<String> {
    read_small(&defaults_dir().join(format!("{name}.toml")))
}

/// The definition as it is used: the user file, else the default.
pub fn current_text(name: &str) -> Option<String> {
    user_text(name).or_else(|| default_text(name))
}

/// The confirmation hash of `text` as definition `name`, from a private scratch config dir.
fn hash_of(name: &str, text: &str) -> Result<String, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = shell_state_dir().join(format!("ws-check-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    create_dir_private(&dir).map_err(|e| e.to_string())?;
    let result = write_atomic(&dir.join(format!("{name}.toml")), text.as_bytes())
        .map_err(|e| e.to_string())
        .and_then(|_| show(name, Some(&dir)))
        .and_then(|v| v["sensitive_hash"].as_str().filter(|h| hash_ok(h)).map(String::from).ok_or_else(|| "os-ws: no hash".into()));
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn disabled(text: &str) -> bool {
    text.parse::<DocumentMut>().ok().and_then(|d| d.get("enabled").and_then(Item::as_bool)) == Some(false)
}

/// Moves a file into `~/attic` in the attic format (`<secs>-<name>/<name>` + `.attic.json`).
fn to_attic(path: &Path, reason: &str) -> Result<(), String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let attic = home().join("attic");
    let mut entry = attic.join(format!("{secs}-{name}"));
    let mut n = 2;
    while entry.exists() {
        entry = attic.join(format!("{secs}-{name}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&entry).map_err(|e| e.to_string())?;
    std::fs::rename(path, entry.join(&name)).map_err(|e| e.to_string())?;
    let manifest = json!({ "original": path.to_string_lossy(), "reason": reason, "discarded_at": secs });
    std::fs::write(entry.join(".attic.json"), manifest.to_string()).map_err(|e| e.to_string())
}

/// Writes a user definition the user just approved: confirm its hash, keep a copy, move the replaced
/// file to the attic, then put the new text in place. A disabled definition needs no confirmation.
pub fn write_definition(name: &str, text: &str, reason: &str) -> Result<(), String> {
    if !name_ok(name) {
        return Err("invalid workspace name".into());
    }
    if !disabled(text) {
        let hash = hash_of(name, text)?;
        add_confirmed(name, &hash)?;
        write_atomic(&copy_path(name), text.as_bytes()).map_err(|e| e.to_string())?;
    }
    let path = config_dir().join(format!("{name}.toml"));
    if path.is_file() {
        if read_small(&path).as_deref() == Some(text) {
            return Ok(());
        }
        to_attic(&path, reason)?;
    }
    write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())
}

/// Changes made outside Settings must be reviewed before the UI writes over them.
fn require_confirmed(name: &str) -> Result<(), String> {
    match show(name, None)?["confirmed"].as_bool() {
        Some(true) => Ok(()),
        _ => Err(format!("{name} has unreviewed changes")),
    }
}

/// "Don't do this" on a prepared toast: `compose = "manual"` for this workspace.
pub fn set_compose_manual(name: &str) -> Result<(), String> {
    require_confirmed(name)?;
    let base = current_text(name).ok_or_else(|| format!("unknown workspace {name}"))?;
    let mut doc: DocumentMut = base.parse().map_err(|_| "the definition is not valid TOML".to_string())?;
    doc["compose"] = value("manual");
    write_definition(name, &doc.to_string(), "replaced: compose set to manual by the user")
}

/// Accepts an agent proposal: it becomes the user file (confirmed). The proposal file is removed.
pub fn accept_proposal(name: &str) -> Result<(), String> {
    require_confirmed(name).or_else(|e| if current_text(name).is_none() { Ok(()) } else { Err(e) })?;
    let path = proposal_path(name);
    let text = read_small(&path).ok_or_else(|| "no proposal".to_string())?;
    write_definition(name, &text, "replaced by an accepted agent proposal")?;
    std::fs::remove_file(&path).map_err(|e| e.to_string())
}

pub fn reject_proposal(name: &str) -> Result<(), String> {
    match std::fs::remove_file(proposal_path(name)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// "Keep" on a changed-outside notice: the current user file becomes confirmed.
pub fn review_keep(name: &str) -> Result<(), String> {
    let text = user_text(name).ok_or_else(|| format!("no user file for {name}"))?;
    let hash = show(name, None)?["sensitive_hash"].as_str().filter(|h| hash_ok(h)).map(String::from).ok_or("os-ws: no hash")?;
    add_confirmed(name, &hash)?;
    write_atomic(&copy_path(name), text.as_bytes()).map_err(|e| e.to_string())
}

/// "Undo" on a changed-outside notice: the changed file goes to the attic and the last text the user
/// confirmed comes back (without one, the default applies again).
pub fn review_undo(name: &str) -> Result<(), String> {
    if !name_ok(name) {
        return Err("invalid workspace name".into());
    }
    let path = config_dir().join(format!("{name}.toml"));
    if path.is_file() {
        to_attic(&path, "changed outside Settings; undone by the user")?;
    }
    match read_small(&copy_path(name)) {
        Some(text) => write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// Changed lines between the last confirmed text (or the default) and the current user file.
pub fn review_diff(name: &str) -> Vec<(char, String)> {
    let before = read_small(&copy_path(name)).or_else(|| default_text(name)).unwrap_or_default();
    diff_lines(&before, &user_text(name).unwrap_or_default())
}

/// Changed lines between the definition in use and the agent's proposal.
pub fn proposal_diff(name: &str) -> Vec<(char, String)> {
    let proposal = read_small(&proposal_path(name)).unwrap_or_default();
    diff_lines(&current_text(name).unwrap_or_default(), &proposal)
}

/// Line diff (LCS): only the changed lines, `-` removed and `+` added, in file order.
pub fn diff_lines(a: &str, b: &str) -> Vec<(char, String)> {
    let a: Vec<&str> = a.lines().take(400).collect();
    let b: Vec<&str> = b.lines().take(400).collect();
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            out.push(('+', b[j].to_string()));
            j += 1;
        } else {
            out.push(('-', a[i].to_string()));
            i += 1;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------
// The Settings form (section 9.8): the fields a user edits, read from and written into the TOML text.

pub const TTLS: &[&str] = &["4h", "12h", "daily", "never"];
pub const LOCAL_SOURCES: &[&str] = &["todo", "projects"];
/// The plate hues a workspace may take (os-ws `defs::HUES`); empty: neutral.
pub const HUES: &[&str] = &plates::PLATES;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Form {
    pub label_en: String,
    pub label_tr: String,
    /// One of `HUES`, or empty (neutral).
    pub hue: String,
    pub brief: String,
    pub hints: Vec<String>,
    pub urls: Vec<String>,
    pub apps: Vec<String>,
    pub web: bool,
    pub local: Vec<String>,
    pub refresh_ttl: String,
    pub manual: bool,
    pub enabled: bool,
}

fn str_list(item: Option<&Item>) -> Vec<String> {
    item.and_then(Item::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default()
}

pub fn parse_form(text: &str) -> Option<Form> {
    let doc: DocumentMut = text.parse().ok()?;
    let label = doc.get("label");
    let (label_en, label_tr) = match label {
        Some(l) if l.is_str() => (l.as_str().unwrap_or("").to_string(), String::new()),
        Some(l) => (
            l.get("en").and_then(Item::as_str).unwrap_or("").to_string(),
            l.get("tr").and_then(Item::as_str).unwrap_or("").to_string(),
        ),
        None => (String::new(), String::new()),
    };
    let tiles = doc.get("tiles");
    let apps = doc
        .get("apps")
        .and_then(Item::as_array_of_tables)
        .map(|a| a.iter().filter_map(|t| t.get("app").and_then(Item::as_str).map(String::from)).collect())
        .unwrap_or_default();
    Some(Form {
        label_en,
        label_tr,
        hue: doc.get("hue").and_then(Item::as_str).filter(|h| HUES.contains(h)).unwrap_or("").to_string(),
        brief: doc.get("brief").and_then(Item::as_str).unwrap_or("").to_string(),
        hints: str_list(tiles.and_then(|t| t.get("hints"))),
        urls: str_list(doc.get("browser").and_then(|b| b.get("urls"))),
        apps,
        web: tiles.and_then(|t| t.get("web")).and_then(Item::as_bool).unwrap_or(false),
        local: str_list(tiles.and_then(|t| t.get("local"))),
        refresh_ttl: doc.get("refresh_ttl").and_then(Item::as_str).unwrap_or("daily").to_string(),
        manual: doc.get("compose").and_then(Item::as_str) == Some("manual"),
        enabled: doc.get("enabled").and_then(Item::as_bool).unwrap_or(true),
    })
}

fn array(items: &[String]) -> Item {
    let mut a = Array::new();
    for s in items {
        a.push(s.as_str());
    }
    value(a)
}

fn section<'a>(doc: &'a mut DocumentMut, key: &str) -> &'a mut Table {
    if !doc.get(key).map_or(false, Item::is_table) {
        let mut t = Table::new();
        t.set_implicit(false);
        doc[key] = Item::Table(t);
    }
    doc[key].as_table_mut().expect("table")
}

/// The base text with the form's fields set (everything else, comments included, is kept). Apps keep
/// their slot and relaunch when they stay; new ones get the defaults.
pub fn apply_form(base: &str, f: &Form) -> Result<String, String> {
    let mut doc: DocumentMut = base.parse().map_err(|_| "the definition is not valid TOML".to_string())?;
    let mut label = InlineTable::new();
    label.insert("en", f.label_en.trim().into());
    if !f.label_tr.trim().is_empty() {
        label.insert("tr", f.label_tr.trim().into());
    }
    doc["label"] = value(label);
    if HUES.contains(&f.hue.as_str()) {
        doc["hue"] = value(f.hue.as_str());
    } else {
        doc.remove("hue");
    }
    doc["brief"] = value(f.brief.trim());
    doc["refresh_ttl"] = value(f.refresh_ttl.as_str());
    doc["compose"] = value(if f.manual { "manual" } else { "on_entry" });
    doc["enabled"] = value(f.enabled);
    let old: Vec<Table> = doc.get("apps").and_then(Item::as_array_of_tables).map(|a| a.iter().cloned().collect()).unwrap_or_default();
    let mut apps = ArrayOfTables::new();
    for id in &f.apps {
        let t = old.iter().find(|t| t.get("app").and_then(Item::as_str) == Some(id.as_str())).cloned().unwrap_or_else(|| {
            let mut t = Table::new();
            t["app"] = value(id.as_str());
            t
        });
        apps.push(t);
    }
    if apps.is_empty() {
        doc.remove("apps");
    } else {
        doc["apps"] = Item::ArrayOfTables(apps);
    }
    if !f.urls.is_empty() || doc.contains_key("browser") {
        section(&mut doc, "browser")["urls"] = array(&f.urls);
    }
    let tiles = section(&mut doc, "tiles");
    tiles["hints"] = array(&f.hints);
    tiles["web"] = value(f.web);
    tiles["local"] = array(&f.local);
    Ok(doc.to_string())
}

/// Workspaces listed in `defs.json`: (name, index, label en, label tr), by index.
pub fn listed() -> Vec<(String, i64, String, String)> {
    let v = read_small(&defs_json_path()).and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
    let mut out: Vec<(String, i64, String, String)> = v["workspaces"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|w| {
                    let name = w["name"].as_str().filter(|n| name_ok(n))?.to_string();
                    Some((name, w["index"].as_i64().unwrap_or(0), w["label"]["en"].as_str().unwrap_or("").into(), w["label"]["tr"].as_str().unwrap_or("").into()))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|w| w.1);
    out
}

// ---------------------------------------------------------------------------------------------------
// Cartridges: the bar's shelf of proposed workspaces, and duplicating one.

/// A new workspace the agent proposed (`os-ws propose-new`, os-mcp `workspace_create`), as the shelf
/// shows it until the user accepts or dismisses it.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposed {
    pub name: String,
    pub index: i64,
    pub label_en: String,
    pub label_tr: String,
    pub icon: String,
    pub hue: Option<String>,
    pub brief: String,
}

/// A proposal file's shelf fields (None: not valid TOML or no number 1-9).
pub fn parse_proposal(name: &str, text: &str) -> Option<Proposed> {
    let doc: DocumentMut = text.parse().ok()?;
    let index = doc.get("index").and_then(Item::as_integer).filter(|i| (1..=9).contains(i))?;
    let label = |lang: &str| match doc.get("label") {
        Some(l) if l.is_str() && lang == "en" => l.as_str().unwrap_or("").to_string(),
        Some(l) => l.get(lang).and_then(Item::as_str).unwrap_or("").to_string(),
        None => String::new(),
    };
    let s = |k: &str| doc.get(k).and_then(Item::as_str).map(String::from);
    Some(Proposed { name: name.to_string(), index, label_en: label("en"), label_tr: label("tr"), icon: s("icon").unwrap_or_default(), hue: s("hue"), brief: s("brief").unwrap_or_default() })
}

/// The pending proposals in the state dir, by name. A proposal for a workspace that already exists is a
/// change (a notice reviews it); the caller keeps the new ones.
pub fn proposals() -> Vec<Proposed> {
    let Ok(dir) = std::fs::read_dir(state_dir().join("proposals")) else { return Vec::new() };
    let mut out: Vec<Proposed> = dir
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_str()?.strip_suffix(".toml")?.to_string();
            name_ok(&name).then_some(())?;
            parse_proposal(&name, &read_small(&path)?)
        })
        .take(32)
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Fills what `user` leaves out from `default`, key by key (tables merged), as os-ws does.
fn merge_default(user: &str, default: &str) -> Option<String> {
    fn fill(into: &mut dyn toml_edit::TableLike, from: &dyn toml_edit::TableLike) {
        for (k, v) in from.iter() {
            match (into.get_mut(k), v) {
                (Some(a), b) if a.is_table_like() && b.is_table_like() => fill(a.as_table_like_mut().expect("table"), b.as_table_like().expect("table")),
                (Some(_), _) => {}
                (None, _) => {
                    into.insert(k, v.clone());
                }
            }
        }
    }
    let mut u: DocumentMut = user.parse().ok()?;
    let d: DocumentMut = default.parse().ok()?;
    fill(u.as_table_mut(), d.as_table());
    Some(u.to_string())
}

/// The first free copy name of `name` ("focus-2", "focus-3", ...), within the name rule.
pub fn copy_name(name: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    (2..=99).map(|n| format!("{}-{n}", &name[..name.len().min(24 - 1 - n.to_string().len())])).find(|c| name_ok(c) && !taken(c))
}

/// A definition's text as a copy: its own name, number and label, enabled.
pub fn copy_text(base: &str, new: &str, index: i64, label_en: &str, label_tr: &str) -> Result<String, String> {
    let mut doc: DocumentMut = base.parse().map_err(|_| "the definition is not valid TOML".to_string())?;
    doc["name"] = value(new);
    doc["index"] = value(index);
    doc.remove("enabled");
    let mut label = InlineTable::new();
    label.insert("en", label_en.into());
    if !label_tr.is_empty() {
        label.insert("tr", label_tr.into());
    }
    doc["label"] = value(label);
    Ok(doc.to_string())
}

/// "Duplicate" on a cartridge: workspace `name` (its user file over its default) becomes a new user
/// definition `new` on number `index`, confirmed as the user asked for it; its own logo is copied.
pub fn duplicate(name: &str, new: &str, index: i64, label_en: &str, label_tr: &str) -> Result<(), String> {
    if !name_ok(name) || !name_ok(new) || !(1..=9).contains(&index) {
        return Err("invalid workspace name or number".into());
    }
    if user_text(new).is_some() || default_text(new).is_some() {
        return Err(format!("{new} exists"));
    }
    let base = match (user_text(name), default_text(name)) {
        (Some(u), Some(d)) => merge_default(&u, &d).ok_or_else(|| "the definition is not valid TOML".to_string())?,
        (Some(t), None) | (None, Some(t)) => t,
        (None, None) => return Err(format!("unknown workspace {name}")),
    };
    let text = copy_text(&base, new, index, label_en, label_tr)?;
    if let Some(svg) = logo::read_logo(name) {
        write_atomic(&logo::logo_path(new), svg.as_bytes()).map_err(|e| e.to_string())?;
    }
    write_definition(new, &text, "a copy of another workspace")
}

/// App ids of the launch allowlist (`/etc/os/workspaces/apps.toml`), without the browser.
pub fn allowlisted_apps() -> Vec<String> {
    let text = read_small(&defaults_dir().join("apps.toml")).unwrap_or_default();
    let Ok(doc) = text.parse::<DocumentMut>() else { return Vec::new() };
    doc.get("apps").and_then(Item::as_table).map(|t| t.iter().map(|(k, _)| k.to_string()).filter(|k| k != "browser").collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposals_read_their_shelf_fields() {
        let p = parse_proposal("taxes", "name = \"taxes\"\nindex = 6\nicon = \"file-text\"\nhue = \"mint\"\nbrief = \"Taxes 2026, drafted from mail\"\n[layout]\nmode = \"floating\"\n").unwrap();
        assert_eq!((p.index, p.icon.as_str(), p.hue.as_deref(), p.brief.as_str()), (6, "file-text", Some("mint"), "Taxes 2026, drafted from mail"));
        assert_eq!(p.label_en, "");
        let p = parse_proposal("x", "index = 2\nlabel = { en = \"Ex\", tr = \"Eks\" }\n").unwrap();
        assert_eq!((p.label_en.as_str(), p.label_tr.as_str(), p.hue), ("Ex", "Eks", None));
        assert_eq!(parse_proposal("x", "index = 2\nlabel = \"Plain\"\n").unwrap().label_en, "Plain");
        assert!(parse_proposal("x", "index = 12\n").is_none(), "only 1-9");
        assert!(parse_proposal("x", "not toml [").is_none());
    }

    #[test]
    fn a_copy_has_its_own_name_number_and_label() {
        let merged = merge_default("name = \"work\"\nhue = \"mint\"\n[layout]\nmode = \"monocle\"\n", WORK).unwrap();
        let t = copy_text(&merged, "work-2", 5, "Home 2", "").unwrap();
        let d: DocumentMut = t.parse().unwrap();
        assert_eq!(d["name"].as_str(), Some("work-2"));
        assert_eq!(d["index"].as_integer(), Some(5));
        assert_eq!(d["label"]["en"].as_str(), Some("Home 2"));
        assert!(d["label"].get("tr").is_none());
        assert_eq!(d["hue"].as_str(), Some("mint"), "the user's own setting");
        assert_eq!(d["layout"]["mode"].as_str(), Some("monocle"), "the user's key wins inside a table");
        assert_eq!(d["brief"].as_str(), Some("Deep work."), "the default fills the rest");
        let off = copy_text("name = \"a\"\nindex = 2\nenabled = false\n", "a-2", 3, "A", "B").unwrap();
        assert!(!off.contains("enabled"), "a copy is in the bar");
        assert_eq!(copy_name("focus", |n| n == "focus-2"), Some("focus-3".into()));
        let long = "a".repeat(24);
        let c = copy_name(&long, |_| false).unwrap();
        assert!(name_ok(&c) && c.ends_with("-2"), "{c}");
    }

    #[test]
    fn diff_shows_only_changes() {
        let d = diff_lines("a\nb\nc\n", "a\nx\nc\nd\n");
        assert_eq!(d, vec![('+', "x".into()), ('-', "b".into()), ('+', "d".into())]);
        assert!(diff_lines("same\n", "same\n").is_empty());
        assert_eq!(diff_lines("", "new"), vec![('+', "new".into())]);
    }

    #[test]
    fn consent_ranks() {
        assert!(rank("browser", "off") < rank("browser", "tabs"));
        assert!(rank("learning", "paused") < rank("learning", "on"));
        assert_eq!(rank("browser", "everything"), None);
        assert_eq!(rank("unknown", "on"), None);
    }

    #[test]
    fn consent_only_lowers() {
        let mut c: Consent = CONSENT_DEFAULTS.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        assert_eq!(lower(&mut c, "browser", "agent"), Ok(false), "raising is refused");
        assert_eq!(c["browser"], "tabs");
        assert_eq!(lower(&mut c, "browser", "off"), Ok(true));
        assert_eq!(c["browser"], "off");
        assert_eq!(lower(&mut c, "browser", "off"), Ok(false));
        assert!(lower(&mut c, "browser", "everything").is_err());
    }

    #[test]
    fn names_and_hashes() {
        assert!(name_ok("work") && name_ok("a-1"));
        assert!(!name_ok("all") && !name_ok("Work") && !name_ok("1a") && !name_ok("a\"b") && !name_ok(""));
        assert!(hash_ok(&format!("sha256:{}", "a".repeat(64))));
        assert!(!hash_ok("sha256:xyz") && !hash_ok(&"a".repeat(71)));
    }

    const WORK: &str = r#"name = "work"
index = 1
label = { en = "Work", tr = "İş" }
brief = "Deep work."  # the intent

[layout]
mode = "tiled"

[[apps]]
app = "os-term"
slot = "side"

[tiles]
policy = "agent"
hints = ["todo"]
"#;

    #[test]
    fn form_round_trip_keeps_the_rest() {
        let mut f = parse_form(WORK).unwrap();
        assert_eq!(f.label_tr, "İş");
        assert_eq!(f.apps, vec!["os-term"]);
        assert_eq!(f.refresh_ttl, "daily");
        assert!(f.enabled && !f.manual && !f.web);
        f.brief = "Focus on the release.".into();
        f.apps.push("files".into());
        f.urls = vec!["https://example.org/".into()];
        f.local = vec!["todo".into()];
        let out = apply_form(WORK, &f).unwrap();
        let g = parse_form(&out).unwrap();
        assert_eq!(g, f);
        assert!(out.contains("mode = \"tiled\""));
        assert!(out.contains("slot = \"side\""), "existing app entries keep their slot:\n{out}");
        assert!(out.contains("policy = \"agent\""));
    }

    #[test]
    fn form_sets_and_clears_the_hue() {
        let mut f = parse_form(WORK).unwrap();
        assert_eq!(f.hue, "", "no hue: neutral");
        f.hue = "mint".into();
        let out = apply_form(WORK, &f).unwrap();
        assert_eq!(parse_form(&out).unwrap().hue, "mint");
        f.hue = "red".into();
        assert!(!apply_form(&out, &f).unwrap().contains("hue"), "not a plate: the hue goes");
    }

    #[test]
    fn form_without_apps_removes_them() {
        let mut f = parse_form(WORK).unwrap();
        f.apps.clear();
        let out = apply_form(WORK, &f).unwrap();
        assert!(!out.contains("[[apps]]"));
        assert!(parse_form(&out).unwrap().apps.is_empty());
    }

    #[test]
    fn disabled_definitions() {
        assert!(disabled("enabled = false\n"));
        assert!(!disabled("enabled = true\n") && !disabled("name = \"x\"\n") && !disabled("not toml ["));
    }
}
