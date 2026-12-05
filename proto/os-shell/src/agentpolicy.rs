//! The agent settings the agent itself must not change, in a root-owned file: /etc/os/agent-policy
//! (`key=value` lines, written only by /usr/lib/os/bin/os-agent-policy through pkexec from Settings):
//!   sudo=on|off                 the agent may escalate (sudo, pkexec, setuid). Off (the default): the
//!                               agent starts with no_new_privs, so no command it runs can gain privileges.
//!   approvals=ask|session|all   how permission requests are answered (main.rs `Approvals`).
//!   agent_cmd=COMMAND           the ACP command (else the default, or a known harness from agent.json).
//! The agent runs as the user and can write every file the user owns (bash), so these settings live
//! where only root writes. A file that is not root-owned, or that others may write, counts as absent.
use std::path::Path;

pub const PATH: &str = "/etc/os/agent-policy";

/// ACP commands the shell accepts from the user-writable ~/.config/os/agent.json (older installs kept
/// the choice there): the agent could rewrite that file, so it may only pick one of the known harnesses.
pub const KNOWN_CMDS: [&str; 3] = ["opencode acp", "claude-code-acp", "codex-acp"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Policy {
    pub sudo: bool,
    pub approvals: Option<String>,
    pub agent_cmd: Option<String>,
}

pub fn parse(text: &str) -> Policy {
    let mut p = Policy::default();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        match k.trim() {
            "sudo" => p.sudo = v == "on",
            "approvals" if ["ask", "session", "all"].contains(&v) => p.approvals = Some(v.to_string()),
            "agent_cmd" if !v.is_empty() && !v.chars().any(char::is_control) => p.agent_cmd = Some(v.to_string()),
            _ => {}
        }
    }
    p
}

/// The policy in force: the file when root owns it and only root may write it, else the defaults.
pub fn load() -> Policy {
    load_from(Path::new(PATH))
}

fn load_from(path: &Path) -> Policy {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0 => {}
            Ok(_) => {
                log::warn!("{} is not a root-owned file only root writes: ignored", path.display());
                return Policy::default();
            }
            Err(_) => return Policy::default(),
        }
    }
    std::fs::read_to_string(path).map(|t| parse(&t)).unwrap_or_default()
}

/// The ACP command: the policy's, else a known harness from agent.json, else the default.
pub fn agent_cmd(policy: &Policy, from_prefs: Option<&str>) -> String {
    policy
        .agent_cmd
        .clone()
        .or_else(|| from_prefs.map(str::trim).filter(|c| KNOWN_CMDS.contains(c)).map(str::to_string))
        .unwrap_or_else(|| KNOWN_CMDS[0].to_string())
}

/// A shell command that asks for privileges: sudo, doas, pkexec, su, run0 or a setuid helper in any
/// word position (after env, a path, `bash -c`, a pipe or `$(…)`). Such a command is never allowed
/// without the user's yes, whatever the approval mode. Text matching cannot see through every
/// disguise (an encoded or assembled name); no_new_privs is the guard when sudo is off.
pub fn is_privileged(cmd: &str) -> bool {
    const WORDS: [&str; 7] = ["sudo", "doas", "pkexec", "su", "run0", "sudoedit", "systemd-run"];
    cmd.split(|c: char| c.is_whitespace() || ";&|()`$'\"{}<>=\\".contains(c))
        .filter(|w| !w.is_empty())
        .map(|w| w.rsplit('/').next().unwrap_or(w))
        .any(|w| WORDS.contains(&w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_keys_only() {
        let p = parse("# x\nsudo=on\napprovals=all\nagent_cmd=claude-code-acp\nother=1\n");
        assert_eq!(p, Policy { sudo: true, approvals: Some("all".into()), agent_cmd: Some("claude-code-acp".into()) });
        assert_eq!(parse("sudo=yes\napprovals=everything\nagent_cmd=\n"), Policy::default());
        assert_eq!(parse(""), Policy::default());
    }

    #[test]
    fn missing_or_user_owned_file_is_the_default() {
        assert_eq!(load_from(Path::new("/nonexistent/agent-policy")), Policy::default());
        let dir = std::env::temp_dir().join(format!("os-policy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("agent-policy");
        std::fs::write(&f, "sudo=on\n").unwrap();
        // The test runs as a normal user: a file it could write is never trusted.
        #[cfg(unix)]
        if unsafe { libc::geteuid() } != 0 {
            assert_eq!(load_from(&f), Policy::default());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agent_cmd_from_prefs_only_when_known() {
        let none = Policy::default();
        assert_eq!(agent_cmd(&none, None), "opencode acp");
        assert_eq!(agent_cmd(&none, Some("codex-acp")), "codex-acp");
        assert_eq!(agent_cmd(&none, Some("OPENCODE_CONFIG=/tmp/x opencode acp")), "opencode acp");
        let set = Policy { agent_cmd: Some("my-agent --acp".into()), ..Default::default() };
        assert_eq!(agent_cmd(&set, Some("codex-acp")), "my-agent --acp");
    }

    #[test]
    fn privileged_commands_in_any_disguise() {
        for c in [
            "sudo pacman -S x",
            "env sudo rm x",
            "/usr/bin/sudo -n true",
            "bash -c \"sudo id\"",
            "echo x | sudo tee /etc/x",
            "ls; doas id",
            "pkexec id",
            "su -c id",
            "run0 id",
            "x=$(sudo cat /etc/shadow)",
            "systemd-run --user sh",
            "FOO=1 sudo id",
        ] {
            assert!(is_privileged(c), "{c}");
        }
        for c in ["ls -la", "pseudo x", "git status", "echo sudoku", "grep suid file", "cat summary.txt"] {
            assert!(!is_privileged(c), "{c}");
        }
    }
}
