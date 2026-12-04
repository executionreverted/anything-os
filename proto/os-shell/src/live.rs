//! Live generation (docs/tasks/ai-surface.md 5): a tile grows from skeleton to content while the agent
//! writes it.
//!
//! 1. A render_ui (or tile_kit) tool call for a new tile puts a ghost where the layout will place it (desktop.rs).
//! 2. The call's arguments (ACP `rawInput`) give the ghost the tile's size, title and spec; os-mcp's
//!    draft (`<artifacts>/.building/<id>.json`, os-mcp draft.rs) gives a recipe tile its layout as soon
//!    as the arguments parse, while os-mcp still probes the source and checks the tile. The ghost draws
//!    that layout as a skeleton (os-genui `Stage::Skeleton`).
//! 3. When view.json arrives the ghost becomes the tile where it stands and the content resolves over
//!    the skeleton (`Stage::Resolve`, deskmotion.rs `adopt`) instead of printing in. A tile with a
//!    source keeps its skeleton until the source's first data is in (at most `AWAIT_DATA`), so it
//!    resolves into real values, not empty bindings.
//! 4. A refused tile (the draft says why, or the call fails) dissolves its ghost, with the reason in a
//!    quiet caption.
use crate::desktop::{Building, GHOST};
use crate::{i18n, Shell};
use serde_json::Value;
use std::time::{Duration, Instant, SystemTime};

/// Drafts older than this are left over from a call that never ended (os-mcp died): removed.
const DRAFT_STALE: Duration = Duration::from_secs(600);
/// The longest refusal reason a caption shows.
const REASON_MAX: usize = 90;
/// The longest a built tile's skeleton waits for its source's first data.
const AWAIT_DATA: Duration = Duration::from_secs(4);

/// The first line of a failed call's content (ACP `content[].content.text`).
fn failure(u: &Value) -> Option<String> {
    u["content"].as_array()?.iter().find_map(|c| c.pointer("/content/text").and_then(Value::as_str)).map(first_line)
}

/// The reason a caption shows: the first line that says something, up to its first sentence and at most
/// `REASON_MAX` characters (a refusal may go on to list every allowed value).
fn first_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.ends_with(':')).unwrap_or(text.trim());
    let sentence = line.split(". ").next().unwrap_or(line);
    match sentence.char_indices().nth(REASON_MAX) {
        Some((i, _)) => format!("{}…", sentence[..i].trim_end()),
        None => sentence.to_string(),
    }
}

impl Building {
    pub fn new(call: Option<&str>) -> Self {
        Building { since: Instant::now(), size: (2, 1), call: call.map(String::from), id: None, title: None, spec: None, drafted: None }
    }

    /// Takes what a call's arguments or a draft say about the tile.
    fn take(&mut self, v: &Value) {
        if let Some(id) = v["id"].as_str() {
            self.id = Some(id.to_string());
        }
        if let Some(t) = v["title"].as_str() {
            self.title = Some(t.to_string());
        }
        if let Some(s) = v["size"].as_str() {
            self.size = crate::canvas::parse_size(s);
        }
        if let Some(spec) = v.get("spec").filter(|s| s.is_object()) {
            self.spec = Some(spec.clone());
        }
    }
}

impl Shell {
    /// A tool_call or tool_call_update: render_ui of a new tile starts a ghost, its arguments name it,
    /// a failed call dissolves it.
    pub(crate) fn note_build(&mut self, kind: &str, u: &Value) {
        let call = u["toolCallId"].as_str();
        let input = u.get("rawInput").filter(|v| v.is_object());
        let existing = input.and_then(|i| i["id"].as_str()).is_some_and(|id| self.canvas.views.contains_key(id));
        if kind == "tool_call" && u["title"].as_str().is_some_and(|t| ["render_ui", "tile_kit"].iter().any(|n| t.to_lowercase().contains(n))) {
            // Rebuilding a tile that exists needs no ghost (the tile's edge light shows it, presence.rs).
            self.desk.building = (!existing).then(|| Building::new(call));
        }
        let Some(b) = self.desk.building.as_mut() else { return };
        if call.is_some() && b.call.is_some() && b.call.as_deref() != call {
            return; // another tool's update
        }
        if existing {
            self.end_building();
            return;
        }
        if let Some(input) = input {
            b.take(input);
        }
        if u["status"].as_str() == Some("failed") {
            let reason = failure(u).unwrap_or_default();
            self.build_failed(&reason);
        }
    }

    fn build_failed(&mut self, reason: &str) {
        log::info!("[live] tile not placed: {reason}");
        self.end_building();
        self.show_caption(i18n::t("tile_not_placed"), reason, false, 4.0);
    }

