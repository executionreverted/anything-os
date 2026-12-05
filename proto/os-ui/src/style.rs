//! Visual language: Paper Instrument. The desktop is a light instrument panel (Teenage Engineering):
//! warm paper surfaces, graphite ink, 1 px seams between modules, mono labels that carry real data, and
//! colour only where it has a job: orange is the action / the active thing, blue is the agent (its
//! presence and the text it wrote), red is only NEEDS-YOU (plus the key datum and destructive keys, the
//! red ledger). Instrument Grid: tiles sit on a visible column grid, share one panel colour (`cell`, tinted
//! only by state), and print their figures in tabular sans (`tabular`); the 7×7 dot glyphs are kept for
//! live timer and counter readouts. Tiles and workspaces may own one hue from the plate ring (`Plate`):
//! on a tile it is only the square hue chip in its header.
//!
//! Three themes share one token table (`Tokens`): Paper (default, light), Graphite (its dark variant,
//! never black) and Signal (graphite with acid poster blocks). The theme comes from settings.json
//! `"theme"` (look.rs) and every function here reads it, so call sites stay theme-free.
//!
//! `text`, `muted`, `faint`, `red` (the theme's `accent`), the fonts and `RADIUS` mirror the
//! shipped defaults in /etc/os/theme/theme.toml (os-theme renders everything outside the GPUI apps).
use gpui::{rgb, rgba, Hsla, Rgba};

use crate::look::{self, Theme, Tier};

/// One theme's colours, as 0xRRGGBB. Every text pair used on these surfaces is checked against WCAG
/// in the tests below: body ink ≥ 4.5:1, labels (`faint`) ≥ 3:1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tokens {
    /// L0: the desk (the field behind everything, sunken wells inside a window).
    pub desk: u32,
    /// L1: tiles and app window bodies.
    pub panel: u32,
    /// L2: raised surfaces (the Island, menus, dropdowns, cards inside a window).
    pub raised: u32,
    /// L3: keys and wells.
    pub well: u32,
    pub well_hover: u32,
    /// The 1 px seam between modules, and its hover / focus state.
    pub seam: u32,
    pub seam_lit: u32,
    /// Keycap outlines.
    pub cap: u32,
    /// Ink levels: body, secondary, labels.
    pub ink: u32,
    pub ink2: u32,
    pub ink3: u32,
    /// Unlit matrix dots on a tile.
    pub dot_off: u32,
    /// Action / active: a fill (with `action_ink` on it) and a text-safe tone of it.
    pub action: u32,
    pub action_ink: u32,
    pub action_text: u32,
    /// The agent: presence fills and marks, and a text-safe tone for what it wrote.
    pub agent: u32,
    pub agent_text: u32,
    /// NEEDS-YOU / destructive / the key datum (the red ledger).
    pub needs: u32,
    /// A healthy state (fills only, never text).
    pub ok: u32,
    /// The theme's opposite slab (the old ceramic): one important fact, opt-in by the agent.
    pub slab: u32,
    pub slab_ink: u32,
    /// The shadow tint (light themes cast a warm, soft shadow; dark ones a black one).
    pub shadow: u32,
}

/// Paper Instrument (TE-led, light). Values from the design research, §6.3 System A.
pub const PAPER: Tokens = Tokens {
    desk: 0xE3E1DB,
    panel: 0xECEAE4,
    raised: 0xF7F6F2,
    // Keys are white caps with a seam (TE), not grey wells: the recess is the desk itself (`bg`).
    well: 0xFBFAF7,
    well_hover: 0xEEECE6,
    seam: 0xCFCBC1,
    seam_lit: 0x8C8980,
    cap: 0xBDB9AF,
    ink: 0x151513,
    ink2: 0x57554F,
    ink3: 0x78756C,
    dot_off: 0xD3D0C8,
    action: 0xFF5F1F,
    action_ink: 0x151513,
    action_text: 0xB23E00,
    agent: 0x2F5BFF,
    agent_text: 0x2A4FE0,
    needs: 0xC21D15,
    ok: 0x1FA463,
    slab: 0x1F1F1D,
    slab_ink: 0xECEAE4,
    shadow: 0x3A332A,
};

/// Paper's dark variant: graphite, never black.
pub const GRAPHITE: Tokens = Tokens {
    desk: 0x191918,
    panel: 0x1F1F1D,
    raised: 0x2A2A27,
    well: 0x34332F,
    well_hover: 0x3D3C37,
    seam: 0x3A3935,
    seam_lit: 0x6B6963,
    cap: 0x45443F,
    ink: 0xECEAE4,
    ink2: 0xA3A099,
    ink3: 0x807D76,
    dot_off: 0x2C2B28,
    action: 0xFF6A2B,
    action_ink: 0x151513,
    action_text: 0xFF6A2B,
    agent: 0x5C83FF,
    agent_text: 0x6F92FF,
    needs: 0xFF5A4A,
    ok: 0x1FA463,
    slab: 0xECEAE4,
    slab_ink: 0x151513,
    shadow: 0x000000,
};

/// Signal (Marathon-led): graphite with acid poster blocks.
pub const SIGNAL: Tokens = Tokens {
    desk: 0x17181B,
    panel: 0x202226,
    raised: 0x2A2D32,
    well: 0x33363C,
    well_hover: 0x3C4047,
    seam: 0x383B42,
    seam_lit: 0x6E727A,
    cap: 0x4A4E56,
    ink: 0xF1F1EC,
    ink2: 0x9EA1A8,
    ink3: 0x7E828A,
    dot_off: 0x2E3136,
    action: 0xC8FF2E,
    action_ink: 0x111111,
    action_text: 0xC8FF2E,
    agent: 0x2EE6FF,
    agent_text: 0x2EE6FF,
    needs: 0xFF5784,
    ok: 0x3DDC84,
    slab: 0xC8FF2E,
    slab_ink: 0x111111,
    shadow: 0x000000,
};

