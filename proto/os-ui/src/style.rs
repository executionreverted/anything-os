//! Visual language: Nothing (black and white, dot matrix, a single red) +
//! Teenage Engineering (chunky modules, numbered monospace labels, key-like buttons).
use gpui::{rgb, Rgba};

pub fn bg() -> Rgba { rgb(0x000000) }
pub fn tile() -> Rgba { rgb(0x0f0f0f) }
pub fn tile_hover() -> Rgba { rgb(0x161616) }
pub fn edge() -> Rgba { rgb(0x1a1a1a) }
/// Hover / focus edge.
pub fn edge_lit() -> Rgba { rgb(0x333333) }
/// Keycap outline (tile index, small keys).
pub fn cap() -> Rgba { rgb(0x2a2a2a) }
/// Lit top edge of a module: a 1px line that reads as light catching a machined surface.
pub fn bevel() -> Rgba { gpui::rgba(0xffffff0d) }
pub fn key() -> Rgba { rgb(0x1d1d1d) }
pub fn key_hover() -> Rgba { rgb(0x262626) }
pub fn text() -> Rgba { rgb(0xf2f2f2) }
pub fn muted() -> Rgba { rgb(0x8a8a8a) }
pub fn faint() -> Rgba { rgb(0x4a4a4a) }
pub fn dot_off() -> Rgba { rgb(0x1c1c1c) }
/// Unlit dots on a tile: visible enough to read as matrix texture.
pub fn dot_off_tile() -> Rgba { rgb(0x1f1f1f) }
pub fn peg() -> Rgba { rgb(0x161616) }
pub fn red() -> Rgba { rgb(0xff2a1a) }

pub fn mono() -> &'static str {
    if cfg!(windows) { "Consolas" } else { "JetBrains Mono" }
}

pub fn sans() -> &'static str {
    if cfg!(windows) { "Segoe UI" } else { "Inter" }
}

/// tone -> color. Color only when it carries meaning: warnings/errors and accent are red, the rest are grays.
pub fn tone(t: &str) -> Rgba {
    match t {
        "bad" | "warn" | "accent" => red(),
        "muted" => muted(),
        _ => text(),
    }
}

/// Type scale. Everything uses one of these five roles.
pub mod size {
    /// LABEL: mono, uppercase.
    pub const LABEL: f32 = 10.0;
    /// BODY: sans.
    pub const BODY: f32 = 14.0;
    /// LEAD: sans (large text, small headings).
    pub const LEAD: f32 = 17.0;
    /// TITLE: sans (headings).
    pub const TITLE: f32 = 24.0;
}

/// Module corner radius (tiles, menus, trays).
pub const RADIUS: f32 = 16.0;
