//! 5x7 dot-matrix font (Nothing style) for digits and a few symbols.
//! `supports` returns false for text with unsupported characters; callers fall back to regular text.
use gpui::{div, prelude::*, px, AnyElement, Rgba};

fn glyph(c: char) -> Option<[u8; 7]> {
    Some(match c {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        '%' => [0b11000, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b00011],
        '°' => [0b01100, 0b10010, 0b10010, 0b01100, 0b00000, 0b00000, 0b00000],
        '.' | ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        '-' | '−' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        ' ' => [0; 7],
        _ => return None,
    })
}

/// Can the whole text be drawn as dot matrix?
pub fn supports(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= 8 && text.chars().all(|c| glyph(c).is_some())
}

/// Draws text as dot matrix. `dot` is the dot diameter in px; unlit dots use the `off` color.
pub fn dot_text(text: &str, dot: f32, on: Rgba, off: Rgba) -> AnyElement {
    let gap = (dot * 0.45).max(1.0);
    div()
        .flex()
        .gap(px(dot * 1.6))
        .children(text.chars().filter_map(glyph).map(move |rows| {
            div().flex().flex_col().gap(px(gap)).children(rows.into_iter().map(move |row| {
                div().flex().gap(px(gap)).children((0..5).rev().map(move |bit| {
                    let lit = row & (1 << bit) != 0;
                    div().size(px(dot)).rounded_full().bg(if lit { on } else { off })
                }))
            }))
        }))
        .into_any_element()
}

/// Like `dot_text`, but dots that were off in `prev` and are on now are drawn `hot` (the "the machine
/// just wrote this" flash for changed values). Characters are compared position by position.
pub fn dot_text_diff(text: &str, prev: Option<&str>, dot: f32, on: Rgba, off: Rgba, hot: Rgba) -> AnyElement {
    let gap = (dot * 0.45).max(1.0);
    let prev_rows: Vec<Option<[u8; 7]>> = prev.map(|p| p.chars().map(glyph).collect()).unwrap_or_default();
    div()
        .flex()
        .gap(px(dot * 1.6))
        .children(text.chars().filter_map(glyph).enumerate().map(move |(ci, rows)| {
            let before = if prev.is_some() { prev_rows.get(ci).copied().flatten().unwrap_or([0; 7]) } else { rows };
            div().flex().flex_col().gap(px(gap)).children(rows.into_iter().enumerate().map(move |(ri, row)| {
                div().flex().gap(px(gap)).children((0..5).rev().map(move |bit| {
                    let lit = row & (1 << bit) != 0;
                    let was = before[ri] & (1 << bit) != 0;
                    div().size(px(dot)).rounded_full().bg(if lit && !was { hot } else if lit { on } else { off })
                }))
            }))
        }))
        .into_any_element()
}

/// Width in px of `chars` dot-matrix characters at a given dot size (for fitting values into tiles).
pub fn width_for(chars: usize, dot: f32) -> f32 {
    let gap = (dot * 0.45).max(1.0);
    chars as f32 * (5.0 * dot + 4.0 * gap) + chars.saturating_sub(1) as f32 * dot * 1.6
}
