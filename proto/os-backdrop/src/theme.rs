//! The colour theme, as os-ui reads it (look.rs): env `OS_THEME`, then ~/.config/os/settings.json
//! `"theme"`, default paper. Paper prints the field (light sheet, ink dots); graphite and signal keep
//! the dark room. An inotify watcher (os-ui's fswatch.rs) says when settings.json changed, so a switch in
//! Settings shows without a restart and nothing wakes at rest; without inotify the file is checked every
//! few seconds (one stat). The same check notices the backdrop photo setting (photo.rs) and the
//! performance mode (`"performance": "turbo"`, os-ui perf.rs; env `OS_PERFORMANCE` wins).
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// How often the settings file's mtime is checked when there is no watcher.
const POLL: Duration = Duration::from_secs(3);

pub fn settings_path() -> Option<PathBuf> {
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

/// The theme's palette for the heartbeat (`OS_THEME`, then settings.json; paper by default).
pub fn palette() -> crate::heartbeat::Palette {
    use crate::heartbeat::Palette;
    std::env::var("OS_THEME")
        .ok()
        .and_then(|t| Palette::parse(&t))
        .or_else(|| settings().get("theme").and_then(|v| v.as_str()).and_then(Palette::parse))
        .unwrap_or(Palette::Paper)
}

/// Reduce motion is on (settings.json `"reduce_motion": true`, env `OS_MOTION=off`, or turbo), as
/// os-ui look.rs resolves it.
pub fn reduce_motion() -> bool {
    turbo()
        || std::env::var("OS_MOTION").is_ok_and(|m| m.trim().eq_ignore_ascii_case("off"))
        || settings().get("reduce_motion").and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Whether a performance value (or none) is turbo.
fn is_turbo(name: Option<&str>) -> bool {
    name.is_some_and(|n| n.trim().eq_ignore_ascii_case("turbo"))
}

/// Turbo performance mode is on: the field draws only on changes.
pub fn turbo() -> bool {
    match std::env::var("OS_PERFORMANCE") {
        Ok(p) if matches!(p.trim().to_ascii_lowercase().as_str(), "turbo" | "balanced") => is_turbo(Some(&p)),
        _ => is_turbo(settings().get("performance").and_then(|v| v.as_str())),
    }
}

/// The backdrop photo's path (`OS_BACKDROP_PHOTO`, then settings.json), if one is set.
pub fn photo() -> Option<PathBuf> {
    match std::env::var("OS_BACKDROP_PHOTO") {
        Ok(p) => crate::photo::setting(&serde_json::json!({ "backdrop_photo": p })),
        Err(_) => crate::photo::setting(&settings()),
    }
}

/// The backdrop's mode (scene/mod.rs): `OS_BACKDROP_MODE` wins over settings.json (dev previews).
pub fn scene() -> crate::scene::Setting {
    let mut v = settings();
    if let Ok(m) = std::env::var("OS_BACKDROP_MODE") {
        match v.as_object_mut() {
            Some(o) => {
                o.insert(crate::scene::MODE_KEY.into(), serde_json::json!(m));
            }
            None => v = serde_json::json!({ crate::scene::MODE_KEY: m }),
        }
    }
    crate::scene::Setting::from_settings(&v)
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
    turbo: bool,
    scene: crate::scene::Setting,
    palette: crate::heartbeat::Palette,
    reduce: bool,
    /// The watcher runs: look only when it said the file changed (`mark`), never on a timer.
    evented: bool,
    dirty: bool,
}

/// What changed in settings.json.
#[derive(Default)]
pub struct Change {
    pub paper: Option<bool>,
    /// The photo setting changed: the new path, or None for no photo.
    pub photo: Option<Option<PathBuf>>,
    pub turbo: Option<bool>,
    /// The dot mode, its motion or its inks changed.
    pub scene: Option<crate::scene::Setting>,
    /// The colour theme changed (the scenes' tones follow it).
    pub palette: Option<crate::heartbeat::Palette>,
    pub reduce: Option<bool>,
}

impl Watch {
    pub fn new(evented: bool) -> Self {
        Self {
            checked: Instant::now(),
            stamp: mtime(),
            paper: paper(),
            photo: photo(),
            turbo: turbo(),
            scene: scene(),
            palette: palette(),
            reduce: reduce_motion(),
            evented,
            dirty: false,
        }
    }

    /// The watcher saw settings.json change.
    pub fn mark(&mut self) {
        self.dirty = true;
    }

    /// How long until the next timed check (None with a watcher: it says when).
    pub fn due(&self, now: Instant) -> Option<Duration> {
        (!self.evented).then(|| (self.checked + POLL).saturating_duration_since(now))
    }

    /// The photo set at start.
    pub fn photo(&self) -> Option<PathBuf> {
        self.photo.clone()
    }

    /// The dot mode as last read.
    pub fn scene(&self) -> crate::scene::Setting {
        self.scene
    }

    /// The colour theme as last read.
    pub fn palette(&self) -> crate::heartbeat::Palette {
        self.palette
    }

    /// Reduce motion as last read (turbo included).
    pub fn reduce(&self) -> bool {
        self.reduce
    }

    /// Turbo as read at start.
    pub fn turbo(&self) -> bool {
        self.turbo
    }

    /// What changed since the last check.
    pub fn poll(&mut self, now: Instant) -> Change {
        let mut change = Change::default();
        let due = if self.evented { std::mem::take(&mut self.dirty) } else { now >= self.checked + POLL };
        if !due {
            return change;
        }
        self.checked = now;
        let stamp = mtime();
        if stamp == self.stamp {
            return change;
        }
        self.stamp = stamp;
        let (p, f, t) = (paper(), photo(), turbo());
        if t != self.turbo {
            self.turbo = t;
            change.turbo = Some(t);
        }
        if p != self.paper {
            self.paper = p;
            change.paper = Some(p);
        }
        if f != self.photo {
            self.photo = f.clone();
            change.photo = Some(f);
        }
        let (sc, pal, red) = (scene(), palette(), reduce_motion());
        if sc != self.scene {
            self.scene = sc;
            change.scene = Some(sc);
        }
        if pal != self.palette {
            self.palette = pal;
            change.palette = Some(pal);
        }
        if red != self.reduce {
            self.reduce = red;
            change.reduce = Some(red);
        }
        change
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_watched_file_is_looked_at_only_when_marked() {
        let start = Instant::now();
        let mut w = Watch::new(true);
        assert_eq!(w.due(start), None, "no timer with a watcher");
        w.stamp = None;
        w.checked = start;
        // Hours later, unmarked: nothing is read.
        assert!(w.poll(start + Duration::from_secs(7200)).paper.is_none() && w.stamp.is_none());
        w.mark();
        w.poll(start);
        assert!(!w.dirty, "a mark is used once");
        let polled = Watch::new(false);
        assert!(polled.due(polled.checked).is_some_and(|d| d == POLL));
    }

    #[test]
    fn paper_is_the_default() {
        assert!(is_paper(None));
        assert!(is_paper(Some("paper")));
        assert!(is_paper(Some("neon")));
        assert!(!is_paper(Some("Graphite")));
        assert!(!is_paper(Some("signal")));
    }

    #[test]
    fn turbo_only_when_asked() {
        assert!(!is_turbo(None));
        assert!(!is_turbo(Some("balanced")));
        assert!(!is_turbo(Some("fast")));
        assert!(is_turbo(Some(" Turbo ")));
    }
}
