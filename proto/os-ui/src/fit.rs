//! Views that fit their window. Tiling makes windows small (a quarter or an eighth of a screen is
//! 300 to 480 px wide), so each app picks a view per size class instead of clipping its chrome,
//! and long names give up their middle, never their start or their extension.
//!
//! ```ignore
//! let w = fit::Width::of(f32::from(window.viewport_size().width));
//! let shown = fit::middle("very-long-report-final.pdf", 120.0, fit::advance(window, style::sans(), 13.0));
//! ```
use std::borrow::Cow;

use unicode_width::UnicodeWidthChar;

/// The mark that stands for the text a fit took out.
pub const ELLIPSIS: char = '…';

/// Width classes, from the window's real width in logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Width {
    /// Under 360: an eighth of a screen. One key per job, names first.
    Tiny,
    /// 360 to 599: a quarter or a third. No sidebars beside the content.
    Narrow,
    /// 600 to 899: half a screen. Rails instead of sidebars.
    Medium,
    /// 900 and up: the full layout.
    Wide,
}

impl Width {
    pub const NARROW: f32 = 360.0;
    pub const MEDIUM: f32 = 600.0;
    pub const WIDE: f32 = 900.0;

    pub fn of(w: f32) -> Width {
        if w < Self::NARROW {
            Width::Tiny
        } else if w < Self::MEDIUM {
            Width::Narrow
        } else if w < Self::WIDE {
            Width::Medium
        } else {
            Width::Wide
        }
    }
}

/// Height classes, from the window's real height in logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Height {
    /// Under 340: a strip. Secondary bars give their rows to the content.
    Short,
    Regular,
}

impl Height {
    pub const REGULAR: f32 = 340.0;

    pub fn of(h: f32) -> Height {
        if h < Self::REGULAR {
            Height::Short
        } else {
            Height::Regular
        }
    }
}

/// Below this a window shows a calm summary instead of its working view.
pub fn cramped(w: f32, h: f32) -> bool {
    w < 240.0 || h < 170.0
}

/// Display columns of a character (0 for combining marks, 2 for wide CJK): the measure for
/// monospace text and for tests.
pub fn columns(c: char) -> f32 {
    c.width().unwrap_or(0) as f32
}

/// The per-character advance of `family` at `size` px in this window (a sum of advances ignores
/// kerning, so it slightly overestimates: a fit by it never overflows).
pub fn advance<'a>(window: &'a gpui::Window, family: &'static str, size: f32) -> impl Fn(char) -> f32 + 'a {
    let ts = window.text_system();
    let id = ts.resolve_font(&gpui::font(family));
    move |c| ts.advance(id, gpui::px(size), c).map(|s| f32::from(s.width)).unwrap_or(size * 0.6)
}

/// The extension of a file name with its dot (".pdf"), or "" for none. A leading dot is a hidden
/// file, not an extension; anything longer than 8 characters or with spaces is part of the name.
pub fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => {
            let ext = &name[i..];
            let n = ext.chars().count() - 1;
            if n <= 8 && ext[1..].chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
                ext
            } else {
                ""
            }
        }
        _ => "",
    }
}

/// `text` split into clusters that must stay together: a character and the zero-width marks
/// after it (a combining dot, a joiner), each with its measured width.
fn clusters(text: &str, width: &impl Fn(char) -> f32) -> Vec<(usize, usize, f32)> {
    let mut out: Vec<(usize, usize, f32)> = Vec::new();
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        let w = width(c);
        match out.last_mut() {
            Some(last) if columns(c) == 0.0 && !c.is_control() => {
                last.1 = end;
                last.2 += w;
            }
            _ => out.push((i, end, w)),
        }
    }
    out
}

