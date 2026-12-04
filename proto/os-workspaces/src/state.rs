//! Runtime state per workspace (docs/workspaces.md section 4.6), budget, settings and consent.
//! All writes are atomic and happen under `state.lock`; unchanged state is not rewritten.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

use crate::defs::{Def, Ttl};
use crate::paths::Paths;
use crate::util::{self, Time};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Override {
    pub set_at: Option<String>,
    pub why: Option<String>,
    /// Hyprland instance signature at the time it was set (a new login clears the override).
    pub instance: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WinRec {
    pub address: String,
    pub app: String,
    pub entry: u64,
    pub opened_at_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Expect {
    pub address: String,
    pub until_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WsState {
    pub name: String,
    pub last_entered: Option<String>,
    pub last_composed: Option<String>,
    pub compose_hash: Option<String>,
    pub compose_pending_since: Option<String>,
    pub failures_today: u32,
    pub failures_day: Option<String>,
    pub last_error: Option<String>,
    pub no_change_streak: u32,
    pub ttl_factor: u32,
    pub user_override: Override,
    pub user_removed_tiles: Vec<String>,
    pub launched: BTreeMap<String, String>,
    pub windows: Vec<WinRec>,
    pub entry_seq: u64,
    pub refresh_requested: bool,
    /// Closes caused by Undo (written by the CLI, read by the daemon so they are not overrides).
    pub expected_closes: Vec<Expect>,
    /// Hash for which `notice changed_outside` was already sent.
    pub notified_hash: Option<String>,
}

impl WsState {
    pub fn factor(&self) -> i64 {
        self.ttl_factor.clamp(1, 4) as i64
    }
    pub fn failures_on(&self, today: &str) -> u32 {
        if self.failures_day.as_deref() == Some(today) {
            self.failures_today
        } else {
            0
        }
    }
    pub fn override_active(&self) -> bool {
        self.user_override.set_at.is_some()
    }
}

pub fn load(paths: &Paths, name: &str) -> WsState {
    let path = paths.ws_state(name);
    let mut st = match util::read_limited(&path, 1024 * 1024) {
        Ok(t) => serde_json::from_str(&t).unwrap_or_else(|_| {
            // A truncated or half-written file (a pulled stick): keep it for a look, start from defaults.
            util::quarantine(&path);
            WsState::default()
        }),
        Err(_) => WsState::default(),
    };
    st.name = name.to_string();
    st
}

/// Saves the state; a write that would leave the file byte for byte the same (a window event that
/// changed nothing) is skipped, so the stick is not written for it.
pub fn save(paths: &Paths, st: &WsState) -> std::io::Result<()> {
    let data = serde_json::to_vec_pretty(st).unwrap_or_default();
    let path = paths.ws_state(&st.name);
    if std::fs::read(&path).is_ok_and(|old| old == data) {
        return Ok(());
    }
    util::write_atomic(&path, &data)
}

/// Runs `f` on the state of `name` under `state.lock` and saves it.
pub fn update<R>(paths: &Paths, name: &str, f: impl FnOnce(&mut WsState) -> R) -> R {
    let _lock = util::lock_file(&paths.state_lock(), false).ok().flatten();
    let mut st = load(paths, name);
    let r = f(&mut st);
    if let Err(e) = save(paths, &st) {
        util::log(paths, &format!("state write failed for {name}: {e}"));
    }
    r
}

/// Failed composes in a day after which entries and timers stop composing that workspace.
pub const MAX_AUTO_FAILURES: u32 = 1;

/// Why a workspace is stale, or None.
pub fn stale_reason(def: &Def, st: &WsState, now: &Time) -> Option<&'static str> {
    if !def.agent_composes() {
        return None;
    }
    // The user's own request (the shell's RETRY, the tile menu's refresh) is never held back.
    if st.refresh_requested {
        return Some("user_request");
    }
    // A compose that failed today is not repeated by itself on every entry: the shell shows one quiet
    // notice with RETRY instead.
    if st.failures_on(&util::day(now)) >= MAX_AUTO_FAILURES {
        return None;
    }
    if def.compose_manual || def.ttl == Ttl::Never {
        return None;
    }
    let Some(last) = st.last_composed.as_deref().and_then(util::parse_time) else {
        return Some("never_composed");
    };
    if st.compose_hash.as_deref() != Some(def.compose_hash().as_str()) {
        return Some("definition_changed");
    }
    match def.ttl {
        Ttl::Daily => (util::day(&last) != util::day(now)).then_some("ttl"),
        Ttl::Secs(s) => (now.timestamp() - last.timestamp() > s * st.factor()).then_some("ttl"),
        Ttl::Never => None,
    }
}

// ---------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Budget {
    pub day: String,
    pub ws_prompts: u32,
    pub background_prompts: u32,
    pub budget_notice_day: Option<String>,
}

pub fn load_budget(paths: &Paths, today: &str) -> Budget {
    let path = paths.budget_json();
    let mut b: Budget = match util::read_limited(&path, 64 * 1024) {
        Ok(t) => serde_json::from_str(&t).unwrap_or_else(|_| {
            util::quarantine(&path);
            Budget::default()
        }),
        Err(_) => Budget::default(),
    };
    if b.day != today {
        let notice = b.budget_notice_day.take();
        b = Budget { day: today.to_string(), budget_notice_day: notice, ..Default::default() };
    }
    b
}

pub fn save_budget(paths: &Paths, b: &Budget) {
    let _ = util::write_atomic(&paths.budget_json(), &serde_json::to_vec_pretty(b).unwrap_or_default());
}

// ---------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct Settings {
    pub ws_prompts_per_day: u32,
    pub background_prompts_per_day: u32,
    pub launch_dwell_ms: u64,
    pub compose_dwell_ms: u64,
}