pub fn tokens_of(theme: Theme) -> &'static Tokens {
    match theme {
        Theme::Paper => &PAPER,
        Theme::Graphite => &GRAPHITE,
        Theme::Signal => &SIGNAL,
    }
}

/// The current theme's tokens.
pub fn tokens() -> &'static Tokens {
    tokens_of(look::theme())
}

pub fn theme() -> Theme {
    look::theme()
}

/// Light surfaces with dark ink (Paper).
pub fn is_light() -> bool {
    look::theme().is_light()
}

/// `c` at alpha `a` (0..=255).
fn with_alpha(c: u32, a: u32) -> Rgba {
    rgba(c << 8 | a.min(255))
}

/// The ink at a given alpha: hairlines, washes and overlays that must follow the theme.
pub fn ink_alpha(a: f32) -> Rgba {
    with_alpha(tokens().ink, (a.clamp(0.0, 1.0) * 255.0).round() as u32)
}

pub fn bg() -> Rgba { rgb(tokens().desk) }
pub fn tile() -> Rgba { rgb(tokens().panel) }
pub fn tile_hover() -> Rgba { mix(tokens().panel, tokens().raised, 0.5) }
/// A module inside an app window (cards, the main pane, the search field): one level up from the
/// window body, so it reads raised instead of a hole.
pub fn card() -> Rgba {
    match theme() {
        Theme::Paper => rgb(PAPER.raised),
        _ => rgba(0xffffff08),
    }
}
pub fn card_hover() -> Rgba {
    match theme() {
        Theme::Paper => rgb(0xFBFAF7),
        _ => rgba(0xffffff10),
    }
}
/// The 1 px seam.
pub fn edge() -> Rgba { rgb(tokens().seam) }
/// Hover / focus seam.
pub fn edge_lit() -> Rgba { rgb(tokens().seam_lit) }
/// Keycap outline (tile index, small keys).
pub fn cap() -> Rgba { rgb(tokens().cap) }
/// The top bevel of a module: none on every theme. A lit top edge reads as fake gloss; surfaces are
/// told apart by fill and seam alone.
pub fn bevel() -> Rgba { rgba(0x00000000) }
pub fn key() -> Rgba { rgb(tokens().well) }
pub fn key_hover() -> Rgba { rgb(tokens().well_hover) }
pub fn text() -> Rgba { rgb(tokens().ink) }
pub fn muted() -> Rgba { rgb(tokens().ink2) }
/// Labels and decoration: ≥ 3:1, so it may carry a mono label but never body text.
pub fn faint() -> Rgba { rgb(tokens().ink3) }
pub fn dot_off() -> Rgba { rgb(tokens().dot_off) }
/// Unlit dots on a tile: visible enough to read as matrix texture.
pub fn dot_off_tile() -> Rgba { rgb(tokens().dot_off) }
pub fn peg() -> Rgba { mix(tokens().panel, tokens().well, 0.5) }
/// Red has exactly three meanings (the red ledger): NEEDS-YOU, KEY-DATUM, DESTRUCTIVE. Every call
/// site carries a `// red: <meaning>` tag. The tone is text-safe on every surface of the theme.
pub fn red() -> Rgba { rgb(tokens().needs) }
/// Action / active, as a fill (`accent_ink` on it).
pub fn accent() -> Rgba { rgb(tokens().action) }
pub fn accent_ink() -> Rgba { rgb(tokens().action_ink) }
/// Action / active as text or a 1 px mark.
pub fn accent_text() -> Rgba { rgb(tokens().action_text) }
/// The agent's presence (fills, dots, marks).
pub fn agent() -> Rgba { rgb(tokens().agent) }
/// Text the agent wrote, or a label that names it.
pub fn agent_text() -> Rgba { rgb(tokens().agent_text) }
/// A healthy state (fills only).
pub fn ok() -> Rgba { rgb(tokens().ok) }
/// The key datum's ink for a `tone`: red when the value is bad or a warning (it needs you), the action
/// colour (text-safe tone) when it is simply the one thing to look at (`accent`).
pub fn datum(tone: &str) -> Rgba {
    match tone {
        "bad" | "warn" => red(), // red: KEY-DATUM
        _ => accent_text(),
    }
}

/// Changed or fresh matrix dots flash in the action colour for one beat over the rest ink.
pub fn flash() -> Rgba { rgb(tokens().action) }

/// A material: fill and a 1 px edge. `bevel_l`/`bevel_r` (a lit top edge) are transparent on every theme:
/// the owner's rule, no gloss lines on top of anything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    pub fill: Rgba,
    pub fill_hover: Rgba,
    pub fill_dense: Rgba,
    pub edge: Rgba,
    pub edge_lit: Rgba,
    pub bevel_l: Rgba,
    pub bevel_r: Rgba,
    /// The agent tint, painted over the fill only while the agent is active.
    pub tint: Option<Rgba>,
}

/// An opaque material from the token table.
fn solid_glass(fill: u32, hover: u32, t: &Tokens) -> Glass {
    let clear = rgba(0x00000000);
    Glass { fill: rgb(fill), fill_hover: rgb(hover), fill_dense: rgb(fill), edge: rgb(t.seam), edge_lit: rgb(t.seam_lit), bevel_l: clear, bevel_r: clear, tint: None }
}

/// G1: tiles (numbers, status, short labels).
pub fn g1() -> Glass {
    match theme() {
        Theme::Graphite => Glass {
            fill: rgba(0x1F1F1Db8),
            fill_hover: rgba(0x252523c7),
            fill_dense: rgba(0x1F1F1Df0),
            edge: rgba(0xffffff12),
            edge_lit: rgba(0xffffff26),
            bevel_l: rgba(0x00000000),
            bevel_r: rgba(0x00000000),
            tint: None,
        },
        t => {
            let k = tokens_of(t);
            solid_glass(k.panel, mix_u32(k.panel, k.raised, 0.5), k)
        }
    }
}

