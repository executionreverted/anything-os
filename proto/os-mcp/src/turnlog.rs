//! What this server saw during the agent's current turn, so a turn can finish in a few calls: how many
//! calls it made (a soft budget, never a refusal), whether it already rendered or previewed tiles, and
//! what the desktop looked like when the agent last saw it (list_ui answers "unchanged" instead of
//! repeating itself). The turn is the shell's turn.json (provenance::turn); without one the whole session
//! counts as one turn. os-mcp runs as one process per agent session, so this lives in memory.
use crate::artifact::{all_views, pinned};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

/// Calls after which every result carries the BUDGET nudge.
const BUDGET: u32 = 6;

#[derive(Default)]
struct Turn {
    key: u64,
    calls: u32,
    rendered: bool,
    previewed: bool,
    /// The desktop's fingerprint when the agent last saw it (a render result or list_ui).
    seen: Option<u64>,
}

static TURN: Mutex<Option<Turn>> = Mutex::new(None);

fn turn_key() -> u64 {
    crate::provenance::turn().and_then(|t| t["at"].as_u64()).unwrap_or(0)
}

fn with<R>(f: impl FnOnce(&mut Turn) -> R) -> R {
    let key = turn_key();
    let mut guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let turn = guard.get_or_insert_with(Turn::default);
    if turn.key != key {
        *turn = Turn { key, ..Turn::default() };
    }
    f(turn)
}

/// Tools that leave the tiles as they are (renders remember what they showed themselves).
const READ_ONLY: &[&str] = &["list_ui", "render_ui", "render_many", "tile_kit", "tile_catalog", "tile_spec", "tile_patch", "tile_recall", "preview", "get_design_guide", "select", "history", "get_deck"];

/// Counts a tool call; returns the nudge to append to its result once the turn is over budget. Any other
/// tool may change the desktop, so list_ui answers in full after it. Memory tools (memory.rs) are
/// bookkeeping beside the turn's work: they neither count nor touch the desktop.
pub fn note_call(name: &str) -> Option<String> {
    if name.starts_with("memory_") {
        return None;
    }
    with(|t| {
        t.calls += 1;
        if !READ_ONLY.contains(&name) {
            t.seen = None;
        }
        (t.calls > BUDGET).then(|| {
            format!("BUDGET: {} tool calls this turn. The tiles are written and linted: finish now with a one-line reply.", t.calls)
        })
    })
}

/// Tool calls counted this turn so far (tile provenance records it).
pub fn calls() -> u32 {
    with(|t| t.calls)
}

/// The tiles on the desktop as the agent sees them: ids, sizes, workspaces, update times, pins.
pub fn fingerprint() -> u64 {
    let mut h = DefaultHasher::new();
    for (id, v) in all_views() {
        id.hash(&mut h);
        v["size"].to_string().hash(&mut h);
        v["workspace"].to_string().hash(&mut h);
        v["updated"].to_string().hash(&mut h);
    }
    pinned().hash(&mut h);
    h.finish()
}

/// A render result showed the desktop: remember it.
pub fn rendered() {
    let fp = fingerprint();
    with(|t| {
        t.rendered = true;
        t.seen = Some(fp);
    });
}

/// list_ui (with its workspace filter, "" for all): true when the agent already saw this very desktop
/// during the turn. Remembers what it sees now.
pub fn seen_unchanged(filter: &str) -> bool {
    let fp = fingerprint();
    let fp = if filter.is_empty() {
        fp
    } else {
        let mut h = DefaultHasher::new();
        (fp, filter).hash(&mut h);
        h.finish()
    };
    with(|t| std::mem::replace(&mut t.seen, Some(fp)) == Some(fp))
}

/// preview of tiles: (tiles were rendered this turn, a tile preview already ran this turn).
pub fn preview_state() -> (bool, bool) {
    with(|t| (t.rendered, t.previewed))
}

/// A tile preview ran this turn.
pub fn previewed() {
    with(|t| t.previewed = true);
}
