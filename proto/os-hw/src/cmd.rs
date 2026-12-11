//! Running a program without a shell: its stdout, or the first useful line of its error output.
use std::io::ErrorKind;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq)]
pub enum CmdErr {
    /// The program is not installed.
    Missing(String),
    /// It ran and failed: the first useful line of its output ("Error: " dropped).
    Failed(String),
}

impl std::fmt::Display for CmdErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CmdErr::Missing(p) => write!(f, "{p} is not installed"),
            CmdErr::Failed(s) => f.write_str(s),
        }
    }
}

/// Runs `prog args` with no stdin; stdout on success.
pub fn run(prog: &str, args: &[&str]) -> Result<String, CmdErr> {
    let out = Command::new(prog).args(args).stdin(Stdio::null()).output().map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            CmdErr::Missing(prog.to_string())
        } else {
            CmdErr::Failed(format!("{prog}: {e}"))
        }
    })?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return Ok(stdout);
    }
    Err(CmdErr::Failed(first_line(prog, out.status.code(), &String::from_utf8_lossy(&out.stderr), &stdout)))
}

/// The first non-empty line of stderr, else of stdout, without nmcli's "Error: "; else the exit code.
pub(crate) fn first_line(prog: &str, code: Option<i32>, stderr: &str, stdout: &str) -> String {
    match stderr.lines().chain(stdout.lines()).map(str::trim).find(|l| !l.is_empty()) {
        Some(l) => l.strip_prefix("Error: ").unwrap_or(l).to_string(),
        None => format!("{prog}: exit {}", code.unwrap_or(-1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_lines() {
        assert_eq!(first_line("nmcli", Some(10), "\nError: No network with SSID 'x' found.\n", ""), "No network with SSID 'x' found.");
        assert_eq!(first_line("hyprctl", Some(1), "", "  bad mode\n"), "bad mode");
        assert_eq!(first_line("nmcli", Some(4), "", ""), "nmcli: exit 4");
        assert_eq!(CmdErr::Missing("nmcli".into()).to_string(), "nmcli is not installed");
    }
}
