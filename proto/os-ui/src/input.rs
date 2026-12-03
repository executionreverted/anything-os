//! A multi-line text input built on [`EditBuffer`].
//!
//! The component wraps soft lines, grows from one row to `max_rows`, scrolls internally to keep
//! the caret visible, and reports submit, cancel, change and mention events.

use std::ops::Range;
use std::time::Instant;

use gpui::{
    actions, div, fill, font, point, px, relative, rgb, size, App, AvailableSpace, Bounds,
    ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, GlobalElementId, Hsla,
    InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, Render, SharedString, Style, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, WrappedLine, prelude::*,
};

use crate::edit::EditBuffer;
use crate::style;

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
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("ctrl-backspace", DeleteWordBackward, context),
        KeyBinding::new("ctrl-delete", DeleteWordForward, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("ctrl-z", Undo, context),
        KeyBinding::new("ctrl-shift-z", Redo, context),
        KeyBinding::new("ctrl-y", Redo, context),
        KeyBinding::new("shift-enter", Newline, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new("escape", Cancel, context),
    ]);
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
const SELECTION: u32 = 0x3a3a3a;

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
    is_selecting: bool,
    last_click: Option<(Instant, Point<Pixels>)>,
    last_mention: Option<(char, String)>,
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
            is_selecting: false,
            last_click: None,
            last_mention: None,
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

    pub fn set_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.locked = locked;
        cx.notify();
    }

    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut EditBuffer),
    ) {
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

    fn selection_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.notify_text_selection_changed(&self.focus_handle);
        self.sync_mention(cx);
        cx.notify();
    }

    fn sync_mention(&mut self, cx: &mut Context<Self>) {
        let query = self.buffer.mention_query();
        if self.last_mention != query {
            self.last_mention = query.clone();
            cx.emit(TextInputEvent::Mention(query));
        }
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_left(false);
        self.selection_changed(window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_right(false);
        self.selection_changed(window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_left(true);
        self.selection_changed(window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_right(true);
        self.selection_changed(window, cx);
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.word_left(false);
        self.selection_changed(window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.word_right(false);
        self.selection_changed(window, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.word_left(true);
        self.selection_changed(window, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.word_right(true);
        self.selection_changed(window, cx);
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_up(false);
        self.selection_changed(window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_down(false);
        self.selection_changed(window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_up(true);
        self.selection_changed(window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_down(true);
        self.selection_changed(window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_line_start(false);
        self.selection_changed(window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_line_end(false);
        self.selection_changed(window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_line_start(true);
        self.selection_changed(window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_line_end(true);
        self.selection_changed(window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.select_all();
        self.selection_changed(window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        self.edit(window, cx, |buffer| buffer.backspace());
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        self.edit(window, cx, |buffer| buffer.delete());
    }

    fn delete_word_backward(
        &mut self,
        _: &DeleteWordBackward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked {
            return;
        }
        self.edit(window, cx, |buffer| buffer.delete_word_left());
    }

    fn delete_word_forward(
        &mut self,
        _: &DeleteWordForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked {
            return;
        }
        self.edit(window, cx, |buffer| buffer.delete_word_right());
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = normalize_newlines(&text);
            self.edit(window, cx, |buffer| buffer.insert(&text));
        }
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.buffer.selected_text().to_string();
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        let text = self.buffer.selected_text().to_string();
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let selection = self.buffer.selection();
        self.edit(window, cx, |buffer| buffer.replace_range(selection, ""));
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        self.edit(window, cx, |buffer| {
            buffer.undo();
        });
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        self.edit(window, cx, |buffer| {
            buffer.redo();
        });
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        self.edit(window, cx, |buffer| buffer.newline());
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
        let double_click = self.last_click.is_some_and(|(time, position)| {
            now.duration_since(time).as_millis() <= DOUBLE_CLICK_MS
                && (position - event.position).magnitude() <= DOUBLE_CLICK_DISTANCE
        });
        self.last_click = Some((now, event.position));

        if double_click {
            self.buffer.select_word_at(index);
        } else {
            self.buffer.move_to(index, event.modifiers.shift);
        }
        self.is_selecting = true;
        self.selection_changed(window, cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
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

        let row = (f32::from(position.y - bounds.top()) / LINE_HEIGHT).floor() as usize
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
            (position.x - bounds.left()).max(px(0.0)),
            px(local_row as f32 * LINE_HEIGHT + LINE_HEIGHT / 2.0),
        );
        let local_index = match line
            .wrapped
            .closest_index_for_position(local, px(LINE_HEIGHT))
        {
            Ok(index) | Err(index) => index,
        };
        line.start + local_index.min(line.content_len())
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
            let text = normalize_newlines(&text);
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
        let range = range_utf16
            .as_ref()
            .map(|range| self.utf8_range(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.buffer.selection());
        let text = normalize_newlines(new_text);
        self.marked_range = None;
        self.edit(window, cx, |buffer| buffer.replace_range(range, &text));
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
        let text = normalize_newlines(new_text);
        self.marked_range = if text.is_empty() {
            None
        } else {
            Some(range.start..range.start + text.len())
        };
        self.edit(window, cx, |buffer| {
            buffer.replace_range(range.clone(), &text);
            if let Some(selected) = new_selected_range_utf16.as_ref() {
                let start = range.start + offset_in_utf16(&text, selected.start);
                let end = range.start + offset_in_utf16(&text, selected.end);
                buffer.select_range(start..end);
            }
        });
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.last_layout.as_ref()?;
        if !self.buffer.text().is_empty() && layout.text.as_ref() != self.buffer.text() {
            return None;
        }
        let range = self.utf8_range(&range_utf16);
        let (start_row, start_x) = layout.position_for_index(range.start);
        let (end_row, end_x) = layout.position_for_index(range.end);
        let top = element_bounds.top()
            + px((start_row as isize - self.scroll_row as isize) as f32 * LINE_HEIGHT);
        let bottom = element_bounds.top()
            + px((end_row as isize - self.scroll_row as isize + 1) as f32 * LINE_HEIGHT);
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
                .is_some_and(|layout| layout.text.as_ref() != self.buffer.text())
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
            .position_for_index(local, px(LINE_HEIGHT))
            .unwrap_or_else(|| point(px(0.0), px((line.row_count() - 1) as f32 * LINE_HEIGHT)));
        let row_in_line = (f32::from(position.y) / LINE_HEIGHT).round() as usize;
        (line.row_start + row_in_line, position.x)
    }
}

struct PrepaintState {
    layout: Option<TextLayout>,
    scroll_row: usize,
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
        let (max_rows, text, placeholder) = {
            let input = self.input.read(cx);
            (
                input.max_rows,
                SharedString::from(input.buffer.text()),
                input.placeholder.clone(),
            )
        };
        let measure_input = self.input.clone();
        let key = (self.input.entity_id(), max_rows, text, placeholder);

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
                size(width, px(rows as f32 * LINE_HEIGHT))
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
        let (layout, scroll_row, selection, caret) = {
            let input = self.input.read(cx);
            let layout = shape(&input, wrap, window);
            let visible = layout.rows.min(input.max_rows).max(1);
            let max_scroll = layout.rows.saturating_sub(visible);
            let caret_row = layout.position_for_index(input.buffer.caret()).0;
            let mut scroll_row = input.scroll_row.min(max_scroll);
            if caret_row < scroll_row {
                scroll_row = caret_row;
            } else if caret_row >= scroll_row + visible {
                scroll_row = caret_row + 1 - visible;
            }
            scroll_row = scroll_row.min(max_scroll);
            let selection = selection_quads(&input, &layout, bounds, scroll_row);
            let caret = caret_quad(&input, &layout, bounds, scroll_row);
            (layout, scroll_row, selection, caret)
        };
        PrepaintState {
            layout: Some(layout),
            scroll_row,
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
        let (focus_handle, locked, indent) = {
            let input = self.input.read(cx);
            let indent = if input.buffer.text().is_empty() { PLACEHOLDER_INDENT } else { 0.0 };
            (input.focus_handle.clone(), input.locked, indent)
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
                        bounds.top() + px(row_offset as f32 * LINE_HEIGHT),
                    );
                    let _ = line.wrapped.paint(
                        origin,
                        px(LINE_HEIGHT),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            }
            if !locked && focus_handle.is_focused(window) {
                if let Some(caret) = prepaint.caret.take() {
                    window.paint_quad(caret);
                }
            }
        });

        let layout = prepaint.layout.take();
        let scroll_row = prepaint.scroll_row;
        self.input.update(cx, |input, _cx| {
            input.last_layout = layout;
            input.last_bounds = Some(bounds);
            input.scroll_row = scroll_row;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .w_full()
            .key_context("OsTextInput")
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
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextElement { input: cx.entity() })
    }
}

fn shape(input: &TextInput, wrap: Option<Pixels>, window: &Window) -> TextLayout {
    let placeholder = input.buffer.text().is_empty();
    // The placeholder is drawn indented (PLACEHOLDER_INDENT), so it wraps in what is left.
    let wrap = if placeholder { wrap.map(|w| (w - px(PLACEHOLDER_INDENT)).max(px(0.0))) } else { wrap };
    let display: SharedString = if placeholder {
        input.placeholder.as_ref().to_uppercase().into()
    } else {
        input.buffer.text().into()
    };
    let family = if placeholder { style::mono() } else { style::sans() };
    let font_size = px(if placeholder { PLACEHOLDER_SIZE } else { FONT_SIZE });
    let color: Hsla = if placeholder {
        style::faint().into()
    } else {
        style::text().into()
    };
    let marked = (!placeholder).then(|| input.marked_range.clone()).flatten();
    let runs = text_runs(display.as_ref(), font(family), color, marked);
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
) -> Vec<PaintQuad> {
    let selection = input.buffer.selection();
    if selection.is_empty() {
        return Vec::new();
    }
    let color: Hsla = rgb(SELECTION).into();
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
            let y = bounds.top() + px(row_offset as f32 * LINE_HEIGHT);
            quads.push(fill(
                Bounds::new(
                    point(bounds.left() + x1, y),
                    size(x2 - x1, px(LINE_HEIGHT)),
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
) -> Option<PaintQuad> {
    if input.locked || !input.buffer.selection().is_empty() {
        return None;
    }
    let (row, x) = layout.position_for_index(input.buffer.caret());
    let row_offset = row as isize - scroll_row as isize;
    let y = bounds.top() + px(row_offset as f32 * LINE_HEIGHT);
    let color: Hsla = style::text().into();
    Some(fill(
        Bounds::new(
            point(bounds.left() + x, y),
            size(px(CARET_WIDTH), px(LINE_HEIGHT)),
        ),
        color,
    ))
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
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
