//! A multi-line text input built on [`EditBuffer`].
//!
//! The component wraps soft lines, grows from one row to `max_rows`, scrolls internally to keep
//! the caret visible (the wheel scrolls it too; the next edit or caret move brings the caret back
//! into view), and reports submit, cancel, change and mention events.
//!
//! Editing works the same in every app: Ctrl+C/X/V/A/Z, Ctrl+Shift+Z (and Ctrl+Y), Ctrl+Insert,
//! Shift+Insert, Shift+Delete; on Linux a selection is offered as the primary selection and a middle
//! click pastes it. A right click opens the text menu (textmenu.rs). A masked input (passwords) shows
//! bullets and never gives its text away: no cut, copy or primary selection.
//!
//! Keys (Shift with any movement extends the selection from its anchor):
//!
//! | Key | Does |
//! |---|---|
//! | Left / Right | one grapheme cluster (a selection collapses to its edge) |
//! | Ctrl+Left / Ctrl+Right | one word |
//! | Home / End | line start / end (the logical line) |
//! | Ctrl+Home / Ctrl+End | document start / end |
//! | Up / Down | one wrapped row, keeping the column (first / last row: document start / end) |
//! | Ctrl+A | select all |
//! | Backspace / Delete | one cluster, or the selection |
//! | Ctrl+Backspace / Ctrl+Delete | to the word start / end |
//! | Ctrl+C, Ctrl+Insert | copy |
//! | Ctrl+X, Shift+Delete | cut |
//! | Ctrl+V, Shift+Insert | paste (one-line fields turn line breaks into spaces) |
//! | Ctrl+Z / Ctrl+Shift+Z, Ctrl+Y | undo / redo |
//! | Enter | submit (a text area: a line break) |
//! | Shift+Enter | a line break (one-line fields: nothing) |
//! | Ctrl+Enter | submit in a text area |
//! | Tab | left to the host (focus moves), or types a tab (`set_tab_inserts`) |
//! | Escape | cancel |
//!
//! Mouse: click places the caret, drag selects, double click selects a word, triple click the line
//! (a one-line or masked field: everything), Shift+click extends, right click opens the text menu,
//! middle click pastes the primary selection (Linux).
//!
//! A one-line field (`set_single_line`) never wraps: it scrolls sideways to keep the caret in sight.
//! A multi-line field wraps, grows to `max_rows` and then scrolls. The editing model itself (every
//! rule above that is not about pixels) lives in edit.rs and is unit tested there.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    actions, div, fill, font, point, px, relative, size, AnyElement, App, AvailableSpace, Bounds,
    ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, GlobalElementId, Hsla,
    InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, Render, ScrollEvent, SharedString, Style, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, WrappedLine, prelude::*,
};

use crate::edit::{normalize_newlines, Clipboard, Command, EditBuffer, Motion, Policy};
use crate::style;
use crate::textmenu::{Ask, Command as MenuCommand, Row, TextMenu};

// Actions that move the caret or edit the buffer under the `OsTextInput` key context.
actions!(
    os_text_input,
    [
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Up,
        Down,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        InsertTab,
        Backspace,
        Delete,
        DeleteWordBackward,
        DeleteWordForward,
        SelectAll,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        Newline,
        Submit,
        Cancel,
        MenuUp,
        MenuDown,
        MenuPick,
        MenuClose,
    ]
);