    /// Every tick: a built tile's skeleton starts resolving once its data is in; os-mcp's draft is read
    /// while a tile is being built. True when something visible changed.
    pub(crate) fn tick_live(&mut self) -> bool {
        let mut changed = false;
        if let Some((id, since)) = self.desk.awaiting.clone() {
            let (error, _) = self.source_health(&id);
            if self.source_data(&id).is_some() || error || since.elapsed() >= AWAIT_DATA || !self.canvas.views.contains_key(&id) {
                self.desk.awaiting = None;
                self.desk.motion.resolve(&id);
                changed = true;
            }
        }
        changed | self.poll_draft()
    }

    /// When a built tile stops waiting for its data and resolves anyway (a deadline of the state loop).
    pub(crate) fn live_wake(&self) -> Option<Instant> {
        self.desk.awaiting.as_ref().map(|(_, since)| *since + AWAIT_DATA)
    }

    /// Reads os-mcp's draft while a tile is being built (one small folder). True when the ghost changed.
    fn poll_draft(&mut self) -> bool {
        let Some(b) = self.desk.building.as_ref() else { return false };
        let dir = self.canvas.drafts_dir();
        let Ok(entries) = std::fs::read_dir(&dir) else { return false };
        let since = SystemTime::now() - b.since.elapsed() - Duration::from_secs(2);
        let mut newest: Option<(SystemTime, std::path::PathBuf)> = None;
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Ok(modified) = e.metadata().and_then(|m| m.modified()) else { continue };
            if modified.elapsed().is_ok_and(|age| age > DRAFT_STALE) {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            let named = b.id.as_deref().map_or(true, |id| path.file_stem().and_then(|s| s.to_str()) == Some(id));
            if modified >= since && named && newest.as_ref().map_or(true, |(t, _)| modified > *t) {
                newest = Some((modified, path));
            }
        }
        let Some((modified, path)) = newest else {
            // The draft is gone: the tile was placed and its view.json is about to be scanned.
            if b.drafted.is_some() {
                self.canvas.scan_soon();
            }
            return false;
        };
        if b.drafted == Some(modified) {
            return false;
        }
        let Some(draft) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return false };
        if let Some(why) = draft["failed"].as_str() {
            let _ = std::fs::remove_file(&path);
            let reason = first_line(why);
            self.build_failed(&reason);
            return true;
        }
        let Some(b) = self.desk.building.as_mut() else { return false };
        b.drafted = Some(modified);
        b.take(&draft);
        true
    }

    /// A new tile arrived. When it is the one being built, the ghost becomes it in place and its content
    /// resolves over the skeleton; true then (the tile does not print in).
    pub(crate) fn adopt_build(&mut self, id: &str) -> bool {
        let Some(b) = self.desk.building.as_ref() else { return false };
        if b.id.as_deref().is_some_and(|built| built != id) {
            return false;
        }
        self.desk.building = None;
        let hold = self.canvas.views.get(id).is_some_and(|v| v.source.is_some()) && self.source_data(id).is_none();
        let adopted = self.desk.motion.adopt(GHOST, id, hold);
        if adopted && hold {
            self.desk.awaiting = Some((id.to_string(), Instant::now()));
        }
        adopted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_failed_call_says_why_in_one_line() {
        let u = json!({ "status": "failed", "content": [{ "type": "content", "content": { "type": "text", "text": "Invalid tile, fix it and try again:\nspec.0: unknown type Foo\nspec.1: x" } }] });
        assert_eq!(failure(&u).as_deref(), Some("spec.0: unknown type Foo"));
        assert_eq!(failure(&json!({ "status": "failed" })), None);
        assert_eq!(first_line("spec.children[0]: unknown type \"Wobble\". Allowed: Actions, Agenda"), "spec.children[0]: unknown type \"Wobble\"");
        assert_eq!(first_line(&"x".repeat(200)).chars().count(), REASON_MAX + 1);
    }

    #[test]
    fn the_ghost_takes_what_the_arguments_say() {
        let mut b = Building::new(Some("t1"));
        b.take(&json!({ "id": "weather", "title": "Ankara", "size": "3x2" }));
        assert_eq!((b.id.as_deref(), b.title.as_deref(), b.size, b.spec.is_none()), (Some("weather"), Some("Ankara"), (3, 2), true));
        b.take(&json!({ "spec": { "type": "Metric" } }));
        assert_eq!(b.spec, Some(json!({ "type": "Metric" })));
    }
}
