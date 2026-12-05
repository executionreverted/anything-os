//! The OS agent: harness (ACP command), heartbeat and the model preferences the shell's orb saves —
//! in ~/.config/os/agent.json ("heartbeat_secs", and one key per ACP config option id, e.g. "model",
//! "effort"). What the agent may do — its command, how approvals are answered and whether it may use
//! sudo — is in the root-owned /etc/os/agent-policy instead (the agent can write every file the user
//! owns), changed through `pkexec os-agent-policy` (os-shell agentpolicy.rs reads it the same way). API keys live in ~/.config/os/secrets.env
//! (mode 600, sourced by os-session at login and again by the shell whenever the agent starts). This
//! module only ever reports whether a key is set; values are written, never read back, shown or logged
//! (a provider TEST reads one for its request alone, providers.rs).
use crate::sys::{agent_path, config_dir, home_dir, read_json, remove_json_key, running, which, write_private};
use serde_json::{Map, Value};
use std::path::PathBuf;

pub const DEFAULT_AGENT_CMD: &str = "opencode acp";
pub const DEFAULT_HEARTBEAT: u64 = 600;
/// The root-owned agent policy and the helper that writes it.
pub const POLICY_PATH: &str = "/etc/os/agent-policy";
pub fn policy_helper() -> String {
    crate::prefix::helper("os-agent-policy")
}
/// ACP commands still taken from agent.json (older installs kept the choice there): only known ones.
const KNOWN_CMDS: [&str; 3] = ["opencode acp", "claude-code-acp", "codex-acp"];

/// agent.json keys this app owns; every other key is an orb preference.
const OWN_KEYS: [&str; 3] = ["agent_cmd", "heartbeat_secs", "approvals"];
/// Values of "approvals": ask every time, ask once per command per session, allow everything.
pub const APPROVALS: [&str; 3] = ["ask", "session", "all"];

/// Harnesses the OS knows how to drive over ACP.
pub struct Harness {
    pub name: &'static str,
    /// The CLI (login, models).
    pub cli: &'static str,
    /// The program that speaks ACP.
    pub acp: &'static str,
    pub cmd: &'static str,
}

pub const HARNESSES: [Harness; 3] = [
    Harness { name: "OpenCode", cli: "opencode", acp: "opencode", cmd: "opencode acp" },
    Harness { name: "Claude Code", cli: "claude", acp: "claude-code-acp", cmd: "claude-code-acp" },
    Harness { name: "Codex", cli: "codex", acp: "codex-acp", cmd: "codex-acp" },
];