/// Register the input's key bindings. Call once while building the application.
pub fn bind_keys(cx: &mut App) {
    let context = Some("OsTextInput");
    cx.bind_keys([
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("ctrl-left", WordLeft, context),
        KeyBinding::new("ctrl-right", WordRight, context),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, context),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-home", DocStart, context),
        KeyBinding::new("ctrl-end", DocEnd, context),
        KeyBinding::new("ctrl-shift-home", SelectDocStart, context),
        KeyBinding::new("ctrl-shift-end", SelectDocEnd, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("ctrl-backspace", DeleteWordBackward, context),
        KeyBinding::new("ctrl-delete", DeleteWordForward, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-insert", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("shift-delete", Cut, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("shift-insert", Paste, context),
        KeyBinding::new("ctrl-z", Undo, context),
        KeyBinding::new("ctrl-shift-z", Redo, context),
        KeyBinding::new("ctrl-y", Redo, context),
        KeyBinding::new("shift-enter", Newline, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new("escape", Cancel, context),
    ]);
    // A text area (`set_enter_newline`): Enter breaks the line, Ctrl+Enter submits.
    let area = Some("OsTextArea");
    cx.bind_keys([KeyBinding::new("enter", Newline, area), KeyBinding::new("ctrl-enter", Submit, area)]);
    // A field that types tabs (`set_tab_inserts`); elsewhere Tab is left to the host.
    cx.bind_keys([KeyBinding::new("tab", InsertTab, Some("OsTabInsert"))]);
    // While the text menu is open (bound later, so these outrank the input's own keys).
    let menu = Some("OsTextMenu");
    cx.bind_keys([
        KeyBinding::new("up", MenuUp, menu),
        KeyBinding::new("down", MenuDown, menu),
        KeyBinding::new("enter", MenuPick, menu),
        KeyBinding::new("escape", MenuClose, menu),
    ]);
}

/// An editing key a host forwards to an input that does not have the keyboard (the shell's dock input
/// while its desktop surface holds it): the same keys `bind_keys` binds, less the ones a host steers
/// itself (Enter, Escape, Up, Down, Backspace).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Left,
    Right,
    SelectLeft,
    SelectRight,
    WordLeft,
    WordRight,
    SelectWordLeft,
    SelectWordRight,
    Home,
    End,
    SelectHome,
    SelectEnd,
    DocStart,
    DocEnd,
    SelectDocStart,
    SelectDocEnd,
    SelectAll,
    Delete,
    DeleteWordBackward,
    DeleteWordForward,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

/// The forwarded keys, as `bind_keys` writes them (modifiers in the order ctrl, alt, shift).
const EDIT_KEYS: &[(&str, EditKey)] = &[
    ("left", EditKey::Left),
    ("right", EditKey::Right),
    ("shift-left", EditKey::SelectLeft),
    ("shift-right", EditKey::SelectRight),
    ("ctrl-left", EditKey::WordLeft),
    ("ctrl-right", EditKey::WordRight),
    ("ctrl-shift-left", EditKey::SelectWordLeft),
    ("ctrl-shift-right", EditKey::SelectWordRight),
    ("home", EditKey::Home),
    ("end", EditKey::End),
    ("shift-home", EditKey::SelectHome),
    ("shift-end", EditKey::SelectEnd),
    ("ctrl-home", EditKey::DocStart),
    ("ctrl-end", EditKey::DocEnd),
    ("ctrl-shift-home", EditKey::SelectDocStart),
    ("ctrl-shift-end", EditKey::SelectDocEnd),
    ("ctrl-a", EditKey::SelectAll),
    ("delete", EditKey::Delete),
    ("ctrl-backspace", EditKey::DeleteWordBackward),
    ("ctrl-delete", EditKey::DeleteWordForward),
    ("ctrl-c", EditKey::Copy),
    ("ctrl-insert", EditKey::Copy),
    ("ctrl-x", EditKey::Cut),
    ("shift-delete", EditKey::Cut),
    ("ctrl-v", EditKey::Paste),
    ("shift-insert", EditKey::Paste),
    ("ctrl-z", EditKey::Undo),
    ("ctrl-shift-z", EditKey::Redo),
    ("ctrl-y", EditKey::Redo),
];

/// The editing key a keystroke is (`key` as GPUI names it, its modifiers), if any. Super never edits.
pub fn edit_key(key: &str, ctrl: bool, alt: bool, shift: bool, platform: bool) -> Option<EditKey> {
    if platform {
        return None;
    }
    let mut name = String::new();
    for (on, m) in [(ctrl, "ctrl-"), (alt, "alt-"), (shift, "shift-")] {
        if on {
            name.push_str(m);
        }
    }
    name.push_str(&key.to_lowercase());
    EDIT_KEYS.iter().find(|(k, _)| *k == name).map(|(_, e)| *e)
}

/// Events emitted by [`TextInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    Submit(String),
    Cancel,
    Changed,
    /// The mention before the caret changed: its trigger (`@` or `$`) and query, or none.
    Mention(Option<(char, String)>),
}

const LINE_HEIGHT: f32 = 22.0;
const FONT_SIZE: f32 = style::size::BODY + 1.0;
const PLACEHOLDER_SIZE: f32 = 13.0;
const CARET_WIDTH: f32 = 2.0;
/// The placeholder starts this far right, so the caret (at x = 0) stands just before its first letter.
const PLACEHOLDER_INDENT: f32 = CARET_WIDTH + 4.0;
const DOUBLE_CLICK_MS: u128 = 300;
const DOUBLE_CLICK_DISTANCE: f64 = 4.0;
/// What a masked input shows for each character.
const BULLET: char = '•';

/// The editable text entity.
pub struct TextInput {
    focus_handle: FocusHandle,
    buffer: EditBuffer,
    placeholder: SharedString,
    max_rows: usize,
    locked: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<TextLayout>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll_row: usize,
    /// The view follows the caret; the wheel lets go of it until the next edit or caret move.
    follow: bool,
    /// Wheel travel not yet turned into whole rows (px).
    wheel: f32,
    is_selecting: bool,
    /// The last press: when, where, and how many presses in a row (1 to 3).
    last_click: Option<(Instant, Point<Pixels>, usize)>,
    /// The column Up / Down keep while they walk rows (None after any other move).
    goal_x: Option<Pixels>,
    /// A one-line field's sideways scroll (px), kept at the last paint.
    scroll_x: f32,
    /// Tab types a tab instead of going to the host.
    tab_inserts: bool,
    /// The host forwards keys to the field (it keeps the keyboard): the caret shows without focus.
    forwarded: bool,
    last_mention: Option<(char, String)>,
    masked: bool,
    /// One line only: Shift+Enter adds nothing and pasted text keeps its first line.
    single_line: bool,
    /// A text area: Enter breaks the line and Ctrl+Enter submits.
    enter_newline: bool,
    /// Focus (true) or let go of the keyboard (false) at the next paint (the host has no window).
    focus_request: Option<bool>,
    /// Called with the text when the input loses the keyboard; `blur_sub` watches for it once painted.
    blur: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    blur_sub: Option<gpui::Subscription>,
    family: SharedString,
    font_size: f32,
    /// The words' own colour and weight (a field drawn over a picture), else the theme's ink at normal weight.
    ink: Option<Hsla>,
    weight: gpui::FontWeight,
    line_height: f32,
    menu: Option<TextMenu>,
    /// A closed text menu tucking away (it takes no input; dropped once folded).
    menu_leaving: Option<TextMenu>,
    ask: Option<Ask>,
    /// The text last offered as the primary selection.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    primary: String,
}

impl TextInput {
    pub fn new(cx: &mut Context<Self>, placeholder: impl Into<SharedString>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            buffer: EditBuffer::new(),
            placeholder: placeholder.into(),
            max_rows: 3,
            locked: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_row: 0,
            follow: true,
            wheel: 0.0,
            is_selecting: false,
            last_click: None,
            goal_x: None,
            scroll_x: 0.0,
            tab_inserts: false,
            forwarded: false,
            last_mention: None,
            masked: false,
            single_line: false,
            enter_newline: false,
            focus_request: None,
            blur: None,
            blur_sub: None,
            family: SharedString::new_static(style::sans()),
            font_size: FONT_SIZE,
            ink: None,
            weight: gpui::FontWeight::NORMAL,
            line_height: LINE_HEIGHT,
            menu: None,
            menu_leaving: None,
            ask: None,
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            primary: String::new(),
        }
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn set_text(&mut self, text: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.into();
        self.edit(window, cx, |buffer| buffer.set_text(text));
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text("", window, cx);
    }

    /// Selects `range` (UTF-8 byte offsets, clamped to the text).
    pub fn select_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.select_range(range);
        self.selection_changed(window, cx);
    }

    /// The selected range (UTF-8 byte offsets; empty at the caret).
    pub fn selection(&self) -> Range<usize> {
        self.buffer.selection()
    }

    pub fn insert_at_caret(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, |buffer| buffer.insert(text));
    }

    /// Replace the active mention, trigger included, with `text`.
    pub fn replace_mention(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, |buffer| {
            buffer.replace_mention(text);
        });
    }

    /// Rows shown at the last paint (1 to `max_rows`).
    pub fn rows(&self) -> usize {
        self.last_layout.as_ref().map_or(1, |layout| layout.rows.clamp(1, self.max_rows))
    }

    pub fn set_max_rows(&mut self, rows: usize, cx: &mut Context<Self>) {
        self.max_rows = rows.max(1);
        self.scroll_row = 0;
        cx.notify();
    }

    /// Read-only: the text can be selected and copied but not changed, and no caret shows.
    pub fn set_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.locked = locked;
        cx.notify();
    }

    /// The most characters the field takes (None: no limit); typing and pasting stop there.
    pub fn set_max_chars(&mut self, max: Option<usize>) {
        self.buffer.set_max_chars(max);
    }

    /// Tab types a tab character (true) or is left to the host to move the focus (false, the default).
    pub fn set_tab_inserts(&mut self, on: bool, cx: &mut Context<Self>) {
        self.tab_inserts = on;
        cx.notify();
    }

    /// The host keeps the keyboard and forwards keys ([`TextInput::forward_key`]): the caret shows
    /// while the field is not focused.
    pub fn set_forwarded(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.forwarded != on {
            self.forwarded = on;
            cx.notify();
        }
    }

    /// A password field: bullets instead of the text, and no cut, copy or primary selection.
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        self.masked = masked;
        cx.notify();
    }

    /// A one-line field (forms, search): one row, no line breaks typed or pasted.
    pub fn set_single_line(&mut self, cx: &mut Context<Self>) {
        self.single_line = true;
        self.set_max_rows(1, cx);
    }

    /// The text's font family, size and row height (the placeholder keeps its own small mono).
    pub fn set_text_style(&mut self, family: impl Into<SharedString>, size: f32, line_height: f32, cx: &mut Context<Self>) {
        self.family = family.into();
        self.font_size = size;
        self.line_height = line_height;
        cx.notify();
    }

    /// The text style and the words' own ink and weight (`ink` None: the theme's), for a field drawn
    /// over content (a text edited in place on a picture). Repaints only when something changed.
    pub fn set_look(&mut self, family: impl Into<SharedString>, size: f32, line_height: f32, ink: Option<gpui::Rgba>, weight: gpui::FontWeight, cx: &mut Context<Self>) {
        let family = family.into();
        let ink: Option<Hsla> = ink.map(Into::into);
        if (&family, size, line_height, ink, weight) != (&self.family, self.font_size, self.line_height, self.ink, self.weight) {
            self.family = family;
            self.font_size = size;
            self.line_height = line_height;
            self.ink = ink;
            self.weight = weight;
            cx.notify();
        }
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        let placeholder = placeholder.into();
        if placeholder != self.placeholder {
            self.placeholder = placeholder;
            cx.notify();
        }
    }

    /// Replaces the text from the host (no Changed event, the caret at the end): a field showing a value
    /// that changed elsewhere. Needs no window, so a host can call it while drawing.
    pub fn replace_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.close_menu();
        self.buffer.set_text(normalize_newlines(&text.into()));
        self.scroll_row = 0;
        cx.notify();
    }

    /// A text area: Enter breaks the line, Ctrl+Enter submits (Shift+Enter still breaks it too).
    pub fn set_enter_newline(&mut self, on: bool, cx: &mut Context<Self>) {
        self.enter_newline = on;
        if on {
            self.single_line = false;
        }
        cx.notify();
    }

    /// Takes the keyboard (true) or lets it go (false) at the next paint.
    pub fn request_focus(&mut self, focus: bool, cx: &mut Context<Self>) {
        self.focus_request = Some(focus);
        cx.notify();
    }

    /// `blur` gets the text whenever the input loses the keyboard (a click elsewhere).
    pub fn on_blur(&mut self, blur: impl Fn(String, &mut Window, &mut App) + 'static) {
        self.blur = Some(Rc::new(blur));
    }

    /// Adds "ask the agent about the selection" to the text menu, under `label` (already in the UI's
    /// language and case); `ask` gets the selected text.
    pub fn on_ask(&mut self, label: impl Into<SharedString>, ask: impl Fn(String, &mut Window, &mut App) + 'static) {
        self.ask = Some((label.into(), Rc::new(ask)));
    }

    /// Applies an editing key a host forwarded ([`edit_key`]): what the bound key does when the input
    /// has the keyboard.
    pub fn apply_key(&mut self, key: EditKey, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            EditKey::Left => self.left(&Left, window, cx),
            EditKey::Right => self.right(&Right, window, cx),
            EditKey::SelectLeft => self.select_left(&SelectLeft, window, cx),
            EditKey::SelectRight => self.select_right(&SelectRight, window, cx),
            EditKey::WordLeft => self.word_left(&WordLeft, window, cx),
            EditKey::WordRight => self.word_right(&WordRight, window, cx),
            EditKey::SelectWordLeft => self.select_word_left(&SelectWordLeft, window, cx),
            EditKey::SelectWordRight => self.select_word_right(&SelectWordRight, window, cx),
            EditKey::Home => self.home(&Home, window, cx),
            EditKey::End => self.end(&End, window, cx),
            EditKey::SelectHome => self.select_home(&SelectHome, window, cx),
            EditKey::SelectEnd => self.select_end(&SelectEnd, window, cx),
            EditKey::DocStart => self.run(Command::Move(Motion::DocStart), window, cx),
            EditKey::DocEnd => self.run(Command::Move(Motion::DocEnd), window, cx),
            EditKey::SelectDocStart => self.run(Command::Select(Motion::DocStart), window, cx),
            EditKey::SelectDocEnd => self.run(Command::Select(Motion::DocEnd), window, cx),
            EditKey::SelectAll => self.select_all(&SelectAll, window, cx),
            EditKey::Delete => self.delete(&Delete, window, cx),
            EditKey::DeleteWordBackward => self.delete_word_backward(&DeleteWordBackward, window, cx),
            EditKey::DeleteWordForward => self.delete_word_forward(&DeleteWordForward, window, cx),
            EditKey::Copy => self.copy(&Copy, window, cx),
            EditKey::Cut => self.cut(&Cut, window, cx),
            EditKey::Paste => TextInput::paste(self, &Paste, window, cx),
            EditKey::Undo => self.undo(&Undo, window, cx),
            EditKey::Redo => self.redo(&Redo, window, cx),
        }
    }

    /// A key from a host that keeps the keyboard (a panel's filter line in the shell): the editing keys
    /// ([`edit_key`]), Backspace, and typed text (`typed`, the keystroke's character). Returns true when
    /// the field took the key; Enter, Escape, Up, Down and Tab are always left to the host.
    #[allow(clippy::too_many_arguments)]
    pub fn forward_key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        ctrl: bool,
        alt: bool,
        shift: bool,
        platform: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match forwarded(key, typed, ctrl, alt, shift, platform) {
            Some(Forwarded::Key(k)) => self.apply_key(k, window, cx),
            Some(Forwarded::Backspace) => self.run(Command::Backspace, window, cx),
            Some(Forwarded::Type(text)) => self.run(Command::Type(text), window, cx),
            None => return false,
        }
        true
    }

    /// The open text menu's bounds in window coordinates (a layer surface that limits its input
    /// region must add them, or the menu can't be clicked).
    pub fn menu_bounds(&self) -> Option<Bounds<Pixels>> {
        self.menu.as_ref().map(TextMenu::bounds)
    }

    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut EditBuffer),
    ) {
        self.close_menu();
        self.follow = true;
        self.goal_x = None;
        let before = self.buffer.text().to_string();
        edit(&mut self.buffer);
        if before != self.buffer.text() {
            window.notify_text_input_changed(&self.focus_handle);
            cx.emit(TextInputEvent::Changed);
        }
        window.notify_text_selection_changed(&self.focus_handle);
        self.sync_mention(cx);
        cx.notify();
    }

    fn policy(&self) -> Policy {
        Policy {
            single_line: self.single_line,
            masked: self.masked,
            read_only: self.locked,
            tab_inserts: self.tab_inserts,
        }
    }

    /// Runs an editing command (edit.rs) against the system clipboard.
    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu();
        self.follow = true;
        self.goal_x = None;
        let policy = self.policy();
        let changed = self.buffer.apply(&command, &policy, &mut AppClipboard(cx));
        if changed {
            window.notify_text_input_changed(&self.focus_handle);
            cx.emit(TextInputEvent::Changed);
        } else {
            self.offer_primary(cx);
        }
        window.notify_text_selection_changed(&self.focus_handle);
        self.sync_mention(cx);
        cx.notify();
    }

    fn selection_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow = true;
        window.notify_text_selection_changed(&self.focus_handle);
        self.sync_mention(cx);
        self.offer_primary(cx);
        cx.notify();
    }

    /// Offers a finished selection as the primary selection (a middle click pastes it elsewhere).
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn offer_primary(&mut self, cx: &mut Context<Self>) {
        let text = self.buffer.selected_text();
        if self.masked || self.is_selecting || text.is_empty() || text == self.primary {
            return;
        }
        self.primary = text.to_string();
        cx.write_to_primary(ClipboardItem::new_string(self.primary.clone()));
    }

    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    fn offer_primary(&mut self, _cx: &mut Context<Self>) {}

    /// Text coming in (paste, typing, IME): line ends normalized; a one-line field gets spaces for them.
    fn incoming(&self, text: &str) -> String {
        self.policy().incoming(text)
    }

    /// The text as drawn: the text itself, or a bullet per character when masked.
    fn display(&self) -> Cow<'_, str> {
        if self.masked {
            Cow::Owned(std::iter::repeat_n(BULLET, self.buffer.text().chars().count()).collect())
        } else {
            Cow::Borrowed(self.buffer.text())
        }
    }

    /// A text offset as an offset into the drawn text.
    fn to_display(&self, offset: usize) -> usize {
        if self.masked { masked_offset(self.buffer.text(), offset) } else { offset }
    }

    /// An offset into the drawn text as a text offset.
    fn from_display(&self, offset: usize) -> usize {
        if self.masked { unmasked_offset(self.buffer.text(), offset) } else { offset }
    }

    fn sync_mention(&mut self, cx: &mut Context<Self>) {
        let query = self.buffer.mention_query();
        if self.last_mention != query {
            self.last_mention = query.clone();
            cx.emit(TextInputEvent::Mention(query));
        }
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Move(Motion::Left), window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Move(Motion::Right), window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Select(Motion::Left), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Select(Motion::Right), window, cx);
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Move(Motion::WordLeft), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Move(Motion::WordRight), window, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Select(Motion::WordLeft), window, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Select(Motion::WordRight), window, cx);
    }

    /// Up / Down walk the wrapped rows as drawn, keeping the column they started from; without a
    /// layout that matches the text they walk logical lines (edit.rs).
    fn vertical(&mut self, down: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.row_target(down) {
            Some((target, goal)) => {
                self.close_menu();
                self.buffer.move_to(target, extend);
                self.goal_x = Some(goal);
                self.selection_changed(window, cx);
            }
            None => {
                let motion = if down { Motion::Down } else { Motion::Up };
                let command = if extend { Command::Select(motion) } else { Command::Move(motion) };
                self.run(command, window, cx);
            }
        }
    }

    /// The offset one drawn row up or down from the caret, at the goal column, and that column.
    fn row_target(&self, down: bool) -> Option<(usize, Pixels)> {
        let layout = self.last_layout.as_ref()?;
        if self.buffer.text().is_empty() || layout.text.as_ref() != self.display().as_ref() {
            return None;
        }
        let (row, x) = layout.position_for_index(self.to_display(self.buffer.caret()));
        let goal = self.goal_x.unwrap_or(x);
        let target_row = match (down, row) {
            (false, 0) => return Some((0, goal)),
            (false, row) => row - 1,
            (true, row) if row + 1 >= layout.rows => return Some((self.buffer.text().len(), goal)),
            (true, row) => row + 1,
        };
        let line = layout.lines.get(layout.line_index_for_row(target_row))?;
        let local_row = target_row.saturating_sub(line.row_start).min(line.row_count() - 1);
        let local = point(goal, px(local_row as f32 * layout.lh + layout.lh / 2.0));
        let index = match line.wrapped.closest_index_for_position(local, px(layout.lh)) {
            Ok(index) | Err(index) => index,
        };
        Some((self.from_display(line.start + index.min(line.content_len())), goal))
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(false, false, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(true, false, window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(false, true, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(true, true, window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Move(Motion::LineStart), window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Move(Motion::LineEnd), window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Select(Motion::LineStart), window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Select(Motion::LineEnd), window, cx);
    }

    fn doc_start(&mut self, _: &DocStart, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Move(Motion::DocStart), window, cx);
    }

    fn doc_end(&mut self, _: &DocEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Move(Motion::DocEnd), window, cx);
    }

    fn select_doc_start(&mut self, _: &SelectDocStart, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Select(Motion::DocStart), window, cx);
    }

    fn select_doc_end(&mut self, _: &SelectDocEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Select(Motion::DocEnd), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::SelectAll, window, cx);
    }

    fn insert_tab(&mut self, _: &InsertTab, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Tab, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Backspace, window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Delete, window, cx);
    }

    fn delete_word_backward(&mut self, _: &DeleteWordBackward, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::DeleteWordLeft, window, cx);
    }

    fn delete_word_forward(&mut self, _: &DeleteWordForward, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::DeleteWordRight, window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Paste, window, cx);
    }

    fn copy(&mut self, _: &Copy, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Copy, window, cx);
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Cut, window, cx);
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        self.run(Command::Undo, window, cx);
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        self.run(Command::Redo, window, cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Command::Newline, window, cx);
    }

    fn submit(&mut self, _: &Submit, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Submit(self.buffer.text().to_string()));
    }

    fn cancel(&mut self, _: &Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Cancel);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        window.request_virtual_keyboard();

        let index = self.index_for_mouse_position(event.position);
        let now = Instant::now();
        let count = click_count(
            self.last_click.map(|(time, position, count)| {
                (now.duration_since(time).as_millis(), f64::from((position - event.position).magnitude()), count)
            }),
            event.modifiers.shift,
        );
        self.last_click = Some((now, event.position, count));

        self.close_menu();
        self.goal_x = None;
        match count {
            // A one-line or masked field has one "line": all of it.
            3 if self.single_line || self.masked => self.buffer.select_all(),
            3 => self.buffer.select_line_at(index),
            2 if self.masked => self.buffer.select_all(),
            2 => self.buffer.select_word_at(index),
            _ => self.buffer.move_to(index, event.modifiers.shift),
        }
        self.is_selecting = count == 1;
        self.selection_changed(window, cx);
    }

    /// The wheel scrolls the rows (whole rows, the rest kept for the next event) and lets go of the
    /// caret; an input with nothing hidden leaves the wheel to what is under it.
    fn on_scroll_wheel(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self.last_layout.as_ref() else { return };
        let visible = layout.rows.min(self.max_rows).max(1);
        let max = layout.rows.saturating_sub(visible);
        if max == 0 {
            return;
        }
        cx.stop_propagation();
        self.wheel += f32::from(event.delta.pixel_delta(px(self.line_height)).y);
        let rows = (self.wheel / self.line_height).trunc();
        if rows == 0.0 {
            return;
        }
        self.wheel -= rows * self.line_height;
        self.scroll_row = (self.scroll_row as isize - rows as isize).clamp(0, max as isize) as usize;
        self.follow = false;
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.is_selecting = false;
            self.offer_primary(cx);
        }
    }

    /// Right click: the caret moves to the pointer unless it lands inside the selection, then the
    /// text menu opens there.
    fn on_right_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        let index = self.index_for_mouse_position(event.position);
        let selection = self.buffer.selection();
        if selection.is_empty() || index < selection.start || index > selection.end {
            self.buffer.move_to(index, false);
            self.selection_changed(window, cx);
        }
        let selected = !self.buffer.selection().is_empty();
        let editable = !self.locked;
        let clip = cx.read_from_clipboard().and_then(|item| item.text()).is_some_and(|t| !t.is_empty());
        let mut rows: Vec<Row> = vec![
            Some((MenuCommand::Undo, editable && self.buffer.can_undo())),
            Some((MenuCommand::Redo, editable && self.buffer.can_redo())),
            None,
        ];
        if !self.masked {
            rows.push(Some((MenuCommand::Cut, editable && selected)));
            rows.push(Some((MenuCommand::Copy, selected)));
        }
        rows.push(Some((MenuCommand::Paste, editable && clip)));
        rows.push(Some((MenuCommand::Delete, editable && selected)));
        rows.push(None);
        rows.push(Some((MenuCommand::SelectAll, !self.buffer.text().is_empty())));
        let ask = self.ask.as_ref().filter(|_| !self.masked).map(|(label, _)| label.clone());
        if ask.is_some() {
            rows.push(None);
            rows.push(Some((MenuCommand::Ask, selected)));
        }
        self.menu = Some(TextMenu::new(rows, ask, event.position, window.viewport_size()));
        cx.notify();
    }

    /// Middle click pastes the primary selection at the pointer (Linux).
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn on_middle_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        self.close_menu();
        if self.locked {
            return;
        }
        let index = self.index_for_mouse_position(event.position);
        self.buffer.move_to(index, false);
        match cx.read_from_primary().and_then(|item| item.text()) {
            Some(text) => self.run(Command::Type(text), window, cx),
            None => self.selection_changed(window, cx),
        }
    }

    fn run_command(&mut self, command: MenuCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu();
        match command {
            MenuCommand::Undo => self.undo(&Undo, window, cx),
            MenuCommand::Redo => self.redo(&Redo, window, cx),
            MenuCommand::Cut => self.cut(&Cut, window, cx),
            MenuCommand::Copy => self.copy(&Copy, window, cx),
            MenuCommand::Paste => self.paste(&Paste, window, cx),
            MenuCommand::Delete => self.run(Command::Delete, window, cx),
            MenuCommand::SelectAll => self.select_all(&SelectAll, window, cx),
            MenuCommand::Ask => {
                let text = self.buffer.selected_text().to_string();
                if let Some((_, ask)) = self.ask.clone().filter(|_| !text.is_empty() && !self.masked) {
                    ask(text, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn menu_up(&mut self, _: &MenuUp, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.as_mut() {
            menu.move_hover(-1);
            cx.notify();
        }
    }

    fn menu_down(&mut self, _: &MenuDown, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.as_mut() {
            menu.move_hover(1);
            cx.notify();
        }
    }

    fn menu_pick(&mut self, _: &MenuPick, window: &mut Window, cx: &mut Context<Self>) {
        match self.menu.as_ref().and_then(TextMenu::hovered) {
            Some(command) => self.run_command(command, window, cx),
            None => {
                self.close_menu();
                cx.notify();
            }
        }
    }

    /// Closes the text menu: it tucks back into where it grew from (textmenu.rs `leave`).
    fn close_menu(&mut self) {
        if let Some(mut menu) = self.menu.take() {
            menu.leave();
            self.menu_leaving = Some(menu);
        }
    }

    fn menu_close(&mut self, _: &MenuClose, _window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu();
        cx.notify();
    }

    /// The open menu as an element (and a frame request while it moves). It closes once the input
    /// loses the keyboard.
    fn render_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.menu.is_some() && !self.focus_handle.is_focused(window) {
            self.close_menu();
        }
        let leaving = self.menu_leaving.as_mut().map(|m| m.render(Rc::new(|_, _, _| {}), Rc::new(|_, _, _| {}), Rc::new(|_, _| {})));
        if self.menu_leaving.as_ref().is_some_and(TextMenu::gone) {
            self.menu_leaving = None;
        }
        if self.menu_leaving.is_some() {
            window.request_animation_frame();
        }
        let Some(menu) = self.menu.as_mut() else { return leaving };
        let this = cx.entity().downgrade();
        let hover = this.clone();
        let pick = this.clone();
        let element = menu.render(
            Rc::new(move |position, _window, cx| {
                let _ = hover.update(cx, |input, cx| {
                    if input.menu.as_mut().is_some_and(|menu| menu.hover_at(position)) {
                        cx.notify();
                    }
                });
            }),
            Rc::new(move |command, window, cx| {
                let _ = pick.update(cx, |input, cx| input.run_command(command, window, cx));
            }),
            Rc::new(move |_window, cx| {
                let _ = this.update(cx, |input, cx| {
                    input.close_menu();
                    cx.notify();
                });
            }),
        );
        if menu.moving() {
            window.request_animation_frame();
        }
        Some(match leaving {
            Some(l) => div().child(l).child(element).into_any_element(),
            None => element,
        })
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_selecting {
            return;
        }
        let index = self.index_for_mouse_position(event.position);
        self.buffer.move_to(index, true);
        self.selection_changed(window, cx);
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.buffer.text().is_empty() {
            return 0;
        }
        let (Some(bounds), Some(layout)) = (self.last_bounds, self.last_layout.as_ref()) else {
            return self.buffer.text().len();
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.buffer.text().len();
        }

        let lh = self.line_height;
        let row = (f32::from(position.y - bounds.top()) / lh).floor() as usize
            + self.scroll_row;
        if row >= layout.rows {
            return self.buffer.text().len();
        }
        let line_index = layout.line_index_for_row(row);
        let Some(line) = layout.lines.get(line_index) else {
            return self.buffer.text().len();
        };
        let local_row = (row - line.row_start).min(line.row_count().saturating_sub(1));
        let local = point(
            (position.x - bounds.left() + px(self.scroll_x)).max(px(0.0)),
            px(local_row as f32 * lh + lh / 2.0),
        );
        let local_index = match line
            .wrapped
            .closest_index_for_position(local, px(lh))
        {
            Ok(index) | Err(index) => index,
        };
        self.from_display(line.start + local_index.min(line.content_len()))
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.buffer.text().chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.buffer.text().chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn utf8_range(&self, range: &Range<usize>) -> Range<usize> {
        let start = self.offset_from_utf16(range.start);
        let end = self.offset_from_utf16(range.end);
        start.min(end)..start.max(end)
    }
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.utf8_range(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.buffer.text()[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.buffer.selection()),
            reversed: self.buffer.selection_reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.utf8_range(&range_utf16);
        self.buffer.select_range(range);
        self.selection_changed(window, cx);
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.buffer.text().encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        if let Some(text) = item.text() {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked {
            return;
        }
        let text = self.incoming(new_text);
        // Plain typing (no range, no composition) goes through the typing rules (undo by word).
        if range_utf16.is_none() && self.marked_range.is_none() {
            self.run(Command::Type(text), window, cx);
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| self.utf8_range(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.buffer.selection());
        let composing = self.marked_range.take().is_some();
        self.edit(window, cx, |buffer| {
            if composing {
                // The commit ends the composition's undo step.
                buffer.compose(range, &text);
                buffer.break_group();
            } else {
                buffer.replace_range(range, &text);
            }
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| self.utf8_range(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.buffer.selection());
        let text = self.incoming(new_text);
        let mut landed = range.start..range.start;
        self.edit(window, cx, |buffer| {
            // Every preedit of one composition is one undo step (edit.rs `compose`).
            landed = buffer.compose(range.clone(), &text);
            if let Some(selected) = new_selected_range_utf16.as_ref() {
                let composed = &buffer.text()[landed.clone()];
                let start = landed.start + offset_in_utf16(composed, selected.start);
                let end = landed.start + offset_in_utf16(composed, selected.end);
                buffer.select_range(start..end);
            }
        });
        self.marked_range = (!landed.is_empty()).then_some(landed);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.last_layout.as_ref()?;
        if !self.buffer.text().is_empty() && layout.text.as_ref() != self.display() {
            return None;
        }
        let range = self.utf8_range(&range_utf16);
        let (start_row, start_x) = layout.position_for_index(self.to_display(range.start));
        let (end_row, end_x) = layout.position_for_index(self.to_display(range.end));
        let (start_x, end_x) = (start_x - px(self.scroll_x), end_x - px(self.scroll_x));
        let top = element_bounds.top()
            + px((start_row as isize - self.scroll_row as isize) as f32 * self.line_height);
        let bottom = element_bounds.top()
            + px((end_row as isize - self.scroll_row as isize + 1) as f32 * self.line_height);
        Some(Bounds::from_corners(
            point(element_bounds.left() + start_x, top),
            point(element_bounds.left() + end_x, bottom),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, element_bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if !self.buffer.text().is_empty()
            && self
                .last_layout
                .as_ref()
                .is_some_and(|layout| layout.text.as_ref() != self.display())
        {
            return None;
        }
        Some(self.offset_to_utf16(self.index_for_mouse_position(position)))
    }

    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        !self.locked
    }
}

struct TextLayout {
    text: SharedString,
    lines: Vec<Line>,
    rows: usize,
    /// The row height it was shaped for.
    lh: f32,
}

struct Line {
    start: usize,
    end: usize,
    row_start: usize,
    wrapped: WrappedLine,
}

impl Line {
    fn content_len(&self) -> usize {
        self.end - self.start
    }

    fn row_count(&self) -> usize {
        self.wrapped.wrap_boundaries().len() + 1
    }
}

impl TextLayout {
    fn line_index_for_row(&self, row: usize) -> usize {
        self.lines
            .iter()
            .position(|line| row < line.row_start + line.row_count())
            .unwrap_or(self.lines.len().saturating_sub(1))
    }

    fn position_for_index(&self, index: usize) -> (usize, Pixels) {
        let line_index = self
            .lines
            .iter()
            .position(|line| index <= line.end)
            .unwrap_or(self.lines.len().saturating_sub(1));
        let Some(line) = self.lines.get(line_index) else {
            return (0, px(0.0));
        };
        let local = index.saturating_sub(line.start).min(line.content_len());
        let position = line
            .wrapped
            .position_for_index(local, px(self.lh))
            .unwrap_or_else(|| point(px(0.0), px((line.row_count() - 1) as f32 * self.lh)));
        let row_in_line = (f32::from(position.y) / self.lh).round() as usize;
        (line.row_start + row_in_line, position.x)
    }
}

struct PrepaintState {
    layout: Option<TextLayout>,
    scroll_row: usize,
    scroll_x: f32,
    selection: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
}

struct TextElement {
    input: Entity<TextInput>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::View(self.input.entity_id()))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (max_rows, text, placeholder, font) = {
            let input = self.input.read(cx);
            (
                input.max_rows,
                SharedString::from(input.buffer.text()),
                input.placeholder.clone(),
                (input.family.clone(), input.font_size.to_bits(), input.line_height.to_bits(), input.weight.0.to_bits()),
            )
        };
        let measure_input = self.input.clone();
        let key = (self.input.entity_id(), max_rows, text, placeholder, font);

        let mut style = Style::default();
        style.size.width = relative(1.0).into();

        let layout_id = window.request_keyed_measured_layout(
            style,
            key,
            move |known, available, window, cx| {
                let width = known
                    .width
                    .or_else(|| match available.width {
                        AvailableSpace::Definite(width) => Some(width),
                        AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
                    })
                    .unwrap_or(px(0.0));
                let wrap = (width > px(0.0)).then_some(width);
                let input = measure_input.read(cx);
                let layout = shape(&input, wrap, window);
                let rows = layout.rows.clamp(1, input.max_rows);
                size(width, px(rows as f32 * input.line_height))
            },
        );

        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let wrap = (bounds.size.width > px(0.0)).then_some(bounds.size.width);
        let (layout, scroll_row, scroll_x, selection, caret) = {
            let input = self.input.read(cx);
            let layout = shape(&input, wrap, window);
            let visible = layout.rows.min(input.max_rows).max(1);
            let max_scroll = layout.rows.saturating_sub(visible);
            let (caret_row, caret_x) = layout.position_for_index(input.to_display(input.buffer.caret()));
            let scroll_row = scroll_for(input.scroll_row, caret_row, visible, max_scroll, input.follow);
            // A one-line field slides sideways instead of wrapping.
            let scroll_x = if input.single_line && !input.buffer.text().is_empty() {
                let content = layout.lines.first().map_or(0.0, |line| f32::from(line.wrapped.unwrapped_layout.width));
                hscroll_for(input.scroll_x, f32::from(caret_x), f32::from(bounds.size.width), content)
            } else {
                0.0
            };
            let selection = selection_quads(&input, &layout, bounds, scroll_row, scroll_x);
            let caret = caret_quad(&input, &layout, bounds, scroll_row, scroll_x);
            (layout, scroll_row, scroll_x, selection, caret)
        };
        PrepaintState {
            layout: Some(layout),
            scroll_row,
            scroll_x,
            selection,
            caret,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus_handle, locked, forwarded, indent) = {
            let input = self.input.read(cx);
            let indent = if input.buffer.text().is_empty() { PLACEHOLDER_INDENT } else { 0.0 };
            (input.focus_handle.clone(), input.locked, input.forwarded, indent - prepaint.scroll_x)
        };

        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        let mask = ContentMask { bounds };
        window.with_content_mask(Some(mask), |window| {
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(quad);
            }
            if let Some(layout) = prepaint.layout.as_ref() {
                for line in &layout.lines {
                    let row_offset = line.row_start as isize - prepaint.scroll_row as isize;
                    let origin = point(
                        bounds.left() + px(indent),
                        bounds.top() + px(row_offset as f32 * layout.lh),
                    );
                    let _ = line.wrapped.paint(
                        origin,
                        px(layout.lh),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            }
            if !locked && (forwarded || focus_handle.is_focused(window)) {
                if let Some(caret) = prepaint.caret.take() {
                    window.paint_quad(caret);
                }
            }
        });

        let layout = prepaint.layout.take();
        let (scroll_row, scroll_x) = (prepaint.scroll_row, prepaint.scroll_x);
        self.input.update(cx, |input, _cx| {
            input.last_layout = layout;
            input.last_bounds = Some(bounds);
            input.scroll_row = scroll_row;
            input.scroll_x = scroll_x;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.focus_request.take() {
            Some(true) => window.focus(&self.focus_handle, cx),
            Some(false) if self.focus_handle.is_focused(window) => window.blur(cx),
            _ => {}
        }
        if self.blur.is_some() && self.blur_sub.is_none() {
            self.blur_sub = Some(cx.on_blur(&self.focus_handle, window, |this, window, cx| {
                if let Some(blur) = this.blur.clone() {
                    blur(this.buffer.text().to_string(), window, cx);
                }
            }));
        }
        let menu = self.render_menu(window, cx);
        let context = key_context(self.enter_newline, self.tab_inserts, menu.is_some());
        let input = div()
            .flex()
            .w_full()
            .key_context(context.as_str())
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::doc_start))
            .on_action(cx.listener(Self::doc_end))
            .on_action(cx.listener(Self::select_doc_start))
            .on_action(cx.listener(Self::select_doc_end))
            .on_action(cx.listener(Self::insert_tab))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_backward))
            .on_action(cx.listener(Self::delete_word_forward))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::menu_up))
            .on_action(cx.listener(Self::menu_down))
            .on_action(cx.listener(Self::menu_pick))
            .on_action(cx.listener(Self::menu_close))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .child(TextElement { input: cx.entity() })
            .children(menu);
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        let input = input.on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle_mouse_down));
        input
    }
}

/// The first row shown: `scroll` kept within `max_scroll`, moved just enough to show the caret's row
/// when the view `follow`s the caret (`visible` rows at a time).
fn scroll_for(scroll: usize, caret_row: usize, visible: usize, max_scroll: usize, follow: bool) -> usize {
    let mut row = scroll.min(max_scroll);
    if follow {
        if caret_row < row {
            row = caret_row;
        } else if caret_row >= row + visible {
            row = caret_row + 1 - visible;
        }
    }
    row.min(max_scroll)
}

fn shape(input: &TextInput, wrap: Option<Pixels>, window: &Window) -> TextLayout {
    let placeholder = input.buffer.text().is_empty();
    // A one-line field never wraps its text (it scrolls sideways); its placeholder still wraps.
    let wrap = if input.single_line && !placeholder { None } else { wrap };
    // The placeholder is drawn indented (PLACEHOLDER_INDENT), so it wraps in what is left.
    let wrap = if placeholder { wrap.map(|w| (w - px(PLACEHOLDER_INDENT)).max(px(0.0))) } else { wrap };
    let display: SharedString = if placeholder {
        input.placeholder.as_ref().to_string().into()
    } else {
        input.display().into_owned().into()
    };
    let family = if placeholder { SharedString::new_static(style::mono()) } else { input.family.clone() };
    let font_size = px(if placeholder { PLACEHOLDER_SIZE } else { input.font_size });
    let color: Hsla = if placeholder {
        style::faint().into()
    } else {
        input.ink.unwrap_or_else(|| style::text().into())
    };
    let marked = (!placeholder)
        .then(|| input.marked_range.clone())
        .flatten()
        .map(|range| input.to_display(range.start)..input.to_display(range.end));
    let weight = if placeholder { gpui::FontWeight::NORMAL } else { input.weight };
    let runs = text_runs(display.as_ref(), Font { weight, ..font(family) }, color, marked);
    let shaped = window
        .text_system()
        .shape_text(display.clone(), font_size, &runs, wrap, None)
        .unwrap_or_default();

    let mut lines = Vec::with_capacity(shaped.len());
    let mut rows = 0;
    for (span, wrapped) in line_spans(display.as_ref()).into_iter().zip(shaped) {
        rows += wrapped.wrap_boundaries().len() + 1;
        lines.push(Line {
            start: span.start,
            end: span.end,
            row_start: rows - wrapped.wrap_boundaries().len() - 1,
            wrapped,
        });
    }

    TextLayout {
        text: display,
        lines,
        rows: rows.max(1),
        lh: input.line_height,
    }
}

fn text_runs(
    display: &str,
    font: Font,
    color: Hsla,
    marked: Option<Range<usize>>,
) -> Vec<TextRun> {
    let base = TextRun {
        len: display.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let Some(marked) = marked else {
        return vec![base];
    };
    let start = marked.start.min(display.len());
    let end = marked.end.min(display.len());
    if start >= end || display.get(start..end).is_none() {
        return vec![base];
    }

    let mut runs = Vec::with_capacity(3);
    if start > 0 {
        runs.push(TextRun {
            len: start,
            ..base.clone()
        });
    }
    runs.push(TextRun {
        len: end - start,
        underline: Some(UnderlineStyle {
            color: Some(color),
            thickness: px(1.0),
            wavy: false,
        }),
        ..base.clone()
    });
    if end < display.len() {
        runs.push(TextRun {
            len: display.len() - end,
            ..base
        });
    }
    runs
}

fn line_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        if ch == '\n' {
            spans.push(start..index);
            start = index + 1;
        }
    }
    spans.push(start..text.len());
    spans
}

fn row_bounds(line: &Line) -> Vec<Range<usize>> {
    let wrapped = &line.wrapped;
    let mut starts = Vec::with_capacity(wrapped.wrap_boundaries().len() + 2);
    starts.push(0);
    for boundary in wrapped.wrap_boundaries() {
        let run = &wrapped.runs()[boundary.run_ix];
        let glyph = &run.glyphs[boundary.glyph_ix];
        starts.push(glyph.index);
    }
    starts.push(wrapped.len());
    starts.windows(2).map(|pair| pair[0]..pair[1]).collect()
}

fn selection_quads(
    input: &TextInput,
    layout: &TextLayout,
    bounds: Bounds<Pixels>,
    scroll_row: usize,
    scroll_x: f32,
) -> Vec<PaintQuad> {
    let selection = input.buffer.selection();
    if selection.is_empty() {
        return Vec::new();
    }
    let selection = input.to_display(selection.start)..input.to_display(selection.end);
    // The theme's selection wash; a field with its own ink (drawn over a picture) washes in that ink.
    let color: Hsla = match input.ink {
        Some(ink) => Hsla { a: 0.3, ..ink },
        None => style::selection().into(),
    };
    let mut quads = Vec::new();

    for line in &layout.lines {
        let start = selection.start.max(line.start);
        let end = selection.end.min(line.end);
        if start >= end {
            continue;
        }
        let local_start = start - line.start;
        let local_end = end - line.start;
        for (row, range) in row_bounds(line).into_iter().enumerate() {
            let start = local_start.max(range.start);
            let end = local_end.min(range.end);
            if start >= end {
                continue;
            }
            let row_x = line.wrapped.unwrapped_layout.x_for_index(range.start);
            let x1 = line.wrapped.unwrapped_layout.x_for_index(start) - row_x;
            let x2 = line.wrapped.unwrapped_layout.x_for_index(end) - row_x;
            if x2 <= x1 {
                continue;
            }
            let row_offset = (line.row_start + row) as isize - scroll_row as isize;
            let y = bounds.top() + px(row_offset as f32 * layout.lh);
            quads.push(fill(
                Bounds::new(
                    point(bounds.left() + x1 - px(scroll_x), y),
                    size(x2 - x1, px(layout.lh)),
                ),
                color,
            ));
        }
    }

    quads
}

fn caret_quad(
    input: &TextInput,
    layout: &TextLayout,
    bounds: Bounds<Pixels>,
    scroll_row: usize,
    scroll_x: f32,
) -> Option<PaintQuad> {
    if input.locked || !input.buffer.selection().is_empty() {
        return None;
    }
    let (row, x) = layout.position_for_index(input.to_display(input.buffer.caret()));
    let row_offset = row as isize - scroll_row as isize;
    let y = bounds.top() + px(row_offset as f32 * layout.lh);
    let color: Hsla = input.ink.unwrap_or_else(|| style::text().into());
    Some(fill(
        Bounds::new(
            point(bounds.left() + x - px(scroll_x), y),
            size(px(CARET_WIDTH), px(layout.lh)),
        ),
        color,
    ))
}

/// Where `offset` into `text` falls in its bullets.
fn masked_offset(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].chars().count() * BULLET.len_utf8()
}