/// G2: the surfaces the agent speaks through (dock, caption tab, chips, menus, @picker,
/// permission keys, the shell's panels): the `Level::Panel` material. The agent tint shows only while
/// the agent listens, thinks or runs a tool: a faint cast of the theme's agent colour (`AGENT_CAST`),
/// so the body never reads as another material while it works.
pub fn g2(tier: Tier, agent_active: bool) -> Glass {
    Glass { tint: agent_active.then(|| with_alpha(tokens().agent, AGENT_CAST)), ..surface(Level::Panel, tier) }
}

/// Alpha of the agent cast over the panel material: a few levels per channel at most in every theme.
const AGENT_CAST: u32 = 0x07;

/// The surface material scale. Paper and Signal are opaque printed surfaces (L1 window, L2 panel and
/// popover). Graphite keeps the glass: one theme value, `window_opacity` (look.rs), sets the window
/// level; panels and popovers close part of the remaining gap each, so they stay readable over the
/// window under them. On Full the compositor blurs app windows; on Lean there is no blur budget, so
/// every level is lifted 40% of the way to opaque instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// App windows (os-term, os-files, os-settings, os-agents): the whole window body.
    Window,
    /// Shell panels that hold content: the Island (dock, launcher, settings, menus), the voice panel,
    /// the bar's dropdowns.
    Panel,
    /// Small surfaces over a panel or a window: context menus, pickers.
    Popover,
}

/// The level's material for the current theme.
pub fn surface(level: Level, tier: Tier) -> Glass {
    let l = look::look();
    let g = surface_of(theme(), level, tier, l.window_opacity);
    if level == Level::Panel {
        translucent(g, l.panel_opacity, tier, rgb(tokens().ink))
    } else {
        g
    }
}

/// The backdrops a translucent panel is checked over: the lightest paper and the darkest night.
pub const BACKDROP_EXTREMES: [u32; 2] = [0xF7F6F2, 0x0B0B0A];
/// Body text on a panel keeps this contrast over either extreme, at any panel opacity (WCAG AA).
pub const PANEL_TEXT_CONTRAST: f32 = 4.5;

