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
