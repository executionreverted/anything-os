//! Icon: one glyph of the OS's thin line icon set (os_ui::icons, Lucide names), alone or with a
//! short label. Badge, Button, Metric, List and Actions chips take an `icon` prop too.
//!   {"type":"Icon","props":{"name":"calendar","label":"today","size":20}}
use crate::check::Lint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{div, prelude::*, px, AnyElement, Rgba};
use os_ui::icons::{icon, Icon};
use os_ui::style;
use serde_json::Value;

/// The icon a Lucide name stands for.
pub fn by_name(name: &str) -> Option<Icon> {
    Icon::ALL.iter().copied().find(|i| i.name() == name)
}

/// An Icon component's size in px (12..64, default 20).
pub(crate) fn size(el: &Value) -> f32 {
    props::num(el, "size").map_or(20.0, |s| s as f32).clamp(12.0, 64.0)
}

impl<H: GenuiHost> Ren<'_, H> {
    /// The element's `icon` prop drawn at `size` in `ink`; an unknown name lints and draws nothing.
    pub(crate) fn prop_icon(&self, el: &Value, size: f32, ink: Rgba) -> Option<AnyElement> {
        self.named_icon(props::s(el, "icon"), size, ink)
    }

    pub(crate) fn named_icon(&self, name: &str, size: f32, ink: Rgba) -> Option<AnyElement> {
        if name.is_empty() {
            return None;
        }
        match by_name(name) {
            Some(i) => Some(icon(i, size, ink).into_any_element()),
            None => {
                self.host.lint(Lint::Icon(name.to_string()));
                None
            }
        }
    }

    pub(crate) fn icon(&self, el: &Value) -> AnyElement {
        let pal = self.pal();
        let ink = if props::red_tone(el) && !props::demoted(el) {
            style::datum(props::s(el, "tone"))
        } else if props::s(el, "tone") == "muted" {
            pal.muted
        } else {
            pal.fg
        };
        let size = size(el);
        let mut row = div().flex().items_center().gap(px(8.0)).h(px(size));
        if let Some(i) = self.named_icon(props::s(el, "name"), size, ink) {
            row = row.child(i);
        }
        let label = props::text(el, "label");
        if !label.is_empty() {
            row = row.child(self.label(&label));
        }
        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_lucide_names() {
        assert_eq!(by_name("calendar"), Some(Icon::Calendar));
        assert_eq!(by_name("house"), Some(Icon::Home));
        assert_eq!(by_name("Calendar"), None);
    }
}
