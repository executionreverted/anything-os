//! Visual language: Nothing (black and white, dot matrix, a single red) +
//! Teenage Engineering (chunky modules, numbered monospace labels, key-like buttons),
//! in a room with light: modules are smoked acrylic slabs over a dim achromatic field.
//!
//! `text`, `muted`, `faint`, `red` (the theme's `accent`), the fonts and `RADIUS` mirror the
//! shipped defaults in /etc/os/theme/theme.toml. Glass, field and motion tokens are not theme keys.
use gpui::{rgb, rgba, Rgba};

use crate::look::Tier;

pub fn bg() -> Rgba { rgb(0x000000) }
pub fn tile() -> Rgba { rgb(0x0f0f0f) }
pub fn tile_hover() -> Rgba { rgb(0x161616) }
pub fn edge() -> Rgba { rgb(0x1a1a1a) }
/// Hover / focus edge.
pub fn edge_lit() -> Rgba { rgb(0x333333) }
/// Keycap outline (tile index, small keys).
pub fn cap() -> Rgba { rgb(0x2a2a2a) }
/// Lit top edge of a module: a 1px line that reads as light catching a machined surface.
pub fn bevel() -> Rgba { rgba(0xffffff0d) }
pub fn key() -> Rgba { rgb(0x1d1d1d) }
pub fn key_hover() -> Rgba { rgb(0x262626) }
pub fn text() -> Rgba { rgb(0xf2f2f2) }
pub fn muted() -> Rgba { rgb(0x9a9da3) }
/// Decorative only: never the sole carrier of information.
pub fn faint() -> Rgba { rgb(0x5a5d63) }
pub fn dot_off() -> Rgba { rgb(0x1c1c1c) }
/// Unlit dots on a tile: visible enough to read as matrix texture.
pub fn dot_off_tile() -> Rgba { rgb(0x1f1f1f) }
pub fn peg() -> Rgba { rgb(0x161616) }
/// The single accent. It has exactly three meanings (the red ledger): NEEDS-YOU, KEY-DATUM,
/// DESTRUCTIVE. Every call site carries a `// red: <meaning>` tag.
pub fn red() -> Rgba { rgb(0xff2a1a) }
/// Changed or fresh matrix dots flash at full white for one beat over the f2f2f2 rest ink.
pub fn flash() -> Rgba { rgb(0xffffff) }

/// A material: translucent fill, 1 px edge, and a lit top bevel running left → right
/// (one key light at 11 o'clock, so the left end is brighter).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    pub fill: Rgba,
    pub fill_hover: Rgba,
    pub fill_dense: Rgba,
    pub edge: Rgba,
    pub edge_lit: Rgba,
    pub bevel_l: Rgba,
    pub bevel_r: Rgba,
    /// The ice tint, painted over the fill only while the agent is active.
    pub tint: Option<Rgba>,
}

/// G1 smoked acrylic: tiles (numbers, status, short labels). Fill α 0.72 on both tiers.
pub fn g1() -> Glass {
    Glass {
        fill: rgba(0x101113b8),
        fill_hover: rgba(0x141518c7),
        fill_dense: rgba(0x0f1012f0),
        edge: rgba(0xffffff12),
        edge_lit: rgba(0xffffff26),
        bevel_l: rgba(0xffffff2e),
        bevel_r: rgba(0xffffff0f),
        tint: None,
    }
}

/// G2: the surfaces the agent speaks through (dock, caption tab, chips, menus, @picker,
/// permission keys). α 0.74 + compositor blur on Full, α 0.92 on Lean. Ice only while the agent
/// listens, thinks or runs a tool.
pub fn g2(tier: Tier, agent_active: bool) -> Glass {
    let (fill, fill_hover) = match tier {
        Tier::Full => (rgba(0x16171abd), rgba(0x1b1c20c7)),
        Tier::Lean => (rgba(0x121315eb), rgba(0x17181beb)),
    };
    Glass {
        fill,
        fill_hover,
        fill_dense: fill,
        edge: rgba(0xffffff1a),
        edge_lit: rgba(0xffffff2e),
        bevel_l: rgba(0xffffff38),
        bevel_r: rgba(0xffffff14),
        tint: agent_active.then(|| rgba(0xd6e2f00f)),
    }
}

/// G3 lens: things that hold (the orb well, keycap wells). Its inner ring is `g3_ring()`.
pub fn g3() -> Glass {
    Glass {
        fill: rgba(0xffffff08),
        fill_hover: rgba(0xffffff0d),
        fill_dense: rgba(0xffffff08),
        edge: rgba(0xffffff1f),
        edge_lit: rgba(0xffffff33),
        bevel_l: rgba(0xffffff40),
        bevel_r: rgba(0xffffff00),
        tint: None,
    }
}

