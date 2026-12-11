//! The look decision: one tier (Full or Lean) that every surface reads, plus reduce-motion, the
//! backdrop's state and the theme's window opacity.
//!
//! Resolution order for the tier:
//! 1. env `OS_LOOK=full|lean`
//! 2. `~/.config/os/settings.json` `"look": "auto"|"full"|"lean"`
//! 3. `$XDG_RUNTIME_DIR/os/gfx-tier` written by os-backdrop's adapter probe: `gpu` → Full,
//!    `cpu`/`still` → Lean (authoritative once it exists)
//! 4. first-boot guess: any `/dev/dri/renderD128..=135` → Full, otherwise Lean
//!
//! Reduce motion comes from settings.json `"reduce_motion": true` or env `OS_MOTION=off`.
//! Turbo (perf.rs: settings.json `"performance": "turbo"`, or env `OS_PERFORMANCE=turbo`) forces the Lean
//! tier and reduce motion on top of those (env `OS_LOOK` still wins for the tier).
//! The colour theme comes from env `OS_THEME`, then settings.json `"theme"` (default paper): the name of
//! a theme folder (theme_file.rs: shipped in /usr/share/os/themes, the user's in ~/.config/os/themes).
//! Resolving it installs its colours for style.rs's `tokens()`; `theme()` is its family (the built-in
//! it extends). style.rs reads both on every colour call, so a window follows a change, or an edit of a
//! theme file, at its next frame (`watch` makes that frame happen in apps that are otherwise idle).
//! Window opacity is the theme key `window_opacity` (percent): `/etc/os/theme/theme.toml`, overridden by
//! `~/.config/os/theme.toml` (written by `os-theme set`); it scales every surface material (style.rs).
//! Panel opacity is settings.json `"panel_opacity"` (0.5 to 1.0, default 1.0, Settings › Appearance): it
//! thins the fills of the shell's panels only (style.rs `translucent`), never their text or edges.
//! Dock scale is settings.json `"dock_scale"` (0.75 to 1.5 in steps of 0.05, default 1.0, Settings ›
//! Appearance or the dock's own resize handles): the size of the shell's dock (os-shell dockscale.rs).
//! `look()` is cached; call `refresh()` from an idle tick or a render (it re-reads only when settings.json,
//! gfx-tier or a theme file changed) and `invalidate()` when the backdrop says hello.
use crate::perf::Performance;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Full,
    Lean,
}

/// What os-backdrop reported about its renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    Gpu,
    Cpu,
    Still,
    /// No gfx-tier file: the backdrop has not started (or is not installed).
    Absent,
}

/// The colour theme's family (style.rs's materials); theme_file.rs holds the colours.
pub use crate::theme_file::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub tier: Tier,
    pub reduce_motion: bool,
    pub backdrop: Backdrop,
    /// How opaque a window is on Full, in percent (`WINDOW_OPACITY` bounds it); style.rs derives every
    /// surface level and the Lean lift from it.
    pub window_opacity: u8,
    /// How opaque the shell's panels are, in percent (`PANEL_OPACITY` bounds it; 100 by default).
    pub panel_opacity: u8,
    /// The dock's size in percent (`DOCK_SCALE` bounds it, `DOCK_SCALE_STEP` steps it; 100 by default).
    pub dock_scale: u8,
    /// The theme's family (a theme of the user's own reports the built-in it extends).
    pub theme: Theme,
    /// Turbo performance mode (perf.rs): implies Lean and reduce motion; surfaces drop their remaining
    /// fluff (idle glows, peek thumbnails) on it.
    pub turbo: bool,
}

