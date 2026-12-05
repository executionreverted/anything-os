//! File locations (docs/workspaces.md section 3) and the test overrides of section 8.

use std::path::PathBuf;

/// Where the image installs the binary. Dispatches use the path of the running binary instead, so a
/// test copy under /tmp launches itself.
pub fn installed_exe() -> String {
    crate::prefix::bin("os-ws")
}

/// Loads `OS_WS_*` overrides from `os-ws.env` next to the binary (or `$OS_WS_ENV_FILE`). A test copy in
/// /tmp/ws-test/bin uses this so that `os-ws spawn`, started by Hyprland with the compositor's
/// environment, still sees the test directories. Variables already set win.
pub fn load_env_file() {
    let file = match std::env::var_os("OS_WS_ENV_FILE") {
        Some(f) => PathBuf::from(f),
        None => match std::env::current_exe() {
            Ok(e) => e.with_file_name("os-ws.env"),
            Err(_) => return,
        },
    };
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    for line in text.lines().take(64) {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if k.starts_with("OS_WS_")
                && k.chars().all(|c| c.is_ascii_uppercase() || c == '_')
                && std::env::var_os(k).is_none()
            {
                std::env::set_var(k, v.trim());
            }
        }
    }
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

#[derive(Clone, Debug)]
pub struct Paths {
    /// Home used for local data sources (todo.md, git projects); `OS_WS_HOME` in tests.
    pub home: PathBuf,
    pub defaults: PathBuf,
    pub config: PathBuf,
    pub state: PathBuf,
    pub ctl: PathBuf,
    pub consent: PathBuf,
    pub confirmed_hashes: PathBuf,
    pub artifacts: PathBuf,
    pub mcp: PathBuf,
    pub applications: PathBuf,
    #[allow(dead_code)] // Undo of a definition change (shell side) moves files here
    pub attic: PathBuf,
    /// Custom workspace logos (`<name>.svg`, sanitised; os-wsfiles logo.rs).
    pub logos: PathBuf,
}

impl Paths {
    pub fn from_env() -> Paths {
        let real_home = env_path("HOME").unwrap_or_else(|| PathBuf::from("/"));
        let runtime = env_path("XDG_RUNTIME_DIR")
            .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })));
        Paths {
            home: env_path("OS_WS_HOME").unwrap_or_else(|| real_home.clone()),
            defaults: env_path("OS_WS_DEFAULTS_DIR").unwrap_or_else(|| PathBuf::from("/etc/os/workspaces")),
            config: env_path("OS_WS_CONFIG_DIR").unwrap_or_else(|| real_home.join(".config/os/workspaces")),
            state: env_path("OS_WS_STATE_DIR").unwrap_or_else(|| real_home.join(".local/state/os/workspaces")),
            ctl: env_path("OS_WS_CTL").unwrap_or_else(|| runtime.join("os-shell/ctl.sock")),
            consent: env_path("OS_WS_CONSENT").unwrap_or_else(|| real_home.join(".local/state/os-shell/consent.json")),
            confirmed_hashes: env_path("OS_WS_CONFIRMED")
                .unwrap_or_else(|| real_home.join(".local/state/os-shell/ws-confirmed.json")),
            artifacts: env_path("OS_WS_ARTIFACTS")
                .or_else(|| env_path("OS_ARTIFACTS"))
                .unwrap_or_else(|| real_home.join("artifacts")),
            mcp: env_path("OS_WS_MCP").unwrap_or_else(|| PathBuf::from(crate::prefix::bin("os-mcp"))),
            applications: env_path("OS_WS_APPLICATIONS").unwrap_or_else(|| PathBuf::from("/usr/share/applications")),
            attic: env_path("OS_WS_ATTIC").unwrap_or_else(|| real_home.join("attic")),
            logos: env_path("OS_WS_LOGOS_DIR").unwrap_or_else(|| real_home.join(".local/share/os/workspaces/logos")),
        }
    }

    pub fn layout_txt(&self) -> PathBuf {
        self.state.join("layout.txt")
    }
    pub fn defs_json(&self) -> PathBuf {
        self.state.join("defs.json")
    }
    pub fn budget_json(&self) -> PathBuf {
        self.state.join("budget.json")
    }
    pub fn state_lock(&self) -> PathBuf {
        self.state.join("state.lock")
    }
    pub fn log(&self) -> PathBuf {
        self.state.join("daemon.log")
    }
    pub fn ws_state(&self, name: &str) -> PathBuf {
        self.state.join(format!("{name}.json"))
    }
    pub fn confirmed_dir(&self) -> PathBuf {
        self.state.join("confirmed")
    }
    pub fn proposals_dir(&self) -> PathBuf {
        self.state.join("proposals")
    }
    pub fn expect_browser(&self) -> PathBuf {
        self.state.join("expect-browser")
    }
    pub fn daemon_lock(&self, sig: &str) -> PathBuf {
        self.state.join(format!("daemon-{sig}.lock"))
    }
    pub fn layer1_flag(&self) -> PathBuf {
        self.config.join("enable-layer1")
    }
}
