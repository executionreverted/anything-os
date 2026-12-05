//! The colour theme, as os-ui reads it (look.rs): env `OS_THEME`, then ~/.config/os/settings.json
//! `"theme"`, default paper, and the backdrop's tone over it (`"backdrop_tone"`: auto follows the
//! theme, light and dark pick a white or a black ground whatever the theme; env `OS_BACKDROP_TONE`
//! wins, for previews). The light tone prints the field (light sheet, ink dots); the dark one keeps
//! the dark room. An inotify watcher (os-ui's fswatch.rs) says when settings.json changed, so a switch in
//! Settings shows without a restart and nothing wakes at rest; without inotify the file is checked every
//! few seconds (one stat). The same check notices the backdrop photo setting (photo.rs) and the
//! performance mode (`"performance": "turbo"`, os-ui perf.rs; env `OS_PERFORMANCE` wins). A theme of the
//! user's own (os-ui theme_file.rs) draws as the built-in theme it extends, with its `[backdrop]` defaults.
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

/// settings.json, or null, with the colour theme's files applied (`with_theme`).
fn settings() -> serde_json::Value {
    let text = settings_path().and_then(|p| std::fs::read_to_string(p).ok());
    with_theme(text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(), &crate::theme_file::Dirs::system())
}

/// Every file a change to which changes what is drawn: settings.json and the files of the current theme's
/// chain (the `sources` the resolver reports, absent ones too, so a file made later is seen). Asked again
/// after each wake, so a switch of theme moves the watch with it.
pub fn watch_list() -> Vec<PathBuf> {
    watch_files(settings_path(), &crate::theme_file::Dirs::system())
}

fn watch_files(settings: Option<PathBuf>, dirs: &crate::theme_file::Dirs) -> Vec<PathBuf> {
    use crate::theme_file as tf;
    let v: serde_json::Value = settings.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let env = std::env::var("OS_THEME").ok().and_then(|t| tf::normalize_name(&t));
    let name = env.or_else(|| v.get("theme").and_then(|t| t.as_str()).and_then(tf::normalize_name));
    let mut files: Vec<PathBuf> = settings.into_iter().collect();
    if let Some(name) = name {
        for f in tf::resolve(&name, dirs).sources {
            if !files.contains(&f) {
                files.push(f);
            }
        }
    }
    files
}

/// settings.json with the colour theme resolved from its files (os-ui theme_file.rs): `"theme"` becomes
/// its family (the built-in theme it extends; the backdrop's palettes are the built-in ones), and the
/// theme's `[backdrop]` defaults fill the backdrop keys settings.json does not set. `OS_THEME` names the
/// theme first, as in os-ui.
fn with_theme(mut v: serde_json::Value, dirs: &crate::theme_file::Dirs) -> serde_json::Value {
    use crate::theme_file as tf;
    let env = std::env::var("OS_THEME").ok().and_then(|t| tf::normalize_name(&t));
    let name = env.or_else(|| v.get("theme").and_then(|t| t.as_str()).and_then(tf::normalize_name));
    let Some(name) = name else { return v };
    let r = tf::resolve(&name, dirs);
    let Some(o) = v.as_object_mut() else { return v };
    o.insert("theme".into(), serde_json::json!(r.family.key()));
    tf::fill_backdrop_defaults(o, &r);
    v
}

/// The light theme is on (the colour theme alone, before the backdrop's tone).
fn theme_paper(v: &serde_json::Value) -> bool {
    if let Ok(t) = std::env::var("OS_THEME") {
        if matches!(t.trim().to_ascii_lowercase().as_str(), "paper" | "graphite" | "signal") {
            return is_paper(Some(&t));
        }
    }
    is_paper(v.get("theme").and_then(|v| v.as_str()))
}

/// The colour theme's palette (`OS_THEME`, then settings.json; paper by default), before the tone.
fn theme_palette(v: &serde_json::Value) -> crate::heartbeat::Palette {
    use crate::heartbeat::Palette;
    let named = std::env::var("OS_THEME").ok().and_then(|t| Palette::parse(&t));
    let theme = named.or_else(|| v.get("theme").and_then(|v| v.as_str()).and_then(Palette::parse));
    // A theme name os-ui does not know reads as paper, as `theme_paper` says.
    theme.unwrap_or(if theme_paper(v) { Palette::Paper } else { Palette::Graphite })
}

/// The backdrop's tone (`OS_BACKDROP_TONE`, then settings.json; auto by default).
fn tone(v: &serde_json::Value) -> crate::scene::Tone {
    use crate::scene::Tone;
    let env = std::env::var("OS_BACKDROP_TONE").ok().and_then(|t| Tone::parse(&t));
    env.or_else(|| v.get(crate::scene::TONE_KEY).and_then(|t| t.as_str()).and_then(Tone::parse)).unwrap_or_default()
}

/// The palette the backdrop draws with: the theme's through the tone (heartbeat, scenes, print).
fn backdrop_palette(v: &serde_json::Value) -> crate::heartbeat::Palette {
    tone(v).apply(theme_palette(v))
}

