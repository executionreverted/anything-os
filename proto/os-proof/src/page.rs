//! The laid-out page: every element of a slide or tile as a rect with its role, ink and fitted text.
//! Layout produces it, the view paints it, and lint, critique and the PDF text layer read it.
use gpui::Rgba;
use os_genui::Palette;
use os_ui::style;

/// Inks. Text ink is always grayscale; red is the one accent, allowed only as R2 (KEY-DATUM) or
/// R1 (NEEDS-YOU: an unknown component).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    Fg,
    Muted,
    Faint,
    /// Unlit matrix and gauge dots.
    Off,
    Red,
}

impl Ink {
    /// The ink on a dark module (`inverse` false) or a light one: the renderer's palette, so a proof
    /// can never drift from what the shell draws.
    pub fn color(self, inverse: bool) -> Rgba {
        let p = Palette::for_tile(inverse);
        match self {
            Ink::Fg => p.fg,
            Ink::Muted => p.muted,
            Ink::Faint => p.faint,
            Ink::Off => p.off,
            Ink::Red => style::red(), // red: KEY-DATUM or NEEDS-YOU: each Ink::Red site names which
        }
    }

    /// The same ink as 0xRRGGBB, for contrast measurements.
    pub fn rgb(self, inverse: bool) -> u32 {
        hex(self.color(inverse))
    }
}

/// An opaque colour as 0xRRGGBB (alpha dropped).
pub fn hex(c: Rgba) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    b(c.r) << 16 | b(c.g) << 8 | b(c.b)
}

/// The module colour behind a tile: the dark tile or the light inverse module.
pub fn tile_bg(inverse: bool) -> u32 {
    hex(Palette::for_tile(inverse).bg)
}

/// The solid presentation plate behind every slide.
pub fn plate() -> u32 {
    hex(style::plate())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    Kicker,
    Title,
    Statement,
    Body,
    Caption,
    Label,
    Value,
    Quote,
    Item,
    /// The dot-matrix hero (or its Inter 600 fallback).
    Display,
    Chart,
    Gauge,
    Meter,
    Image,
    Pattern,
    Glyph,
    Shape,
    Segments,
    Rule,
    /// A solid plate that carries text over a picture.
    Panel,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Kicker => "kicker",
            Role::Title => "title",
            Role::Statement => "statement",
            Role::Body => "body",
            Role::Caption => "caption",
            Role::Label => "label",
            Role::Value => "value",
            Role::Quote => "quote",
            Role::Item => "item",
            Role::Display => "display",
            Role::Chart => "chart",
            Role::Gauge => "gauge",
            Role::Meter => "meter",
            Role::Image => "image",
            Role::Pattern => "pattern",
            Role::Glyph => "glyph",
            Role::Shape => "shape",
            Role::Segments => "segments",
            Role::Rule => "rule",
            Role::Panel => "panel",
        }
    }

    /// Visual elements: they count as a hero without needing words.
    pub fn is_visual(self) -> bool {
        matches!(self, Role::Display | Role::Chart | Role::Gauge | Role::Image | Role::Pattern | Role::Glyph | Role::Shape)
    }

    /// System chrome (kicker, segments, rules, panels) is not content: it is left out of fill,
    /// balance and word counts.
    pub fn is_chrome(self) -> bool {
        matches!(self, Role::Kicker | Role::Segments | Role::Rule | Role::Panel)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    /// The same rect with another width (never negative).
    pub fn with_w(mut self, w: f32) -> Self {
        self.w = w.max(0.0);
        self
    }
}

/// Text fitted into a rect: the wrapped lines at the size actually used.
#[derive(Clone, Debug, PartialEq)]
pub struct Fitted {
    pub lines: Vec<String>,
    pub size: f32,
    /// The size the role asked for; `size < want` means it was auto-shrunk.
    pub want: f32,
    pub line_h: f32,
    pub weight: u16,
    pub mono: bool,
    /// Text that did not fit even at the minimum size was cut (the last line ends in "…").
    pub truncated: bool,
}