/// The G3 inner ring, inset 3 px. Drawn only on the stage plate (the double edge).
pub fn g3_ring() -> Rgba { rgba(0xffffff0d) }

/// CERAMIC: the single most important fact today, opt-in by the agent. Ink is `ceramic_ink()`.
pub fn ceramic() -> Glass {
    let fill = rgba(0xe8e8e6ff);
    Glass {
        fill,
        fill_hover: fill,
        fill_dense: fill,
        edge: rgba(0xffffffff),
        edge_lit: rgba(0xffffffff),
        bevel_l: rgba(0xffffffcc),
        bevel_r: rgba(0xffffffcc),
        tint: None,
    }
}

pub fn ceramic_ink() -> Rgba { rgb(0x111111) }

/// SOLID: prose, code, long tables and lists. Opaque, with the G1 edge and bevel.
pub fn solid() -> Rgba { rgba(0x0f0f0fff) }

/// SOLID as a material, for drawing code that takes a `Glass`.
pub fn solid_glass() -> Glass {
    Glass { fill: solid(), fill_hover: solid(), fill_dense: solid(), ..g1() }
}

/// The stage plate: solid, its only glass cue the G3 double edge.
pub fn plate() -> Rgba { rgba(0x0b0b0cff) }
/// Behind the detail view and the stage.
pub fn scrim() -> Rgba { rgba(0x0000008c) }

pub fn dot_off_glass() -> Rgba { rgba(0xffffff0f) }
pub fn dot_off_lens() -> Rgba { rgba(0xffffff0a) }
pub fn dot_off_ceramic() -> Rgba { rgba(0x0000001a) }
/// The Glyph strip (the active top bevel). No glow.
pub fn glyph() -> Rgba { rgba(0xf2f2f2e6) }
/// Hovered bevel: the uniform bevel on Lean, the peak of the pointer split on Full.
pub fn bevel_hover() -> Rgba { rgba(0xffffff4d) }

/// A drop shadow; it falls down-right from the 11 o'clock key light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub alpha: f32,
}

/// A G1 tile while it is dragged. On Lean the caller draws a 2 px offset quad instead.
pub fn shadow_drag(tier: Tier) -> Option<Shadow> {
    (tier == Tier::Full).then_some(Shadow { x: 3.0, y: 14.0, blur: 28.0, alpha: 0.55 })
}

/// The G2 island (Full only).
pub fn shadow_island(tier: Tier) -> Option<Shadow> {
    (tier == Tier::Full).then_some(Shadow { x: 4.0, y: 18.0, blur: 40.0, alpha: 0.45 })
}

/// The recessed G3 orb well (Full only).
pub fn shadow_well(tier: Tier) -> Option<Shadow> {
    (tier == Tier::Full).then_some(Shadow { x: 0.0, y: 4.0, blur: 10.0, alpha: 0.6 })
}

/// Glass keycap colours. Pressed keys drop the bevel and travel +1 px (tiles +2 px) on Full.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keycap {
    pub fill: Rgba,
    pub fill_pressed: Rgba,
    pub edge: Rgba,
    pub bevel: Rgba,
}

pub fn keycap() -> Keycap {
    Keycap { fill: rgba(0xffffff0d), fill_pressed: rgba(0xffffff05), edge: rgba(0xffffff1a), bevel: rgba(0xffffff33) }
}

/// Capsule segment rows (6×3 px, gap 3): the current, past and future segment.
pub fn segment_current() -> Rgba { rgb(0xf2f2f2) }
pub fn segment_past() -> Rgba { rgba(0xf2f2f280) }
pub fn segment_future() -> Rgba { rgba(0xffffff26) }

pub fn mono() -> &'static str {
    if cfg!(windows) { "Consolas" } else { "JetBrains Mono" }
}

pub fn sans() -> &'static str {
    if cfg!(windows) { "Segoe UI" } else { "Inter" }
}

/// tone -> color. Color only when it carries meaning: the tile's key datum (bad/warn/accent) is red, the rest are grays.
pub fn tone(t: &str) -> Rgba {
    match t {
        "bad" | "warn" | "accent" => red(), // red: KEY-DATUM
        "muted" => muted(),
        _ => text(),
    }
}

/// Type scale. Everything uses one of these roles.
pub mod size {
    /// LABEL: mono, uppercase.
    pub const LABEL: f32 = 10.0;
    /// BODY: sans.
    pub const BODY: f32 = 14.0;
    /// LEAD: sans (large text, small headings).
    pub const LEAD: f32 = 17.0;
    /// TITLE: sans, `FontWeight::MEDIUM` (headings).
    pub const TITLE: f32 = 24.0;
}

