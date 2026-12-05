//! 5×7 dot-matrix font (Nothing style) for digits, A–Z, Turkish capitals and a few symbols, plus
//! 9×9 dot icons.
//!
//! Letters carry room for diacritics: text containing a letter is drawn on a 10-row cell (an
//! accent row, a gap row, the 7 body rows and a cedilla row), so every word label has the same
//! height whether or not it has a Ç Ğ İ Ö Ş Ü. Text without letters (numbers, clocks) keeps the
//! plain 7 rows. Only capitals exist: lowercase text folds onto them, so callers pass sentence
//! case as is (Turkish İ keeps its dot; i and ı draw as I). `supports` returns false for text with any other character; callers
//! then fall back to regular text.
use gpui::{div, prelude::*, px, AnyElement, Rgba};

/// Rows of a glyph cell: accent, gap, body 0..7, cedilla.
const TALL: usize = 10;
/// Index of the first body row in a tall cell.
const BODY: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Glyph {
    top: u8,
    body: [u8; 7],
    bottom: u8,
}

const fn plain(body: [u8; 7]) -> Glyph {
    Glyph { top: 0, body, bottom: 0 }
}

const fn accent(top: u8, base: Glyph) -> Glyph {
    Glyph { top, ..base }
}

const fn cedilla(base: Glyph) -> Glyph {
    Glyph { bottom: 0b00100, ..base }
}

const C: Glyph = plain([0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110]);
const G: Glyph = plain([0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111]);
const I: Glyph = plain([0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]);
const O: Glyph = plain([0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]);
const S: Glyph = plain([0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110]);
const U: Glyph = plain([0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]);
const DOT: u8 = 0b00100;
const DIAERESIS: u8 = 0b01010;
/// The breve of Ğ as one dot row: a bar, the usual Turkish LED-sign form.
const BREVE: u8 = 0b01110;

fn glyph(c: char) -> Option<Glyph> {
    glyph_caps(fold(c))
}

/// The font has capitals only, so lowercase text folds onto them (i and ı draw as I; İ keeps its dot).
fn fold(c: char) -> char {
    match c {
        'i' | 'ı' => 'I',
        'ç' => 'Ç',
        'ğ' => 'Ğ',
        'ö' => 'Ö',
        'ş' => 'Ş',
        'ü' => 'Ü',
        c => c.to_ascii_uppercase(),
    }
}

