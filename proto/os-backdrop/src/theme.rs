//! The colour theme, as os-ui reads it (look.rs): env `OS_THEME`, then ~/.config/os/settings.json
//! `"theme"`, default paper. Paper prints the field (light sheet, ink dots); graphite and signal keep
//! the dark room. The file is checked every few seconds (one stat), so a switch in Settings shows
//! without a restart. The same check notices the backdrop photo setting (photo.rs).
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// How often the settings file's mtime is checked.
const POLL: Duration = Duration::from_secs(3);

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/os/settings.json"))
}

/// Whether a theme name (or none) is the light theme.
fn is_paper(name: Option<&str>) -> bool {
    !matches!(name.map(|n| n.trim().to_ascii_lowercase()).as_deref(), Some("graphite") | Some("signal"))
}

/// settings.json, or null.
fn settings() -> serde_json::Value {
    let text = settings_path().and_then(|p| std::fs::read_to_string(p).ok());
    text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The light theme is on.
pub fn paper() -> bool {
    if let Ok(t) = std::env::var("OS_THEME") {
        if matches!(t.trim().to_ascii_lowercase().as_str(), "paper" | "graphite" | "signal") {
            return is_paper(Some(&t));
        }
    }
    is_paper(settings().get("theme").and_then(|v| v.as_str()))
}

/// The backdrop photo's path (`OS_BACKDROP_PHOTO`, then settings.json), if one is set.
pub fn photo() -> Option<PathBuf> {
    match std::env::var("OS_BACKDROP_PHOTO") {
        Ok(p) => crate::photo::setting(&serde_json::json!({ "backdrop_photo": p })),
        Err(_) => crate::photo::setting(&settings()),
    }
}

fn mtime() -> Option<SystemTime> {
    std::fs::metadata(settings_path()?).and_then(|m| m.modified()).ok()
}

/// Watches settings.json for a theme change.
pub struct Watch {
    checked: Instant,
    stamp: Option<SystemTime>,
    paper: bool,
    photo: Option<PathBuf>,
}

/// What changed in settings.json.
#[derive(Default)]
pub struct Change {
    pub paper: Option<bool>,
    /// The photo setting changed: the new path, or None for no photo.
    pub photo: Option<Option<PathBuf>>,
}

impl Watch {
    pub fn new() -> Self {
        Self { checked: Instant::now(), stamp: mtime(), paper: paper(), photo: photo() }
    }

    /// How long until the next check.
    pub fn due(&self, now: Instant) -> Duration {
        (self.checked + POLL).saturating_duration_since(now)
    }

    /// The photo set at start.
    pub fn photo(&self) -> Option<PathBuf> {
        self.photo.clone()
    }

    /// What changed since the last check.
    pub fn poll(&mut self, now: Instant) -> Change {
        let mut change = Change::default();
        if now < self.checked + POLL {
            return change;
        }
        self.checked = now;
        let stamp = mtime();
        if stamp == self.stamp {
            return change;
        }
        self.stamp = stamp;
        let (p, f) = (paper(), photo());
        if p != self.paper {
            self.paper = p;
            change.paper = Some(p);
        }
        if f != self.photo {
            self.photo = f.clone();
            change.photo = Some(f);
        }
        change
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_is_the_default() {
        assert!(is_paper(None));
        assert!(is_paper(Some("paper")));
        assert!(is_paper(Some("neon")));
        assert!(!is_paper(Some("Graphite")));
        assert!(!is_paper(Some("signal")));
    }
}