/// The theme's `window_opacity` bounds (the os-theme schema) and its shipped default.
pub const WINDOW_OPACITY: (u8, u8) = (50, 100);
pub const WINDOW_OPACITY_DEFAULT: u8 = 80;
/// settings.json `panel_opacity` bounds, in percent (the file holds 0.5 to 1.0), and its default.
pub const PANEL_OPACITY: (u8, u8) = (50, 100);
pub const PANEL_OPACITY_DEFAULT: u8 = 100;
/// The settings.json key of the panel opacity.
pub const PANEL_OPACITY_KEY: &str = "panel_opacity";

/// A settings.json `panel_opacity` value (a share, 0.5 to 1.0) in percent, held in bounds. None for a
/// value that is not a number.
pub fn panel_opacity_of(v: &serde_json::Value) -> Option<u8> {
    let share = v.as_f64().filter(|s| s.is_finite())?;
    Some((share * 100.0).round().clamp(f64::from(PANEL_OPACITY.0), f64::from(PANEL_OPACITY.1)) as u8)
}

/// settings.json `dock_scale` bounds, in percent (the file holds 0.75 to 1.5), its step and its default.
pub const DOCK_SCALE: (u8, u8) = (75, 150);
pub const DOCK_SCALE_STEP: u8 = 5;
pub const DOCK_SCALE_DEFAULT: u8 = 100;
/// The settings.json key of the dock scale.
pub const DOCK_SCALE_KEY: &str = "dock_scale";

/// A dock scale in percent on its steps and inside its bounds.
pub fn dock_scale_snap(pct: f64) -> u8 {
    let step = f64::from(DOCK_SCALE_STEP);
    ((pct / step).round() * step).clamp(f64::from(DOCK_SCALE.0), f64::from(DOCK_SCALE.1)) as u8
}

/// A settings.json `dock_scale` value (a factor, 0.75 to 1.5) in percent, on its steps and held in
/// bounds. None for a value that is not a number.
pub fn dock_scale_of(v: &serde_json::Value) -> Option<u8> {
    let factor = v.as_f64().filter(|s| s.is_finite())?;
    Some(dock_scale_snap(factor * 100.0))
}

/// The settings.json value of a dock scale in percent: a factor, 0.75 to 1.5.
pub fn dock_scale_factor(pct: u8) -> f64 {
    f64::from(dock_scale_snap(f64::from(pct))) / 100.0
}

/// Modification times of the files the look depends on: settings.json, gfx-tier, os-theme's shipped file,
/// the user's os-theme file, then the theme files of the current theme's chain (`theme_file::Resolved::
/// sources`, the absent ones too, so a new override is seen). Fixed size: no allocation per check.
type Stamp = [Option<SystemTime>; STAMP_FILES];
const STAMP_FILES: usize = 4 + 2 * (crate::theme_file::MAX_DEPTH + 2);

const THEME_DEFAULTS: &str = "/etc/os/theme/theme.toml";

static CACHE: Mutex<Option<(Look, Stamp)>> = Mutex::new(None);
/// The resolved theme for style.rs's hot path (0: not resolved yet, else `Theme as u8 + 1`).
static THEME: AtomicU8 = AtomicU8::new(0);

/// The current colour theme (one atomic load once the look is resolved).
pub fn theme() -> Theme {
    match THEME.load(Ordering::Relaxed) {
        0 => look().theme,
        n => Theme::ALL[(n as usize - 1).min(2)],
    }
}

/// The current look (cached).
pub fn look() -> Look {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((look, _)) = *cache {
        return look;
    }
    let mut inputs = Inputs::read();
    let look = resolve(&inputs);
    if let Some(r) = inputs.theme_file.take() {
        crate::theme_file::install(r);
    }
    *cache = Some((look, stamp()));
    THEME.store(look.theme as u8 + 1, Ordering::Relaxed);
    look
}

/// Drops the cached look and resolves it again.
pub fn invalidate() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    look();
}

/// Resolves the look again when settings.json, gfx-tier or a theme file changed since it was filled.
/// Returns true when it did, so the caller can redraw.
pub fn refresh() -> bool {
    let changed = {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        match *cache {
            Some((_, cached)) if cached != stamp() => {
                *cache = None;
                true
            }
            _ => false,
        }
    };
    if changed {
        look();
    }
    changed
}