pub const SETTING_KEYS: &[&str] = &["ws_prompts_per_day", "background_prompts_per_day", "launch_dwell_ms", "compose_dwell_ms"];

impl Settings {
    pub fn load(paths: &Paths) -> Settings {
        let mut s = Settings { ws_prompts_per_day: 8, background_prompts_per_day: 4, launch_dwell_ms: 400, compose_dwell_ms: 3000 };
        for p in [paths.defaults.join("settings.toml"), paths.config.join("settings.toml")] {
            let Ok(text) = util::read_limited(&p, 64 * 1024) else { continue };
            let Ok(t) = text.parse::<toml::Table>() else { continue };
            let get = |k: &str| t.get(k).and_then(|v| v.as_integer()).filter(|v| *v >= 0);
            if let Some(v) = get("ws_prompts_per_day") {
                s.ws_prompts_per_day = v.min(100) as u32;
            }
            if let Some(v) = get("background_prompts_per_day") {
                s.background_prompts_per_day = v.min(100) as u32;
            }
            if let Some(v) = get("launch_dwell_ms") {
                s.launch_dwell_ms = v.clamp(100, 10_000) as u64;
            }
            if let Some(v) = get("compose_dwell_ms") {
                s.compose_dwell_ms = v.clamp(500, 60_000) as u64;
            }
        }
        s
    }
}

// ---------------------------------------------------------------------------------------------------

/// Consent keys (section 4.4). Ordered values, lowest first.
pub const CONSENT_KEYS: &[(&str, &[&str])] = &[
    ("enabled", &["off", "on"]),
    ("background", &["off", "on"]),
    ("browser", &["off", "tabs", "agent"]),
    ("learning", &["off", "paused", "on"]),
];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Consent {
    pub enabled: String,
    pub background: String,
    pub browser: String,
    pub learning: String,
}

impl Consent {
    pub fn safe(layer1: bool) -> Consent {
        Consent {
            enabled: if layer1 { "on" } else { "off" }.into(),
            background: "off".into(),
            browser: "off".into(),
            learning: "off".into(),
        }
    }

    pub fn from_json(v: &Value) -> Option<Consent> {
        let get = |k: &str| -> Option<String> {
            let s = v.get(k)?.as_str()?;
            let allowed = CONSENT_KEYS.iter().find(|(n, _)| *n == k)?.1;
            allowed.contains(&s).then(|| s.to_string())
        };
        Some(Consent { enabled: get("enabled")?, background: get("background")?, browser: get("browser")?, learning: get("learning")? })
    }

    pub fn get(&self, k: &str) -> &str {
        match k {
            "enabled" => &self.enabled,
            "background" => &self.background,
            "browser" => &self.browser,
            _ => &self.learning,
        }
    }

    /// Key-wise minimum of two consents.
    pub fn lower(&self, other: &Consent) -> Consent {
        let pick = |k: &str| -> String {
            let order = CONSENT_KEYS.iter().find(|(n, _)| *n == k).unwrap().1;
            let a = order.iter().position(|x| *x == self.get(k)).unwrap_or(0);
            let b = order.iter().position(|x| *x == other.get(k)).unwrap_or(0);
            order[a.min(b)].to_string()
        };
        Consent { enabled: pick("enabled"), background: pick("background"), browser: pick("browser"), learning: pick("learning") }
    }
}

