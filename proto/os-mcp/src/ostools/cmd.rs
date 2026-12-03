//! Running system commands with argv (never a shell string).
use std::process::{Command, Stdio};

/// Runs a command and returns its trimmed stdout; a failure returns stderr (or stdout).
pub fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).output().map_err(|_| format!("{program} is not installed on this system."))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if stderr.is_empty() { stdout } else { stderr })
    }
}

/// Starts a program without waiting for it; a thread reaps it when it exits.
pub fn spawn(program: &str, args: &[&str]) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start {program}: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Local wall-clock time of a unix timestamp ("14:05", or "Tue 09:00" when not today).
pub fn local_time(ts: u64) -> String {
    let today = run("date", &["+%F"]).unwrap_or_default();
    let day = run("date", &["-d", &format!("@{ts}"), "+%F"]).unwrap_or_default();
    let fmt = if day == today { "+%H:%M" } else { "+%a %d %b %H:%M" };
    run("date", &["-d", &format!("@{ts}"), fmt]).unwrap_or_else(|_| format!("unix {ts}"))
}