/// Redraws every window of the app when the look changes on disk (Settings, `os-theme`), so an idle
/// window takes a new theme without waiting for input. On Linux it sleeps until inotify reports a change
/// to one of the files the look reads (fswatch.rs): no timer, no wake at rest. Elsewhere it looks once
/// a second (one stat per file, no frames).
pub fn watch(cx: &mut gpui::App) {
    let (tx, rx) = async_channel::bounded::<()>(1);
    let evented = watch_files(tx);
    // A surface that refreshed the look itself (a render) consumed the change: compare the theme too.
    let mut last = theme();
    cx.spawn(async move |cx| loop {
        if evented {
            if rx.recv().await.is_err() {
                return;
            }
        } else {
            cx.background_executor().timer(Duration::from_secs(1)).await;
        }
        let changed = refresh();
        let now = theme();
        if changed || now != last {
            last = now;
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

/// Starts the inotify watcher on the look's files; true when it runs. The theme's files are listed again
/// after every change (a new theme in settings.json, a new `extends`), from the disk itself: the look is
/// resolved on another thread, maybe after the watcher armed again.
#[cfg(target_os = "linux")]
fn watch_files(tx: async_channel::Sender<()>) -> bool {
    crate::fswatch::spawn_with(watched, move || {
        let _ = tx.try_send(());
    })
    .is_ok()
}

/// Every file the look reads now: its own, then the theme's chain.
#[cfg(target_os = "linux")]
fn watched() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = [settings_path(), gfx_tier_path(), Some(THEME_DEFAULTS.into()), user_theme_path()].into_iter().flatten().collect();
    let i = Inputs { env_theme: std::env::var("OS_THEME").ok(), settings: read_settings(), ..Default::default() };
    files.extend(crate::theme_file::resolve(&name_of(&i), &crate::theme_file::Dirs::system()).sources);
    files
}

/// Wakes (a message on the receiver, coalesced) when the list of themes in `dirs` may have changed: a theme
/// folder made, removed or renamed, or a theme file edited. None without inotify. The watches are armed
/// when this returns, so a change made right after it is seen.
#[cfg(target_os = "linux")]
pub fn theme_list_changes(dirs: crate::theme_file::Dirs) -> Option<async_channel::Receiver<()>> {
    let (tx, rx) = async_channel::bounded::<()>(1);
    crate::fswatch::spawn_with(move || crate::theme_file::list_watch_files(&dirs), move || {
        let _ = tx.try_send(());
    })
    .ok()?;
    Some(rx)
}

#[cfg(not(target_os = "linux"))]
pub fn theme_list_changes(_: crate::theme_file::Dirs) -> Option<async_channel::Receiver<()>> {
    None
}

/// The name of the theme in use (`OS_THEME`, then settings.json), as resolved (an unknown one is paper).
pub fn theme_name() -> &'static str {
    look();
    crate::theme_file::current().map_or("paper", |r| r.name.as_str())
}

fn read_settings() -> Option<serde_json::Value> {
    settings_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok())
}

#[cfg(not(target_os = "linux"))]
fn watch_files(_: async_channel::Sender<()>) -> bool {
    false
}

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/os/settings.json"))
}

fn gfx_tier_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(|d| PathBuf::from(d).join("os/gfx-tier"))
}

fn user_theme_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/os/theme.toml"))
}

fn mtime(path: Option<PathBuf>) -> Option<SystemTime> {
    std::fs::metadata(path?).and_then(|m| m.modified()).ok()
}

