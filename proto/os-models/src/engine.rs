//! The Ollama engine on this machine: is the program installed, which systemd unit runs it (the user's
//! own `ollama.service` first, else the system one Arch's package ships), is it running, what does the
//! unit's environment set (OLLAMA_HOST, OLLAMA_ORIGINS, OLLAMA_MODELS), and the changes this app makes:
//!
//! - install: a terminal runs `sudo pacman -S --needed <package>` (pacman shows what it installs and
//!   asks; sudo asks for the password if it must), after this app's own confirm. The package name comes
//!   from a fixed list (gpu::Package), passed as an argument, never spliced into the script.
//! - start / stop: `systemctl [--user] start|stop ollama.service` (argv). For the system unit, polkit
//!   asks for the password through the session's agent.
//! - the bind address: a systemd drop-in (`os-models.conf`) with OLLAMA_HOST and OLLAMA_ORIGINS. The
//!   user unit's drop-in is written here directly; the system unit's is written to the cache and a
//!   terminal installs it with sudo, reloads and restarts.
//! - the request log: Ollama's `[GIN]` lines from the unit's journal (`journalctl`, argv).
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const UNIT: &str = "ollama.service";
pub const DROPIN: &str = "os-models.conf";
#[cfg_attr(not(test), allow(dead_code))]
pub const SYSTEM_DROPIN_DIR: &str = "/etc/systemd/system/ollama.service.d";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    User,
    System,
}

impl Scope {
    fn flag(self) -> Option<&'static str> {
        (self == Scope::User).then_some("--user")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// The `ollama` program's path.
    pub binary: Option<PathBuf>,
    /// The unit that runs it, if one exists.
    pub scope: Option<Scope>,
    pub active: bool,
    pub enabled: bool,
    /// The unit's environment (KEY=value).
    pub env: Vec<(String, String)>,
}

impl Status {
    pub fn installed(&self) -> bool {
        self.binary.is_some()
    }

    pub fn var(&self, key: &str) -> Option<&str> {
        self.env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

/// The first `name` on PATH (plus /usr/bin, where pacman puts it).
pub fn which(name: &str, path: &str) -> Option<PathBuf> {
    path.split(':').filter(|d| !d.is_empty()).chain(["/usr/bin"]).map(|d| Path::new(d).join(name)).find(|p| is_exec(p))
}

fn is_exec(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn systemctl(scope: Scope, args: &[&str]) -> Option<String> {
    let mut c = Command::new("systemctl");
    if let Some(f) = scope.flag() {
        c.arg(f);
    }
    let out = c.args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `systemctl show -p Environment --value`: `KEY=value KEY2="a b"` → pairs.
pub fn parse_environment(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut words = Vec::new();
    for c in s.trim().chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    for w in words {
        if let Some((k, v)) = w.split_once('=') {
            if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.retain(|(x, _): &(String, String)| x != k);
                out.push((k.to_string(), v.to_string()));
            }
        }
    }
    out
}

/// Reads the engine's state (a few quick systemctl calls).
pub fn status() -> Status {
    let path = std::env::var("PATH").unwrap_or_default();
    let binary = which("ollama", &path);
    let load = |s: Scope| systemctl(s, &["show", UNIT, "-p", "LoadState", "--value"]).filter(|v| v == "loaded").map(|_| s);
    let scope = load(Scope::User).or_else(|| load(Scope::System));
    let (active, enabled, env) = match scope {
        Some(s) => (
            systemctl(s, &["is-active", UNIT]).as_deref() == Some("active"),
            systemctl(s, &["is-enabled", UNIT]).as_deref() == Some("enabled"),
            systemctl(s, &["show", UNIT, "-p", "Environment", "--value"]).map(|e| parse_environment(&e)).unwrap_or_default(),
        ),
        None => (false, false, Vec::new()),
    };
    Status { binary, scope, active, enabled, env }
}

/// `systemctl [--user] start|stop ollama.service`, waited for (polkit may ask first).
pub fn set_running(scope: Scope, on: bool) -> Result<(), String> {
    let mut c = Command::new("systemctl");
    if let Some(f) = scope.flag() {
        c.arg(f);
    }
    let out = c.args([if on { "start" } else { "stop" }, UNIT]).stdin(Stdio::null()).output().map_err(|e| format!("systemctl: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("systemctl failed").to_string())
    }
}

/// Where the API listens: localhost only, or every interface (the LAN can reach it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bind {
    Local,
    Lan,
}

impl Bind {
    pub fn of(host: Option<&str>) -> Bind {
        match host.map(|h| h.trim().trim_start_matches("http://")) {
            Some(h) if h.starts_with("0.0.0.0") || h.starts_with("[::]") || h.starts_with("::") => Bind::Lan,
            Some(h) if !h.is_empty() && !h.starts_with("127.") && !h.starts_with("localhost") => Bind::Lan,
            _ => Bind::Local,
        }
    }

    pub fn host(self, port: u16) -> String {
        match self {
            Bind::Local => format!("127.0.0.1:{port}"),
            Bind::Lan => format!("0.0.0.0:{port}"),
        }
    }
}

/// An origin list for OLLAMA_ORIGINS: comma separated, each `scheme://host[:port]` or `*`-free words.
pub fn origins_ok(o: &str) -> bool {
    o.is_empty() || (o.len() <= 400 && o.split(',').map(str::trim).all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_alphanumeric() || ":/._-*".contains(c))))
}

/// The drop-in that sets the bind address (and allowed origins, if any).
pub fn render_dropin(bind: Bind, port: u16, origins: &str) -> Result<String, String> {
    if !origins_ok(origins) {
        return Err("origins: comma-separated scheme://host[:port]".into());
    }
    let mut s = String::from("# Written by os-models (Models > Server). Delete this file to go back to the defaults.\n[Service]\n");
    s.push_str(&format!("Environment=\"OLLAMA_HOST={}\"\n", bind.host(port)));
    if !origins.trim().is_empty() {
        let list: Vec<&str> = origins.split(',').map(str::trim).collect();
        s.push_str(&format!("Environment=\"OLLAMA_ORIGINS={}\"\n", list.join(",")));
    }
    Ok(s)
}

/// The port in OLLAMA_HOST (11434 unless it says otherwise).
pub fn port_of(host: Option<&str>) -> u16 {
    host.and_then(|h| h.trim_end_matches('/').rsplit_once(':')).and_then(|(_, p)| p.parse().ok()).unwrap_or(11434)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn user_dropin_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("systemd/user/ollama.service.d")
}

pub fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".cache")).join("os-models")
}

