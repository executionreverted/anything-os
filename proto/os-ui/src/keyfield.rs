//! A one-line text field for hosts that keep the keyboard themselves: the shell's panels (the
//! launcher's query, the catalog's search, a rename typed in place) take every key on their own
//! surface and hand the text keys here. It edits like [`crate::input::TextInput`] (the same editing
//! model, edit.rs: clusters, words, selection, undo, the clipboard) but has no focus, no window and
//! no mouse: a plain value the host owns, edited synchronously, drawn with [`KeyField::view`].

use gpui::{div, prelude::*, AnyElement, App, ClipboardItem, Div};

use crate::edit::{Clipboard, Command, EditBuffer, Motion, Policy};
use crate::input::{edit_key, EditKey};
use crate::style;

/// What a key did to the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyed {
    /// Not a text key: the host handles it (Enter, Escape, Tab, Up, Down, shortcuts).
    Ignored,
    /// The caret or the selection moved, or text was copied.
    Moved,
    /// The text changed.
    Changed,
}

/// A one-line field driven by forwarded keys.
#[derive(Clone)]
pub struct KeyField {
    buffer: EditBuffer,
    policy: Policy,
}

impl Default for KeyField {
    fn default() -> Self {
        Self::new()
    }
}

/// Two fields are equal when they show the same: the text, the caret and the selection.
impl PartialEq for KeyField {
    fn eq(&self, other: &Self) -> bool {
        self.text() == other.text() && self.caret() == other.caret() && self.selection() == other.selection()
    }
}

impl std::fmt::Debug for KeyField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = if self.policy.masked { "•".repeat(self.text().chars().count()) } else { self.text().to_string() };
        f.debug_struct("KeyField").field("text", &text).field("caret", &self.caret()).finish()
    }
}

impl KeyField {
    pub fn new() -> Self {
        Self { buffer: EditBuffer::new(), policy: Policy { single_line: true, ..Policy::default() } }
    }

    /// A field holding `text`, the caret at its end.
    pub fn with_text(text: impl Into<String>) -> Self {
        let mut field = Self::new();
        field.set_text(text);
        field
    }

    /// A field that never gives its text away (a key typed during setup).
    pub fn masked() -> Self {
        let mut field = Self::new();
        field.policy.masked = true;
        field
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.text().is_empty()
    }

    /// Replaces the text (the caret at its end, the history cleared).
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.buffer.set_text(self.policy.incoming(&text.into()));
    }

    pub fn clear(&mut self) {
        self.buffer.set_text("");
    }

    /// The most characters it takes.
    pub fn set_max_chars(&mut self, max: Option<usize>) {
        self.buffer.set_max_chars(max);
    }

    /// Selects everything (a rename starts with the old name selected).
    pub fn select_all(&mut self) {
        self.buffer.select_all();
    }

    /// The caret, as a byte offset into the text.
    pub fn caret(&self) -> usize {
        self.buffer.caret()
    }

    pub fn selection(&self) -> std::ops::Range<usize> {
        self.buffer.selection()
    }

    /// Runs `command` directly (a host's own key for it, a test).
    pub fn apply(&mut self, command: Command, clipboard: &mut dyn Clipboard) -> Keyed {
        let (caret, selection) = (self.buffer.caret(), self.buffer.selection());
        if self.buffer.apply(&command, &self.policy, clipboard) {
            Keyed::Changed
        } else if caret != self.buffer.caret() || selection != self.buffer.selection() || command == Command::Copy {
            Keyed::Moved
        } else {
            Keyed::Ignored
        }
    }

    /// A key as GPUI names it, with the keystroke's character and modifiers. Returns `Ignored` for the
    /// keys the host steers (and for a movement that had nowhere to go, so a host may use it).
    #[allow(clippy::too_many_arguments)]
    pub fn key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        ctrl: bool,
        alt: bool,
        shift: bool,
        platform: bool,
        clipboard: &mut dyn Clipboard,
    ) -> Keyed {
        let Some(command) = command_for(key, typed, ctrl, alt, shift, platform) else { return Keyed::Ignored };
        let keyed = self.apply(command.clone(), clipboard);
        // Editing keys are the field's even when they change nothing (Backspace on an empty line,
        // Ctrl+A twice): they must not fall through to the host's shortcuts.
        match (keyed, &command) {
            (Keyed::Ignored, Command::Move(_) | Command::Select(_)) => Keyed::Ignored,
            (Keyed::Ignored, _) => Keyed::Moved,
            (keyed, _) => keyed,
        }
    }

    /// The text as drawn: the part before the caret, the selection on the theme's wash, the rest;
    /// `caret` stands at the caret when nothing is selected. `text` draws a run of text in the host's
    /// own style; a masked field draws bullets.
    pub fn view(&self, text: impl Fn(String) -> AnyElement, caret: Option<AnyElement>) -> Div {
        self.view_from(0, text, caret)
    }

    /// [`KeyField::view`] of the text from byte `from` on (a host draws what comes before it its own
    /// way, the launcher's verb tag); a caret or selection before `from` is drawn at its start.
    pub fn view_from(&self, from: usize, text: impl Fn(String) -> AnyElement, caret: Option<AnyElement>) -> Div {
        let shown: String = if self.policy.masked {
            self.buffer.text().chars().map(|_| '•').collect()
        } else {
            self.buffer.text().to_string()
        };
        let to_shown = |offset: usize| {
            if self.policy.masked {
                self.buffer.text()[..offset].chars().count() * '•'.len_utf8()
            } else {
                offset
            }
        };
        let from = to_shown(from.min(self.buffer.text().len()));
        let selection = self.buffer.selection();
        let (start, end) = (to_shown(selection.start).max(from) - from, to_shown(selection.end).max(from) - from);
        let shown = &shown[from..];
        let row = div().flex().items_center().min_w_0().overflow_hidden();
        if start == end {
            let caret_at = to_shown(self.buffer.caret()).max(from) - from;
            let row = row.when(caret_at > 0, |r| r.child(text(shown[..caret_at].to_string())));
            let row = row.children(caret);
            row.when(caret_at < shown.len(), |r| r.child(text(shown[caret_at..].to_string())))
        } else {
            row.when(start > 0, |r| r.child(text(shown[..start].to_string())))
                .child(div().bg(style::selection()).child(text(shown[start..end].to_string())))
                .when(end < shown.len(), |r| r.child(text(shown[end..].to_string())))
        }
    }
}

