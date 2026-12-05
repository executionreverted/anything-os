//! The editor's tools and the arithmetic behind them, kept apart from drawing so it can be tested:
//! the tool rail (what a press on the timeline does under each tool), the rate stretch and fade
//! drags, the trim edge a press picks, the timeline's lanes, and the export size estimate.
use crate::graph::Preset;
use crate::model::{FADE_MAX, MIN_LEN, SPEED_MAX, SPEED_MIN};

/// The tool rail. Each tool changes what a press on the timeline does, and lights the inspector
/// section it works with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Select, move a clip, trim at its edges, scrub elsewhere.
    Select,
    /// Split a clip where it is pressed.
    Blade,
    /// A press anywhere on a clip trims its nearer edge (ripple).
    Trim,
    /// The frame: aspect and rotation (the crop is drawn on the viewer).
    Crop,
    /// The title: a press on the viewer puts one at the playhead.
    Title,
    /// Rate stretch: dragging a clip's right edge changes its speed, not its content.
    Speed,
    /// Dragging from the cut's start sets the fade in, from its end the fade out.
    Fade,
}

impl Tool {
    pub const ALL: [Tool; 7] = [Tool::Select, Tool::Blade, Tool::Trim, Tool::Crop, Tool::Title, Tool::Speed, Tool::Fade];

    pub fn key(self) -> &'static str {
        match self {
            Tool::Select => "V",
            Tool::Blade => "B",
            Tool::Trim => "R",
            Tool::Crop => "C",
            Tool::Title => "T",
            Tool::Speed => "P",
            Tool::Fade => "F",
        }
    }

    pub fn from_key(k: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.key().eq_ignore_ascii_case(k))
    }

    /// The i18n key of its name.
    pub fn words(self) -> &'static str {
        match self {
            Tool::Select => "tool_select",
            Tool::Blade => "tool_blade",
            Tool::Trim => "tool_trim",
            Tool::Crop => "tool_crop",
            Tool::Title => "tool_title",
            Tool::Speed => "tool_speed",
            Tool::Fade => "tool_fade",
        }
    }

    /// The i18n key of the one-line hint the status bar shows while it is picked.
    pub fn hint(self) -> &'static str {
        match self {
            Tool::Select => "hint_select",
            Tool::Blade => "hint_blade",
            Tool::Trim => "hint_trim",
            Tool::Crop => "hint_crop",
            Tool::Title => "hint_title",
            Tool::Speed => "hint_speed",
            Tool::Fade => "hint_fade",
        }
    }
}

/// The speed a clip of `src_len` source seconds takes to last `len` timeline seconds, kept in range
/// and on a 0.05 step (so a stretch lands on readable values).
pub fn stretch_speed(src_len: f64, len: f64) -> f64 {
    if len <= 0.0 {
        return SPEED_MAX;
    }
    let s = (src_len / len).clamp(SPEED_MIN, SPEED_MAX);
    ((s * 20.0).round() / 20.0).clamp(SPEED_MIN, SPEED_MAX)
}

/// The fade a drag to timeline time `t` sets on a cut of `dur` seconds: from the start for the fade
/// in, from the end for the fade out; on a 0.1 s step, at most `FADE_MAX`.
pub fn fade_at(t: f64, dur: f64, fade_in: bool) -> f64 {
    let raw = if fade_in { t } else { dur - t };
    ((raw.clamp(0.0, FADE_MAX.min(dur)) * 10.0).round() / 10.0).max(0.0)
}

/// Which fade a press at `t` grabs: the nearer end of the cut.
pub fn fade_side(t: f64, dur: f64) -> bool {
    t < dur / 2.0
}

/// Which edge of a clip spanning `x0..x1` a trim press at `x` takes: true for the in point.
pub fn trim_in_side(x: f32, x0: f32, x1: f32) -> bool {
    x - x0 <= x1 - x
}

/// A blade cut must leave both halves at least `MIN_LEN` long.
pub fn blade_ok(offset: f64, len: f64) -> bool {
    offset >= MIN_LEN && len - offset >= MIN_LEN
}

/// The timeline's lanes, top to bottom (px from the panel's inner top).
pub mod lanes {
    pub const RULER: f32 = 24.0;
    pub const TITLE: f32 = 22.0;
    pub const VIDEO: f32 = 70.0;
    pub const AUDIO: f32 = 40.0;
    pub const GAP: f32 = 4.0;
    /// The clip's name band over its filmstrip.
    pub const CLIP_HEAD: f32 = 16.0;

    pub const TITLE_Y: f32 = RULER + GAP;
    pub const VIDEO_Y: f32 = TITLE_Y + TITLE + GAP;
    pub const AUDIO_Y: f32 = VIDEO_Y + VIDEO + GAP;
    pub const H: f32 = AUDIO_Y + AUDIO;

    /// The lane under `y`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Lane {
        Ruler,
        Title,
        Video,
        Audio,
        None,
    }

    pub fn at(y: f32) -> Lane {
        if y < 0.0 {
            Lane::None
        } else if y < RULER {
            Lane::Ruler
        } else if (TITLE_Y..TITLE_Y + TITLE).contains(&y) {
            Lane::Title
        } else if (VIDEO_Y..VIDEO_Y + VIDEO).contains(&y) {
            Lane::Video
        } else if (AUDIO_Y..AUDIO_Y + AUDIO).contains(&y) {
            Lane::Audio
        } else {
            Lane::None
        }
    }
}

