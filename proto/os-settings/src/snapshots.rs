//! System snapshots (snapper, config "root", /etc/snapper/configs/root): pacman takes one before and
//! one after every package change (snap-pac), the newest ten are kept. Administrators may list them
//! (ALLOW_GROUPS=wheel) and read their files (SYNC_ACL), so restoring a file is copying it back out of
//! /.snapshots/N/snapshot. Rolling the whole system back is left to the agent (advanced).
use crate::sys::{run_for, CmdErr};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub number: u64,
    /// "pre", "post" or "single".
    pub kind: String,
    /// "YYYY-MM-DD HH:MM:SS".
    pub date: String,
    /// snap-pac writes the pacman command line here.
    pub description: String,
}

/// Newest first, without snapshot 0 ("current", the live system).
pub fn list() -> Result<Vec<Snapshot>, CmdErr> {
    let out = run_for("snapper", &["--jsonout", "-c", "root", "list", "--disable-used-space"], 15)?;
    parse(&out).map_err(CmdErr::Failed)
}

pub fn parse(json: &str) -> Result<Vec<Snapshot>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("snapper: {e}"))?;
    let mut out: Vec<Snapshot> = v["root"]
        .as_array()
        .ok_or("snapper: no root config")?
        .iter()
        .filter_map(|s| {
            let number = s["number"].as_u64().filter(|n| *n > 0)?;
            let text = |k: &str| s[k].as_str().unwrap_or("").to_string();
            Some(Snapshot { number, kind: text("type"), date: text("date"), description: text("description") })
        })
        .collect();
    out.sort_by(|a, b| b.number.cmp(&a.number));
    Ok(out)
}

/// The snapshot's read-only copy of /.
pub fn dir(number: u64) -> PathBuf {
    PathBuf::from(format!("/.snapshots/{number}/snapshot"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_snapper_json() {
        let j = r#"{"root":[{"number":0,"type":"single","date":"","description":"current"},
            {"number":1,"type":"single","date":"2026-12-03 19:36:11","description":"baseline"},
            {"number":2,"type":"pre","pre-number":null,"date":"2026-12-03 20:00:00","description":"pacman -S btop"}]}"#;
        let l = parse(j).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0], Snapshot { number: 2, kind: "pre".into(), date: "2026-12-03 20:00:00".into(), description: "pacman -S btop".into() });
        assert!(parse("{}").is_err());
    }
}
