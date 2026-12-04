//! Ephemeral tiles: a tile stays while someone uses it or the agent keeps it up to date; the user pins
//! the ones that stay regardless. ~/artifacts/.keep.json {"pinned": [id], "used": {id: unix secs}}
//! (os-mcp reads `pinned` for list_ui). Opening, clicking, referring a tile or acting through it is use.
//! `"autoplay": {id: bool}` keeps what the user chose in a running tile's menu (play.rs).
//!
//! The desktop cleanup (settings.json "desktop_cleanup": off | daily | weekly | custom, with
//! "desktop_cleanup_days" for custom; default weekly) runs hourly: unpinned global tiles neither updated
//! nor used for that long fade out to the attic, and a notice offers Undo. Workspace tiles belong to
//! their workspace and decks are documents: both stay.
use crate::workspaces::NoticeKind;
use crate::Shell;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A use within this long of the recorded one is not written again.
const USE_GRAIN: u64 = 60;
/// How often the cleanup looks for stale tiles, and how long after the shell starts it first looks (the
/// desktop is seen before anything fades).
const EVERY: Duration = Duration::from_secs(3600);
const FIRST: Duration = Duration::from_secs(30);
/// Tiles named in one notice.
const NAMED: usize = 3;

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub struct Keep {
    path: PathBuf,
    pub pinned: BTreeSet<String>,
    used: BTreeMap<String, u64>,
    /// Autoplay the user set per tile (else the tile's own default; play.rs).
    autoplay: BTreeMap<String, bool>,
    /// The last cleanup pass (None: not yet in this session).
    checked: Option<Instant>,
}

impl Keep {
    pub fn load(dir: &std::path::Path) -> Self {
        let path = dir.join(".keep.json");
        let v: Value = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let pinned = v["pinned"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
        let used = v["used"].as_object().into_iter().flatten().filter_map(|(k, t)| Some((k.clone(), t.as_u64()?))).collect();
        let autoplay = v["autoplay"].as_object().into_iter().flatten().filter_map(|(k, on)| Some((k.clone(), on.as_bool()?))).collect();
        Self { path, pinned, used, autoplay, checked: None }
    }

    fn save(&self) {
        let v = json!({ "pinned": self.pinned, "used": self.used, "autoplay": self.autoplay });
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, v.to_string()).and_then(|_| std::fs::rename(&tmp, &self.path)).is_err() {
            log::warn!("[keep] could not write {}", self.path.display());
        }
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pinned.contains(id)
    }

    pub fn toggle_pin(&mut self, id: &str) {
        if !self.pinned.remove(id) {
            self.pinned.insert(id.to_string());
        }
        self.used.insert(id.to_string(), now_secs());
        self.save();
    }

    /// Autoplay as the user set it for the tile (None: never set, the tile's default holds).
    pub fn autoplay(&self, id: &str) -> Option<bool> {
        self.autoplay.get(id).copied()
    }

    pub fn set_autoplay(&mut self, id: &str, on: bool) {
        self.autoplay.insert(id.to_string(), on);
        self.save();
    }

    /// The user used the tile now.
    pub fn touch(&mut self, id: &str) {
        let now = now_secs();
        if self.used.get(id).map_or(true, |t| now.saturating_sub(*t) >= USE_GRAIN) {
            self.used.insert(id.to_string(), now);
            self.save();
        }
    }

    /// When the tile was last used, if ever.
    pub fn used(&self, id: &str) -> Option<u64> {
        self.used.get(id).copied()
    }

    /// Drops what is kept for tiles that are gone.
    fn forget_missing(&mut self, exists: impl Fn(&str) -> bool) -> bool {
        let before = (self.pinned.len(), self.used.len(), self.autoplay.len());
        self.pinned.retain(|id| exists(id));
        self.used.retain(|id, _| exists(id));
        self.autoplay.retain(|id, _| exists(id));
        before != (self.pinned.len(), self.used.len(), self.autoplay.len())
    }
}

/// How many idle days send a tile to the attic (None: cleanup is off).
pub fn idle_days(settings: &Value) -> Option<u64> {
    match settings["desktop_cleanup"].as_str().unwrap_or("weekly") {
        "off" => None,
        "daily" => Some(1),
        "custom" => Some(settings["desktop_cleanup_days"].as_u64().unwrap_or(14).clamp(1, 365)),
        _ => Some(7),
    }
}