/// `name` fitted into `budget` (measured by `width` per character). A name that fits comes back
/// unchanged (borrowed); a longer one loses its middle and keeps its start, its extension and a
/// few characters before the extension: "very-long-repor…final.pdf".
pub fn middle<'a>(name: &'a str, budget: f32, width: impl Fn(char) -> f32) -> Cow<'a, str> {
    let cl = clusters(name, &width);
    let total: f32 = cl.iter().map(|c| c.2).sum();
    if total <= budget + 0.01 {
        return Cow::Borrowed(name);
    }
    let room = budget - width(ELLIPSIS);
    if room <= 0.0 || cl.len() < 2 {
        return Cow::Owned(ELLIPSIS.to_string());
    }
    // The extension's clusters are kept whole when they leave the start some room.
    let ext = extension(name);
    let ext_start = name.len() - ext.len();
    let ext_w: f32 = cl.iter().filter(|c| c.0 >= ext_start).map(|c| c.2).sum();
    let keep_ext = !ext.is_empty() && ext_w <= room * 0.67;
    let stem_end = if keep_ext { cl.iter().position(|c| c.0 >= ext_start).unwrap_or(cl.len()) } else { cl.len() };
    let tail_room = if keep_ext { room - ext_w } else { room };
    // The start takes most of what is left (it names the thing); the end of the stem the rest.
    let head_room = tail_room * if keep_ext { 0.75 } else { 0.6 };
    let (mut head, mut used) = (0usize, 0.0f32);
    while head < stem_end && used + cl[head].2 <= head_room {
        used += cl[head].2;
        head += 1;
    }
    let mut tail = stem_end;
    let mut left = tail_room - used;
    while tail > head && cl[tail - 1].2 <= left {
        tail -= 1;
        left -= cl[tail].2;
    }
    // What the end could not use goes back to the start.
    while head < tail && cl[head].2 <= left {
        left -= cl[head].2;
        head += 1;
    }
    if head == 0 && head < tail {
        // Not even one character of the start fits: shorten the kept end instead.
        if cl[0].2 > room {
            return Cow::Owned(ELLIPSIS.to_string());
        }
        let mut l = room - cl[0].2;
        head = 1;
        tail = cl.len();
        while tail > head && cl[tail - 1].2 <= l {
            tail -= 1;
            l -= cl[tail].2;
        }
    }
    let front = name[..cl.get(head).map_or(name.len(), |c| c.0)].trim_end();
    let back = if tail < cl.len() { name[cl[tail].0..].trim_start() } else { "" };
    Cow::Owned(format!("{front}{ELLIPSIS}{back}"))
}

/// Lines `text` takes when wrapped at `line_w` the way GPUI wraps it: at the last break before
/// the edge (after a space or a hyphen, or around a wide character), else in the middle of a word.
pub fn wrapped_lines(text: &str, line_w: f32, width: impl Fn(char) -> f32) -> usize {
    let mut lines = 1;
    let mut w = 0.0f32;
    // Width since the last break opportunity on this line, if there is one.
    let mut since_break: Option<f32> = None;
    let mut prev: Option<char> = None;
    for c in text.chars() {
        let cw = width(c);
        let wide = columns(c) > 1.0 || prev.map_or(false, |p| columns(p) > 1.0);
        if prev.map_or(false, |p| p == ' ' || p == '-') || (wide && w > 0.0) {
            since_break = Some(0.0);
        }
        if w + cw > line_w + 0.01 && w > 0.0 && c != ' ' {
            lines += 1;
            w = match since_break {
                Some(rest) if rest < w => rest,
                _ => 0.0,
            };
            since_break = None;
        }
        w += cw;
        if let Some(s) = since_break.as_mut() {
            *s += cw;
        }
        prev = Some(c);
    }
    lines
}