/// The editing command a key is, if any.
fn command_for(key: &str, typed: Option<&str>, ctrl: bool, alt: bool, shift: bool, platform: bool) -> Option<Command> {
    if let Some(k) = edit_key(key, ctrl, alt, shift, platform) {
        return Some(match k {
            EditKey::Left => Command::Move(Motion::Left),
            EditKey::Right => Command::Move(Motion::Right),
            EditKey::SelectLeft => Command::Select(Motion::Left),
            EditKey::SelectRight => Command::Select(Motion::Right),
            EditKey::WordLeft => Command::Move(Motion::WordLeft),
            EditKey::WordRight => Command::Move(Motion::WordRight),
            EditKey::SelectWordLeft => Command::Select(Motion::WordLeft),
            EditKey::SelectWordRight => Command::Select(Motion::WordRight),
            EditKey::Home | EditKey::DocStart => Command::Move(Motion::DocStart),
            EditKey::End | EditKey::DocEnd => Command::Move(Motion::DocEnd),
            EditKey::SelectHome | EditKey::SelectDocStart => Command::Select(Motion::DocStart),
            EditKey::SelectEnd | EditKey::SelectDocEnd => Command::Select(Motion::DocEnd),
            EditKey::SelectAll => Command::SelectAll,
            EditKey::Delete => Command::Delete,
            EditKey::DeleteWordBackward => Command::DeleteWordLeft,
            EditKey::DeleteWordForward => Command::DeleteWordRight,
            EditKey::Copy => Command::Copy,
            EditKey::Cut => Command::Cut,
            EditKey::Paste => Command::Paste,
            EditKey::Undo => Command::Undo,
            EditKey::Redo => Command::Redo,
        });
    }
    if key == "backspace" && !(ctrl || alt || platform) {
        return Some(Command::Backspace);
    }
    let text = typed.filter(|t| !t.is_empty() && !(ctrl || alt || platform) && !t.chars().any(char::is_control))?;
    Some(Command::Type(text.to_string()))
}

/// The system clipboard, for [`KeyField::key`] in an app.
pub struct AppClipboard<'a>(pub &'a mut App);

