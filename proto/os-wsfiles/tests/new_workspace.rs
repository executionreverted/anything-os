//! End to end, in a temporary home: the agent's complete proposal (os-mcp `workspace_create`, through
//! `os-ws propose-new --spec`), the user's Accept (`accept_proposal`, as the shell's card does), the
//! sync the shell runs after it, and os-mcp placing the workspace's catalog tiles. The accepted
//! workspace is not empty: it has its tiles, its apps open on entry and its agent instructions.
//!
//! It needs the built binaries: `OS_WS_TEST_BIN=<os-ws> OS_MCP_TEST_BIN=<os-mcp> cargo test`. Without
//! them it says so and passes.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn bin(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_file())
}

fn read_json(p: &Path) -> Value {
    std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

#[test]
fn an_accepted_proposal_is_a_complete_workspace() {
    let (Some(os_ws), Some(os_mcp)) = (bin("OS_WS_TEST_BIN"), bin("OS_MCP_TEST_BIN")) else {
        eprintln!("skipped: set OS_WS_TEST_BIN and OS_MCP_TEST_BIN to the built os-ws and os-mcp");
        return;
    };
    let defaults = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image/rootfs/etc/os/workspaces");
    let root = std::env::temp_dir().join(format!("os-wsfiles-e2e-{}", std::process::id()));
    let home = root.join("home");
    let state = home.join(".local/state/os/workspaces");
    let artifacts = home.join("artifacts");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&artifacts).unwrap();
    // Every path of every program points into the temporary home (this is the only test in this file,
    // so no other test sees the variables).
    for (k, v) in [
        ("HOME", home.clone()),
        ("OS_WS_HOME", home.clone()),
        ("OS_WS_BIN", os_ws.clone()),
        ("OS_WS_MCP", os_mcp.clone()),
        ("OS_WS_DEFAULTS_DIR", defaults.clone()),
        ("OS_WS_CONFIG_DIR", home.join(".config/os/workspaces")),
        ("OS_WS_STATE_DIR", state.clone()),
        ("OS_WS_CONSENT", home.join(".local/state/os-shell/consent.json")),
        ("OS_WS_CONFIRMED", home.join(".local/state/os-shell/ws-confirmed.json")),
        ("OS_WS_ARTIFACTS", artifacts.clone()),
        ("OS_ARTIFACTS", artifacts.clone()),
        ("OS_WS_CTL", root.join("no-shell.sock")),
        ("OS_WS_APPLICATIONS", root.join("applications")),
        ("OS_WS_LOGOS_DIR", root.join("logos")),
        ("OS_WS_ENV_FILE", root.join("none.env")),
    ] {
        std::env::set_var(k, v);
    }
    std::env::set_var("OS_WS_NO_RELOAD", "1");
    std::env::remove_var("HYPRLAND_INSTANCE_SIGNATURE");
    // What the daemon would have recorded from `os-mcp --caps`.
    let caps = Command::new(&os_mcp).arg("--caps").output().unwrap();
    let caps: Value = serde_json::from_slice(&caps.stdout).unwrap_or_else(|_| json!(String::from_utf8_lossy(&caps.stdout).split_whitespace().collect::<Vec<_>>()));
    let mcp_caps = if caps.is_array() { caps.clone() } else { caps["mcp"].clone() };
    assert!(mcp_caps.to_string().contains("seed_tiles"), "os-mcp --caps: {caps}");
    std::fs::write(state.join("defs.json"), json!({ "caps": { "shell": [], "mcp": mcp_caps }, "workspaces": [] }).to_string()).unwrap();
    let sync = || {
        let out = Command::new(&os_ws).arg("sync").output().unwrap();
        assert!(out.status.success(), "os-ws sync: {}", String::from_utf8_lossy(&out.stderr));
    };
    sync();

    // The agent's one call (os-mcp tool workspace_create), after the questions.
    let call = json!({
        "name": "dev", "label": "Dev", "brief": "Rust work on the os repo", "icon": "code", "hue": "lilac",
        "agent": "Be terse. Run cargo test before saying a change works. Ask before pushing.",
        "tiles": [
            { "entry": "gh-repo", "params": { "repo": "rust-lang/rust" } },
            { "entry": "coding-agents" },
            { "entry": "launch" },
            { "entry": "notes-recent" }
        ],
        "apps": [{ "app": "os-term", "slot": "side" }],
        "columns": ["main:0.6", "side:0.4"],
        "urls": ["https://docs.rs/"]
    });
    let out = Command::new(&os_mcp).args(["tool", "workspace_create", &call.to_string()]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "workspace_create: {said} {}", String::from_utf8_lossy(&out.stderr));
    assert!(said.contains("4 tiles") && said.contains("apps os-term") && said.contains("agent instructions"), "{said}");
    let proposal = std::fs::read_to_string(state.join("proposals/dev.toml")).unwrap();
    for want in ["[[tiles.seed]]", "entry = \"gh-repo\"", "repo = \"rust-lang/rust\"", "open_apps = true", "agent = ", "app = \"os-term\"", "policy = \"fixed\"", "show_global = false"] {
        assert!(proposal.contains(want), "{want} in\n{proposal}");
    }
    // The card's diff shows all of it.
    let diff: Vec<String> = os_wsfiles::proposal_diff("dev").into_iter().map(|(_, l)| l).collect();
    assert!(diff.iter().any(|l| l.contains("coding-agents")) && diff.iter().any(|l| l.starts_with("agent = ")), "{diff:?}");

    // A bad call is refused before anything is proposed.
    let bad = json!({ "name": "bad", "brief": "x", "tiles": [{ "entry": "qqqq-zzzz-xxxx" }] });
    let out = Command::new(&os_mcp).args(["tool", "workspace_create", &bad.to_string()]).output().unwrap();
    assert!(!out.status.success() && !state.join("proposals/bad.toml").exists());

    // Accept, then the sync the shell runs after it.
    os_wsfiles::accept_proposal("dev").unwrap();
    sync();
    let shown = os_wsfiles::show("dev", None).unwrap();
    assert_eq!(shown["confirmed"], true, "{shown}");
    assert_eq!((shown["open_apps"].as_bool(), shown["agent"].as_bool(), shown["seed"].as_u64()), (Some(true), Some(true), Some(4)), "{shown}");
    let defs = read_json(&state.join("defs.json"));
    let dev = defs["workspaces"].as_array().unwrap().iter().find(|w| w["name"] == "dev").cloned().unwrap();
    assert!(dev["agent"].as_str().unwrap().starts_with("Be terse."), "{dev}");
    assert_eq!(dev["apps"], json!(["os-term"]));

    // os-mcp places the tiles in the background: wait for them.
    let ids = ["ws-dev-gh-repo", "ws-dev-coding-agents", "ws-dev-launch", "ws-dev-notes-recent"];
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) && !ids.iter().all(|id| artifacts.join(id).join("view.json").is_file() || seeded(&state, id)) {
        std::thread::sleep(Duration::from_millis(200));
    }
    let placed: Vec<&str> = ids.iter().copied().filter(|id| artifacts.join(id).join("view.json").is_file()).collect();
    assert!(placed.len() >= 3, "placed {placed:?}; ledger {}", read_json(&state.join("seeded.json")));
    for id in &placed {
        let v = read_json(&artifacts.join(id).join("view.json"));
        assert_eq!(v["workspace"], "dev", "{id}: {v}");
    }
    assert!(placed.contains(&"ws-dev-coding-agents") && placed.contains(&"ws-dev-launch"));

    // A tile the user removes stays removed: the ledger keeps it from coming back on the next sync.
    std::fs::remove_dir_all(artifacts.join("ws-dev-launch")).unwrap();
    let out = Command::new(&os_mcp).args(["seed-tiles", "--defs"]).arg(state.join("defs.json")).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("0 seeded"), "{}", String::from_utf8_lossy(&out.stdout));
    assert!(!artifacts.join("ws-dev-launch").exists());

    let _ = std::fs::remove_dir_all(&root);
}

fn seeded(state: &Path, id: &str) -> bool {
    read_json(&state.join("seeded.json"))["dev"].as_array().is_some_and(|a| a.iter().any(|x| x == id))
}