/// WCAG relative luminance of an opaque colour.
pub fn luminance(c: Rgba) -> f32 {
    let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast ratio of two opaque colours.
pub fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `fill` at `alpha` over the opaque `bg`.
pub fn over(fill: Rgba, alpha: f32, bg: Rgba) -> Rgba {
    let m = |f: f32, b: f32| f * alpha + b * (1.0 - alpha);
    Rgba { r: m(fill.r, bg.r), g: m(fill.g, bg.g), b: m(fill.b, bg.b), a: 1.0 }
}

/// The lowest alpha of `fill` that keeps `ink` at `PANEL_TEXT_CONTRAST` over both extremes.
pub fn readable_floor(fill: Rgba, ink: Rgba) -> f32 {
    let ok = |a: f32| BACKDROP_EXTREMES.iter().all(|bg| contrast(ink, over(fill, a, rgb(*bg))) >= PANEL_TEXT_CONTRAST);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    if ok(lo) {
        return 0.0;
    }
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        if ok(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// The panel material at the user's panel opacity (settings.json `panel_opacity`, look.rs): only the
/// fills let the backdrop through; text, icons and edges keep their colour. Lean has no blur budget, so
/// it closes 40% of the gap (as the window scale does), and no fill goes below the alpha that keeps body
/// text readable over the lightest and the darkest backdrop.
pub fn translucent(g: Glass, panel_opacity: u8, tier: Tier, ink: Rgba) -> Glass {
    let k = f32::from(panel_opacity.clamp(look::PANEL_OPACITY.0, look::PANEL_OPACITY.1)) / 100.0;
    let k = match tier {
        Tier::Full => k,
        Tier::Lean => k + (1.0 - k) * 0.4,
    };
    if k >= 1.0 {
        return g;
    }
    let fade = |c: Rgba| {
        let floor = readable_floor(Rgba { a: 1.0, ..c }, ink);
        Rgba { a: (c.a * k).max(floor).min(c.a), ..c }
    };
    Glass { fill: fade(g.fill), fill_hover: fade(g.fill_hover), fill_dense: fade(g.fill_dense), ..g }
}

fn surface_of(theme: Theme, level: Level, tier: Tier, opacity: u8) -> Glass {
    let k = tokens_of(theme);
    match theme {
        Theme::Graphite => scale(level, tier, opacity),
        _ => match level {
            Level::Window => solid_glass(k.panel, k.panel, k),
            Level::Panel => solid_glass(k.raised, mix_u32(k.raised, k.panel, 0.4), k),
            Level::Popover => solid_glass(k.raised, mix_u32(k.raised, k.panel, 0.5), k),
        },
    }
}

/// Graphite's glass scale: `opacity` is the theme's window opacity in percent.
fn scale(level: Level, tier: Tier, opacity: u8) -> Glass {
    let window = f32::from(opacity.min(100)) / 100.0;
    let window = match tier {
        Tier::Full => window,
        Tier::Lean => window + (1.0 - window) * 0.4,
    };
    // (share of the remaining gap closed, lifted graphite tint, edge alpha): never black, warm.
    let (close, tint, edge) = match level {
        Level::Window => (0.0, GRAPHITE.panel, 0x1a),
        Level::Panel => (0.3, 0x252522, 0x22),
        Level::Popover => (0.6, GRAPHITE.raised, 0x26),
    };
    let alpha = window + (1.0 - window) * close;
    let fill = |rgb: u32, a: f32| rgba(rgb << 8 | (a.clamp(0.0, 1.0) * 255.0).round() as u32);
    Glass {
        fill: fill(tint, alpha),
        fill_hover: fill(tint + 0x050505, alpha + (1.0 - alpha) * 0.3),
        fill_dense: fill(tint, alpha + (1.0 - alpha) * 0.6),
        edge: rgba(0xffffff00 | edge),
        edge_lit: rgba(0xffffff2e),
        bevel_l: rgba(0x00000000),
        bevel_r: rgba(0x00000000),
        tint: None,
    }
}

/// G3 lens: things that hold (the orb well, keycap wells). Its inner ring is `g3_ring()`.
pub fn g3() -> Glass {
    match theme() {
        Theme::Paper => {
            let clear = rgba(0x00000000);
            Glass {
                fill: rgba(0x1515130a),
                fill_hover: rgba(0x15151312),
                fill_dense: rgba(0x1515130a),
                edge: rgb(PAPER.seam),
                edge_lit: rgb(PAPER.seam_lit),
                bevel_l: clear,
                bevel_r: clear,
                tint: None,
            }
        }
        _ => Glass {
            fill: rgba(0xffffff08),
            fill_hover: rgba(0xffffff0d),
            fill_dense: rgba(0xffffff08),
            edge: rgba(0xffffff1f),
            edge_lit: rgba(0xffffff33),
            bevel_l: rgba(0x00000000),
            bevel_r: rgba(0x00000000),
            tint: None,
        },
    }
}

/// The G3 inner ring, inset 3 px. Drawn only on the stage plate (the double edge).
pub fn g3_ring() -> Rgba {
    if is_light() { rgba(0x1515130f) } else { rgba(0xffffff0d) }
}

/// The slab (was CERAMIC): the theme's opposite surface for the single most important fact, opt-in by
/// the agent. Ink is `ceramic_ink()`.
pub fn ceramic() -> Glass {
    let k = tokens();
    let fill = rgb(k.slab);
    let clear = rgba(0x00000000);
    Glass { fill, fill_hover: fill, fill_dense: fill, edge: fill, edge_lit: fill, bevel_l: clear, bevel_r: clear, tint: None }
}

pub fn ceramic_ink() -> Rgba { rgb(tokens().slab_ink) }

/// The stage plate.
pub fn plate() -> Rgba { rgb(tokens().panel) }
/// Behind the detail view and the stage: an ink veil (lighter on paper, where a heavy dim reads dirty).
pub fn scrim() -> Rgba {
    scrim_at(1.0)
}
/// The scrim at a share of its full strength (fades).
pub fn scrim_at(presence: f32) -> Rgba {
    let a = if is_light() { 0.32 } else { 0.55 };
    let k = tokens();
    let base = if is_light() { k.shadow } else { 0x000000 };
    with_alpha(base, (a * presence.clamp(0.0, 1.0) * 255.0).round() as u32)
}

pub fn dot_off_glass() -> Rgba {
    if is_light() { rgba(0x1515131c) } else { rgba(0xffffff0f) }
}
pub fn dot_off_lens() -> Rgba {
    if is_light() { rgba(0x15151312) } else { rgba(0xffffff0a) }
}
/// Unlit dots on the slab.
pub fn dot_off_ceramic() -> Rgba {
    if is_light() { rgba(0xffffff1a) } else { rgba(0x0000001a) }
}
/// The Glyph strip (the active top edge). No glow.
pub fn glyph() -> Rgba { with_alpha(tokens().ink, 0xe6) }
/// Hovered bevel: none (no lit top edges, see `bevel`).
pub fn bevel_hover() -> Rgba { rgba(0x00000000) }

/// A drop shadow; it falls down-right from the 11 o'clock key light. On paper it is the elevation
/// itself (soft, warm, low), in place of the glass blur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub alpha: f32,
}

/// The shadow colour at `alpha`: warm ink on paper, black on the dark themes.
pub fn shadow_color(alpha: f32) -> Hsla {
    with_alpha(tokens().shadow, (alpha.clamp(0.0, 1.0) * 255.0).round() as u32).into()
}

/// A G1 tile while it is dragged. On Lean the caller draws a 2 px offset quad instead.
pub fn shadow_drag(tier: Tier) -> Option<Shadow> {
    let alpha = if is_light() { 0.22 } else { 0.55 };
    (tier == Tier::Full).then_some(Shadow { x: 3.0, y: 14.0, blur: 28.0, alpha })
}

/// The G2 island and the shell's floating panels. Paper keeps it on Lean too (a shadow is its only
/// elevation cue); the dark themes keep it for Full.
pub fn shadow_island(tier: Tier) -> Option<Shadow> {
    if is_light() {
        Some(Shadow { x: 0.0, y: 10.0, blur: 30.0, alpha: 0.16 })
    } else {
        (tier == Tier::Full).then_some(Shadow { x: 4.0, y: 18.0, blur: 40.0, alpha: 0.45 })
    }
}

/// The recessed G3 orb well (Full only, dark themes).
pub fn shadow_well(tier: Tier) -> Option<Shadow> {
    (tier == Tier::Full && !is_light()).then_some(Shadow { x: 0.0, y: 4.0, blur: 10.0, alpha: 0.6 })
}

/// Keycap colours. Pressed keys drop the bevel and travel +1 px (tiles +2 px) on Full.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keycap {
    pub fill: Rgba,
    pub fill_pressed: Rgba,
    pub edge: Rgba,
    pub bevel: Rgba,
}

/// On paper a key is a white cap with a seam (TE's keys); on the dark themes a glass key.
pub fn keycap() -> Keycap {
    if is_light() {
        Keycap { fill: rgb(PAPER.well), fill_pressed: rgb(PAPER.well_hover), edge: rgb(PAPER.seam), bevel: rgba(0x00000000) }
    } else {
        Keycap { fill: rgba(0xffffff0d), fill_pressed: rgba(0xffffff05), edge: rgba(0xffffff1a), bevel: rgba(0x00000000) }
    }
}

/// Capsule segment rows (6×3 px, gap 3): the current, past and future segment.
pub fn segment_current() -> Rgba { rgb(tokens().ink) }
pub fn segment_past() -> Rgba { with_alpha(tokens().ink, 0x80) }
pub fn segment_future() -> Rgba { with_alpha(tokens().ink, 0x26) }

/// Geist (OFL, /usr/share/fonts/geist) when it is installed, else the image's older faces.
fn geist() -> bool {
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HAS.get_or_init(|| {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let mut dirs = vec![std::path::PathBuf::from("/usr/share/fonts/geist"), std::path::PathBuf::from("/usr/share/fonts/TTF")];
        dirs.extend(home.map(|h| h.join(".local/share/fonts/geist")));
        dirs.iter().any(|d| d.join("Geist-Regular.ttf").exists() || d.join("Geist-Regular.otf").exists())
    })
}

pub fn mono() -> &'static str {
    if cfg!(windows) {
        "Consolas"
    } else if geist() {
        "Geist Mono"
    } else {
        "JetBrains Mono"
    }
}