fn stamp() -> Stamp {
    let mut s: Stamp = [None; STAMP_FILES];
    s[0] = mtime(settings_path());
    s[1] = mtime(gfx_tier_path());
    s[2] = mtime(Some(THEME_DEFAULTS.into()));
    s[3] = mtime(user_theme_path());
    if let Some(r) = crate::theme_file::current() {
        for (slot, p) in s[4..].iter_mut().zip(&r.sources) {
            *slot = std::fs::metadata(p).and_then(|m| m.modified()).ok();
        }
    }
    s
}

/// An integer `key = N` line of the theme's flat TOML subset.
fn theme_int(text: &str, key: &str) -> Option<i64> {
    text.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').parse().ok()).flatten()
    })
}

/// Everything the decision reads, gathered up front so `resolve` stays a pure function.
#[derive(Default)]
struct Inputs {
    env_look: Option<String>,
    env_motion: Option<String>,
    env_theme: Option<String>,
    env_perf: Option<String>,
    settings: Option<serde_json::Value>,
    gfx_tier: Option<String>,
    render_node: bool,
    /// The shipped theme file, then the user's overrides.
    themes: [Option<String>; 2],
    /// The colour theme's files, resolved (None in tests: the name alone picks a built-in).
    theme_file: Option<crate::theme_file::Resolved>,
}

impl Inputs {
    fn read() -> Self {
        let read = |p: Option<PathBuf>| p.and_then(|p| std::fs::read_to_string(p).ok());
        let mut i = Inputs {
            env_look: std::env::var("OS_LOOK").ok(),
            env_motion: std::env::var("OS_MOTION").ok(),
            env_theme: std::env::var("OS_THEME").ok(),
            env_perf: std::env::var("OS_PERFORMANCE").ok(),
            settings: read_settings(),
            gfx_tier: read(gfx_tier_path()),
            render_node: (128..=135).any(|n| std::path::Path::new(&format!("/dev/dri/renderD{n}")).exists()),
            themes: [read(Some(THEME_DEFAULTS.into())), read(user_theme_path())],
            theme_file: None,
        };
        i.theme_file = Some(crate::theme_file::resolve(&name_of(&i), &crate::theme_file::Dirs::system()));
        i
    }
}

fn parse_tier(s: &str) -> Option<Tier> {
    match s.trim().to_ascii_lowercase().as_str() {
        "full" => Some(Tier::Full),
        "lean" => Some(Tier::Lean),
        _ => None,
    }
}

/// The theme's name: env `OS_THEME`, then settings.json `"theme"`, else paper (not checked here: an
/// unknown name resolves to paper in theme_file.rs).
fn name_of(i: &Inputs) -> String {
    let named = |s: &str| crate::theme_file::normalize_name(s);
    i.env_theme
        .as_deref()
        .and_then(named)
        .or_else(|| i.settings.as_ref().and_then(|s| s.get("theme")).and_then(|v| v.as_str()).and_then(named))
        .unwrap_or_else(|| "paper".into())
}