/// A rough size for an export, in bytes (shown as "≈"): the bitrates the presets aim at.
pub fn estimate_bytes(preset: Preset, dur: f64, dims: (u32, u32), fps: f64, sound: bool) -> u64 {
    let dur = dur.max(0.0);
    let (w, h) = (dims.0.max(1) as f64, dims.1.max(1) as f64);
    let audio_bps = if sound { 128_000.0 } else { 0.0 };
    let bits = match preset {
        Preset::Share => {
            // At most 1080 lines, about 0.07 bits a pixel a frame at CRF 23.
            let k = (1080.0 / w.min(h)).min(1.0);
            w * k * h * k * fps.clamp(1.0, 60.0) * 0.07 + audio_bps
        }
        Preset::High => w * h * fps.clamp(1.0, 60.0) * 0.15 + audio_bps * 1.5,
        Preset::Gif => {
            let k = 480.0 / w;
            w * k * h * k * 15.0 * 0.9
        }
        Preset::Audio => audio_bps.max(128_000.0),
    };
    (bits / 8.0 * dur) as u64
}

/// "4.2 MB" style.
pub fn bytes_text(b: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 {
        format!("{:.0} {}", v, UNITS[u])
    } else {
        format!("{:.1} {}", v, UNITS[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_keys_are_unique_and_found() {
        let mut keys: Vec<_> = Tool::ALL.iter().map(|t| t.key()).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), Tool::ALL.len());
        assert_eq!(Tool::from_key("b"), Some(Tool::Blade));
        assert_eq!(Tool::from_key("V"), Some(Tool::Select));
        // The transport's keys stay theirs.
        for k in ["j", "k", "l", "i", "o", "s", "x", "n", "e", "a"] {
            assert_eq!(Tool::from_key(k), None, "{k}");
        }
    }

    #[test]
    fn stretch_keeps_the_range_and_a_readable_step() {
        assert_eq!(stretch_speed(4.0, 4.0), 1.0);
        assert_eq!(stretch_speed(4.0, 2.0), 2.0);
        assert_eq!(stretch_speed(4.0, 8.0), 0.5);
        assert_eq!(stretch_speed(4.0, 1.0), SPEED_MAX);
        assert_eq!(stretch_speed(4.0, 100.0), SPEED_MIN);
        assert_eq!(stretch_speed(4.0, 0.0), SPEED_MAX);
        // 4 / 3.1 = 1.29 → 1.3
        assert!((stretch_speed(4.0, 3.1) - 1.3).abs() < 1e-9);
    }

    #[test]
    fn fades_follow_the_drag_from_their_end() {
        assert_eq!(fade_at(1.24, 8.0, true), 1.2);
        assert_eq!(fade_at(6.5, 8.0, false), 1.5);
        assert_eq!(fade_at(-3.0, 8.0, true), 0.0);
        assert_eq!(fade_at(30.0, 40.0, true), FADE_MAX);
        assert_eq!(fade_at(9.0, 8.0, false), 0.0);
        assert!(fade_side(1.0, 8.0));
        assert!(!fade_side(5.0, 8.0));
    }

    #[test]
    fn trim_takes_the_nearer_edge_and_blade_keeps_both_halves() {
        assert!(trim_in_side(110.0, 100.0, 200.0));
        assert!(!trim_in_side(190.0, 100.0, 200.0));
        assert!(trim_in_side(150.0, 100.0, 200.0));
        assert!(blade_ok(1.0, 2.0));
        assert!(!blade_ok(0.05, 2.0));
        assert!(!blade_ok(1.95, 2.0));
    }

    #[test]
    fn lanes_stack_without_overlap() {
        use lanes::*;
        assert_eq!(at(-1.0), Lane::None);
        assert_eq!(at(3.0), Lane::Ruler);
        assert_eq!(at(TITLE_Y + 1.0), Lane::Title);
        assert_eq!(at(VIDEO_Y + VIDEO - 0.5), Lane::Video);
        assert_eq!(at(AUDIO_Y), Lane::Audio);
        assert_eq!(at(H + 1.0), Lane::None);
        // The gaps between lanes belong to none.
        assert_eq!(at(VIDEO_Y - 1.0), Lane::None);
        assert!(TITLE_Y >= RULER && VIDEO_Y >= TITLE_Y + TITLE && AUDIO_Y >= VIDEO_Y + VIDEO);
    }

    #[test]
    fn estimates_are_ordered_and_readable() {
        let d = (1920, 1080);
        let share = estimate_bytes(Preset::Share, 60.0, d, 30.0, true);
        let high = estimate_bytes(Preset::High, 60.0, d, 30.0, true);
        let audio = estimate_bytes(Preset::Audio, 60.0, d, 30.0, true);
        assert!(high > share && share > audio, "{high} {share} {audio}");
        // A minute of 1080p Share is tens of MB, a minute of sound about 1 MB.
        assert!((20_000_000..80_000_000).contains(&share), "{share}");
        assert_eq!(audio, 960_000);
        // 4K Share is scaled to 1080 lines.
        assert_eq!(estimate_bytes(Preset::Share, 60.0, (3840, 2160), 30.0, true), share);
        assert_eq!(estimate_bytes(Preset::Gif, 0.0, d, 30.0, false), 0);
        assert_eq!(bytes_text(960_000), "960 KB");
        assert_eq!(bytes_text(4_200_000), "4.2 MB");
        assert_eq!(bytes_text(12), "12 B");
        assert_eq!(bytes_text(1_500_000_000), "1.5 GB");
    }
}