/// Tabular figures: digits of one width, so a changing number does not jitter (hero numbers).
pub fn tabular() -> gpui::FontFeatures {
    gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

pub fn sans() -> &'static str {
    if cfg!(windows) {
        "Segoe UI"
    } else if geist() {
        "Geist"
    } else {
        "Inter"
    }
}

/// tone -> color. Color only when it carries meaning: bad/warn are the key datum (red), accent is
/// the action colour, agent the agent's, the rest are inks.
pub fn tone(t: &str) -> Rgba {
    match t {
        "bad" | "warn" => red(), // red: KEY-DATUM
        "accent" => accent_text(),
        "agent" => agent_text(),
        "muted" => muted(),
        _ => text(),
    }
}

/// What a tile's cell reports (Instrument Grid): every tile is printed on the one panel colour of the
/// theme, and colour reaches the cell only when its state calls for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CellState {
    /// Ink on the panel.
    #[default]
    Rest,
    /// Something wants a look or a press (a warning, a command waiting for the user's yes): the action hue.
    Attention,
    /// Something is failing (a broken source, a red CI run): the needs-you red.
    Failing,
}

impl CellState {
    /// The stronger of two states.
    pub fn max(self, other: CellState) -> CellState {
        let rank = |s: CellState| match s {
            CellState::Rest => 0,
            CellState::Attention => 1,
            CellState::Failing => 2,
        };
        if rank(other) > rank(self) { other } else { self }
    }
}

/// How far a state pulls the panel toward its hue: a tint, never a fill (ink stays readable on it, tested).
fn cell_tint(state: CellState, light: bool) -> f32 {
    match (state, light) {
        (CellState::Rest, _) => 0.0,
        (CellState::Attention, true) => 0.10,
        (CellState::Attention, false) => 0.07,
        (CellState::Failing, true) => 0.10,
        (CellState::Failing, false) => 0.09,
    }
}

/// A cell's (fill, seam) as 0xRRGGBB for a theme: the panel and its seam at rest, both pulled toward
/// the state's hue otherwise.
pub fn cell_of(t: &Tokens, light: bool, state: CellState) -> (u32, u32) {
    let hue = match state {
        CellState::Rest => return (t.panel, t.seam),
        CellState::Attention => t.action,
        CellState::Failing => t.needs,
    };
    let k = cell_tint(state, light);
    (mix_u32(t.panel, hue, k), mix_u32(t.seam, hue, (k * 4.0).min(0.6)))
}

/// The current theme's cell (fill, seam) for a state.
pub fn cell(state: CellState) -> (Rgba, Rgba) {
    let (fill, seam) = cell_of(tokens(), is_light(), state);
    (rgb(fill), rgb(seam))
}

/// The plate ring: a tile or a workspace may own one hue. On a tile it is only the square hue chip in
/// its header (the cell stays the panel colour); a workspace shows it as the seam under the bar and on its
/// tab. Ink on a plate is dark, except on blue where it is paper. Red is not a plate: it stays the alarm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plate {
    Yellow,
    Sky,
    Mint,
    Pink,
    Lilac,
    Stone,
    Blue,
    Orange,
}

impl Plate {
    /// In ring order (`plates::PLATES`).
    pub const ALL: [Plate; 8] = [Plate::Yellow, Plate::Sky, Plate::Mint, Plate::Pink, Plate::Lilac, Plate::Stone, Plate::Blue, Plate::Orange];

    pub fn key(self) -> &'static str {
        match self {
            Plate::Yellow => "yellow",
            Plate::Sky => "sky",
            Plate::Mint => "mint",
            Plate::Pink => "pink",
            Plate::Stone => "stone",
            Plate::Blue => "blue",
            Plate::Orange => "orange",
            Plate::Lilac => "lilac",
        }
    }

    pub fn parse(s: &str) -> Option<Plate> {
        let s = s.trim().to_ascii_lowercase();
        Plate::ALL.into_iter().find(|p| p.key() == s)
    }

    /// (fill, ink) as 0xRRGGBB.
    pub fn colors(self) -> (u32, u32) {
        match self {
            Plate::Yellow => (0xFFD23F, 0x151513),
            Plate::Sky => (0x8FD6FF, 0x151513),
            Plate::Mint => (0xB7F0A0, 0x151513),
            Plate::Pink => (0xFFB3C7, 0x151513),
            Plate::Stone => (0xD9D4C7, 0x151513),
            Plate::Blue => (0x2F5BFF, 0xF7F6F2),
            Plate::Orange => (0xFF6A2B, 0x151513),
            Plate::Lilac => (0xC9B8FF, 0x151513),
        }
    }

    pub fn fill(self) -> Rgba { rgb(self.colors().0) }
    pub fn ink(self) -> Rgba { rgb(self.colors().1) }
    /// Secondary ink on the plate (≥ 4.5:1 on every plate, tested). Blue has no headroom under its paper
    /// ink, so its secondary ink is the ink itself.
    pub fn ink2(self) -> Rgba {
        let t = if self == Plate::Blue { 0.0 } else { 0.22 };
        mix(self.colors().1, self.colors().0, t)
    }
    /// Seams, unlit dots and keys on the plate: the ink at strength `a` over the plate.
    pub fn wash(self, a: f32) -> Rgba { mix(self.colors().1, self.colors().0, 1.0 - a.clamp(0.0, 1.0)) }
}

