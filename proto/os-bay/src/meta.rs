//! A bay's `meta.json`: where it came from, how it was made and what happened to it. Live state
//! (processes, frozen) is never stored; it is read from the bay's cgroup.
use serde::{Deserialize, Serialize};
use std::path::Path;

/// How the working copy was made. The `*Subvol` kinds and `Snapshot` are btrfs subvolumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backend {
    /// `btrfs subvolume snapshot` of a repo that is its own subvolume: O(1).
    Snapshot,
    /// A new subvolume filled with a reflink copy (shares every extent; fast, no extra space).
    ReflinkSubvol,
    /// A new subvolume filled with a plain copy (the repo is on another filesystem).
    CopySubvol,
    /// A plain folder filled with a reflink copy (XFS and other reflink filesystems).
    Reflink,
    /// A plain folder filled with a plain copy: uses the repo's full size again.
    Copy,
}

impl Backend {
    pub fn is_subvolume(self) -> bool {
        matches!(self, Backend::Snapshot | Backend::ReflinkSubvol | Backend::CopySubvol)
    }
    /// The copy shares no data with the repo.
    pub fn is_full_copy(self) -> bool {
        matches!(self, Backend::CopySubvol | Backend::Copy)
    }
    pub fn word(self) -> &'static str {
        match self {
            Backend::Snapshot => "snapshot",
            Backend::ReflinkSubvol => "reflink-subvol",
            Backend::CopySubvol => "copy-subvol",
            Backend::Reflink => "reflink",
            Backend::Copy => "copy",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// Made and usable.
    Ready,
    /// Its work was handed back (a branch in the repo or a patch); the bay is still there.
    Landed,
    /// Its harness let go of it (a Claude Code worktree it removed while the bay had changes).
    Closed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Landed {
    /// Unix seconds.
    pub at: u64,
    /// "branch" or "patch".
    pub how: String,
    /// The branch (`bay/<name>` in the origin repo) or the patch file.
    pub target: String,
    pub commit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub version: u32,
    pub name: String,
    /// The repo's top folder.
    pub origin: String,
    /// The commit the repo was on when the bay was made.
    pub base: String,
    /// `bay/<name>`.
    pub branch: String,
    /// Unix seconds.
    pub created: u64,
    pub backend: Backend,
    /// claude, codex, opencode, os ... (what first ran in it, or what made it).
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub intent: Option<String>,
    /// The repo had uncommitted changes when the bay was made: they are in the bay and in its diff.
    #[serde(default)]
    pub base_dirty: bool,
    /// The git tree id of the working folder right after it was made (with the repo's uncommitted
    /// changes in it): "changed since made" compares against this, not against the base commit.
    #[serde(default)]
    pub start_tree: Option<String>,
    pub status: Status,
    #[serde(default)]
    pub landed: Option<Landed>,
}

pub const VERSION: u32 = 1;

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Meta {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn parse(text: &str) -> Result<Meta, String> {
        serde_json::from_str(text).map_err(|e| format!("meta.json: {e}"))
    }

    pub fn read(path: &Path) -> Result<Meta, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Meta::parse(&text)
    }

    /// Written to a temporary file next to it, then renamed over it.
    pub fn write(&self, path: &Path) -> Result<(), String> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, self.to_json() + "\n").map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn age_days(&self, now: u64) -> u64 {
        now.saturating_sub(self.created) / 86_400
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Meta {
        Meta {
            version: VERSION,
            name: "fix-login".into(),
            origin: "/home/u/code/app".into(),
            base: "0123456789abcdef0123456789abcdef01234567".into(),
            branch: "bay/fix-login".into(),
            created: 1_764_000_000,
            backend: Backend::ReflinkSubvol,
            harness: Some("claude".into()),
            intent: Some("fix the login form".into()),
            base_dirty: true,
            start_tree: Some("4b825dc642cb6eb9a060e54bf8d69288fbee4904".into()),
            status: Status::Landed,
            landed: Some(Landed { at: 1_764_000_100, how: "branch".into(), target: "bay/fix-login".into(), commit: Some("abc".into()) }),
        }
    }

    #[test]
    fn round_trip() {
        let m = sample();
        assert_eq!(Meta::parse(&m.to_json()).unwrap(), m);
        let text = m.to_json();
        assert!(text.contains("\"backend\": \"reflink-subvol\""));
        assert!(text.contains("\"status\": \"landed\""));
    }

    #[test]
    fn round_trip_on_disk() {
        let dir = std::env::temp_dir().join(format!("os-bay-meta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("meta.json");
        let m = sample();
        m.write(&p).unwrap();
        assert_eq!(Meta::read(&p).unwrap(), m);
        assert!(!dir.join("meta.json.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn optional_fields_default() {
        let text = r#"{"version":1,"name":"a","origin":"/r","base":"b","branch":"bay/a","created":5,"backend":"copy","status":"ready"}"#;
        let m = Meta::parse(text).unwrap();
        assert_eq!(m.harness, None);
        assert!(!m.base_dirty);
        assert_eq!(m.landed, None);
        assert!(Meta::parse(r#"{"name":"a"}"#).is_err());
    }

    #[test]
    fn age() {
        let mut m = sample();
        m.created = 0;
        assert_eq!(m.age_days(86_400 * 3 + 5), 3);
        assert_eq!(m.age_days(0), 0);
    }
}
