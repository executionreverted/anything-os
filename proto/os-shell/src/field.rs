//! The one-line fields of the shell's panels (a launcher query, a catalog search, a rename typed in
//! place). The panels keep the keyboard on their own surface, so their fields are os-ui KeyFields fed
//! from the panel's key handler: the panel steers first (Enter, Esc, its arrows), then hands the rest
//! here for full editing (words, selection, clipboard, undo).
use gpui::{div, prelude::*, px, AnyElement, App, Div, Modifiers, Rgba};
use os_ui::keyfield::{AppClipboard, KeyField, Keyed};

/// Hands a key to `field`; the result says whether the field took it.
pub(crate) fn key(field: &mut KeyField, key: &str, typed: Option<&str>, m: &Modifiers, cx: &mut App) -> Keyed {
    field.key(key, typed, m.control, m.alt, m.shift, m.platform, &mut AppClipboard(cx))
}

/// Plain arrows, Home and End: keys a panel may steer with (its rows) before the field moves its caret.
pub(crate) fn plain(m: &Modifiers) -> bool {
    !(m.control || m.alt || m.shift || m.platform)
}

/// The field's text in one style, with `caret` (when given) at the caret and the selection washed.
pub(crate) fn view(field: &KeyField, family: &'static str, size: f32, color: Rgba, caret: Option<AnyElement>) -> Div {
    view_from(field, 0, family, size, color, caret)
}

/// [`view`] of the text from byte `from` on.
pub(crate) fn view_from(field: &KeyField, from: usize, family: &'static str, size: f32, color: Rgba, caret: Option<AnyElement>) -> Div {
    field.view_from(
        from,
        move |text| div().flex_none().whitespace_nowrap().font_family(family).text_size(px(size)).text_color(color).child(text).into_any_element(),
        caret,
    )
}

/// A clipboard for tests: what was last copied.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestClipboard(pub Option<String>);

#[cfg(test)]
impl os_ui::edit::Clipboard for TestClipboard {
    fn read_text(&mut self) -> Option<String> {
        self.0.clone()
    }

    fn write_text(&mut self, text: String) {
        self.0 = Some(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_keys_are_the_panels_own() {
        assert!(plain(&Modifiers::default()));
        for m in [
            Modifiers { control: true, ..Default::default() },
            Modifiers { shift: true, ..Default::default() },
            Modifiers { alt: true, ..Default::default() },
            Modifiers { platform: true, ..Default::default() },
        ] {
            assert!(!plain(&m), "{m:?}");
        }
    }

    #[test]
    fn a_panel_query_edits_like_a_field() {
        let mut clip = TestClipboard::default();
        let mut q = KeyField::new();
        for ch in ["f", "i", "r", "e", "f", "o", "x", " ", "ş"] {
            assert_eq!(q.key(ch, Some(ch), false, false, false, false, &mut clip), Keyed::Changed);
        }
        assert_eq!(q.text(), "firefox ş");
        // Ctrl+Backspace takes the last word; Ctrl+Z gives it back.
        assert_eq!(q.key("backspace", None, true, false, false, false, &mut clip), Keyed::Changed);
        assert_eq!(q.text(), "firefox ");
        q.key("z", None, true, false, false, false, &mut clip);
        assert_eq!(q.text(), "firefox ş");
        // Enter, Escape, Up, Down and Tab stay with the panel.
        for k in ["enter", "escape", "up", "down", "tab"] {
            assert_eq!(q.key(k, None, false, false, false, false, &mut clip), Keyed::Ignored, "{k}");
        }
        assert_eq!(crate::launcher::key_fx("backspace"), crate::fx::Fx::KeyBack);
        assert_eq!(crate::launcher::key_fx("space"), crate::fx::Fx::KeySpace);
        assert_eq!(crate::launcher::key_fx("a"), crate::fx::Fx::Key);
    }
}
