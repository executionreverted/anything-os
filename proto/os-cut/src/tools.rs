//! The editor's tools and the arithmetic behind them, kept apart from drawing so it can be tested:
//! the tool rail (what a press on the timeline does under each tool), the rate stretch and fade
//! drags, the trim edge a press picks, where new texts go and how far a nudge moves one, the
//! timeline's lanes, and the export size estimate.
use crate::graph::Preset;
use crate::model::{FADE_MAX, MIN_LEN, SPEED_MAX, SPEED_MIN, TEXT_LEN, TEXT_MIN_LEN};

/// The tool rail. Each tool changes what a press on the timeline does, and lights the inspector
/// section it works with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Select, move a clip, trim at its edges, scrub elsewhere.
    Select,
    /// Split a clip where it is pressed.
    Blade,
    /// A press anywhere on a clip trims its nearer edge, rippling: the later clips, the texts after
    /// the edit and the marks move with the change (Timeline::ripple_trim). Select's edge trim moves
    /// only the clips.
    Trim,
    /// The frame: aspect and rotation (the crop is drawn on the viewer).
    Crop,
    /// Text: a press on the viewer adds a text there, at the playhead (one more each time).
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

/// An arrow key's nudge of a text, in shares of a picture `px` pixels across on the viewer: a pixel,
/// ten with Shift.
pub fn nudge_step(shift: bool, px: f32) -> f64 {
    (if shift { 10.0 } else { 1.0 }) / px.max(1.0) as f64
}

/// Where a text added from the key or the inspector goes: the lower third's middle, a row higher for
/// each text already there at that time (`taken`: their anchors).
pub fn new_text_spot(taken: &[(f64, f64)]) -> (f64, f64) {
    let mut k = 0.0;
    loop {
        // Rows 0.1 apart from 0.82 up, as exact as the literals.
        let y = (82.0 - 10.0 * k) / 100.0;
        if y <= 0.12 || !taken.iter().any(|(tx, ty)| (tx - 0.5).abs() < 0.05 && (ty - y).abs() < 0.05) {
            return (0.5, y);
        }
        k += 1.0;
    }
}

/// When a new text at the playhead shows: from the playhead for `TEXT_LEN`, or to the end of the clip
/// under it when that comes sooner (but not within a second), kept on a cut `dur` long.
pub fn new_text_time(playhead: f64, dur: f64, clip_end: f64) -> (f64, f64) {
    let to_cut = clip_end - playhead;
    let len = if to_cut >= 1.0 { to_cut.min(TEXT_LEN) } else { TEXT_LEN };
    let len = len.min(dur).max(TEXT_MIN_LEN);
    (playhead.min(dur - len).max(0.0), len)
}

/// The timeline's lanes, top to bottom (px from the panel's inner top). The title lane has a row for
/// each set of texts that overlap in time (model::text_rows), so it grows as they stack.
pub mod lanes {
    pub const RULER: f32 = 24.0;
    /// One row of the title lane.
    pub const TITLE_ROW: f32 = 20.0;
    /// The rows the title lane shows at most; deeper overlap shares the last row.
    pub const TITLE_ROWS_MAX: usize = 3;
    pub const VIDEO: f32 = 70.0;
    pub const AUDIO: f32 = 40.0;
    pub const GAP: f32 = 4.0;
    /// The clip's name band over its filmstrip.
    pub const CLIP_HEAD: f32 = 16.0;
    pub const TITLE_Y: f32 = RULER + GAP;

