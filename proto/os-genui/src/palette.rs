//! Ink and paper for one module, and the material a spec asks for.
use crate::props::{self, ty};
use os_ui::style;
use serde_json::Value;

/// Ink and paper for one module. Every tile is the theme's one panel colour (`tile`), tinted only by
/// its state (`cell`); a page may print on the theme's opposite slab (`inverse`). A tile's plate hue is
/// only its header chip (the shell draws it), never a fill. Red is not part of the palette: it stays
/// the same everywhere and only carries meaning.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: gpui::Rgba,
    pub fg: gpui::Rgba,
    pub muted: gpui::Rgba,
    pub faint: gpui::Rgba,
    /// Unlit matrix dots.
    pub off: gpui::Rgba,
    /// Lit matrix dots (drops to `muted` when the tile's data is stale).
    pub dot: gpui::Rgba,
    pub edge: gpui::Rgba,
    pub edge_lit: gpui::Rgba,
    pub key: gpui::Rgba,
    pub key_hover: gpui::Rgba,
    /// Keycap outlines (tile index).
    pub cap: gpui::Rgba,
    pub bevel: gpui::Rgba,
    /// Hairlines inside the module (dividers, chart baselines).
    pub rule: gpui::Rgba,
}

impl Palette {
    /// The theme's default module.
    pub fn dark() -> Self {
        Self {
            bg: style::tile(),
            fg: style::text(),
            muted: style::muted(),
            faint: style::faint(),
            off: style::dot_off_tile(),
            dot: style::text(),
            edge: style::edge(),
            edge_lit: style::edge_lit(),
            key: style::key(),
            key_hover: style::key_hover(),
            cap: style::cap(),
            bevel: style::bevel(),
            rule: style::edge(),
        }
    }

    /// A tile: the theme's one panel colour, shared by every tile.
    pub fn tile() -> Self {
        Self::dark()
    }

    /// A tile's cell for its state: the panel at rest; a failing or attention state tints the cell and
    /// its seam toward red or the action hue (style::cell). The inks stay the panel's.
    pub fn cell(state: style::CellState) -> Self {
        let (bg, edge) = style::cell(state);
        Self { bg, edge, ..Self::dark() }
    }

    /// A module printed in `ink` on `fill`: every other tone is the ink washed into the fill.
    fn printed(fill: gpui::Rgba, ink: gpui::Rgba, muted: gpui::Rgba) -> Self {
        let wash = |t: f32| style::blend(fill, ink, t);
        Self {
            bg: fill,
            fg: ink,
            muted,
            faint: wash(0.62),
            off: wash(0.14),
            dot: ink,
            edge: wash(0.16),
            edge_lit: wash(0.45),
            key: wash(0.1),
            key_hover: wash(0.18),
            cap: wash(0.3),
            bevel: gpui::rgba(0x00000000),
            rule: wash(0.2),
        }
    }

    /// The theme's opposite slab (graphite on paper, paper on graphite).
    pub fn inverse() -> Self {
        let ink = style::ceramic_ink();
        let fill = style::ceramic().fill;
        Self::printed(fill, ink, style::blend(ink, fill, 0.28))
    }

    /// A key datum's ink for a `tone` (style::datum).
    pub fn datum(&self, tone: &str) -> gpui::Rgba {
        style::datum(tone)
    }

    /// An active mark (the current row, a chart's highlight, a shape's accent): the action colour.
    pub fn hot(&self) -> gpui::Rgba {
        style::accent()
    }

    pub fn for_tile(inverse: bool) -> Self {
        if inverse {
            Self::inverse()
        } else {
            Self::dark()
        }
    }

    /// Stale data: lit dots drop to the muted ink.
    pub fn stale(mut self) -> Self {
        self.dot = self.muted;
        self
    }
}

/// The state a tile's content reports (Instrument Grid): its hero, the first number or status element
/// of the tree (Metric, Display, Delta, Gauge, Countdown, Badge), failing when its tone is `bad`, asking
/// for attention when it is `warn` (or a Gauge past its `warn`). Anything else rests on the panel: a red
/// row deep in a list colours that row, not the cell.
pub fn cell_state(spec: &Value) -> style::CellState {
    match hero(spec) {
        Some(el) if props::s(el, "tone") == "bad" => style::CellState::Failing,
        Some(el) if props::s(el, "tone") == "warn" => style::CellState::Attention,
        Some(el) if ty(el) == "Gauge" && props::num(el, "warn").is_some_and(|w| props::num(el, "value").is_some_and(|v| v >= w)) => {
            style::CellState::Attention
        }
        _ => style::CellState::Rest,
    }
}