/// The models folder: OLLAMA_MODELS, else the default of the unit's scope.
pub fn models_dir(st: &Status) -> String {
    if let Some(m) = st.var("OLLAMA_MODELS").filter(|m| !m.is_empty()) {
        return m.to_string();
    }
    match st.scope {
        Some(Scope::System) => "/var/lib/ollama".into(),
        _ => home().join(".ollama/models").to_string_lossy().into_owned(),
    }
}

/// Opens os-term (a floating popup) running `script` in sh with `args` as $1, $2...; the window
/// waits for Enter so the user reads the outcome. The script is a constant of this file.
fn terminal(title: &str, script: &str, args: &[&str], press_enter: &str) -> Result<(), String> {
    let full = format!("{script}; printf '\\n%s' \"$0\"; read -r _");
    let mut argv: Vec<&str> = vec!["--class", "os-popup", "--title", title, "-e", "sh", "-c", &full, press_enter];
    argv.extend_from_slice(args);
    let mut child = Command::new("os-term").args(&argv).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("os-term: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The install script: pacman installs the package given as $1 (and asks), then the service starts.
pub const INSTALL_SCRIPT: &str = "sudo pacman -S --needed -- \"$1\" && sudo systemctl enable --now ollama.service";

pub fn install(pkg: crate::gpu::Package, title: &str, press_enter: &str) -> Result<(), String> {
    terminal(title, INSTALL_SCRIPT, &[pkg.name()], press_enter)
}

/// Installs the system unit's drop-in from the file given as $1, reloads and restarts.
pub const DROPIN_SCRIPT: &str = "sudo install -D -m 644 -- \"$1\" /etc/systemd/system/ollama.service.d/os-models.conf && sudo systemctl daemon-reload && sudo systemctl restart ollama.service";

/// Applies a bind address: the user unit's drop-in directly; the system unit's through a terminal.
pub fn apply_bind(scope: Scope, text: &str, title: &str, press_enter: &str) -> Result<bool, String> {
    match scope {
        Scope::User => {
            let dir = user_dropin_dir();
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            std::fs::write(dir.join(DROPIN), text).map_err(|e| e.to_string())?;
            for args in [&["daemon-reload"][..], &["restart", UNIT][..]] {
                let ok = Command::new("systemctl").arg("--user").args(args).stdin(Stdio::null()).status().map_err(|e| e.to_string())?.success();
                if !ok {
                    return Err(format!("systemctl --user {} failed", args.join(" ")));
                }
            }
            Ok(true)
        }
        Scope::System => {
            let dir = cache_dir();
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let file = dir.join(DROPIN);
            std::fs::write(&file, text).map_err(|e| e.to_string())?;
            terminal(title, DROPIN_SCRIPT, &[&file.to_string_lossy()], press_enter)?;
            Ok(false)
        }
    }
}

/// One API request from Ollama's log: `[GIN] 2026/12/05 - 14:38:31 | 200 |  1.204s | 127.0.0.1 | POST "/api/chat"`.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub time: String,
    pub status: u16,
    pub took: String,
    pub client: String,
    pub method: String,
    pub path: String,
}

pub fn parse_gin(line: &str) -> Option<Request> {
    let rest = &line[line.find("[GIN]")? + 5..];
    let f: Vec<&str> = rest.split('|').map(str::trim).collect();
    if f.len() < 5 {
        return None;
    }
    let time = f[0].rsplit(" - ").next().unwrap_or(f[0]).trim().to_string();
    let (method, path) = f[4].split_once(' ')?;
    Some(Request { time, status: f[1].parse().ok()?, took: f[2].to_string(), client: f[3].to_string(), method: method.trim().to_string(), path: path.trim().trim_matches('"').to_string() })
}

/// The last requests from the unit's journal, newest last (empty when the journal can't be read).
pub fn requests(scope: Scope, n: usize) -> Vec<Request> {
    let mut c = Command::new("journalctl");
    if scope == Scope::User {
        c.arg("--user");
    }
    let lines = (n * 4).to_string();
    let Ok(out) = c.args(["-u", UNIT, "-n", &lines, "-o", "cat", "--no-pager", "-q"]).stdin(Stdio::null()).stderr(Stdio::null()).output() else { return Vec::new() };
    let all: Vec<Request> = String::from_utf8_lossy(&out.stdout).lines().filter_map(parse_gin).filter(|r| r.path != "/" && r.path != "/api/version").collect();
    all[all.len().saturating_sub(n)..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_of_the_unit() {
        let e = parse_environment("HOME=/var/lib/ollama OLLAMA_MODELS=/var/lib/ollama \"OLLAMA_ORIGINS=http://a.local,http://b\" OLLAMA_HOST=0.0.0.0:11434");
        assert_eq!(e.len(), 4);
        let st = Status { env: e, scope: Some(Scope::System), ..Default::default() };
        assert_eq!(st.var("OLLAMA_HOST"), Some("0.0.0.0:11434"));
        assert_eq!(st.var("OLLAMA_ORIGINS"), Some("http://a.local,http://b"));
        assert_eq!(models_dir(&st), "/var/lib/ollama");
        assert!(parse_environment("").is_empty());
        assert_eq!(parse_environment("A=1 A=2 bad-key=3"), vec![("A".to_string(), "2".to_string())]);
    }

    #[test]
    fn bind_addresses() {
        assert_eq!(Bind::of(None), Bind::Local);
        assert_eq!(Bind::of(Some("127.0.0.1:11434")), Bind::Local);
        assert_eq!(Bind::of(Some("localhost")), Bind::Local);
        assert_eq!(Bind::of(Some("0.0.0.0:11434")), Bind::Lan);
        assert_eq!(Bind::of(Some("http://0.0.0.0")), Bind::Lan);
        assert_eq!(Bind::of(Some("192.168.1.10:11434")), Bind::Lan);
        assert_eq!(port_of(Some("0.0.0.0:8081")), 8081);
        assert_eq!(port_of(None), 11434);
    }

    #[test]
    fn the_dropin() {
        assert_eq!(
            render_dropin(Bind::Local, 11434, "").unwrap(),
            "# Written by os-models (Models > Server). Delete this file to go back to the defaults.\n[Service]\nEnvironment=\"OLLAMA_HOST=127.0.0.1:11434\"\n"
        );
        let lan = render_dropin(Bind::Lan, 11434, "http://pi.local:3000, app://obsidian.md").unwrap();
        assert!(lan.contains("Environment=\"OLLAMA_HOST=0.0.0.0:11434\"\n"));
        assert!(lan.ends_with("Environment=\"OLLAMA_ORIGINS=http://pi.local:3000,app://obsidian.md\"\n"));
        // Nothing can break out of the quoted value or add a line.
        for bad in ["a\"\nExecStart=/bin/sh", "x y", "a;b", "$(id)"] {
            assert!(render_dropin(Bind::Lan, 11434, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn gin_lines() {
        let r = parse_gin("[GIN] 2026/12/05 - 14:38:31 | 200 |  1.204512s |       127.0.0.1 | POST     \"/api/chat\"").unwrap();
        assert_eq!(r, Request { time: "14:38:31".into(), status: 200, took: "1.204512s".into(), client: "127.0.0.1".into(), method: "POST".into(), path: "/api/chat".into() });
        assert!(parse_gin("time=2026-12-05 level=INFO msg=\"server config\"").is_none());
        assert_eq!(parse_gin("Dec 05 ollama[812]: [GIN] 2026/12/05 - 09:00:01 | 404 |     310µs |  192.168.1.20 | POST     \"/v1/chat/completions\"").unwrap().status, 404);
    }

    #[test]
    fn scripts_take_their_values_as_arguments() {
        assert!(INSTALL_SCRIPT.contains("\"$1\"") && !INSTALL_SCRIPT.contains("ollama-"));
        assert!(DROPIN_SCRIPT.contains("\"$1\""));
        assert!(DROPIN_SCRIPT.contains(SYSTEM_DROPIN_DIR) && DROPIN_SCRIPT.contains(DROPIN));
    }

    #[test]
    fn which_finds_executables_only() {
        let d = std::env::temp_dir().join(format!("os-models-which-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("ollama-test-bin");
        std::fs::write(&f, "#!/bin/sh\n").unwrap();
        assert_eq!(which("ollama-test-bin", &d.to_string_lossy()), None);
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(which("ollama-test-bin", &d.to_string_lossy()), Some(f.clone()));
        std::fs::remove_file(&f).unwrap();
        std::fs::remove_dir(&d).unwrap();
    }
}