    /// The lane under a point.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Lane {
        Ruler,
        /// The title lane's row.
        Title(usize),
        Video,
        Audio,
        None,
    }

    /// Where the lanes are with `rows` title rows.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Lanes {
        pub rows: usize,
        pub title: f32,
        pub video_y: f32,
        pub audio_y: f32,
        pub h: f32,
    }

    impl Lanes {
        pub fn new(rows: usize) -> Self {
            let rows = rows.clamp(1, TITLE_ROWS_MAX);
            let title = TITLE_ROW * rows as f32;
            let video_y = TITLE_Y + title + GAP;
            let audio_y = video_y + VIDEO + GAP;
            Self { rows, title, video_y, audio_y, h: audio_y + AUDIO }
        }

        /// The top of title row `r` (deeper rows share the last).
        pub fn row_y(&self, r: usize) -> f32 {
            TITLE_Y + TITLE_ROW * r.min(self.rows - 1) as f32
        }

        pub fn at(&self, y: f32) -> Lane {
            if y < 0.0 {
                Lane::None
            } else if y < RULER {
                Lane::Ruler
            } else if (TITLE_Y..TITLE_Y + self.title).contains(&y) {
                Lane::Title((((y - TITLE_Y) / TITLE_ROW) as usize).min(self.rows - 1))
            } else if (self.video_y..self.video_y + VIDEO).contains(&y) {
                Lane::Video
            } else if (self.audio_y..self.audio_y + AUDIO).contains(&y) {
                Lane::Audio
            } else {
                Lane::None
            }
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
        for rows in 1..=TITLE_ROWS_MAX {
            let l = Lanes::new(rows);
            assert_eq!(l.at(-1.0), Lane::None);
            assert_eq!(l.at(3.0), Lane::Ruler);
            assert_eq!(l.at(TITLE_Y + 1.0), Lane::Title(0));
            assert_eq!(l.at(TITLE_Y + l.title - 1.0), Lane::Title(rows - 1));
            assert_eq!(l.at(l.video_y + VIDEO - 0.5), Lane::Video);
            assert_eq!(l.at(l.audio_y), Lane::Audio);
            assert_eq!(l.at(l.h + 1.0), Lane::None);
            // The gaps between lanes belong to none.
            assert_eq!(l.at(l.video_y - 1.0), Lane::None);
            assert!(l.video_y >= TITLE_Y + l.title && l.audio_y >= l.video_y + VIDEO);
            assert_eq!(l.row_y(rows - 1) + TITLE_ROW, TITLE_Y + l.title);
        }
        // The lane grows with its rows, up to the most it shows.
        assert!(Lanes::new(2).h > Lanes::new(1).h);
        assert_eq!(Lanes::new(9), Lanes::new(TITLE_ROWS_MAX));
        assert_eq!(Lanes::new(0), Lanes::new(1));
        assert_eq!(Lanes::new(3).row_y(7), Lanes::new(3).row_y(2));
    }

    #[test]
    fn nudges_and_new_text_spots() {
        // Arrow nudges: a pixel's worth, ten with Shift.
        assert_eq!(nudge_step(false, 500.0), 1.0 / 500.0);
        assert_eq!(nudge_step(true, 500.0), 10.0 / 500.0);
        // A new text from the key goes in the lower third, stepping up past texts already there.
        let spots: Vec<(f64, f64)> = vec![];
        assert_eq!(new_text_spot(&spots), (0.5, 0.82));
        assert_eq!(new_text_spot(&[(0.5, 0.82)]), (0.5, 0.72));
        assert_eq!(new_text_spot(&[(0.5, 0.82), (0.5, 0.72), (0.3, 0.62)]), (0.5, 0.62));
        // The length: three seconds, or to the end of the clip under the playhead when that comes
        // sooner (and is not too near), within the cut.
        assert_eq!(new_text_time(1.0, 10.0, 6.0), (1.0, 3.0));
        assert_eq!(new_text_time(4.5, 10.0, 6.0), (4.5, 1.5));
        assert_eq!(new_text_time(5.8, 10.0, 6.0), (5.8, 3.0));
        assert_eq!(new_text_time(9.5, 10.0, 6.0), (7.0, 3.0));
        assert_eq!(new_text_time(0.0, 1.0, 1.0), (0.0, 1.0));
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