/// `name` fitted into `lines` lines of `line_w` each (a grid label): the middle goes, as in
/// `middle`, until the wrapped result takes no more lines.
pub fn middle_lines<'a>(name: &'a str, line_w: f32, lines: usize, width: impl Fn(char) -> f32) -> Cow<'a, str> {
    if wrapped_lines(name, line_w, &width) <= lines {
        return Cow::Borrowed(name);
    }
    let mut budget = line_w * lines as f32;
    while budget > line_w {
        let s = middle(name, budget, &width);
        if wrapped_lines(&s, line_w, &width) <= lines {
            return Cow::Owned(s.into_owned());
        }
        budget -= line_w * 0.08;
    }
    Cow::Owned(middle(name, line_w, &width).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(name: &str, cols: f32) -> String {
        middle(name, cols, columns).into_owned()
    }

    fn width_of(s: &str) -> f32 {
        s.chars().map(columns).sum()
    }

    #[test]
    fn width_classes() {
        assert_eq!(Width::of(300.0), Width::Tiny);
        assert_eq!(Width::of(359.9), Width::Tiny);
        assert_eq!(Width::of(360.0), Width::Narrow);
        assert_eq!(Width::of(480.0), Width::Narrow);
        assert_eq!(Width::of(600.0), Width::Medium);
        assert_eq!(Width::of(960.0), Width::Wide);
        assert_eq!(Height::of(250.0), Height::Short);
        assert_eq!(Height::of(400.0), Height::Regular);
        assert!(Width::Tiny < Width::Narrow && Width::Medium < Width::Wide);
        assert!(cramped(200.0, 600.0) && cramped(600.0, 120.0) && !cramped(300.0, 250.0));
    }

    #[test]
    fn a_name_that_fits_is_untouched() {
        assert!(matches!(middle("notes.txt", 9.0, columns), Cow::Borrowed("notes.txt")));
        assert_eq!(fit("notes.txt", 40.0), "notes.txt");
    }

    #[test]
    fn the_middle_goes_and_the_extension_stays() {
        let s = fit("very-long-report-final.pdf", 25.0);
        assert_eq!(s, "very-long-repor…final.pdf");
        for budget in 6..26 {
            let s = fit("very-long-report-final.pdf", budget as f32);
            assert!(width_of(&s) <= budget as f32, "{budget}: {s}");
            assert!(s.contains(ELLIPSIS), "{budget}: {s}");
            assert!(s.starts_with('v'), "{budget}: {s}");
            if budget >= 7 {
                assert!(s.ends_with(".pdf"), "{budget}: {s}");
            }
        }
    }

    #[test]
    fn extensions() {
        assert_eq!(extension("a.tar.gz"), ".gz");
        assert_eq!(extension(".bashrc"), "");
        assert_eq!(extension("Makefile"), "");
        assert_eq!(extension("photo.JPEG"), ".JPEG");
        assert_eq!(extension("v1.2 final draft"), "");
        assert_eq!(extension("trailing."), "");
        assert_eq!(extension("rapor.ğüş"), ".ğüş");
    }

    #[test]
    fn names_without_extension_keep_both_ends() {
        let s = fit("a-folder-with-a-very-long-name", 14.0);
        assert!(width_of(&s) <= 14.0, "{s}");
        assert!(s.starts_with("a-fold"), "{s}");
        assert!(s.ends_with("name"), "{s}");
        let s = fit(".config-of-some-long-tool", 12.0);
        assert!(s.starts_with(".conf") && width_of(&s) <= 12.0, "{s}");
    }

    #[test]
    fn turkish_letters_are_one_column_each() {
        let name = "Çalışma_Raporu_Şubat_İstanbul_Ğüöçış.docx";
        let s = fit(name, 24.0);
        assert!(width_of(&s) <= 24.0, "{s}");
        assert!(s.starts_with("Çalışma"), "{s}");
        assert!(s.ends_with("ış.docx"), "{s}");
        assert_eq!(fit("İĞÜŞÖÇ.txt", 10.0), "İĞÜŞÖÇ.txt");
    }

    #[test]
    fn wide_characters_count_double_and_marks_stay_attached() {
        let s = fit("日本語のとても長いファイル名.png", 16.0);
        assert!(width_of(&s) <= 16.0, "{s}");
        assert!(s.starts_with("日本") && s.ends_with(".png"), "{s}");
        // i + combining dot above: never split from its base.
        let name = "i\u{307}i\u{307}i\u{307}i\u{307}i\u{307}i\u{307}i\u{307}i\u{307}.md";
        for budget in 4..12 {
            let s = fit(name, budget as f32);
            assert!(!s.contains("…\u{307}"), "{budget}: {s:?}");
            assert!(!s.starts_with('\u{307}'));
            assert!(width_of(&s) <= budget as f32, "{budget}: {s}");
        }
    }

    #[test]
    fn tiny_budgets_degrade_calmly() {
        assert_eq!(fit("document.pdf", 1.0), "…");
        assert_eq!(fit("document.pdf", 0.0), "…");
        let s = fit("document.pdf", 3.0);
        assert!(width_of(&s) <= 3.0 && s.contains(ELLIPSIS), "{s}");
        // An extension that would eat the name is not kept whole.
        let s = fit("a-name.markdown", 8.0);
        assert!(s.starts_with("a-") && width_of(&s) <= 8.0, "{s}");
    }

    #[test]
    fn wrapping_breaks_after_spaces_and_hyphens_else_anywhere() {
        assert_eq!(wrapped_lines("short", 10.0, columns), 1);
        assert_eq!(wrapped_lines("abcdefghijklmnopqrst", 10.0, columns), 2);
        assert_eq!(wrapped_lines("abcdefghijklmnopqrstu", 10.0, columns), 3);
        // "Quarterly-" then "financial-" then the rest: the hyphens waste the line ends.
        assert_eq!(wrapped_lines("Quarterly-financial-statements", 12.0, columns), 3);
        assert_eq!(wrapped_lines("one two three", 8.0, columns), 2);
        assert_eq!(wrapped_lines("日本語日本語", 6.0, columns), 2);
    }

    #[test]
    fn two_line_names_fit_after_wrapping() {
        for name in [
            "Quarterly-financial-statements-and-board-notes",
            "meeting notes from the planning offsite in Izmir.md",
            "Çalışma_Raporu_Şubat_İstanbul_Ğüöçış_Toplantı_Notları.docx",
            "release-candidate-build-artifacts-x86_64-linux-gnu.tar.gz",
            "日本語のとても長いファイル名のテスト.txt",
        ] {
            for line_w in [10.0, 14.0, 18.0, 24.0] {
                let s = middle_lines(name, line_w, 2, columns);
                assert!(wrapped_lines(&s, line_w, columns) <= 2, "{name} @ {line_w}: {s}");
                assert!(s.matches(ELLIPSIS).count() <= 1, "{name} @ {line_w}: {s}");
                let ext = extension(name);
                if !ext.is_empty() && line_w >= 14.0 {
                    assert!(s.ends_with(ext), "{name} @ {line_w}: {s}");
                }
            }
        }
        assert!(matches!(middle_lines("a short name.txt", 10.0, 2, columns), Cow::Borrowed(_)));
    }

    #[test]
    fn no_space_hugs_the_ellipsis() {
        let s = fit("my holiday photos from the beach.jpg", 20.0);
        assert!(!s.contains(" …") && !s.contains("… "), "{s}");
    }
}
