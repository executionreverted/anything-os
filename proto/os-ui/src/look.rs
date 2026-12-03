//! The look decision: one tier (Full or Lean) that every surface reads, plus reduce-motion and the
//! backdrop's state.
//!
//! Resolution order for the tier:
//! 1. env `OS_LOOK=full|lean`
//! 2. `~/.config/os/settings.json` `"look": "auto"|"full"|"lean"`
//! 3. `$XDG_RUNTIME_DIR/os/gfx-tier` written by os-backdrop's adapter probe: `gpu` → Full,
//!    `cpu`/`still` → Lean (authoritative once it exists)
//! 4. first-boot guess: any `/dev/dri/renderD128..=135` → Full, otherwise Lean
//!
//! Reduce motion comes from settings.json `"reduce_motion": true` or env `OS_MOTION=off`.
//! `look()` is cached; call `refresh()` from an idle tick (it re-reads only when settings.json or
//! gfx-tier changed) and `invalidate()` when the backdrop says hello.
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub tier: Tier,
    pub reduce_motion: bool,
    pub backdrop: Backdrop,
}

/// Modification times of the files the look depends on.
type Stamp = (Option<SystemTime>, Option<SystemTime>);

static CACHE: Mutex<Option<(Look, Stamp)>> = Mutex::new(None);

/// The current look (cached).
pub fn look() -> Look {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((look, _)) = *cache {
        return look;
    }
    let look = resolve(&Inputs::read());
    *cache = Some((look, stamp()));
    look
}

/// Drops the cached look; the next `look()` resolves again.
pub fn invalidate() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Invalidates the cache when settings.json or gfx-tier changed since it was filled.
/// Returns true when it did, so the caller can redraw.
pub fn refresh() -> bool {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match *cache {
        Some((_, cached)) if cached != stamp() => {
            *cache = None;
            true
        }
        _ => false,
    }
}

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/os/settings.json"))
}

fn gfx_tier_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(|d| PathBuf::from(d).join("os/gfx-tier"))
}

fn mtime(path: Option<PathBuf>) -> Option<SystemTime> {
    std::fs::metadata(path?).and_then(|m| m.modified()).ok()
}

fn stamp() -> Stamp {
    (mtime(settings_path()), mtime(gfx_tier_path()))
}

/// Everything the decision reads, gathered up front so `resolve` stays a pure function.
#[derive(Default)]
struct Inputs {
    env_look: Option<String>,
    env_motion: Option<String>,
    settings: Option<serde_json::Value>,
    gfx_tier: Option<String>,
    render_node: bool,
}

impl Inputs {
    fn read() -> Self {
        let read = |p: Option<PathBuf>| p.and_then(|p| std::fs::read_to_string(p).ok());
        Inputs {
            env_look: std::env::var("OS_LOOK").ok(),
            env_motion: std::env::var("OS_MOTION").ok(),
            settings: read(settings_path()).and_then(|s| serde_json::from_str(&s).ok()),
            gfx_tier: read(gfx_tier_path()),
            render_node: (128..=135).any(|n| std::path::Path::new(&format!("/dev/dri/renderD{n}")).exists()),
        }
    }
}

fn parse_tier(s: &str) -> Option<Tier> {
    match s.trim().to_ascii_lowercase().as_str() {
        "full" => Some(Tier::Full),
        "lean" => Some(Tier::Lean),
        _ => None,
    }
}

fn resolve(i: &Inputs) -> Look {
    let backdrop = match i.gfx_tier.as_deref().map(|s| s.trim().to_ascii_lowercase()) {
        Some(s) if s == "gpu" => Backdrop::Gpu,
        Some(s) if s == "cpu" => Backdrop::Cpu,
        Some(s) if s == "still" => Backdrop::Still,
        _ => Backdrop::Absent,
    };
    let setting = |key: &str| i.settings.as_ref().and_then(|s| s.get(key));
    let tier = i
        .env_look
        .as_deref()
        .and_then(parse_tier)
        .or_else(|| setting("look").and_then(|v| v.as_str()).and_then(parse_tier))
        .or(match backdrop {
            Backdrop::Gpu => Some(Tier::Full),
            Backdrop::Cpu | Backdrop::Still => Some(Tier::Lean),
            Backdrop::Absent => None,
        })
        .unwrap_or(if i.render_node { Tier::Full } else { Tier::Lean });
    let reduce_motion = setting("reduce_motion").and_then(|v| v.as_bool()).unwrap_or(false)
        || i.env_motion.as_deref().is_some_and(|m| m.trim().eq_ignore_ascii_case("off"));
    Look { tier, reduce_motion, backdrop }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            assert_eq!(resolve(&i), Look { tier, reduce_motion: false, backdrop }, "{file}");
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
        assert_eq!(resolve(&i), Look { tier: Tier::Lean, reduce_motion: false, backdrop: Backdrop::Absent });
    }

    #[test]
    fn reduce_motion_from_settings_or_env() {
        let i = Inputs { settings: Some(json!({"reduce_motion": true})), ..Default::default() };
        assert!(resolve(&i).reduce_motion);
        let i = Inputs { env_motion: Some("OFF".into()), ..Default::default() };
        assert!(resolve(&i).reduce_motion);
        assert!(!resolve(&Inputs::default()).reduce_motion);
    }
}