/// The first number or status element of a tree, depth first.
fn hero(el: &Value) -> Option<&Value> {
    if matches!(ty(el), "Metric" | "Display" | "Delta" | "Gauge" | "Countdown" | "Badge") {
        return Some(el);
    }
    props::children(el).iter().find_map(hero)
}

/// A view's plate: `plate` on the view (or its spec root). None when absent or unknown.
pub fn plate_for(view: &Value) -> Option<style::Plate> {
    let v = view.get("plate").or_else(|| view.get("spec").and_then(|s| s.get("plate")))?;
    style::Plate::parse(v.as_str()?)
}

/// The module material: glass for numbers, solid for prose, ceramic for today's one key fact.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Material {
    Glass,
    Solid,
    Ceramic,
}

/// More prose words than this make a glass spec render solid.
const PROSE_WORDS: usize = 24;

/// The material a spec renders with. `material: ceramic|solid` is honoured; glass (the default)
/// turns solid when the spec is mostly prose, because text over the light field reads poorly.
pub fn material_for(spec: &Value) -> Material {
    match spec.get("material").and_then(Value::as_str) {
        Some("ceramic") => Material::Ceramic,
        Some("solid") => Material::Solid,
        _ if prose_words(spec) > PROSE_WORDS => Material::Solid,
        _ => Material::Glass,
    }
}

fn prose_words(el: &Value) -> usize {
    let own = match ty(el) {
        "Text" | "Markdown" | "Quote" | "Callout" | "Code" => props::text(el, "text").split_whitespace().count(),
        _ => 0,
    };
    own + props::children(el).iter().map(prose_words).sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plates() {
        assert_eq!(plate_for(&json!({ "plate": "yellow" })), Some(style::Plate::Yellow));
        assert_eq!(plate_for(&json!({ "spec": { "type": "Text", "plate": "sky" } })), Some(style::Plate::Sky));
        assert_eq!(plate_for(&json!({ "plate": "red" })), None);
        for name in os_ui::plates::PLATES {
            assert_eq!(plate_for(&json!({ "plate": name })).map(|p| p.key()), Some(name));
        }
    }

    #[test]
    fn every_tile_shares_the_panel_and_state_tints_the_cell() {
        let rest = Palette::cell(style::CellState::Rest);
        assert_eq!((rest.bg, rest.edge), (Palette::tile().bg, Palette::tile().edge), "one panel colour");
        let failing = Palette::cell(style::CellState::Failing);
        assert_eq!(failing.bg, style::cell(style::CellState::Failing).0);
        assert_ne!(failing.bg, rest.bg);
        assert_eq!(failing.fg, rest.fg, "the inks stay the panel's");
        assert_eq!(rest.datum("accent"), style::datum("accent"));
        assert_eq!(rest.datum("bad"), style::red());
        assert_eq!(rest.hot(), style::accent());
    }

    #[test]
    fn the_hero_decides_the_cell_state() {
        use style::CellState::*;
        let ci = json!({ "type": "Stack", "children": [
            { "type": "Heading", "props": { "text": "main" } },
            { "type": "Metric", "props": { "label": "failing", "value": "3", "tone": "bad" } }
        ] });
        assert_eq!(cell_state(&ci), Failing);
        assert_eq!(cell_state(&json!({ "type": "Badge", "props": { "text": "flaky", "tone": "warn" } })), Attention);
        assert_eq!(cell_state(&json!({ "type": "Gauge", "props": { "value": 95, "warn": 90 } })), Attention);
        assert_eq!(cell_state(&json!({ "type": "Gauge", "props": { "value": 50, "warn": 90 } })), Rest);
        // An accent is the one thing to look at, not a state; only the hero counts.
        assert_eq!(cell_state(&json!({ "type": "Metric", "props": { "value": "9", "tone": "accent" } })), Rest);
        let deep = json!({ "type": "Stack", "children": [
            { "type": "Metric", "props": { "value": "12" } },
            { "type": "Badge", "props": { "text": "down", "tone": "bad" } }
        ] });
        assert_eq!(cell_state(&deep), Rest);
        assert_eq!(cell_state(&json!({ "type": "List", "props": { "items": ["a"] } })), Rest);
    }

    #[test]
    fn materials() {
        let numbers = json!({ "type": "Metric", "props": { "label": "cpu", "value": "42%" } });
        assert_eq!(material_for(&numbers), Material::Glass);
        let prose = json!({ "type": "Stack", "children": [
            { "type": "Text", "props": { "text": "one two three four five six seven eight nine ten eleven twelve" } },
            { "type": "Quote", "props": { "text": "thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty more words here now and then" } }
        ] });
        assert_eq!(material_for(&prose), Material::Solid);
        let ceramic = json!({ "type": "Metric", "material": "ceramic", "props": { "value": "1" } });
        assert_eq!(material_for(&ceramic), Material::Ceramic);
    }
}
