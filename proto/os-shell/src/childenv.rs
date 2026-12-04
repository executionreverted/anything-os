//! The environment of the programs the shell starts (apps, button runs, the agent).
//! - UI-only GPU variables: on hybrid laptops os-session writes variables that hide the NVIDIA drivers
//!   from the UI processes ($XDG_RUNTIME_DIR/os/gpu-ui.env: VK_LOADER_DRIVERS_DISABLE,
//!   __EGL_VENDOR_LIBRARY_FILENAMES), so drawing the shell never wakes the discrete GPU; os-shell-start
//!   sources them for the shell alone. Children get the session's environment without them, or an app
//!   started with `prime-run` could not reach the NVIDIA GPU.
//! - API keys: the agent loads ~/.config/os/secrets.env again at every start, so keys added or removed
//!   in Settings apply on the next (re)connect without restarting the shell.
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

/// Variable names a sh env file assigns ("NAME=…" or "export NAME=…"); other lines are skipped.
fn names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
            let (name, _) = line.split_once('=')?;
            let valid = name.chars().next().map_or(false, |c| c == '_' || c.is_ascii_alphabetic())
                && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
            valid.then(|| name.to_string())
        })
        .collect()
}

/// The UI-only variable names (read once: os-shell-start sourced the same file before starting the shell).
fn ui_only() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(|dir| PathBuf::from(dir).join("os/gpu-ui.env"))
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| names(&text))
            .unwrap_or_default()
    })
}

/// Drops the shell's UI-only variables from a program's environment.
pub fn for_app(cmd: &mut Command) -> &mut Command {
    for name in ui_only() {
        cmd.env_remove(name);
    }
    cmd
}

/// sh line that loads secrets.env as it is now (the agent's command runs after it).
pub const LOAD_SECRETS: &str = "f=\"$HOME/.config/os/secrets.env\"; [ -f \"$f\" ] && { set -a; . \"$f\"; set +a; }; unset f;";

/// Prepares the agent's environment: like an app's, and without any key secrets.env has assigned since
/// the shell started (the session loaded the file once at login), so a removed key is really gone;
/// `LOAD_SECRETS` then loads the file as it is now.
pub fn for_agent(cmd: &mut Command) -> &mut Command {
    static SEEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let text = std::fs::read_to_string(crate::home_dir().join(".config/os/secrets.env")).unwrap_or_default();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.extend(names(&text));
    for name in seen.iter() {
        cmd.env_remove(name);
    }
    for_app(cmd)
}

/// Sets no_new_privs in the child before it execs (the spawn fails if the kernel refuses): nothing it
/// runs can gain privileges (sudo, pkexec, su and other setuid programs fail). The agent (unless its
/// policy allows sudo) and tile source commands start this way.
#[cfg(unix)]
pub fn no_new_privs(cmd: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    // SAFETY: prctl is async-signal-safe and touches no memory of the parent.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::names;

    #[cfg(target_os = "linux")]
    #[test]
    fn no_new_privs_reaches_the_child() {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "grep NoNewPrivs /proc/self/status"]);
        super::no_new_privs(&mut c);
        let out = c.output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains('1'), "{}", String::from_utf8_lossy(&out.stdout));
    }

    #[test]
    fn env_file_names() {
        let text = "# keys\nexport OPENAI_API_KEY='sk-1'\nANTHROPIC_API_KEY=x\n  export  VK_LOADER_DRIVERS_DISABLE=nvidia\\*\n1BAD=x\nno equals\nA-B=1\n";
        assert_eq!(names(text), vec!["OPENAI_API_KEY", "ANTHROPIC_API_KEY", "VK_LOADER_DRIVERS_DISABLE"]);
    }
}