/// (environment variable, provider label)
pub const PROVIDERS: [(&str, &str); 9] = [
    ("OPENCODE_API_KEY", "OpenCode Zen"),
    ("ANTHROPIC_API_KEY", "Anthropic"),
    ("OPENAI_API_KEY", "OpenAI"),
    ("OPENROUTER_API_KEY", "OpenRouter"),
    ("GOOGLE_GENERATIVE_AI_API_KEY", "Google Gemini"),
    ("DEEPSEEK_API_KEY", "DeepSeek"),
    ("GROQ_API_KEY", "Groq"),
    ("XAI_API_KEY", "xAI"),
    ("MISTRAL_API_KEY", "Mistral"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub cli: bool,
    pub acp: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyState {
    pub name: String,
    pub provider: &'static str,
    pub set: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentCfg {
    pub cmd: String,
    pub heartbeat_secs: u64,
    /// Per entry of HARNESSES.
    pub installed: Vec<Installed>,
    /// Other agent.json keys: preferences the orb saved (model, effort, mode …).
    pub prefs: Vec<(String, String)>,
    pub keys: Vec<KeyState>,
    /// Permission bits of secrets.env, if it exists.
    pub secrets_mode: Option<u32>,
    pub shell_running: bool,
    /// How permission requests are handled: "ask" | "session" | "all".
    pub approvals: String,
    /// The agent may use sudo (else it runs with no_new_privs).
    pub sudo: bool,
    /// The fallback providers (providers.rs).
    pub providers: crate::providers::Providers,
}

pub fn secrets_path() -> PathBuf {
    config_dir().join("secrets.env")
}

pub fn inbox_path() -> PathBuf {
    home_dir().join(".local/state/os-shell/inbox")
}

pub fn load() -> Result<AgentCfg, String> {
    use std::os::unix::fs::PermissionsExt;
    let v = read_json(&agent_path())?;
    let policy = load_policy();
    let cmd = std::env::var("OS_AGENT_CMD")
        .ok()
        .filter(|c| !c.trim().is_empty())
        .or(policy.agent_cmd)
        .or_else(|| v["agent_cmd"].as_str().map(str::trim).filter(|c| KNOWN_CMDS.contains(c)).map(str::to_string))
        .unwrap_or_else(|| DEFAULT_AGENT_CMD.to_string());
    let heartbeat_secs = v["heartbeat_secs"]
        .as_u64()
        .or_else(|| v["heartbeat_secs"].as_str().and_then(|s| s.parse().ok()))
        .or_else(|| std::env::var("OS_HEARTBEAT_SECS").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(DEFAULT_HEARTBEAT);
    let prefs = v
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| !OWN_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())))
        .collect();
    let approvals = policy.approvals.unwrap_or_else(|| "ask".into());
    let installed = HARNESSES.iter().map(|h| Installed { cli: which(h.cli).is_some(), acp: which(h.acp).is_some() }).collect();
    let path = secrets_path();
    let secrets_mode = std::fs::metadata(&path).ok().map(|m| m.permissions().mode() & 0o777);
    let names = std::fs::read_to_string(&path).map(|t| key_names(&t)).unwrap_or_default();
    Ok(AgentCfg { cmd, heartbeat_secs, installed, prefs, keys: key_states(&names), secrets_mode, shell_running: running("os-shell"), approvals, sudo: policy.sudo, providers: crate::providers::load() })
}

/// Known providers first, then any other variable in the file.
fn key_states(names: &[(String, bool)]) -> Vec<KeyState> {
    let set = |n: &str| names.iter().any(|(k, s)| k == n && *s);
    let mut out: Vec<KeyState> = PROVIDERS.iter().map(|(n, p)| KeyState { name: n.to_string(), provider: p, set: set(n) }).collect();
    for (n, s) in names {
        if !out.iter().any(|k| &k.name == n) {
            out.push(KeyState { name: n.clone(), provider: "", set: *s });
        }
    }
    out
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && !n.starts_with(|c: char| c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The variable a secrets.env line assigns ("NAME=…" or "export NAME=…").
fn line_name(line: &str) -> Option<&str> {
    let l = line.trim();
    let l = l.strip_prefix("export ").map(str::trim_start).unwrap_or(l);
    let (name, _) = l.split_once('=')?;
    valid_name(name).then_some(name)
}

/// (name, has a non-empty value) for every assignment in secrets.env. Values are not kept.
pub fn key_names(text: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
        let Some(name) = line_name(line) else { continue };
        let value = line.split_once('=').map(|(_, v)| v.trim().trim_matches(|c| c == '"' || c == '\'')).unwrap_or("");
        match out.iter_mut().find(|(n, _)| n == name) {
            Some(e) => e.1 = !value.is_empty(),
            None => out.push((name.to_string(), !value.is_empty())),
        }
    }
    out
}

/// secrets.env text with `name` replaced (Some) or removed (None). The value is single-quoted for sh.
pub fn with_key(text: &str, name: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().filter(|l| line_name(l) != Some(name)).map(str::to_string).collect();
    if let Some(v) = value {
        lines.push(format!("{name}='{}'", v.replace('\'', r"'\''")));
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Writes (Some) or removes (None) one key in secrets.env, keeping every other line; mode 600.
pub fn write_key(name: &str, value: Option<String>) -> Result<(), String> {
    if !valid_name(name) {
        return Err(format!("{name}: not a variable name"));
    }
    let value = value.map(|v| v.trim().to_string());
    if let Some(v) = &value {
        if v.is_empty() || v.contains(['\n', '\r', '\0']) {
            return Err(crate::i18n::t("key_invalid").to_string());
        }
    }
    let path = secrets_path();
    let old = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    write_private(&path, &with_key(&old, name, value.as_deref()))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Policy {
    pub sudo: bool,
    pub approvals: Option<String>,
    pub agent_cmd: Option<String>,
}

/// The policy file's `key=value` lines (unknown keys and values are ignored).
pub fn parse_policy(text: &str) -> Policy {
    let mut p = Policy::default();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        match k.trim() {
            "sudo" => p.sudo = v == "on",
            "approvals" if APPROVALS.contains(&v) => p.approvals = Some(v.to_string()),
            "agent_cmd" if !v.is_empty() && !v.chars().any(char::is_control) => p.agent_cmd = Some(v.to_string()),
            _ => {}
        }
    }
    p
}

/// The policy as the shell applies it: a file only root may write, else the defaults.
pub fn load_policy() -> Policy {
    use std::os::unix::fs::MetadataExt;
    match std::fs::symlink_metadata(POLICY_PATH) {
        Ok(m) if m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0 => std::fs::read_to_string(POLICY_PATH).map(|t| parse_policy(&t)).unwrap_or_default(),
        _ => Policy::default(),
    }
}

/// Sets one policy key as root (pkexec; administrators at the screen pass without a prompt).
fn set_policy(key: &str, value: &str) -> Result<(), String> {
    crate::sys::run_for("pkexec", &[policy_helper().as_str(), key, value], 120).map(|_| ()).map_err(|e| e.text())
}

pub fn save_cmd(cmd: &str) -> Result<(), String> {
    set_policy("cmd", cmd.trim())
}

/// Lets the agent use sudo (on) or starts it with no_new_privs (off); the agent restarts to apply it.
pub fn save_sudo(on: bool) -> Result<(), String> {
    set_policy("sudo", if on { "on" } else { "off" })?;
    // The shell may not be running (setup, a test): the next start applies it then.
    let _ = restart_agent();
    Ok(())
}

pub fn save_heartbeat(secs: u64) -> Result<(), String> {
    let mut m = Map::new();
    m.insert("heartbeat_secs".into(), Value::from(secs));
    crate::sys::merge_json(&agent_path(), m)
}

/// The heartbeat prompt shipped with the OS, and the user's copy that overrides it section by section
/// (os-shell agenda.rs reads both at every beat).
pub const HEARTBEAT_SHIPPED: &str = "/usr/share/os/heartbeat.md";
pub fn heartbeat_file() -> PathBuf {
    config_dir().join("heartbeat.md")
}

/// Makes sure the user has a heartbeat prompt to edit: their own when there is one, else a copy of the
/// shipped file. Returns the file's path.
pub fn heartbeat_prepare(shipped: &std::path::Path, user: &std::path::Path) -> Result<PathBuf, String> {
    if user.exists() {
        return Ok(user.to_path_buf());
    }
    if let Some(dir) = user.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::copy(shipped, user).map_err(|e| format!("{}: {e}", shipped.display()))?;
    Ok(user.to_path_buf())
}

/// Deletes the user's heartbeat prompt: the shipped one applies again. None there is fine.
pub fn heartbeat_reset(user: &std::path::Path) -> Result<(), String> {
    match std::fs::remove_file(user) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", user.display())),
        _ => Ok(()),
    }
}

/// Opens the heartbeat prompt in the user's editor, created from the shipped file first.
pub fn heartbeat_edit() -> Result<(), String> {
    let path = heartbeat_prepare(std::path::Path::new(HEARTBEAT_SHIPPED), &heartbeat_file())?;
    crate::sys::spawn("xdg-open", &[&path.to_string_lossy()]).map_err(|e| e.text())
}

pub fn save_approvals(mode: &str) -> Result<(), String> {
    if !APPROVALS.contains(&mode) {
        return Err(format!("approvals: {mode}"));
    }
    set_policy("approvals", mode)
}

/// Forgets an orb preference; the harness default applies to the next session.
pub fn reset_pref(key: &str) -> Result<(), String> {
    remove_json_key(&agent_path(), key)
}

/// Asks the running shell to reconnect its agent (the inbox's "/connect" command).
pub fn restart_agent() -> Result<(), String> {
    inbox("/connect")
}

/// Makes the shell forget the commands allowed "once per command" in this agent session.
pub fn forget_session_approvals() -> Result<(), String> {
    inbox("/approvals-reset")
}

/// Appends one command line to the shell's inbox (it must be running to read it).
pub(crate) fn inbox(line: &str) -> Result<(), String> {
    use std::io::Write;
    if !running("os-shell") {
        return Err(crate::i18n::t("restart_none").to_string());
    }
    let path = inbox_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Under the inbox lock: the shell reads and empties the file under it too.
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.lock().and_then(|_| f.write_all(format!("{line}\n").as_bytes())))
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heartbeat_prompt_is_copied_once_and_reset_by_deleting_it() {
        let dir = std::env::temp_dir().join(format!("os-settings-hb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (shipped, user) = (dir.join("shipped.md"), dir.join("cfg/heartbeat.md"));
        std::fs::write(&shipped, "## Notes\nshipped\n").unwrap();
        assert!(heartbeat_prepare(&dir.join("none.md"), &user).is_err(), "no shipped file, no copy");
        assert_eq!(heartbeat_prepare(&shipped, &user).unwrap(), user);
        assert_eq!(std::fs::read_to_string(&user).unwrap(), "## Notes\nshipped\n");
        std::fs::write(&user, "## Notes\nmine\n").unwrap();
        heartbeat_prepare(&shipped, &user).unwrap();
        assert_eq!(std::fs::read_to_string(&user).unwrap(), "## Notes\nmine\n", "the user's copy is kept");
        heartbeat_reset(&user).unwrap();
        assert!(!user.exists() && shipped.exists());
        heartbeat_reset(&user).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn policy_lines() {
        let p = parse_policy("# root
sudo=on
approvals=session
agent_cmd=codex-acp
x=1
");
        assert_eq!(p, Policy { sudo: true, approvals: Some("session".into()), agent_cmd: Some("codex-acp".into()) });
        assert_eq!(parse_policy("sudo=1
approvals=any
"), Policy::default());
    }

    #[test]
    fn secrets_lines() {
        let text = "# keys\nOPENCODE_API_KEY=abc\nexport OPENAI_API_KEY=\"\"\nFOO_TOKEN='x'\nnot a line\n";
        assert_eq!(
            key_names(text),
            vec![("OPENCODE_API_KEY".to_string(), true), ("OPENAI_API_KEY".to_string(), false), ("FOO_TOKEN".to_string(), true)]
        );
        let ks = key_states(&key_names(text));
        assert_eq!(ks.len(), PROVIDERS.len() + 1);
        assert!(ks[0].set && !ks[2].set);
        assert_eq!(ks.last().unwrap().name, "FOO_TOKEN");

        let t2 = with_key(text, "OPENAI_API_KEY", Some("it's"));
        assert!(!t2.contains("export OPENAI_API_KEY"));
        assert!(t2.ends_with("OPENAI_API_KEY='it'\\''s'\n"));
        assert!(t2.starts_with("# keys\nOPENCODE_API_KEY=abc\n"));
        let t3 = with_key(&t2, "OPENCODE_API_KEY", None);
        assert!(!t3.contains("OPENCODE_API_KEY"));
        assert_eq!(with_key("", "A_KEY", Some("v")), "A_KEY='v'\n");
    }

    #[test]
    fn write_key_mode_600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("os-settings-secrets-{}", std::process::id()));
        let p = dir.join("secrets.env");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&p, "A=1\n").unwrap();
        write_private(&p, &with_key("A=1\n", "B_KEY", Some("two"))).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "A=1\nB_KEY='two'\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
