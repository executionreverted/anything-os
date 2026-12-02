//! 7x7 dot-matrix icons per file kind (same construction as the dock icons in os-shell).
use crate::fsops::Kind;
use gpui::{div, prelude::*, px, Div, Rgba};

fn bits(kind: Kind) -> [u8; 7] {
    match kind {
        Kind::Folder => [0b0000000, 0b1110000, 0b1111111, 0b1000001, 0b1000001, 0b1111111, 0b0000000],
        Kind::Text => [0b1111110, 0b1000010, 0b1011010, 0b1000010, 0b1011010, 0b1000010, 0b1111110],
        Kind::Image => [0b1111111, 0b1000001, 0b1000101, 0b1010001, 0b1111011, 0b1111111, 0b0000000],
        Kind::Code => [0b0000000, 0b0000000, 0b0100110, 0b1001001, 0b0110010, 0b0000000, 0b0000000],
        Kind::Archive => [0b1111111, 0b1111111, 0b1000001, 0b1011101, 0b1000001, 0b1111111, 0b0000000],
        Kind::Executable => [0b0000110, 0b0001100, 0b0011000, 0b0111110, 0b0001100, 0b0011000, 0b0110000],
        Kind::Other => [0b1111000, 0b1000100, 0b1000010, 0b1000010, 0b1000010, 0b1000010, 0b1111110],
    }
}

/// Draws the icon; unlit dots use `off` (pass a transparent color for none).
pub fn icon(kind: Kind, dot: f32, on: Rgba, off: Rgba) -> Div {
    let gap = (dot * 0.5).max(1.0);
    div().flex().flex_col().gap(px(gap)).children(bits(kind).into_iter().map(move |row| {
        div().flex().gap(px(gap)).children((0..7).rev().map(move |b| {
            div().size(px(dot)).rounded_full().bg(if row & (1 << b) != 0 { on } else { off })
        }))
    }))
}