fn resolve(i: &Inputs) -> Look {
    let backdrop = match i.gfx_tier.as_deref().map(|s| s.trim().to_ascii_lowercase()) {
        Some(s) if s == "gpu" => Backdrop::Gpu,
        Some(s) if s == "cpu" => Backdrop::Cpu,
        Some(s) if s == "still" => Backdrop::Still,
        _ => Backdrop::Absent,
    };
    let setting = |key: &str| i.settings.as_ref().and_then(|s| s.get(key));
    let turbo = i
        .env_perf
        .as_deref()
        .and_then(Performance::parse)
        .unwrap_or_else(|| Performance::from_settings(i.settings.as_ref()))
        == Performance::Turbo;
    let tier = i
        .env_look
        .as_deref()
        .and_then(parse_tier)
        .or(turbo.then_some(Tier::Lean))
        .or_else(|| setting("look").and_then(|v| v.as_str()).and_then(parse_tier))
        .or(match backdrop {
            Backdrop::Gpu => Some(Tier::Full),
            Backdrop::Cpu | Backdrop::Still => Some(Tier::Lean),
            Backdrop::Absent => None,
        })
        .unwrap_or(if i.render_node { Tier::Full } else { Tier::Lean });
    let theme = match &i.theme_file {
        Some(r) => r.family,
        None => i
            .env_theme
            .as_deref()
            .and_then(Theme::parse)
            .or_else(|| setting("theme").and_then(|v| v.as_str()).and_then(Theme::parse))
            .unwrap_or_default(),
    };
    let reduce_motion = turbo
        || setting("reduce_motion").and_then(|v| v.as_bool()).unwrap_or(false)
        || i.env_motion.as_deref().is_some_and(|m| m.trim().eq_ignore_ascii_case("off"));
    let window_opacity = i
        .themes
        .iter()
        .rev()
        .find_map(|t| theme_int(t.as_deref()?, "window_opacity"))
        .map_or(WINDOW_OPACITY_DEFAULT, |v| v.clamp(WINDOW_OPACITY.0 as i64, WINDOW_OPACITY.1 as i64) as u8);
    let panel_opacity = setting(PANEL_OPACITY_KEY).and_then(panel_opacity_of).unwrap_or(PANEL_OPACITY_DEFAULT);
    let dock_scale = setting(DOCK_SCALE_KEY).and_then(dock_scale_of).unwrap_or(DOCK_SCALE_DEFAULT);
    Look { tier, reduce_motion, backdrop, window_opacity, panel_opacity, dock_scale, theme, turbo }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(target_os = "linux")]
    #[test]
    fn the_theme_list_wakes_on_a_new_renamed_removed_or_edited_theme() {
        use std::time::Duration;
        let root = std::env::temp_dir().join(format!("os-ui-themelist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let user = root.join("home/themes");
        let dirs = crate::theme_file::Dirs { shipped: root.join("shipped"), user: Some(user.clone()) };
        std::fs::create_dir_all(&root).unwrap();
        // Neither folder exists yet: armed through the nearest parent.
        let rx = theme_list_changes(dirs).unwrap();
        let wake = |what: &str| {
            let start = std::time::Instant::now();
            while rx.try_recv().is_err() {
                assert!(start.elapsed() < Duration::from_secs(2), "{what} wakes");
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(150));
            while rx.try_recv().is_ok() {}
        };
        std::fs::create_dir_all(user.join("mine")).unwrap();
        wake("the themes folder");
        std::fs::write(user.join("mine/theme.toml"), "name = \"Mine\"\n").unwrap();
        wake("a theme file");
        std::fs::create_dir(user.join("other")).unwrap();
        wake("a new theme folder");
        std::fs::write(user.join("other/theme.toml"), "name = \"Other\"\n").unwrap();
        wake("its file");
        std::fs::rename(user.join("other"), user.join("renamed")).unwrap();
        wake("a rename");
        std::fs::write(user.join("mine/theme.toml"), "name = \"Mine 2\"\n").unwrap();
        wake("an edit");
        std::fs::remove_dir_all(user.join("renamed")).unwrap();
        wake("a removal");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn env_wins_over_everything() {
        let i = Inputs {
            env_look: Some("lean".into()),
            settings: Some(json!({"look": "full"})),
            gfx_tier: Some("gpu\n".into()),
            render_node: true,
            ..Default::default()
        };
        assert_eq!(resolve(&i).tier, Tier::Lean);
        assert_eq!(resolve(&i).backdrop, Backdrop::Gpu);
    }

    #[test]
    fn settings_win_over_gfx_tier_and_auto_falls_through() {
        let mut i = Inputs { settings: Some(json!({"look": "full"})), gfx_tier: Some("cpu".into()), ..Default::default() };
        assert_eq!(resolve(&i).tier, Tier::Full);
        i.settings = Some(json!({"look": "auto"}));
        assert_eq!(resolve(&i).tier, Tier::Lean);
    }

    #[test]
    fn gfx_tier_wins_over_render_node() {
        for (file, tier, backdrop) in [
            ("gpu", Tier::Full, Backdrop::Gpu),
            ("cpu", Tier::Lean, Backdrop::Cpu),
            ("still", Tier::Lean, Backdrop::Still),
        ] {
            let i = Inputs { gfx_tier: Some(file.into()), render_node: true, ..Default::default() };
            assert_eq!(resolve(&i), Look { tier, reduce_motion: false, backdrop, window_opacity: WINDOW_OPACITY_DEFAULT, panel_opacity: PANEL_OPACITY_DEFAULT, dock_scale: DOCK_SCALE_DEFAULT, theme: Theme::Paper, turbo: false }, "{file}");
        }
    }

    #[test]
    fn render_node_is_the_first_boot_guess() {
        let mut i = Inputs { render_node: true, ..Default::default() };
        assert_eq!(resolve(&i).tier, Tier::Full);
        assert_eq!(resolve(&i).backdrop, Backdrop::Absent);
        i.render_node = false;
        assert_eq!(resolve(&i).tier, Tier::Lean);
    }

    #[test]
    fn unknown_values_are_ignored() {
        let i = Inputs {
            env_look: Some("fancy".into()),
            settings: Some(json!({"look": 3})),
            gfx_tier: Some("vulkan".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve(&i),
            Look { tier: Tier::Lean, reduce_motion: false, backdrop: Backdrop::Absent, window_opacity: WINDOW_OPACITY_DEFAULT, panel_opacity: PANEL_OPACITY_DEFAULT, dock_scale: DOCK_SCALE_DEFAULT, theme: Theme::Paper, turbo: false }
        );
    }

    #[test]
    fn dock_scale_comes_from_settings_on_its_steps() {
        let of = |v: serde_json::Value| resolve(&Inputs { settings: Some(json!({ DOCK_SCALE_KEY: v })), ..Default::default() }).dock_scale;
        assert_eq!(resolve(&Inputs::default()).dock_scale, 100);
        assert_eq!(of(json!(1.0)), 100);
        assert_eq!(of(json!(0.75)), 75);
        assert_eq!(of(json!(1.5)), 150);
        assert_eq!(of(json!(1.25)), 125);
        // Between steps it takes the nearest; out of range is held to it; not a number is the default.
        assert_eq!(of(json!(1.12)), 110);
        assert_eq!(of(json!(1.13)), 115);
        assert_eq!(of(json!(0.2)), 75);
        assert_eq!(of(json!(9)), 150);
        assert_eq!(of(json!("big")), 100);
        for pct in (DOCK_SCALE.0..=DOCK_SCALE.1).step_by(DOCK_SCALE_STEP as usize) {
            assert_eq!(dock_scale_of(&json!(dock_scale_factor(pct))), Some(pct), "{pct} round-trips");
        }
    }

    #[test]
    fn panel_opacity_comes_from_settings_held_in_bounds() {
        let of = |v: serde_json::Value| resolve(&Inputs { settings: Some(json!({ "panel_opacity": v })), ..Default::default() }).panel_opacity;
        assert_eq!(resolve(&Inputs::default()).panel_opacity, 100);
        assert_eq!(of(json!(0.75)), 75);
        assert_eq!(of(json!(1.0)), 100);
        assert_eq!(of(json!(0.5)), 50);
        // Out of range is held to it; not a number is the default.
        assert_eq!(of(json!(0.1)), 50);
        assert_eq!(of(json!(3)), 100);
        assert_eq!(of(json!(-1.0)), 50);
        assert_eq!(of(json!("half")), 100);
        assert_eq!(of(json!(null)), 100);
    }

    #[test]
    fn reduce_motion_from_settings_or_env() {
        let i = Inputs { settings: Some(json!({"reduce_motion": true})), ..Default::default() };
        assert!(resolve(&i).reduce_motion);
        let i = Inputs { env_motion: Some("OFF".into()), ..Default::default() };
        assert!(resolve(&i).reduce_motion);
        assert!(!resolve(&Inputs::default()).reduce_motion);
    }

    #[test]
    fn turbo_forces_lean_and_reduce_motion() {
        let mut i = Inputs {
            settings: Some(json!({"performance": "turbo", "look": "full", "reduce_motion": false})),
            gfx_tier: Some("gpu".into()),
            render_node: true,
            ..Default::default()
        };
        let l = resolve(&i);
        assert_eq!((l.turbo, l.tier, l.reduce_motion, l.backdrop), (true, Tier::Lean, true, Backdrop::Gpu));
        // The developer's tier override still wins; turbo keeps reduce motion.
        i.env_look = Some("full".into());
        assert_eq!((resolve(&i).tier, resolve(&i).reduce_motion), (Tier::Full, true));
        // Balanced changes nothing; the env switches it either way.
        i.env_look = None;
        i.settings = Some(json!({"performance": "balanced", "look": "full"}));
        let l = resolve(&i);
        assert_eq!((l.turbo, l.tier, l.reduce_motion), (false, Tier::Full, false));
        i.env_perf = Some("turbo".into());
        assert!(resolve(&i).turbo);
        i.settings = Some(json!({"performance": "turbo"}));
        i.env_perf = Some("balanced".into());
        assert!(!resolve(&i).turbo);
    }

    #[test]
    fn theme_from_env_then_settings_default_paper() {
        assert_eq!(resolve(&Inputs::default()).theme, Theme::Paper);
        let mut i = Inputs { settings: Some(json!({"theme": "graphite"})), ..Default::default() };
        assert_eq!(resolve(&i).theme, Theme::Graphite);
        i.env_theme = Some("Signal".into());
        assert_eq!(resolve(&i).theme, Theme::Signal);
        i.env_theme = Some("neon".into());
        i.settings = Some(json!({"theme": 7}));
        assert_eq!(resolve(&i).theme, Theme::Paper);
        for t in Theme::ALL {
            assert_eq!(Theme::parse(t.key()), Some(t));
        }
    }

    #[test]
    fn a_theme_of_the_users_own_reports_its_family() {
        let root = std::env::temp_dir().join(format!("os-ui-look-family-{}", std::process::id()));
        let dirs = crate::theme_file::Dirs { shipped: root.join("none"), user: Some(root.clone()) };
        std::fs::create_dir_all(root.join("night")).unwrap();
        std::fs::write(root.join("night/theme.toml"), "extends = \"signal\"\n[colors]\naction = \"#ff00ff\"\n").unwrap();
        let i = Inputs { settings: Some(json!({"theme": "Night"})), ..Default::default() };
        assert_eq!(name_of(&i), "night");
        let r = crate::theme_file::resolve(&name_of(&i), &dirs);
        let i = Inputs { theme_file: Some(r), ..i };
        assert_eq!(resolve(&i).theme, Theme::Signal);
        assert_eq!(name_of(&Inputs { env_theme: Some("../x".into()), settings: Some(json!({"theme": "graphite"})), ..Default::default() }), "graphite");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn window_opacity_from_the_theme_files() {
        let shipped = "# shape\nradius = 16\nwindow_opacity = 72\n";
        let mut i = Inputs { themes: [Some(shipped.into()), None], ..Default::default() };
        assert_eq!(resolve(&i).window_opacity, 72);
        i.themes[1] = Some("# overrides\nwindow_opacity = 64\n".into());
        assert_eq!(resolve(&i).window_opacity, 64);
        i.themes[1] = Some("window_opacity = 7\n".into());
        assert_eq!(resolve(&i).window_opacity, WINDOW_OPACITY.0);
        i.themes = [None, Some("radius = 4".into())];
        assert_eq!(resolve(&i).window_opacity, WINDOW_OPACITY_DEFAULT);
    }
}