/// One vector mark, in rect-relative px. `a` is the ink strength (0..1).
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Dot { x: f32, y: f32, d: f32, a: f32, ink: Ink },
    /// An open polyline.
    Line { pts: Vec<(f32, f32)>, weight: f32, a: f32, ink: Ink },
    /// A circular arc from `from` to `to` degrees (0 = right, clockwise); a full turn is a ring.
    Arc { c: (f32, f32), r: f32, from: f32, to: f32, weight: f32, a: f32, ink: Ink },
    /// A filled rectangle.
    Block { x: f32, y: f32, w: f32, h: f32, radius: f32, ink: Ink },
    /// A filled polygon.
    Area { pts: Vec<(f32, f32)>, a: f32, ink: Ink },
}

impl Mark {
    pub fn ink(&self) -> Ink {
        match self {
            Mark::Dot { ink, .. } | Mark::Line { ink, .. } | Mark::Arc { ink, .. } | Mark::Block { ink, .. } | Mark::Area { ink, .. } => *ink,
        }
    }
}

/// What an element draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Text(Fitted),
    /// Dot-matrix characters with a dot diameter in px.
    Dots { text: String, dot: f32 },
    /// Vector marks: charts, gauges, meters, patterns, glyphs and shapes.
    Marks(Vec<Mark>),
    /// Grayscale pixels already fitted to the rect's size (row-major, one byte per pixel).
    Image { w: u32, h: u32, luma: Vec<u8> },
    /// Image that could not be loaded; drawn as an empty frame with a cross.
    Missing,
    /// Capsule segments: count and the lit index.
    Segments { count: usize, lit: usize },
    /// Hairline.
    Line,
    /// A solid plate in the page colour.
    Panel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub role: Role,
    pub rect: Rect,
    /// The element's ink: red when it carries the key datum.
    pub ink: Ink,
    pub paint: Paint,
}

impl Item {
    pub fn text(&self) -> Option<&Fitted> {
        match &self.paint {
            Paint::Text(f) => Some(f),
            _ => None,
        }
    }

    /// The words this element shows (dot-matrix values count as one word each).
    pub fn words(&self) -> usize {
        match &self.paint {
            Paint::Text(f) => f.lines.iter().map(|l| l.split_whitespace().count()).sum(),
            Paint::Dots { text, .. } => text.split_whitespace().count(),
            _ => 0,
        }
    }

    /// Plain text for the PDF text layer and reports.
    pub fn plain(&self) -> Option<String> {
        match &self.paint {
            Paint::Text(f) => Some(f.lines.join(" ")),
            Paint::Dots { text, .. } => Some(text.clone()),
            _ => None,
        }
    }
}

/// One rendered surface: a slide (1920x1080 on the solid plate) or a tile.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub w: f32,
    pub h: f32,
    /// Plate or module colour.
    pub bg: u32,
    /// Light module (black ink on f2f2f2).
    pub inverse: bool,
    /// The content area that fill and balance are measured against.
    pub content: Rect,
    /// The content is composed to sit balanced on the page (slides). Tile content flows from the top
    /// by design, so tiles are not held to BALANCE.
    pub balanced: bool,
    pub items: Vec<Item>,
    /// Problems found while laying out (DOTS FALLBACK, IMAGE FAILED, UNKNOWN TYPE, ...).
    pub faults: Vec<String>,
}

impl Page {
    pub fn new(w: f32, h: f32, bg: u32, content: Rect) -> Self {
        Self { w, h, bg, inverse: false, content, balanced: false, items: Vec::new(), faults: Vec::new() }
    }

    pub fn push(&mut self, role: Role, rect: Rect, ink: Ink, paint: Paint) {
        self.items.push(Item { role, rect, ink, paint });
    }

    pub fn content_items(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| !i.role.is_chrome())
    }

    /// Elements drawn in red (the R2 budget allows one per page).
    pub fn red_items(&self) -> usize {
        self.items.iter().filter(|i| i.ink == Ink::Red).count()
    }
}
