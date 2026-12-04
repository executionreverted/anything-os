//! Bays: one isolated, disposable workspace per agent task.
//!
//! A bay is a copy of a repo made in an instant (a btrfs snapshot when the repo is its own subvolume, a
//! reflink copy into a new subvolume otherwise, a plain copy as the last resort), so it already holds
//! `node_modules`, `target/` and `.env`. It has its own branch `bay/<name>` and its own HEAD (an
//! independent repo, not a git worktree). Commands run in it inside a systemd user scope of the bay's
//! slice and, when bubblewrap is installed, a mount namespace. Its work goes back to the origin repo as a
//! branch or a patch for review (never merged); discarding it stops its processes and deletes it.
pub mod bay;
pub mod claude;
pub mod git;
pub mod launch;
pub mod meta;
pub mod name;
pub mod paths;
pub mod sandbox;
pub mod scope;

use serde_json::{json, Value};

/// A bay as JSON for the CLI's `--json` and the MCP tools; `state` adds the live and diff facts.
pub fn to_json(b: &bay::Bay, state: Option<&bay::State>) -> Value {
    let m = &b.meta;
    let live = state.map(|s| s.live).unwrap_or_else(|| scope::live(&m.name));
    let mut v = json!({
        "name": m.name,
        "tree": b.paths.tree.to_string_lossy(),
        "origin": m.origin,
        "branch": m.branch,
        "base": m.base,
        "created": m.created,
        "backend": m.backend.word(),
        "harness": m.harness,
        "intent": m.intent,
        "status": m.status,
        "landed": m.landed,
        "processes": live.procs,
        "frozen": live.frozen,
    });
    if let Some(s) = state {
        v["diff"] = json!(s.shortstat);
        v["commits_ahead"] = json!(s.ahead);
        v["exclusive_bytes"] = json!(s.exclusive);
        v["free_bytes"] = json!(s.free);
        v["warnings"] = json!(s.warnings);
    }
    v
}

/// One word for a bay's state: running, frozen, landed, closed or ready.
pub fn state_word(m: &meta::Meta, live: scope::Live) -> &'static str {
    if live.frozen {
        "frozen"
    } else if live.procs > 0 {
        "running"
    } else {
        match m.status {
            meta::Status::Ready => "ready",
            meta::Status::Landed => "landed",
            meta::Status::Closed => "closed",
        }
    }
}