/// The backdrop prints on paper: the light tone (the light theme under auto).
pub fn paper() -> bool {
    backdrop_palette(&settings()) == crate::heartbeat::Palette::Paper
}

/// The backdrop's palette for the heartbeat and the scenes (the theme through the tone).
pub fn palette() -> crate::heartbeat::Palette {
    backdrop_palette(&settings())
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
    fn the_themes_chain_is_watched_and_an_edit_wakes_the_watcher() {
        use std::sync::mpsc::channel;
        let root = std::env::temp_dir().join(format!("os-backdrop-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (shipped, user) = (root.join("shipped"), root.join("user"));
        std::fs::create_dir_all(user.join("mine")).unwrap();
        std::fs::write(user.join("mine/theme.toml"), "extends = \"graphite\"\n[backdrop]\nmotion = 10\n").unwrap();
        let settings = root.join("settings.json");
        std::fs::write(&settings, "{\"theme\":\"mine\"}").unwrap();
        let dirs = crate::theme_file::Dirs { shipped, user: Some(user.clone()) };
        let list = watch_files(Some(settings.clone()), &dirs);
        assert!(list.contains(&settings) && list.contains(&user.join("mine/theme.toml")) && list.contains(&user.join("graphite/theme.toml")), "{list:?}");
        // Armed before the change (spawn_with returns with the watches in place).
        let (tx, rx) = channel();
        let (d2, s2) = (dirs.clone(), settings.clone());
        crate::fswatch::spawn_with(move || watch_files(Some(s2.clone()), &d2), move || {
            let _ = tx.send(());
        })
        .unwrap();
        std::fs::write(user.join("mine/theme.toml"), "extends = \"graphite\"\n[backdrop]\nmotion = 90\n").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "editing the theme file wakes");
        std::fs::remove_dir_all(root).unwrap();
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
    fn auto_follows_the_theme_and_light_and_dark_hold() {
        use crate::heartbeat::Palette as P;
        use serde_json::json;
        // The env overrides would win over the file: these cases need them unset.
        if std::env::var_os("OS_THEME").is_some() || std::env::var_os("OS_BACKDROP_TONE").is_some() {
            return;
        }
        for (theme, want) in [("paper", P::Paper), ("graphite", P::Graphite), ("signal", P::Signal), ("neon", P::Paper)] {
            assert_eq!(backdrop_palette(&json!({ "theme": theme })), want, "{theme}: no tone is auto");
            assert_eq!(backdrop_palette(&json!({ "theme": theme, "backdrop_tone": "auto" })), want, "{theme} auto");
            assert_eq!(backdrop_palette(&json!({ "theme": theme, "backdrop_tone": "light" })), P::Paper, "{theme} light");
            let dark = backdrop_palette(&json!({ "theme": theme, "backdrop_tone": "dark" }));
            assert_ne!(dark, P::Paper, "{theme} dark");
            // The dark tone keeps a dark theme's own accent.
            if want != P::Paper {
                assert_eq!(dark, want);
            }
        }
        assert_eq!(backdrop_palette(&json!({ "theme": "graphite", "backdrop_tone": "sepia" })), P::Graphite, "an odd tone is auto");
        assert_eq!(backdrop_palette(&serde_json::Value::Null), P::Paper);
    }

    #[test]
    fn a_theme_of_the_users_own_draws_as_its_family_with_its_backdrop_defaults() {
        use serde_json::json;
        if std::env::var_os("OS_THEME").is_some() {
            return;
        }
        let root = std::env::temp_dir().join(format!("os-backdrop-theme-{}", std::process::id()));
        let dirs = crate::theme_file::Dirs { shipped: root.join("none"), user: Some(root.clone()) };
        std::fs::create_dir_all(root.join("night")).unwrap();
        std::fs::write(root.join("night/theme.toml"), "extends = \"signal\"\n[backdrop]\nmode = \"stars\"\nmotion = 30\ntone = \"dark\"\n").unwrap();
        let v = with_theme(json!({ "theme": "night", "backdrop_tone": "light" }), &dirs);
        assert_eq!(v["theme"], "signal");
        assert_eq!((v["backdrop_mode"].as_str(), v["backdrop_motion"].as_i64()), (Some("stars"), Some(30)));
        assert_eq!(v["backdrop_tone"], "light", "what settings.json says wins");
        assert_eq!(backdrop_palette(&with_theme(json!({ "theme": "night" }), &dirs)), crate::heartbeat::Palette::Signal);
        // The built-in themes and no theme at all are as they were.
        assert_eq!(with_theme(json!({ "theme": "graphite" }), &dirs), json!({ "theme": "graphite" }));
        assert_eq!(with_theme(serde_json::Value::Null, &dirs), serde_json::Value::Null);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn turbo_only_when_asked() {
        assert!(!is_turbo(None));
        assert!(!is_turbo(Some("balanced")));
        assert!(!is_turbo(Some("fast")));
        assert!(is_turbo(Some(" Turbo ")));
    }
}
