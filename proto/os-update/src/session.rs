//! The user-session side of an apply: validate a Hyprland config before it can land, restart only what
//! changed (never the user's apps), and decide whether the session is healthy afterwards.
use crate::util::Res;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// What a set of changed bundle paths needs.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Effects {
    /// os-shell restarts (os-shell-start brings it back with the new program).
    pub shell: bool,
    /// os-backdrop restarts (its supervisor brings it back).
    pub backdrop: bool,
    /// The Hyprland config (or a file it loads) changed: reload after validation.
    pub hypr: bool,
    /// User units changed: `systemctl --user daemon-reload`.
    pub user_units: bool,
    /// Take effect at the next session (session scripts that are running now keep their old copy).
    pub next_session: Vec<String>,
    /// Apps: the new version starts the next time they are opened.
    pub next_launch: Vec<String>,
}

impl Effects {
    pub fn of(changed: &[String]) -> Effects {
        let mut e = Effects::default();
        for p in changed {
            match p.as_str() {
                "bin/os-shell" => e.shell = true,
                "bin/os-backdrop" => e.backdrop = true,
                "rootfs/usr/local/bin/os-shell-start" | "rootfs/usr/local/bin/os-session" | "rootfs/usr/local/bin/os-backdrop-start" => {
                    e.next_session.push(p.trim_start_matches("rootfs/usr/local/bin/").to_string())
                }
                _ if hypr_related(p) => e.hypr = true,
                _ if p.starts_with("rootfs/etc/systemd/user/") => e.user_units = true,
                _ => {
                    if let Some(n) = p.strip_prefix("bin/") {
                        e.next_launch.push(n.to_string());
                    }
                }
            }
        }
        e
    }

    /// Human summary ("what changes"), English.
    pub fn summary(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.shell {
            out.push("the shell restarts (open windows stay)".to_string());
        }
        if self.backdrop {
            out.push("the backdrop restarts".to_string());
        }
        if self.hypr {
            out.push("window manager settings reload".to_string());
        }
        if !self.next_launch.is_empty() {
            out.push(format!("next time they open: {}", self.next_launch.join(", ")));
        }
        if !self.next_session.is_empty() {
            out.push(format!("next sign-in: {}", self.next_session.join(", ")));
        }
        out
    }
}

/// Files the Hyprland config reads (hyprland.lua loads binds.lua, the workspace slots and the theme).
pub fn hypr_related(path: &str) -> bool {
    path.starts_with("rootfs/etc/os/hypr/") || (path.starts_with("rootfs/etc/os/") && path.ends_with(".lua")) || path == "rootfs/etc/os/theme/theme.toml"
}

fn copy_tree(from: &Path, to: &Path) -> Res<()> {
    let Ok(rd) = fs::read_dir(from) else { return Ok(()) };
    fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for e in rd.filter_map(Result::ok) {
        let ft = e.file_type().map_err(|e| e.to_string())?;
        let dst = to.join(e.file_name());
        if ft.is_dir() {
            copy_tree(&e.path(), &dst)?;
        } else if ft.is_file() || ft.is_symlink() {
            // Unreadable files are skipped: the config only reads world-readable ones.
            let _ = fs::copy(e.path(), &dst);
        }
    }
    Ok(())
}

/// Lua files name their siblings by absolute path: point "/etc/os/..." at the check tree.
pub fn rewrite_paths(text: &str, tree: &Path) -> String {
    let to = tree.join("etc/os").to_string_lossy().into_owned();
    text.replace("\"/etc/os/", &format!("\"{to}/")).replace("'/etc/os/", &format!("'{to}/"))
}