impl Clipboard for AppClipboard<'_> {
    fn read_text(&mut self) -> Option<String> {
        self.0.read_from_clipboard().and_then(|item| item.text())
    }

    fn write_text(&mut self, text: String) {
        self.0.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Mock(Option<String>);

    impl Clipboard for Mock {
        fn read_text(&mut self) -> Option<String> {
            self.0.clone()
        }
        fn write_text(&mut self, text: String) {
            self.0 = Some(text);
        }
    }

    fn press(f: &mut KeyField, clip: &mut Mock, key: &str, ctrl: bool, shift: bool) -> Keyed {
        f.key(key, None, ctrl, false, shift, false, clip)
    }

    fn typ(f: &mut KeyField, clip: &mut Mock, text: &str) {
        for ch in text.chars() {
            let s = ch.to_string();
            assert_eq!(f.key(&s, Some(&s), false, false, false, false, clip), Keyed::Changed);
        }
    }

    #[test]
    fn typing_and_backspace_edit_at_the_caret() {
        let (mut f, mut c) = (KeyField::new(), Mock::default());
        typ(&mut f, &mut c, "çalışma");
        assert_eq!(f.text(), "çalışma");
        assert_eq!(press(&mut f, &mut c, "left", false, false), Keyed::Moved);
        assert_eq!(press(&mut f, &mut c, "backspace", false, false), Keyed::Changed);
        assert_eq!(f.text(), "çalışa");
        assert_eq!(press(&mut f, &mut c, "home", false, false), Keyed::Moved);
        typ(&mut f, &mut c, "ö");
        assert_eq!(f.text(), "öçalışa");
    }

    #[test]
    fn word_keys_selection_and_the_clipboard() {
        let (mut f, mut c) = (KeyField::new(), Mock::default());
        f.set_text("bir iki üç");
        assert_eq!(press(&mut f, &mut c, "backspace", true, false), Keyed::Changed);
        assert_eq!(f.text(), "bir iki ");
        press(&mut f, &mut c, "left", true, true);
        assert_eq!(&f.text()[f.selection()], "iki ");
        assert_eq!(press(&mut f, &mut c, "x", true, false), Keyed::Changed);
        assert_eq!(c.0.as_deref(), Some("iki "));
        assert_eq!(f.text(), "bir ");
        assert_eq!(press(&mut f, &mut c, "v", true, false), Keyed::Changed);
        assert_eq!(f.text(), "bir iki ");
        assert_eq!(press(&mut f, &mut c, "z", true, false), Keyed::Changed);
        assert_eq!(f.text(), "bir ");
        assert_eq!(press(&mut f, &mut c, "a", true, false), Keyed::Moved);
        assert_eq!(press(&mut f, &mut c, "c", true, false), Keyed::Moved);
        assert_eq!(c.0.as_deref(), Some("bir "));
    }

    #[test]
    fn the_host_keeps_its_keys() {
        let (mut f, mut c) = (KeyField::new(), Mock::default());
        f.set_text("abc");
        for key in ["enter", "escape", "tab", "up", "down", "pageup"] {
            assert_eq!(f.key(key, None, false, false, false, false, &mut c), Keyed::Ignored, "{key}");
        }
        assert_eq!(f.key("n", Some("n"), true, false, false, false, &mut c), Keyed::Ignored);
        assert_eq!(f.key("1", Some("1"), false, true, false, false, &mut c), Keyed::Ignored);
        // A move with nowhere to go is left to the host too (Right at the end).
        assert_eq!(press(&mut f, &mut c, "right", false, false), Keyed::Ignored);
        // Backspace on an empty field is still the field's.
        f.clear();
        assert_eq!(press(&mut f, &mut c, "backspace", false, false), Keyed::Moved);
    }

    #[test]
    fn pasted_lines_become_one_line_and_set_text_keeps_one_line() {
        let (mut f, mut c) = (KeyField::new(), Mock(Some("a\nb".into())));
        press(&mut f, &mut c, "v", true, false);
        assert_eq!(f.text(), "a b");
        f.set_text("x\r\ny");
        assert_eq!(f.text(), "x y");
    }

    #[test]
    fn a_masked_field_keeps_its_text() {
        let (mut f, mut c) = (KeyField::masked(), Mock::default());
        typ(&mut f, &mut c, "sk-1");
        press(&mut f, &mut c, "a", true, false);
        press(&mut f, &mut c, "c", true, false);
        press(&mut f, &mut c, "x", true, false);
        assert_eq!(c.0, None);
        assert_eq!(f.text(), "sk-1");
    }

    #[test]
    fn max_chars_stops_typing() {
        let (mut f, mut c) = (KeyField::new(), Mock::default());
        f.set_max_chars(Some(3));
        typ(&mut f, &mut c, "abc");
        assert_eq!(f.key("d", Some("d"), false, false, false, false, &mut c), Keyed::Moved);
        assert_eq!(f.text(), "abc");
    }
}
