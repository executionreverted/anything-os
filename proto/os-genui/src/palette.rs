//! Ink and paper for one module, and the material a spec asks for.
use crate::props::{self, ty};
use os_ui::style;
use serde_json::Value;

/// Ink and paper for one module. Dark tiles are the default; inverse tiles are light with black ink.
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
}

impl Palette {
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

    pub fn inverse() -> Self {
        Self {
            bg: gpui::rgb(0xf2f2f2),
            fg: gpui::rgb(0x000000),
            muted: gpui::rgb(0x5c5c5c),
            faint: gpui::rgb(0x9a9a9a),
            off: gpui::rgb(0xdcdcdc),
            dot: gpui::rgb(0x000000),
            edge: gpui::rgb(0xf2f2f2),
            edge_lit: gpui::rgb(0xffffff),
            key: gpui::rgb(0xe2e2e2),
            key_hover: gpui::rgb(0xd6d6d6),
            cap: gpui::rgb(0xbdbdbd),
            bevel: gpui::rgba(0xffffffcc),
            rule: gpui::rgb(0xdcdcdc),
        }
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