fn rewrite_tree(dir: &Path, tree: &Path) -> Res<()> {
    for e in fs::read_dir(dir).map_err(|e| e.to_string())?.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() {
            rewrite_tree(&p, tree)?;
        } else if p.extension().is_some_and(|x| x == "lua") {
            let t = fs::read_to_string(&p).map_err(|e| e.to_string())?;
            fs::write(&p, rewrite_paths(&t, tree)).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// `Hyprland --verify-config` on the live /etc/os with the release's files laid over it, in a private
/// copy and a private runtime dir (so it never binds the running session's sockets). Ok(None): checked;
/// Ok(Some(note)): could not check (no Hyprland), not an error.
pub fn verify_hypr(live_root: &Path, unpacked: &Path, work: &Path) -> Res<Option<String>> {
    let tree = work.join("hyprcheck");
    let _ = fs::remove_dir_all(&tree);
    copy_tree(&live_root.join("etc/os"), &tree.join("etc/os"))?;
    copy_tree(&unpacked.join("rootfs/etc/os"), &tree.join("etc/os"))?;
    rewrite_tree(&tree.join("etc/os"), &tree)?;
    let rt = work.join("rt");
    fs::create_dir_all(&rt).map_err(|e| e.to_string())?;
    fs::set_permissions(&rt, std::os::unix::fs::PermissionsExt::from_mode(0o700)).map_err(|e| e.to_string())?;
    let cfg = tree.join("etc/os/hypr/hyprland.lua");
    let out = match Command::new("Hyprland")
        .args(["--verify-config", "-c"])
        .arg(&cfg)
        .env("XDG_RUNTIME_DIR", &rt)
        .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .output()
    {
        Ok(o) => o,
        Err(_) => return Ok(Some("Hyprland is not installed; config not checked".into())),
    };
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let result = verify_result(out.status.success(), &text);
    let _ = fs::remove_dir_all(&tree);
    let _ = fs::remove_dir_all(&rt);
    result.map(|_| None)
}

/// Hyprland prints "======== Config parsing result:" then "config ok" or the errors.
pub fn verify_result(success: bool, output: &str) -> Res<()> {
    let tail = output.rsplit("Config parsing result:").next().unwrap_or("").trim();
    if success && tail.contains("config ok") {
        return Ok(());
    }
    let first = tail.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no output");
    Err(format!("the new window manager config does not load: {first}"))
}

fn pgrep(name: &str) -> Option<u32> {
    let out = Command::new("pgrep").args(["-x", "-u", &uid_arg(), name]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().next()?.trim().parse().ok()
}

fn uid_arg() -> String {
    crate::util::euid().map(|u| u.to_string()).unwrap_or_else(|| "0".into())
}

fn pkill(name: &str) {
    let _ = Command::new("pkill").args(["-x", "-u", &uid_arg(), name]).status();
}

pub fn in_hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

/// Restarts what `e` needs; returns what was done. `dry`: only report (fake root / tests).
pub fn restart(e: &Effects, dry: bool) -> Vec<String> {
    let mut done = Vec::new();
    let mut act = |what: &str, f: &dyn Fn()| {
        if !dry {
            f();
        }
        done.push(if dry { format!("would {what}") } else { what.to_string() });
    };
    if e.user_units {
        act("reload user units", &|| {
            let _ = Command::new("systemctl").args(["--user", "daemon-reload"]).status();
        });
    }
    if e.hypr && (dry || in_hyprland()) {
        act("reload the window manager config", &|| {
            let _ = Command::new("hyprctl").arg("reload").stdout(Stdio::null()).status();
        });
    }
    // os-shell-start (Hyprland session) restarts os-shell; elsewhere (cage) killing it ends the session.
    if e.shell && (dry || (in_hyprland() && pgrep("os-shell-start").is_some())) {
        act("restart the shell", &|| pkill("os-shell"));
    }
    if e.backdrop && (dry || pgrep("os-backdrop").is_some()) {
        act("restart the backdrop", &|| pkill("os-backdrop"));
    }
    done
}

/// How the session is judged after an apply.
pub enum Probe {
    /// The real session: os-shell up and staying up, no Hyprland config errors.
    Session { shell: bool, hypr: bool },
    /// A command (exit 0 = healthy); only with a fake root (dry runs).
    Command(String),
}

/// `hyprctl -j configerrors` answers a JSON list; a healthy config gives [] or [""].
pub fn config_errors(json: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(json).unwrap_or_else(|_| vec![format!("unreadable answer: {}", json.trim())]).into_iter().filter(|s| !s.trim().is_empty()).collect()
}

pub fn health(p: &Probe) -> Res<()> {
    match p {
        Probe::Command(c) => {
            let ok = Command::new("sh").args(["-c", c]).status().map(|s| s.success()).unwrap_or(false);
            if ok {
                Ok(())
            } else {
                Err(format!("health command failed: {c}"))
            }
        }
        Probe::Session { shell, hypr } => {
            if *shell {
                // Up within 20 s, and the same process 8 s later (os-shell-start restarts a crashing one).
                let start = Instant::now();
                let pid = loop {
                    if let Some(p) = pgrep("os-shell") {
                        break p;
                    }
                    if start.elapsed() > Duration::from_secs(20) {
                        return Err("the shell did not start".into());
                    }
                    sleep(Duration::from_millis(500));
                };
                sleep(Duration::from_secs(8));
                if pgrep("os-shell") != Some(pid) {
                    return Err("the shell keeps exiting".into());
                }
            }
            if *hypr && in_hyprland() {
                let out = Command::new("hyprctl").args(["-j", "configerrors"]).output().map_err(|e| format!("hyprctl: {e}"))?;
                let errs = config_errors(&String::from_utf8_lossy(&out.stdout));
                if let Some(first) = errs.first() {
                    return Err(format!("window manager config errors: {first}"));
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::testdir::TempDir;

    #[test]
    fn effects_of_changes() {
        let c = |v: &[&str]| Effects::of(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let e = c(&["bin/os-shell", "bin/os-term", "rootfs/etc/os/hypr/binds.lua", "rootfs/usr/local/bin/os-shell-start"]);
        assert!(e.shell && e.hypr && !e.backdrop);
        assert_eq!((e.next_launch.clone(), e.next_session.clone()), (vec!["os-term".to_string()], vec!["os-shell-start".to_string()]));
        assert!(c(&["rootfs/etc/os/workspaces/os-slots.lua"]).hypr && c(&["rootfs/etc/os/theme/theme.toml"]).hypr);
        assert!(!c(&["rootfs/etc/os/workspaces/apps.toml"]).hypr);
        assert!(c(&["bin/os-backdrop"]).backdrop && c(&["rootfs/etc/systemd/user/x.timer"]).user_units);
        assert_eq!(c(&[]).summary(), Vec::<String>::new());
        assert_eq!(restart(&e, true), vec!["would reload the window manager config", "would restart the shell"]);
    }

    #[test]
    fn hypr_check_tree_and_result() {
        let t = TempDir::new("hypr");
        let tree = t.path().join("tree");
        assert_eq!(rewrite_paths("dofile(\"/etc/os/hypr/binds.lua\") x('/etc/os/theme/theme.toml') \"/etc/other\"", &tree), format!("dofile(\"{0}/etc/os/hypr/binds.lua\") x('{0}/etc/os/theme/theme.toml') \"/etc/other\"", tree.display()));
        assert!(verify_result(true, "noise\n======== Config parsing result:\n\nconfig ok\n").is_ok());
        let e = verify_result(false, "======== Config parsing result:\n\n/x/bad.lua:1: syntax error near 'is'\n").unwrap_err();
        assert!(e.contains("syntax error near 'is'"), "{e}");
        assert!(verify_result(false, "").is_err());
        assert_eq!(config_errors("[\"\"]"), Vec::<String>::new());
        assert_eq!(config_errors("[]"), Vec::<String>::new());
        assert_eq!(config_errors("[\"line 3: bad\"]"), vec!["line 3: bad"]);
        assert_eq!(config_errors("oops").len(), 1);
    }

    #[test]
    fn probe_commands() {
        assert!(health(&Probe::Command("true".into())).is_ok());
        assert!(health(&Probe::Command("false".into())).is_err());
    }
}