/// Linear blend of two 0xRRGGBB colours.
fn mix_u32(a: u32, b: u32, t: f32) -> u32 {
    let ch = |c: u32, s: u32| ((c >> s) & 0xff) as f32;
    let m = |s: u32| (ch(a, s) + (ch(b, s) - ch(a, s)) * t).round().clamp(0.0, 255.0) as u32;
    m(16) << 16 | m(8) << 8 | m(0)
}

fn mix(a: u32, b: u32, t: f32) -> Rgba {
    rgb(mix_u32(a, b, t))
}

/// Linear blend of two colours (alpha included): `t` 0 is `a`, 1 is `b`.
pub fn blend(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |x: f32, y: f32| x + (y - x) * t.clamp(0.0, 1.0);
    Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) }
}

/// Type scale (px): 10 / 12 / 14 / 18 / 24 / 40 / 64 / 96. Everything uses one of these roles.
pub mod size {
    /// LABEL: mono, sentence case.
    pub const LABEL: f32 = 10.0;
    /// SMALL: secondary lines, captions.
    pub const SMALL: f32 = 12.0;
    /// BODY: sans.
    pub const BODY: f32 = 14.0;
    /// LEAD: sans (large text, small headings).
    pub const LEAD: f32 = 18.0;
    /// TITLE: sans, `FontWeight::MEDIUM` (headings).
    pub const TITLE: f32 = 24.0;
    /// HEAD: a view's headline (sans, semibold).
    pub const HEAD: f32 = 40.0;
}

/// Large figures (the `Display` component).
pub const DISPLAY: f32 = 48.0;
/// The one big figure of a view.
pub const HERO: f32 = 88.0;

/// The layout grid: 8 px base.
pub const GRID: f32 = 8.0;
/// Module corner radius (tiles, menus, trays, panels): small and machined.
pub const RADIUS: f32 = 6.0;
/// The detail panel.
pub const RADIUS_PANEL: f32 = 8.0;
/// The dock body and the stage plate: the Island stays a pill (its radius is half its height).
pub const RADIUS_BODY: f32 = 24.0;
/// Keys at 44–48 px.
pub const RADIUS_KEY: f32 = 4.0;
/// Keys at 22 px.
pub const RADIUS_KEY_SMALL: f32 = 4.0;
/// The tile index keycap.
pub const RADIUS_INDEX: f32 = 2.0;

/// The panel size scale: widths are these multiples of a base (above the dock: the closed dock's
/// width), heights whole `GRID` steps. Panels snap up to the smallest size their content fits, so
/// every panel lines up with what it stands on like one piece, and switching panels morphs between a
/// few known shapes. Tiles and other surfaces may use the same scale.
pub const PANEL_STEPS: [f32; 3] = [1.0, 1.5, 2.0];
/// The panels' corner radius: the dock body's, so panel and dock share their corners.
pub const RADIUS_STACK: f32 = RADIUS_BODY;