fn glyph_caps(c: char) -> Option<Glyph> {
    Some(match c {
        '0' => plain([0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110]),
        '1' => plain([0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
        '2' => plain([0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111]),
        '3' => plain([0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110]),
        '4' => plain([0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010]),
        '5' => plain([0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110]),
        '6' => plain([0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110]),
        '7' => plain([0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000]),
        '8' => plain([0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110]),
        '9' => plain([0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100]),
        'A' => plain([0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
        'B' => plain([0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110]),
        'C' => C,
        'D' => plain([0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100]),
        'E' => plain([0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111]),
        'F' => plain([0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000]),
        'G' => G,
        'H' => plain([0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
        'I' => I,
        'J' => plain([0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100]),
        'K' => plain([0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001]),
        'L' => plain([0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111]),
        'M' => plain([0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001]),
        'N' => plain([0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001]),
        'O' => O,
        'P' => plain([0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000]),
        'Q' => plain([0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101]),
        'R' => plain([0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001]),
        'S' => S,
        'T' => plain([0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100]),
        'U' => U,
        'V' => plain([0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100]),
        'W' => plain([0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010]),
        'X' => plain([0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001]),
        'Y' => plain([0b10001, 0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100]),
        'Z' => plain([0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111]),
        'Ç' => cedilla(C),
        'Ğ' => accent(BREVE, G),
        'İ' => accent(DOT, I),
        'Ö' => accent(DIAERESIS, O),
        'Ş' => cedilla(S),
        'Ü' => accent(DIAERESIS, U),
        ':' => plain([0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000]),
        '%' => plain([0b11000, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b00011]),
        '°' => plain([0b01100, 0b10010, 0b10010, 0b01100, 0b00000, 0b00000, 0b00000]),
        '.' | ',' => plain([0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100]),
        '-' | '−' => plain([0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000]),
        '+' => plain([0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000]),
        '/' => plain([0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000]),
        '!' => plain([0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100]),
        '?' => plain([0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100]),
        '→' => plain([0b00000, 0b00100, 0b00010, 0b11111, 0b00010, 0b00100, 0b00000]),
        '×' => plain([0b00000, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b00000]),
        '~' => plain([0b00000, 0b00000, 0b01000, 0b10101, 0b00010, 0b00000, 0b00000]),
        ' ' => plain([0; 7]),
        _ => return None,
    })
}

/// Text with a letter uses the tall cell (room for diacritics); everything else the 7 body rows.
fn tall(text: &str) -> bool {
    text.chars().any(char::is_alphabetic)
}

/// The rows of `g` as drawn: the full tall cell, or only the body.
fn rows(g: Glyph, tall: bool) -> Vec<u8> {
    if !tall {
        return g.body.to_vec();
    }
    let mut out = vec![0; TALL];
    out[0] = g.top;
    out[BODY..BODY + 7].copy_from_slice(&g.body);
    out[TALL - 1] = g.bottom;
    out
}

/// The 7 body rows of a character (bit 4 is the leftmost dot), for drawing it on another grid (the orb).
pub fn body_rows(c: char) -> Option<[u8; 7]> {
    glyph(c).map(|g| g.body)
}

/// The dot reveal: which columns of a `cols`-wide dot grid are lit at progress `t` (0..1) of a sweep
/// travelling `dir` (> 0: left to right, < 0: right to left), as a row mask with the leftmost column
/// in bit `cols - 1` (the glyph rows' convention). Columns light one by one, a whole column at a time,
/// so a glyph or label arrives as dots switching on in the direction of travel, never as a fade.
pub fn sweep(cols: usize, t: f32, dir: f32) -> u32 {
    let cols = cols.min(31);
    let lit = (t.clamp(0.0, 1.0) * cols as f32).round() as usize;
    let full = (1u32 << cols) - 1;
    let left = full & !(full >> lit.min(cols));
    if dir < 0.0 {
        // The same count from the right.
        (1u32 << lit.min(cols)) - 1
    } else {
        left
    }
}

/// Rows of a glyph with only the columns `sweep` has reached lit.
pub fn sweep_rows<const R: usize>(rows: [u8; R], cols: usize, t: f32, dir: f32) -> [u8; R] {
    let mask = sweep(cols, t, dir) as u8;
    rows.map(|r| r & mask)
}

/// Can the whole text be drawn as dot matrix?
pub fn supports(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= 8 && text.chars().all(|c| glyph(c).is_some())
}

/// Draws text as dot matrix. `dot` is the dot diameter in px; unlit dots use the `off` color.
pub fn dot_text(text: &str, dot: f32, on: Rgba, off: Rgba) -> AnyElement {
    dot_text_diff(text, None, 1.0, dot, on, off, on)
}

/// Like `dot_text`, but dots that were off in `prev` and are on now are drawn `hot` (the "the machine
/// just wrote this" flash for changed values). Characters are compared position by position.
/// `roll` (0..1, from the host's DATA spring) rolls each changed character in by whole dot rows,
/// like an odometer: the old glyph leaves, one blank row passes, the new glyph arrives (upward when
/// the number grew, downward when it shrank); rows of the new glyph are `hot` while they roll.
pub fn dot_text_diff(text: &str, prev: Option<&str>, roll: f32, dot: f32, on: Rgba, off: Rgba, hot: Rgba) -> AnyElement {
    let gap = (dot * 0.45).max(1.0);
    let tall = tall(text);
    let before: Option<Vec<Vec<u8>>> = prev.map(|p| p.chars().map(|c| glyph(c).map_or_else(Vec::new, |g| rows(g, tall))).collect());
    let down = prev.and_then(|p| Some((number(p)?, number(text)?))).is_some_and(|(a, b)| b < a);
    div()
        .flex()
        .gap(px(dot * 1.6))
        .children(text.chars().filter_map(glyph).enumerate().map(move |(ci, g)| {
            let now = rows(g, tall);
            let was = match &before {
                Some(b) => b.get(ci).cloned().unwrap_or_default(),
                None => now.clone(),
            };
            let shown = roll_rows(&was, &now, roll, down);
            div().flex().flex_col().gap(px(gap)).children(shown.into_iter().enumerate().map(move |(ri, (row, rolling_in))| {
                let was_row = was.get(ri).copied().unwrap_or(0);
                div().flex().gap(px(gap)).children((0..5).rev().map(move |bit| {
                    let lit = row & (1 << bit) != 0;
                    let fresh = lit && (rolling_in || was_row & (1 << bit) == 0);
                    div().size(px(dot)).rounded_full().bg(if fresh { hot } else if lit { on } else { off })
                }))
            }))
        }))
        .into_any_element()
}

/// A plain number (digits, one sign, one point or comma, spaces), for the roll direction.
fn number(text: &str) -> Option<f64> {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).map(|c| if c == ',' { '.' } else { c }).collect();
    t.parse().ok()
}

/// The rows a character shows while it rolls from `was` to `now`: a strip of the old glyph, one
/// blank row and the new glyph, scrolled by whole rows. Each row says whether it belongs to the
/// incoming glyph. A character that did not change (or a finished roll) shows `now` as is.
fn roll_rows(was: &[u8], now: &[u8], roll: f32, down: bool) -> Vec<(u8, bool)> {
    let n = now.len();
    let changed = was.iter().copied().chain(std::iter::repeat(0)).take(n).ne(now.iter().copied());
    let shift = ((roll.clamp(0.0, 1.0) * (n + 1) as f32).round() as usize).min(n + 1);
    if !changed || shift == n + 1 {
        return now.iter().map(|r| (*r, false)).collect();
    }
    let old = |i: usize| was.get(i).copied().unwrap_or(0);
    (0..n)
        .map(|ri| {
            // Upward the strip is [old, blank, new] read from `shift`; downward [new, blank, old]
            // read from `n + 1 - shift`.
            let k = if down { ri + n + 1 - shift } else { ri + shift };
            if k == n {
                return (0, false);
            }
            let (from_new, i) = if k < n { (down, k) } else { (!down, k - n - 1) };
            if from_new {
                (now[i], true)
            } else {
                (old(i), false)
            }
        })
        .collect()
}

/// Width in px of `chars` dot-matrix characters at a given dot size (for fitting values into tiles).
pub fn width_for(chars: usize, dot: f32) -> f32 {
    let gap = (dot * 0.45).max(1.0);
    chars as f32 * (5.0 * dot + 4.0 * gap) + chars.saturating_sub(1) as f32 * dot * 1.6
}

/// Height in px of `text` drawn at a given dot size.
pub fn height_for(text: &str, dot: f32) -> f32 {
    let gap = (dot * 0.45).max(1.0);
    let n = if tall(text) { TALL } else { 7 } as f32;
    n * dot + (n - 1.0) * gap
}

/// A 9×9 dot icon. Each row's bit 8 is the leftmost dot.
pub fn dot_icon(rows: [u16; 9], dot: f32, on: Rgba, off: Rgba) -> AnyElement {
    let gap = (dot * 0.45).max(1.0);
    div()
        .flex()
        .flex_col()
        .gap(px(gap))
        .children(rows.into_iter().map(move |row| {
            div().flex().gap(px(gap)).children((0..9).rev().map(move |bit| {
                div().size(px(dot)).rounded_full().bg(if row & (1 << bit) != 0 { on } else { off })
            }))
        }))
        .into_any_element()
}

/// A prompt and a cursor.
pub const TERMINAL: [u16; 9] = [
    0b000000000,
    0b000000000,
    0b010000000,
    0b001000000,
    0b000100000,
    0b001000000,
    0b010011110,
    0b000000000,
    0b000000000,
];

/// A folder.
pub const FILES: [u16; 9] = [
    0b000000000,
    0b111100000,
    0b100011111,
    0b100000001,
    0b100000001,
    0b100000001,
    0b100000001,
    0b111111111,
    0b000000000,
];

/// Three faders.
pub const SETTINGS: [u16; 9] = [
    0b010010010,
    0b010010010,
    0b111010010,
    0b010010111,
    0b010010010,
    0b010111010,
    0b010010010,
    0b010010010,
    0b010010010,
];

/// A globe.
pub const BROWSER: [u16; 9] = [
    0b001111100,
    0b010010010,
    0b100010001,
    0b100010001,
    0b111111111,
    0b100010001,
    0b100010001,
    0b010010010,
    0b001111100,
];

/// The orb: a ring of dots around a lit centre.
pub const AGENT: [u16; 9] = [
    0b000111000,
    0b011000110,
    0b010000010,
    0b100000001,
    0b100010001,
    0b100000001,
    0b010000010,
    0b011000110,
    0b000111000,
];

/// A frame with the sun and a hill (the image viewer).
pub const VIEWER: [u16; 9] = [
    0b111111111,
    0b100000001,
    0b100000101,
    0b100000001,
    0b100100001,
    0b101010001,
    0b110001011,
    0b100000101,
    0b111111111,
];

/// A trace with one beat (the system monitor).
pub const MONITOR: [u16; 9] = [
    0b000000000,
    0b000100000,
    0b000100000,
    0b000110000,
    0b111010011,
    0b000011100,
    0b000001000,
    0b000001000,
    0b000000000,
];

/// A platter on its spindle with the head arm (the storage manager).
pub const DISK: [u16; 9] = [
    0b001111100,
    0b010000010,
    0b100000001,
    0b100000001,
    0b100010001,
    0b100000101,
    0b100000011,
    0b010000010,
    0b001111100,
];

/// Stacked layers, widest at the bottom (the local models).
pub const MODELS: [u16; 9] = [
    0b000000000,
    0b000111000,
    0b000000000,
    0b001111100,
    0b000000000,
    0b011111110,
    0b000000000,
    0b111111111,
    0b000000000,
];

/// A strip of film cut in two, its sprocket rows above and below (the video editor).
pub const CUT: [u16; 9] = [
    0b111101111,
    0b101101101,
    0b111101111,
    0b100101001,
    0b100101001,
    0b100101001,
    0b111101111,
    0b101101101,
    0b111101111,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sweep_lights_columns_in_the_direction_of_travel() {
        assert_eq!(sweep(7, 0.0, 1.0), 0);
        assert_eq!(sweep(7, 1.0, 1.0), 0b1111111);
        assert_eq!(sweep(7, 1.0, -1.0), 0b1111111);
        // Going right, the leftmost columns light first; going left, the rightmost.
        assert_eq!(sweep(7, 2.0 / 7.0, 1.0), 0b1100000);
        assert_eq!(sweep(7, 2.0 / 7.0, -1.0), 0b0000011);
        // Never backwards while t grows.
        let mut last = 0;
        for i in 0..=20 {
            let m = sweep(7, i as f32 / 20.0, 1.0);
            assert_eq!(m & last, last);
            last = m;
        }
        assert_eq!(sweep_rows([0b1010101, 0b1111111], 7, 3.0 / 7.0, 1.0), [0b1010000, 0b1110000]);
    }

    const SET: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZÇĞİÖŞÜ:%°.,-−+/!?→×~ ";

    #[test]
    fn every_character_has_a_glyph_within_5_columns() {
        for c in SET.chars() {
            let g = glyph(c).unwrap_or_else(|| panic!("no glyph for {c:?}"));
            for row in rows(g, true) {
                assert!(row < 32, "{c:?} row {row:#b} is wider than 5 dots");
            }
        }
    }

    #[test]
    fn every_visible_character_lights_a_dot_and_letters_are_distinct() {
        let visible: Vec<char> = SET.chars().filter(|c| !matches!(c, ' ' | ',' | '−')).collect();
        for (i, a) in visible.iter().enumerate() {
            assert!(rows(glyph(*a).unwrap(), true).iter().any(|r| *r != 0), "{a:?} is blank");
            for b in &visible[i + 1..] {
                assert_ne!(glyph(*a), glyph(*b), "{a:?} and {b:?} look the same");
            }
        }
    }

    #[test]
    fn dotted_and_dotless_i_differ_only_by_the_dot() {
        let (dotted, dotless) = (glyph('İ').unwrap(), glyph('I').unwrap());
        assert_ne!(dotted, dotless);
        assert_eq!(dotted.body, dotless.body);
        assert_eq!((dotted.top, dotless.top), (DOT, 0));
    }

    #[test]
    fn turkish_capitals_keep_their_base_letter() {
        for (marked, base) in [('Ç', 'C'), ('Ğ', 'G'), ('İ', 'I'), ('Ö', 'O'), ('Ş', 'S'), ('Ü', 'U')] {
            let (m, b) = (glyph(marked).unwrap(), glyph(base).unwrap());
            assert_eq!(m.body, b.body, "{marked}");
            assert!(m.top != 0 || m.bottom != 0, "{marked} has no mark");
        }
        assert_eq!(glyph('Ç').unwrap().bottom, glyph('Ş').unwrap().bottom);
        assert_ne!(glyph('Ğ').unwrap().top, glyph('Ö').unwrap().top);
    }

    #[test]
    fn accent_and_body_never_touch() {
        for c in SET.chars().filter(|c| c.is_alphabetic()) {
            assert_eq!(rows(glyph(c).unwrap(), true)[1], 0, "{c:?}");
        }
    }

    #[test]
    fn supports_sentence_case_by_folding_onto_capitals() {
        assert!(supports("BİLGİ"));
        assert!(supports("ŞUBAT"));
        assert!(supports("~12%"));
        assert!(supports("1 → 2"));
        assert!(supports("Bilgi"));
        assert!(supports("i"));
        assert_eq!(glyph('b'), glyph('B'));
        assert_eq!(glyph('ş'), glyph('Ş'));
        assert!(!supports("é"));
        assert!(!supports(""));
        assert!(!supports("TOO LONG!"));
    }

    #[test]
    fn words_are_tall_numbers_are_not() {
        assert_eq!(rows(glyph('1').unwrap(), tall("12:30")).len(), 7);
        assert_eq!(rows(glyph('1').unwrap(), tall("1 OK")).len(), TALL);
        assert_eq!(height_for("12:30", 2.0), 7.0 * 2.0 + 6.0 * 1.0);
        assert_eq!(height_for("ON", 2.0), 10.0 * 2.0 + 9.0 * 1.0);
    }

    #[test]
    fn icons_are_9_dots_wide() {
        for icon in [TERMINAL, FILES, SETTINGS, BROWSER, AGENT, VIEWER, MONITOR, MODELS] {
            assert!(icon.iter().all(|r| *r < 512));
            assert!(icon.iter().any(|r| *r != 0));
        }
    }

    #[test]
    fn roll_scrolls_whole_rows_from_old_to_new() {
        let (was, now) = (rows(glyph('1').unwrap(), false), rows(glyph('2').unwrap(), false));
        let bits = |v: Vec<(u8, bool)>| v.into_iter().map(|r| r.0).collect::<Vec<_>>();
        assert_eq!(bits(roll_rows(&was, &now, 0.0, false)), was);
        assert_eq!(bits(roll_rows(&was, &now, 1.0, false)), now);
        // Halfway up: the old glyph's bottom, the blank row, the new glyph's top.
        let mid = roll_rows(&was, &now, 0.5, false);
        assert_eq!(mid[0], (was[4], false));
        assert_eq!(mid[3], (0, false));
        assert_eq!(mid[4], (now[0], true));
        // Downward the new glyph enters from the top, its bottom rows first.
        let down = roll_rows(&was, &now, 0.5, true);
        assert_eq!(down[0], (now[4], true));
        assert_eq!(down[3], (0, false));
        assert_eq!(down[6], (was[2], false));
        // An unchanged character never moves.
        assert_eq!(bits(roll_rows(&now, &now, 0.3, false)), now);
    }

    #[test]
    fn roll_direction_follows_the_value() {
        assert_eq!(number("1 204,5"), Some(1204.5));
        assert_eq!(number("-3"), Some(-3.0));
        assert_eq!(number("12:30"), None);
    }
}