/// The offset into `text` of the character under bullet offset `offset`.
fn unmasked_offset(text: &str, offset: usize) -> usize {
    text.char_indices().nth(offset / BULLET.len_utf8()).map_or(text.len(), |(i, _)| i)
}

/// The input's key context: the text area and tab bindings when on, the menu's while it is open.
fn key_context(area: bool, tab: bool, menu: bool) -> String {
    let mut context = String::from("OsTextInput");
    for (on, name) in [(area, " OsTextArea"), (tab, " OsTabInsert"), (menu, " OsTextMenu")] {
        if on {
            context.push_str(name);
        }
    }
    context
}

/// The system clipboard behind edit.rs's commands.
struct AppClipboard<'a>(&'a mut App);

impl Clipboard for AppClipboard<'_> {
    fn read_text(&mut self) -> Option<String> {
        self.0.read_from_clipboard().and_then(|item| item.text())
    }

    fn write_text(&mut self, text: String) {
        self.0.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// How many presses in a row this one is (1 to 3): a press within `DOUBLE_CLICK_MS` and
/// `DOUBLE_CLICK_DISTANCE` of the last continues its run (`previous`: ms since it, the distance, its
/// count); a fourth starts over. Shift+click always places (extends) rather than selecting words.
fn click_count(previous: Option<(u128, f64, usize)>, shift: bool) -> usize {
    match previous {
        Some((ms, distance, count)) if !shift && ms <= DOUBLE_CLICK_MS && distance <= DOUBLE_CLICK_DISTANCE && count < 3 => count + 1,
        _ => 1,
    }
}

/// A one-line field's sideways scroll (px): `scroll` kept within the text, moved just enough to show
/// the caret at `caret_x` in a field `width` wide holding text `content` wide.
fn hscroll_for(scroll: f32, caret_x: f32, width: f32, content: f32) -> f32 {
    let max = (content + CARET_WIDTH - width).max(0.0);
    let mut scroll = scroll.clamp(0.0, max);
    if caret_x < scroll {
        scroll = caret_x;
    } else if caret_x + CARET_WIDTH > scroll + width {
        scroll = caret_x + CARET_WIDTH - width;
    }
    scroll.clamp(0.0, max)
}

/// What a forwarded key does to a field ([`TextInput::forward_key`]).
#[derive(Debug, PartialEq, Eq)]
enum Forwarded {
    Key(EditKey),
    Backspace,
    Type(String),
}

fn forwarded(key: &str, typed: Option<&str>, ctrl: bool, alt: bool, shift: bool, platform: bool) -> Option<Forwarded> {
    if let Some(k) = edit_key(key, ctrl, alt, shift, platform) {
        return Some(Forwarded::Key(k));
    }
    if key == "backspace" && !(ctrl || alt || platform) {
        return Some(Forwarded::Backspace);
    }
    // Enter, Escape and Tab carry control characters; the host steers them.
    let text = typed.filter(|t| !t.is_empty() && !(ctrl || alt || platform) && !t.chars().any(char::is_control))?;
    Some(Forwarded::Type(text.to_string()))
}

fn offset_in_utf16(text: &str, offset: usize) -> usize {
    let mut utf8_offset = 0;
    let mut utf16_count = 0;
    for ch in text.chars() {
        if utf16_count >= offset {
            break;
        }
        utf16_count += ch.len_utf16();
        utf8_offset += ch.len_utf8();
    }
    utf8_offset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_keys_are_the_bound_editing_keys() {
        assert_eq!(edit_key("a", true, false, false, false), Some(EditKey::SelectAll));
        assert_eq!(edit_key("A", true, false, false, false), Some(EditKey::SelectAll));
        assert_eq!(edit_key("left", true, false, true, false), Some(EditKey::SelectWordLeft));
        assert_eq!(edit_key("home", false, false, true, false), Some(EditKey::SelectHome));
        assert_eq!(edit_key("z", true, false, true, false), Some(EditKey::Redo));
        assert_eq!(edit_key("insert", false, false, true, false), Some(EditKey::Paste));
        // Typing, the keys a host steers, and Super are not editing keys.
        assert_eq!(edit_key("a", false, false, false, false), None);
        assert_eq!(edit_key("enter", false, false, false, false), None);
        assert_eq!(edit_key("backspace", false, false, false, false), None);
        assert_eq!(edit_key("a", true, false, false, true), None);
        assert_eq!(edit_key("a", true, true, false, false), None);
    }

    #[test]
    fn document_keys_are_forwarded_too() {
        assert_eq!(edit_key("home", true, false, false, false), Some(EditKey::DocStart));
        assert_eq!(edit_key("end", true, false, true, false), Some(EditKey::SelectDocEnd));
        assert_eq!(edit_key("delete", true, false, false, false), Some(EditKey::DeleteWordForward));
    }

    #[test]
    fn forwarded_keys_edit_type_or_go_back_to_the_host() {
        assert_eq!(forwarded("left", None, true, false, false, false), Some(Forwarded::Key(EditKey::WordLeft)));
        assert_eq!(forwarded("backspace", None, false, false, false, false), Some(Forwarded::Backspace));
        assert_eq!(forwarded("backspace", None, true, false, false, false), Some(Forwarded::Key(EditKey::DeleteWordBackward)));
        assert_eq!(forwarded("ş", Some("ş"), false, false, false, false), Some(Forwarded::Type("ş".into())));
        assert_eq!(forwarded("i", Some("İ"), false, false, true, false), Some(Forwarded::Type("İ".into())));
        assert_eq!(forwarded("space", Some(" "), false, false, false, false), Some(Forwarded::Type(" ".into())));
        // The host keeps Enter, Escape, Tab, Up and Down, and every shortcut that is not an editing key.
        assert_eq!(forwarded("enter", Some("\n"), false, false, false, false), None);
        assert_eq!(forwarded("escape", None, false, false, false, false), None);
        assert_eq!(forwarded("tab", Some("\t"), false, false, false, false), None);
        assert_eq!(forwarded("up", None, false, false, false, false), None);
        assert_eq!(forwarded("down", None, false, false, true, false), None);
        assert_eq!(forwarded("n", Some("n"), true, false, false, false), None);
        assert_eq!(forwarded("1", Some("1"), false, true, false, false), None);
        assert_eq!(forwarded("a", Some("a"), false, false, false, true), None);
    }

    #[test]
    fn presses_in_a_row_count_up_to_three() {
        assert_eq!(click_count(None, false), 1);
        assert_eq!(click_count(Some((120, 1.0, 1)), false), 2);
        assert_eq!(click_count(Some((120, 1.0, 2)), false), 3);
        // A fourth press starts over; a slow or distant press is a new first press.
        assert_eq!(click_count(Some((120, 1.0, 3)), false), 1);
        assert_eq!(click_count(Some((DOUBLE_CLICK_MS + 1, 1.0, 1)), false), 1);
        assert_eq!(click_count(Some((50, DOUBLE_CLICK_DISTANCE + 1.0, 1)), false), 1);
        // Shift+click extends the selection, never selects a word.
        assert_eq!(click_count(Some((50, 0.0, 1)), true), 1);
    }

    #[test]
    fn a_one_line_field_slides_to_keep_the_caret_in_sight() {
        // 100 px field, 300 px of text.
        // The caret at the start: no scroll.
        assert_eq!(hscroll_for(0.0, 0.0, 100.0, 300.0), 0.0);
        // Typing at the end: the caret's right edge meets the field's.
        assert_eq!(hscroll_for(0.0, 300.0, 100.0, 300.0), 300.0 + CARET_WIDTH - 100.0);
        // Home from there: back to the start.
        assert_eq!(hscroll_for(202.0, 0.0, 100.0, 300.0), 0.0);
        // A caret already in sight moves nothing.
        assert_eq!(hscroll_for(50.0, 120.0, 100.0, 300.0), 50.0);
        // Text that fits never scrolls, and a scroll past the text (it got shorter) comes back.
        assert_eq!(hscroll_for(40.0, 60.0, 100.0, 80.0), 0.0);
        assert_eq!(hscroll_for(500.0, 150.0, 100.0, 160.0), 160.0 + CARET_WIDTH - 100.0);
    }

    #[test]
    fn the_key_context_carries_the_modes() {
        assert_eq!(key_context(false, false, false), "OsTextInput");
        assert_eq!(key_context(true, false, false), "OsTextInput OsTextArea");
        assert_eq!(key_context(false, true, true), "OsTextInput OsTabInsert OsTextMenu");
    }

    #[test]
    fn the_view_keeps_the_caret_in_sight() {
        // Ten rows, four shown: typing on row 9 scrolls to rows 6..9; going up to row 2 brings 2 to the top.
        assert_eq!(scroll_for(0, 9, 4, 6, true), 6);
        assert_eq!(scroll_for(6, 2, 4, 6, true), 2);
        // A caret already in sight moves nothing.
        assert_eq!(scroll_for(3, 5, 4, 6, true), 3);
        // The wheel let go of the caret: the rows stay where it put them, within bounds.
        assert_eq!(scroll_for(1, 9, 4, 6, false), 1);
        assert_eq!(scroll_for(12, 9, 4, 6, false), 6);
        // Everything fits: nothing to scroll.
        assert_eq!(scroll_for(2, 1, 4, 0, true), 0);
    }

    #[test]
    fn masked_offsets_map_characters_to_bullets_and_back() {
        let text = "şifre1";
        let bullet = BULLET.len_utf8();
        assert_eq!(masked_offset(text, 0), 0);
        assert_eq!(masked_offset(text, "ş".len()), bullet);
        assert_eq!(masked_offset(text, text.len()), 6 * bullet);
        assert_eq!(unmasked_offset(text, bullet), "ş".len());
        assert_eq!(unmasked_offset(text, 6 * bullet), text.len());
        for (i, _) in text.char_indices() {
            assert_eq!(unmasked_offset(text, masked_offset(text, i)), i);
        }
    }
}
