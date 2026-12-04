//! Claude Code adapter: its `WorktreeCreate` and `WorktreeRemove` hooks (command hooks), so `claude
//! --worktree`, `EnterWorktree` and `isolation: "worktree"` subagents get a bay instead of a git worktree.
//!
//! Contract (Claude Code hooks reference, checked 2026-12): the hook gets JSON on stdin with the common
//! fields (`session_id`, `transcript_path`, `cwd`, `hook_event_name`) plus `name` (a slug such as
//! `bold-oak-a3f2`) for WorktreeCreate and `worktree_path` for WorktreeRemove. WorktreeCreate prints the
//! absolute path of the new working folder as the last line of stdout (everything else goes to stderr);
//! a non-zero exit fails the creation. WorktreeRemove: exit 0 means done; Claude Code does not delete the
//! folder itself. Neither event has a matcher.
//!
//! The session Claude Code runs in such a bay is not inside the bay's sandbox or scope (Claude Code runs
//! it in its own process); the bay still gives the snapshot, the separate HEAD and the one-step discard.
use crate::bay::{self, CreateOpts};
use crate::meta::Status;
use serde_json::Value;
use std::io::Read;
use std::path::PathBuf;

fn input() -> Result<Value, String> {
    let mut s = String::new();
    std::io::stdin().take(1 << 20).read_to_string(&mut s).map_err(|e| format!("stdin: {e}"))?;
    serde_json::from_str(&s).map_err(|e| format!("hook input is not JSON: {e}"))
}

/// The bay name for Claude's worktree name: its slug, made unique.
pub fn bay_name(worktree_name: &str) -> String {
    crate::name::unique(&format!("cc-{worktree_name}"), bay::exists)
}

/// WorktreeCreate: makes a bay of the session's repo and returns its tree.
pub fn worktree_create() -> Result<String, String> {
    let v = input()?;
    let cwd = v["cwd"].as_str().filter(|s| !s.is_empty()).ok_or("hook input has no cwd")?;
    let wt = v["name"].as_str().unwrap_or("");
    let created = bay::create(CreateOpts { repo: PathBuf::from(cwd), name: Some(bay_name(wt)), harness: Some("claude".into()), intent: None })?;
    for w in &created.warnings {
        eprintln!("os-bay: {w}");
    }
    Ok(created.tree.to_string_lossy().into_owned())
}

/// WorktreeRemove: a bay with no changes is discarded; one with changes is kept (marked closed) for the
/// user to land or discard from the bays list. A path that is not a bay is refused.
pub fn worktree_remove() -> Result<String, String> {
    let v = input()?;
    let path = v["worktree_path"].as_str().filter(|s| !s.is_empty()).ok_or("hook input has no worktree_path")?;
    let mut b = bay::find_by_path(std::path::Path::new(path)).ok_or_else(|| format!("{path} is not a bay; not removing it"))?;
    if b.paths.tree.canonicalize().ok() != PathBuf::from(path).canonicalize().ok() {
        return Err(format!("{path} is inside bay {} but is not its tree; not removing it", b.meta.name));
    }
    let changed = bay::changed_since_made(&b)?;
    let running = crate::scope::live(&b.meta.name).procs > 0;
    if changed || running {
        b.meta.status = Status::Closed;
        b.meta.write(&b.paths.meta)?;
        return Ok(format!("kept bay {} ({}); land or discard it with os-bay", b.meta.name, if changed { "it has changes" } else { "processes still run in it" }));
    }
    bay::discard(&b.meta.name)?;
    Ok(format!("discarded bay {} (no changes)", b.meta.name))
}

/// The settings snippet that wires the hooks (shown by `os-bay hook claude-settings`; never written
/// into the user's ~/.claude by os-bay).
pub fn settings_snippet() -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "hooks": {
            "WorktreeCreate": [{ "hooks": [{ "type": "command", "command": "os-bay hook claude-create" }] }],
            "WorktreeRemove": [{ "hooks": [{ "type": "command", "command": "os-bay hook claude-remove" }] }]
        }
    }))
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_claude_are_valid_bay_names() {
        for wt in ["bold-oak-a3f2", "Feature_Auth", "", "../../etc", &"z".repeat(200)] {
            let n = bay_name(wt);
            assert!(crate::name::validate(&n).is_ok(), "{wt:?} -> {n:?}");
            assert!(n.starts_with("cc"));
        }
    }

    #[test]
    fn snippet_wires_both_events() {
        let v: Value = serde_json::from_str(&settings_snippet()).unwrap();
        assert_eq!(v["hooks"]["WorktreeCreate"][0]["hooks"][0]["command"], "os-bay hook claude-create");
        assert_eq!(v["hooks"]["WorktreeRemove"][0]["hooks"][0]["command"], "os-bay hook claude-remove");
    }
}