/// Large figures (the `Display` component).
pub const DISPLAY: f32 = 48.0;
/// The one big figure of a view.
pub const HERO: f32 = 88.0;

/// Module corner radius (tiles, menus, trays).
pub const RADIUS: f32 = 16.0;
/// The detail panel.
pub const RADIUS_PANEL: f32 = 20.0;
/// The dock body and the stage plate.
pub const RADIUS_BODY: f32 = 24.0;
/// Keys at 44–48 px.
pub const RADIUS_KEY: f32 = 12.0;
/// Keys at 22 px.
pub const RADIUS_KEY_SMALL: f32 = 6.0;
/// The tile index keycap.
pub const RADIUS_INDEX: f32 = 4.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(c: Rgba) -> u32 {
        let b = |v: f32| (v * 255.0).round() as u32;
        b(c.r) << 24 | b(c.g) << 16 | b(c.b) << 8 | b(c.a)
    }

    fn hexes(g: Glass) -> [u32; 7] {
        [g.fill, g.fill_hover, g.fill_dense, g.edge, g.edge_lit, g.bevel_l, g.bevel_r].map(hex)
    }

    #[test]
    fn g1() {
        let g = super::g1();
        assert_eq!(hexes(g), [0x101113b8, 0x141518c7, 0x0f1012f0, 0xffffff12, 0xffffff26, 0xffffff2e, 0xffffff0f]);
        assert!((g.fill.a - 0.72).abs() < 0.005);
        assert_eq!(g.tint, None);
    }

    #[test]
    fn g2_by_tier_and_agent() {
        let full = g2(Tier::Full, false);
        assert_eq!(hex(full.fill), 0x16171abd);
        assert_eq!(hex(full.fill_hover), 0x1b1c20c7);
        assert!((full.fill.a - 0.74).abs() < 0.005);
        let lean = g2(Tier::Lean, false);
        assert_eq!(hex(lean.fill), 0x121315eb);
        assert_eq!(hex(lean.fill_hover), 0x17181beb);
        assert!((lean.fill.a - 0.92).abs() < 0.005);
        for g in [full, lean] {
            assert_eq!(hexes(g)[3..], [0xffffff1a, 0xffffff2e, 0xffffff38, 0xffffff14]);
            assert_eq!(g.tint, None);
        }
        assert_eq!(g2(Tier::Lean, true).tint.map(hex), Some(0xd6e2f00f));
    }

    #[test]
    fn g3_ceramic_plate_solid() {
        assert_eq!(hexes(g3()), [0xffffff08, 0xffffff0d, 0xffffff08, 0xffffff1f, 0xffffff33, 0xffffff40, 0xffffff00]);
        assert_eq!(hex(g3_ring()), 0xffffff0d);
        let c = ceramic();
        assert_eq!((hex(c.fill), hex(c.edge), hex(c.bevel_l), hex(c.bevel_r)), (0xe8e8e6ff, 0xffffffff, 0xffffffcc, 0xffffffcc));
        assert_eq!(hex(ceramic_ink()), 0x111111ff);
        assert_eq!(hex(plate()), 0x0b0b0cff);
        assert_eq!(hex(solid()), 0x0f0f0fff);
        assert_eq!(hexes(solid_glass())[3..], hexes(super::g1())[3..]);
        assert_eq!(hex(scrim()), 0x0000008c);
    }

    #[test]
    fn ink_and_dots() {
        assert_eq!(hex(text()), 0xf2f2f2ff);
        assert_eq!(hex(muted()), 0x9a9da3ff);
        assert_eq!(hex(faint()), 0x5a5d63ff);
        assert_eq!(hex(red()), 0xff2a1aff);
        assert_eq!(hex(flash()), 0xffffffff);
        assert_eq!(hex(glyph()), 0xf2f2f2e6);
        assert_eq!([dot_off_glass(), dot_off_lens(), dot_off_ceramic()].map(hex), [0xffffff0f, 0xffffff0a, 0x0000001a]);
    }

    #[test]
    fn no_hue_outside_red_and_ice() {
        let near_gray = |c: Rgba| (c.r - c.b).abs() <= 0.04 && (c.g - c.b).abs() <= 0.04;
        for g in [super::g1(), g2(Tier::Full, false), g2(Tier::Lean, false), g3(), ceramic()] {
            for c in [g.fill, g.fill_hover, g.fill_dense, g.edge, g.edge_lit, g.bevel_l, g.bevel_r] {
                assert!(near_gray(c), "{c:?}");
            }
        }
        for c in [text(), flash(), glyph(), dot_off_glass(), dot_off_lens(), dot_off_ceramic(), solid(), plate()] {
            assert!(near_gray(c), "{c:?}");
        }
    }
}