pub fn rank(key: &str, value: &str) -> Option<usize> {
    CONSENT_KEYS.iter().find(|(n, _)| *n == key)?.1.iter().position(|v| *v == value)
}

/// Effective consent: without a shell that announced `ws_compose`, safe values (layer 1 only with the
/// `enable-layer1` flag file). With it, the lower of the announced values and consent.json.
pub fn effective_consent(paths: &Paths, announced: Option<&Consent>) -> (Consent, bool) {
    let layer1 = paths.layer1_flag().exists();
    let Some(a) = announced else { return (Consent::safe(layer1), false) };
    let file = util::read_limited(&paths.consent, 64 * 1024)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| Consent::from_json(&v));
    match file {
        Some(f) if &f != a => (a.lower(&f), true),
        Some(_) => (a.clone(), false),
        None => (a.clone(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(tag: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("os-ws-state-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let p = |n: &str| root.join(n);
        Paths {
            home: root.clone(),
            defaults: p("defaults"),
            config: p("config"),
            state: p("state"),
            ctl: p("ctl.sock"),
            consent: p("consent.json"),
            confirmed_hashes: p("confirmed.json"),
            artifacts: p("artifacts"),
            mcp: p("os-mcp"),
            applications: p("applications"),
            attic: p("attic"),
            logos: p("logos"),
        }
    }

    fn fun() -> Def {
        let mut allow = crate::defs::Allowlist::default();
        allow.applications_dir = std::path::PathBuf::from("/nonexistent");
        crate::defs::parse_def("fun", "name = \"fun\"
index = 3
refresh_ttl = \"daily\"
[tiles]
policy = \"agent\"
", &allow).expect("fun parses")
    }

    #[test]
    fn a_failed_compose_is_not_repeated_by_itself_but_a_retry_runs() {
        let (def, now) = (fun(), util::now());
        let mut st = WsState::default();
        assert_eq!(stale_reason(&def, &st, &now), Some("never_composed"));
        // One failure today (a stall, a refused provider): entries no longer compose it.
        st.failures_day = Some(util::day(&now));
        st.failures_today = 1;
        assert_eq!(stale_reason(&def, &st, &now), None);
        // The user's RETRY does.
        st.refresh_requested = true;
        assert_eq!(stale_reason(&def, &st, &now), Some("user_request"));
        // Yesterday's failures count for nothing.
        st.refresh_requested = false;
        st.failures_day = Some("2000-01-01".into());
        assert_eq!(stale_reason(&def, &st, &now), Some("never_composed"));
    }

    #[test]
    fn a_truncated_state_file_starts_from_defaults_and_is_kept() {
        let p = paths("corrupt");
        util::ensure_dir(&p.state).unwrap();
        let f = p.ws_state("work");
        std::fs::write(&f, "{\"entry_seq\": 4, \"windo").unwrap();
        let st = load(&p, "work");
        assert_eq!((st.name.as_str(), st.entry_seq), ("work", 0));
        assert!(!f.exists());
        let mut kept = f.as_os_str().to_owned();
        kept.push(".corrupt");
        assert!(std::path::Path::new(&kept).exists());
        // A zero-length file (power loss after create) is the same.
        std::fs::write(&f, "").unwrap();
        assert_eq!(load(&p, "work").entry_seq, 0);
        let _ = std::fs::remove_dir_all(&p.home);
    }

    #[test]
    fn saving_unchanged_state_does_not_write() {
        let p = paths("same");
        util::ensure_dir(&p.state).unwrap();
        let mut st = load(&p, "work");
        st.entry_seq = 3;
        save(&p, &st).unwrap();
        let f = p.ws_state("work");
        // Make the file read-only content-wise detectable: a rewrite would replace the inode.
        use std::os::unix::fs::MetadataExt;
        let ino = std::fs::metadata(&f).unwrap().ino();
        save(&p, &st).unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().ino(), ino, "an identical save keeps the file");
        st.entry_seq = 4;
        save(&p, &st).unwrap();
        assert_eq!(load(&p, "work").entry_seq, 4);
        let _ = std::fs::remove_dir_all(&p.home);
    }
}