pub fn settings() -> Value {
    std::fs::read_to_string(crate::home_dir().join(".config/os/settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// A tile that may go: (id, last update by the agent in unix secs, last use).
pub struct Candidate {
    pub id: String,
    pub updated: u64,
    pub used: Option<u64>,
}

/// The candidates idle for more than `days` at `now`. A tile never seen used counts from its update.
pub fn stale(candidates: &[Candidate], days: u64, now: u64) -> Vec<String> {
    candidates.iter().filter(|c| now.saturating_sub(c.updated.max(c.used.unwrap_or(0))) > days * 86_400).map(|c| c.id.clone()).collect()
}

impl Shell {
    /// When the next cleanup pass is due (a deadline of the state loop).
    pub(crate) fn cleanup_wake(&self) -> Option<Instant> {
        Some(self.canvas.keep.checked.map_or(self.start + FIRST, |t| t + EVERY))
    }

    /// Hourly: moves stale unpinned tiles to the attic and offers Undo. True when tiles went.
    pub(crate) fn tick_cleanup(&mut self) -> bool {
        if self.start.elapsed() < FIRST || self.canvas.keep.checked.is_some_and(|t| t.elapsed() < EVERY) {
            return false;
        }
        self.canvas.keep.checked = Some(Instant::now());
        let views = &self.canvas.views;
        if self.canvas.keep.forget_missing(|id| views.contains_key(id)) {
            self.canvas.keep.save();
        }
        let Some(days) = idle_days(&settings()) else { return false };
        let open = self.desk.expanded.as_ref().map(|e| e.id.clone());
        // A tile the cleanup sees for the first time (it predates the record) counts as used now.
        let unseen: Vec<String> = self.canvas.views.keys().filter(|id| self.canvas.keep.used(id).is_none()).cloned().collect();
        for id in unseen {
            self.canvas.keep.touch(&id);
        }
        let candidates: Vec<Candidate> = self
            .canvas
            .views
            .iter()
            .filter(|(id, v)| v.workspace.is_none() && !v.deck && !self.canvas.keep.is_pinned(id))
            .filter(|(id, _)| open.as_deref() != Some(id.as_str()) && !self.refs.contains(id))
            .map(|(id, v)| Candidate { id: id.clone(), updated: v.updated, used: self.canvas.keep.used(id) })
            .collect();
        let gone = stale(&candidates, days, now_secs());
        if gone.is_empty() {
            return false;
        }
        let mut titles = Vec::new();
        let mut entries = Vec::new();
        for id in &gone {
            let title = self.canvas.views.get(id).map(|v| v.title.clone()).unwrap_or_else(|| id.clone());
            if let Some(entry) = self.canvas.retire(id, &format!("not used or updated for {days} days (desktop cleanup)")) {
                titles.push(title);
                entries.push((id.clone(), entry));
            }
        }
        log::info!("[keep] cleanup: {} tiles to the attic", entries.len());
        if entries.is_empty() {
            return false;
        }
        let mut named = titles.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", ");
        if titles.len() > NAMED {
            named.push_str(&crate::i18n::tf("cleanup_more", titles.len() - NAMED));
        }
        self.ws.notify(NoticeKind::Cleaned { titles: named, entries }, None, None);
        true
    }

    /// Undo of a cleanup notice: the tiles come back from the attic (off the UI thread) and count as used.
    pub(crate) fn undo_cleanup(&mut self, notice: u64, entries: Vec<(String, PathBuf)>) {
        for (id, _) in &entries {
            self.canvas.keep.touch(id);
        }
        self.notice_action(notice, move || {
            let failed: Vec<String> = entries.iter().filter_map(|(id, entry)| crate::attic::restore(entry).err().map(|e| format!("{id}: {e}"))).collect();
            if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequency_from_settings() {
        assert_eq!(idle_days(&Value::Null), Some(7));
        assert_eq!(idle_days(&json!({ "desktop_cleanup": "off" })), None);
        assert_eq!(idle_days(&json!({ "desktop_cleanup": "daily" })), Some(1));
        assert_eq!(idle_days(&json!({ "desktop_cleanup": "custom", "desktop_cleanup_days": 3 })), Some(3));
        assert_eq!(idle_days(&json!({ "desktop_cleanup": "custom" })), Some(14));
    }

    #[test]
    fn stale_counts_the_later_of_update_and_use() {
        let day = 86_400;
        let now = 100 * day;
        let c = |id: &str, updated: u64, used: Option<u64>| Candidate { id: id.into(), updated, used };
        let tiles = [c("old", now - 9 * day, None), c("used", now - 30 * day, Some(now - day)), c("fresh", now - 2 * day, None)];
        assert_eq!(stale(&tiles, 7, now), vec!["old".to_string()]);
        assert_eq!(stale(&tiles, 1, now), vec!["old".to_string(), "fresh".to_string()]);
    }

    #[test]
    fn pins_and_uses_are_kept() {
        let dir = std::env::temp_dir().join(format!("keep-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut k = Keep::load(&dir);
        k.toggle_pin("notes");
        k.touch("weather");
        let k2 = Keep::load(&dir);
        assert!(k2.is_pinned("notes") && k2.used("weather").is_some());
        let mut k3 = Keep::load(&dir);
        k3.toggle_pin("notes");
        assert!(!Keep::load(&dir).is_pinned("notes"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn autoplay_is_kept_per_tile() {
        let dir = std::env::temp_dir().join(format!("keep-autoplay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut k = Keep::load(&dir);
        assert_eq!(k.autoplay("life"), None, "never set: the tile's default holds");
        k.set_autoplay("life", false);
        k.set_autoplay("snake", true);
        let k2 = Keep::load(&dir);
        assert_eq!((k2.autoplay("life"), k2.autoplay("snake")), (Some(false), Some(true)));
        // A tile that is gone takes its choice with it.
        let mut k3 = Keep::load(&dir);
        assert!(k3.forget_missing(|id| id == "life"));
        assert_eq!((k3.autoplay("life"), k3.autoplay("snake")), (Some(false), None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
