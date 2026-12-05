//! The notes vault on the desktop (os-notes; the second brain Obsidian also opens). The vault tiles read
//! the `{"notes": "recent" | "daily" | "graph"}` source (datasrc.rs), and they write the Markdown files
//! themselves, so Obsidian sees every change:
//! - a daily note tile's page is its state's `note`, kept in step with today's Daily/YYYY-MM-DD.md
//!   ([`step`]): the file's text comes in while the tile still shows what was read last, and the tile's
//!   text goes out (a ticked box, an added line, the editor's autosave) only while the file still holds
//!   what was read last, so a change made meanwhile in Obsidian is never overwritten;
//! - `{"note": path}` (ops.rs) and a `[[wikilink]]` in a tile open the note view (os-note).
use serde_json::Value;
use std::collections::HashMap;

/// What the tile and the file last agreed on.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Synced {
    pub rel: String,
    pub text: String,
}

/// What a daily note tile must do now.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Nothing,
    /// Show the file's text (the first read, a new day, or a change made in another app).
    Show { rel: String, text: String },
    /// Write the tile's text to the file, which must still read `expected`.
    Write { rel: String, expected: String, text: String },
}

/// One daily tile's step: `file` is the source's data (`rel`, `text`), `note` the tile's state.note,
/// `last` what the two last agreed on, `editing` whether the user is typing in it now.
pub(crate) fn step(file: &Value, note: Option<&str>, last: Option<&Synced>, editing: bool) -> Step {
    let (Some(rel), Some(disk)) = (file["rel"].as_str(), file["text"].as_str()) else { return Step::Nothing };
    let show = || Step::Show { rel: rel.to_string(), text: disk.to_string() };
    let Some(last) = last.filter(|l| l.rel == rel) else { return show() };
    let note = note.unwrap_or("");
    if disk != last.text {
        // Changed elsewhere: shown once the user is not typing in the tile. When both changed at
        // once, the file (the other app's save) wins.
        return if editing { Step::Nothing } else { show() };
    }
    if note != last.text {
        return Step::Write { rel: rel.to_string(), expected: last.text.clone(), text: note.to_string() };
    }
    Step::Nothing
}

/// The daily note tiles' sync state, by tile.
#[derive(Default)]
pub(crate) struct Mirror {
    pub synced: HashMap<String, Synced>,
}

/// Starts the note view on a vault note (vault-relative) or a `[[wikilink]]` target.
pub(crate) fn open(target: &str) {
    crate::apps::spawn(&format!("os-note {}", crate::launcher::quote(target)));
}

impl crate::Shell {
    /// Keeps the daily note tiles and their files in step (after the sources' tick). True when a tile
    /// changed.
    pub(crate) fn vault_tick(&mut self) -> bool {
        let ids: Vec<String> = self.canvas.views.iter().filter(|(_, v)| v.source.as_ref().is_some_and(|s| s["notes"] == "daily")).map(|(id, _)| id.clone()).collect();
        self.vault.synced.retain(|id, _| ids.contains(id));
        let mut changed = false;
        for id in ids {
            let Some(data) = self.source_data(&id).cloned() else { continue };
            let editing = self.canvas.drafts.contains(&format!("{id}#note"));
            let note = self.canvas.views.get(&id).and_then(|v| v.state["note"].as_str().map(str::to_string));
            match step(&data, note.as_deref(), self.vault.synced.get(&id), editing) {
                Step::Nothing => {}
                Step::Show { rel, text } => {
                    let Some(view) = self.canvas.views.get_mut(&id) else { continue };
                    if !view.state.is_object() {
                        view.state = Value::Object(Default::default());
                    }
                    if view.state["note"].as_str() != Some(text.as_str()) {
                        view.state["note"] = Value::String(text.clone());
                        self.canvas.save_state(&id);
                        self.tileapps.resync.insert(id.clone());
                        changed = true;
                    }
                    self.vault.synced.insert(id, Synced { rel, text });
                }
                Step::Write { rel, expected, text } => match os_notes::Vault::open().replace(&rel, &expected, &text) {
                    Ok(()) => {
                        log::info!("[vault] {id} wrote {rel}");
                        self.vault.synced.insert(id.clone(), Synced { rel, text });
                        self.sources.refresh_now(&id);
                    }
                    Err(why) => {
                        // The file moved on meanwhile: read it again; the next tick shows it.
                        log::warn!("[vault] {id} {rel}: {why}");
                        self.vault.synced.remove(&id);
                        self.sources.refresh_now(&id);
                    }
                },
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn synced(rel: &str, text: &str) -> Synced {
        Synced { rel: rel.into(), text: text.into() }
    }

    #[test]
    fn the_first_read_and_a_new_day_show_the_file() {
        let file = json!({ "rel": "Daily/2026-12-05.md", "text": "- [ ] a\n" });
        assert_eq!(step(&file, Some(""), None, false), Step::Show { rel: "Daily/2026-12-05.md".into(), text: "- [ ] a\n".into() });
        assert!(matches!(step(&file, Some("old day"), Some(&synced("Daily/2026-12-04.md", "old day")), false), Step::Show { .. }));
        assert_eq!(step(&json!({ "missing": true }), Some("x"), None, false), Step::Nothing);
    }

    #[test]
    fn the_tiles_change_is_written_while_the_file_is_as_read() {
        let file = json!({ "rel": "Daily/d.md", "text": "- [ ] a\n" });
        let last = synced("Daily/d.md", "- [ ] a\n");
        assert_eq!(step(&file, Some("- [ ] a\n"), Some(&last), false), Step::Nothing);
        assert_eq!(
            step(&file, Some("- [x] a\n"), Some(&last), false),
            Step::Write { rel: "Daily/d.md".into(), expected: "- [ ] a\n".into(), text: "- [x] a\n".into() }
        );
    }

    #[test]
    fn a_change_made_elsewhere_is_shown_once_the_user_stops_typing() {
        let file = json!({ "rel": "Daily/d.md", "text": "from obsidian\n" });
        let last = synced("Daily/d.md", "before\n");
        assert!(matches!(step(&file, Some("before\n"), Some(&last), false), Step::Show { .. }));
        assert_eq!(step(&file, Some("before\n"), Some(&last), true), Step::Nothing, "not while the user types");
        assert!(matches!(step(&file, Some("typed in the tile\n"), Some(&last), false), Step::Show { .. }), "the other app's save wins a race");
    }
}
