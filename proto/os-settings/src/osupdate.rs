//! OS releases through os-update: the status is a local read (no network), CHECK asks GitHub, INSTALL
//! and ROLL BACK go through os-update's privileged helper (polkit lets the active session through for
//! signed releases only). Settings shows and clicks; it never touches system files itself.
use crate::sys::run_for;
use serde_json::Value;

const BIN: &str = "os-update";

/// `os-update status --json`.
pub fn status() -> Result<Value, String> {
    let out = run_for(BIN, &["status", "--json"], 15).map_err(|e| e.text())?;
    serde_json::from_str(&out).map_err(|e| format!("os-update: {e}"))
}

pub fn check() -> Result<(), String> {
    run_for(BIN, &["check"], 180).map(|_| ()).map_err(|e| e.text())
}

/// Downloads if needed, then installs now (restart what changed, health check, automatic rollback) or
/// stages it for the next start. The last line of os-update's report.
pub fn install(now: bool) -> Result<String, String> {
    run_for(BIN, &["apply", if now { "--now" } else { "--on-restart" }], 1800).map(|o| last_line(&o)).map_err(|e| e.text())
}

pub fn rollback() -> Result<String, String> {
    run_for(BIN, &["rollback"], 300).map(|o| last_line(&o)).map_err(|e| e.text())
}

/// `channel=beta`, `auto_check=0`, `install=now`.
pub fn set(kv: &str) -> Result<(), String> {
    run_for(BIN, &["set", kv], 10).map(|_| ()).map_err(|e| e.text())
}

fn last_line(s: &str) -> String {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn last_line() {
        assert_eq!(super::last_line("a\nb\n\n"), "b");
        assert_eq!(super::last_line(""), "");
    }
}
