//! Ink and paper for one module, and the material a spec asks for.
use crate::props::{self, ty};
use os_ui::style;
use serde_json::Value;

/// Ink and paper for one module. Default tiles are the theme's paper (or graphite) card; an inverse
/// tile is the theme's opposite slab; a plate tile is one hue of the plate ring with its own ink.
/// Red is not part of the palette: it stays the same everywhere and only carries meaning.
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
    /// Printed on a plate: the action colour would sink into the hue, so a key datum or an active
    /// mark is drawn in the plate's ink instead (red still means it needs you).
    pub plated: bool,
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
            plated: false,
        }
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
            plated: false,
        }
    }

    /// The theme's opposite slab (graphite on paper, paper on graphite).
    pub fn inverse() -> Self {
        let ink = style::ceramic_ink();
        let fill = style::ceramic().fill;
        Self::printed(fill, ink, style::blend(ink, fill, 0.28))
    }

    /// A plate tile: the plate's hue with its ink.
    pub fn plate(p: style::Plate) -> Self {
        Self { plated: true, ..Self::printed(p.fill(), p.ink(), p.ink2()) }
    }

    /// A key datum's ink for a `tone` (style::datum), or the plate's ink on a plate unless it needs you.
    pub fn datum(&self, tone: &str) -> gpui::Rgba {
        match tone {
            "bad" | "warn" => style::red(), // red: KEY-DATUM
            _ if self.plated => self.fg,
            _ => style::datum(tone),
        }
    }

    /// An active mark (the current row, a chart's highlight, a shape's accent): the action colour, or
    /// the plate's ink on a plate.
    pub fn hot(&self) -> gpui::Rgba {
        if self.plated {
            self.fg
        } else {
            style::accent()
        }
    }

    pub fn for_tile(inverse: bool) -> Self {
        if inverse {
            Self::inverse()
        } else {
            Self::dark()
        }
    }

    /// A tile's palette: its plate wins over `tone: inverse`.
    pub fn for_view(inverse: bool, plate: Option<style::Plate>) -> Self {
        match plate {
            Some(p) => Self::plate(p),
            None => Self::for_tile(inverse),
        }
    }

    /// Stale data: lit dots drop to the muted ink.
    pub fn stale(mut self) -> Self {
        self.dot = self.muted;
        self
    }
}

/// The plate names a tile may carry (`"plate": "yellow"`), in ring order.
pub const PLATES: [&str; 8] = ["yellow", "sky", "mint", "pink", "stone", "blue", "orange", "lilac"];

/// At most this many plated tiles in one scene (desktop or workspace).
pub const MAX_PLATES: usize = 2;

/// A view's plate: `plate` on the view (or its spec root). None when absent or unknown.
pub fn plate_for(view: &Value) -> Option<style::Plate> {
    let v = view.get("plate").or_else(|| view.get("spec").and_then(|s| s.get("plate")))?;
    style::Plate::parse(v.as_str()?)
}

/// Validates a `plate` argument: absent, null, `"none"` or one of `PLATES`.
pub fn check_plate(v: Option<&Value>) -> Result<Option<&'static str>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s == "none" => Ok(None),
        Some(Value::String(s)) => style::Plate::parse(s)
            .map(|p| Some(p.key()))
            .ok_or_else(|| format!("plate: {s:?} is not one of {} (red is never a plate)", PLATES.join(", "))),
        Some(other) => Err(format!("plate: {other} is not a string")),
    }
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
        assert_eq!(check_plate(Some(&json!("mint"))), Ok(Some("mint")));
        assert_eq!(check_plate(Some(&json!("none"))), Ok(None));
        assert_eq!(check_plate(None), Ok(None));
        assert!(check_plate(Some(&json!("red"))).is_err());
        assert!(check_plate(Some(&json!(3))).is_err());
        for name in PLATES {
            assert_eq!(style::Plate::parse(name).map(|p| p.key()), Some(name));
        }
    }

    #[test]
    fn plates_print_key_data_in_their_ink() {
        let plate = Palette::plate(style::Plate::Sky);
        assert_eq!(plate.datum("accent"), plate.fg);
        assert_eq!(plate.hot(), plate.fg);
        assert_eq!(plate.datum("bad"), style::red(), "red still means it needs you");
        let paper = Palette::dark();
        assert_eq!(paper.datum("accent"), style::datum("accent"));
        assert_eq!(paper.hot(), style::accent());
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