/// The standard size for content that needs `w` x `h` on a base width `base`, no wider than `max`: the
/// smallest `PANEL_STEPS` width that fits (the largest when none does), the height rounded up to the
/// grid. A step wider than `max` falls back to the widest step that is not (or `max` itself).
pub fn panel_size(w: f32, h: f32, base: f32, max: f32) -> (f32, f32) {
    let steps = PANEL_STEPS.map(|s| (s * base).round());
    let fitting: Vec<f32> = steps.iter().copied().filter(|s| *s <= max.max(steps[0])).collect();
    let width = fitting.iter().copied().find(|s| *s >= w - 0.5).unwrap_or(*fitting.last().unwrap_or(&steps[0]));
    (width, (h / GRID).ceil() * GRID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_sizes_snap_to_the_scale() {
        let base = 420.0;
        let steps = PANEL_STEPS.map(|s| s * base);
        for (w, h) in [(10.0, 30.0), (300.0, 36.0), (421.0, 90.0), (630.0, 100.0), (700.0, 7.0), (5000.0, 400.0)] {
            let (sw, sh) = panel_size(w, h, base, 2000.0);
            assert!(steps.contains(&sw), "{w} → {sw}");
            assert!(sw >= w.min(steps[2]), "{w} fits in {sw}");
            assert!(sh >= h && sh % GRID == 0.0 && sh - h < GRID, "{h} → {sh}");
        }
        assert_eq!(panel_size(300.0, 36.0, base, 2000.0).0, 420.0);
        assert_eq!(panel_size(500.0, 36.0, base, 2000.0).0, 630.0);
        // A narrow screen: never past the widest step it has room for.
        assert_eq!(panel_size(800.0, 36.0, base, 700.0).0, 630.0);
        assert_eq!(panel_size(800.0, 36.0, base, 300.0).0, 420.0);
    }

    /// WCAG 2 relative luminance of 0xRRGGBB.
    fn lum(c: u32) -> f64 {
        let lin = |s: u32| {
            let v = ((c >> s) & 0xff) as f64 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(16) + 0.7152 * lin(8) + 0.0722 * lin(0)
    }

    fn ratio(a: u32, b: u32) -> f64 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    fn hex(c: Rgba) -> u32 {
        let b = |v: f32| (v * 255.0).round() as u32;
        b(c.r) << 16 | b(c.g) << 8 | b(c.b)
    }

    const THEMES: [(&str, Tokens); 3] = [("paper", PAPER), ("graphite", GRAPHITE), ("signal", SIGNAL)];

    /// The agent cast keeps the panel material: over the opaque panel fill no channel moves more than
    /// a few levels (Signal's cyan once turned the dock teal next to a grey panel).
    #[test]
    fn the_agent_cast_is_faint_in_every_theme() {
        let a = AGENT_CAST as f32 / 255.0;
        for (name, t) in THEMES {
            for s in [16, 8, 0] {
                let (under, cast) = (((t.raised >> s) & 0xff) as f32, ((t.agent >> s) & 0xff) as f32);
                let moved = ((cast - under) * a).abs();
                assert!(moved <= 6.0, "{name}: the agent cast moves a channel by {moved:.1}");
            }
        }
    }

    fn check(name: &str, what: &str, fg: u32, bg: u32, min: f64) {
        let r = ratio(fg, bg);
        assert!(r >= min, "{name}: {what} {fg:06x} on {bg:06x} is {r:.2}:1, needs {min}");
    }

    #[test]
    fn body_ink_on_every_surface() {
        for (name, t) in THEMES {
            for (s, bg) in [("desk", t.desk), ("panel", t.panel), ("raised", t.raised), ("well", t.well)] {
                check(name, &format!("ink on {s}"), t.ink, bg, 4.5);
                check(name, &format!("ink2 on {s}"), t.ink2, bg, 4.5);
                check(name, &format!("ink3 (labels) on {s}"), t.ink3, bg, 3.0);
            }
            check(name, "ink on a hovered key", t.ink, t.well_hover, 4.5);
        }
        // Paper's keycap (white cap) carries ink and secondary ink.
        check("paper", "ink2 on the keycap", PAPER.ink2, 0xFBFAF7, 4.5);
    }

    #[test]
    fn role_tones_are_text_safe_on_panels() {
        for (name, t) in THEMES {
            for (s, bg) in [("panel", t.panel), ("raised", t.raised)] {
                check(name, &format!("action text on {s}"), t.action_text, bg, 4.5);
                check(name, &format!("agent text on {s}"), t.agent_text, bg, 4.5);
                check(name, &format!("needs-you on {s}"), t.needs, bg, 4.5);
            }
            check(name, "needs-you on desk", t.needs, t.desk, 4.5);
            check(name, "ink on the action fill", t.action_ink, t.action, 4.5);
            check(name, "ink on the slab", t.slab_ink, t.slab, 4.5);
            // Seams and unlit dots carry no text but must still read against the panel.
            assert!(ratio(t.seam, t.panel) >= 1.15, "{name}: seam too faint ({:.2})", ratio(t.seam, t.panel));
            assert!(ratio(t.dot_off, t.panel) >= 1.05 && ratio(t.ink, t.dot_off) >= 4.5, "{name}: dot contrast");
        }
    }

    #[test]
    fn plates_carry_readable_ink() {
        for p in Plate::ALL {
            let (fill, ink) = p.colors();
            assert!(ratio(ink, fill) >= 4.5, "{} ink {:.2}", p.key(), ratio(ink, fill));
            assert!(ratio(hex(p.ink2()), fill) >= 4.5, "{} ink2 {:.2}", p.key(), ratio(hex(p.ink2()), fill));
            assert_eq!(Plate::parse(p.key()), Some(p));
        }
        assert_eq!(Plate::parse("red"), None);
        assert_eq!(Plate::parse(" Yellow "), Some(Plate::Yellow));
        assert_eq!(Plate::ALL.map(Plate::key), crate::plates::PLATES, "one ring, one order");
    }

    #[test]
    fn graphite_glass_scale_by_level_and_tier() {
        let a = |level, tier, o| (scale(level, tier, o).fill.a * 100.0).round() as u32;
        // The shipped 80%: Full 80 / 86 / 92, Lean (lifted 40% to opaque) 88 / 92 / 95.
        assert_eq!([Level::Window, Level::Panel, Level::Popover].map(|l| a(l, Tier::Full, 80)), [80, 86, 92]);
        assert_eq!([Level::Window, Level::Panel, Level::Popover].map(|l| a(l, Tier::Lean, 80)), [88, 92, 95]);
        assert_eq!(a(Level::Window, Tier::Full, 100), 100);
        for o in [50, 80, 100] {
            for tier in [Tier::Full, Tier::Lean] {
                let [w, p, q] = [Level::Window, Level::Panel, Level::Popover].map(|l| scale(l, tier, o));
                assert!(w.fill.a <= p.fill.a && p.fill.a <= q.fill.a);
                assert!(w.fill.a <= w.fill_hover.a && w.fill_hover.a <= w.fill_dense.a);
                // Graphite, never black.
                assert!(w.fill.r >= 0x1f as f32 / 255.0 - 0.001);
            }
        }
    }

    #[test]
    fn nothing_has_a_lit_top_edge() {
        for th in [Theme::Paper, Theme::Graphite, Theme::Signal] {
            for level in [Level::Window, Level::Panel, Level::Popover] {
                for tier in [Tier::Full, Tier::Lean] {
                    let g = surface_of(th, level, tier, 60);
                    assert_eq!((g.bevel_l.a, g.bevel_r.a), (0.0, 0.0), "{th:?} {level:?} {tier:?}");
                }
            }
        }
        for g in [g1(), g3()] {
            assert_eq!((g.bevel_l.a, g.bevel_r.a), (0.0, 0.0));
        }
        assert_eq!((bevel().a, bevel_hover().a, keycap().bevel.a), (0.0, 0.0, 0.0));
    }

    #[test]
    fn panel_opacity_thins_only_the_fills_and_keeps_text_readable() {
        for th in [Theme::Paper, Theme::Graphite, Theme::Signal] {
            let t = tokens_of(th);
            let ink = rgb(t.ink);
            for tier in [Tier::Full, Tier::Lean] {
                let g = surface_of(th, Level::Panel, tier, look::WINDOW_OPACITY_DEFAULT);
                assert_eq!(translucent(g, 100, tier, ink), g, "100% is the panel as it was");
                let low = translucent(g, look::PANEL_OPACITY.0, tier, ink);
                let mid = translucent(g, 75, tier, ink);
                assert!(low.fill.a <= mid.fill.a && mid.fill.a <= g.fill.a, "{th:?} {tier:?}");
                // Only fills: edges and the colours themselves stay.
                assert_eq!((low.edge, low.edge_lit, low.tint), (g.edge, g.edge_lit, g.tint));
                assert_eq!((low.fill.r, low.fill.g, low.fill.b), (g.fill.r, g.fill.g, g.fill.b));
                // Below the setting's range it is the range's end.
                assert_eq!(translucent(g, 10, tier, ink), low);
                // Body text on the lowest fill, over the lightest and the darkest backdrop.
                for bg in BACKDROP_EXTREMES {
                    let c = contrast(ink, over(low.fill, low.fill.a, rgb(bg)));
                    assert!(c >= PANEL_TEXT_CONTRAST - 0.01, "{th:?} {tier:?}: ink over {bg:06x} is {c:.2}:1");
                }
            }
        }
        // Paper's light panel really does let the backdrop through at the low end.
        let g = surface_of(Theme::Paper, Level::Panel, Tier::Full, 80);
        assert!(translucent(g, 50, Tier::Full, rgb(PAPER.ink)).fill.a < 0.6);
        // The contrast helpers agree with the token checks.
        assert!((contrast(rgb(PAPER.ink), rgb(PAPER.raised)) as f64 - ratio(PAPER.ink, PAPER.raised)).abs() < 0.01);
    }

    #[test]
    fn paper_surfaces_are_opaque_and_stepped() {
        for level in [Level::Window, Level::Panel, Level::Popover] {
            let g = surface_of(Theme::Paper, level, Tier::Lean, 60);
            assert_eq!(g.fill.a, 1.0, "{level:?}");
            assert_eq!(g.bevel_l.a, 0.0);
        }
        // Raised panels are lighter than the window body, which is lighter than the desk.
        assert!(lum(PAPER.raised) > lum(PAPER.panel) && lum(PAPER.panel) > lum(PAPER.desk));
        assert!(lum(GRAPHITE.raised) > lum(GRAPHITE.panel) && lum(GRAPHITE.panel) > lum(GRAPHITE.desk));
        // Graphite is never black.
        assert!(GRAPHITE.desk > 0x101010 && SIGNAL.desk > 0x101010);
    }

    #[test]
    fn surfaces_and_inks_are_neutral() {
        // Hue lives only in the role tokens and the plates; surfaces, inks and seams stay neutral.
        for (name, t) in THEMES {
            for c in [t.desk, t.panel, t.raised, t.well, t.seam, t.ink, t.ink2, t.ink3, t.dot_off] {
                let (r, g, b) = ((c >> 16) as i32, ((c >> 8) & 0xff) as i32, (c & 0xff) as i32);
                assert!((r - g).abs() <= 12 && (r - b).abs() <= 24 && (g - b).abs() <= 24, "{name}: {c:06x} is not a neutral");
            }
        }
    }

    #[test]
    fn cells_share_one_panel_and_tint_only_by_state() {
        for (name, t) in THEMES {
            let light = name == "paper";
            assert_eq!(cell_of(&t, light, CellState::Rest), (t.panel, t.seam), "{name}: one panel colour at rest");
            let (fail, fail_seam) = cell_of(&t, light, CellState::Failing);
            let (warn, _) = cell_of(&t, light, CellState::Attention);
            assert_ne!(fail, t.panel, "{name}: failing tints the cell");
            assert_ne!(warn, t.panel, "{name}: attention tints the cell");
            assert_ne!(fail, warn);
            // The tint leans toward its hue: red's channel grows against the panel's for a failing cell.
            let ch = |c: u32, s: u32| ((c >> s) & 0xff) as i32;
            assert!(ch(fail, 16) - ch(fail, 0) > ch(t.panel, 16) - ch(t.panel, 0), "{name}: failing leans red");
            assert!(ch(fail_seam, 16) - ch(fail_seam, 0) > ch(t.seam, 16) - ch(t.seam, 0));
            for (what, bg) in [("failing", fail), ("attention", warn)] {
                check(name, &format!("ink on a {what} cell"), t.ink, bg, 4.5);
                check(name, &format!("ink2 on a {what} cell"), t.ink2, bg, 4.5);
                check(name, &format!("ink3 on a {what} cell"), t.ink3, bg, 3.0);
            }
        }
        assert_eq!(CellState::Rest.max(CellState::Failing), CellState::Failing);
        assert_eq!(CellState::Failing.max(CellState::Attention), CellState::Failing);
        assert_eq!(CellState::Attention.max(CellState::Rest), CellState::Attention);
    }

    #[test]
    fn mixing() {
        assert_eq!(mix_u32(0x000000, 0xffffff, 0.5), 0x808080);
        assert_eq!(mix_u32(0x102030, 0x102030, 0.3), 0x102030);
    }
}
