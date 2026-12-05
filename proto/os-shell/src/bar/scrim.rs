//! A soft scrim behind the top bar when the backdrop's tone works against the theme: the dark Signal
//! or Graphite theme over a light backdrop (Settings › Appearance › Backdrop tone: light), or Paper
//! over a dark one. The bar's light (or dark) ink would sit on a ground of its own tone; the scrim lays
//! the theme's desk colour behind the strip and fades it out downward over twice the bar's height.
//! No edge, no glow: a held band under the keys, then a gradient to nothing.
//!
//! The tone is resolved as os-backdrop's theme.rs does (env `OS_BACKDROP_TONE`, then settings.json
//! `backdrop_tone`; auto follows the theme), read again only when settings.json changed; the bar
//! redraws on that change through os-ui's look watch. It fades in and out over `FADE`. Windows tile under the
//! bar, so the scrim stays with them; only a fullscreen window drops it.
use crate::style;
use crate::topbar::BAR_H;
use gpui::{div, linear_color_stop, linear_gradient, prelude::*, px, AnyElement, Rgba};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// The scrim's colour at full strength behind the keys: just enough for the keys' ink to read (3:1, the
/// floor for icons and bar text); darker read as a heavy band (owner, 2026-12-05).
pub const ALPHA: f32 = 0.55;
/// The held band (behind the keys' ink), then the fade, both from the top of the screen.
pub const HOLD: f32 = BAR_H * 0.6;
pub const HEIGHT: f32 = BAR_H * 1.6;
/// Showing or hiding takes this long.
pub const FADE: Duration = Duration::from_millis(220);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Auto,
    Light,
    Dark,
}

impl Tone {
    pub fn parse(s: &str) -> Option<Tone> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Tone::Auto),
            "light" => Some(Tone::Light),
            "dark" => Some(Tone::Dark),
            _ => None,
        }
    }
}

/// The backdrop's ground is light: the light tone, or auto under a light theme.
pub fn backdrop_light(theme_light: bool, tone: Tone) -> bool {
    match tone {
        Tone::Auto => theme_light,
        Tone::Light => true,
        Tone::Dark => false,
    }
}

/// The scrim is wanted: the backdrop's ground has the theme's ink's tone.
pub fn wanted(theme_light: bool, tone: Tone) -> bool {
    backdrop_light(theme_light, tone) != theme_light
}

/// The backdrop tone now (env first, for previews), from settings.json read only when it changed.
pub fn tone() -> Tone {
    if let Some(t) = std::env::var("OS_BACKDROP_TONE").ok().and_then(|t| Tone::parse(&t)) {
        return t;
    }
    static CACHE: Mutex<Option<(Option<SystemTime>, Tone)>> = Mutex::new(None);
    let path = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/os/settings.json"));
    let stamp = path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((s, t)) = *cache {
        if s == stamp {
            return t;
        }
    }
    let v: serde_json::Value = path.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let t = v["backdrop_tone"].as_str().and_then(Tone::parse).unwrap_or(Tone::Auto);
    *cache = Some((stamp, t));
    t
}

/// Wanted now, with the current theme.
pub fn wanted_now() -> bool {
    wanted(os_ui::look::theme().is_light(), tone())
}

/// Steps the scrim's strength (0..1) toward shown or hidden; true while it still moves.
pub fn step(level: &mut f32, shown: bool, dt: f32, reduce_motion: bool) -> bool {
    let target = if shown { 1.0 } else { 0.0 };
    if reduce_motion {
        *level = target;
        return false;
    }
    let d = dt / FADE.as_secs_f32();
    *level = if shown { (*level + d).min(1.0) } else { (*level - d).max(0.0) };
    *level != target
}

/// The scrim at `level` (0..1): the held band, then the fade. Nothing at 0.
pub fn element(level: f32) -> Option<AnyElement> {
    if level <= 0.0 {
        return None;
    }
    let ground = style::bg();
    let at = |a: f32| Rgba { a: a * level, ..ground };
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEIGHT))
            .flex()
            .flex_col()
            .child(div().w_full().h(px(HOLD)).bg(at(ALPHA)))
            .child(div().w_full().flex_1().bg(linear_gradient(180.0, linear_color_stop(at(ALPHA), 0.0), linear_color_stop(at(0.0), 1.0))))
            .into_any_element(),
    )
}

/// sRGB `top` at `alpha` over `ground` (as the compositor blends).
pub fn blend(top: u32, ground: u32, alpha: f32) -> u32 {
    let ch = |c: u32, s: u32| (((c >> s) & 0xFF) as f32 * alpha + ((ground >> s) & 0xFF) as f32 * (1.0 - alpha)).round() as u32;
    (ch(top, 16) << 16) | (ch(top, 8) << 8) | ch(top, 0)
}

/// WCAG relative luminance.
pub fn luminance(c: u32) -> f32 {
    let lin = |v: u32| {
        let s = v as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin((c >> 16) & 0xFF) + 0.7152 * lin((c >> 8) & 0xFF) + 0.0722 * lin(c & 0xFF)
}

/// WCAG contrast ratio.
pub fn contrast(a: u32, b: u32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_ui::look::Theme;

    /// The light and the dark backdrop's grounds.
    const LIGHT_GROUND: u32 = 0xF7F6F2;
    const DARK_GROUND: u32 = 0x0B0B0A;

    #[test]
    fn wanted_for_each_theme_and_tone() {
        for theme in Theme::ALL {
            let light = theme.is_light();
            assert!(!wanted(light, Tone::Auto), "{theme:?}: auto follows the theme");
            assert_eq!(wanted(light, Tone::Light), !light, "{theme:?} on a light backdrop");
            assert_eq!(wanted(light, Tone::Dark), light, "{theme:?} on a dark backdrop");
        }
        assert!(wanted(Theme::Signal.is_light(), Tone::Light), "the reported case: Signal on light jellyfish");
        assert_eq!(Tone::parse(" Light "), Some(Tone::Light));
        assert_eq!(Tone::parse("sepia"), None);
    }

    #[test]
    fn ink_reads_on_the_scrim() {
        for theme in Theme::ALL {
            let k = style::tokens_of(theme);
            let ground = if theme.is_light() { DARK_GROUND } else { LIGHT_GROUND };
            let under = blend(k.desk, ground, ALPHA);
            let c = contrast(k.ink, under);
            assert!(c >= 3.0, "{theme:?}: ink {c:.2}:1 on the scrim");
            assert!(contrast(k.ink, ground) < 3.0, "{theme:?}: without it the ink does not read (the bug)");
        }
    }

    #[test]
    fn fades() {
        let mut l = 0.0;
        assert!(step(&mut l, true, 0.1, false));
        assert!(l > 0.0 && l < 1.0);
        assert!(!step(&mut l, true, 1.0, false));
        assert_eq!(l, 1.0);
        assert!(!step(&mut l, false, 0.0, true));
        assert_eq!(l, 0.0);
        assert!(element(0.0).is_none());
    }

    #[test]
    fn contrast_math() {
        assert!((contrast(0xFFFFFF, 0x000000) - 21.0).abs() < 0.01);
        assert_eq!(blend(0x000000, 0xFFFFFF, 0.5), 0x808080);
    }
}
